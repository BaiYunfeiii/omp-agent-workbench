"""Exercise two trusted Gateway project profiles with disposable local Git work."""

import argparse
import json
import os
from pathlib import Path
import sys
import time
import unittest
from uuid import uuid4

from gateway_e2e import GatewayE2E, record, request
from project_policy_fixture import CREDIT, FEATURE, HOLD, TEST, commit_case, create_project, git, read_case


SHARED = "wallet-shared-test"
LOCAL = "wallet-local-only"


def wait_for_marker(directory, name):
    deadline = time.monotonic() + 25
    while time.monotonic() < deadline:
        if (directory / name).is_file():
            return
        if (directory / "shutdown").exists():
            raise RuntimeError("Gateway fixture stopped")
        time.sleep(0.05)
    raise RuntimeError(f"Timed out waiting for {name}")


def target(project, cwd):
    branch = TEST if project == SHARED else FEATURE
    commit = git(cwd, "rev-parse", branch)
    return {
        "integration": commit if project == LOCAL else git(cwd, "rev-parse", FEATURE),
        "environment": project,
        "deployment": commit,
        "assets": commit,
        "suite": "wallet-project-policy-ac06",
    }


def feature_review(cwd, directory):
    base = git(cwd, "rev-parse", TEST)
    holds = directory / "ac06-holds-worktree"
    credits = directory / "ac06-credit-worktree"
    git(cwd, "worktree", "add", "-b", "codex/ac06-holds", holds, FEATURE)
    git(cwd, "worktree", "add", "-b", "codex/ac06-credit", credits, FEATURE)
    hold_commit = commit_case(holds, "order-hold.json", HOLD)
    credit_commit = commit_case(credits, "credit-replay.json", CREDIT)
    git(cwd, "cherry-pick", "-x", hold_commit, credit_commit)
    review = {
        "source": FEATURE, "target": TEST, "base": base, "commit": git(cwd, "rev-parse", FEATURE),
    }
    assert git(cwd, "rev-parse", TEST) == base
    record(directory, "review", review)
    return review


def development(directory, project):
    cwd = Path.cwd()
    assert cwd.resolve() == (directory / project).resolve(), cwd
    url = os.environ["OMP_WORKBENCH_URL"]
    token = os.environ["OMP_WORKBENCH_RUN"]
    ticket = os.environ["OMP_WORKBENCH_TICKET"]
    identity = {"ticketId": ticket, "sessionId": str(uuid4()), "instanceId": str(uuid4())}
    bound = request(url, "/v2/session/bind", token, {**identity, "cwd": str(cwd)})
    assert bound.status // 100 == 2, (bound.status, bound.body)
    record(directory, "project-worker", {"project": project, "ticketId": ticket, "cwd": str(cwd)})
    if project == SHARED:
        if (directory / "review.jsonl").exists():
            # The second commission exists only to verify that the original
            # write claim prevented this exact same worktree from starting.
            wait_for_marker(directory, "release-second-writer")
            return
        review = feature_review(cwd, directory)
        waiting = request(url, "/v2/session/report", token, {
            **identity, "operation": "waiting", "summary": "等待隔离夹具的维护者批准转测",
        })
        assert waiting.status == 204, (waiting.status, waiting.body)
        wait_for_marker(directory, "maintainer-approved")
        assert git(cwd, "rev-parse", TEST) == review["commit"]
    else:
        commit_case(cwd, "credit-replay.json", CREDIT)
        assert TEST not in git(cwd, "branch", "--format=%(refname:short)").splitlines()
    basis = {**target(project, cwd), "decisionRevision": 0}
    accepted = request(url, "/v2/session/verification", token, {**identity, "basis": basis})
    assert accepted.status == 204, (accepted.status, accepted.body)


def observe(cwd, project):
    observation = target(project, cwd)
    assert observation["deployment"] == observation["integration"]
    assert read_case(cwd, observation["deployment"], "credit-replay.json") == CREDIT
    if project == SHARED:
        assert read_case(cwd, observation["deployment"], "order-hold.json") == HOLD
    assert not git(cwd, "remote")
    return observation


def verify(directory, project):
    cwd = Path.cwd()
    assert cwd.resolve() == (directory / project).resolve(), cwd
    job = json.load(sys.stdin)
    before = observe(cwd, project)
    assert job["basis"] == {**before, "decisionRevision": 0}
    record(directory, "project-verifier", {
        "project": project, "ticketId": job["ticketId"], "commit": before["integration"],
    })
    print(json.dumps({
        "before": before,
        "after": observe(cwd, project),
        "cases": [{"id": "AC-06-integration", "target": observe(cwd, project), "verdict": "pass"}],
    }), flush=True)


