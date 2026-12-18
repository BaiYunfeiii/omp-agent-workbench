"""Temporary database and loopback processes only. Never touches the installed board."""
from contextlib import closing
from pathlib import Path
import sqlite3
import sys
import time
import unittest

from conversation_e2e import Conversation
from gateway_e2e import request


class Backlog(Conversation):
    def frame(self):
        return self.ok(request(self.url, "/v2/snapshot", self.control))

    def edit(self, ticket, action, **extra):
        frame = self.frame()
        t = next(card for card in frame["tickets"] if card["id"] == ticket)
        change = dict(ticketId=ticket, revision=t["revision"], action=action,
                      orderRevision=frame["orderRevision"])
        change.update(extra)
        return self.post("queue", change)

    def new(self, text, manual=True):
        return self.ok(self.post("submit", dict(self.submission(self.options()),
                                                 text=text, manual=manual)))["ticketId"]

    def test_manual_order_stale_move_and_restart(self):
        self.start_gateway(launch=True)
        a, b, c = [self.new(t) for t in ["A", "B", "C"]]
        stale = self.frame()["orderRevision"]
        self.ok(self.edit(c, "move", anchor=b))
        self.assertEqual(self.edit(a, "move", anchor=c, orderRevision=stale).status, 409)
        self.assertEqual(self.edit(a, "move", anchor=a).status, 409)
        self.assertEqual(self.post("queue", dict(ticketId=a, revision=1, action="finish"), self.source).status, 403)
        self.kill_gateway()
        self.start_gateway(launch=True)
        rows = sorted(self.snapshot(), key=lambda t: t["queue"]["pos"])
        self.assertEqual([t["id"] for t in rows], [a, c, b])
        self.assertTrue(all(t["queue"]["mode"] == "manual" for t in rows))
        # Hold the single slot while both rows enter the automatic queue.
        hold = self.new("Hold slot", manual=False)
        self.wait_for("hold", lambda: self.ticket(hold)["state"] == "delivered")
        for tid in (b, c):
            self.ok(self.edit(tid, "auto"))
        self.assertFalse(any(self.ticket(tid)["card"]["running"] for tid in [a,b,c]))
        self.wait_for("preview uses actual order",lambda:self.ticket(c)["queue"]["upNext"])
        (self.directory/"release").touch()
        self.wait_for("ordered admission", lambda: self.ticket(b)["state"] == "delivered")
        self.assertEqual(self.ticket(a)["state"], "queued")
        with closing(sqlite3.connect(self.db_path)) as db:
            order = db.execute("SELECT ticket_id FROM runs WHERE role='worker' ORDER BY rowid").fetchall()
            self.assertEqual(order, [(hold,),(c,),(b,)])

    def test_parked_attention_requires_exact_answers(self):
        self.start_gateway()
        a = self.bind()
        ticket = a["ticketId"]
        b = self.bind(ticket_id=ticket)
        for ref, key in ((a,"one"),(b,"two")):
            self.ok(self.report(ref,"question",questionId=key,nodeId=key,kind="discussion",summary=key))
        self.assertEqual(self.edit(ticket,"returnAuto").status,409)
        self.ok(self.edit(ticket,"returnWaiting"))
        for op in ["auto","prioritize","manual"]:
            self.assertEqual(self.edit(ticket,op).status,409)
        self.ok(self.edit(ticket,"move"))
        for ref,key,mode in [(a,"one","waiting"),(b,"two","normal")]:
            self.ok(self.send(ref,node="answer"+key,question=key,anchor=key,version=1))
            self.assertEqual(self.ticket(ticket)["queue"]["mode"],mode)
        self.ok(self.report(a,"deliver",summary="No open questions"))
        self.ok(self.edit(ticket,"returnWaiting"))
        self.assertEqual(self.edit(ticket,"auto").status,409)
        self.ok(self.send(a,node="more",delivery=self.ticket(ticket)["delivery"]["id"]))
        self.assertEqual(self.ticket(ticket)["queue"]["mode"], "normal")

    def test_active_return_does_not_kill_or_replay(self):
        self.mode="hold"
        self.start_gateway(launch=True)
        ticket=self.new("Current turn",manual=False)
        self.wait_for("active",lambda:self.ticket(ticket)["sessions"])
        self.ok(self.edit(ticket,"returnManual"))
        self.assertEqual(self.ticket(ticket)["card"]["running"],1)
        self.assertEqual(self.ticket(ticket)["queue"]["mode"],"manual")
        self.ok(self.edit(ticket,"auto"))
        (self.directory/"deliver").touch()
        self.wait_for("result",lambda:self.ticket(ticket)["state"]=="delivered")
        self.assertEqual(self.ticket(ticket)["queue"]["mode"],"waiting")
        (self.directory/"release").touch()
        self.wait_for("clean exit",lambda:not self.ticket(ticket)["card"]["running"])
        self.assertEqual(self.ticket(ticket)["queue"]["mode"],"waiting")

    def test_finish_and_new_request_only_after_confirmed_exit(self):
        ticket=self.staged("First")
        before=self.ticket(ticket)
        self.ok(self.edit(ticket,"finish"))
        t=self.ticket(ticket)
        self.assertIsNotNone(t["queue"]["finished"])
        self.assertEqual(t["card"]["running"],1)
        self.assertIsNone(t["delivery"]["decision"])
        self.assertEqual(self.edit(ticket,"finish",revision=before["revision"]).status,409)
        self.ok(self.edit(ticket,"continue",text="Second only"))
        self.assertTrue(self.ticket(ticket)["queue"]["next"])
        self.assertEqual(self.edit(ticket,"continue",text="Duplicate").status,409)
        (self.directory/"release").touch()
        self.wait_for("second result",lambda:self.ticket(ticket).get("delivery",{}).get("id")!=before["delivery"]["id"])
        t=self.ticket(ticket)
        self.assertEqual(t["instruction"],"Second only")
        self.assertEqual(len(self.snapshot()),1)
        self.assertEqual(len(t["sessions"]),2)
        self.assertIsNone(t["queue"]["finished"])
        self.assertFalse(t["queue"]["next"])
        self.wait_for("exit",lambda: not self.ticket(ticket)["card"]["running"])

    def test_finish_unsent_work_does_not_start_it(self):
        self.start_gateway(launch=True)
        t=self.new("Old request")
        self.ok(self.edit(t,"finish"))
        self.assertIsNotNone(self.ticket(t)["queue"]["finished"])
        self.assertIsNone(self.ticket(t)["card"]["blocked"])
        self.ok(self.edit(t,"continue",text="Replacement"))
        self.wait_for("new worker",lambda:self.ticket(t)["state"]=="delivered")
        self.assertEqual(self.ticket(t)["instruction"],"Replacement")
        self.assertEqual(len(self.ticket(t)["sessions"]),1)
        (self.directory/"release").touch()
        self.wait_for("exit",lambda: not self.ticket(t)["card"]["running"])

    def test_only_fresh_turn_restarts_a_manual_session(self):
        self.start_gateway()
        ref=self.bind(activation="manual")
        ticket=ref["ticketId"]
        self.ok(self.edit(ticket,"finish"))
        self.assertEqual(self.send(ref,node="stale").status,409)
        target=self.ok(request(self.url,"/v2/session/turn-target",self.control,ref))
        self.assertTrue(target["ended"])
        self.ok(self.send(ref,node="fresh",epoch=target["epoch"]))
        self.assertEqual(self.ticket(ticket)["state"],"active")
        self.assertIsNone(self.ticket(ticket)["queue"]["finished"])
        self.ok(self.edit(ticket,"finish"))
        self.assertEqual(self.send(ref,node="other",epoch=target["epoch"]).status,409)

    def test_legacy_stop_cannot_replay_a_pending_question(self):
        self.start_gateway(launch=True,gateway=self.previous)
        ref=self.bind()
        ticket=ref["ticketId"]
        self.ok(self.report(ref,"question",questionId="old",kind="discussion",nodeId="old",summary="old"))
        self.ok(self.invoke(ticket,"stop"))
        self.ok(self.report(ref,"inactive"))
        self.kill_gateway()
        self.start_gateway(launch=True)
        self.assertEqual(self.migration_history()[-1][0],21)
        self.ok(self.edit(ticket,"continue",text="Fresh instruction"))
        self.wait_for("new delivery",lambda:self.ticket(ticket)["state"]=="delivered")
        self.assertEqual(self.by_session(ticket)[ref["sessionId"]]["questions"],[])
        (self.directory/"release").touch()
        self.wait_for("exit",lambda: not self.ticket(ticket)["card"]["running"])

    def test_settings_are_atomic_and_check_launch_identity(self):
        self.start_gateway(launch=True)
        prev=self.options()
        other=self.project/"other"
        other.mkdir()
        base=dict(instance=prev["instance"],revision=prev["revision"],
                  expectedConfig=prev["configStamp"],cwd=str(other),idleMinutes=0)
        for bad in (dict(cwd=str(other/"missing")),dict(idleMinutes=1441),dict(expectedConfig="wrong")):
            self.assertIn(self.post("settings",{**base,**bad}).status,(409,422))
            self.assertEqual(self.options(),prev)
        result=self.ok(self.post("settings",base))
        self.assertEqual((result["cwd"],result["idleMinutes"],result["revision"]),(str(other),0,prev["revision"]+1))
        self.assertEqual(self.post("settings",base).status,409)
        self.assertEqual(self.options(),result)

    def test_display_name_survives_long_history_without_rewriting_the_request(self):
        import json
        self.start_gateway(launch=True)
        tid=self.new("帮我处理一下，商城订单导出需要增加退款状态，请保留列顺序")
        before=self.ticket(tid)
        with closing(sqlite3.connect(self.db_path)) as db:
            for i in range(24):
                facts={"request":before["text"],"display":{"title":"退款字段补全" if not i else "另一次工作","goal":"过期目标"}}
                run="round-"+str(i)
                db.execute("INSERT INTO runs(token,ticket_id,role,state) VALUES(?,?,'router','done')",[run,tid])
                db.execute("INSERT INTO route_rounds(ticket,run,started,finished,facts) VALUES(?,?,0,1,?)",[tid,run,json.dumps(facts)])
            db.commit()
        card=self.ticket(tid)
        self.assertEqual(card["displayTitle"],"退款字段补全")
        self.assertIsNone(card["displayGoal"])
        self.assertEqual(card["title"],before["title"])
        self.assertEqual(self.history("board",search="退款字段补全")["tickets"][0]["id"],tid)
        self.assertFalse(self.observations("board-router"))

    def test_display_does_not_rewrite_original_or_scope(self):
        self.start_gateway(launch=True)
        raw="帮我检查订单导出失败，OPS-51 只调研，不改代码。"
        t=self.new(raw)
        row=self.ticket(t)
        self.assertTrue(row["displayTitle"].startswith("OPS-51 检查订单导出失败"),row)
        self.assertEqual((row["text"],row["title"],row["instruction"]),(raw,raw,raw))
        self.assertFalse(self.observations("board-router"))
        self.assertEqual(row["card"]["running"],0)

    def test_idle_timeout_persists_and_is_versioned(self):
        self.start_gateway()
        before=self.options()
        self.assertEqual(before["idleMinutes"],10)
        def change(m,settings=before):
            return self.post("settings",dict(instance=settings["instance"],revision=settings["revision"],idleMinutes=m))
        self.assertEqual(change(1441).status,422)
        off=self.ok(change(0))
        self.assertEqual(change(7).status,409)
        self.assertIsNone(off["cwd"])
        self.ok(change(7,off))
        self.kill_gateway()
        self.start_gateway()
        self.assertEqual(self.options()["idleMinutes"],7)


if __name__=="__main__":
    Backlog.gateway=Path(sys.argv[1]).resolve(strict=True)
    Backlog.previous=Path(sys.argv[2]).resolve(strict=True)
    cases=[Backlog(name) for name in Backlog.__dict__ if name.startswith("test_")]
    sys.exit(not unittest.TextTestRunner(verbosity=2).run(unittest.TestSuite(cases)).wasSuccessful())
