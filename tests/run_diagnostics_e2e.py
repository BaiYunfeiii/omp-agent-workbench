"""Controlled failure modes. Only test roots, private credentials and synthetic messages."""
import json
import os
from pathlib import Path
import sqlite3
import sys
import time
import unittest
from uuid import uuid4

from board_tasks_e2e import BoardTasks
from gateway_e2e import request

SENTINEL = "PRIVATE_EXAMPLE_4b56647"


def fixture(kind):
    if kind == "router":
        value = json.load(sys.stdin)
        mode = value["text"].split()[0]
        if mode == "invalid":
            print("plain text " + SENTINEL)
        elif mode == "missing":
            print("{}")
        elif mode == "reason":
            print('{"action":"dispatch"}')
        elif mode == "forbidden":
            print(json.dumps({"action": "dispatch", "reason": SENTINEL * 501}))
        elif mode == "badfield":
            print(json.dumps({"action": SENTINEL, "reason": SENTINEL}))
        elif mode == "large":
            print(SENTINEL * 3000)
        elif mode == "exit":
            sys.stderr.write("HTTP 401 Unauthorized " + SENTINEL * 50000)
            sys.exit(29)
        elif mode == "stop":
            time.sleep(20)
        elif mode == "worker":
            print(json.dumps({"action": "dispatch", "reason": "synthetic"}))
        elif mode == "timeout":
            time.sleep(110)
        else:
            assert mode == "empty"
        return
    if kind == "before":
        sys.exit(27)
    env = os.environ
    claim = env["OMP_WORKBENCH_CLAIM"]
    answer = request(
        env["OMP_WORKBENCH_URL"],
        "/v2/board/claim",
        claim,
        {
            "ticketId": env["OMP_WORKBENCH_TICKET"],
            "sessionId": str(uuid4()),
            "instanceId": str(uuid4()),
            "cwd": str(Path.cwd()),
            "sessionFile": str(Path.cwd() / (SENTINEL + ".jsonl")),
        },
    )
    assert answer.status == 200
    print(SENTINEL, file=sys.stderr)
    if kind == "normal":
        return
    sys.exit(17)


