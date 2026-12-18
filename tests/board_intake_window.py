"""Private-desktop check of the real folder chooser, settings and board submission."""
from pathlib import Path
from PIL import Image
import ctypes as C
from ctypes import wintypes as W
from unittest.mock import patch
import os
import sys
import time
from board_window_smoke import desktop, POST, TEAL, click, capture, filled_rows, close, board_env, CAPTURES
from gateway_e2e import GatewayE2E, request


def choose_folder(desk, pid, path):
    """Only drive the common dialog belonging to the private test board."""
    class_name = desktop.api(desktop.U, 'GetClassNameW', C.c_int, desktop.H, W.LPWSTR, C.c_int)
    children = desktop.api(desktop.U, 'EnumChildWindows', W.BOOL, desktop.H, desktop.CALLBACK, W.LPARAM)
    control_id = desktop.api(desktop.U, 'GetDlgCtrlID', C.c_int, desktop.H)
    send = desktop.api(desktop.U, 'SendMessageW', W.LPARAM, desktop.H, W.UINT, W.WPARAM, W.LPARAM)
    def controls(parent, kind):
        matches = []
        @desktop.CALLBACK
        def collect(hwnd, _):
            current = desktop.D()
            desktop.pid_for(hwnd, C.byref(current))
            buf = C.create_unicode_buffer(80)
            class_name(hwnd, buf, 80)
            if current.value == pid and desktop.visible(hwnd) and buf.value == kind:
                matches.append(hwnd)
            return True
        if parent:
            children(parent, collect, 0)
        else:
            desktop.enumerate_windows(desk, collect, 0)
        return matches

    dialog = desktop.wait_for(lambda: controls(None, '#32770'), "owned folder chooser")[0]
    edits = desktop.wait_for(lambda: controls(dialog, 'Edit'), "folder name")
    assert len(edits) == 1, [control_id(a) for a in edits]
    confirm = next(a for a in controls(dialog, 'Button') if control_id(a) == 1)
    buf = C.create_unicode_buffer(str(path))
    assert send(edits[0], 0x000C, 0, C.addressof(buf))
    time.sleep(.3)
    desktop.check(POST(confirm, 0x00F5, 0, 0))
    desktop.wait_for(lambda: not controls(None, '#32770'), "folder selection")
    time.sleep(.6)


def main(gateway, board):
    desktop.api(desktop.U, "SetProcessDpiAwarenessContext", W.BOOL, desktop.H)(-4)
    test = GatewayE2E()
    test.gateway = gateway
    test.setUp()
    try:
        test.start_gateway()
        for i in range(4):
            test.inbox("seed-" + str(i), "Example work item " + str(i))
        def prefs():
            return test.ok(request(test.url, '/v2/board/settings', test.control))
        assert prefs()['cwd'] is None
        env = board_env(test.url, test.control)
        env['LOCALAPPDATA'] = str(test.directory)
        other = test.project / '另一个目录'
        other.mkdir()
        with patch.dict(os.environ, env, clear=True), desktop.desktop() as (name, desk):
            with desktop.launch(name, [board], test.directory, False) as (job, pid, _):
                hwnd = desktop.wait_for(lambda: desktop.first_window(desk, pid), 'GPUI')
                dpi = desktop.fit(hwnd, 'gpui')['dpi']
                def press(x,y):
                    click(hwnd,x,y,dpi)
                    time.sleep(.6)

                def wait_for_save(name, x):
                    # The native picker closes before the board paints its selection.
                    def ready():
                        desktop.check(POST(hwnd, 0x200, 0, 0))
                        time.sleep(.25)
                        path = CAPTURES / (name + ".png")
                        if desktop.screenshot(hwnd, path, sparse=True) == "saved":
                            rows = filled_rows(path, x, dpi, TEAL)
                            return rows[-1] if rows else None
                    return desktop.wait_for(ready, "enabled save after folder choice")

                time.sleep(2)
                press(200, 27)
                path = capture(hwnd, "board-settings")
                # The update area changes the height of the centered panel.
                with Image.open(path) as image:
                    scale = dpi / 96
                    pixels = image.convert("RGB")
                    top = next(y / scale for y in range(pixels.height)
                               if pixels.getpixel((round(440 * scale), y)) == (255, 255, 255))
                # Edit both fields before saving once.
                press(539, top + 277)
                desktop.check(POST(hwnd,0x102,ord("5"),1))
                time.sleep(.45)
                assert prefs()["idleMinutes"]==10 and prefs()["cwd"] is None
                press(928, top + 76)
                choose_folder(desk,pid,test.project)
                y = wait_for_save('board-folder', 938)
                before=prefs()
                press(941,y)
                test.wait_for("saved setting",lambda: prefs()['cwd'] == str(test.project))
                assert prefs()["idleMinutes"]==105 and prefs()["revision"]==before["revision"]+1,prefs()
                press(285, 27)
                for ch in '核对这份方案':
                    desktop.check(POST(hwnd,0x102,ord(ch),1))
                time.sleep(.5)
                press(936, wait_for_save("board-task",935)-81)
                choose_folder(desk,pid,other)
                press(935, wait_for_save("board-once", 935))
                received = test.wait_for("new ticket", lambda: next((item for item in test.snapshot()
                    if item["text"] == "核对这份方案"), None))
                assert received["workingDirectory"] == str(other) and received["paused"],received
                assert prefs()['cwd'] == str(test.project)
                close(job,hwnd)
        print("PASS native folder selection, persisted default, one-time override, Chinese submission")
    finally:
        test.doCleanups()


if __name__=='__main__':
    main(Path(sys.argv[1]).resolve(strict=True), Path(sys.argv[2]).resolve(strict=True))
