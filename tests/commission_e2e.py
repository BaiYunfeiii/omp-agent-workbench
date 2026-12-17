"""Scope, control, listener and metadata regressions using an isolated Gateway."""

import argparse
import json
import shutil
from contextlib import contextmanager
import os
from pathlib import Path
import re
import subprocess
import sys
import time
import unittest
from uuid import uuid4

from gateway_e2e import GatewayE2E, request


WALLET = "核对电子钱包 AC-06 双账户占用、多明细入金和出库重试"


@contextmanager
def local_listener(test):
    token = "listener-" + uuid4().hex
    env = dict(os.environ)
    env.pop("OMP_WORKBENCH_TOKEN", None)
    env.pop("OMP_WORKBENCH_LISTENER_PORT", None)
    env.update({
        "OMP_WORKBENCH_URL": test.url,
        "OMP_WORKBENCH_SOURCE_TOKEN": test.source,
        "OMP_WORKBENCH_LISTENER_TOKEN": token,
    })
    log = test.directory / "listener.log"
    flags = subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0
    with log.open("wb") as output, subprocess.Popen(
        [str(test.gateway), "listener"], stdout=output, stderr=output,
        stdin=subprocess.DEVNULL, env=env, creationflags=flags,
    ) as listener:
        try:
            pattern = re.compile(r"OMP_WORKBENCH_LISTENER_URL=(http://127\.0\.0\.1:\d+)")
            address = test.wait_for("the independent listener", lambda: pattern.search(log.read_text(encoding="utf-8")))
            yield address.group(1), token
        finally:
            listener.terminate()
            listener.wait(timeout=5)


