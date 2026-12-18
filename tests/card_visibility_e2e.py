"""Exercise card placement, repeated operations and session lifetimes in isolated databases."""
import sqlite3
import sys
import unittest
from pathlib import Path
from uuid import uuid4
from board_tasks_e2e import BoardTasks
from gateway_e2e import GatewayE2E, request


class CardLifecycle(BoardTasks):
    def invoke(self, ticket, verb, data=None, token=None):
        return request(self.url, f"/v2/tickets/{ticket}/{verb}", token or self.control, data or {})

    def history(self, view, **kw):
        return self.ok(self.post("history", {"view": view, **kw}))

    def lookup(self, ticket):
        return self.history("board", ticketId=ticket)["tickets"][0]

    def move(self, ticket, action, **fields):
        return self.invoke(
            ticket,
            "visibility",
            dict(
                {
                    "eventId": str(uuid4()),
                    "action": action,
                    "revision": self.lookup(ticket)["revision"],
                },
                **fields,
            ),
        )

    def approve(self, tid):
        t = self.ticket(tid)
        self.ok(self.post("review", {"ticketId": tid, "eventId": str(uuid4()),
                     "action": "accept", "revision": t["revision"], "delivery": t["delivery"]["id"]}))

    def test_archive_trash_restore_guard_and_duplicate(self):
        self.start_gateway()
        manual = self.bind()
        ticket = manual["ticketId"]
        self.assertEqual(self.move(ticket, "archive").status, 409)
        self.ok(self.report(manual, "deliver", summary="Synthetic delivery"))
        self.assertEqual(self.move(ticket, "archive").status, 409)
        self.approve(ticket)
        before = self.ticket(ticket)
        data = {"eventId": "first-move", "action": "archive", "revision": before["revision"]}
        self.assertEqual(self.invoke(ticket, "visibility", data, self.source).status, 403)
        self.assertEqual(self.post("history", {"view": "archived"}, self.source).status, 403)
        archived = self.ok(self.invoke(ticket, "visibility", data))
        self.assertEqual(self.snapshot(), [])
        item = self.history("archived", search="manual")["tickets"][0]
        self.assertEqual(item["state"], "delivered")
        self.assertEqual(item["card"]["location"], "archived")
        self.assertEqual(item["sessions"], before["sessions"])
        self.assertEqual(
            self.invoke(ticket, "tags", {"revision": before["tagsRevision"], "tags": ["x"]}).status, 409
        )
        self.assertEqual(self.invoke(ticket, "stop").status, 409)
        self.assertEqual(
            request(
                self.url,
                "/v2/session/bind",
                self.control,
                {**manual, "sessionId": str(uuid4()), "cwd": str(self.project)},
            ).status,
            409,
        )
        self.assertEqual(self.move(ticket, "trash", revision=before["revision"]).status, 409)
        self.assertEqual(self.move(ticket, "trash", eventId=data["eventId"]).status, 409)
        self.ok(self.move(ticket, "trash"))
        self.assertEqual(self.history("trash")["tickets"][0]["card"]["trashOrigin"], "archived")
        self.kill_gateway()
        self.start_gateway()
        self.assertEqual(self.ok(self.invoke(ticket, "visibility", data)), archived)
        self.assertEqual(self.lookup(ticket)["card"]["location"], "trash")
        self.assertEqual(self.ok(self.move(ticket, "restore"))["location"], "archived")
        self.assertEqual(self.ok(self.move(ticket, "restore"))["location"], "board")
        self.assertEqual(self.ticket(ticket)["state"], "delivered")
        self.assertEqual(self.ticket(ticket)["decisionRevision"], before["decisionRevision"])

    def test_explicit_reselect_can_confirm_recreated_folder(self):
        self.start_gateway()
        original = self.project / "demo"
        original.mkdir()
        before = self.ok(self.change(original))
        original.rename(self.project / "previous")
        original.mkdir()
        self.assertEqual(self.post("submit", self.submission(before)).status, 409)
        after = self.ok(self.change(original, before))
        self.assertGreater(after["revision"], before["revision"])
        self.assertEqual(self.post("submit", self.submission(after)).status, 202)

    def test_cancel_never_reserved_only_and_keep_receipts(self):
        self.start_gateway()
        cfg = self.ok(self.change(self.project))
        self.assertEqual(self.ok(self.change(self.project, cfg))["revision"], cfg["revision"])
        data = self.submission(cfg)
        receipt = self.ok(self.post("submit", data))
        ticket = receipt["ticketId"]
        self.assertTrue(self.ticket(ticket)["card"]["canCancel"])
        self.assertTrue(self.ticket(ticket)["card"]["resumeBlocked"])
        for bad in ("archive", "trash", "restore"):
            self.assertEqual(self.move(ticket, bad).status, 409)
        self.ok(self.move(ticket, "cancel"))
        self.assertEqual(self.ok(self.post("submit", data)), receipt)
        self.assertEqual(self.snapshot(), [])
        self.assertEqual(self.lookup(ticket)["state"], "stopped")
        self.kill_gateway()
        self.start_gateway(launch=True)
        self.ok(self.move(ticket, "restore"))
        self.assertEqual(self.ticket(ticket)["state"], "stopped")
        self.assertFalse(self.ticket(ticket)["card"]["canCancel"])
        another = self.ok(self.post("submit", self.submission(self.options())))["ticketId"]
        self.wait_for("dispatched and delivered", lambda: self.ticket(another)["state"] == "delivered")
        self.assertEqual(self.move(another, "cancel").status, 409)
        self.assertEqual(len(self.observations("board-router")), 1)

    def test_manual_stopped_preserves_historical_question(self):
        self.start_gateway()
        session = self.bind()
        ticket = session["ticketId"]
        self.ok(
            self.report(
                session,
                "question",
                kind="discussion",
                questionId=str(uuid4()),
                summary="Choose a colour",
            )
        )
        self.assertEqual(self.ticket(ticket)["card"]["running"], 0)
        self.assertEqual(self.move(ticket, "trash").status, 409)
        self.ok(self.invoke(ticket, "stop"))
        self.ok(self.move(ticket, "trash"))
        self.assertEqual(
            self.lookup(ticket)["sessions"][0]["questions"][0]["summary"], "Choose a colour"
        )
        self.assertEqual(self.ok(self.move(ticket, "restore"))["location"], "board")
        self.assertEqual(self.ticket(ticket)["state"], "stopped")

    def test_resource_holds_and_uncertain_runs(self):
        self.start_gateway()
        ticket = self.ok(self.inbox("hold"))["ticketId"]
        self.ok(self.invoke(ticket, "stop"))
        with sqlite3.connect(self.db_path) as db:
            db.execute(
                "INSERT INTO runs(token,ticket_id,role,state) VALUES('synthetic',?,'worker','unknown')",
                [ticket],
            )
            db.execute(
                "INSERT INTO run_effect_claims VALUES('worktree','test','synthetic','uncertain')"
            )
        self.assertEqual(self.move(ticket, "archive").status, 409)
        self.assertEqual(self.ticket(ticket)["card"]["unknown"], 1)
        self.assertFalse(self.ticket(ticket)["card"]["canReconcile"])
        with sqlite3.connect(self.db_path) as db:
            db.execute("UPDATE runs SET state='done' WHERE token='synthetic'")
        self.assertEqual(self.move(ticket, "trash").status, 409)
        self.assertTrue(self.ticket(ticket)["card"]["canReconcile"])
        self.ok(
            self.invoke(
                ticket,
                "reconcile-effects",
                {
                    "evidence": "Checked synthetic directory.",
                    "revision": self.ticket(ticket)["revision"],
                },
            )
        )
        self.ok(self.move(ticket, "archive"))
        self.assertEqual(self.history("archived", search="id-001")["views"]["archived"], 1)
        self.assertEqual(self.ok(self.inbox("hold"))["ticketId"], ticket)
        self.assertEqual(self.snapshot(), [])

    def test_old_revision_and_previous_run_do_not_cancel_a_queue(self):
        self.start_gateway()
        cfg = self.ok(self.change(self.project))
        ticket = self.ok(self.post("submit", self.submission(cfg)))["ticketId"]
        with sqlite3.connect(self.db_path) as db:
            db.execute(
                "INSERT INTO runs(token,ticket_id,role,state) VALUES('old',?,'router','done')", [ticket]
            )
        self.assertFalse(self.lookup(ticket)["card"]["canCancel"])
        self.assertEqual(self.move(ticket, "cancel").status, 409)
        self.assertEqual(self.ticket(ticket)["state"], "queued")
        self.assertEqual(self.move(ticket, "purge").status, 422)

    def test_delivered_but_still_running_must_wait(self):
        self.start_gateway()
        src = self.bind()
        ticket = src["ticketId"]
        self.ok(self.report(src, "deliver", summary="Output sent before exit"))
        with sqlite3.connect(self.db_path) as db:
            db.execute(
                "INSERT INTO runs(token,ticket_id,role,state) VALUES('finishing',?,'worker','active')",
                [ticket],
            )
        self.assertEqual(self.move(ticket, "archive").status, 409)
        with sqlite3.connect(self.db_path) as db:
            db.execute("UPDATE runs SET state='done' WHERE token='finishing'")
            db.execute(
                "INSERT INTO run_effect_claims VALUES('worktree','demo','finishing','uncertain')"
            )
        self.assertEqual(self.move(ticket, "archive").status, 409)
        item = self.ticket(ticket)
        self.assertTrue(item["card"]["canReconcile"])
        self.ok(
            self.invoke(
                ticket,
                "reconcile-effects",
                {"revision": item["revision"], "evidence": "Checked after exit"},
            )
        )
        self.assertEqual(self.ticket(ticket)["state"], "delivered")
        self.assertEqual(self.move(ticket, "archive").status, 409)
        self.approve(ticket)
        self.ok(self.move(ticket, "archive"))

    def test_pagination_exact_id_and_query(self):
        self.start_gateway()
        ids = []
        for n in range(42):
            ticket = self.ok(self.inbox("page-" + str(n), "单元测试 %03d" % n))["ticketId"]
            self.ok(self.invoke(ticket, "stop"))
            self.ok(self.move(ticket, "archive"))
            ids.append(ticket)
        first = self.history("archived")
        more = self.history("archived", before=first["views"]["next"])
        self.assertEqual([c["id"] for c in first["tickets"] + more["tickets"]], list(reversed(ids)))
        self.assertIsNone(more["views"]["next"])
        self.assertEqual(len(self.history("archived", search="测试 001")["tickets"]), 1)
        self.assertEqual(self.history("archived", search=ids[0])["tickets"][0]["id"], ids[0])
        self.assertFalse(self.history("trash")["tickets"])

    def test_upgrade_from_v14(self):
        self.start_gateway(gateway=self.previous)
        cfg = self.ok(self.change(self.project))
        data = self.submission(cfg)
        receipt = self.ok(self.post("submit", data))
        ticket = receipt["ticketId"]
        manual = self.bind()
        self.ok(self.report(manual, "deliver", summary="Synthetic v14 delivery"))
        self.kill_gateway()
        self.assertEqual(self.migration_history()[-1][0], 14)
        self.start_gateway()
        self.assertEqual(self.migration_history()[-1][0], 22)
        self.assertEqual(self.ok(self.post("submit", data)), receipt)
        self.assertEqual(self.options(),dict(cfg,idleMinutes=10))
        self.assertTrue(self.ticket(ticket)["card"]["firstStart"])
        self.assertTrue(self.ticket(ticket)["paused"])
        self.assertEqual(self.ticket(manual["ticketId"])["state"], "delivered")
        self.assertTrue(all(t["card"]["location"] == "board" for t in self.snapshot()))
        self.kill_gateway()
        self.spawn_gateway(gateway=self.previous)
        self.assertNotEqual(self.process.wait(timeout=6), 0)
        self.start_gateway()
        self.assertEqual(len(self.snapshot()), 2)

    def test_waiting_worker_pause_exit_and_slot(self):
        self.launch_config = lambda: GatewayE2E.launch_config(self)
        self.set_policy("research")
        self.start_gateway(launch=True)
        first = self.ok(self.inbox("discussion"))["ticketId"]
        self.wait_for("question", lambda: self.observations("worker"))
        item = self.ticket(first)
        self.assertEqual(item["card"]["running"], 1)
        self.ok(self.invoke(first, "execution-gate", {"paused": True, "revision": item["revision"]}))
        self.assertEqual(self.ticket(first)["card"]["running"], 1)
        self.assertEqual(self.move(first, "archive").status, 409)
        (self.directory / "shutdown").touch()
        self.wait_for("worker ended", lambda: self.ticket(first)["card"]["running"] == 0)
        ended = self.ticket(first)
        self.assertFalse(ended["sessions"][0]["active"])
        self.assertEqual(ended["state"], "unknown")
        self.assertEqual(ended["sessions"][0]["questions"][0]["kind"], "discussion")
        self.assertEqual(self.history("board")["executionLimit"]["occupied"], 0)
        self.assertEqual(self.move(first, "archive").status, 409)


if __name__ == "__main__":
    CardLifecycle.gateway = Path(sys.argv[1]).resolve(strict=True)
    CardLifecycle.previous = Path(sys.argv[2]).resolve(strict=True) if len(sys.argv) > 2 else None
    cases = [
        CardLifecycle(k)
        for k in CardLifecycle.__dict__
        if k.startswith("test_") and (CardLifecycle.previous or k != "test_upgrade_from_v14")
    ]
    sys.exit(not unittest.TextTestRunner(verbosity=2).run(unittest.TestSuite(cases)).wasSuccessful())
