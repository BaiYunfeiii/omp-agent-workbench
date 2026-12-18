"""Conversation transitions use only temporary fixtures and synthetic nodes."""
import sqlite3
import sys
import unittest
from contextlib import closing
from pathlib import Path
from uuid import uuid4

from gateway_e2e import request
from owner_review_e2e import Review


class Conversation(Review):
    def send(self, ref, token=None, node="new-user", **extra):
        return request(self.url, "/v2/session/turn", token or self.control, dict(ref, node=node, **extra))

    def test_only_the_exact_discussion_is_answered(self):
        self.start_gateway()
        a = self.bind()
        b = self.bind(ticket_id=a["ticketId"])
        for who, key in [(a, "first"), (b, "second")]:
            self.ok(
                self.report(
                    who, "question", questionId=key, kind="discussion", nodeId="n" + key, summary=key
                )
            )
        args = dict(question="first", version=1, anchor="nfirst")
        self.assertEqual(self.send(a, self.source, **args).status, 403)
        self.assertEqual(self.send(b, **args).status, 409)
        self.assertEqual(self.send(a, **dict(args, anchor="wrong")).status, 409)
        self.assertEqual(self.send(a, **dict(args, version=2)).status, 409)
        self.assertEqual(self.send(dict(a, instanceId="stale"), **args).status, 409)
        self.ok(self.send(a, **args))
        self.ok(self.send(a, **args))
        self.assertEqual(self.send(a, **dict(args, version=2)).status, 409)
        pending = self.by_session(a["ticketId"])
        self.assertEqual(pending[a["sessionId"]]["questions"], [])
        self.assertEqual(pending[b["sessionId"]]["questions"][0]["id"], "second")

    def test_cannot_answer_approval_as_text(self):
        self.start_gateway()
        a = self.bind()
        self.ok(
            self.report(
                a, "question", questionId="approval", nodeId="n1", kind="approval", summary="permission"
            )
        )
        self.assertEqual(self.send(a, question="approval", anchor="n1", version=1).status, 409)
        self.assertEqual(len(self.ticket(a["ticketId"])["sessions"][0]["questions"]), 1)

    def test_manual_revision_keeps_old_acceptance_and_rejects_stale_click(self):
        self.start_gateway()
        a = self.bind()
        tid = a["ticketId"]
        b = self.bind(ticket_id=tid)
        self.ok(self.report(a, "deliver", summary="V1"))
        accept = self.command(tid, "accept")
        self.ok(self.post("review", accept))
        self.assertEqual(self.send(b, delivery=accept["delivery"]).status, 409)
        self.assertEqual(self.send(a, delivery=accept["delivery"] + 1).status, 409)
        self.ok(self.send(a, delivery=accept["delivery"]))
        self.ok(self.send(a, delivery=accept["delivery"]))
        self.assertEqual(self.ticket(tid)["state"], "active")
        self.ok(self.report(a, "deliver", summary="V2"))
        self.assertEqual(self.post("review", dict(accept, eventId="stale-click")).status, 409)
        self.ok(self.send(a, delivery=accept["delivery"]))
        self.assertIsNone(self.ticket(tid)["delivery"]["decision"])
        self.assertEqual([x["decision"] for x in self.ok(self.query(tid))["history"]], [None, "accept"])
        self.assertEqual(len(self.snapshot()), 1)

    def test_worker_cannot_accept_or_replay_newer_delivery(self):
        tid = self.staged()
        t = self.ticket(tid)
        s = t["sessions"][0]
        with closing(sqlite3.connect(self.db_path)) as con:
            token = con.execute("SELECT token FROM runs WHERE role='worker'").fetchone()[0]
        ref = dict(ticketId=tid, sessionId=s["id"], instanceId=s["instance"])
        command = self.command(tid, "acceptExit", instance=s["instance"])
        self.assertIn(self.post("review", command, token).status, (401, 403))
        self.assertEqual(self.send(ref, delivery=t["delivery"]["id"]).status, 403)
        # This fake worker has no authenticated OMP mailbox or matching user entry.
        self.assertEqual(self.send(ref, token, delivery=t["delivery"]["id"]).status, 403)
        self.assertEqual(self.ticket(tid)["state"], "delivered")
        self.assertIsNone(self.ticket(tid)["delivery"]["decision"])
        (self.directory / "shutdown").touch()
        self.wait_for("test worker exit", lambda: not self.ticket(tid)["card"]["running"])

    def legacy_card(self):
        import hashlib
        import json

        # Seed the public v18 schema. No program or model is launched by this fixture.
        self.start_gateway(gateway=self.previous)
        journal = self.project / "session.jsonl"
        exit_row = '{"type":"custom","customType":"session_exit","data":{"kind":"normal"}}\n'
        journal.write_bytes(exit_row.encode())
        ref = self.bind(session_file=journal)
        tid = ref["ticketId"]
        self.ok(self.report(ref, "deliver", summary="Original"))
        self.ok(self.post("review", self.command(tid, "accept")))
        self.kill_gateway()
        extension = self.directory / "workbench.ts"
        extension.write_text("// omp-workbench-terminal-v1", encoding="utf8")
        self.launch_config = lambda: {
            "cwd": str(self.project),
            "worker": [sys.executable],
            "ompRouter": [sys.executable],
            "boardWorker": [sys.executable, "--extension", str(extension)],
        }
        digest = hashlib.sha256(json.dumps(self.launch_config()).encode()).hexdigest()
        with closing(sqlite3.connect(self.db_path)) as db:
            db.execute(
                "INSERT INTO runs(token,ticket_id,role,state) VALUES('legacy',?,'worker','done')", [tid]
            )
            db.execute("UPDATE sessions SET run='legacy',seen=-1 WHERE ticket_id=?", [tid])
            db.execute(
                "INSERT INTO worker_info(run,source,config_key,limited,approval,submitted) VALUES('legacy','boardWorker',?,0,'inherit',1)",
                [digest],
            )
            db.execute("INSERT INTO board_submissions VALUES('old','{}','{}',?)", [tid])
            db.execute(
                "INSERT INTO board_targets(ticket_id,event_id,cwd,location_key,config_key,request_text) VALUES(?,'old',?,'test',?,'test')",
                [tid, str(self.project), digest],
            )
            db.commit()
        self.start_gateway(launch=True)
        card = self.ticket(tid)
        self.assertEqual(card["reopen"], ref["sessionId"])
        return tid,dict(ref,revision=card["revision"]),journal,exit_row

    def test_legacy_board_file_needs_owner_confirmation_and_matching_digest(self):
        import hashlib
        tid,args,journal,exit_row=self.legacy_card()
        self.assertEqual(self.post("reopen", args, self.source).status, 403)
        result = self.ok(self.post("reopen", args))
        self.assertEqual(result["confirmDigest"], hashlib.sha256(journal.read_bytes()).hexdigest())
        self.assertNotIn("opened", result)
        journal.write_bytes((exit_row + exit_row).encode())
        changed = self.ok(self.post("reopen", dict(args, confirmedDigest=result["confirmDigest"])))
        self.assertNotEqual(changed["confirmDigest"], result["confirmDigest"])
        self.assertEqual(self.ticket(tid)["delivery"]["decision"], "accept")
        self.assertFalse(self.ticket(tid)["card"]["running"])
        with closing(sqlite3.connect(self.db_path)) as db:
            db.execute(
                "UPDATE worker_info SET journal_digest=? WHERE run='legacy'", [result["confirmDigest"]]
            )
            db.commit()
        self.assertEqual(self.post("reopen", args).status, 409)
        self.assertEqual(self.ticket(tid)["delivery"]["decision"], "accept")

    def test_exact_open_diagnostic_and_redacted_history(self):
        import json,hashlib
        tid,args,journal,exit_row=self.legacy_card()
        def history():
            return self.ok(request(self.url, "/v2/tickets/"+tid+"/diagnostics", self.control))["attempts"]
        def refused(code,**extra):
            res=self.post("reopen",dict(args,**extra))
            self.assertEqual(res.status,409,res.body)
            report=res.body["diagnostic"]
            if code in ("journal_missing","journal_changed"):
                self.assertEqual(res.body["localFile"],str(journal))
            self.assertNotIn("localFile",report)
            self.assertEqual(report["open"]["code"],code)
            self.assertEqual(report["open"]["httpStatus"],409)
            self.assertEqual(report["component"],"session_open")
            self.assertNotIn(str(self.project),json.dumps(report,ensure_ascii=False))
            self.assertNotIn("DO_NOT_LOG",str(report))
            return report
        self.assertEqual(self.post("reopen",args,self.source).status,403)
        self.assertNotIn("diagnostic",self.post("reopen",dict(args,sessionId="wrong")).body)
        self.assertEqual(history(),[])
        first=refused("ticket_changed",revision=0)
        self.assertIn("currentRevision=",first["open"]["fact"])
        journal.write_text("DO_NOT_LOG",encoding="utf8")
        broken=refused("journal_json")
        journal.write_text('{"type":"message","text":"DO_NOT_LOG"}',encoding="utf8")
        refused("exit_unverified")
        journal.write_text('{"customType":"session_exit","data":{"kind":"normal","pendingToolCalls":[1]}}',encoding="utf8")
        refused("pending_tools")
        journal.write_bytes(exit_row.encode())
        with closing(sqlite3.connect(self.db_path)) as db:
            db.execute("UPDATE worker_info SET journal_digest=? WHERE run='legacy'",["3"*64])
            db.commit()
        mismatch=refused("journal_changed")
        self.assertNotIn("3"*64,str(mismatch))
        with closing(sqlite3.connect(self.db_path)) as db:
            db.execute("UPDATE worker_info SET journal_digest=? WHERE run='legacy'",[hashlib.sha256(journal.read_bytes()).hexdigest()])
            db.commit()
        refused("directory_changed")
        journal.rename(self.project/"moved.jsonl")
        latest=refused("journal_missing")
        self.assertEqual(latest["osError"],2)
        self.assertEqual(history()[0],latest)
        self.assertIn(first,history())
        self.assertIn(broken,history())
        self.assertEqual(len({item["diagnosticId"] for item in history()}),len(history()))
        self.assertFalse(self.ticket(tid).get("currentError"))
        self.assertEqual(self.ticket(tid)["revision"],args["revision"])
        self.assertFalse(self.ticket(tid)["card"]["running"])
        with closing(sqlite3.connect(self.db_path)) as db:
            db.execute("CREATE TRIGGER no_history BEFORE INSERT ON run_diagnostics BEGIN SELECT RAISE(ABORT, 'DO_NOT_LOG'); END;")
            db.commit()
        failed_write=refused("journal_missing")
        self.assertNotEqual(failed_write["diagnosticId"],history()[0]["diagnosticId"])
        path=self.directory/"logs"/"workbench.jsonl"
        self.wait_for("exact fallback error",lambda:path.is_file() and failed_write["diagnosticId"] in path.read_text(encoding="utf8"))
        content=path.read_text(encoding="utf8")
        for secret in ("DO_NOT_LOG", self.control, args["sessionId"], "session.jsonl", "3"*64):
            self.assertNotIn(secret,content)

    def test_question_target_changes_during_open(self):
        # Simulate replacement after target resolution, before the launcher's
        # success reply. Only the test-owned temporary database is accessible.
        config=self.launch_config()
        config["activation"]=[sys.executable, "-c", """
import sqlite3,sys,json
json.load(sys.stdin)
with sqlite3.connect(sys.argv[1]) as db:
    db.execute("UPDATE sessions SET instance='replacement'")
print(json.dumps({"status":"attached"}))
""",str(self.db_path)]
        self.launch_config=lambda:config
        self.start_gateway(launch=True)
        ref=self.bind(activation="synthetic")
        self.ok(self.report(ref,"question",questionId="sample",nodeId="branch",kind="discussion",summary="sample"))
        question=self.ticket(ref["ticketId"])["sessions"][0]["questions"][0]
        changed=self.open_question(question,ref)
        self.assertEqual(changed.status,409,changed.body)
        report=changed.body["diagnostic"]
        self.assertEqual(report["open"]["code"],"ticket_changed")
        self.assertEqual(report["open"]["endpoint"],"question")
        self.assertEqual(len(self.ticket(ref["ticketId"])["sessions"][0]["questions"]),1)

    def test_migrate_v18_without_reopening_completed_work(self):
        self.start_gateway(gateway=self.previous)
        a = self.bind()
        tid = a["ticketId"]
        self.ok(self.report(a, "deliver", summary="Original version"))
        self.ok(self.post("review", self.command(tid, "accept")))
        self.kill_gateway()
        self.assertEqual(self.migration_history()[-1][0], 18)
        self.start_gateway()
        self.assertEqual(self.migration_history()[-1][0], 22)
        self.assertEqual(self.ticket(tid)["delivery"]["decision"], "accept")
        self.assertNotIn("reopen", self.ticket(tid))
        self.assertEqual(len(self.ok(self.query(tid))["history"]), 1)
        self.kill_gateway()
        self.spawn_gateway(gateway=self.previous)
        self.assertNotEqual(self.process.wait(timeout=6), 0)


if __name__ == "__main__":
    Conversation.gateway = Path(sys.argv[1]).resolve(strict=True)
    Conversation.previous = Path(sys.argv[2]).resolve(strict=True)
    cases = [Conversation(name) for name in Conversation.__dict__ if name.startswith("test_")]
    sys.exit(not unittest.TextTestRunner(verbosity=2).run(unittest.TestSuite(cases)).wasSuccessful())
