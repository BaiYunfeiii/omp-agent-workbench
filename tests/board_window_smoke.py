"""Check the production GPUI board against the production Gateway on Windows.

Requires Pillow and permission to create a private Win32 desktop. This test
never switches the input desktop and posts events only to its own test window.
Captures go to .runtime. Pass --native to use real OMP ConPTY sessions and the
production activation helper with a loopback fixture model. Pass --controls
to check the owner's execution gate, slot limit and labels.
"""

import argparse
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from threading import Thread
import time
from unittest.mock import patch
from uuid import uuid4
from ctypes import wintypes

from PIL import Image

from gateway_e2e import GatewayE2E, request


ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "experiments" / "desktop-board"))
import measure as desktop  # Reuse the private Win32 desktop and owned-window helpers.


POST = desktop.api(
    desktop.U, "PostMessageW", wintypes.BOOL, desktop.H, desktop.D, wintypes.WPARAM, wintypes.LPARAM,
)
CAPTURES = ROOT / ".runtime" / "board-window-evidence"
TEAL = (8, 121, 105)
AMBER = (145, 72, 10)
DISABLED = (240, 242, 244)


def click(hwnd, x, y, dpi):
    coords = point(x, y, dpi)
    for message, buttons in ((0x200, 0), (0x201, 1), (0x202, 0)):
        desktop.check(POST(hwnd, message, buttons, coords))


def point(x, y, dpi):
    return (round(y * dpi / 96) << 16) | round(x * dpi / 96)


def capture(hwnd, name):
    path = CAPTURES / (name + ".png")
    result = desktop.screenshot(hwnd, path, sparse=True)
    if result != "saved":
        raise RuntimeError(f"Cannot verify rendered pixels for {name}: {result}")
    print(f"Captured {name}", flush=True)
    return path


def detail_edges(hwnd, dpi):
    # The card is vertically centered and changes height with its content.
    with Image.open(capture(hwnd,"dialog-edges")) as im:
        rgb=im.convert("RGB")
        x=round(664*dpi/96)
        ys=[y*96/dpi for y in range(rgb.height) if rgb.getpixel((x,y))==(255,255,255)]
    assert len(ys)>100
    return min(ys), max(ys)


def filled_rows(path, x, dpi, color):
    scale = dpi / 96
    with Image.open(path) as image:
        rgb = image.convert("RGB")
        filled = [y for y in range(rgb.height) if rgb.getpixel((round(x * scale), y)) == color]
    ranges = []
    for y in filled:
        # The Chinese button caption interrupts the flat background color.
        if not ranges or y > ranges[-1][1] + 12 * scale:
            ranges.append([y, y])
        else:
            ranges[-1][1] = y
    return [(start + end) / (2 * scale) for start, end in ranges if end - start >= 7 * scale]


def question_rows(path, dpi):
    # Ignore the teal working-directory text even when a glyph touches one margin.
    left = filled_rows(path, 1260, dpi, TEAL)
    return [y for y in filled_rows(path, 1306, dpi, TEAL)
            if any(abs(other-y) < 3 for other in left)]


def close(job, hwnd):
    desktop.check(POST(hwnd, 0x10, 0, 0))  # WM_CLOSE
    desktop.wait_for(lambda: not desktop.info(job, 1, desktop.Accounting).active, "normal window exit", 6)


def prepare_ticket(test):
    test.set_policy("clarify")
    test.start_gateway(launch=True)
    title = "关窗时送达的合成工单"
    first = test.inbox("board-delivery", title)
    replay = test.inbox("board-delivery", title)
    assert (first.status, replay.status) == (202, 200)
    ticket = first.body["ticketId"]
    assert ticket == replay.body["ticketId"]
    test.wait_for("Router asks for clarification", lambda: test.ticket(ticket)["state"] == "clarify")
    sessions = []
    for suffix in ("A", "B"):
        file = test.project / f"{suffix}.jsonl"
        file.touch()
        sessions.append(test.bind(ticket_id=ticket, activation=f"synthetic window {suffix}", session_file=file))
    first, second = sessions
    for scope, summary, kind, fields in (
        (first, "请确认记录保留期限", "discussion", {}),
        (first, "请确认五项备用设置", "ask", {"fieldCount": 5}),
        (second, "请确认第二个会话的方向", "discussion", {}),
    ):
        test.ok(test.report(scope, "question", questionId=str(uuid4()), summary=summary, kind=kind, **fields))
    test.ok(test.report(first, "running", summary="核对合成场景"))
    test.ok(test.report(second, "waiting", summary="等待合成 CI"))
    assert len(test.snapshot()) == 1
    return ticket, first, second


