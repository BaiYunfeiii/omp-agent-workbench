"""Exercise the live execution ceiling with temporary Gateway state."""

import argparse
from pathlib import Path
import time
import unittest

from gateway_e2e import GatewayE2E, request


class ExecutionLimitE2E(GatewayE2E):
    def budget(self):
        return self.ok(request(self.url, "/v2/execution-limit", self.control))

    def set_limit(self, limit, revision):
        return request(self.url, "/v2/execution-limit", self.control, {
            "limit": limit,
            "revision": revision,
        })

    def stop(self, ticket):
        self.ok(request(self.url, f"/v2/tickets/{ticket}/stop", self.control, {}))

    def submit(self, event):
        response = self.inbox(event)
        self.assertEqual(response.status, 202, response.body)
        return response.body["ticketId"]

    def worker_tickets(self):
        return {worker["ticketId"] for worker in self.observations("worker")}

    def test_lowering_drains_without_relaunching_and_raising_starts_queued_work(self):
        self.start_gateway(launch=True)
        initial = self.budget()
        self.assertEqual((initial["limit"], initial["occupied"], initial["uncertain"]), (1, 0, 0))
        forbidden = request(self.url, "/v2/execution-limit", self.source, {
            "limit": 4,
            "revision": initial["revision"],
        })
        self.assertIn(forbidden.status, (401, 403))
        self.assertEqual(self.set_limit(0, initial["revision"]).status, 422)
        raised = self.ok(self.set_limit(4, initial["revision"]))
        self.assertEqual(raised["limit"], 4)
        self.assertEqual(self.set_limit(2, initial["revision"]).status, 409)

        admitted = [self.submit(f"parallel-{number}") for number in range(4)]
        self.wait_for("four distinct Worker launches", lambda: self.worker_tickets() == set(admitted))
        lowered = self.ok(self.set_limit(1, raised["revision"]))
        self.assertEqual((lowered["limit"], lowered["occupied"], lowered["uncertain"]), (1, 4, 0))
        fifth = self.submit("parallel-4")
        sixth = self.submit("parallel-5")
        replay = self.inbox("parallel-4")
        self.assertEqual(replay.status, 200, replay.body)
        self.assertEqual(replay.body["ticketId"], fifth)
        time.sleep(0.45)  # Give the scheduler time to drain or launch if it violated the ceiling.
        self.assertEqual(self.budget()["occupied"], 4)
        self.assertEqual(self.worker_tickets(), set(admitted))
        self.assertEqual((self.ticket(fifth)["state"], self.ticket(sixth)["state"]), ("queued", "queued"))

        for ticket in admitted[:3]:
            self.stop(ticket)
        self.wait_for("capacity to drain to the lowered ceiling", lambda: self.budget()["occupied"] == 1)
        time.sleep(0.45)
        self.assertEqual(self.ticket(fifth)["state"], "queued")
        self.assertEqual(self.worker_tickets(), set(admitted))

        restored = self.ok(self.set_limit(2, lowered["revision"]))
        self.wait_for("the next Worker after raising the ceiling", lambda: fifth in self.worker_tickets())
        self.assertEqual(self.budget()["occupied"], 2)
        self.assertEqual(self.ticket(sixth)["state"], "queued")
        self.assertEqual(self.worker_tickets(), set(admitted) | {fifth})

        for ticket in (sixth, admitted[-1], fifth):
            self.stop(ticket)
        self.wait_for("all remaining Workers to stop", lambda: self.budget()["occupied"] == 0)
        self.kill_gateway()
        self.start_gateway(launch=True)
        self.assertEqual(self.budget(), {
            "limit": 2,
            "occupied": 0,
            "uncertain": 0,
            "revision": restored["revision"],
        })
        self.assertEqual(self.worker_tickets(), set(admitted) | {fifth})


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("gateway", type=Path, help="path to the built Gateway executable")
    args = parser.parse_args()
    ExecutionLimitE2E.gateway = args.gateway.resolve(strict=True)
    unittest.main(
        argv=[__file__],
        defaultTest="ExecutionLimitE2E.test_lowering_drains_without_relaunching_and_raising_starts_queued_work",
        verbosity=2,
    )
