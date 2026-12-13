"""Exercise verification projection in a real GPUI window on a private Win32 desktop."""

import argparse
import os
from pathlib import Path
import time
from unittest.mock import patch

from board_window_smoke import (
    CAPTURES, ROOT, Image, board_env, capture, click, close, desktop, wintypes,
)
from verification_e2e import VerificationE2E, request


def prepare(test, scenario):
    ticket = test.commission(scenario)
    (test.directory / "release-implementation").touch()
    if scenario == "owner-change":
        test.wait_for("verification started", lambda: test.observations("verifier"))
        owner = test.bind(ticket_id=ticket)
        recorded = request(test.url, "/v2/session/decisions", test.control, {
            **owner, "subject": "AC-06-Q6", "nodeId": "fixture-owner-decision",
            "quote": "确认出库使用当前负余额配置，任一账户失败时整单保持原状。",
        })
        assert recorded.status == 204, recorded.body
        (test.directory / "release-verifier").touch()
        card = test.wait_for_status(ticket, "review")
        assert card["verification"]["assessment"] == {"status": "stale", "reason": "basisChanged"}
        assert card["decisionRevision"] == 1 and card["decisions"][0]["nodeId"] == "fixture-owner-decision"
        return 544, "verification-stale"
    card = test.wait_for_status(ticket, "delivered")
    assert card["verification"]["assessment"] == {"status": "verified"}
    assert card["verification"]["basis"]["integration"] == "wallet-fixture-feature-2"
    return 985, "verification-passed"


def run(args, scenario):
    test = VerificationE2E()
    test.gateway = args.gateway.resolve()
    test.setUp()
    try:
        target_x, output = prepare(test, scenario)
        with patch.dict(os.environ, board_env(test.url, test.control), clear=True), desktop.desktop() as (name, desk):
            with desktop.launch(name, [args.board.resolve()], test.directory, False) as (job, pid, _):
                hwnd = desktop.wait_for(lambda: desktop.first_window(desk, pid), "GPUI window")
                geometry = desktop.fit(hwnd, "gpui")
                assert geometry["matched"], geometry
                dpi = geometry["dpi"]
                time.sleep(1.8)
                path = capture(hwnd, output + "-card")
                with Image.open(path) as image:
                    assert image.getpixel((round(target_x * dpi / 96), round(149 * dpi / 96))) == (255, 255, 255)
                click(hwnd, target_x, 165, dpi)
                time.sleep(0.5)
                capture(hwnd, output + "-details")
                close(job, hwnd)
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
    for case in ("owner-change", "repair"):
        run(args, case)
