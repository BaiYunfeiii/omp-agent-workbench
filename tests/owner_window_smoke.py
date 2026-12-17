"""Windows. Send events only to a GPUI test process in a private desktop."""
import os
import sys
import time
import sqlite3
from pathlib import Path
from unittest.mock import patch
from ctypes import wintypes

from board_window_smoke import point, POST, board_env, click, close, desktop, CAPTURES
from owner_review_e2e import Review
from PIL import Image


def exercise(app):
    desktop.api(desktop.U, "SetProcessDpiAwarenessContext", wintypes.BOOL, desktop.H)(-4)
    test = Review()
    test.gateway = app / "omp-workbench-gateway.exe"
    test.setUp()
    try:
        first = test.staged("整理上周客服反馈\n按问题类型汇总反馈，给出一项改进建议。")
        # Use a shareable display fixture, never a workstation path or personal session.
        with sqlite3.connect(test.db_path) as db:
            db.execute(
                "UPDATE deliveries SET summary='共 28 条反馈。16 条找不到导出入口，8 条反映文件乱码，其他 4 条。建议将导出按钮移到表格上方。' WHERE ticket=?",
                [first],
            )
            db.execute("UPDATE route_rounds SET reason='只需要整理已有材料，给出改进建议。' WHERE ticket=?", [first])
            db.execute("UPDATE board_targets SET cwd='D:/demo/support' WHERE ticket_id=?", [first])
            db.execute("UPDATE sessions SET cwd='D:/demo/support' WHERE ticket_id=?", [first])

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
                    path = CAPTURES / ("review-" + name + ".png")
                    time.sleep(0.4)
                    assert desktop.screenshot(hwnd, path, sparse=True) == "saved"
                    with Image.open(path) as image:
                        return image.convert("RGB")

                time.sleep(2)
                try:
                    # Drag-select a fragment without opening the card or touching the clipboard.
                    x, y, z = 54, 199, 166
                    desktop.check(POST(hwnd, 0x200, 0, point(x, y, dpi)))
                    desktop.check(POST(hwnd, 0x201, 1, point(x, y, dpi)))
                    for i in range(18):
                        desktop.check(POST(hwnd, 0x200, 1, point(int(x + (z - x) * i / 17), y, dpi)))
                        time.sleep(0.035)
                    desktop.check(POST(hwnd, 0x202, 0, point(z, y, dpi)))
                    selection = capture("selected")
                    assert selection.getcolors(100000)
                    assert any(
                        col == (189, 230, 246) and count > 100 for count, col in selection.getcolors(100000)
                    )
                    press(150, 173)
                    capture("result")
                    press(787, 71)
                    route = capture("route")
                    press(885, 73)
                    tools = capture("tools")
                    assert route.tobytes() != tools.tobytes()
                    press(705, 71)
                    press(1243, 737)
                    for ch in "请补充分类依据":
                        desktop.check(POST(hwnd, 0x102, ord(ch), 1))
                    capture("feedback")
                    desktop.check(POST(hwnd, 0x100, 27, 1))
                    desktop.check(POST(hwnd, 0x101, 27, 1))
                    time.sleep(0.5)
                    assert test.ticket(first)["delivery"]["decision"] is None
                    # Hold the worker until the combined owner intent arrives.
                    s = test.ticket(first)["sessions"][0]
                    test.ok(test.post("review", test.command(first, "cancelExit", instance=s["instance"])))
                    time.sleep(2)
                    (test.directory / "release").touch()
                    press(1315, 734)
                    test.wait_for(
                        "owner acceptance and exit",
                        lambda: test.ticket(first)["delivery"]["decision"] == "accept",
                    )
                    assert not test.ticket(first)["card"]["running"]
                    time.sleep(1)
                    capture("accepted")
                    print("PASS drag, inspection, feedback, owner acceptance after actual Worker exit")
                except Exception:
                    capture("failure")
                    raise
                finally:
                    close(job, hwnd)
    finally:
        test.doCleanups()


if __name__ == "__main__":
    exercise(Path(sys.argv[1]).resolve(strict=True))
