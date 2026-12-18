"""Black-box Gateway checks with synthetic local processes and temporary state."""

import argparse
import concurrent.futures
from contextlib import closing
import json
import os
from pathlib import Path
import re
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from urllib.error import HTTPError
from urllib.request import build_opener, ProxyHandler, Request
from uuid import uuid4


class Response:
    def __init__(self, status, raw):
        self.status = status
        try:
            self.body = json.loads(raw) if raw else None
        except (UnicodeDecodeError, json.JSONDecodeError):
            self.body = raw.decode("utf-8", errors="replace")


def request(url, path, token=None, payload=None):
    headers = {}
    if token:
        headers["Authorization"] = "Bearer " + token
    data = None
    if payload is not None:
        headers["Content-Type"] = "application/json"
        data = json.dumps(payload, ensure_ascii=False).encode("utf-8")
    opener = build_opener(ProxyHandler({}))
    try:
        with opener.open(Request(url + path, headers=headers, data=data), timeout=5) as response:
            return Response(response.status, response.read())
    except HTTPError as error:
        with error:
            return Response(error.code, error.read())


def record(directory, name, value):
    with (directory / (name + ".jsonl")).open("ab", buffering=0) as stream:
        stream.write((json.dumps(value) + "\n").encode("utf-8"))


def run_fixture(mode, directory):
    if any(name in os.environ for name in (
        "OMP_WORKBENCH_TOKEN", "OMP_WORKBENCH_SOURCE_TOKEN", "OMP_WORKBENCH_LISTENER_TOKEN",
    )):
        raise RuntimeError("A child inherited a Gateway or listener credential")
    if mode == "router":
        envelope = json.load(sys.stdin)
        action = (directory / "policy.txt").read_text(encoding="utf-8").strip()
        record(directory, "router", {"envelope": envelope, "action": action})
        print(json.dumps({"action": action, "reason": "Synthetic policy fixture"}), flush=True)
        return

    if mode == "activate":
        record(directory, "activate", json.load(sys.stdin))
        time.sleep(0.35)
        print(json.dumps({"status": "attached"}), flush=True)
        return

    if mode not in ("worker", "development"):
        raise ValueError(mode)
    url = os.environ["OMP_WORKBENCH_URL"]
    token = os.environ["OMP_WORKBENCH_RUN"]
    ticket = os.environ["OMP_WORKBENCH_TICKET"]
    scope = {
        "ticketId": ticket,
        "sessionId": str(uuid4()),
        "instanceId": str(uuid4()),
    }
    result = request(url, "/v2/session/bind", token, {**scope, "cwd": str(Path.cwd())})
    if result.status // 100 != 2:
        raise RuntimeError(f"managed bind failed: {result.status} {result.body}")
    result = request(url, "/v2/session/report", token, {
        **scope,
        "operation": "question",
        "questionId": str(uuid4()),
        "summary": "Please confirm the synthetic research direction",
        "kind": "discussion",
    })
    if result.status // 100 != 2:
        raise RuntimeError(f"managed report failed: {result.status} {result.body}")
    # A test-only copy lets the caller replay this minted synthetic credential
    # after the launch is revoked without changing the production API.
    (directory / ("run-" + ticket + ".txt")).write_text(token, encoding="utf-8")
    record(directory, "worker", {
        "ticketId": ticket,
        "sessionId": scope["sessionId"],
        "instanceId": scope["instanceId"],
        "prompt": os.environ["OMP_WORKBENCH_PROMPT"],
        "entrypoint": mode,
        "grant": os.environ.get("OMP_WORKBENCH_SCOPE"),
    })
    # The process holds the one managed slot until the Gateway stops it. The
    # marker and deadline also let a fixture exit after a failed/crashed test.
    deadline = time.monotonic() + 25
    while time.monotonic() < deadline and not (directory / "shutdown").exists():
        time.sleep(0.05)


