"""End-to-end Windows release test with the upstream standalone OMP, without a Bun test host."""
import argparse
from contextlib import contextmanager
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import traceback
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from unittest.mock import patch
from uuid import uuid4
from zipfile import ZipFile

from gateway_e2e import request

HERE = Path(__file__).absolute()


def component_folder(root):
    return root / "app" if (root / "app").is_dir() else root


OMP = Path("bin/omp.exe").absolute()
APP = component_folder(Path("工作台 x64").absolute())
EXE = APP / "omp-workbench-gateway.exe"
EXT = APP / "omp/workbench.ts"
PROJECT = Path("test project").absolute()
CONTROL, SOURCE, LISTENER = [uuid4().hex for _ in range(3)]


def dump(path, data):
    Path(path).write_text(json.dumps(data), encoding="utf8")


def until(check, label, timeout=25):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        result = check()
        if result:
            return result
        time.sleep(.08)
    raise RuntimeError("Timeout: " + label)


def observe():
    # Preserve the actual /open exchange, recording only non-secret identifiers.
    data = sys.stdin.buffer.read()
    result = subprocess.run([EXE, "activate"], input=data, capture_output=True, check=True)
    target = json.loads(data)
    item = {k: target[k] for k in ("sessionId", "ticketId", "questionId", "version")}
    with open("activation.jsonl", "a", encoding="utf8") as output:
        print(json.dumps(dict(item, **json.loads(result.stdout))), file=output)
    sys.stdout.buffer.write(result.stdout)


BASIS = dict(integration="wallet-native-feature-1", environment="wallet-native-loopback",
             deployment="wallet-native-service-1", assets="wallet-native-assets-1",
             suite="wallet-ac06-native-fixture")


def verify():
    assert not any(os.environ.get(k) for k in ["OMP_WORKBENCH_RUN", "OMP_WORKBENCH_TOKEN"])
    actual = json.loads(Path("installed.json").read_bytes())
    assert json.load(sys.stdin)["basis"]["integration"] == actual["integration"]
    print(json.dumps(dict(before=actual, after=actual, cases=[dict(id="AC-06", target=actual, verdict="pass")])))


def implementation(parallel):
    name = "parallel" if parallel else "serial"
    config, env = configure(name, OMP, "fixture/unused")
    (PROJECT / "AGENTS.md").write_text("FIXTURE-IMPLEMENT")
    dump(PROJECT / "installed.json", BASIS)
    # Only fixture reporting tools are exposed to the scripted implementation.
    worker = config["ompRouter"] + ["--tools", "workbench_child,workbench_verify",
                                    "--no-lsp", "--extension", str(EXT)]
    config.update(developmentWorker=worker, verifier=[sys.executable, str(HERE), "--verify"])
    event = dict(eventId=name, kind="request", text="fixture-child", scope="implement")
    Model.parallel = parallel
    if parallel:
        child = Path("child").absolute()
        child.mkdir()
        config["projects"] = {
            "parent": dict(cwd=str(PROJECT), developmentWorker=worker, verifier=config["verifier"],
                           childProfiles=["child"]),
            "child": dict(cwd=str(child), developmentWorker=worker),
        }
        event["projectId"] = "parent"
        env["OMP_WORKBENCH_LIMIT"] = "2"
    dump(env["OMP_WORKBENCH_LAUNCH"], config)
    gw = gateway(env)
    key = api("/v2/owner/inbox", event, status=202)["ticketId"]
    try:
        if parallel:
            active = until(lambda: [s for s in ticket(key)["sessions"] if s["active"] and s["managed"]]
                           if sum(s["active"] for s in ticket(key)["sessions"]) == 2 else None,
                           "two concurrent sessions")
            assert len({s["cwd"] for s in active}) == 2
            Model.both.set()
        until(lambda: ticket(key)["state"] == "delivered", "verified delivery")
        result = ticket(key)
        assert result["verification"]["assessment"]["status"] == "verified"
        assert len(result["sessions"]) == 3 and all(not s["active"] for s in result["sessions"])
        task, = result["children"]
        assert task["state"] == "completed" and "子会话确认" in task["result"]
        assert not result["resourceClaims"]
        print("PASS", name, "child handoff and independent verification")
    except Exception:
        print("Implementation:", Model.calls, ticket(key)["state"], [q["kind"] for s in ticket(key)["sessions"] for q in s["questions"]])
        raise
    finally:
        gw.kill()
        gw.wait()


