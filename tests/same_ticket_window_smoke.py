"""Verify the real GPUI same-ticket view on a private Windows desktop."""

import argparse
import os
from pathlib import Path
import time
from unittest.mock import patch

from board_window_smoke import (
    CAPTURES, ROOT, Image, board_env, capture, click, close, desktop, wintypes,
)
from same_ticket_work_e2e import SameTicketWorkE2E


def run(gateway, board):
    test = SameTicketWorkE2E()
    test.gateway = gateway.resolve()
    test.setUp()
    try:
        (test.directory / "yield-mode").touch()
        ticket, parent = test.open_ticket(1)
        accepted = test.enroll(parent, test.token(parent))
        assert accepted.status == 202, accepted.body
        child = accepted.body["id"]
        (test.directory / "allow-yield").touch()
        test.wait_for("parent waiting on children", lambda: test.ticket(ticket)["state"] == "waiting_children")
        assert test.child(ticket, child)["state"] == "queued"
        with patch.dict(os.environ, board_env(test.url, test.control), clear=True), desktop.desktop() as (name, desk):
            with desktop.launch(name, [board.resolve()], test.directory, False) as (job, pid, _):
                hwnd = desktop.wait_for(lambda: desktop.first_window(desk, pid), "product board window")
                geometry = desktop.fit(hwnd, "gpui")
                assert geometry["matched"], geometry
                dpi = geometry["dpi"]
                time.sleep(1.6)
                with Image.open(capture(hwnd, "child-gateway-waiting")) as image:
                    assert image.getpixel((round(560 * dpi / 96), round(149 * dpi / 96))) == (255, 255, 255)
                click(hwnd, 560, 165, dpi)
                time.sleep(0.4)
                capture(hwnd, "child-gateway-queued")
                (test.directory / "allow-primary-exit").touch()
                test.wait_for("child active", lambda: test.child(ticket, child)["state"] == "running")
                (test.directory / "allow-child-report").touch()
                test.wait_for("child reported", lambda: test.child(ticket, child)["state"] == "reported")
                assert test.ticket(ticket)["state"] == "waiting_children" and test.budget()["occupied"] == 1
                time.sleep(1.6)
                capture(hwnd, "child-gateway-reported")
                (test.directory / "allow-child-exit").touch()
                test.wait_for("original ticket resumes after child exit", lambda: len(test.starts()) == 3)
                assert test.child(ticket, child)["state"] == "completed" and len(test.snapshot()) == 1
                time.sleep(1.6)
                capture(hwnd, "child-gateway-completed")
                close(job, hwnd)
        test.stop_and_wait(ticket)
    finally:
        test.doCleanups()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("gateway", type=Path)
    parser.add_argument("--board", type=Path, default=ROOT / "board/target/debug/omp-workbench-board.exe")
    args = parser.parse_args()
    if os.name != "nt" or not args.gateway.is_file() or not args.board.is_file():
        parser.error("Use Windows and build both product executables first")
    CAPTURES.mkdir(parents=True, exist_ok=True)
    desktop.api(desktop.U, "SetProcessDpiAwarenessContext", wintypes.BOOL, desktop.H)(-4)
    run(args.gateway, args.board)
