"""End-to-end owner decisions against temporary projects and a cooperative test Worker."""
import socket
import os
import sys
import sqlite3
import time
import unittest
from pathlib import Path
from uuid import uuid4

from card_visibility_e2e import CardLifecycle
from gateway_e2e import request


def worker(root, mode):
    url = os.environ["OMP_WORKBENCH_URL"]
    ref = dict(ticketId=os.environ["OMP_WORKBENCH_TICKET"], sessionId=str(uuid4()), instanceId=str(uuid4()))
    link = request(
        url,
        "/v2/board/claim",
        os.environ["OMP_WORKBENCH_CLAIM"],
        {**ref, "cwd": str(Path.cwd()), "sessionFile": str(root / f"{ref['sessionId']}.jsonl")},
    )
    assert link.status == 200, link.body
    token = link.body["token"]
    status = "job" if mode == "busy" else "idle"
    sample = {**ref, "tools": ["read", "grep"], "activity": status}

    def call(api, body):
        result = request(url, "/v2/session/" + api, token, body)
        assert result.status // 100 == 2, result.body
        return result.body

    call("capabilities", sample)
    if mode == "clean":
        (root / f"{ref['sessionId']}.jsonl").write_text(
            '{"type":"custom","customType":"session_exit","data":{"kind":"normal"}}\n',encoding="utf-8")
        return
    if mode == "hold":
        deadline = time.monotonic() + 16
        while (
            not (root / "deliver").exists()
            and not (root / "shutdown").exists()
            and time.monotonic() < deadline
        ):
            time.sleep(0.05)
    call("report", {**ref, "operation": {"reply": "reply", "legacy":"deliver"}.get(mode, "release"), "summary": "Submitted result"})
    deadline = time.monotonic() + 23
    while time.monotonic() < deadline and not (root / "shutdown").exists():
        if (root / "release").exists():
            if mode == "error":
                raise SystemExit(11)
            answer = call("capabilities", {**sample, "activity": "idle"})
            if answer["exit"]:
                return
        time.sleep(0.08)


