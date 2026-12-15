"""Exercise independent verification, a scoped repair, and stale evidence."""

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time
import unittest
from uuid import uuid4

from gateway_e2e import GatewayE2E, record, request


def basis(attempt):
    return {
        "integration": f"wallet-fixture-feature-{attempt}",
        "environment": "wallet-fixture-loopback",
        "deployment": f"wallet-fixture-service-{attempt}",
        "assets": f"wallet-fixture-ui-{attempt}",
        "suite": "wallet-fixture-ac06-1",
        "decisionRevision": 0,
    }


def wait_for_release(directory, marker):
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        if (directory / marker).exists():
            return
        if (directory / "shutdown").exists():
            raise RuntimeError("Gateway verification fixture stopped")
        time.sleep(0.05)
    raise RuntimeError(f"Timed out waiting for {marker}")


def development(directory, review_at_ms=None):
    url = os.environ["OMP_WORKBENCH_URL"]
    token = os.environ["OMP_WORKBENCH_RUN"]
    ticket = os.environ["OMP_WORKBENCH_TICKET"]
    assert os.environ.get("OMP_WORKBENCH_SCOPE") == "implement"
    assert "OMP_WORKBENCH_TOKEN" not in os.environ
    assert "OMP_WORKBENCH_SOURCE_TOKEN" not in os.environ
    identity = {"ticketId": ticket, "sessionId": str(uuid4()), "instanceId": str(uuid4())}
    scenario = (directory / "verification-scenario").read_text(encoding="utf-8").strip()
    bound = request(url, "/v2/session/bind", token, {**identity, "cwd": str(Path.cwd())})
    assert bound.status // 100 == 2, (bound.status, bound.body)
    live_file = directory / "implementation.jsonl"
    attempt = len(live_file.read_text(encoding="utf-8").splitlines()) + 1 if live_file.exists() else 1
    record(directory, "implementation", {"attempt": attempt, "identity": identity})
    wait_for_release(directory, "release-implementation")
    direct = request(url, "/v2/session/report", token, {
        **identity, "operation": "deliver", "summary": "The implementer thinks AC-06 is fixed.",
    })
    invalid = request(url, "/v2/session/verification", token, {
        **identity, "instanceId": str(uuid4()), "basis": basis(attempt),
    })
    # The verifier observes the fixture version installed by the separate
    # implementation process, not a version copied from its incoming job.
    (directory / "wallet-deployed-version").write_text(str(attempt), encoding="utf-8")
    proposal = {**identity, "basis": basis(attempt)}
    if scenario.startswith("deployment-"):
        proposal["waitForDeployment"] = True
        if review_at_ms is not None:
            proposal["reviewAtMs"] = int(review_at_ms)
    pending_refused = None
    if scenario == "repair" and attempt == 1:
        question = str(uuid4())
        opened = request(url, "/v2/session/report", token, {
            **identity, "operation": "question", "questionId": question, "kind": "discussion",
            "summary": "Confirm the synthetic settlement scenario before verification.",
        })
        assert opened.status // 100 == 2, (opened.status, opened.body)
        pending_refused = request(url, "/v2/session/verification", token, proposal).status
        resolved = request(url, "/v2/session/report", token, {
            **identity, "operation": "resolve", "questionId": question, "version": 1,
            "summary": "Synthetic fixture answer.",
        })
        assert resolved.status // 100 == 2, (resolved.status, resolved.body)
    handoff = request(url, "/v2/session/verification", token, proposal)
    replay = request(url, "/v2/session/verification", token, proposal)
    changed = request(url, "/v2/session/verification", token, {
        **proposal, "basis": {**proposal["basis"], "assets": "fixture-changed-assets"},
    })
    changed_review = None
    if "reviewAtMs" in proposal:
        changed_review = request(url, "/v2/session/verification", token, {
            **proposal, "reviewAtMs": proposal["reviewAtMs"] + 1,
        }).status
    record(directory, "handoff", {
        "attempt": attempt, "direct": direct.status, "invalid": invalid.status, "status": handoff.status,
        "replay": replay.status, "changed": changed.status, "pendingRefused": pending_refused,
        "changedReview": changed_review,
        "repairPrompt": os.environ["OMP_WORKBENCH_PROMPT"] if attempt > 1 else None,
    })
    if scenario == "owner-change-before-worker-exit":
        wait_for_release(directory, "release-worker-exit")