class Model(BaseHTTPRequestHandler):
    parallel = False
    both = threading.Event()
    calls = []

    def log_message(self, *args):
        pass

    def do_POST(self):
        if self.path != "/v1/chat/completions":
            return self.send_error(404)
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        messages = body["messages"]
        tools = {t["function"]["name"] for t in body.get("tools", [])}
        context = json.dumps(messages, ensure_ascii=False)
        last = messages[-1]
        text = json.dumps(last["content"], ensure_ascii=False)
        finish = "stop"
        if "按照当前 OMP Harness" in text:
            choice = "clarify" if "FIXTURE-CLARIFY" in context else "research"
            if "FIXTURE-IMPLEMENT" in context:
                choice = "implement"
            self.calls.append(choice)
            delta = {"content": json.dumps(dict(action=choice, reason="local fixture"))}
        elif tools and ((last["role"] == "user" and ("fixture-answer" in text or "You are the Worker" in text))
                        or (last["role"] == "tool" and "wallet-native-child" in text)):
            if "fixture-child" in context:
                tool = "workbench_child"
                if last["role"] == "tool" or "Child objective:" in text:
                    if self.parallel:
                        assert self.both.wait(20)
                    args = (dict(action="yield", decisionRevision=0) if last["role"] == "tool"
                            else dict(action="result", summary="子会话确认合成资料"))
                elif 'completedChildCount":0' in text.replace("\\", ""):
                    args = dict(action="delegate", requestId="wallet-native-child",
                                objective="核对两账户占用", decisionRevision=0)
                    if self.parallel:
                        args["projectId"] = "child"
                else:
                    tool, args = "workbench_verify", dict(BASIS, decisionRevision=0)
            elif "fixture-approval" in text:
                tool, args = "write", {"path": "must-not-write.txt", "content": "test"}
            else:
                if "You are the Worker" in text:
                    assert not tools.intersection({"read", "glob", "grep", "bash", "edit", "write"}), tools
                tool = "ask"
                args = {"html": "<form><label>Fixture scope<input name='scope' type='text'></label></form>"}
            assert tool in tools, (tool, tools)
            self.calls.append(tool)
            delta = {"tool_calls": [{"index": 0, "id": "fixture-" + uuid4().hex, "type": "function",
                     "function": {"name": tool, "arguments": json.dumps(args)}}]}
            finish = "tool_calls"
        else:
            if last["role"] == "tool" and "scope-choice" in text:
                self.calls.append("answer")
            delta = {"content": "fixture response"}
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for part, reason in [({"role": "assistant"}, None), (delta, None), ({}, finish)]:
            chunk = {"id": "fixture", "object": "chat.completion.chunk", "model": "unused", "created": 1,
                     "choices": [{"index": 0, "delta": part, "finish_reason": reason}]}
            self.wfile.write(("data: " + json.dumps(chunk) + "\n\n").encode())
        self.wfile.write(b"data: [DONE]\n\n")


class Terminal:
    def __init__(self, env):
        from winpty import Backend, PtyProcess
        self.tail = ""
        self.tty = PtyProcess.spawn([str(OMP), "--model", "fixture/unused", "--tools", "ask",
            "--no-lsp", "--extension", str(EXT), "--extension", str(Path("observe.ts").absolute())],
            env=env, cwd=str(PROJECT), dimensions=(36, 110), backend=Backend.ConPTY)
        threading.Thread(target=self.read, daemon=True).start()
        self.ready = PROJECT / f"{self.tty.pid}.json"
        try:
            until(self.ready.exists, "OMP session startup", 15)
        except Exception:
            print(self.tail[-1600:])
            raise
        self.native = json.loads(self.ready.read_bytes())
        assert self.native["tty"] and self.native["ui"] and not self.native["visible"]
        self.id = self.native["id"]
        time.sleep(.7)

    def read(self):
        try:
            while True:
                self.tail = (self.tail + self.tty.read(4096))[-20000:]
        except EOFError:
            pass

    def send(self, text):
        self.tty.write(text + "\r")

    def close(self):
        self.send("/quit")
        until(lambda: not self.tty.isalive(), "OMP exit", 8)


