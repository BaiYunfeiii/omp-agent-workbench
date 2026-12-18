"""B103. Observe v0.1.18 or use --current to check the scheduling contract.

Run with the v0.1.18 Gateway path. See docs/poc/020-scheduling/README.md.
Only the packaged Gateway is real. All programs, requests, files, and credentials
used by these scenarios belong to the local temporary test fixture.
"""
import argparse
import json
import os
import sys
from pathlib import Path
from uuid import uuid4

HERE = Path(__file__).resolve()
TESTS = HERE.parents[2] / "tests"
sys.path.insert(0, str(TESTS))
from board_tasks_e2e import BoardTasks
from gateway_e2e import record, request
from verification_e2e import basis


def actor(root):
    url = os.environ["OMP_WORKBENCH_URL"]
    ticket = os.environ["OMP_WORKBENCH_TICKET"]
    ref = dict(ticketId=ticket, sessionId=str(uuid4()), instanceId=str(uuid4()))
    r = request(
        url,
        "/v2/board/claim",
        os.environ["OMP_WORKBENCH_CLAIM"],
        {**ref, "cwd": str(Path.cwd()), "sessionFile": str(root / (ref["sessionId"] + ".jsonl")),},
    )
    assert r.status == 200, r.status
    first = r.body["request"] == "Implement and verify"
    current = (root / "current").exists()
    if first and (not current or r.body["verificationRequired"]):
        version = root / "wallet-deployed-version"
        attempt = int(version.read_text(encoding="utf-8")) + 1 if version.exists() else 1
        version.write_text(str(attempt), encoding="utf-8")
        op, body = "verification", {"basis": basis(attempt)}
        if (root / "deployment").exists():
            body["waitForDeployment"] = True
    else:
        op, body = "report", {"operation": "release" if current else "deliver", "summary": "A plain explanation."}
    result = request(url, "/v2/session/" + op, r.body["token"], {**ref, **body})
    record(
        root,
        "observed",
        {
            "phase": "implementation" if first else "explanation",
            "requiresVerification": r.body["verificationRequired"],
            "status": result.status,
        },
    )


class Audit(BoardTasks):
    def launch_config(self):
        cfg = super().launch_config()
        cfg["boardWorker"] = [sys.executable, "-B", str(HERE), "--actor", str(self.directory)]
        if self.scenario != "missing":
            cfg["developmentWorker"] = cfg["worker"]
            cfg["verifier"] = [
                sys.executable,
                "-B",
                str(TESTS / "verification_e2e.py"),
                "--child",
                "verifier",
                str(self.directory),
            ]
        return cfg

    def run_case(self, scenario):
        self.scenario = scenario
        if self.current:
            (self.directory / "current").touch()
        if scenario == "turn":
            self.start_gateway()
            session = self.bind()
            tid = session["ticketId"]
            self.ok(self.report(session, "deliver", summary="First reply"))
            before = self.ticket(tid)
            turn = dict(session, node="next-user-message", delivery=before["delivery"]["id"])
            self.ok(request(self.url, "/v2/session/turn", self.control, turn))
            history = self.ok(request(self.url, "/v2/tickets/" + tid + "/inspection", self.control))[
                "history"
            ]
            if self.current:
                self.assertIsNone(history[0]["decision"])
                self.assertTrue(history[0]["continued"])
            print(
                json.dumps(
                    dict(
                        case=scenario,
                        before=before["state"],
                        after=self.ticket(tid)["state"],
                        priorDecision=history[0]["decision"],
                        continued=history[0]["continued"],
                        feedbackPresent=history[0]["feedback"] is not None,
                    )
                ),
                flush=True,
            )
            return
        (self.directory / "verification-scenario").write_text(
            "repair" if scenario == "repair" else "success", encoding="utf-8"
        )
        if scenario == "deployment":
            (self.directory / "deployment").touch()
        self.start_gateway(launch=True)
        plain = "Explain the last result"
        first_text = plain if scenario == "control" else "Implement and verify"

        def submit(text, **route):
            body = dict(self.submission(self.options()), text=text, route=route)
            if self.current and scenario in ("join","continue","repair","deployment") and text == first_text:
                body["independentVerification"] = True
            return self.ok(self.post("submit", body))["ticketId"]

        tid = submit(first_text)

        def card():
            return self.ticket(tid)

        def change(action, **extra):
            packet = dict(action=action, revision=card()["revision"], ticketId=tid, **extra)
            self.ok(self.post("queue", packet))

        def settled():
            t = card()
            return not t["card"]["running"] and t["state"] in (
                "delivered",
                "clarify",
                "failed",
                "review",
                "unknown",
                "waiting_deployment",
            )

        self.wait_for("first round", settled)
        first = card()
        log = dict(case=scenario, first=first["state"], firstWorkers=len(self.observations("observed")))
        if scenario in ("join", "continue"):
            self.assertEqual(first["state"], "delivered")
            self.assertEqual(len(self.observations("verifier")), 1)
            if self.current:
                self.assertTrue(first["delivery"]["verified"])
                history = self.ok(request(self.url, "/v2/tickets/" + tid + "/inspection", self.control))["history"]
                self.assertEqual(history[0]["sessionId"],first["sessions"][0]["id"])
            if scenario == "continue":
                change("finish")
                change("continue", text=plain)
            else:
                self.assertEqual(submit(plain, ticketId=tid), tid)
            self.wait_for("second round", lambda: len(self.observations("observed")) == 2 and settled())
            log["second"] = card()["state"]
        elif scenario == "deployment":
            target = basis(1)
            packet = {k: target[k] for k in ("integration", "environment", "deployment")}
            packet.update(ticketId=tid, eventId=str(uuid4()), kind="deployment")
            receipt = self.ok(request(self.url, "/v2/context", self.source, packet))
            if self.current:
                self.wait_for("deployment verifier", lambda: card()["state"]=="delivered" and settled())
            log.update(receipt=receipt["state"], after=card()["state"])
        elif scenario == "missing":
            log["clarification"] = first.get("clarification")
        rounds = self.ok(request(self.url, "/v2/tickets/" + tid + "/inspection", self.control))["rounds"]
        log["routes"] = [p["outcome"] for p in reversed(rounds)]
        log["workers"] = self.observations("observed")
        log["checks"] = len(self.observations("verifier"))
        print(json.dumps(log), flush=True)
        if self.current:
            explicit = scenario in ("join","continue","repair","deployment")
            self.assertEqual(card()["state"], "review" if scenario=="repair" else "delivered")
            self.assertEqual(log["checks"], int(explicit))
            self.assertEqual([w["requiresVerification"] for w in log["workers"]],
                [explicit] + ([False] if scenario in ("join","continue") else []))
            self.assertTrue(all(w["status"] == 204 for w in log["workers"]))
            if scenario in ("join","continue"):
                self.assertFalse(card()["delivery"]["verified"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path, help="v0.1.18 Gateway executable")
    parser.add_argument("--actor", action="store_true", help=argparse.SUPPRESS)
    parser.add_argument("--current", action="store_true")
    args = parser.parse_args()
    if args.actor:
        actor(args.path)
    else:
        for case in ("turn", "control", "missing", "join", "continue", "repair", "deployment"):
            t = Audit()
            t.current=args.current
            t.gateway = args.path.resolve(strict=True)
            t.setUp()
            try:
                t.run_case(case)
            finally:
                t.doCleanups()