class ProjectProfilesE2E(GatewayE2E):
    def setUp(self):
        super().setUp()
        self.changed = False
        self.shared = self.directory / SHARED
        self.local = self.directory / LOCAL
        self.base = create_project(self.shared, "Integrate worktrees and wait on the local synthetic test review.")
        git(self.shared, "branch", TEST, self.base)
        create_project(self.local, "Verify the feature commit directly in this local project.")
        (self.local / "nested-directory").mkdir()
        self.set_policy("implement")

    def launch_config(self):
        config = super().launch_config()
        config["projects"] = {
            project: {
                "cwd": str(path),
                "developmentWorker": self.profile_program("development", project),
                "verifier": self.profile_program("verification", project),
            }
            for project, path in ((SHARED, self.shared), (LOCAL, self.local))
        }
        shared = config["projects"][SHARED]
        shared["integrationClaim"] = "wallet:feature"
        shared["environmentClaim"] = "wallet:test"
        if self.changed:
            shared["developmentWorker"].append("configuration-changed")
        return config

    def profile_program(self, role, project):
        return [
            sys.executable, str(Path(__file__).resolve()), "--child", role, str(self.directory), project,
        ]

    def commission(self, event, **selector):
        return request(self.url, "/v2/owner/inbox", self.control, {
            "eventId": event, "kind": "request", "scope": "implement",
            "text": "Implement and verify synthetic wallet AC-06", **selector,
        })

    def accepted_ticket(self, event, **selector):
        accepted = self.commission(event, **selector)
        self.assertEqual(accepted.status, 202, accepted.body)
        return accepted.body["ticketId"]

    def test_project_policy_waits_and_resource_claims_are_local_to_the_exact_worktree(self):
        self.start_gateway(launch=True)
        limit = self.ok(request(self.url, "/v2/execution-limit", self.control))
        self.ok(request(self.url, "/v2/execution-limit", self.control, {
            "limit": 4, "revision": limit["revision"],
        }))
        shared = self.accepted_ticket("shared-first", projectId=SHARED)
        review = self.wait_for("local fixture review", lambda: self.observations("review"))[0]
        second = self.accepted_ticket("same-write-target", projectId=SHARED)
        local = self.accepted_ticket("local-only", cwd=str(self.local / "nested-directory"))
        self.wait_for("local project independent verification", lambda: self.ticket(local)["state"] == "delivered")
        self.wait_for("same-project Writer is queued behind its exact claim",
                      lambda: self.ticket(second)["state"] == "ready")

        self.assertEqual(self.ticket(shared)["projectId"], SHARED)
        self.assertEqual(self.ticket(local)["projectId"], LOCAL)
        self.assertNotEqual(self.ticket(shared)["state"], "delivered")
        self.assertEqual(git(self.shared, "rev-parse", TEST), self.base)
        self.assertEqual(review["target"], TEST)
        self.assertEqual(
            [(item["project"], item["ticketId"]) for item in self.observations("project-worker")],
            [(SHARED, shared), (LOCAL, local)],
        )
        self.assertEqual(
            [item["ticketId"] for item in self.observations("project-verifier")],
            [local],
        )
        budget = self.ok(request(self.url, "/v2/execution-limit", self.control))
        self.assertEqual((budget["limit"], budget["occupied"]), (4, 1))

        git(self.shared, "update-ref", "refs/heads/" + TEST, review["commit"], self.base)
        (self.directory / "maintainer-approved").touch()
        self.wait_for("shared review independently verified", lambda: self.ticket(shared)["state"] == "delivered")
        self.wait_for("same writer admitted after exact confirmation", lambda: any(
            item["ticketId"] == second for item in self.observations("project-worker")
        ))
        self.assertEqual(
            self.ticket(shared)["verification"]["basis"]["integration"],
            review["commit"],
        )
        self.assertEqual(
            [(item["project"], item["ticketId"]) for item in self.observations("project-verifier")],
            [(LOCAL, local), (SHARED, shared)],
        )
        self.ok(request(self.url, f"/v2/tickets/{second}/stop", self.control, {}))
        self.wait_for("stopped second writer leaves its slot", lambda: self.ok(
            request(self.url, "/v2/execution-limit", self.control)
        )["occupied"] == 0)

    def test_restart_with_changed_profile_pin_holds_existing_request(self):
        self.start_gateway(launch=True)
        held = self.commission("held-profile", projectId=SHARED, paused=True)
        self.assertEqual(held.status, 202, held.body)
        raw = {"kind": "request", "eventId": "untrusted-selector", "text": "Investigate", "projectId": LOCAL}
        self.assertIn(request(self.url, "/v2/inbox", self.source, raw).status, (403, 422))
        conflicting = self.commission("contradictory", projectId=SHARED, cwd=str(self.local))
        self.assertEqual(conflicting.status, 422, conflicting.body)

        self.kill_gateway()
        self.changed = True
        self.start_gateway(launch=True)
        repeated = self.commission("held-profile", projectId=SHARED, paused=True)
        self.assertEqual((repeated.status, repeated.body), (200, held.body))
        ticket = held.body["ticketId"]
        revision = self.ticket(ticket)["revision"]
        self.ok(request(self.url, f"/v2/tickets/{ticket}/execution-gate", self.control, {
            "paused": False, "revision": revision,
        }))
        self.wait_for("changed profile visibly held", lambda: self.ticket(ticket)["state"] == "review")
        self.assertFalse(self.observations("project-worker"))
        self.assertFalse(self.observations("router"))
        local = self.accepted_ticket("unchanged-project-continues", projectId=LOCAL)
        self.wait_for("unchanged project verifies", lambda: self.ticket(local)["state"] == "delivered")
        self.assertEqual(
            [item["ticketId"] for item in self.observations("project-worker")], [local],
        )


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "--child":
        role = {"development": development, "verification": verify}[sys.argv[2]]
        role(Path(sys.argv[3]), sys.argv[4])
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("gateway", type=Path)
        args = parser.parse_args()
        ProjectProfilesE2E.gateway = args.gateway.resolve(strict=True)
        suite = unittest.TestSuite(
            ProjectProfilesE2E(name) for name in ProjectProfilesE2E.__dict__ if name.startswith("test_")
        )
        sys.exit(not unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful())
