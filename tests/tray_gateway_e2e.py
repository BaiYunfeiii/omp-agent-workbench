"""Checks the supervisor channel with private credentials, fixtures and no live models."""
import json
import os
from pathlib import Path
import queue
import sqlite3
import subprocess
import sys
import threading
import unittest

from gateway_e2e import GatewayE2E, request


class TrayGateway(GatewayE2E):
    def launch(self, dispatch):
        self.set_policy("research")
        env = {
            key: value
            for key, value in os.environ.items()
            if key.upper()
            in {"PATH", "PATHEXT", "SYSTEMROOT", "SYSTEMDRIVE", "WINDIR", "COMSPEC", "TEMP", "TMP",}
        }
        env.update(
            OMP_WORKBENCH_PORT="0",
            OMP_WORKBENCH_DB=str(self.db_path),
            OMP_WORKBENCH_TOKEN=self.control,
            OMP_WORKBENCH_SOURCE_TOKEN=self.source,
            OMP_WORKBENCH_NOTIFICATIONS="off",
        )
        if dispatch:
            config = self.directory / "launch.json"
            config.write_text(json.dumps(self.launch_config()), encoding="utf-8")
            env["OMP_WORKBENCH_LAUNCH"] = str(config)
        self.process = subprocess.Popen(
            [self.gateway, "--tray-child"],
            cwd=self.directory,
            env=env,
            creationflags=subprocess.CREATE_NO_WINDOW,
            text=True,
            encoding="utf-8",
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
        )
        output = self.process.stdout
        self.replies = queue.Queue()
        replies = self.replies

        def reader():
            with output:
                for line in output:
                    replies.put(line.rstrip())

        threading.Thread(target=reader, daemon=True).start()
        address = replies.get(timeout=10)
        self.assertTrue(address.startswith("OMP_WORKBENCH_URL=http://127.0.0.1:"))
        self.url = address.split("=", 1)[1]
        self.addCleanup(self.process.stdin.close)

    def command(self, text):
        self.process.stdin.write(text + "\n")
        self.process.stdin.flush()
        return self.replies.get(timeout=4)

    def test_idle(self):
        self.launch(False)
        self.assertEqual(self.command("status"), "status 0 1 0")
        self.assertEqual(self.command("unknown"), "error")
        self.assertEqual(request(self.url, "/v2/shutdown", self.control, {}).status, 404)
        self.assertEqual(self.command("stop"), "stopping")
        self.assertEqual(self.process.wait(timeout=9), 0)

    def test_busy_and_exit(self):
        self.launch(True)
        first = self.ok(self.inbox("first"))["ticketId"]
        self.wait_for("active Worker", lambda: self.observations("worker"))
        second = self.ok(self.inbox("second"))["ticketId"]
        self.assertEqual(self.command("status"), "status 1 1 0")
        self.assertEqual(self.command("occupied"), "ok")
        self.assertGreater(self.ok(request(self.url, "/v2/snapshot", self.control))["occupiedHint"], 0)
        self.assertEqual(self.command("stop"), "busy")
        self.assertIsNone(self.process.poll())
        self.assertEqual(self.command("exit"), "stopping")
        self.assertEqual(self.process.wait(timeout=10), 0)
        self.launch(False)
        self.assertEqual(self.command("status"), "status 0 1 0")
        self.assertIn(self.ticket(first)["state"], ("failed", "unknown", "review"))
        self.assertEqual(self.ticket(second)["state"], "queued")
        self.assertEqual(len(self.observations("worker")), 1)
        self.assertEqual(self.command("stop"), "stopping")
        self.assertEqual(self.process.wait(timeout=9), 0)

    def test_unknown_prevents_restart_but_not_explicit_exit(self):
        self.launch(False)
        ticket = self.ok(self.inbox("unknown"))["ticketId"]
        self.assertEqual(self.command("stop"), "stopping")
        self.assertEqual(self.process.wait(timeout=9), 0)
        with sqlite3.connect(self.db_path) as db:
            db.execute("INSERT INTO runs(token,ticket_id,role,state) VALUES('fixture',?,'worker','active')",
                       (ticket,))
        db.close()
        self.launch(False)
        self.assertEqual(self.command("status"), "status 1 1 1")
        self.assertEqual(self.command("stop"), "busy")
        self.assertEqual(self.command("exit"), "stopping")
        self.assertEqual(self.process.wait(timeout=9), 0)


if __name__ == "__main__":
    TrayGateway.gateway = Path(sys.argv[1]).resolve(strict=True)
    cases = [TrayGateway(name) for name in TrayGateway.__dict__ if name.startswith("test_")]
    sys.exit(not unittest.TextTestRunner(verbosity=2).run(unittest.TestSuite(cases)).wasSuccessful())