def expected_question_counts(test, ticket, first, second):
    sessions = {key: len(entry["questions"]) for key, entry in test.by_session(ticket).items()}
    assert sessions == {first["sessionId"]: 2, second["sessionId"]: 1}, sessions


def board_env(address, token):
    env = {name: value for name, value in os.environ.items() if name.upper() in {
        "PATH", "PATHEXT", "SYSTEMROOT", "SYSTEMDRIVE", "WINDIR", "COMSPEC",
    }}
    return dict(env, OMP_WORKBENCH_URL=address, OMP_WORKBENCH_TOKEN=token)


def run_window_test(test, executable):
    ticket, first, second = prepare_ticket(test)
    env = board_env(test.url, test.control)
    with patch.dict(os.environ, env, clear=True), desktop.desktop() as (name, desk):
        with desktop.launch(name, [executable], test.directory, False) as (job, pid, _):
            hwnd = desktop.wait_for(lambda: desktop.first_window(desk, pid), "production GPUI window")
            geometry = desktop.fit(hwnd, "gpui")
            assert geometry["matched"], geometry
            dpi = geometry["dpi"]
            time.sleep(2)
            capture(hwnd, "delivery")
            click(hwnd, 120, 174, dpi)
            time.sleep(0.5)
            details = capture(hwnd, "details")
            opening = question_rows(details, dpi)
            assert len(opening) == 3, opening
            # Two rapid clicks target the third pending question, in Session B.
            click(hwnd, 1306, opening[-1], dpi)
            click(hwnd, 1306, opening[-1], dpi)
            activation = test.wait_for("Session B activation", lambda: test.observations("activate"))
            assert len(activation) == 1 and activation[0]["sessionId"] == second["sessionId"], activation
            assert activation[0]["activation"] == "synthetic window B"
            time.sleep(1.5)
            assert test.observations("activate") == activation
            expected_question_counts(test, ticket, first, second)
            capture(hwnd, "open-receipt")
            close(job, hwnd)

        with desktop.launch(name, [executable], test.directory, False) as (job, pid, _):
            hwnd = desktop.wait_for(lambda: desktop.first_window(desk, pid), "production GPUI window reopened")
            dpi = desktop.fit(hwnd, "gpui")["dpi"]
            time.sleep(2)
            capture(hwnd, "reopened")
            click(hwnd, 120, 174, dpi)
            time.sleep(0.5)
            assert len(question_rows(capture(hwnd, "reopened-details"), dpi)) == 3
            # Stop is pinned to the bottom of the detail panel, outside its scroll region.
            click(hwnd, 1307, 736, dpi)
            desktop.check(POST(hwnd, 0x200, 0, point(950, 667, dpi)))  # Remove hover tint.
            time.sleep(0.5)
            confirm = filled_rows(capture(hwnd, "stop-confirmation"), 1306, dpi, AMBER)
            assert len(confirm) == 1, confirm
            click(hwnd, 1307, confirm[0], dpi)
            test.wait_for("stop accepted from GPUI", lambda: test.ticket(ticket)["state"] == "stopped")
            expected_question_counts(test, ticket, first, second)
            time.sleep(1.5)
            assert not question_rows(capture(hwnd, "stopped-details"), dpi)
            click(hwnd, 150, 350, dpi)
            time.sleep(0.5)
            capture(hwnd, "stopped-board")
            close(job, hwnd)


