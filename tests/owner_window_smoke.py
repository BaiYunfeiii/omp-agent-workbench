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
        test.mode="reply"
        (test.directory/"release").touch()
        first = test.staged("整理上周客服反馈\n按问题类型汇总反馈，给出一项改进建议。")
        test.wait_for("exit",lambda:not test.ticket(first)["card"]["running"])
        assert test.start_task("补充一项建议",route={"ticketId":first})==first
        assert test.ticket(first)["queue"]["heldHead"]
        # Use synthetic content in the temporary database.
        with sqlite3.connect(test.db_path) as db:
            db.execute(
                "UPDATE activities SET summary='共 28 条反馈。16 条找不到导出入口，8 条反映文件乱码，其他 4 条。建议将导出按钮移到表格上方。' WHERE ticket=?",
                [first],
            )
            db.execute("UPDATE route_rounds SET reason='只需要整理已有材料，给出改进建议。' WHERE ticket=?", [first])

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
                    capture("waiting")
                    # Drag-select a fragment without opening the card or touching the clipboard.
                    x, y, z = 722, 201, 826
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
                    press(889, 294)
                    capture("reply")
                    press(787, 71)
                    route = capture("route")
                    press(885, 73)
                    tools = capture("tools")
                    press(985, 73)
                    activity = capture("activity")
                    assert route.tobytes() != tools.tobytes() != activity.tobytes()
                    assert test.ticket(first)["queuedSessions"] == 1
                    press(705, 71)
                    press(1287, 255)
                    test.wait_for("second session only after clicking", lambda:
                        len(test.ticket(first)["sessions"]) == 2 and not test.ticket(first)["card"]["running"])
                    time.sleep(1.5)
                    capture("second")
                    press(1315, 734)
                    test.wait_for("owner finished", lambda: test.ticket(first)["queue"]["finished"])
                    assert all(a["decision"] is None for a in test.ok(test.query(first))["history"])
                    print("PASS selection, activity, explicit handoff, finish without verdict")
                except Exception:
                    capture("failure")
                    raise
                finally:
                    close(job, hwnd)
    finally:
        test.doCleanups()


if __name__ == "__main__":
    exercise(Path(sys.argv[1]).resolve(strict=True))
