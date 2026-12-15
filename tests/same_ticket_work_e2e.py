"""Exercise two-worktree child scheduling and native-style handoff in an isolated Gateway."""

import argparse
import json
import os
from pathlib import Path
import sys
import time
import unittest
from uuid import uuid4

from gateway_e2e import GatewayE2E, record, request
from project_profiles_e2e import wait_for_marker


MAIN = "wallet-main"
CHILD = "wallet-ac06-child"
FORBIDDEN = "other-project"
OBJECTIVE = "Check the independent AC-06 prepaid balance branch"
RESULT = "AC-06: 500 prepaid and 100 discount units are independently reserved"


def fixture_worker(directory, project):
    cwd = Path.cwd()
    assert cwd.resolve() == (directory / project).resolve(), cwd
    for name in ("OMP_WORKBENCH_TOKEN", "OMP_WORKBENCH_SOURCE_TOKEN", "OMP_WORKBENCH_LISTENER_TOKEN"):
        assert name not in os.environ, name
    url = os.environ["OMP_WORKBENCH_URL"]
    token = os.environ["OMP_WORKBENCH_RUN"]
    ticket = os.environ["OMP_WORKBENCH_TICKET"]
    child = os.environ.get("OMP_WORKBENCH_CHILD_ID")
    identity = {"ticketId": ticket, "sessionId": str(uuid4()), "instanceId": str(uuid4())}
    bound = request(url, "/v2/session/bind", token, {**identity, "cwd": str(cwd)})
    assert bound.status // 100 == 2, (bound.status, bound.body)
    (directory / ("token-" + identity["sessionId"])).write_text(token, encoding="utf-8")
    seen_primary = (directory / "first-primary").exists()
    if child is None and not seen_primary:
        (directory / "first-primary").touch()
    completed_children = []
    if child is None and seen_primary:
        context = request(url, "/v2/session/context", token, identity)
        assert context.status == 200, (context.status, context.body)
        completed_children = context.body["children"]
    record(directory, "starts", {
        **identity,
        "project": project,
        "cwd": str(cwd),
        "childId": child,
        "scope": os.environ["OMP_WORKBENCH_SCOPE"],
        "prompt": os.environ["OMP_WORKBENCH_PROMPT"],
        "completedChildren": completed_children,
    })
    if child is not None:
        wait_for_marker(directory, "allow-child-report")
        report = request(url, "/v2/session/child-result", token, {
            **identity, "childId": child, "summary": RESULT,
        })
        record(directory, "reported", {"childId": child, "status": report.status})
        assert report.status == 204, (report.status, report.body)
        wait_for_marker(directory, "allow-child-exit")
        if (directory / "unclean-child-exit").exists():
            raise SystemExit(7)
    elif (directory / "yield-mode").exists() and not seen_primary:
        wait_for_marker(directory, "allow-yield")
        yielded = request(url, "/v2/session/yield", token, {**identity, "decisionRevision": 0})
        record(directory, "yielded", {"status": yielded.status})
        assert yielded.status == 204, (yielded.status, yielded.body)
        wait_for_marker(directory, "allow-primary-exit")
    else:
        wait_for_marker(directory, "complete-primary")


