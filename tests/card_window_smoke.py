"""Windows. Send events only to a GPUI test process in a private desktop."""
import os
import sys
import time
import sqlite3
from pathlib import Path
from unittest.mock import patch
from ctypes import wintypes

from board_window_smoke import POST, board_env, click, close, desktop, CAPTURES
from board_tasks_e2e import BoardTasks
from gateway_e2e import request


def exercise(app):
    desktop.api(desktop.U, "SetProcessDpiAwarenessContext", wintypes.BOOL, desktop.H)(-4)
    test = BoardTasks()
    test.gateway = app / "omp-workbench-gateway.exe"
    test.setUp()
    try:
        test.start_gateway()
        cfg = test.ok(test.change(test.project))
        queued = test.ok(test.post("submit", test.submission(cfg)))["ticketId"]
        manual = test.bind()
        delivered = manual["ticketId"]
        test.ok(test.report(manual, "deliver", summary="Completed fixture"))
        held = test.ok(test.inbox("review", "核对中断后的工作树"))["ticketId"]
        test.ok(request(test.url, f"/v2/tickets/{held}/stop", test.control, {}))
        with sqlite3.connect(test.db_path) as db:
            db.execute(
                "INSERT INTO runs(token,ticket_id,role,state) VALUES('demo',?,'worker','done')", [held]
            )
            db.execute("INSERT INTO run_effect_claims VALUES('worktree','demo','demo','uncertain')")

        def check(ticket, location):
            def moved():
                page = test.ok(test.post("history", {"ticketId": ticket}))
                return page["tickets"][0]["card"]["location"] == location

            test.wait_for(f"{ticket} in {location}", moved)

        env = board_env(test.url, test.control)
        env["LOCALAPPDATA"] = str(test.directory)
        CAPTURES.mkdir(parents=True, exist_ok=True)
        with patch.dict(os.environ, env, clear=True), desktop.desktop() as (name, desk):
            with desktop.launch(name, [app / "omp-workbench-board.exe"], test.directory, False) as (
                job,
                pid,
                _,
            ):
                hwnd = desktop.wait_for(lambda: desktop.first_window(desk, pid), "GPUI")
                dpi = desktop.fit(hwnd, "gpui")["dpi"]

                def press(x, y):
                    click(hwnd, x, y, dpi)
                    time.sleep(0.48)

                def capture(name):
                    assert (
                        desktop.screenshot(hwnd, CAPTURES / f"cards-{name}.png", sparse=True) == "saved"
                    )

                time.sleep(2)
                try:
                    capture("initial")
                    press(1307, 174)
                    press(655, 433)
                    check(delivered, "archived")
                    press(145, 121)
                    check(delivered, "board")
                    press(150, 121)  # dismiss the undo receipt
                    press(1307, 174)
                    press(655, 433)
                    check(delivered, "archived")
                    press(130, 82)
                    capture("archive")
                    press(1315, 140)
                    press(820, 432)
                    time.sleep(0.4)  # A double click must not confirm the destructive action.
                    press(807, 432)
                    check(delivered, "trash")
                    press(210, 82)
                    press(1315, 140)
                    capture("restore")
                    press(814, 432)
                    check(delivered, "archived")
                    press(50, 82)
                    press(414, 275)  # Saved task under the card with a resource hold.
                    press(703, 434)
                    press(817, 433)
                    check(queued, "trash")
                    press(210, 82)
                    press(1315, 140)
                    press(817, 433)
                    check(queued, "board")
                    assert test.ticket(queued)["state"] == "stopped"
                    press(50, 82)
                    press(414, 174)
                    press(728, 453)
                    for ch in "已核查测试项目":
                        desktop.check(POST(hwnd, 0x102, ord(ch), 1))
                    time.sleep(0.6)
                    capture("proof")
                    press(800, 542)
                    test.wait_for("reconciliation", lambda: not test.ticket(held)["resourceClaims"])
                    assert test.ticket(held)["state"] == "stopped"
                    print("PASS native archive / undo / trash / origin / cancel / reconcile")
                except Exception:
                    capture("failure")
                    raise
                finally:
                    close(job, hwnd)
    finally:
        test.doCleanups()


if __name__ == "__main__":
    exercise(Path(sys.argv[1]).resolve(strict=True))
