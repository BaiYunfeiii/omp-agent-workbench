"""Isolated local deployment receipts, exact readiness, and owner gates."""

import argparse
from pathlib import Path
import sys
import time
import unittest

from commission_e2e import local_listener
from verification_e2e import VerificationE2E, basis, request


class DeploymentE2E(VerificationE2E):

    def wait_for_deployment(self, suffix):
        ticket = self.commission("deployment-" + suffix)
        (self.directory / "release-implementation").touch()
        handoff = self.wait_for("implementation handoff", lambda: self.observations("handoff"))[0]
        self.assertEqual((handoff["status"], handoff["replay"]), (204, 204), handoff)
        original = self.observations("implementation")[0]["identity"]["sessionId"]
        self.wait_for("implementation slot released",
                      lambda: not self.by_session(ticket)[original]["active"])
        self.assertEqual(self.ticket(ticket)["state"], "waiting_deployment")
        self.assertFalse(self.observations("verifier"))
        return ticket

    def event(self, ticket, event_id, **values):
        actual = basis(1)
        return {
            "eventId": event_id, "kind": "deployment", "ticketId": ticket,
            "integration": actual["integration"], "environment": actual["environment"],
            "deployment": actual["deployment"], **values,
        }

    def observe(self, event, token=None):
        return request(self.url, "/v2/context", token or self.source, event)

    def pause(self, ticket, paused):
        card = self.ticket(ticket)
        result = request(self.url, f"/v2/tickets/{ticket}/execution-gate", self.control, {
            "revision": card["revision"], "paused": paused,
        })
        self.assertEqual(result.status, 204, result.body)

    def test_exact_pipeline_event_records_readiness_but_requires_explicit_unpause(self):
        ticket = self.wait_for_deployment("pause")
        self.pause(ticket, True)
        old = self.event(ticket, "wallet-ci-old", integration="previous-commit")
        wrong = self.event(ticket, "wallet-ci-other", environment="fixture-integration")
        for event in (old, wrong):
            observed = self.observe(event)
            self.assertEqual(observed.status, 202, observed.body)
            self.assertEqual(observed.body["state"], "observed", observed.body)
        self.assertEqual(self.ticket(ticket)["state"], "waiting_deployment")
        self.assertFalse(self.observations("verifier"))

        current = self.event(ticket, "wallet-ci-current")
        refused = self.observe(current, self.control)
        self.assertIn(refused.status, (401, 403), refused.body)
        ready = self.observe(current)
        self.assertEqual(ready.status, 202, ready.body)
        self.assertEqual(ready.body["state"], "verification_ready", ready.body)
        current_card = self.ticket(ticket)
        self.assertTrue(current_card["paused"])
        self.assertEqual(current_card["state"], "verification_ready")
        replay = self.observe(current)
        self.assertEqual((replay.status, replay.body), (200, ready.body))
        receipt_path = f"/v2/context-receipts/{ready.body['receiptId']}"
        self.assertEqual(self.ok(request(self.url, receipt_path, self.source)), ready.body)
        self.assertIn(request(self.url, receipt_path, self.control).status, (401, 403))
        self.assertEqual(self.observe({**current, "deployment": "changed"}).status, 409)
        self.assertEqual(self.inbox(current["eventId"]).status, 409)
        self.assertEqual(self.ticket(ticket)["revision"], current_card["revision"])
        time.sleep(0.35)
        self.assertFalse(self.observations("verifier"))

        self.pause(ticket, False)
        delivered = self.wait_for_status(ticket, "delivered")
        self.assertEqual(delivered["verification"]["assessment"]["status"], "verified")
        self.assertEqual(len(self.snapshot()), 1)
        self.assertEqual(len(self.observations("router")), 1)
        self.assertEqual(len(self.observations("implementation")), 1)
        self.assertEqual(len(self.observations("verifier")), 1)

    def test_independent_listener_relays_deployment_without_creating_a_second_ticket(self):
        ticket = self.wait_for_deployment("listener")
        current = self.event(ticket, "wallet-relayed-deployment")
        with local_listener(self) as (url, token):
            denied = request(url, "/events", self.source, current)
            self.assertEqual(denied.status, 401)
            self.assertEqual(self.ticket(ticket)["state"], "waiting_deployment")
            accepted = request(url, "/events", token, current)
            repeated = request(url, "/events", token, current)
            self.assertEqual((accepted.status, repeated.status), (202, 200))
            self.assertEqual(accepted.body, repeated.body)
            self.assertEqual(accepted.body["state"], "verification_ready")
        self.wait_for_status(ticket, "delivered")
        self.assertEqual(len(self.snapshot()), 1)
        self.assertEqual(len(self.observations("verifier")), 1)

    def test_finish_retires_outstanding_verification_and_late_ci(self):
        ticket = self.wait_for_deployment("finish")
        self.ok(request(self.url,"/v2/board/queue",self.control,dict(
            action="finish",ticketId=ticket,revision=self.ticket(ticket)["revision"])))
        self.assertEqual(self.ticket(ticket)["verification"]["assessment"],
                         {"status":"incomplete","reason":"ownerFinished"})
        observed = self.observe(self.event(ticket, "wallet-ci-after-finish"))
        self.assertEqual(observed.body["state"], "observed")
        self.assertTrue(self.ticket(ticket)["queue"]["finished"])
        self.assertFalse(self.observations("verifier"))

    def test_stop_records_deployment_fact_without_starting_verification(self):
        ticket = self.wait_for_deployment("stop")
        self.ok(request(self.url, f"/v2/tickets/{ticket}/stop", self.control, {}))
        observed = self.observe(self.event(ticket, "wallet-ci-after-stop"))
        self.assertEqual(observed.status, 202, observed.body)
        self.assertEqual(observed.body["state"], "observed", observed.body)
        time.sleep(0.35)
        self.assertEqual(self.ticket(ticket)["state"], "stopped")
        self.assertFalse(self.observations("verifier"))

    def test_current_deployment_for_a_revised_plan_is_kept_as_fact(self):
        ticket = self.wait_for_deployment("decision")
        self.record_owner_decision(ticket)
        card = self.ticket(ticket)
        self.assertEqual(card["state"], "review")
        self.assertEqual(card["verification"]["assessment"], {"status": "stale", "reason": "basisChanged"})
        recorded = self.observe(self.event(ticket, "wallet-ci-old-basis"))
        self.assertEqual(recorded.status, 202, recorded.body)
        self.assertEqual(recorded.body["state"], "observed", recorded.body)
        time.sleep(0.35)
        self.assertEqual(self.ticket(ticket)["state"], "review")
        self.assertFalse(self.observations("verifier"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("gateway", type=Path)
    args = parser.parse_args()
    DeploymentE2E.gateway = args.gateway.resolve(strict=True)
    suite = unittest.TestSuite(
        DeploymentE2E(name) for name in DeploymentE2E.__dict__ if name.startswith("test_")
    )
    sys.exit(not unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful())