class Review(CardLifecycle):
    mode = "idle"
    previous = None

    def launch_config(self):
        return {
            **super().launch_config(),
            "boardInheritApproval": True,
            "boardWorker": [
                sys.executable,
                "-B",
                str(Path(__file__).resolve()),
                "--worker",
                str(self.directory),
                self.mode,
            ],
        }

    def start_task(self, text="Test with a staged delivery", **options):
        data = self.submission(self.options())
        data.update(text=text, **options)
        return self.ok(self.post("submit", data))["ticketId"]

    def staged(self, text="Test with a staged delivery"):
        self.start_gateway(launch=True)
        tid = self.start_task(text)
        self.wait_for("submitted", lambda: self.ticket(tid)["state"] == "delivered")
        return tid

    def query(self, tid, token=None):
        return request(self.url, f"/v2/tickets/{tid}/inspection", token or self.control)

    def shared_project(self, **claims):
        config = self.launch_config()
        config["projects"] = {
            "demo": dict(cwd=str(self.project), developmentWorker=config["worker"], **claims)
        }
        self.launch_config = lambda: config

    def two_slots(self):
        path = "/v2/execution-limit"
        rev = self.ok(request(self.url, path, self.control))["revision"]
        self.ok(request(self.url, path, self.control, {"limit": 2, "revision": rev}))

    def finish_workers(self):
        (self.directory / "shutdown").touch()
        self.wait_for("fixture workers exited", lambda: all(not t["card"]["running"] for t in self.snapshot()))

    def test_same_directory_runs_two_board_sessions_but_not_a_third(self):
        self.mode = "hold"
        self.start_gateway(launch=True)
        self.two_slots()
        first = self.start_task("Trace a failed order")
        second = self.start_task("Check a missing account")
        for tid in (first, second):
            self.wait_for("both workers bound", lambda: self.ticket(tid)["sessions"])
        a, b = self.ticket(first), self.ticket(second)
        self.assertNotEqual(a["sessions"][0]["id"], b["sessions"][0]["id"])
        for card in (a, b):
            self.assertEqual(card["workingDirectory"], str(self.project))
            self.assertEqual(card["resourceClaims"], [])
            self.assertEqual(card["card"]["running"], 1)
        third = self.start_task("Review logs")
        self.assertEqual(self.ticket(third)["state"], "queued")
        self.assertEqual(self.ticket(third)["card"]["running"], 0)
        (self.directory / "shutdown").touch()
        self.wait_for("third task starts when capacity frees", lambda: self.ticket(third)["sessions"])
        self.finish_workers()

    def test_project_and_git_root_do_not_serialize_board_workers(self):
        self.shared_project(environmentClaim="test-only")
        (self.project / ".git").mkdir()
        subfolder = self.project / "client"
        subfolder.mkdir()
        first = self.staged("Check service")
        self.two_slots()
        self.ok(self.change(subfolder))
        second = self.start_task("Check UI")
        self.wait_for("second result", lambda: self.ticket(second)["state"] == "delivered")
        for tid in (first, second):
            card = self.ticket(tid)
            self.assertEqual(card["projectId"], "demo")
            self.assertEqual(card["resourceClaims"], [])
            self.assertEqual(card["card"]["running"], 1)
        self.finish_workers()

    def test_explicit_integration_is_still_exclusive(self):
        self.shared_project(integrationClaim="shared-integration")
        first = self.staged()
        self.two_slots()
        held = self.ticket(first)
        self.assertEqual([c["namespace"] for c in held["resourceClaims"]], ["integration"])
        second = self.start_task("Check integration")
        self.wait_for("specific wait reason", lambda: self.ticket(second).get("waiting") == "等待集成环境空闲")
        self.assertEqual(self.ticket(second)["sessions"], [])
        instance = held["sessions"][0]["instance"]
        self.ok(self.post("review", self.command(first, "leave", instance=instance)))
        (self.directory / "release").touch()
        self.wait_for("automatically dispatched", lambda: self.ticket(second)["sessions"])
        self.assertEqual(self.ticket(first)["resourceClaims"], [])
        self.finish_workers()

    def command(self, tid, action, **extra):
        t = self.ticket(tid)
        return {
            **dict(
                ticketId=tid,
                action=action,
                eventId=str(uuid4()),
                revision=t["revision"],
                delivery=t.get("delivery", {}).get("id"),
            ),
            **extra,
        }

    def test_manual_history_idempotency_and_acceptance(self):
        self.start_gateway()
        ref = self.bind()
        tid = ref["ticketId"]
        self.ok(self.report(ref, "deliver", summary="V1"))
        self.assertEqual(self.move(tid, "archive").status, 409)
        self.assertEqual(self.move(tid, "trash").status, 409)
        old = self.command(tid, "accept")
        self.assertEqual(self.post("review", old, self.source).status, 403)
        amend = self.command(tid, "revise", text="Please add a table")
        self.ok(self.post("review", amend))
        self.ok(self.post("review", amend))
        self.assertEqual(self.ticket(tid)["state"], "active")
        self.assertEqual(self.post("review", old).status, 409)
        self.ok(self.report(ref, "deliver", summary="V2"))
        accepted = self.command(tid, "accept")
        self.assertNotEqual(accepted["delivery"], old["delivery"])
        self.assertEqual(self.post("review", {**accepted, "delivery": old["delivery"]}).status, 409)
        self.ok(self.post("review", accepted))
        self.ok(self.post("review", accepted))
        self.assertEqual(self.post("review", {**accepted, "action": "abandon"}).status, 409)
        self.assertEqual(self.post("review", self.command(tid, "revise", text="again")).status, 409)
        self.ok(self.move(tid, "archive"))
        self.ok(self.move(tid, "restore"))
        self.kill_gateway()
        self.start_gateway()
        versions = self.ok(self.query(tid))["history"]
        self.assertEqual([r["summary"] for r in versions], ["V2", "V1"])
        self.assertEqual(versions[1]["feedback"], "Please add a table")
        self.assertEqual(versions[0]["decision"], "accept")

    def test_clean_idle_exit_without_summary_does_not_grant_handoff(self):
        self.mode="clean"
        self.start_gateway(launch=True)
        tid=self.start_task()
        self.wait_for("process closed",lambda: self.ticket(tid)["state"] in ("delivered","review","unknown"))
        t=self.ticket(tid)
        self.assertEqual(t["state"],"delivered")
        self.assertEqual(t["delivery"]["kind"],"idle")
        self.assertEqual(self.start_task("Follow up",route={"ticketId":tid}),tid)
        self.assertIsNotNone(self.ticket(tid)["queue"]["heldHead"])
        self.assertEqual(len(self.ticket(tid)["sessions"]),1)

    def test_process_exit_preserves_pending_result(self):
        tid = self.staged()
        t = self.ticket(tid)
        s = t["sessions"][0]
        self.assertEqual(s["tools"]["tools"], ["read", "grep"])
        self.assertEqual(s["tools"]["source"], "boardWorker")
        self.assertEqual(t["card"]["running"], 1)
        self.assertEqual(self.post("review", self.command(tid, "accept")).status, 409)
        self.assertEqual(self.post("review", self.command(tid, "leave", instance="unrelated")).status, 409)
        self.ok(self.post("review", self.command(tid, "cancelExit", instance=s["instance"])))
        self.ok(self.post("review", self.command(tid, "leave", instance=s["instance"])))
        (self.directory / "release").touch()
        self.wait_for("actual exit", lambda: self.ticket(tid)["card"]["running"] == 0)
        self.assertFalse(self.ticket(tid)["resourceClaims"])
        self.assertIsNone(self.ticket(tid)["delivery"]["decision"])
        self.assertEqual(self.move(tid, "archive").status, 409)
        self.assertEqual(self.post("review", self.command(tid, "revise", text="Please revise")).status,409)
        self.assertEqual(self.start_task("Please revise",route={"ticketId":tid}),tid)
        self.wait_for("submitted a second time", lambda: len(self.ok(self.query(tid))["history"]) == 2)
        history = self.ok(self.query(tid))
        self.assertIn("Please revise", history["rounds"][0]["request"])
        self.assertNotIn("Please revise", history["rounds"][1]["request"])
        self.assertEqual(history["rounds"][0]["outcome"], "dispatch")
        self.assertTrue(history["rounds"][0]["workerStarted"])

    def test_manual_binding_cannot_submit_for_live_worker(self):
        self.mode = "hold"
        self.start_gateway(launch=True)
        tid = self.start_task()
        self.wait_for("bound worker", lambda: bool(self.ticket(tid)["sessions"]))
        manual = self.bind(ticket_id=tid)
        self.assertEqual(self.report(manual, "deliver", summary="Other result").status, 409)
        self.assertEqual(self.ticket(tid)["state"], "working")
        (self.directory / "deliver").touch()
        self.wait_for("worker submitted", lambda: self.ticket(tid)["state"] == "delivered")
        (self.directory / "release").touch()
        self.wait_for("worker done", lambda: not self.ticket(tid)["card"]["running"])
        self.assertEqual(self.ticket(tid)["delivery"]["summary"], "Submitted result")

    def test_explicit_approval_flags(self):
        base = self.launch_config()
        for flags in (
            ["--auto-approve"],
            ["--yolo"],
            ["--approval-mode", "yolo"],
            ["--approval-mode=yolo"],
        ):
            self.launch_config = lambda: {**base, "boardWorker": base["boardWorker"] + flags}
            self.start_gateway(launch=True)
            self.assertEqual(self.options()["worker"][2], "auto-approve")
            self.kill_gateway()

    def test_nonzero_exit_never_records_acceptance(self):
        self.mode = "error"
        tid = self.staged()
        instance = self.ticket(tid)["sessions"][0]["instance"]
        self.ok(self.post("review", self.command(tid, "cancelExit", instance=instance)))
        (self.directory / "release").touch()
        self.wait_for("abnormal exit", lambda: self.ticket(tid)["card"]["running"] == 0)
        self.assertTrue(self.ticket(tid)["delivery"]["needsCheck"])
        self.assertEqual(self.post("review", self.command(tid, "accept")).status, 409)
        self.assertIsNone(self.ticket(tid)["delivery"]["decision"])

    def test_changed_configuration_requires_explicit_current_key(self):
        self.start_gateway(launch=True)
        tid = self.start_task("Implement and verify", independentVerification=True)
        self.wait_for("awaiting capability", lambda: self.ticket(tid)["state"] == "clarify")
        old = self.ok(self.query(tid))
        self.kill_gateway()
        config = self.launch_config()
        config["boardWorker"].append("--no-tools")
        self.launch_config = lambda: config
        self.start_gateway(launch=True)
        new = self.ok(self.query(tid))
        self.assertEqual(new["previous"], old["config"])
        self.assertNotEqual(new["config"], old["config"])
        self.assertTrue(new["settings"][1])
        self.assertEqual(self.post("review", self.command(tid, "retry", config=old["config"])).status, 409)
        self.ok(self.post("review", self.command(tid, "retry", config=new["config"])))
        self.wait_for("same ticket, new route", lambda: len(self.ok(self.query(tid))["rounds"]) == 2)
        self.wait_for(
            "second router finished",
            lambda: self.ticket(tid)["state"] == "clarify" and self.ticket(tid)["card"]["running"] == 0,
        )
        self.assertEqual(len(self.snapshot()), 1)

    def test_denied_tokens_and_forced_exit(self):
        self.mode = "busy"
        tid = self.staged()
        info = self.ticket(tid)["sessions"][0]
        with sqlite3.connect(self.db_path) as db:
            token = db.execute("SELECT token FROM runs WHERE role='worker'").fetchone()[0]
        bad = dict(ticketId=tid, sessionId=info["id"], instanceId="other", tools=[], activity="idle")
        self.assertEqual(request(self.url, "/v2/session/capabilities", token, bad).status, 409)
        self.assertNotIn(token, str(self.ok(self.query(tid))))
        for auth in [self.source, token]:
            self.assertIn(self.query(tid, auth).status, (401, 403))
            self.assertIn(self.post("review", self.command(tid, "abandon"), auth).status, (401, 403))
        self.assertEqual(
            self.post("review", self.command(tid, "acceptExit", instance=info["instance"])).status, 409
        )
        self.ok(self.post("review", self.command(tid, "interrupt", instance=info["instance"])))
        self.wait_for("released slot", lambda: not self.ticket(tid)["card"]["running"])
        t = self.ticket(tid)
        self.assertTrue(t["delivery"]["needsCheck"])
        self.assertTrue(t["card"]["canReconcile"])
        self.assertEqual(self.post("review", self.command(tid, "accept")).status, 409)
        self.ok(
            self.invoke(
                tid, "reconcile-effects", {"revision": t["revision"], "evidence": "Inspected changes"}
            )
        )
        self.assertEqual(self.post("review", self.command(tid, "abandon")).status,409)
        self.ok(self.post("queue",dict(ticketId=tid,revision=self.ticket(tid)["revision"],action="finish")))
        t = self.ticket(tid)
        self.assertIsNotNone(t["queue"]["finished"])
        self.assertEqual(t["delivery"]["summary"], "Submitted result")
        self.assertIsNone(t["delivery"]["decision"])
        self.assertEqual(self.post("review", self.command(tid, "accept")).status, 409)

    def test_unconfirmed_exit_does_not_accept_later(self):
        tid = self.staged()
        instance = self.ticket(tid)["sessions"][0]["instance"]
        command = self.command(tid, "acceptExit", instance=instance)
        # The fixture HTTP client times out in 5 s. The live review handler
        # has its own bounded wait. Neither may turn a later exit into consent.
        try:
            reply = self.post("review", command)
        except (socket.timeout, TimeoutError):
            pass
        else:
            self.assertEqual(reply.status, 409)
        time.sleep(2.5)
        (self.directory / "release").touch()
        self.wait_for("late exit", lambda: self.ticket(tid)["card"]["running"] == 0)
        self.assertIsNone(self.ticket(tid)["delivery"]["decision"])
        self.assertEqual(self.post("review", command).status, 409)
        self.assertEqual(self.post("review", self.command(tid, "accept")).status,409)

    def test_no_verdict_or_implicit_exit_and_finish_works(self):
        tid = self.staged()
        instance = self.ticket(tid)["sessions"][0]["instance"]
        self.ok(self.post("review", self.command(tid, "cancelExit", instance=instance)))
        action = self.command(tid, "acceptExit", instance=instance)
        self.assertEqual(self.post("review", action).status,409)
        self.assertEqual(self.post("review", {**action, "action": "reviseExit", "text": "new"}).status, 409)
        self.assertTrue(self.ticket(tid)["card"]["running"])
        (self.directory / "release").touch()
        self.ok(self.post("queue",dict(ticketId=tid,revision=self.ticket(tid)["revision"],action="finish")))
        self.wait_for("exit",lambda:not self.ticket(tid)["card"]["running"])
        t = self.ticket(tid)
        self.assertIsNone(t["delivery"]["decision"])
        self.assertIsNotNone(t["queue"]["finished"])

    def test_advice_before_gateway_override_and_stopped_guards(self):
        self.start_gateway(launch=True)
        tid = self.start_task("Implement and verify", independentVerification=True)
        self.wait_for("missing verifier", lambda: self.ticket(tid)["state"] == "clarify")
        current = self.ok(self.query(tid))
        self.assertFalse(current["verifier"])
        r = current["rounds"][0]
        self.assertEqual(
            (r["proposal"], r["reason"], r["outcome"]), ("implement", "Synthetic board task", "dispatch")
        )
        self.assertFalse(r["workerStarted"])
        self.assertTrue(current["canRetry"])
        self.assertEqual(self.post("review", self.command(tid, "retry", config="wrong")).status, 409)
        self.ok(self.post("review", self.command(tid, "retry", config=current["config"])))
        self.wait_for("new decision", lambda: self.ticket(tid)["state"] == "clarify")
        self.assertEqual(len(self.ok(self.query(tid))["rounds"]), 2)
        self.ok(self.invoke(tid, "stop"))
        self.assertEqual(
            self.post("review", self.command(tid, "retry", config=current["config"])).status, 409
        )

    def test_v17_delivery_is_not_an_owner_decision(self):
        self.start_gateway(gateway=self.previous)
        ticket = self.bind()
        tid = ticket["ticketId"]
        self.ok(self.report(ticket, "deliver", summary="Old delivery"))
        self.ok(self.move(tid, "archive"))
        self.kill_gateway()
        # A probe migrates only the isolated copy of this old database.
        from contextlib import closing
        import subprocess
        probe = self.directory / "migration-probe.sqlite"
        with closing(sqlite3.connect(self.db_path)) as src, closing(sqlite3.connect(probe)) as dst:
            src.backup(dst)
        self.assertEqual(self.migration_history()[-1][0], 17)
        env = {k:v for k,v in os.environ.items() if k.upper() in ("PATH","SYSTEMROOT","WINDIR","TEMP","TMP")}
        env["OMP_WORKBENCH_DB"] = str(probe)
        checked = subprocess.run([str(self.gateway), "--validate-upgrade", str(probe)], env=env,
                                 capture_output=True, text=True, timeout=16, creationflags=subprocess.CREATE_NO_WINDOW)
        self.assertEqual((checked.returncode,checked.stdout.strip()), (0, "verified 22"))
        self.assertEqual(self.migration_history()[-1][0], 17)
        with closing(sqlite3.connect(probe)) as migrated:
            self.assertEqual(migrated.execute("SELECT COUNT(*) FROM deliveries").fetchone()[0], 1)
        self.start_gateway()
        self.assertEqual(self.migration_history()[-1][0], 22)
        self.assertEqual(self.lookup(tid)["card"]["location"], "archived")
        self.ok(self.move(tid, "restore"))
        t = self.ticket(tid)
        self.assertIsNone(t["delivery"]["submitted"])
        self.assertIsNone(t["delivery"]["decision"])
        self.assertEqual(self.move(tid, "trash").status, 409)
        self.ok(self.post("review", self.command(tid, "accept")))
        self.ok(self.move(tid, "trash"))
        self.kill_gateway()
        self.spawn_gateway(gateway=self.previous)
        self.assertNotEqual(self.process.wait(timeout=7), 0)


if __name__ == "__main__":
    if sys.argv[1] == "--worker":
        worker(Path(sys.argv[2]), sys.argv[3])
    else:
        Review.gateway = Path(sys.argv[1]).resolve(strict=True)
        Review.previous = Path(sys.argv[2]).resolve(strict=True)
        cases = [Review(name) for name in Review.__dict__ if name.startswith("test_")]
        sys.exit(not unittest.TextTestRunner(verbosity=2).run(unittest.TestSuite(cases)).wasSuccessful())