class CommissionE2E(GatewayE2E):

    def launch_config(self):
        config = super().launch_config()
        config["developmentWorker"] = self.fixture("development")
        return config

    def owner(self, event, scope, paused=False):
        return request(self.url, "/v2/owner/inbox", self.control, {
            "eventId": event, "kind": "request", "text": WALLET, "scope": scope, "paused": paused,
        })

    def gate(self, ticket, paused, revision, token=None):
        return request(self.url, f"/v2/tickets/{ticket}/execution-gate", token or self.control, {
            "paused": paused, "revision": revision,
        })

    def worker(self, ticket):
        return self.wait_for("the correct Worker to start", lambda: next(
            (item for item in self.observations("worker") if item["ticketId"] == ticket), None,
        ))

    def stop(self, ticket):
        self.ok(request(self.url, f"/v2/tickets/{ticket}/stop", self.control, {}))

    def test_owner_commission_and_hold_preserve_exact_scope(self):
        self.start_gateway(launch=True)
        self.assertEqual(request(self.url, "/v2/inbox", self.source, {
            "eventId": "same-wallet-event", "kind": "request", "text": WALLET, "scope": "implement",
        }).status, 403)
        research = self.ok(self.inbox("same-wallet-event", WALLET))
        self.assertEqual(self.worker(research["ticketId"])["entrypoint"], "worker")
        self.assertEqual(self.worker(research["ticketId"])["grant"], "research")

        implementation = self.ok(self.owner("same-wallet-event", "implement"))
        held = self.ok(self.owner("wallet-held", "implement", paused=True))
        self.assertNotEqual(research["ticketId"], implementation["ticketId"])
        held_id = held["ticketId"]
        implementation_id = implementation["ticketId"]
        self.assertEqual(held["state"], "paused")
        self.assertTrue(self.ticket(held_id)["paused"])
        self.assertEqual(self.owner("same-wallet-event", "research").status, 409)
        self.assertEqual(self.owner("wallet-held", "implement", paused=True).body, held)
        self.assertEqual(request(self.url, f"/v2/receipts/{held['receiptId']}", self.source).status, 404)
        self.assertEqual(self.ok(request(self.url, f"/v2/owner/receipts/{held['receiptId']}", self.control)), held)
        self.set_policy("implement")
        self.stop(research["ticketId"])
        worker = self.worker(implementation_id)
        self.assertEqual((worker["entrypoint"], worker["grant"]), ("development", "implement"))
        ticket = self.ticket(implementation_id)
        session = ticket["sessions"][0]
        question = session["questions"][0]
        token = (self.directory / ("run-" + implementation_id + ".txt")).read_text(encoding="utf-8")
        identity = {"ticketId": implementation_id, "sessionId": worker["sessionId"], "instanceId": worker["instanceId"]}
        self.ok(request(self.url, "/v2/session/report", token, {
            **identity, "operation": "resolve", "questionId": question["id"], "version": question["version"],
            "summary": "Synthetic discussion has been resolved",
        }))
        self.assertEqual(request(self.url, "/v2/session/report", token, {
            **identity, "operation": "deliver", "summary": "Implementation self-reports success",
        }).status, 409)
        self.stop(implementation_id)
        stopped = self.wait_for("the stopped writer's uncertain resource", lambda:
            (lambda item: item if any(claim["uncertain"] for claim in item["resourceClaims"]) else None)(
                self.ticket(implementation_id)
            ))
        self.assertEqual(list(self.project.iterdir()), [])
        self.ok(request(self.url, f"/v2/tickets/{implementation_id}/reconcile-effects", self.control, {
            "revision": stopped["revision"], "evidence": "Isolated fixture worktree was checked and remained empty.",
        }))

        time.sleep(0.4)
        self.assertEqual(len(self.observations("router")), 2)
        original = self.ticket(held_id)
        self.assertEqual(self.gate(held_id, False, original["revision"], self.source).status, 403)
        self.assertEqual(self.gate(held_id, False, original["revision"] + 1).status, 409)
        self.ok(self.gate(held_id, False, original["revision"]))
        self.assertEqual(self.worker(held_id)["grant"], "implement")
        self.assertEqual([route["envelope"]["scope"] for route in self.observations("router")],
                         ["research", "implement", "implement"])
        self.assertEqual(len(self.snapshot()), 3)
        self.stop(held_id)

    def test_label_compare_and_set_survives_replayed_listener_input(self):
        self.start_gateway()
        data = {"eventId": "wallet-labels", "kind": "request", "text": WALLET, "tags": ["钱包", "ID-001"]}
        result = request(self.url, "/v2/inbox", self.source, data)
        ticket_id = self.ok(result)["ticketId"]
        initial = self.ticket(ticket_id)
        path = f"/v2/tickets/{ticket_id}/tags"
        change = {"revision": initial["tagsRevision"], "tags": ["钱包", "ID-0010"]}
        self.assertEqual(request(self.url, path, self.source, change).status, 403)
        self.ok(request(self.url, path, self.control, change))
        self.assertEqual(request(self.url, path, self.control, change).status, 409)
        duplicate = request(self.url, "/v2/inbox", self.source, data)
        self.assertEqual((duplicate.status, duplicate.body), (200, result.body))
        self.assertEqual(self.ticket(ticket_id)["tags"], change["tags"])
        self.assertEqual(self.ticket(ticket_id)["revision"], initial["revision"])

    def test_owner_continues_existing_clarification_with_current_decision(self):
        self.set_policy("clarify")
        self.start_gateway(launch=True)
        ticket = self.ok(self.inbox("waiting-for-wallet-clarification", WALLET))["ticketId"]
        self.wait_for("Router saved the clarification", lambda: self.ticket(ticket)["state"] == "clarify")
        old = self.ticket(ticket)
        self.assertEqual(old["clarification"], "external")
        blocked = {"ticketId":ticket, "revision":old["revision"], "eventId":"external", "action":"discuss"}
        self.assertEqual(request(self.url, "/v2/board/review", self.control, blocked).status, 409)
        owner = self.bind(ticket_id=ticket)
        path = "/v2/session/continue"
        old = self.ticket(ticket)
        request_body = {
            **owner, "eventId": "current-wallet-clarification", "revision": old["revision"],
            "decisionRevision": 0, "text": "按已确认的冻结口径继续原调研。",
        }
        self.assertEqual(request(self.url, path, self.source, request_body).status, 403)
        quote = "本人确认：冻结仍允许厂商入金，现有余额占用保持。"
        self.ok(request(self.url, "/v2/session/decisions", self.control, {
            **owner, "subject": "wallet-freeze", "nodeId": "explicit-owner-node", "quote": quote,
        }))
        self.assertEqual(request(self.url, path, self.control, request_body).status, 409)
        current = self.ticket(ticket)
        approval = {**request_body, "revision": current["revision"], "decisionRevision": current["decisionRevision"]}
        self.set_policy("research")
        self.ok(request(self.url, path, self.control, approval))
        self.ok(request(self.url, path, self.control, approval))
        self.assertEqual(request(self.url, path, self.control, {**approval, "text": "unexpected"}).status, 409)
        self.assertEqual(self.worker(ticket)["grant"], "research")
        self.assertEqual(len(self.snapshot()), 1)
        self.assertEqual(len(self.observations("router")), 2)
        reviewed = self.observations("router")[-1]["envelope"]
        self.assertEqual((reviewed["scope"], reviewed["continuation"]), ("research", approval["text"]))
        decided, = reviewed["ownerEvidence"]["decisions"]
        self.assertEqual((decided["quote"], decided["nodeId"]), (quote, "explicit-owner-node"))
        self.stop(ticket)

    def test_prebuilt_launch_profiles(self):
        app = self.directory / "试用 工作台"
        (app / "omp").mkdir(parents=True)
        extension = app / "omp/workbench.ts"
        extension.touch()
        exe = Path(shutil.copy2(self.gateway, app))
        omp = self.directory / "omp.exe"
        omp.touch()  # Configuration must never execute this fixture.
        output = self.directory / "launch.json"

        def configure(*args):
            return subprocess.run([exe, "configure", output, self.project, *args], capture_output=True)

        self.assertNotEqual(configure("omp.exe").returncode, 0)
        wrapper = self.directory / "omp.cmd"
        wrapper.touch()
        self.assertNotEqual(configure(wrapper).returncode, 0)
        self.assertFalse(output.exists())
        self.assertEqual(configure().returncode, 0)
        manual = {"cwd": str(self.project), "activation": [str(exe), "activate"]}
        self.assertEqual(json.loads(output.read_bytes()), manual)
        self.assertNotEqual(configure(omp).returncode, 0)
        self.assertEqual(json.loads(output.read_bytes()), manual)
        output = self.directory / "research.json"
        self.assertEqual(configure(omp).returncode, 0)
        managed = json.loads(output.read_bytes())
        self.assertEqual(managed["ompRouter"], [str(omp)])
        self.assertEqual(managed["worker"], [
            str(omp), "--tools", "ask,workbench_report", "--extension", str(extension),
        ])
        self.assertEqual(managed["boardWorker"], [str(omp), "--extension", str(extension)])
        self.assertIs(managed["boardInheritApproval"], True)
        self.launch_config = lambda: {**managed, "router": self.fixture("router")}
        self.spawn_gateway(launch=True)
        self.assertNotEqual(self.process.wait(timeout=5), 0)
        self.assertIn("choose either router or ompRouter", self.read_log())

    def test_independent_loopback_listener_authentication_and_replay(self):
        self.start_gateway()
        with local_listener(self) as (url, token):
            data = {"eventId": "wallet-relayed", "kind": "request", "text": WALLET}
            self.assertEqual(request(url, "/events", self.source, data).status, 401)
            self.assertEqual(self.snapshot(), [])
            self.assertEqual(request(url, "/events", token, {"kind":"unknown"}).status, 422)
            self.assertEqual(request(url, "/events", token, {**data, "text":"x" * 65536}).status, 413)
            accepted = request(url, "/events", token, data)
            repeated = request(url, "/events", token, data)
            self.assertEqual((accepted.status, repeated.status), (202, 200))
            self.assertEqual(accepted.body, repeated.body)
            self.assertEqual(request(url, "/events", token, {**data, "text": "Different material"}).status, 409)
            self.assertEqual(self.ticket(accepted.body["ticketId"])["scope"], "research")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("gateway", type=Path)
    args = parser.parse_args()
    CommissionE2E.gateway = args.gateway.resolve(strict=True)
    suite = unittest.TestSuite(CommissionE2E(name) for name in (
        "test_owner_commission_and_hold_preserve_exact_scope",
        "test_label_compare_and_set_survives_replayed_listener_input",
        "test_prebuilt_launch_profiles",
        "test_independent_loopback_listener_authentication_and_replay",
        "test_owner_continues_existing_clarification_with_current_decision",
    ))
    sys.exit(not unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful())