class Diagnostics(BoardTasks):
    previous = None
    worker = "after"

    def launch_config(self):
        c = super().launch_config()
        cmd = [sys.executable, "-B", str(Path(__file__).resolve()), "--fixture"]
        c["router"] = cmd + ["router", SENTINEL]
        c["boardWorker"] = cmd + [self.worker, SENTINEL]
        c["boardInheritApproval"] = True
        return c

    def submit(self, mode):
        data = self.submission(self.options())
        data["text"] = mode + " " + SENTINEL
        return self.ok(self.post("submit", data))["ticketId"]

    def history(self, tid):
        return self.ok(request(self.url, f"/v2/tickets/{tid}/diagnostics", self.control))

    def failed(self, tid):
        self.wait_for(
            "failure recorded",
            lambda: self.ticket(tid)["state"] in ("failed", "unknown", "review"),
            timeout=105 if self.slow else 14,
        )
        reports = self.history(tid)["attempts"]
        self.assertEqual(len(reports), 1)
        item = reports[0]
        self.assertEqual(item["summary"], self.ticket(tid)["errorSummary"])
        self.assertTrue(self.ticket(tid)["currentError"])
        self.assertNotIn("events", self.ticket(tid))
        self.assertEqual(sum(e["level"] == "ERROR" for e in item["events"]), 1)
        self.assertTrue(2 <= len(item["events"]) <= 5)
        return item

    def test_causes_isolation_and_no_secrets(self):
        self.start_gateway(launch=True)
        cases = {
            "missing": "missing_action",
            "invalid": "invalid_json",
            "reason": "missing_reason",
            "forbidden": "bad_reason",
            "badfield": "invalid_result",
            "empty": "no_output",
            "large": "too_large",
            "exit": "exit",
        }
        ids = {mode: self.submit(mode) for mode in cases}
        failures = {mode: self.failed(tid) for mode, tid in ids.items()}
        self.assertEqual({k: v["code"] for k, v in failures.items()}, cases)
        codes = {r["diagnosticId"] for r in failures.values()}
        self.assertEqual(len(codes), len(ids))
        self.assertEqual(failures["exit"]["exitCode"], 29)
        self.assertEqual(failures["exit"]["hint"], "unauthorized")
        self.assertEqual(failures["missing"]["exitCode"], 0)
        self.assertEqual(failures["missing"]["line"], 1)
        self.assertEqual(failures["missing"]["column"], 2)
        for tid in ids.values():
            path = f"/v2/tickets/{tid}/diagnostics"
            self.assertEqual(request(self.url, path, self.source).status, 403)
            self.assertEqual(request(self.url, path, "test-invalid").status, 401)
        with sqlite3.connect(self.db_path) as db:
            tokens = [r[0] for r in db.execute("SELECT token FROM runs")]
            saved = db.execute("SELECT report FROM run_diagnostics").fetchall()
        path = self.directory / "logs" / "workbench.jsonl"
        self.wait_for(
            "file stream",
            lambda: path.is_file() and path.read_text("utf8").count('"event":"failed"') >= len(ids),
        )
        log = path.read_text("utf8")
        lines = [json.loads(s) for s in log.splitlines()]
        for k, tid in ids.items():
            attempt = failures[k]
            rows = [e for e in lines if e.get("diagnosticId") == attempt["diagnosticId"]]
            self.assertTrue(all(e["ticketId"] == tid for e in rows))
            self.assertIn(attempt["code"], [e["code"] for e in rows])
            matches = [e for e in rows if e["event"] == "failed"]
            self.assertEqual(len(matches), 1)
            for field in ("timeMs", "elapsedMs", "code"):
                self.assertEqual(matches[0][field], attempt[field])
        for forbidden in [
            SENTINEL,
            self.control,
            self.source,
            self.directory.name,
            sys.executable,
            *tokens,
        ]:
            self.assertNotIn(forbidden, log + str(saved) + str(failures))
        self.kill_gateway()
        path.rename(self.directory / "previous.jsonl")
        self.start_gateway()
        self.assertEqual(self.history(ids["missing"])["attempts"], [failures["missing"]])

    def test_invalid_configuration_before_service_ready(self):
        self.launch_config = lambda: {"router": [SENTINEL]}
        self.spawn_gateway(launch=True)
        self.assertNotEqual(self.process.wait(timeout=7), 0)
        logs = (self.directory / "logs" / "workbench.jsonl").read_text("utf8")
        self.assertIn("launch_config_failed", logs)
        self.assertNotIn(SENTINEL, logs)

    def test_failure_to_save_diagnostics_does_not_block_completion(self):
        self.start_gateway(launch=True)
        tid = self.submit("empty")
        previous = self.failed(tid)
        self.kill_gateway()
        with sqlite3.connect(self.db_path) as db:
            db.execute("UPDATE tickets SET state='queued',revision=revision+1 WHERE id=?", [tid])
            db.execute("UPDATE board_targets SET request_text='missing' WHERE ticket_id=?", [tid])
            db.execute(
                "CREATE TRIGGER reject_test_record BEFORE INSERT ON run_diagnostics "
                "BEGIN SELECT RAISE(ABORT,'fixture'); END"
            )
        self.start_gateway(launch=True)
        self.wait_for("failed task settled", lambda: self.ticket(tid)["state"] == "failed")
        self.assertFalse(self.ticket(tid).get("currentError", False))
        self.assertEqual(self.history(tid)["attempts"], [previous])
        self.assertEqual(self.ticket(tid)["card"]["running"], 0)
        log = self.directory / "logs" / "workbench.jsonl"
        self.wait_for(
            "fallback file", lambda: log.is_file() and "persistence_failed" in log.read_text("utf8")
        )
        self.assertIn("missing_action", log.read_text("utf8"))

    def test_subsequent_review_keeps_old_error_in_history_only(self):
        self.start_gateway(launch=True)
        tid = self.submit("missing")
        initial = self.failed(tid)
        self.kill_gateway()
        with sqlite3.connect(self.db_path) as db:
            db.execute(
                "UPDATE tickets SET state='review',revision=revision+1,waiting='different review' WHERE id=?",
                [tid],
            )
        self.start_gateway()
        self.assertFalse(self.ticket(tid).get("currentError", False))
        self.assertEqual(self.ticket(tid)["waiting"], "different review")
        self.assertEqual(self.history(tid)["attempts"], [initial])

    def test_missing_extension_config_is_not_a_missing_executable(self):
        config = self.launch_config()
        extension = self.directory / "workbench.ts"
        extension.touch()
        config["boardWorker"].extend(["--extension", str(extension)])
        self.launch_config = lambda: config
        self.start_gateway(launch=True)
        report = self.failed(self.submit("worker"))
        self.assertEqual(report["code"], "session_config")
        self.assertIn("independent.yml", report["reason"])
        self.assertIsNotNone(report["osError"])

    def test_missing_executable_after_start(self):
        exe = self.directory / (SENTINEL + ".exe")
        exe.touch()
        config = self.launch_config()
        self.launch_config = lambda: {**config, "router": [str(exe)]}
        self.start_gateway(launch=True)
        exe.rename(self.directory / "not-here")
        report = self.failed(self.submit("missing"))
        self.assertEqual(report["code"], "not_found")
        self.assertIsNotNone(report["osError"])
        self.assertNotIn(SENTINEL, str(report))

    def test_unwritable_log_and_multiple_attempts(self):
        (self.directory / "logs").write_text("existing file")
        self.start_gateway(launch=True)
        tid = self.submit("empty")
        initial = self.failed(tid)
        self.kill_gateway()
        # Requeue the same synthetic card without adding a production retry button.
        with sqlite3.connect(self.db_path) as db:
            db.execute("UPDATE tickets SET state='queued', revision=revision+1 WHERE id=?", [tid])
            db.execute("UPDATE board_targets SET request_text='missing' WHERE ticket_id=?", [tid])
        self.start_gateway(launch=True)
        self.wait_for("two reports", lambda: len(self.history(tid)["attempts"]) == 2)
        both = self.history(tid)["attempts"]
        self.assertEqual([r["code"] for r in both], ["missing_action", "no_output"])
        self.assertEqual(both[1], initial)
        self.assertNotEqual(both[0]["diagnosticId"], initial["diagnosticId"])
        self.assertEqual((self.directory / "logs").read_text(), "existing file")

    def test_stop_is_not_failure(self):
        self.start_gateway(launch=True)
        tid = self.submit("stop")
        self.wait_for("router running", lambda: self.ticket(tid)["card"]["running"] == 1)
        self.ok(request(self.url, f"/v2/tickets/{tid}/stop", self.control, {}))
        self.wait_for("router stopped", lambda: self.ticket(tid)["card"]["running"] == 0)
        self.assertEqual(self.history(tid)["attempts"], [])
        self.assertEqual(self.ticket(tid)["state"], "stopped")

    def test_worker_exit(self):
        self.start_gateway(launch=True)
        tid = self.submit("worker")
        result = self.failed(tid)
        self.assertEqual((result["component"], result["exitCode"]), ("worker", 17))
        self.assertFalse(self.ticket(tid)["card"]["canReconcile"])
        self.assertEqual(self.ticket(tid)["resourceClaims"], [])

    def test_exit_before_claim(self):
        self.worker = "before"
        self.start_gateway(launch=True)
        result = self.failed(self.submit("worker"))
        self.assertEqual(result["exitCode"], 27)
        self.assertIn("没有接到任务", result["next"])

    def test_clean_exit_without_delivery(self):
        self.worker = "normal"
        self.start_gateway(launch=True)
        result = self.failed(self.submit("worker"))
        self.assertEqual(result["code"], "no_delivery")

    def test_upgrade(self):
        self.start_gateway(launch=True, gateway=self.previous)
        old = self.submit("missing")
        self.wait_for("legacy failure", lambda: self.ticket(old)["state"] == "failed")
        self.kill_gateway()
        self.assertEqual(self.migration_history()[-1][0], 16)
        self.start_gateway(launch=True)
        self.assertEqual(self.migration_history()[-1][0], 22)
        self.assertEqual(self.history(old), {"legacyStage": "分派", "attempts": []})
        self.assertNotIn("errorSummary", self.ticket(old))
        self.failed(self.submit("invalid"))
        self.assertEqual(self.history(old)["attempts"], [])
        self.kill_gateway()
        self.spawn_gateway(gateway=self.previous)
        self.assertNotEqual(self.process.wait(timeout=7), 0)

    def test_timeout(self):
        self.start_gateway(launch=True)
        r = self.failed(self.submit("timeout"))
        self.assertEqual(r["code"], "timeout")
        self.assertGreaterEqual(r["elapsedMs"], 90000)


if __name__ == "__main__":
    if sys.argv[1] == "--fixture":
        fixture(sys.argv[2])
    else:
        Diagnostics.gateway = Path(sys.argv[1]).resolve(strict=True)
        Diagnostics.slow = "--timeout" in sys.argv
        if len(sys.argv) > 2 and not sys.argv[2].startswith("--"):
            Diagnostics.previous = Path(sys.argv[2]).resolve(strict=True)
        cases = [
            Diagnostics(k)
            for k in Diagnostics.__dict__
            if k.startswith("test_")
            and (k != "test_upgrade" or Diagnostics.previous)
            and (k != "test_timeout" or Diagnostics.slow)
        ]
        sys.exit(
            not unittest.TextTestRunner(verbosity=2).run(unittest.TestSuite(cases)).wasSuccessful()
        )