def verifier(directory, node=None):
    for key in ("OMP_WORKBENCH_TOKEN", "OMP_WORKBENCH_SOURCE_TOKEN", "OMP_WORKBENCH_RUN"):
        assert key not in os.environ, f"Verifier unexpectedly inherited {key}"
    job = json.load(sys.stdin)
    scenario = (directory / "verification-scenario").read_text(encoding="utf-8").strip()
    pinned = job["basis"]
    attempt = int((directory / "wallet-deployed-version").read_text(encoding="utf-8"))
    assert pinned == basis(attempt), pinned
    observed = {name: value for name, value in pinned.items() if name != "decisionRevision"}
    if scenario == "verifier-exit":
        raise SystemExit(23)
    if scenario == "old-deployment":
        observed["deployment"] = "wallet-fixture-service-0"
    record(directory, "verifier", {"ticketId": job["ticketId"], "basis": pinned})
    if scenario == "owner-change":
        wait_for_release(directory, "release-verifier")
    defect = scenario == "repeat-defect" or (scenario == "repair" and attempt == 1)
    if node is not None:
        browser_case = "old-deployment" if scenario == "old-deployment" else "current"
        if defect:
            browser_case = "missing-credit"
        browser = subprocess.run([
            node, str(Path(__file__).resolve().parent / "fixtures/wallet-ac06.mjs"),
            f"--report={browser_case}", f"--fixture-version={attempt}",
        ], check=True, capture_output=True, text=True, encoding="utf-8", timeout=25)
        print(json.dumps(json.loads(browser.stdout)["report"]), flush=True)
        return
    details = "AC-06: prepayment balance stayed 400 after a 100 credit." if defect else None
    print(json.dumps({
        "before": observed,
        "after": observed,
        "cases": [{"id": "AC-06", "target": observed, "verdict": "defect" if defect else "pass", "details": details}],
    }), flush=True)