def start(args, env, prefix):
    child = subprocess.Popen(args, env=env, stdout=subprocess.PIPE, stderr=sys.stderr,
                             stdin=subprocess.DEVNULL, creationflags=subprocess.CREATE_NO_WINDOW)
    line = child.stdout.readline().decode().strip()
    assert line.startswith(prefix + "=http://127.0.0.1:"), line
    return child, line.split("=", 1)[1]


def api(path, payload=None, token=CONTROL, status=200, url=None):
    response = request(url or address, path, token, payload)
    assert response.status == status, (path, response.status, response.body)
    return response.body


def snapshot():
    return api("/v2/snapshot")["tickets"]


def ticket(key):
    return next(t for t in snapshot() if t["id"] == key)


def session(key, sid):
    return next(s for s in ticket(key)["sessions"] if s["id"] == sid)


def gateway(env, port=0):
    global address
    gw, address = start([EXE], dict(env, OMP_WORKBENCH_SOURCE_TOKEN=SOURCE,
        OMP_WORKBENCH_PORT=str(port)), "OMP_WORKBENCH_URL")
    return gw


def configure(mode, *args):
    path = Path(mode + ".json").absolute()
    subprocess.run([EXE, "configure", path, PROJECT, *args], check=True, stderr=sys.stderr)
    config = json.loads(path.read_bytes())
    assert config["activation"] == [str(EXE), "activate"]
    if args:
        assert config["ompRouter"] == [str(OMP), "--model", "fixture/unused"]
        assert config["worker"] == config["ompRouter"] + ["--tools", "ask,workbench_report",
                                                          "--extension", str(EXT)]
        assert config["boardWorker"] == config["ompRouter"] + ["--extension", str(EXT)]
        assert config["boardInheritApproval"] is True
    return config, dict(os.environ, OMP_WORKBENCH_LAUNCH=str(path),
        OMP_WORKBENCH_DB=str(Path(mode + ".sqlite").absolute()), OMP_WORKBENCH_TOKEN=CONTROL)


def manual():
    config, env = configure("manual")
    config["activation"] = [sys.executable, str(HERE), "--observe"]
    dump(env["OMP_WORKBENCH_LAUNCH"], config)
    gw = gateway(env)
    env["OMP_WORKBENCH_URL"] = address
    a = Terminal(env)
    a.send("/workbench new 合成手开任务")
    until(lambda: snapshot() and snapshot()[0]["sessions"], "manual ticket")
    key = snapshot()[0]["id"]
    b = Terminal(env)
    assert a.id != b.id
    b.send("/workbench link " + key)
    until(lambda: len(ticket(key)["sessions"]) == 2, "link")
    for n, tui in enumerate([a, a, b], start=1):
        tui.send("/workbench question 合成问题" + str(n))
        until(lambda: sum(len(s["questions"]) for s in ticket(key)["sessions"]) == n, "question")
    wanted = session(key, b.id)["questions"][0]
    dump("waiting.json", dict(address=address, control=CONTROL, native=b.native, ticketId=key,
                              questionId=wanted["id"], version=wanted["version"]))
    Path("waiting.json").rename("ready.json")
    until(Path("done").exists, "GPUI click", 45)
    print("PASS two independent manual TUI sessions, exact GPUI question", flush=True)
    before = ticket(key)["sessions"]
    port = address.rsplit(":", 1)[1]
    gw.kill()
    gw.wait()
    gw = gateway(env, port)
    until(lambda: ticket(key)["sessions"] == before, "two bindings after restart")
    q = session(key, a.id)["questions"][0]
    path = "/v2/questions/" + q["id"]
    ref = dict(sessionId=a.id, version=q["version"])
    assert api(path + "/open", ref)["sessionId"] == a.id
    moved = api(path + "/transfer", dict(ref, toSessionId=b.id))
    assert moved["version"] == q["version"] + 1
    api(path + "/open", ref, status=409)
    assert api(path + "/open", dict(sessionId=b.id, version=moved["version"]))["sessionId"] == b.id
    b.send(f"/workbench resolve {q['id']} {moved['version']} 合成答复")
    until(lambda: len(session(key, b.id)["questions"]) == 1, "resolve")
    a.send("fixture-answer")
    until(lambda: any(x["kind"] == "ask" for x in session(key, a.id)["questions"]), "native ask")
    until(lambda: "Fixture scope" in re.sub(r"\x1b\[[0-9;?]*[a-zA-Z]", "", a.tail), "native form")
    for value in ["scope-choice", "\t", "\r"]:
        time.sleep(.25)
        a.tty.write(value)
    until(lambda: "answer" in Model.calls, "native answer")
    until(lambda: len(session(key, a.id)["questions"]) == 1, "answer sync")
    print("PASS restart, transfer, stale rejection, discussion resolution, native answer", flush=True)
    b.close()
    a.close()
    gw.kill()
    gw.wait()


