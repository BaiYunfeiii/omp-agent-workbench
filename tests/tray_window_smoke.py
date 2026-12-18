"""Run the Windows launcher on its own non-input desktop with an isolated Gateway."""
import ctypes as C
from ctypes import wintypes as W
import json
import os
from pathlib import Path
import socket
import sys
import tempfile
import time
from unittest.mock import patch
from uuid import uuid4

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tests"))
from gateway_e2e import request

sys.path.insert(0, str(ROOT / "experiments" / "desktop-board"))
import measure as desktop

api = desktop.api
get_class = api(desktop.U, "GetClassNameW", C.c_int, desktop.H, W.LPWSTR, C.c_int)
post = api(desktop.U, "PostMessageW", W.BOOL, desktop.H, desktop.D, W.WPARAM, W.LPARAM)
send = api(desktop.U, "SendMessageW", W.LPARAM, desktop.H, desktop.D, W.WPARAM, W.LPARAM)
enum_children = api(desktop.U, "EnumChildWindows", W.BOOL, desktop.H, desktop.CALLBACK, W.LPARAM)


def windows(desk, parent=None):
    matches = []

    @desktop.CALLBACK
    def collect(hwnd, _):
        pid = desktop.D()
        desktop.pid_for(hwnd, C.byref(pid))
        name = C.create_unicode_buffer(128)
        get_class(hwnd, name, 128)
        matches.append((pid.value, hwnd, name.value, desktop.window_title(hwnd)))
        return True

    if parent:
        enum_children(parent, collect, 0)
    else:
        desktop.enumerate_windows(desk, collect, 0)
    return matches