def run_owner_controls(test, executable):
    ticket, _, _ = prepare_ticket(test)

    def limits():
        return test.ok(request(test.url, "/v2/execution-limit", test.control))

    assert limits()["limit"] == 1
    env = board_env(test.url, test.control)
    with patch.dict(os.environ, env, clear=True), desktop.desktop() as (name, desk):
        with desktop.launch(name, [executable], test.directory, False) as (job, pid, _):
            hwnd = desktop.wait_for(lambda: desktop.first_window(desk, pid), "production GPUI window")
            geometry = desktop.fit(hwnd, "gpui")
            assert geometry["matched"], geometry
            dpi = geometry["dpi"]

            def edit_tags():
                click(hwnd, 1167, 29, dpi)  # Direct label editor in the right pane.
                time.sleep(0.5)

            def tag_top():
                with Image.open(capture(hwnd, "edit-tags")) as image:
                    rgb = image.convert("RGB")
                    scale = dpi / 96
                    return next(y / scale for y in range(rgb.height)
                                if rgb.getpixel((round(801 * scale), y)) == (243,247,249))

            def type_label(label):
                # Feed the owned window's WM_CHAR path without operating the
                # system IME or clipboard. WPARAM holds a UTF-16 code unit.
                utf16 = label.encode("utf-16-le")
                for offset in range(0, len(utf16), 2):
                    code_unit = int.from_bytes(utf16[offset:offset + 2], "little")
                    desktop.check(POST(hwnd, 0x0102, code_unit, 1))
                time.sleep(0.5)

            def save_labels(capture_name, expected):
                rows = filled_rows(capture(hwnd, capture_name), 1281, dpi, TEAL)
                assert rows, "The tag editor did not render a Save button"
                click(hwnd, 1281, rows[0], dpi)
                test.wait_for("save exact labels", lambda: test.ticket(ticket)["tags"] == expected)
                time.sleep(1.5)

            time.sleep(2)
            capture(hwnd, "owner-controls")
            click(hwnd, 1220, 27, dpi)  # Occupied slots / limit.
            time.sleep(0.4)
            click(hwnd, 540, 352, dpi)
            test.wait_for("raise execution limit", lambda: limits()["limit"] == 2)
            time.sleep(1.5)
            click(hwnd, 508, 352, dpi)
            test.wait_for("lower execution limit", lambda: limits()["limit"] == 1)
            time.sleep(0.35)
            click(hwnd,900,448,dpi)
            time.sleep(1.5)

            click(hwnd, 120, 174, dpi)
            wait_for_controls(hwnd, "owner-details", dpi, enabled=3, disabled=0)
            # The old Pause position must no longer change the ticket.
            click(hwnd, 1202, 736, dpi)
            time.sleep(.65)
            assert not test.ticket(ticket)["paused"]
            # Simulate an already paused commission from the API/previous version.
            test.ok(request(test.url, f"/v2/tickets/{ticket}/execution-gate", test.control,
                            {"revision": test.ticket(ticket)["revision"], "paused": True}))
            test.wait_for("pre-existing pause", lambda: test.ticket(ticket)["paused"])
            time.sleep(1.5)
            capture(hwnd, "owner-paused")
            click(hwnd, 1202, 736, dpi)
            test.wait_for("resume original commission", lambda: not test.ticket(ticket)["paused"])
            time.sleep(1.5)

            edit_tags()
            type_label("试用-01")
            save_labels("owner-label-draft", ["ID-001", "试用-01"])
            edit_tags()
            click(hwnd, 762, tag_top()+49, dpi)  # Select the second draft label for renaming.
            time.sleep(0.3)
            type_label("专题-02")
            save_labels("owner-label-renamed", ["ID-001", "专题-02"])
            edit_tags()
            click(hwnd, 710, tag_top()+49, dpi)
            time.sleep(0.3)
            click(hwnd, 1293, tag_top()+82, dpi)  # Remove the first label from the draft.
            time.sleep(0.3)
            save_labels("owner-label-removed", ["专题-02"])
            replay = test.inbox("board-delivery", test.ticket(ticket)["text"])
            assert replay.status == 200 and replay.body["ticketId"] == ticket
            assert test.ticket(ticket)["tags"] == ["专题-02"]
            capture(hwnd, "owner-labels-saved")
            close(job, hwnd)


@contextmanager
def incompatible_peer(port):
    requests = []

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            requests.append((self.command, self.path))
            body = b'{"protocol":999,"tickets":[]}'
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def do_POST(self):
            requests.append((self.command, self.path))
            self.send_response(409)
            self.end_headers()

        def log_message(self, *_):
            pass

    with HTTPServer(("127.0.0.1", port), Handler) as server:
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield requests
        finally:
            server.shutdown()
            thread.join()