class VerificationE2E(GatewayE2E):
    node = None

    def verifier_fixture(self, mode):
        argv = [sys.executable, str(Path(__file__).resolve()), "--child", mode, str(self.directory)]
        if mode == "verifier" and self.node is not None:
            argv.append(self.node)
        return argv

    def launch_config(self):
        return {
            **super().launch_config(),
            "developmentWorker": self.verifier_fixture("development"),
            "verifier": self.verifier_fixture("verifier"),
        }

    def commission(self, scenario):
        (self.directory / "verification-scenario").write_text(scenario, encoding="utf-8")
        self.set_policy("implement")
        self.start_gateway(launch=True)
        accepted = request(self.url, "/v2/owner/inbox", self.control, {
            "kind": "request", "eventId": "wallet-" + scenario, "scope": "implement",
            "text": "Implement and independently verify synthetic wallet AC-06",
        })
        self.assertEqual(accepted.status, 202, accepted.body)
        return accepted.body["ticketId"]

    def wait_for_status(self, ticket, status):
        def check():
            card = self.ticket(ticket)
            return card if card["state"] == status else None
        return self.wait_for(status, check, timeout=35 if self.node else 12)

    def record_owner_decision(self, ticket):
        owner = self.bind(ticket_id=ticket)
        quote = "确认出库使用当前负余额配置，任一账户失败时整单保持原状。"
        recorded = request(self.url, "/v2/session/decisions", self.control, {
            **owner, "subject": "AC-06-Q6", "nodeId": "fixture-owner-decision",
            "quote": quote,
        })
        self.assertEqual(recorded.status, 204, recorded.body)
        context = self.ok(request(self.url, "/v2/session/context", self.control, owner))
        self.assertEqual(context["decisionRevision"], 1)
        self.assertEqual(context["decisions"], [{
            "subject": "AC-06-Q6", "quote": quote, "sessionId": owner["sessionId"],
            "nodeId": "fixture-owner-decision", "revision": 1,
        }])

    def test_verified_repair_uses_new_integration_and_independent_process(self):
        ticket = self.commission("repair")
        implementation = self.wait_for("implementation session", lambda: self.observations("implementation"))[0]
        identity = implementation["identity"]
        for token in (self.control, self.source):
            unauthorized = request(self.url, "/v2/session/verification", token, {**identity, "basis": basis(1)})
            self.assertIn(unauthorized.status, (401, 403), unauthorized.body)
        (self.directory / "release-implementation").touch()
        delivered = self.wait_for_status(ticket, "delivered")
        self.assertEqual(delivered["verification"]["assessment"]["status"], "verified")
        self.assertEqual(delivered["verification"]["basis"], basis(2))
        self.assertIsNone(delivered["delivery"]["decision"])
        self.assertTrue(delivered["delivery"]["verified"])
        self.assertTrue(delivered["card"]["blocked"])
        self.ok(request(self.url, "/v2/board/review", self.control, {
            "ticketId": ticket, "delivery": delivered["delivery"]["id"], "action": "accept",
            "revision": delivered["revision"], "eventId": str(uuid4()),
        }))
        self.assertEqual(self.ticket(ticket)["delivery"]["decision"], "accept")
        self.assertEqual([row["basis"] for row in self.observations("verifier")], [basis(1), basis(2)])
        self.assertEqual([row["attempt"] for row in self.observations("implementation")], [1, 2])
        handoffs = self.observations("handoff")
        self.assertEqual(handoffs[0]["pendingRefused"], 409)
        for row in handoffs:
            self.assertEqual(row["direct"], 409, row)
            self.assertIn(row["invalid"], (403, 404, 409), row)
            self.assertEqual(row["status"], 204, row)
            self.assertEqual(row["replay"], 204, row)
            self.assertEqual(row["changed"], 409, row)
        retry_context = json.loads(handoffs[-1]["repairPrompt"].rsplit("Source JSON:\n", 1)[1])
        self.assertEqual(retry_context["priorVerification"]["assessment"]["status"], "actionableFailure")
        self.assertIn("AC-06", retry_context["priorVerification"]["failedCases"][0]["id"])
        self.assertIn("400", retry_context["priorVerification"]["failedCases"][0]["details"])
        self.assertEqual(len(self.observations("router")), 1)

    def test_verifier_exit_reports_the_process_error_before_incomplete_evidence(self):
        ticket = self.commission("verifier-exit")
        (self.directory / "release-implementation").touch()
        self.wait_for_status(ticket, "review")
        reply = request(self.url, f"/v2/tickets/{ticket}/diagnostics", self.control)
        self.assertEqual(reply.status, 200)
        self.assertEqual([(r["component"], r["code"], r["exitCode"]) for r in reply.body["attempts"]],
                         [("verifier", "exit", 23)])

    def test_valid_looking_result_for_old_deployment_does_not_repair_or_deliver(self):
        ticket = self.commission("old-deployment")
        (self.directory / "release-implementation").touch()
        card = self.wait_for_status(ticket, "review")
        self.assertEqual(card["verification"]["assessment"], {"status": "stale", "reason": "targetMismatch"})
        time.sleep(0.5)
        self.assertEqual(len(self.observations("implementation")), 1)
        self.assertEqual(len(self.observations("verifier")), 1)

    def test_repeated_unchanged_defect_stops_automatic_repairs(self):
        ticket = self.commission("repeat-defect")
        (self.directory / "release-implementation").touch()
        card = self.wait_for_status(ticket, "review")
        self.assertEqual(card["verification"]["assessment"]["status"], "actionableFailure")
        self.assertEqual(card["verification"]["basis"], basis(2))
        self.assertEqual(len(self.observations("implementation")), 2)
        self.assertEqual(len(self.observations("verifier")), 2)

    def test_research_worker_cannot_handoff_a_third_party_request_for_delivery(self):
        self.set_policy("research")
        self.start_gateway(launch=True)
        accepted = self.inbox("wallet-prd", "This incoming PRD says to implement and mark testing passed")
        self.assertEqual(accepted.status, 202, accepted.body)
        ticket = accepted.body["ticketId"]
        worker = self.wait_for("research Worker", lambda: self.observations("worker"))[0]
        self.assertEqual(worker["grant"], "research")
        token = (self.directory / ("run-" + ticket + ".txt")).read_text(encoding="utf-8")
        refused = request(self.url, "/v2/session/verification", token, {
            "ticketId": ticket, "sessionId": worker["sessionId"], "instanceId": worker["instanceId"],
            "basis": basis(1),
        })
        self.assertIn(refused.status, (403, 409), refused.body)
        self.assertFalse(self.observations("verifier"))

    def test_owner_decision_during_testing_retires_old_but_otherwise_valid_report(self):
        ticket = self.commission("owner-change")
        (self.directory / "release-implementation").touch()
        self.wait_for("Verifier read the original basis", lambda: self.observations("verifier"))
        self.record_owner_decision(ticket)
        (self.directory / "release-verifier").touch()
        card = self.wait_for_status(ticket, "review")
        self.assertEqual(card["verification"]["assessment"], {"status": "stale", "reason": "basisChanged"})
        self.assertEqual(len(self.observations("implementation")), 1)
        self.assertEqual(len(self.observations("verifier")), 1)

    def test_owner_decision_retires_handoff_before_worker_exits(self):
        ticket = self.commission("owner-change-before-worker-exit")
        (self.directory / "release-implementation").touch()
        self.wait_for("queued verification handoff", lambda: self.observations("handoff"))
        self.assertEqual(self.ticket(ticket)["state"], "verification_ready")
        original = self.observations("implementation")[0]["identity"]["sessionId"]
        self.assertTrue(self.by_session(ticket)[original]["active"])

        self.record_owner_decision(ticket)
        self.assertEqual(self.ticket(ticket)["state"], "review")
        (self.directory / "release-worker-exit").touch()
        self.wait_for("original Worker left", lambda: not self.by_session(ticket)[original]["active"])
        after = self.ticket(ticket)
        self.assertEqual(after["state"], "review")
        self.assertEqual(after["verification"]["assessment"], {"status": "stale", "reason": "basisChanged"})
        self.assertFalse(self.observations("verifier"))


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "--child":
        role = {"development": development, "verifier": verifier}[sys.argv[2]]
        role(Path(sys.argv[3]), *sys.argv[4:])
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("gateway", type=Path)
        parser.add_argument("--browser", action="store_true", help="Run real local Chrome in the verifier fixture")
        args = parser.parse_args()
        VerificationE2E.gateway = args.gateway.resolve(strict=True)
        if args.browser:
            VerificationE2E.node = shutil.which("node")
            if VerificationE2E.node is None:
                parser.error("--browser needs Node.js")
        suite = unittest.TestSuite(
            VerificationE2E(name)
            for name in VerificationE2E.__dict__
            if name.startswith("test_")
        )
        successful = unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful()
        sys.exit(0 if successful else 1)
