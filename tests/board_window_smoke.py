"""Check the production GPUI board against the production Gateway on Windows.

Requires Pillow and permission to create a private Win32 desktop. This test
never switches the input desktop and posts events only to its own test window.
Gateway data and the activation adapter are synthetic. Captures go to .runtime.
"""

import argparse
import os
from pathlib import Path
import sys
import time
from unittest.mock import patch
from uuid import uuid4
from ctypes import wintypes

from PIL import Image

from gateway_e2e import GatewayE2E


ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "experiments" / "desktop-board"))
import measure as desktop  # Reuse the private Win32 desktop and owned-window helpers.


POST = desktop.api(
    desktop.U, "PostMessageW", wintypes.BOOL, desktop.H, desktop.D, wintypes.WPARAM, wintypes.LPARAM,
)
CAPTURES = ROOT / ".runtime" / "board-window-evidence"
TEAL = (8, 121, 105)
AMBER = (145, 72, 10)


def click(hwnd, x, y, dpi):
    coords = point(x, y, dpi)
    for message, buttons in ((0x200, 0), (0x201, 1), (0x202, 0)):
        desktop.check(POST(hwnd, message, buttons, coords))


def point(x, y, dpi):
    return (round(y * dpi / 96) << 16) | round(x * dpi / 96)


def capture(hwnd, name):
    path = CAPTURES / (name + ".png")
    result = desktop.screenshot(hwnd, path)
    if result != "saved":
        raise RuntimeError(f"Cannot verify rendered pixels for {name}: {result}")
    print(f"Captured {name}", flush=True)
    return path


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


def run_window_test(test, executable):
    ticket, first, second = prepare_ticket(test)
    env = {name: value for name, value in os.environ.items() if name.upper() in {
        "PATH", "PATHEXT", "SYSTEMROOT", "SYSTEMDRIVE", "WINDIR", "COMSPEC",
    }}
    env.update(OMP_WORKBENCH_URL=test.url, OMP_WORKBENCH_TOKEN=test.control)
    with patch.dict(os.environ, env, clear=True), desktop.desktop() as (name, desk):
        with desktop.launch(name, [executable], test.directory, False) as (job, pid, _):
            hwnd = desktop.wait_for(lambda: desktop.first_window(desk, pid), "production GPUI window")
            geometry = desktop.fit(hwnd, "gpui")
            assert geometry["matched"], geometry
            dpi = geometry["dpi"]
            time.sleep(2)
            capture(hwnd, "delivery")
            click(hwnd, 120, 148, dpi)
            time.sleep(0.5)
            details = capture(hwnd, "details")
            opening = filled_rows(details, 1030, dpi, TEAL)
            assert len(opening) == 3, opening
            # Two rapid clicks target the third pending question, in Session B.
            click(hwnd, 1030, opening[-1], dpi)
            click(hwnd, 1030, opening[-1], dpi)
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
            click(hwnd, 120, 148, dpi)
            time.sleep(0.5)
            assert len(filled_rows(capture(hwnd, "reopened-details"), 1030, dpi, TEAL)) == 3
            # Stop is pinned to the bottom of the detail panel, outside its scroll region.
            click(hwnd, 1032, 698, dpi)
            desktop.check(POST(hwnd, 0x200, 0, point(950, 667, dpi)))  # Remove hover tint.
            time.sleep(0.5)
            confirm = filled_rows(capture(hwnd, "stop-confirmation"), 1030, dpi, AMBER)
            assert len(confirm) == 1, confirm
            click(hwnd, 1032, confirm[0], dpi)
            test.wait_for("stop accepted from GPUI", lambda: test.ticket(ticket)["state"] == "stopped")
            expected_question_counts(test, ticket, first, second)
            time.sleep(1.5)
            assert not filled_rows(capture(hwnd, "stopped-details"), 1030, dpi, TEAL)
            click(hwnd, 150, 350, dpi)
            time.sleep(0.5)
            capture(hwnd, "stopped-board")
            close(job, hwnd)


def run_offline_test(test, executable):
    prepare_ticket(test)
    env = {name: value for name, value in os.environ.items() if name.upper() in {
        "PATH", "PATHEXT", "SYSTEMROOT", "SYSTEMDRIVE", "WINDIR", "COMSPEC",
    }}
    env.update(OMP_WORKBENCH_URL=test.url, OMP_WORKBENCH_TOKEN=test.control)
    with patch.dict(os.environ, env, clear=True), desktop.desktop() as (name, desk):
        with desktop.launch(name, [executable], test.directory, False) as (job, pid, _):
            hwnd = desktop.wait_for(lambda: desktop.first_window(desk, pid), "production GPUI window")
            dpi = desktop.fit(hwnd, "gpui")["dpi"]
            time.sleep(2)
            click(hwnd, 120, 148, dpi)
            time.sleep(0.5)
            assert len(filled_rows(capture(hwnd, "connected"), 1030, dpi, TEAL)) == 3
            test.kill_gateway()
            time.sleep(5)
            assert not filled_rows(capture(hwnd, "offline"), 1030, dpi, TEAL)
            close(job, hwnd)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gateway", type=Path, default=ROOT / "gateway/target/debug/omp-workbench-gateway.exe")
    parser.add_argument("--board", type=Path, default=ROOT / "board/target/debug/omp-workbench-board.exe")
    args = parser.parse_args()
    if os.name != "nt" or not args.gateway.is_file() or not args.board.is_file():
        parser.error("Use Windows and build both production executables first")
    CAPTURES.mkdir(parents=True, exist_ok=True)
    desktop.api(desktop.U, "SetProcessDpiAwarenessContext", wintypes.BOOL, desktop.H)(-4)
    for exercise in (run_window_test, run_offline_test):
        test = GatewayE2E()
        test.gateway = args.gateway.resolve()
        test.setUp()
        try:
            exercise(test, args.board.resolve())
        finally:
            test.doCleanups()
    print("Board close/reopen, exact double-click, stop and offline rendering passed")


if __name__ == "__main__":
    main()