def managed(approval=False, crash=False):
    mode = "approval" if approval else "recovery" if crash else "research"
    config, env = configure(mode, OMP, "fixture/unused")
    harness = PROJECT / "AGENTS.md"
    harness.write_text("FIXTURE-RESEARCH")
    if approval:
        config["worker"] = config["ompRouter"] + ["--tools", "write", "--approval-mode", "always-ask",
            "--extension", str(EXT)]
    if crash:
        config["ownedConsoleJob"] = True
    if approval or crash:
        dump(env["OMP_WORKBENCH_LAUNCH"], config)
    gw = gateway(env)
    listener, origin = start([EXE, "listener"], dict(os.environ, OMP_WORKBENCH_URL=address,
        OMP_WORKBENCH_LISTENER_TOKEN=LISTENER, OMP_WORKBENCH_SOURCE_TOKEN=SOURCE), "OMP_WORKBENCH_LISTENER_URL")
    event = dict(eventId=mode, kind="request", text="fixture-" + mode)
    api("/events", event, SOURCE, 401, origin)
    first = api("/events", event, LISTENER, 202, origin)
    assert api("/events", event, LISTENER, 200, origin) == first
    key = first["ticketId"]
    kind = "approval" if approval else "ask"
    worker = until(lambda: next((s for s in ticket(key)["sessions"] if s["active"] and s["managed"]
        and any(q["kind"] == kind for q in s["questions"])), None), "managed " + kind)
    assert len(snapshot()) == 1 and len(ticket(key)["sessions"]) == 1
    assert not (PROJECT / "must-not-write.txt").exists()
    question = worker["questions"][0]
    opened = api("/v2/questions/" + question["id"] + "/open",
                 dict(sessionId=worker["id"], version=question["version"]))
    assert opened["sessionId"] == worker["id"] and opened["status"] in ("attached", "unavailable")
    if opened["status"] == "unavailable":
        assert "手动切回" in opened["reason"], opened
    harness.write_text("FIXTURE-CLARIFY")
    next_key = api("/events", dict(event, eventId=mode + "-next"), LISTENER, 202, origin)["ticketId"]
    assert ticket(next_key)["state"] == "queued"
    if crash:
        port = address.rsplit(":", 1)[1]
        gw.kill()
        gw.wait()
        gw = gateway(env, port)
    else:
        api("/v2/tickets/" + key + "/stop", {})
    until(lambda: ticket(next_key)["state"] == "clarify", "Router re-read project Harness")
    assert not (PROJECT / "must-not-write.txt").exists()
    if crash:
        assert ticket(key)["state"] == "unknown"
    assert not session(key, worker["id"])["active"]
    assert api("/events", event, LISTENER, 200, origin) == first
    assert len(snapshot()) == 2
    listener.kill()
    listener.wait()
    gw.kill()
    gw.wait()
    print("PASS", mode, "listener auth/replay, worker", kind, opened["status"], "slot release and clarification", flush=True)