def run(exe, folder, binaries):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    control, source = uuid4().hex, uuid4().hex
    env = {
        k: v
        for k, v in os.environ.items()
        if k.upper() in ("PATH", "PATHEXT", "SYSTEMROOT", "SYSTEMDRIVE", "WINDIR", "COMSPEC")
    }
    env.update(
        OMP_TRAY_TEST_DIR=str(binaries),
        HOME=str(folder),
        USERPROFILE=str(folder),
        LOCALAPPDATA=str(folder),
        APPDATA=str(folder),
        OMP_WORKBENCH_NOTIFICATIONS="off",
        OMP_WORKBENCH_DB=str(folder / "test.sqlite"),
        OMP_WORKBENCH_TOKEN=control,
        OMP_WORKBENCH_SOURCE_TOKEN=source,
        OMP_WORKBENCH_PORT=str(port),
    )
    config = folder / "launch.json"
    (folder / "policy.txt").write_text("research", encoding="utf8")
    fixture = [sys.executable, str(ROOT / "tests" / "gateway_e2e.py"), "--fixture"]
    config.write_text(
        json.dumps(
            {
                "cwd": str(folder),
                "newConsole": False,
                "router": fixture + ["router", str(folder)],
                "worker": fixture + ["worker", str(folder)],
            }
        ),
        encoding="utf8",
    )
    env["OMP_WORKBENCH_LAUNCH"] = str(config)
    origin = f"http://127.0.0.1:{port}"
    with patch.dict(os.environ, env, clear=True), desktop.desktop() as (name, desk):
        with desktop.launch(
            name,
            [exe, "--ignored", "--exact", "tray::tests::private_desktop", "--nocapture"],
            folder,
            False,
        ) as (job, pid, _):
            events = folder / "events.log"

            def log():
                return events.read_text(encoding="utf8").splitlines() if events.is_file() else []

            def top(cls):
                return next((h for p, h, n, t in windows(desk) if p == pid and n == cls), None)

            def board():
                return next(
                    (
                        (p, h)
                        for p, h, n, t in windows(desk)
                        if p != pid and t == "OMP 工作台" and desktop.visible(h)
                    ),
                    None,
                )

            def latest():
                return next((s for s in reversed(log()) if "Gateway" in s), "")

            def wait(callback, label, seconds=10):
                try:
                    return desktop.wait_for(callback, label, seconds)
                except RuntimeError:
                    print(
                        "events", log()[-7:], "active", desktop.info(job, 1, desktop.Accounting).active
                    )
                    for p, h, k, t in windows(desk):
                        if p == pid and k == "#32770":
                            print(
                                "dialog",
                                [(name, title) for _, _, name, title in windows(desk, h) if title],
                            )
                    raise

            handle = wait(lambda: top(f"OMPWorkbench.Tray.Window.{port}"), "tray window")

            def notify(event):
                desktop.check(post(handle, 0x8000 + 30, (620 << 16) | 700, (7 << 16) | event))

            original = wait(board, "real GPUI board")
            wait(lambda: "看板　运行中" in latest(), "board status")
            first = latest()
            assert "Gateway　运行中" in first and str(port) in first, first
            assert request(origin, "/v2/execution-limit", control).status == 200
            print("READY", first)
            count_menu = api(desktop.U, "GetMenuItemCount", C.c_int, desktop.H)
            menu_text = api(
                desktop.U, "GetMenuStringW", C.c_int, desktop.H, W.UINT, W.LPWSTR, C.c_int, W.UINT
            )
            menu_state = api(desktop.U, "GetMenuState", W.UINT, desktop.H, W.UINT, W.UINT)
            dialog_item = api(desktop.U, "GetDlgItem", desktop.H, desktop.H, C.c_int)

            def answer(yes=True):
                message = wait(lambda: top("#32770"), "prompt", 5)
                button = dialog_item(message, 6 if yes else 7)
                if not button:
                    raise AssertionError([text for _, _, _, text in windows(desk, message) if text])
                desktop.check(post(button, 0xF5, 0, 0))
                wait(lambda: not top("#32770"), "prompt dismissed", 4)

            def invoke(target):
                notify(0x7B)  # Shell v4 WM_CONTEXTMENU
                popup = wait(lambda: top("#32768"), "right-click popup", 5)
                menu = wait(lambda: send(popup, 0x1E1, 0, 0), "menu handle", 3)
                labels = []
                enabled = []
                for i in range(count_menu(menu)):
                    title = C.create_unicode_buffer(160)
                    menu_text(menu, i, title, 160, 0x400)
                    labels.append(title.value)
                    if title.value and not (menu_state(menu, i, 0x400) & 3):
                        enabled.append(title.value)
                print("menu", labels[:2], target, flush=True)
                assert labels[0].startswith("Gateway") and labels[1].startswith("看板"), labels
                assert target in enabled, (target, enabled, labels)
                if target == "启动 Gateway":
                    assert "重启看板" not in enabled

                def press(key):
                    desktop.check(post(handle, 0x100, key, 1))
                    desktop.check(post(handle, 0x101, key, 1))
                    time.sleep(0.08)

                # Windows may move focus over disabled header rows.
                press(0x24)
                for _ in range(len(labels) + 1):
                    if menu_state(menu, labels.index(target), 0x400) & 0x80:
                        break
                    press(0x28)
                else:
                    raise AssertionError([hex(menu_state(menu, i, 0x400)) for i in range(len(labels))])
                press(13)
                wait(lambda: not top("#32768"), "menu close", 3)
                return labels

            # A second launch must use the original window and children.
            with desktop.launch(name, [binaries / "omp-workbench.exe"], folder, False) as (second, _, _):
                wait(lambda: not desktop.info(second, 1, desktop.Accounting).active, "duplicate exit")
            assert original == board() and latest() == first
            # Closing the GPUI main window alone must leave the service listening.
            desktop.check(post(original[1], 0x10, 0, 0))
            wait(lambda: not board() and "看板　已关闭" in latest(), "board only closed")
            assert request(origin, "/v2/execution-limit", control).status == 200
            notify(1024)  # NIN_SELECT
            wait(lambda: board() and board() != original and "看板　运行中" in latest(), "reopen")
            second = board()
            invoke("重启看板")
            wait(
                lambda: board()
                and board() != second
                and str(board()[0]) in latest()
                and "看板　运行中" in latest(),
                "board restarted",
            )
            current = board()
            prior = latest()
            invoke("重启 Gateway")
            # A status update arriving during the native modal loop must not
            # prevent future actions after the menu is dismissed.
            notify(0x7B)
            wait(lambda: top("#32768"), "menu during restart")
            time.sleep(1)
            desktop.check(post(handle, 0x100, 0x1B, 1))
            wait(lambda: not top("#32768"), "menu dismissal")
            wait(lambda: latest() != prior and "Gateway　运行中" in latest(), "gateway restart")
            assert board() == current
            assert request(origin, "/v2/execution-limit", control).status == 200
            invoke("停止 Gateway")
            wait(lambda: "Gateway　已停止" in latest(), "gateway stopped")
            assert board() == current
            notify(1024)  # Opening a stopped service requires a deliberate choice.
            answer(False)
            assert "Gateway　已停止" in latest()
            invoke("打开看板")
            answer()
            wait(lambda: "Gateway　运行中" in latest(), "gateway back")
            assert board() == current
            # An editor with unsaved text must veto exit before the Gateway stops.
            from board_window_smoke import click
            test_root=folder/"OMP-Agent-Workbench"
            test_root.mkdir(exist_ok=True)
            blocker=test_root/"drafts"
            assert not blocker.exists()
            blocker.write_bytes(b"blocked")
            dpi=desktop.fit(current[1],"gpui")["dpi"]
            time.sleep(2)
            click(current[1],281,27,dpi)
            time.sleep(.8)
            for char in "cannot discard me":
                desktop.check(post(current[1],0x102,ord(char),1))
            time.sleep(1)
            invoke("退出工作台")
            answer()
            refusal=wait(lambda:top("#32770"),"close refused",10)
            ok=wait(lambda:dialog_item(refusal,1) or next((h for _,h,k,_ in windows(desk,refusal) if k=="Button"),None),"refusal button")
            assert not dialog_item(refusal,6), "never offer forced exit while edits are unsaved"
            desktop.check(post(ok,0xF5,0,0))
            wait(lambda:not top("#32770"),"acknowledge protection")
            assert board()==current and request(origin,"/v2/execution-limit",control).status==200
            blocker.unlink()
            wait(lambda:list(blocker.glob("*.bin")),"resumed encrypted draft write")
            print("PASS draft write failure kept board and Gateway alive, no force-exit bypass")
            # Simulate the taskbar restart broadcast on this test HWND only.
            register = api(desktop.U, "RegisterWindowMessageW", W.UINT, W.LPCWSTR)
            before = len([s for s in log() if s.startswith("0 ")])
            desktop.check(post(handle, register("TaskbarCreated"), 0, 0))
            wait(lambda: len([s for s in log() if s.startswith("0 ")]) > before, "icon re-add")
            invoke("退出工作台")
            answer(False)
            assert current == board() and request(origin, "/v2/execution-limit", control).status == 200
            # Exit also owns the full tree of a live fixture Worker.
            accepted = request(
                origin,
                "/v2/inbox",
                source,
                {"eventId": "tray-live-job", "kind": "request", "text": "Synthetic tray smoke"},
            )
            assert accepted.status == 202
            wait(
                lambda: (folder / "worker.jsonl").exists() and "受管 1/1" in latest(), "live worker status"
            )
            invoke("退出工作台")
            answer()
            wait(
                lambda: not desktop.info(job, 1, desktop.Accounting).active,
                "all tray processes exited",
                15,
            )
            assert not board()
            assert log()[-1].startswith("2 "), log()[-2:]
            print(
                "PASS duplicate launch, reopen, native right-click, individual restart, Explorer, cancel and full exit"
            )


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="omp-tray-") as tmp:
        try:
            run(
                Path(sys.argv[1]).resolve(strict=True), Path(tmp), Path(sys.argv[2]).resolve(strict=True)
            )
        finally:
            time.sleep(0.8)  # let the test job release any remaining SQLite file handles