class SameTicketWorkE2E(GatewayE2E):
    def setUp(self):
        super().setUp()
        for project in (MAIN, CHILD, FORBIDDEN):
            (self.directory / project).mkdir()
        self.set_policy("implement")

    def cleanup_processes(self):
        # Let isolated fixtures close their inherited Windows handles even
        # after an assertion aborts the normal stop-and-wait path.
        (self.directory / "shutdown").touch()
        deadline = time.monotonic() + 3
        while (
            self.process is not None and self.process.poll() is None and
            hasattr(self, "url") and time.monotonic() < deadline
        ):
            try:
                response = request(self.url, "/v2/execution-limit", self.control)
            except OSError:
                break
            if response.status != 200 or response.body["occupied"] == 0:
                break
            time.sleep(0.05)
        super().cleanup_processes()

    def launch_config(self):
        config = super().launch_config()
        config["projects"] = {
            project: {
                "cwd": str(self.directory / project),
                "developmentWorker": [
                    sys.executable, str(Path(__file__).resolve()), "--worker", str(self.directory), project,
                ],
                "verifier": [sys.executable, "-c", "raise SystemExit('unexpected verifier launch')"],
            }
            for project in (MAIN, CHILD, FORBIDDEN)
        }
        config["projects"][MAIN]["childProfiles"] = [CHILD]
        return config

    def budget(self):
        return self.ok(request(self.url, "/v2/execution-limit", self.control))

    def starts(self):
        return self.observations("starts")

    def open_ticket(self, cap):
        self.start_gateway(launch=True)
        if cap != 1:
            self.ok(request(self.url, "/v2/execution-limit", self.control, {
                "limit": cap, "revision": self.budget()["revision"],
            }))
        accepted = request(self.url, "/v2/owner/inbox", self.control, {
            "eventId": "wallet-child-fixture", "kind": "request", "scope": "implement",
            "text": "Implement and verify the two-wallet synthetic AC-06 story",
            "projectId": MAIN,
        })
        self.assertEqual(accepted.status, 202, accepted.body)
        ticket = accepted.body["ticketId"]
        parent = self.wait_for("primary work bound", self.starts)[0]
        self.assertEqual(
            (parent["ticketId"], parent["project"], parent["scope"], parent["childId"]),
            (ticket, MAIN, "implement", None),
        )
        return ticket, parent

    def token(self, identity):
        return (self.directory / ("token-" + identity["sessionId"])).read_text(encoding="utf-8")

    @staticmethod
    def identity(recorded):
        return {key: recorded[key] for key in ("ticketId", "sessionId", "instanceId")}

    def enroll(self, session, token, **overrides):
        data = {
            **self.identity(session),
            "requestId": "balance-check",
            "objective": OBJECTIVE,
            "decisionRevision": 0,
            "projectId": CHILD,
            **overrides,
        }
        return request(self.url, "/v2/session/children", token, data)

    def child(self, ticket, child_id):
        return next(item for item in self.ticket(ticket)["children"] if item["id"] == child_id)

    def stop_and_wait(self, ticket):
        self.ok(request(self.url, f"/v2/tickets/{ticket}/stop", self.control, {}))
        self.wait_for("known process exits after stop", lambda: self.budget()["occupied"] == 0)

    def test_active_parent_and_distinct_child_share_ticket_but_not_authority(self):
        ticket, parent = self.open_ticket(2)
        parent_token = self.token(parent)
        self.assertIn(self.enroll(parent, self.source).status, (401, 403))
        forged = {**parent, "instanceId": str(uuid4())}
        self.assertIn(self.enroll(forged, parent_token).status, (401, 403, 409))
        self.assertIn(self.enroll(parent, parent_token, projectId=FORBIDDEN).status, (403, 409, 422))
        self.assertEqual(self.enroll(parent, parent_token, decisionRevision=1).status, 409)
        created = self.enroll(parent, parent_token, scope="publish")
        if created.status == 422:
            created = self.enroll(parent, parent_token)
        self.assertEqual(created.status, 202, created.body)
        self.assertEqual(created.body["scope"], "implement")
        child_id = created.body["id"]
        replay = self.enroll(parent, parent_token)
        self.assertEqual((replay.status, replay.body["id"]), (200, child_id))
        self.assertEqual(self.enroll(parent, parent_token, objective="Different intent").status, 409)
        child = self.wait_for("distinct child work bound", lambda: next(
            (run for run in self.starts() if run["childId"] == child_id), None,
        ))
        child_token = self.token(child)
        self.assertNotEqual(child_token, parent_token)
        self.assertEqual((child["ticketId"], child["project"], child["scope"]), (ticket, CHILD, "implement"))
        card = self.ticket(ticket)
        self.assertEqual([(item["id"], item["state"]) for item in card["children"]], [(child_id, "running")])
        self.assertEqual(
            {session["id"] for session in card["sessions"] if session["active"]},
            {parent["sessionId"], child["sessionId"]},
        )
        self.assertEqual(self.budget()["occupied"], 2)
        self.assertNotIn(child_token, json.dumps(card))

        self.assertIn(self.enroll(child, child_token, requestId="delegation-by-child").status, (401, 403, 409))
        delivery = request(self.url, "/v2/session/report", child_token, {
            **self.identity(child), "operation": "deliver", "summary": "Claimed full delivery",
        })
        self.assertIn(delivery.status, (401, 403, 409))
        bogus_handoff = request(self.url, "/v2/session/verification", child_token, {
            **self.identity(child),
            "basis": {
                "integration": "fake", "environment": "fake", "deployment": "fake",
                "assets": "fake", "suite": "fake", "decisionRevision": 0,
            },
        })
        self.assertIn(bogus_handoff.status, (401, 403, 409))

        owner_session = self.bind(ticket_id=ticket)
        queued = self.enroll(owner_session, self.control, requestId="queued-behind-stop")
        self.assertEqual(queued.status, 202, queued.body)
        queued_id = queued.body["id"]
        self.assertEqual(self.child(ticket, queued_id)["state"], "queued")
        (self.directory / "allow-child-report").touch()
        self.wait_for("child report recorded", lambda: self.child(ticket, child_id)["state"] == "reported")
        self.assertEqual(self.budget()["occupied"], 2)
        self.assertNotEqual(self.ticket(ticket)["state"], "delivered")

        self.stop_and_wait(ticket)
        self.assertEqual(self.ticket(ticket)["state"], "stopped")
        self.assertEqual(self.child(ticket, queued_id)["state"], "stopped")
        self.assertIn(self.child(ticket, child_id)["state"], ("stopped", "unknown"))
        late = request(self.url, "/v2/session/child-result", child_token, {
            **self.identity(child), "childId": child_id, "summary": RESULT,
        })
        self.assertIn(late.status, (401, 403, 409))
        self.assertEqual(len(self.starts()), 2)

    def report_after_yield(self, *, project=CHILD, cap=1):
        (self.directory / "yield-mode").touch()
        ticket, parent = self.open_ticket(cap)
        accepted = self.enroll(parent, self.token(parent), projectId=project)
        self.assertEqual(accepted.status, 202, accepted.body)
        child_id = accepted.body["id"]
        if project == MAIN:
            # Leave time for multiple scheduling ticks with a free process
            # slot. The same worktree remains unavailable while main is live.
            time.sleep(0.5)
            self.assertEqual(len(self.starts()), 1)
            self.assertEqual(self.budget()["occupied"], 1)
        self.assertEqual(self.child(ticket, child_id)["state"], "queued")
        (self.directory / "allow-yield").touch()
        yielded = self.wait_for("primary received cooperative yield", lambda: self.observations("yielded"))
        self.assertEqual(yielded, [{"status": 204}])
        self.assertEqual(self.ticket(ticket)["state"], "waiting_children")
        self.assertEqual(self.child(ticket, child_id)["state"], "queued")
        self.assertEqual(self.budget()["occupied"], 1)

        (self.directory / "allow-primary-exit").touch()
        child = self.wait_for("child receives released slot", lambda: next(
            (run for run in self.starts() if run["childId"] == child_id), None,
        ))
        self.assertEqual(child["ticketId"], ticket)
        self.assertEqual(child["project"], project)
        if project == MAIN:
            self.assertEqual(Path(child["cwd"]).resolve(), Path(parent["cwd"]).resolve())
        self.assertEqual(self.budget()["occupied"], 1)
        (self.directory / "allow-child-report").touch()
        self.wait_for("child report received while it is still alive",
                      lambda: self.child(ticket, child_id)["state"] == "reported")
        self.assertEqual(len(self.starts()), 2)
        self.assertEqual(self.ticket(ticket)["state"], "waiting_children")
        self.assertEqual(self.budget()["occupied"], 1)
        return ticket, parent, child_id

    def test_yield_at_limit_one_continues_original_ticket_only_after_child_exit(self):
        ticket, parent, child_id = self.report_after_yield()
        (self.directory / "allow-child-exit").touch()

        continued = self.wait_for("fresh primary run receives the child result", lambda: next(
            (item for item in self.starts()
             if item["childId"] is None and item["sessionId"] != parent["sessionId"]), None,
        ))
        self.assertEqual((continued["ticketId"], continued["project"], continued["scope"]), (ticket, MAIN, "implement"))
        self.assertEqual(self.child(ticket, child_id)["state"], "completed")
        self.assertEqual(self.child(ticket, child_id)["result"], RESULT)
        self.assertEqual(
            [(item["id"], item["result"]) for item in continued["completedChildren"]], [(child_id, RESULT)],
        )
        self.assertNotIn(RESULT, continued["prompt"])
        self.assertEqual(len(self.snapshot()), 1)
        self.assertEqual(len(self.starts()), 3)
        self.assertEqual(self.budget()["occupied"], 1)
        self.stop_and_wait(ticket)

    def test_known_nonzero_child_exit_does_not_advance_the_primary(self):
        ticket, _, child_id = self.report_after_yield()
        (self.directory / "unclean-child-exit").touch()
        (self.directory / "allow-child-exit").touch()
        self.wait_for("known unclean exit leaves an unknown child result",
                      lambda: self.child(ticket, child_id)["state"] == "unknown")
        self.assertEqual(self.child(ticket, child_id)["result"], RESULT)
        self.assertEqual(self.budget()["occupied"], 0)
        self.assertIn(self.ticket(ticket)["state"], ("review", "waiting_children"))
        self.assertEqual(len(self.starts()), 2)
        history = self.ok(request(self.url, f"/v2/tickets/{ticket}/diagnostics", self.control))
        self.assertEqual([(r["component"], r["exitCode"]) for r in history["attempts"]], [("child", 7)])

    def test_same_worktree_child_waits_for_exact_claim_even_with_free_slot(self):
        ticket, parent, child_id = self.report_after_yield(project=MAIN, cap=2)
        (self.directory / "allow-child-exit").touch()
        continued = self.wait_for("same claim returns to the fresh primary", lambda: next(
            (item for item in self.starts()
             if item["childId"] is None and item["sessionId"] != parent["sessionId"]), None,
        ))
        self.assertEqual(Path(continued["cwd"]).resolve(), Path(parent["cwd"]).resolve())
        self.assertEqual(self.child(ticket, child_id)["state"], "completed")
        self.assertEqual(
            [(item["id"], item["result"]) for item in continued["completedChildren"]], [(child_id, RESULT)],
        )
        self.assertEqual(len(self.starts()), 3)
        self.stop_and_wait(ticket)


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "--worker":
        fixture_worker(Path(sys.argv[2]), sys.argv[3])
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("gateway", type=Path)
        args = parser.parse_args()
        SameTicketWorkE2E.gateway = args.gateway.resolve(strict=True)
        suite = unittest.TestSuite(
            SameTicketWorkE2E(name) for name in SameTicketWorkE2E.__dict__ if name.startswith("test_")
        )
        sys.exit(not unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful())