class GatewayE2E(unittest.TestCase):
    gateway = None
    legacy_gateway = None
    notifications = "off"

    def setUp(self):
        workspace = tempfile.TemporaryDirectory(prefix="omp-workbench-e2e-")
        self.addCleanup(self.cleanup_workspace, workspace)
        self.directory = Path(workspace.name)
        self.db_path = self.directory / "workbench.sqlite"
        self.project = self.directory / "same synthetic project"
        self.project.mkdir()
        self.control = "control-" + uuid4().hex
        self.source = "source-" + uuid4().hex
        self.process = None
        self.startups = 0
        self.addCleanup(self.cleanup_processes)

    def fixture(self, mode):
        return [sys.executable, str(Path(__file__).resolve()), "--fixture", mode, str(self.directory)]

    def set_policy(self, action):
        (self.directory / "policy.txt").write_text(action, encoding="utf-8")

    def launch_config(self):
        return {
            "cwd": str(self.project),
            "router": self.fixture("router"),
            "worker": self.fixture("worker"),
            "activation": self.fixture("activate"),
            "newConsole": False,
        }

    def start_gateway(self, launch=False, gateway=None, *, port=0):
        self.spawn_gateway(launch, gateway, port=port)
        self.url = self.wait_for("Gateway startup address", self.startup_address)

    def spawn_gateway(self, launch=False, gateway=None, *, port=0):
        self.startups += 1
        self.log = self.directory / f"gateway-{self.startups}.log"
        env = {key: value for key, value in os.environ.items() if key.upper() in {
            "PATH", "PATHEXT", "SYSTEMROOT", "SYSTEMDRIVE", "WINDIR", "COMSPEC", "TEMP", "TMP",
        }}
        env.update({
            "OMP_WORKBENCH_PORT": str(port),
            "OMP_WORKBENCH_DB": str(self.db_path),
            "OMP_WORKBENCH_NOTIFICATIONS": self.notifications,
            "OMP_WORKBENCH_TOKEN": self.control,
            "OMP_WORKBENCH_SOURCE_TOKEN": self.source,
            "OMP_WORKBENCH_LISTENER_TOKEN": "unused-upstream-fixture-" + uuid4().hex,
            "OMP_WORKBENCH_LIMIT": "1",
            "LOCALAPPDATA": str(self.directory),
            "PYTHONIOENCODING": "utf-8",
        })
        if launch:
            if not (self.directory / "policy.txt").exists():
                self.set_policy("research")
            config = self.directory / "launch.json"
            config.write_text(json.dumps(self.launch_config()), encoding="utf-8")
            env["OMP_WORKBENCH_LAUNCH"] = str(config)
        flags = subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0
        with self.log.open("wb") as output:
            self.process = subprocess.Popen(
                [str(gateway or self.gateway)], cwd=self.directory, env=env, stdin=subprocess.DEVNULL,
                stdout=output, stderr=subprocess.STDOUT, creationflags=flags,
            )

    def startup_address(self):
        match = re.search(r"(?m)^OMP_WORKBENCH_URL=(http://127\.0\.0\.1:\d+)\s*$", self.read_log())
        return match.group(1) if match else None

    def read_log(self):
        return self.log.read_text(encoding="utf-8", errors="replace")

    def kill_gateway(self):
        if self.process is not None and self.process.poll() is None:
            self.process.kill()
            self.process.wait(timeout=5)

    def cleanup_processes(self):
        self.kill_gateway()
        (self.directory / "shutdown").touch()
        if self.observations("worker"):
            time.sleep(0.15)

    def cleanup_workspace(self, workspace):
        # On Windows a stopping fixture can still have an open handle for a
        # moment after the Gateway exits.
        deadline = time.monotonic() + 6
        while True:
            try:
                workspace.cleanup()
                return
            except PermissionError:
                if time.monotonic() >= deadline:
                    raise
                time.sleep(0.05)

    def wait_for(self, description, check, timeout=12):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline and self.process.poll() is None:
            result = check()
            if result:
                return result
            time.sleep(0.05)
        self.fail(f"Timed out waiting for {description}\n{self.read_log()}")

    def observations(self, mode):
        path = self.directory / (mode + ".jsonl")
        if not path.exists():
            return []
        rows = path.read_bytes().split(b"\n")
        return [json.loads(line) for line in rows[:-1] if line]

    def ok(self, response):
        self.assertEqual(response.status // 100, 2, f"HTTP {response.status}: {response.body}")
        return response.body

    def snapshot(self):
        snapshot = self.ok(request(self.url, "/v2/snapshot", self.control))
        self.assertEqual(snapshot["protocol"], 2)
        return snapshot["tickets"]

    def ticket(self, ticket_id):
        return next(card for card in self.snapshot() if card["id"] == ticket_id)

    def inbox(self, event, text="Investigate the synthetic PRD"):
        return request(self.url, "/v2/inbox", self.source, {
            "kind": "request", "eventId": event, "text": text,
            "references": ["context/synthetic-prd.md"], "tags": ["ID-001"],
        })

    def bind(self, *, ticket_id=None, activation=None, session_file=None):
        scope = {"sessionId": str(uuid4()), "instanceId": str(uuid4())}
        payload = {**scope, "cwd": str(self.project)}
        if ticket_id:
            payload["ticketId"] = ticket_id
        else:
            payload.update(title="Manual OMP fixture", text="Explicit selection from synthetic TUI A")
        if activation:
            payload["activation"] = activation
        if session_file:
            payload["sessionFile"] = str(session_file)
        result = self.ok(request(self.url, "/v2/session/bind", self.control, payload))
        self.assertEqual(result["sessionId"], scope["sessionId"])
        return {**scope, "ticketId": result["ticketId"]}

    def report(self, scope, operation, **values):
        return request(self.url, "/v2/session/report", self.control, {
            **scope, "operation": operation, **values,
        })

    def by_session(self, ticket_id):
        return {session["id"]: session for session in self.ticket(ticket_id)["sessions"]}

    def open_question(self, question, scope):
        return request(self.url, f"/v2/questions/{question['id']}/open", self.control, {
            "sessionId": scope["sessionId"], "version": question["version"],
        })

    def replay_worker_report(self, worker):
        token = (self.directory / ("run-" + worker["ticketId"] + ".txt")).read_text(encoding="utf-8")
        return request(self.url, "/v2/session/report", token, {
            "ticketId": worker["ticketId"],
            "sessionId": worker["sessionId"],
            "instanceId": worker["instanceId"],
            "operation": "question",
            "questionId": str(uuid4()),
            "summary": "A stale Worker may not create a new question",
        })

    def migration_history(self):
        with closing(sqlite3.connect(self.db_path.as_uri() + "?mode=ro", uri=True)) as db:
            return db.execute(
                "SELECT version,name,applied_on,checksum FROM refinery_schema_history ORDER BY version"
            ).fetchall()

    def database_state(self):
        with closing(sqlite3.connect(self.db_path.as_uri() + "?mode=ro", uri=True)) as db:
            pragmas = (
                db.execute("PRAGMA user_version").fetchone(),
                db.execute("PRAGMA application_id").fetchone(),
            )
            return list(db.iterdump()), pragmas

    def create_legacy_database(self):
        migration = Path(__file__).resolve().parents[1] / "gateway/migrations/V1__initial_workbench.sql"
        with closing(sqlite3.connect(self.db_path)) as db, db:
            db.executescript(migration.read_text(encoding="utf-8"))
            db.execute(
                "INSERT INTO tickets(id,title,text,tags,state,revision) "
                "VALUES ('legacy','Legacy ticket','Earlier synthetic request','[]','working',3)"
            )
            db.execute(
                "INSERT INTO runs(token,ticket_id,role,state) VALUES ('legacy-run','legacy','worker','active')"
            )
            db.execute(
                "INSERT INTO sessions(ticket_id,id,cwd,instance,run,seen) "
                "VALUES ('legacy','legacy-session',?,'legacy-instance','legacy-run',123)",
                (str(self.project),),
            )
            db.execute(
                "INSERT INTO questions(id,ticket_id,origin,session_id,version,summary,kind) "
                "VALUES ('legacy-question','legacy','legacy-session','legacy-session',2,'Previous pending question','discussion')"
            )

    def assert_start_rejected(self, expected=None):
        self.spawn_gateway()
        try:
            status = self.process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.kill_gateway()
            self.fail(f"Gateway did not reject the database on startup\n{self.read_log()}")
        self.assertNotEqual(status, 0, self.read_log())
        self.assertIsNone(self.startup_address(), self.read_log())
        if expected:
            self.assertIn(expected, self.read_log())

    def test_migration_creates_history_once_and_reopens(self):
        self.start_gateway()
        initial = self.migration_history()
        self.assertEqual(initial[0][:2], (1, "initial_workbench"))
        self.assertTrue(initial[0][2])
        self.assertRegex(initial[0][3], r"^\d+$")
        accepted = self.inbox("migration-restart")
        self.assertEqual(accepted.status, 202, accepted.body)
        self.kill_gateway()

        self.start_gateway()
        self.assertEqual(self.migration_history(), initial)
        self.assertEqual(self.inbox("migration-restart").body, accepted.body)

    def test_migration_adopts_legacy_without_losing_pending_state(self):
        self.create_legacy_database()
        self.start_gateway()
        self.assertEqual(self.migration_history()[0][:2], (1, "initial_workbench"))
        card = self.ticket("legacy")
        self.assertEqual((card["title"], card["text"]), ("Legacy ticket", "Earlier synthetic request"))
        self.assertEqual((card["state"], card["revision"]), ("unknown", 4))
        session = self.by_session("legacy")["legacy-session"]
        self.assertTrue(session["managed"])
        self.assertFalse(session["active"])
        self.assertEqual(session["questions"], [
            {"id": "legacy-question", "version": 2, "summary": "Previous pending question", "kind": "discussion"},
        ])

    def test_migration_preserves_receipt_from_previous_gateway(self):
        if self.legacy_gateway is None:
            self.skipTest("supply --legacy-gateway to create the database with the previous binary")
        self.start_gateway(gateway=self.legacy_gateway)
        accepted = self.inbox("legacy-receipt")
        self.assertEqual(accepted.status, 202, accepted.body)
        self.kill_gateway()
        legacy_schema, _ = self.database_state()
        self.assertFalse(any("refinery_schema_history" in sql for sql in legacy_schema))

        self.start_gateway()
        repeated = self.inbox("legacy-receipt")
        self.assertEqual(repeated.status, 200, repeated.body)
        self.assertEqual(repeated.body, accepted.body)
        receipt = self.ok(request(self.url, f"/v2/receipts/{accepted.body['receiptId']}", self.source))
        self.assertEqual(receipt, accepted.body)
        self.assertEqual(self.migration_history()[0][:2], (1, "initial_workbench"))

    def test_migration_rejects_unrecognized_legacy_without_modification(self):
        for case, statement in (
            ("missing-table", "DROP TABLE questions"),
            ("different-schema", "ALTER TABLE questions ADD COLUMN unexpected TEXT"),
            ("unexpected-version", "PRAGMA user_version=9"),
            ("unexpected-owner", "PRAGMA application_id=9"),
        ):
            with self.subTest(case=case):
                self.db_path = self.directory / f"{case}.sqlite"
                self.create_legacy_database()
                with closing(sqlite3.connect(self.db_path)) as db, db:
                    db.execute(statement)
                before = self.database_state()
                self.assert_start_rejected("unrecognized unversioned workbench database")
                self.assertEqual(self.database_state(), before)

    def test_migration_rejects_divergent_or_newer_history_without_modification(self):
        for case in ("changed-checksum", "invalid-checksum", "invalid-date", "future-version"):
            with self.subTest(case=case):
                self.db_path = self.directory / f"{case}.sqlite"
                self.start_gateway()
                baseline = self.migration_history()
                self.kill_gateway()
                with closing(sqlite3.connect(self.db_path)) as db, db:
                    if case == "future-version":
                        db.execute(
                            "INSERT INTO refinery_schema_history(version,name,applied_on,checksum) VALUES (?,?,?,?)",
                            (baseline[-1][0] + 1, "future_fixture", baseline[-1][2], baseline[-1][3]),
                        )
                    elif case == "invalid-date":
                        db.execute("UPDATE refinery_schema_history SET applied_on='not a date' WHERE version=1")
                    else:
                        changed = str((int(baseline[0][3]) + 1) % 2**64)
                        db.execute("UPDATE refinery_schema_history SET checksum=? WHERE version=1",
                                   (changed if case == "changed-checksum" else "not a checksum",))
                before = self.database_state()
                self.assert_start_rejected()
                self.assertEqual(self.database_state(), before)

    def test_migration_rejects_an_unrelated_database_with_empty_history(self):
        with closing(sqlite3.connect(self.db_path)) as db, db:
            db.executescript(
                "CREATE TABLE refinery_schema_history(version INTEGER PRIMARY KEY,name TEXT,applied_on TEXT,checksum TEXT);"
                "CREATE TABLE unrelated(content TEXT);"
                "INSERT INTO unrelated VALUES ('Foreign SQLite data');"
            )
        before = self.database_state()
        self.assert_start_rejected("empty workbench migration history")
        self.assertEqual(self.database_state(), before)

    def test_intake_auth_and_concurrent_idempotency_without_desktop(self):
        self.start_gateway()
        data = {"eventId": "untrusted", "kind": "request", "text": "Do not accept"}
        for token in (None, "wrong-" + uuid4().hex, self.control):
            with self.subTest(token_type=token and token.partition("-")[0]):
                response = request(self.url, "/v2/inbox", token, data)
                self.assertIn(response.status, (401, 403), response.body)
        self.assertIn(request(self.url, "/v2/snapshot", self.source).status, (401, 403))
        self.assertEqual(self.snapshot(), [])

        ready = threading.Barrier(6, timeout=5)

        def deliver_concurrently():
            ready.wait()
            return self.inbox("repeated")

        with concurrent.futures.ThreadPoolExecutor(max_workers=6) as pool:
            pending = [pool.submit(deliver_concurrently) for _ in range(6)]
            deliveries = [task.result() for task in pending]
        self.assertEqual(sorted(response.status for response in deliveries), [200] * 5 + [202])
        first = deliveries[0].body
        self.assertEqual({response.body["ticketId"] for response in deliveries}, {first["ticketId"]})
        self.assertEqual({response.body["receiptId"] for response in deliveries}, {first["receiptId"]})
        self.ok(request(self.url, f"/v2/receipts/{first['receiptId']}", self.source))
        self.assertEqual(self.inbox("repeated", "Conflicting material").status, 409)
        self.assertEqual(len(self.snapshot()), 1)
        self.assertEqual(self.ticket(first["ticketId"])["text"], "Investigate the synthetic PRD")

        self.kill_gateway()
        retired_source = self.source
        self.source = "source-" + uuid4().hex
        self.start_gateway()
        self.assertIn(request(self.url, f"/v2/receipts/{first['receiptId']}", retired_source).status, (401, 403))
        repeated = self.inbox("repeated")
        self.assertEqual(repeated.status, 200, repeated.body)
        self.assertEqual(repeated.body["ticketId"], first["ticketId"])
        self.assertEqual(repeated.body["receiptId"], first["receiptId"])
        self.assertEqual(len(self.snapshot()), 1)

    def test_manual_same_directory_questions_open_transfer_and_partial_answer(self):
        self.start_gateway(launch=True)
        # Both sessions share a directory. Inspect the activator input to verify
        # which independently registered target the Gateway actually chose.
        target_a = "native-window-A with spaces & literal arguments"
        target_b = "native-window-B"
        file_a = self.project / "session A.jsonl"
        file_b = self.project / "session B.jsonl"
        file_a.touch()
        file_b.touch()
        a = self.bind(activation=target_a, session_file=file_a)
        ticket_id = a["ticketId"]
        b = self.bind(ticket_id=ticket_id, activation=target_b, session_file=file_b)
        self.assertEqual(len(self.snapshot()), 1)
        execution = "Session A is checking the synthetic draft"
        waiting = "Session B is waiting for the synthetic build"
        self.ok(self.report(a, "running", summary=execution))
        self.ok(self.report(b, "waiting", summary=waiting))
        card = self.ticket(ticket_id)
        self.assertIn(execution, card["execution"])
        self.assertIn(waiting, card["waiting"])
        status = {session["id"]: session for session in card["sessions"]}
        self.assertEqual(status[a["sessionId"]]["execution"], execution)
        self.assertEqual(status[b["sessionId"]]["waiting"], waiting)
        report_a, report_other, report_b = (str(uuid4()) for _ in range(3))
        unbound = {**a, "sessionId": str(uuid4()), "instanceId": str(uuid4())}
        reply = self.report(unbound, "question", questionId=str(uuid4()), summary="Untracked")
        self.assertIn(reply.status, (403, 404, 409), reply.body)
        wrong_instance = self.report({**a, "instanceId": str(uuid4())}, "question",
                                     questionId=str(uuid4()), summary="Wrong launch instance")
        self.assertEqual(wrong_instance.status, 409, wrong_instance.body)
        for scope, report_id, summary, node in (
            (a, report_a, "Same question text", "node.A.1"),
            (a, report_a, "Same question text", "node.A.1"),
            (a, report_other, "An independent question", "node.A.2"),
            (b, report_b, "Same question text", "node.B.1"),
        ):
            self.ok(self.report(scope, "question", questionId=report_id, summary=summary,
                                nodeId=node, kind="discussion"))

        sessions = self.by_session(ticket_id)
        self.assertEqual(sessions[a["sessionId"]]["cwd"], sessions[b["sessionId"]]["cwd"])
        self.assertEqual(len(sessions[a["sessionId"]]["questions"]), 2)
        self.assertEqual(len(sessions[b["sessionId"]]["questions"]), 1)
        current = next(q for q in sessions[a["sessionId"]]["questions"] if q["summary"] == "Same question text")
        existing_b = sessions[b["sessionId"]]["questions"][0]
        self.assertNotEqual(current["id"], existing_b["id"])

        ready = threading.Barrier(2, timeout=5)

        def open_concurrently():
            ready.wait()
            return self.open_question(current, a)

        with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
            pending = [pool.submit(open_concurrently) for _ in range(2)]
            opens = [task.result() for task in pending]
        for result in opens:
            self.assertEqual(self.ok(result)["status"], "attached")
            self.assertEqual(result.body["sessionId"], a["sessionId"])
        activations = self.observations("activate")
        self.assertEqual(len(activations), 1)
        self.assertEqual(activations[0]["activation"], target_a)
        self.assertEqual(activations[0]["sessionId"], a["sessionId"])
        self.assertEqual(activations[0]["sessionFile"], str(file_a))
        self.assertEqual(activations[0]["instanceId"], a["instanceId"])
        self.assertEqual(activations[0]["questionId"], current["id"])
        self.assertEqual(activations[0]["version"], current["version"])
        self.assertEqual(activations[0]["nodeId"], "node.A.1")
        self.assertEqual(len(self.by_session(ticket_id)[a["sessionId"]]["questions"]), 2)

        self.ok(request(self.url, f"/v2/questions/{current['id']}/transfer", self.control, {
            "version": current["version"], "sessionId": a["sessionId"], "toSessionId": b["sessionId"],
        }))
        stale_open = self.open_question(current, a)
        self.assertEqual(stale_open.status, 409, stale_open.body)
        stale_answer = self.report(a, "resolve", questionId=current["id"], version=current["version"])
        self.assertIn(stale_answer.status, (403, 409), stale_answer.body)
        self.assertEqual(self.observations("activate"), activations)
        # Delayed replay of the original report cannot recreate A's old question.
        duplicate = self.report(a, "question", questionId=report_a, summary="Same question text",
                                nodeId="node.A.1", kind="discussion")
        self.assertEqual(duplicate.status, 204, duplicate.body)

        sessions = self.by_session(ticket_id)
        self.assertEqual(len(sessions[a["sessionId"]]["questions"]), 1)
        questions_b = sessions[b["sessionId"]]["questions"]
        self.assertEqual(len(questions_b), 2)
        moved = next(q for q in questions_b if q["id"] == current["id"])
        self.assertGreater(moved["version"], current["version"])
        assigned = self.ok(request(self.url, "/v2/session/questions", self.control, b))["questions"]
        incoming = next(question for question in assigned if question["id"] == moved["id"])
        self.assertEqual(incoming["version"], moved["version"])
        self.assertEqual(incoming["summary"], current["summary"])
        self.assertEqual(incoming["kind"], "discussion")
        self.assertIsNone(incoming.get("nodeId"))
        original = self.ok(request(self.url, "/v2/session/questions", self.control, a))["questions"]
        self.assertNotIn(incoming["id"], {question["id"] for question in original})
        handover = {"questionId": moved["id"], "version": moved["version"], "nodeId": "node.B.handover"}
        premature = self.report(b, "resolve", **handover, summary="Synthetic user chose B")
        self.assertEqual(premature.status, 409, premature.body)
        lost_ownership = self.report(a, "accept", **handover)
        self.assertEqual(lost_ownership.status, 409, lost_ownership.body)
        unverified_identity = self.report({**b, "instanceId": str(uuid4())}, "accept", **handover)
        self.assertEqual(unverified_identity.status, 409, unverified_identity.body)
        self.ok(self.report(b, "accept", **handover))
        matching = self.ok(request(self.url, "/v2/session/questions", self.control, b))["questions"]
        accepted = next(question for question in matching if question["id"] == moved["id"])
        self.assertEqual(accepted["nodeId"], handover["nodeId"])
        self.assertEqual(self.ok(self.open_question(moved, b))["sessionId"], b["sessionId"])
        latest = self.observations("activate")
        self.assertEqual(len(latest), 2)
        self.assertEqual(latest[1]["activation"], target_b)
        self.assertEqual(latest[1]["sessionId"], b["sessionId"])
        self.assertEqual(latest[1]["sessionFile"], str(file_b))
        self.assertEqual(latest[1]["instanceId"], b["instanceId"])
        self.assertEqual(latest[1]["questionId"], moved["id"])
        self.assertEqual(latest[1]["version"], moved["version"])
        self.assertEqual(latest[1]["nodeId"], handover["nodeId"])
        wrong_node = self.report(b, "resolve", **{**handover, "nodeId": "node.B.stale"},
                                 summary="Synthetic stale reply")
        self.assertEqual(wrong_node.status, 409, wrong_node.body)
        self.ok(self.report(b, "resolve", **handover, summary="Synthetic user confirmed choice B"))
        sessions = self.by_session(ticket_id)
        self.assertEqual([q["id"] for q in sessions[b["sessionId"]]["questions"]], [existing_b["id"]])
        self.assertEqual([q["summary"] for q in sessions[a["sessionId"]]["questions"]], ["An independent question"])
        self.assertEqual(self.observations("worker"), [])
        self.assertEqual(self.observations("router"), [])

    def test_native_interaction_outcomes_do_not_resolve_a_business_decision(self):
        self.start_gateway()
        a = self.bind()
        b = self.bind(ticket_id=a["ticketId"])
        case = "Synthetic business decision remains open"
        discussion_id = str(uuid4())
        self.ok(self.report(a, "question", questionId=discussion_id, summary=case, kind="discussion"))
        initial = self.by_session(a["ticketId"])[a["sessionId"]]["questions"]
        for kind, outcome in (
            ("ask", "submitted"), ("ask", "timedOut"), ("ask", "invalid"),
            ("ask", "cancelled"), ("approval", "denied"),
        ):
            with self.subTest(kind=kind, outcome=outcome):
                tool_id = str(uuid4())
                tool = {"questionId": tool_id, "summary": "One native interaction", "kind": kind}
                if kind == "ask":
                    tool["fieldCount"] = 5
                self.ok(self.report(a, "question", **tool))
                sessions = self.by_session(a["ticketId"])
                self.assertEqual(len(sessions[a["sessionId"]]["questions"]), 2)
                live = next(q for q in sessions[a["sessionId"]]["questions"] if q["id"] == tool_id)
                transfer = request(self.url, f"/v2/questions/{live['id']}/transfer", self.control, {
                    "version": live["version"], "sessionId": a["sessionId"], "toSessionId": b["sessionId"],
                })
                self.assertEqual(transfer.status, 409, transfer.body)
                self.ok(self.report(a, "resolve", questionId=tool_id, version=live["version"], toolOutcome=outcome))
                self.assertEqual(self.by_session(a["ticketId"])[a["sessionId"]]["questions"], initial)

        refused = self.report(a, "resolve", questionId=discussion_id, version=initial[0]["version"],
                              summary="A tool returned a default value", toolOutcome="timedOut")
        self.assertEqual(refused.status, 422, refused.body)
        self.assertEqual(self.by_session(a["ticketId"])[a["sessionId"]]["questions"], initial)

    def test_one_slot_keeps_intake_and_stop_available(self):
        self.set_policy("research")
        self.start_gateway(launch=True)
        first = self.inbox("first")
        self.assertEqual(first.status, 202, first.body)
        first_id = first.body["ticketId"]
        workers = self.wait_for("the first Worker to bind and report", lambda: self.observations("worker"))
        self.assertEqual([worker["ticketId"] for worker in workers], [first_id])
        self.assertTrue(self.by_session(first_id)[workers[0]["sessionId"]]["managed"])
        self.assertIn("Investigate the synthetic PRD", workers[0]["prompt"])
        self.assertEqual(len(self.observations("router")), 1)
        self.assertEqual(self.observations("router")[0]["envelope"]["scope"], "research")
        self.assertEqual(self.observations("router")[0]["envelope"]["references"], ["context/synthetic-prd.md"])

        self.set_policy("clarify")
        second = self.inbox("second")
        self.assertEqual(second.status, 202, second.body)
        second_id = second.body["ticketId"]
        self.assertEqual(self.inbox("second").status, 200)
        # Give the scheduler several opportunities to observe the queued job
        # before verifying that the live Worker still owns the only slot.
        time.sleep(0.5)
        self.assertEqual(self.ticket(second_id)["state"], "queued")
        self.assertEqual(len(self.observations("router")), 1)
        self.assertEqual(len(self.observations("worker")), 1)
        unauthorized_stop = request(self.url, f"/v2/tickets/{first_id}/stop", self.source, {})
        self.assertIn(unauthorized_stop.status, (401, 403))
        self.ok(request(self.url, f"/v2/tickets/{first_id}/stop", self.control, {}))
        routes = self.wait_for("the queued Router to acquire the released slot", lambda: (
            self.observations("router") if len(self.observations("router")) >= 2 else None
        ))
        self.assertEqual([route["action"] for route in routes], ["research", "clarify"])
        self.assertEqual([route["envelope"]["ticketId"] for route in routes], [first_id, second_id])
        self.assertEqual(routes[0]["envelope"]["text"], routes[1]["envelope"]["text"])
        self.wait_for("Router clarification to be recorded", lambda: self.ticket(second_id)["state"] == "clarify")
        stale = self.replay_worker_report(workers[0])
        self.assertIn(stale.status, (401, 403, 409), stale.body)
        self.assertEqual(len(self.observations("worker")), 1)

        self.set_policy("implement")
        excessive = self.inbox("scope-exceeded")
        self.assertEqual(excessive.status, 202, excessive.body)
        invalid_id = excessive.body["ticketId"]
        self.wait_for("out-of-scope Router proposal to be refused", lambda: self.ticket(invalid_id)["state"] == "failed")
        self.assertEqual(self.observations("router")[-1]["action"], "implement")
        self.assertEqual(len(self.observations("worker")), 1)

    def test_gateway_restart_only_restores_live_manual_heartbeats(self):
        self.start_gateway()
        live = self.bind()
        detached = self.bind(ticket_id=live["ticketId"])
        self.ok(self.report(detached, "inactive"))
        sessions = self.by_session(live["ticketId"])
        self.assertTrue(sessions[live["sessionId"]]["active"])
        self.assertFalse(sessions[detached["sessionId"]]["active"])

        self.kill_gateway()
        self.start_gateway()
        sessions = self.by_session(live["ticketId"])
        self.assertTrue(all(not session["active"] for session in sessions.values()))
        self.ok(self.report(live, "heartbeat"))
        stale = self.report(detached, "heartbeat")
        self.assertEqual(stale.status, 409, stale.body)
        sessions = self.by_session(live["ticketId"])
        self.assertTrue(sessions[live["sessionId"]]["active"])
        self.assertFalse(sessions[detached["sessionId"]]["active"])

    def test_gateway_restart_preserves_unknown_without_relaunch(self):
        self.set_policy("research")
        self.start_gateway(launch=True)
        first = self.inbox("restart-1")
        self.assertEqual(first.status, 202, first.body)
        first_id = first.body["ticketId"]
        first_worker = self.wait_for("Worker first bind", lambda: self.observations("worker"))[0]
        second = self.inbox("restart-2")
        self.assertEqual(second.status, 202, second.body)
        second_id = second.body["ticketId"]
        self.kill_gateway()
        self.start_gateway(launch=True)

        self.assertEqual(self.inbox("restart-1").status, 200)
        self.assertEqual(self.inbox("restart-2").status, 200)
        self.assertEqual(self.ticket(first_id)["state"], "unknown")
        restored = self.by_session(first_id)[first_worker["sessionId"]]
        self.assertFalse(restored["active"])
        self.assertEqual(len(restored["questions"]), 1)
        answer_location = self.ok(self.open_question(restored["questions"][0], {
            "sessionId": first_worker["sessionId"],
        }))
        self.assertEqual(answer_location["status"], "unavailable")
        self.ok(request(self.url, f"/v2/tickets/{first_id}/stop", self.control, {}))
        stale = self.replay_worker_report(first_worker)
        self.assertIn(stale.status, (401, 403, 409), stale.body)
        time.sleep(0.5)
        self.assertEqual(self.ticket(second_id)["state"], "queued")
        self.assertEqual(len(self.observations("router")), 1)
        self.assertEqual(len(self.observations("worker")), 1)


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "--fixture":
        run_fixture(sys.argv[2], Path(sys.argv[3]))
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("gateway", type=Path, help="path to the built Gateway executable")
        parser.add_argument("--legacy-gateway", type=Path, help="optional pre-migration Gateway executable")
        args = parser.parse_args()
        GatewayE2E.gateway = args.gateway.resolve(strict=True)
        if args.legacy_gateway:
            GatewayE2E.legacy_gateway = args.legacy_gateway.resolve(strict=True)
        unittest.main(argv=[sys.argv[0]], verbosity=2)