def exercise():
    until(Path("watching").exists, "job monitor")
    os.environ.pop("PYTHONPATH", None)
    assert all(shutil.which(tool) is None for tool in ("bun", "bun.exe", "bunx", "node", "npm"))
    assert Path(shutil.which("omp.exe")).samefile(OMP)
    version = subprocess.check_output([OMP, "--version"], text=True, timeout=20)
    print("Standalone", version.strip(), "no Bun or Node in PATH", flush=True)
    PROJECT.mkdir()
    server = ThreadingHTTPServer(("127.0.0.1", 0), Model)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    agent = Path(os.environ["PI_CODING_AGENT_DIR"])
    agent.mkdir(exist_ok=True)
    dump(agent / "config.yml", {"startup": {"setupWizard": False, "checkUpdate": False},
        "task": {"crossInstance": False}, "update": {"auto": False}, "composer": {"predictions": False},
        "spelling": {"autocomplete": "off"}, "ask": {"timeout": 60, "notify": "off"}})
    dump(agent / "models.yml", {"providers": {"fixture": {"api": "openai-completions",
        "baseUrl": f"http://127.0.0.1:{server.server_port}/v1", "apiKey": "local",
        "models": [{"id": "unused", "name": "Unused", "reasoning": False, "input": ["text"],
                    "contextWindow": 64000, "maxTokens": 2048}]}}})
    Path("observe.ts").write_text("""
import { writeFileSync } from "node:fs";
import { dlopen } from "bun:ffi";
export default function(pi) {
  pi.on("session_start", (_, ctx) => {
    const kernel = dlopen("kernel32.dll", { GetConsoleWindow: { args: [], returns: "ptr" } });
    const user = dlopen("user32.dll", { IsWindowVisible: { args: ["ptr"], returns: "i32" } });
    const window = kernel.symbols.GetConsoleWindow();
    writeFileSync(process.pid + ".json", JSON.stringify({ pid: process.pid, tty: !!process.stdin.isTTY,
      id: ctx.sessionManager.getSessionId(), ui: ctx.hasUI, window,
      visible: Boolean(window && user.symbols.IsWindowVisible(window)) }));
    user.close();
    kernel.close();
  });
}
""", encoding="utf8")
    os.environ["OMP_WORKBENCH_GATEWAY_EXE"] = str(EXE)
    manual()
    for options in [{}, {"approval": True}, {"crash": True}]:
        Model.calls.clear()
        managed(**options)
        print("Model turns", Model.calls)
        assert Model.calls == ["research", "write" if "approval" in options else "ask", "clarify"]
    implementation(False)
    implementation(True)
    server.shutdown()
    Path("passed").touch()


