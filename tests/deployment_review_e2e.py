"""Exercise the deployment review point across a real Gateway restart."""

import argparse
from contextlib import closing
from pathlib import Path
import sqlite3
import sys
import unittest

from deployment_e2e import DeploymentE2E


class DeploymentReviewE2E(DeploymentE2E):
    def verifier_fixture(self, mode):
        fixture = super().verifier_fixture(mode)
        if mode == "development":
            fixture.append("0")
        return fixture

    def test_due_review_neither_releases_the_gate_nor_prompts_a_person(self):
        ticket = self.wait_for_deployment("scheduled-review")
        handoff = self.observations("handoff")[0]
        self.assertEqual(handoff["changedReview"], 409, handoff)

        def completed_review():
            review = self.ticket(ticket).get("deploymentReview")
            return review if review and review["state"] == "still_waiting" else None

        recorded = self.wait_for("one scheduled local evidence recheck", completed_review)
        self.assertEqual(recorded["deadlineMs"], 0)
        self.assertGreater(recorded["reviewedAtMs"], 0)
        self.assertEqual(self.ticket(ticket)["state"], "waiting_deployment")
        self.assertFalse(self.observations("verifier"))
        self.assertEqual(len(self.observations("router")), 1)
        self.assertEqual(len(self.observations("implementation")), 1)
        self.assertFalse(any(
            session["questions"] for session in self.ticket(ticket)["sessions"]
        ))
        with closing(sqlite3.connect(self.db_path.as_uri() + "?mode=ro", uri=True)) as db:
            self.assertEqual(db.execute("SELECT count(*) FROM question_notifications").fetchone()[0], 0)

        self.kill_gateway()
        self.start_gateway(launch=True)
        self.assertEqual(self.ticket(ticket)["deploymentReview"], recorded)
        self.assertEqual(self.ticket(ticket)["state"], "waiting_deployment")
        untrusted_version = self.event(ticket, "outdated-review-test", deployment="older-service")
        self.assertEqual(self.observe(untrusted_version).body["state"], "observed")
        self.assertEqual(self.ticket(ticket)["deploymentReview"], recorded)
        self.assertFalse(self.observations("verifier"))

        exact = self.observe(self.event(ticket, "exact-review-test"))
        self.assertEqual((exact.status, exact.body["state"]), (202, "verification_ready"))
        committed = self.wait_for_status(ticket, "delivered")
        self.assertEqual(committed["deploymentReview"], recorded)
        self.assertEqual(len(self.observations("verifier")), 1)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("gateway", type=Path)
    args = parser.parse_args()
    DeploymentReviewE2E.gateway = args.gateway.resolve(strict=True)
    suite = unittest.TestSuite([
        DeploymentReviewE2E("test_due_review_neither_releases_the_gate_nor_prompts_a_person"),
    ])
    sys.exit(not unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful())
