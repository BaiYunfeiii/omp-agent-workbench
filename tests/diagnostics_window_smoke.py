"""Only test-owned Win32 desktop, GPUI window and synthetic failure records."""
import os
import sqlite3
import sys
import time
from pathlib import Path
from ctypes import wintypes
from unittest.mock import patch
from PIL import Image
from run_diagnostics_e2e import Diagnostics
from board_window_smoke import desktop, click, close, CAPTURES, board_env, POST


def run(app):
    desktop.api(desktop.U, "SetProcessDpiAwarenessContext", wintypes.BOOL, desktop.H)(-4)
    t = Diagnostics()
    t.slow = False
    t.gateway = app / "omp-workbench-gateway.exe"
    t.setUp()
    try:
        t.start_gateway(launch=True)
        old = t.submit("invalid")
        t.failed(old)
        second = t.submit("worker")
        t.failed(second)
        focus = t.submit("exit")
        t.failed(focus)
        t.kill_gateway()
        with sqlite3.connect(t.db_path) as db:
            db.execute("DELETE FROM run_diagnostics WHERE ticket_id=?", [old])
            db.execute(
                "UPDATE tickets SET title='整理旧版测试记录',text='整理旧版测试记录',waiting='启动或执行失败，待核对' WHERE id=?",
                [old],
            )
            db.execute("UPDATE tickets SET title='导出本月报表',text='导出本月报表' WHERE id=?", [second])
            db.execute(
                "UPDATE tickets SET state='queued',revision=revision+1,title='检查项目的启动配置',text='检查项目的启动配置' WHERE id=?",
                [focus],
            )
            db.execute("UPDATE board_targets SET request_text='missing' WHERE ticket_id=?", [focus])
        t.start_gateway(launch=True)
        t.wait_for("diagnostic history", lambda: len(t.history(focus)["attempts"]) == 2)
        env = board_env(t.url, t.control)
        env["LOCALAPPDATA"] = str(t.directory)
        CAPTURES.mkdir(exist_ok=True, parents=True)
        with patch.dict(os.environ, env, clear=True), desktop.desktop() as (name, desk):
            with desktop.launch(name, [app / "omp-workbench-board.exe"], t.directory, False) as (
                job,
                pid,
                _,
            ):
                hwnd = desktop.wait_for(lambda: desktop.first_window(desk, pid), "GPUI")
                dpi = desktop.fit(hwnd, "gpui")["dpi"]

                def capture(name):
                    time.sleep(0.32)
                    path = CAPTURES / ("diagnostic-" + name + ".png")
                    assert desktop.screenshot(hwnd, path, sparse=True) == "saved"
                    with Image.open(path) as im:
                        im.thumbnail((1366, 768))
                        im.save(CAPTURES / ("error-" + name + ".png"))
                        return im.convert("RGB")

                def stripe(im, color):
                    # Inspect a blank column away from text at logical 1366 x 768.
                    return [y for y in range(im.height) if im.getpixel((800, y)) == color]

                def failure(name):
                    im = capture(name)
                    assert len(stripe(im, (255, 244, 241))) > 65, name
                    assert len(stripe(im, (255, 242, 236))) > 27, name
                    return im

                def press(x, y):
                    click(hwnd, x, y, dpi)
                    time.sleep(0.45)

                def escape():
                    desktop.check(POST(hwnd, 0x100, 0x1B, 1))
                    desktop.check(POST(hwnd, 0x101, 0x1B, 1))
                    time.sleep(0.45)

                time.sleep(1.8)
                try:
                    board = capture("board")
                    press(390, 225)
                    latest = failure("latest")
                    press(908, 214)
                    choices = failure("list")
                    assert (
                        min(stripe(choices, (255, 244, 241)))
                        > min(stripe(latest, (255, 244, 241))) + 25
                    )
                    press(675, 255)
                    previous = failure("previous")
                    # Same ticket, distinct selected diagnostic ID in the footer.
                    footer = (343, 590, 565, 648)
                    assert previous.crop(footer).tobytes() != latest.crop(footer).tobytes()
                    escape()
                    press(390, 225)
                    again = failure("reopened")
                    assert again.crop(footer).tobytes() == latest.crop(footer).tobytes()
                    press(385, 552)
                    expanded = failure("technical")
                    assert len(stripe(expanded, (243, 246, 248))) > 115
                    escape()
                    press(390, 329)
                    worker = failure("worker")
                    assert worker.crop(footer).tobytes() != latest.crop(footer).tobytes()
                    escape()
                    press(390, 474)
                    legacy = capture("legacy")
                    assert not stripe(legacy, (255, 242, 236))
                    assert len(stripe(legacy, (243, 246, 248))) > 60
                    escape()
                    press(146, 171)
                    detail = capture("details")
                    press(1080, 30)
                    from_detail = failure("from-detail")
                    assert from_detail.crop(footer).tobytes() == latest.crop(footer).tobytes()
                    press(992, 610)
                    returned = capture("returned")
                    header = (671, 48, 1100, 137)
                    assert returned.crop(header).tobytes() == detail.crop(header).tobytes()
                    assert returned.crop(header).tobytes() != board.crop(header).tobytes()
                    assert not stripe(returned, (255, 242, 236))
                    print(
                        "GPUI diagnostics OK: card, history, reopen, technical, worker, legacy, detail, return"
                    )
                finally:
                    close(job, hwnd)
    finally:
        t.doCleanups()


if __name__ == "__main__":
    run(Path(sys.argv[1]).resolve(strict=True))
