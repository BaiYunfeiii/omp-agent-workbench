"""Mixed four-card recovery gate using one real loopback Gateway and isolated fixtures."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import sys
from tempfile import gettempdir
import time
import unittest
from uuid import uuid4

from commission_e2e import CommissionE2E, local_listener
from gateway_e2e import GatewayE2E, record, request
from verification_e2e import basis, wait_for_release


PLATFORM = "wallet-platform-test"
INTERRUPTED = "wallet-interrupted-write"
ARTIFACT = "wallet-effect.txt"


def run_child(directory, mode):
    if mode == "verify":
        job = json.load(sys.stdin)
        expected = basis(1)
        assert job["basis"] == expected, job
        observation = {key: value for key, value in expected.items() if key != "decisionRevision"}
        record(directory, "mixed-verifier", {"ticketId": job["ticketId"]})
        print(json.dumps({
            "before": observation, "after": observation,
            "cases": [{"id": "wallet-ac06", "target": observation, "verdict": "pass"}],
        }), flush=True)
        return

    url = os.environ["OMP_WORKBENCH_URL"]
    token = os.environ["OMP_WORKBENCH_RUN"]
    ticket = os.environ["OMP_WORKBENCH_TICKET"]
    identity = {"ticketId": ticket, "sessionId": str(uuid4()), "instanceId": str(uuid4())}
    bound = request(url, "/v2/session/bind", token, {**identity, "cwd": str(Path.cwd())})
    assert bound.status // 100 == 2, (bound.status, bound.body)
    record(directory, "mixed-worker", {"ticketId": ticket, "mode": mode, "identity": identity})
    if mode == "plan":
        assert os.environ["OMP_WORKBENCH_SCOPE"] == "research"
        delivered = request(url, "/v2/session/report", token, {
            **identity, "operation": "deliver", "summary": "私下交付电子钱包调研方案",
        })
        assert delivered.status == 204, (delivered.status, delivered.body)
    elif mode == "deployment":
        assert os.environ["OMP_WORKBENCH_SCOPE"] == "implement"
        handed_off = request(url, "/v2/session/verification", token, {
            **identity, "basis": basis(1), "waitForDeployment": True,
        })
        assert handed_off.status == 204, (handed_off.status, handed_off.body)
    elif mode == "interrupted":
        assert os.environ["OMP_WORKBENCH_SCOPE"] == "implement"
        with (Path.cwd() / ARTIFACT).open("ab") as artifact:
            artifact.write(b"synthetic wallet artifact\n")
        # Test-only evidence for replaying the old attempt after Gateway restart.
        (directory / "interrupted-run.txt").write_text(token, encoding="utf-8")
        record(directory, "written", identity)
        wait_for_release(directory, "release-interrupted")
    else:
        raise ValueError(mode)


class MvpGate(GatewayE2E):
    bun = CommissionE2E.bun

    def launch_config(self):
        def program(mode):
            return [sys.executable, str(Path(__file__).resolve()), "--child", str(self.directory), mode]

        return {
            **super().launch_config(),
            "worker": program("plan"),
            "projects": {
                PLATFORM: {
                    "cwd": str(self.directory / PLATFORM), "developmentWorker": program("deployment"),
                    "verifier": program("verify"),
                },
                INTERRUPTED: {
                    "cwd": str(self.directory / INTERRUPTED), "developmentWorker": program("interrupted"),
                    "verifier": program("verify"),
                },
            },
        }

    def setUp(self):
        super().setUp()
        for project in (PLATFORM, INTERRUPTED):
            (self.directory / project).mkdir()

    def cleanup_workspace(self, workspace):
        # A child that survived a crash can briefly hold the original log.
        folder = Path(workspace.name).resolve()
        if folder.parent != Path(gettempdir()).resolve() or not folder.name.startswith("omp-workbench-e2e-"):
            raise RuntimeError("Unexpected mixed recovery fixture cleanup path")
        deadline = time.monotonic() + 6
        while True:
            try:
                workspace.cleanup()
                return
            except (PermissionError, NotADirectoryError):
                if time.monotonic() >= deadline:
                    raise
                time.sleep(0.05)

    def commission(self, profile, expected):
        outcome = request(self.url, "/v2/owner/inbox", self.control, {
            "kind": "request", "eventId": f"mixed-{profile}", "text": f"Wallet AC-06 {profile}",
            "scope": "implement", "projectId": profile,
        })
        self.assertEqual(outcome.status, expected, outcome.body)
        return outcome.body

    def occupation(self):
        return self.ok(request(self.url, "/v2/execution-limit", self.control))["occupied"]

    def states(self):
        return {item["id"]: item["state"] for item in self.snapshot()}

    def test_four_cards_are_distinguishable_before_and_after_one_gateway_restart(self):
        self.set_policy("research")
        self.start_gateway(launch=True)
        before_limit = self.ok(request(self.url, "/v2/execution-limit", self.control))
        self.ok(request(self.url, "/v2/execution-limit", self.control, {
            "limit": 4, "revision": before_limit["revision"],
        }))
        plan_request = {"kind": "request", "eventId": "mixed-plan", "text": "Study wallet AC-06 only"}
        accepted = request(self.url, "/v2/inbox", self.source, plan_request)
        self.assertEqual(accepted.status, 202)
        plan = accepted.body["ticketId"]
        self.wait_for("private research plan delivered", lambda: self.ticket(plan)["state"] == "delivered")

        self.set_policy("implement")
        deployment_receipt = self.commission(PLATFORM, 202)
        deployment = deployment_receipt["ticketId"]
        self.wait_for("exact deployment awaited",
                      lambda: self.ticket(deployment)["state"] == "waiting_deployment")
        self.wait_for("deployment worker released its slot", lambda: self.occupation() == 0)

        human = self.bind(activation="fixture owned pending TUI")
        self.ok(self.report(human, "question", questionId="owner-mixed-question",
                            summary="Validate the synthetic cross-team exception", kind="discussion"))
        owner = human["ticketId"]
        pending = self.by_session(owner)[human["sessionId"]]["questions"][0]

        interrupted_receipt = self.commission(INTERRUPTED, 202)
        interrupted = interrupted_receipt["ticketId"]
        old = self.wait_for("artifact written without a completion report", lambda: self.observations("written"))[0]
        artifact = self.directory / INTERRUPTED / ARTIFACT
        original_hash = hashlib.sha256(artifact.read_bytes()).hexdigest()
        self.assertEqual(artifact.read_bytes(), b"synthetic wallet artifact\n")
        self.assertEqual(self.states(), {
            plan: "delivered", deployment: "waiting_deployment", owner: "active", interrupted: "working",
        })
        workers = self.observations("mixed-worker")
        original_port = int(self.url.rsplit(":", 1)[1])

        self.kill_gateway()
        self.start_gateway(launch=True, port=original_port)
        self.assertEqual(self.states(), {
            plan: "delivered", deployment: "waiting_deployment", owner: "active", interrupted: "unknown",
        })
        for ticket in (plan, deployment, interrupted):
            self.assertTrue(all(not session["questions"] for session in self.by_session(ticket).values()))
        self.assertEqual(self.occupation(), 1)
        resume_scan = self.by_session(owner)[human["sessionId"]]
        self.assertEqual(resume_scan["questions"], [pending])
        self.assertFalse(resume_scan["active"])
        self.ok(self.report(human, "heartbeat"))
        self.assertEqual(self.ok(self.open_question(pending, human))["sessionId"], human["sessionId"])

        replayed = request(self.url, "/v2/inbox", self.source, plan_request)
        self.assertEqual((replayed.status, replayed.body), (200, accepted.body))
        self.assertEqual(self.commission(PLATFORM, 200), deployment_receipt)
        self.assertEqual(self.commission(INTERRUPTED, 200), interrupted_receipt)
        old_token = (self.directory / "interrupted-run.txt").read_text(encoding="utf-8")
        delayed = request(self.url, "/v2/session/report", old_token, {
            **old, "operation": "deliver", "summary": "A delayed synthetic claim of success",
        })
        self.assertIn(delayed.status, (401, 403, 409))
        match = basis(1)
        event = {name: match[name] for name in ("integration", "environment", "deployment")}
        payload = {**event, "kind": "deployment", "eventId": "mixed-current-deployment", "ticketId": deployment}
        with local_listener(self, self.bun) as (listener, token):
            ready = request(listener, "/events", token, payload)
            self.assertEqual((ready.status, ready.body["state"]), (202, "verification_ready"))
            repeated = request(listener, "/events", token, payload)
            self.assertEqual((repeated.status, repeated.body), (200, ready.body))
        self.wait_for("other ticket verifies while interrupted result remains unknown",
                      lambda: self.ticket(deployment)["state"] == "delivered")
        self.assertEqual(self.states(), {
            plan: "delivered", deployment: "delivered", owner: "active", interrupted: "unknown",
        })
        self.assertEqual(self.by_session(owner)[human["sessionId"]]["questions"], [pending])
        self.assertEqual(self.observations("mixed-worker"), workers)
        self.assertEqual(self.observations("mixed-verifier"), [{"ticketId": deployment}])
        self.assertEqual(hashlib.sha256(artifact.read_bytes()).hexdigest(), original_hash)
        (self.directory / "release-interrupted").touch()


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "--child":
        run_child(Path(sys.argv[2]), sys.argv[3])
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("gateway", type=Path)
        parser.add_argument("--bun", type=Path, default=MvpGate.bun)
        args = parser.parse_args()
        MvpGate.gateway = args.gateway.resolve(strict=True)
        MvpGate.bun = args.bun.resolve(strict=True)
        suite = unittest.TestSuite([MvpGate("test_four_cards_are_distinguishable_before_and_after_one_gateway_restart")])
        sys.exit(not unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful())
