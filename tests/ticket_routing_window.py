"""Verify routing against the actual Windows board on an isolated desktop."""
import json
import os
import sys
import time
from pathlib import Path
from unittest.mock import patch
from ctypes import wintypes
from board_window_smoke import desktop, board_env, click, close, capture, filled_rows, TEAL, POST
from owner_review_e2e import Review


def exercise(app):
    desktop.api(desktop.U, "SetProcessDpiAwarenessContext", wintypes.BOOL, desktop.H)(-4)
    test = Review()
    test.gateway = app / "omp-workbench-gateway.exe"
    test.setUp()
    try:
        (test.directory / "release").touch()
        first = test.staged("订单导出增加退款状态")
        test.wait_for("worker exit", lambda: not test.ticket(first)["card"]["running"])
        env = board_env(test.url, test.control)
        env["LOCALAPPDATA"] = str(test.directory)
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
                    time.sleep(0.55)

                def submit():
                    press(285, 27)
                    for ch in "单独开个会话，补测订单导出里的退款状态。":
                        desktop.check(POST(hwnd, 0x102, ord(ch), 1))
                    time.sleep(0.5)
                    path = capture(hwnd, "route-before")
                    press(935, filled_rows(path, 935, dpi, TEAL)[-1])
                    time.sleep(0.4)
                    capture(hwnd, "route-proposal")

                try:
                    time.sleep(2)
                    # Legacy unacknowledged replies must never become a new submission.
                    legacy = test.submission(test.options())
                    legacy.update(text="旧版答复", clarify={"ticketId": first, "ticketRevision": 1})
                    directory = test.directory / "OMP-Agent-Workbench" / "pending" / legacy["instance"]
                    directory.mkdir(parents=True, exist_ok=True)
                    pending = directory / (legacy["eventId"] + ".json")
                    pending.write_text(json.dumps(legacy), encoding="utf8")
                    press(285, 27)
                    panel = capture(hwnd, "legacy-reply")
                    press(935, filled_rows(panel, 935, dpi, TEAL)[-1])
                    assert not pending.exists()
                    assert pending.with_suffix(".old-reply").exists()
                    assert len(test.snapshot()) == 1 and len(test.observations("board-router")) == 1
                    press(1280, 32)
                    print("PASS unconfirmed legacy reply retained, no new assignment")
                    submit()
                    capture(hwnd, "route-ranked")
                    assert len(test.snapshot()) == 1

                    def route_y():
                        return filled_rows(capture(hwnd, "route-offer"), 825, dpi, TEAL)[-1]

                    # Reopening an unanswered proposal must not create any card or dispatch.
                    press(949, route_y() - 234)
                    press(285, 27)
                    capture(hwnd, "route-restored")
                    assert len(test.snapshot()) == 1 and len(test.observations("board-router")) == 1
                    press(825, route_y())
                    test.wait_for(
                        "same card, second session",
                        lambda: len(test.ticket(first)["sessions"]) == 2
                        and not test.ticket(first)["card"]["running"],
                    )
                    assert len(test.snapshot()) == 1
                    time.sleep(1.2)
                    capture(hwnd, "route-joined")
                    press(1280, 32)
                    capture(hwnd, "after-join")
                    submit()
                    press(946, route_y())
                    test.wait_for(
                        "independent ticket",
                        lambda: len(test.snapshot()) == 2
                        and all(
                            c["state"] == "delivered" and not c["card"]["running"] for c in test.snapshot()
                        ),
                    )
                    assert sorted(len(t["sessions"]) for t in test.snapshot()) == [1, 2]
                    time.sleep(1)
                    capture(hwnd, "route-separate")
                    # Use the detail button for an unrelated task name with an explicit parent.
                    press(1290, 303)
                    for ch in "再测一轮":
                        desktop.check(POST(hwnd, 0x102, ord(ch), 1))
                    time.sleep(0.6)
                    direct = capture(hwnd, "route-direct")
                    press(933, filled_rows(direct, 935, dpi, TEAL)[-1])
                    test.wait_for(
                        "third instruction",
                        lambda: sum(len(c["sessions"]) for c in test.snapshot()) == 4
                        and not any(c["card"]["running"] for c in test.snapshot()),
                    )
                    assert len(test.snapshot()) == 2
                    assert len(test.ticket(first)["sessions"]) == 2
                    assert any(t["instruction"] == "再测一轮" for t in test.snapshot())
                    print(
                        "PASS GPUI restored recommendation, one-click join, independent intake and pinned new session"
                    )
                finally:
                    close(job, hwnd)
    finally:
        test.doCleanups()


if __name__ == "__main__":
    exercise(Path(sys.argv[1]).resolve(strict=True))
