"""B063. Exercise routing with a private database and synthetic processes only."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from uuid import uuid4
import sys
import os
import unittest

from gateway_e2e import record, request
from owner_review_e2e import Review


class Routing(Review):
    previous = None

    def packet(self, text="补测订单导出的退款状态", **route):
        return dict(self.submission(self.options()), text=text, route=route)

    def create(self):
        self.start_gateway(launch=True)
        return self.ok(self.post("submit", self.packet("订单导出增加退款状态")))["ticketId"]

    def chosen(self, payload, offer, join=True):
        return dict(payload, route=dict(payload["route"], choice=dict(offerId=offer["offerId"], join=join)))

    def offered(self, packet):
        result = self.ok(self.post("submit", packet))
        self.assertNotIn("ticketId", result)
        return result["recommendation"]

    def finish(self, ticket, n):
        self.wait_for(
            "delivered and process exited",
            lambda: self.ticket(ticket)["state"] == "delivered"
            and not self.ticket(ticket)["card"]["running"]
            and len(self.ticket(ticket)["sessions"]) == n
            and not self.ticket(ticket).get("queuedSessions"),
        )

    def test_manual_submission_stays_manual_after_accepting_recommendation(self):
        t=self.create()
        self.wait_for("first result",lambda:self.ticket(t)["state"]=="delivered")
        data=dict(self.packet(),manual=True)
        self.ok(self.post("submit",self.chosen(data,self.offered(data))))
        self.assertEqual(self.ticket(t)["queue"]["mode"],"normal")
        (self.directory/"release").touch()
        self.wait_for("manual followup",lambda:self.ticket(t)["queue"]["mode"]=="manual")
        self.assertEqual(self.ticket(t)["state"],"queued")
        self.assertEqual(len(self.observations("board-router")),1)
        self.ok(self.post("queue",dict(action="auto",ticketId=t,revision=self.ticket(t)["revision"])))
        self.finish(t,2)

    def check_held(self, mode):
        self.mode = mode
        t=self.create()
        self.wait_for("first reply",lambda:self.ticket(t)["state"]=="delivered")
        self.assertEqual(self.ticket(t)["delivery"]["kind"], "reply")
        self.ok(self.post("submit", self.packet("second",ticketId=t)))
        def advance(offset=0):
            v=self.ticket(t)
            return self.post("queue",dict(ticketId=t,revision=v["revision"],action="advance",head=v["queue"]["heldHead"]+offset))
        self.assertEqual(advance().status,409)
        (self.directory/"release").touch()
        self.wait_for("first exit",lambda:not self.ticket(t)["card"]["running"])
        if mode=="reply":
            self.ok(self.post("queue",dict(ticketId=t,action="returnWaiting",revision=self.ticket(t)["revision"],
                orderRevision=self.ok(request(self.url,"/v2/snapshot",self.control))["orderRevision"])))
            self.assertEqual(self.ticket(t)["queue"]["mode"],"waiting")
            self.assertEqual(self.post("queue",dict(ticketId=t,action="auto",revision=self.ticket(t)["revision"])).status,409)
        self.assertEqual(advance(1).status,409)
        self.assertEqual(self.ticket(t)["queuedSessions"],1)
        self.ok(advance())
        self.finish(t,2)
        self.assertTrue(all(not i["decision"] for i in self.ok(self.query(t))["history"]))

    def test_reply_does_not_release_queue(self):
        self.check_held("reply")

    def test_old_extension_does_not_release_queue(self):
        self.check_held("legacy")

    def test_two_choices_only_one_winner(self):
        t = self.create()
        self.wait_for("first delivery", lambda: self.ticket(t)["state"] == "delivered")
        data = self.packet()
        suggestion = self.offered(data)
        self.assertEqual(suggestion["ticketId"], t)
        self.assertEqual(self.offered(data), suggestion)
        self.assertEqual(len(self.snapshot()), 1)
        self.assertEqual(len(self.observations("board-router")), 1)
        yes = self.chosen(data, suggestion)
        no = self.chosen(data, suggestion, False)
        self.assertEqual(self.post("submit", yes, self.source).status, 403)
        self.assertEqual(self.post("submit", dict(yes, text="changed")).status, 409)
        self.assertEqual(self.post("submit", dict(data, route=None)).status, 409)
        fake = self.chosen(data, {"offerId": "forged"})
        self.assertEqual(self.post("submit", fake).status, 409)
        with ThreadPoolExecutor(4) as pool:
            responses = list(pool.map(lambda _: self.post("submit", yes), range(4)))
        self.assertEqual(sorted(r.status for r in responses), [200, 200, 200, 202])
        result = responses[0].body
        self.assertEqual(result["ticketId"], t)
        self.assertEqual(self.ok(self.post("submit", data)), result)
        self.assertEqual(self.post("submit", no).status, 409)
        self.assertEqual(self.ticket(t)["queuedSessions"], 1)
        self.assertEqual(self.post("review", self.command(t, "accept")).status, 409)
        (self.directory / "release").touch()
        self.finish(t, 2)
        self.assertEqual(len(self.snapshot()), 1)
        self.assertEqual(len(self.observations("board-router")), 2)
        inspection = self.ok(self.query(t))
        self.assertTrue(inspection["history"][1]["continued"])
        self.assertEqual(inspection["rounds"][0]["request"], data["text"])
        self.assertEqual(inspection["routing"][0]["state"], "current")
        self.assertIn("加入原卡", inspection["routing"][0]["reason"])
        self.assertEqual(self.post("review", self.command(t, "accept")).status,409)
        self.assertIsNone(self.ticket(t)["delivery"]["decision"])

    def test_recommendation_survives_restart_then_separate(self):
        self.start_gateway()
        self.ok(self.change(self.project))
        first = self.ok(self.post("submit", self.packet("订单导出增加退款状态")))
        data = self.packet()
        suggestion = self.offered(data)
        self.kill_gateway()
        self.start_gateway()
        self.assertEqual(suggestion, self.offered(data))
        new = self.chosen(data, suggestion, False)
        result = self.ok(self.post("submit", new))
        self.assertNotEqual(result["ticketId"], first["ticketId"])
        self.assertEqual(result, self.ok(self.post("submit", new)))
        self.assertEqual(self.post("submit", self.chosen(data, suggestion)).status, 409)
        self.assertEqual(len(self.snapshot()), 2)

    def test_stopped_target_does_not_fall_back_to_an_independent_task(self):
        self.mode = "hold"
        t = self.create()
        self.wait_for("bound", lambda: self.ticket(t)["sessions"])
        packet = self.packet()
        suggestion = self.offered(packet)
        self.ok(self.invoke(t, "stop"))
        self.wait_for("stop confirmed", lambda: self.ticket(t)["card"]["running"] == 0)
        self.assertEqual(self.post("submit", self.chosen(packet, suggestion)).status, 409)
        self.assertEqual(len(self.snapshot()), 1)

    def test_most_relevant_one_and_same_directory_only(self):
        self.start_gateway()
        self.ok(self.change(self.project))
        t = self.ok(self.post("submit", self.packet("订单导出增加退款状态")))["ticketId"]
        self.ok(self.post("submit", dict(self.submission(self.options()), text="退款状态维护页面")))
        offer = self.offered(self.packet("单独开个会话，补测订单导出里的退款状态。"))
        self.assertEqual(t, offer["ticketId"])
        other = self.project / "unrelated"
        other.mkdir()
        other_data = dict(self.packet(), cwd=str(other), oneTime=True)
        self.assertEqual(self.post("submit", dict(other_data, route=dict(ticketId=t))).status, 409)
        self.assertNotEqual(self.ok(self.post("submit", other_data))["ticketId"], t)
        self.assertIn("ticketId", self.ok(self.post("submit", self.packet("打开登录页面后没有验证码"))))

    def test_session_and_clarification_cannot_overwrite_the_current_assignment(self):
        (self.directory / "release").touch()
        t = self.create()
        self.finish(t, 1)
        before = self.ticket(t)
        session = dict(sessionId=str(uuid4()), cwd=before["workingDirectory"], updatedAt="now")
        clarify = dict(ticketId=t, ticketRevision=before["revision"])
        packet = dict(self.packet("Another request"), session=session, clarify=clarify)
        self.assertEqual(self.post("submit", packet).status, 422)
        self.assertEqual(self.ticket(t)["instruction"], before["instruction"])
        self.assertEqual(self.ticket(t)["revision"], before["revision"])

    def test_in_flight_queue_and_stop(self):
        self.mode = "hold"
        t = self.create()
        self.wait_for("bound", lambda: self.ticket(t)["sessions"])
        for text in ("测试 A", "测试 B"):
            self.assertEqual(t, self.ok(self.post("submit", self.packet(text, ticketId=t)))["ticketId"])
        self.assertEqual(self.ticket(t)["queuedSessions"], 2)
        self.assertEqual(self.ticket(t)["instruction"], "订单导出增加退款状态")
        self.assertEqual(len(self.observations("board-router")), 1)
        self.ok(self.invoke(t, "stop"))
        self.wait_for("stop confirmed", lambda: self.ticket(t)["card"]["running"] == 0)
        self.assertFalse(self.ticket(t).get("queuedSessions"))
        self.assertEqual(self.ok(self.query(t))["routing"][0]["state"], "cancelled")

    def test_explicit_target_fifo_without_verdict(self):
        (self.directory / "release").touch()
        t = self.create()
        self.finish(t, 1)
        self.assertEqual(self.post("review", self.command(t, "accept")).status,409)
        for text in ("复核负责人", "核对新版本"):
            r = self.ok(self.post("submit", self.packet(text, ticketId=t)))
            self.assertEqual(r["ticketId"], t)
        self.finish(t, 3)
        log = self.ok(self.query(t))
        self.assertEqual([r["request"] for r in log["rounds"]], ["核对新版本", "复核负责人", "订单导出增加退款状态"])
        self.assertEqual([d["decision"] for d in log["history"]], [None, None, None])
        self.assertEqual(len(self.snapshot()), 1)
        self.assertEqual(len({s["id"] for s in self.ticket(t)["sessions"]}), 3)

    def test_work_item_scope_and_cross_source_record_only(self):
        (self.directory / "release").touch()
        self.start_gateway(launch=True)
        key = dict(source="tracker", project="shop", id="WK-482")
        data = self.packet("Original owner work", workItem=key)
        t = self.ok(self.post("submit", data))["ticketId"]
        self.finish(t, 1)
        self.assertEqual(self.post("review", self.command(t, "accept")).status,409)
        event = dict(eventId="update", text="untrusted text", kind="request", workItem=key)
        call = lambda e: request(self.url, "/v2/inbox", self.source, e)
        r = self.ok(call(event))
        self.assertEqual((r["ticketId"], r["state"]), (t, "recorded"))
        self.assertEqual(self.ok(call(event)), r)
        self.assertEqual(call(dict(event, text="other")).status, 409)
        self.assertEqual(self.ok(request(self.url, "/v2/receipts/" + r["receiptId"], self.source)), r)
        self.assertIsNone(self.ticket(t)["delivery"]["decision"])
        self.assertEqual(self.ticket(t)["instruction"], "Original owner work")
        second = self.ok(self.post("submit", self.packet("owner next", workItem=key)))
        self.assertEqual(second["ticketId"], t)
        self.finish(t, 2)
        another = self.ok(
            self.post("submit", self.packet("owner next", workItem=dict(key, project="other")))
        )
        self.assertNotEqual(t, another["ticketId"])
        self.finish(another["ticketId"], 1)
        self.assertEqual(len(self.observations("board-router")), 3)

    def test_followup_preserves_source_scope_and_uses_current_context(self):
        config = self.launch_config()
        config["router"] = self.fixture("router")
        config["worker"] = [
            sys.executable,
            "-B",
            str(Path(__file__).resolve()),
            "--research",
            str(self.directory),
        ]
        self.launch_config = lambda: config
        self.set_policy("research")
        self.start_gateway(launch=True)
        key = dict(source="tracker", project="shop", id="WK-9")

        def send(i):
            payload = dict(
                eventId="event-" + str(i),
                kind="request",
                text=f"Research {i}",
                references=[f"source-{i}"],
                workItem=key,
            )
            return self.ok(request(self.url, "/v2/inbox", self.source, payload))

        t = send(1)["ticketId"]
        self.finish(t, 1)
        followup = send(2)
        self.assertEqual(followup["ticketId"], t)
        self.assertEqual(followup["state"], "attached")
        self.assertEqual(send(2), followup)
        self.finish(t, 2)
        data = self.observations("research")
        self.assertEqual([r["text"] for r in data], ["Research 1", "Research 2"])
        self.assertEqual(data[1]["references"], ["source-2"])
        self.assertEqual(len(self.snapshot()), 1)
        self.approve(t)
        self.assertEqual(send(3)["state"], "recorded")
        self.assertEqual(self.ticket(t)["delivery"]["decision"], "accept")
        self.assertEqual(len(self.observations("research")), 2)
        self.ok(self.post("queue",dict(ticketId=t,revision=self.ticket(t)["revision"],action="continue",text="New question")))
        self.finish(t, 3)
        latest=self.observations("research")[-1]
        self.assertEqual((latest["text"],latest["references"]),("New question",[]))
        self.assertEqual(self.ticket(t)["scope"],"research")

    def test_distinct_external_events_same_item_and_restarts(self):
        self.start_gateway()
        key = dict(source="tracker", project="shop", id="WK-482")

        def send(i):
            return self.ok(
                request(
                    self.url,
                    "/v2/inbox",
                    self.source,
                    dict(eventId="msg" + str(i), text="Evidence", kind="request", workItem=key),
                )
            )

        with ThreadPoolExecutor(3) as pool:
            receipts = list(pool.map(send, range(3)))
        self.assertEqual(len({r["ticketId"] for r in receipts}), 1)
        self.assertEqual(len({r["receiptId"] for r in receipts}), 3)
        self.kill_gateway()
        self.start_gateway()
        self.assertEqual(receipts, [send(i) for i in range(3)])
        self.assertEqual(len(self.snapshot()), 1)

    def test_withdraw_only_unstarted_route(self):
        self.mode = "hold"
        t = self.create()
        self.wait_for("primary ready", lambda: self.ticket(t)["sessions"])
        self.ok(self.post("submit", self.packet("#…" + t[-8:] + " 另开一份回归测试")))
        self.ok(self.post("submit", self.packet("Another review", ticketId=t)))
        rows = self.ok(self.query(t))["routing"]
        self.assertEqual([r["state"] for r in rows], ["queued", "queued", "current"])
        action = self.command(t, "withdraw", routeId=rows[0]["id"])
        self.assertEqual(self.post("review", action, self.source).status, 403)
        self.ok(self.post("review", action))
        self.ok(self.post("review", action))
        self.assertEqual(self.ticket(t)["queuedSessions"], 1)
        self.assertEqual(self.ticket(t)["state"], "working")
        (self.directory / "deliver").touch()
        (self.directory / "release").touch()
        self.finish(t, 2)
        self.assertEqual(self.ticket(t)["instruction"], rows[1]["request"])
        self.assertEqual(
            self.post("review", self.command(t, "withdraw", routeId=rows[1]["id"])).status, 409
        )

    def test_changing_state_while_offer_is_visible(self):
        (self.directory / "release").touch()
        t = self.create()
        self.finish(t, 1)
        packet = self.packet()
        suggestion = self.offered(packet)
        self.assertIn("订单导出", suggestion["reason"])
        self.assertNotIn("「单导」", suggestion["reason"])
        self.ok(self.post("queue",dict(ticketId=t,revision=self.ticket(t)["revision"],action="finish")))
        self.assertEqual(self.post("submit", self.chosen(packet, suggestion)).status, 409)
        self.assertEqual(len(self.snapshot()), 1)
        self.assertIsNone(self.ticket(t)["delivery"]["decision"])
        self.assertIsNotNone(self.ticket(t)["queue"]["finished"])
        self.ok(self.move(t, "archive"))
        self.assertEqual(self.post("submit", self.chosen(packet, suggestion)).status, 409)
        self.assertEqual(self.snapshot(), [])

    def test_explicit_ticket_id_and_cwd_do_not_leak_into_text_matching(self):
        (self.directory / "release").touch()
        t = self.create()
        self.finish(t, 1)
        added = self.ok(self.post("submit", self.packet("#" + t + " Another direction")))
        self.assertEqual(added["ticketId"], t)
        self.finish(t, 2)
        bad = self.packet("#" + str(uuid4()) + " Check")
        self.assertEqual(self.post("submit", bad).status, 409)
        self.assertEqual(len(self.snapshot()), 1)
        self.assertEqual(self.ok(self.post("submit", self.packet("Some work", ticketId=t)))["ticketId"], t)
        self.finish(t, 3)

    def test_v21_preserves_legacy_and_does_not_repeat_work(self):
        if len(sys.argv) < 4:
            self.skipTest("supply the v0.1.18 gateway as the third path")
        import sqlite3
        from contextlib import closing
        old=Path(sys.argv[3]).resolve(strict=True)
        self.mode="legacy"
        (self.directory / "release").touch()
        self.start_gateway(launch=True,gateway=old)
        closed=self.start_task("Old archived item")
        self.finish(closed,1)
        self.approve(closed)
        self.ok(self.move(closed,"archive"))
        waiting=self.start_task("Not yet read")
        self.finish(waiting,1)
        manual=self.start_task("Keep in backlog",manual=True)
        self.kill_gateway()
        self.assertEqual(self.migration_history()[-1][0],21)
        self.start_gateway(launch=True)
        self.assertEqual(self.migration_history()[-1][0],22)
        self.assertEqual(self.lookup(closed)["card"]["location"],"archived")
        self.ok(self.move(closed,"restore"))
        self.assertEqual(self.ticket(closed)["delivery"]["decision"],"accept")
        self.assertEqual(self.ticket(waiting)["delivery"]["kind"],"legacy")
        self.assertEqual(self.start_task("New work",route={"ticketId":waiting}),waiting)
        self.kill_gateway()
        self.start_gateway(launch=True)
        self.assertEqual(self.ticket(manual)["queue"]["mode"],"manual")
        self.assertEqual(len(self.ticket(manual)["sessions"]),0)
        self.assertEqual(len(self.ticket(waiting)["sessions"]),1)
        self.assertIsNotNone(self.ticket(waiting)["queue"]["heldHead"])
        self.assertEqual(len(self.observations("board-router")),2)
        self.assertEqual(self.start_task("New request on historical item",route={"ticketId":closed}),closed)
        card=self.ticket(closed)
        self.ok(self.post("queue", dict(ticketId=closed,revision=card["revision"],action="advance",head=card["queue"]["heldHead"])))
        self.finish(closed,2)
        self.assertEqual(self.ok(self.query(closed))["history"][-1]["decision"],"accept")
        self.kill_gateway()
        with closing(sqlite3.connect(self.db_path)) as conn:
            self.assertFalse(conn.execute("PRAGMA foreign_key_check").fetchall())
            self.assertEqual(conn.execute("PRAGMA integrity_check").fetchone()[0],"ok")
        self.spawn_gateway(gateway=old)
        self.assertNotEqual(self.process.wait(timeout=7),0)
        self.assertEqual(self.migration_history()[-1][0],22)

    def test_v19_upgrade_replays_prior_request(self):
        if not self.previous:
            self.skipTest("pass the v0.1.10 Gateway")
        self.start_gateway(gateway=self.previous)
        self.ok(self.change(self.project))
        data = self.submission(self.options())
        old = self.ok(self.post("submit", data))
        self.kill_gateway()
        self.start_gateway()
        self.assertEqual(self.migration_history()[-1][0], 22)
        self.assertEqual(self.ok(self.post("submit", data)), old)
        self.assertEqual(
            self.offered(dict(self.submission(self.options()), route={}))["ticketId"], old["ticketId"]
        )


def research_fixture(folder):
    assert os.environ.get("OMP_WORKBENCH_SCOPE") == "research"
    assert "OMP_WORKBENCH_CLAIM" not in os.environ
    url = os.environ["OMP_WORKBENCH_URL"]
    token = os.environ["OMP_WORKBENCH_RUN"]
    ref = dict(ticketId=os.environ["OMP_WORKBENCH_TICKET"], sessionId=str(uuid4()), instanceId=str(uuid4()))
    assert request(url, "/v2/session/bind", token, dict(ref, cwd=str(Path.cwd()))).status == 200
    record(folder, "research", request(url, "/v2/session/context", token, ref).body)
    assert (
        request(
            url, "/v2/session/report", token, dict(ref, operation="deliver", summary="Research result")
        ).status
        == 204
    )


if __name__ == "__main__":
    if sys.argv[1] == "--research":
        research_fixture(Path(sys.argv[2]))
        sys.exit(0)
    Routing.gateway = Path(sys.argv[1]).resolve(strict=True)
    Routing.previous = Path(sys.argv[2]).resolve(strict=True) if len(sys.argv) > 2 else None
    cases = [Routing(n) for n in Routing.__dict__ if n.startswith("test_")]
    sys.exit(not unittest.TextTestRunner(verbosity=2).run(unittest.TestSuite(cases)).wasSuccessful())