def wait_for_controls(hwnd, name, dpi, enabled, disabled, *, changed_from=None):
    path = CAPTURES / (name + ".png")

    def check():
        # Drive repaints in the test HWND without giving it the user's desktop.
        desktop.check(POST(hwnd, 0x200, 0, point(1200, 110 + int(time.monotonic() * 10) % 8, dpi)))
        time.sleep(.15)
        if desktop.screenshot(hwnd, path, sparse=True) == "saved":
            # Sample the right padding. At x=1030 a Chinese glyph can split
            # the disabled Stop button into two apparent controls.
            live = question_rows(path, dpi)
            muted = filled_rows(path, 1306, dpi, DISABLED)
            if (len(live), len(muted)) == (enabled, disabled):
                if changed_from:
                    # A GET reaching the server does not imply GPUI has repainted.
                    with Image.open(changed_from) as before, Image.open(path) as after:
                        area = (before.width // 2, 0, before.width, round(56 * dpi / 96))
                        if before.crop(area).tobytes() == after.crop(area).tobytes():
                            return None
                return live, muted
        time.sleep(0.2)

    result = desktop.wait_for(check, f"{name}: {enabled} enabled and {disabled} disabled controls", 23)
    print(f"Captured {name}", flush=True)
    return result


def run_reconnect_test(test, executable):
    ticket, first, second = prepare_ticket(test)
    previous = test.ticket(ticket)
    original_router = test.observations("router")
    assert len(original_router) == 1
    original_sessions = test.by_session(ticket)
    address = test.url
    port = int(address.rsplit(":", 1)[1])
    env = board_env(test.url, test.control)
    with patch.dict(os.environ, env, clear=True), desktop.desktop() as (name, desk):
        with desktop.launch(name, [executable], test.directory, False) as (job, pid, _):
            hwnd = desktop.wait_for(lambda: desktop.first_window(desk, pid), "production GPUI window")
            geometry = desktop.fit(hwnd, "gpui")
            assert geometry["matched"], geometry
            dpi = geometry["dpi"]
            time.sleep(2)
            click(hwnd, 120, 174, dpi)
            wait_for_controls(hwnd, "connected", dpi, enabled=3, disabled=0)
            test.kill_gateway()
            wait_for_controls(hwnd, "offline", dpi, enabled=0, disabled=4)

            # The incompatible peer poisons the snapshot with an empty board.
            # Its request log observes control attempts even if the UI masks them.
            with incompatible_peer(port) as requests:
                desktop.wait_for(lambda: len(requests) >= 2, "incompatible snapshots")
                _, disabled = wait_for_controls(
                    hwnd, "incompatible", dpi, enabled=0, disabled=4, changed_from=CAPTURES / "offline.png"
                )
                click(hwnd, 1306, disabled[2], dpi)
                click(hwnd, 1306, disabled[3], dpi)
                click(hwnd, 1306, disabled[3], dpi)
                number = len(requests)
                desktop.wait_for(lambda: len(requests) > number, "another incompatible poll")
                assert set(requests) == {("GET", "/v2/snapshot")}, requests

            test.start_gateway(launch=True, port=port)
            assert test.url == address
            restored = test.by_session(ticket)
            assert set(restored) == {first["sessionId"], second["sessionId"]}
            for session_id, session in restored.items():
                assert session["questions"] == original_sessions[session_id]["questions"]
                assert not session["active"]
            wait_for_controls(hwnd, "reconnected", dpi, enabled=0, disabled=3)
            replay = test.inbox("board-delivery", previous["text"])
            assert replay.status == 200 and replay.body["ticketId"] == ticket
            assert len(test.snapshot()) == 1

            rebound = {**second, "instanceId": str(uuid4())}
            test.ok(request(test.url, "/v2/session/bind", test.control, {
                **rebound, "cwd": str(test.project), "sessionFile": str(test.project / "B.jsonl"),
                "activation": "synthetic window B rebound",
            }))
            enabled, _ = wait_for_controls(hwnd, "rebound-details", dpi, enabled=1, disabled=2)
            click(hwnd, 1306, enabled[0], dpi)
            activations = test.wait_for("activation after Gateway restart", lambda: test.observations("activate"))
            assert len(activations) == 1, activations
            target = activations[0]
            question, = restored[second["sessionId"]]["questions"]
            assert target["sessionId"] == rebound["sessionId"], target
            assert target["instanceId"] == rebound["instanceId"], target
            assert target["questionId"] == question["id"] and target["version"] == question["version"], target
            assert target["activation"] == "synthetic window B rebound", target
            assert test.observations("router") == original_router
            assert not test.observations("worker")
            expected_question_counts(test, ticket, first, second)
            close(job, hwnd)


def json_if_ready(path):
    return json.loads(path.read_text(encoding="utf-8")) if path.exists() else None


def fixture_state(folder, name):
    failure = folder / "failure.txt"
    if failure.exists():
        raise RuntimeError(failure.read_text(encoding="utf-8"))
    return json_if_ready(folder / name)


def real_activations(folder):
    path = folder / "activation.jsonl"
    if not path.exists():
        return []
    # The child can still be writing the last line.
    return [json.loads(line) for line in path.read_text(encoding="utf-8").split("\n")[:-1]]


def click_native_question(args, folder, name, desk, native_job):
    ready = desktop.wait_for(lambda: fixture_state(folder, "ready.json"), "native OMP question", 30)
    session = ready["native"]
    group = desktop.info(native_job, 3, desktop.Members)
    assert session["pid"] in group.ids[:group.count], "OMP outside isolated native test job"
    native_window = session.get("window")
    assert not session["visible"] and (not native_window or not desktop.visible(native_window)), (
        "ConPTY unexpectedly has a visible window"
    )
    env = board_env(ready["address"], ready["control"])
    with patch.dict(os.environ, env, clear=True), desktop.launch(
        name, [args.board.resolve()], folder, False
    ) as (board_job, pid, _):
        hwnd = desktop.wait_for(lambda: desktop.first_window(desk, pid), "production GPUI window")
        geometry = desktop.fit(hwnd, "gpui")
        assert geometry["matched"], geometry
        dpi = geometry["dpi"]
        time.sleep(2)
        click(hwnd, 120, 174, dpi)
        time.sleep(0.5)
        buttons = question_rows(capture(hwnd,"native-details"),dpi)
        assert len(buttons) == 3, buttons
        assert not real_activations(folder), "Unexpected activation before click"
        click(hwnd, 1306, buttons[-1], dpi)
        observed = desktop.wait_for(lambda: real_activations(folder), "production OMP activation request")
        assert len(observed) == 1, observed
        result = observed[0]
        assert result["ticketId"] == ready["ticketId"], result
        assert result["sessionId"] == session["id"], result
        assert result["questionId"] == ready["questionId"], result
        assert result["version"] == ready["version"], result
        assert result["status"] == "unavailable", result
        assert result["reason"] == "已核对原生会话，请手动切回对应终端", result
        time.sleep(0.5)
        assert real_activations(folder) == observed
        capture(hwnd, "native-open-result")
        close(board_job, hwnd)
    return result


def run_native_test(args):
    modules = args.modules.resolve()
    bun = modules / "bun/bin/bun.exe"
    if not bun.is_file() or not (modules / "@oh-my-pi/pi-coding-agent/dist/cli.js").is_file():
        raise RuntimeError("Install the isolated Bun and OMP versions before running --native")
    with TemporaryDirectory(prefix="board-native-", dir=ROOT / ".runtime") as temporary:
        folder = Path(temporary)
        command = [bun, ROOT / "tests/omp-integrated.mjs", modules,
                   f"--gateway={args.gateway.resolve()}", f"--board-fixture={folder}"]
        with desktop.desktop() as (name, desk), desktop.launch(name, command, folder, False) as (native_job, _, _):
            try:
                result = click_native_question(args, folder, name, desk, native_job)
            finally:
                (folder / "done").touch()
                desktop.wait_for(lambda: not desktop.info(native_job, 1, desktop.Accounting).active, "native fixture exit", 30)
            assert fixture_state(folder, "verified.json") == {"verified": True}
            print(f'GPUI clicked the exact real OMP question: {result["status"]} {result.get("reason", "")}')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gateway", type=Path, default=ROOT / "gateway/target/debug/omp-workbench-gateway.exe")
    parser.add_argument("--board", type=Path, default=ROOT / "board/target/debug/omp-workbench-board.exe")
    parser.add_argument("--native", action="store_true", help="Run the real native OMP scenario")
    parser.add_argument("--controls", action="store_true", help="Run owner execution and label controls")
    parser.add_argument("--modules", type=Path, default=ROOT / ".runtime/node_modules")
    args = parser.parse_args()
    if os.name != "nt" or not args.gateway.is_file() or not args.board.is_file():
        parser.error("Use Windows and build both production executables first")
    CAPTURES.mkdir(parents=True, exist_ok=True)
    desktop.api(desktop.U, "SetProcessDpiAwarenessContext", wintypes.BOOL, desktop.H)(-4)
    if args.native:
        run_native_test(args)
        return
    exercises = (run_owner_controls,) if args.controls else (run_window_test, run_reconnect_test)
    for exercise in exercises:
        test = GatewayE2E()
        test.gateway = args.gateway.resolve()
        test.setUp()
        try:
            exercise(test, args.board.resolve())
        finally:
            test.doCleanups()
    if args.controls:
        print("Board execution limit, hidden pause, resume existing hold and exact labels passed")
    else:
        print("Board close/reopen, exact double-click, stop, incompatible protocol and in-place Gateway reconnect passed")


if __name__ == "__main__":
    main()