def run(omp, package, folder):
    import board_window_smoke as ui
    import psutil
    desktop = ui.desktop
    desktop.api(desktop.U, "SetProcessDpiAwarenessContext", desktop.W.BOOL, desktop.H)(-4)
    ui.CAPTURES.mkdir(parents=True, exist_ok=True)
    binary = folder / "bin/omp.exe"
    binary.parent.mkdir()
    shutil.copyfile(omp, binary)
    app = folder / "工作台 x64"
    with ZipFile(package) as z:
        assert z.testzip() is None
        z.extractall(app)
        app = component_folder(app)
        build = json.loads(z.read("BUILDINFO.json"))
        for file, digest in build["sha256"].items():
            assert hashlib.sha256(z.read(file)).hexdigest() == digest
        print(build["version"], "OMP SHA256", hashlib.sha256(binary.read_bytes()).hexdigest(), flush=True)
    env = {k: os.environ[k] for k in ["SYSTEMROOT", "WINDIR", "COMSPEC", "SYSTEMDRIVE", "PATHEXT"]}
    env.update(PATH=str(binary.parent) + os.pathsep + env["SYSTEMROOT"] + "\\System32",
               HOME=str(folder), USERPROFILE=str(folder), APPDATA=str(folder), LOCALAPPDATA=str(folder),
               OMP_DAEMON_DIR=str(folder / "daemon"), PI_CODING_AGENT_DIR=str(folder / "agent"),
               PI_NOTIFICATIONS="off", OMP_DAEMON_IDLE_EXIT_GRACE_MS="250", TERM="xterm-256color",
               OMP_WORKBENCH_NOTIFICATIONS="off", HTTP_PROXY="http://127.0.0.1:1",
               HTTPS_PROXY="http://127.0.0.1:1", NO_PROXY="127.0.0.1", PYTHONUTF8="1",
               PYTHONPATH=os.environ.get("PYTHONPATH", ""))
    with patch.dict(os.environ, env, clear=True), desktop.desktop() as (name, desk), desktop.launch(
            name, [sys.executable, HERE, "--inner"], folder, False) as (job, _, _):
        # Job notifications include short-lived console hosts that polling can miss.
        from ctypes import byref, c_size_t, c_void_p, sizeof
        create = desktop.api(desktop.K, "CreateIoCompletionPort", desktop.H,
                             desktop.H, desktop.H, c_size_t, desktop.D)
        get = desktop.api(desktop.K, "GetQueuedCompletionStatus", desktop.W.BOOL,
                          desktop.H, desktop.P, desktop.P, desktop.P, desktop.D)
        associate = desktop.api(desktop.K, "SetInformationJobObject", desktop.W.BOOL,
                                desktop.H, desktop.D, desktop.P, desktop.D)
        port = desktop.check(create(-1, None, 0, 1))
        binding = (c_void_p * 2)(1, port)
        desktop.check(associate(job, 7, byref(binding), sizeof(binding)))
        seen = []
        stop = threading.Event()

        def watch():
            code, key, pid = desktop.D(), c_size_t(), c_void_p()
            while not stop.is_set():
                if get(port, byref(code), byref(key), byref(pid), 100) and code.value == 6:
                    # JOB_OBJECT_MSG_NEW_PROCESS
                    try:
                        # Process IDs can be reused after exit. Count each creation event.
                        seen.append(Path(psutil.Process(pid.value).exe()))
                    except psutil.Error as error:
                        print("Missed child image:", error, flush=True)

        thread = threading.Thread(target=watch)
        thread.start()
        (folder / "watching").touch()
        try:
            args = argparse.Namespace(board=app / "omp-workbench-board.exe")
            launch = desktop.launch

            @contextmanager
            def launch_board(*args):
                with launch(*args) as handles:
                    board_job, pid, _ = handles
                    assert Path(psutil.Process(pid).exe()) == app / "omp-workbench-board.exe"
                    yield handles
                    assert desktop.info(board_job, 1, desktop.Accounting).total == 1

            with patch.object(desktop, "launch", launch_board):
                ui.click_native_question(args, folder, name, desk, job)
            (folder / "done").touch()
            until(lambda: (folder / "passed").exists() or (folder / "failure.txt").exists()
                  or not desktop.info(job, 1, desktop.Accounting).active, "standalone suite", 180)
            assert (folder / "passed").exists(), "suite incomplete"
        finally:
            stop.set()
            thread.join()
            desktop.close(port)
            count = desktop.info(job, 1, desktop.Accounting).total
            from collections import Counter
            print("Observed", len(seen), "/", count, Counter(p.name for p in seen))
            if (folder / "test.log").exists():
                print((folder / "test.log").read_text(encoding="utf8")[-2800:])
        assert binary in seen and len(seen) == count, "incomplete process evidence"
        assert all(p.name.lower() not in ("bun.exe", "bunx.exe", "node.exe") for p in seen)
        assert all(p == binary for p in seen if p.name.lower() == "omp.exe")


if __name__ == "__main__":
    if sys.argv[1:] == ["--inner"]:
        sys.stdout = sys.stderr = open("test.log", "w", encoding="utf8", buffering=1)
        try:
            exercise()
        except BaseException:
            Path("failure.txt").write_text(traceback.format_exc(), encoding="utf8")
            raise
    elif sys.argv[1:] == ["--verify"]:
        verify()
    elif sys.argv[1:] == ["--observe"]:
        os.chdir(Path.cwd().parent)
        EXE = component_folder(Path("工作台 x64").absolute()) / "omp-workbench-gateway.exe"
        observe()
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("omp", type=Path)
        parser.add_argument("package", type=Path)
        options = parser.parse_args()
        with tempfile.TemporaryDirectory(prefix="omp-standalone-") as temp:
            try:
                run(options.omp.absolute(), options.package.absolute(), Path(temp))
            finally:
                # Windows can retain the mapped native module briefly after job exit.
                time.sleep(.7)
