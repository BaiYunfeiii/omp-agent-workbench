"""Windows launch profile changes on a private desktop, isolated DB and fake OMP."""
import ctypes as C
from ctypes import wintypes as W
import hashlib
import json
import os
from pathlib import Path
import shutil
import socket
import sys
import tempfile
import time
from unittest.mock import patch
from uuid import uuid4

from tray_window_smoke import api, desktop, post, request, send, windows
from board_window_smoke import click, CAPTURES, capture, filled_rows, TEAL

get_item = api(desktop.U, "GetDlgItem", desktop.H, desktop.H, C.c_int)


def run(driver, package, root):
    app = root / "测试安装"
    shutil.copytree(package / "app", app / "app")
    owner = root / "OMP-Agent-Workbench"
    owner.mkdir()
    project = root / "temporary project"
    project.mkdir()
    # Absolute path of an inert fixture. No test should try to launch it.
    omp = root / "omp.exe"
    omp.write_bytes(b"not executable")
    original = owner / "original.json"
    gateway = app / "app" / "omp-workbench-gateway.exe"
    ext = app / "app" / "omp" / "workbench.ts"
    router = [str(omp), "--model", "fixture/unused"]
    settings = {
        "cwd": str(project), "activation": [str(gateway), "activate"], "ompRouter": router,
        "worker": router + ["--tools", "ask,workbench_report", "--extension", str(ext)]
    }
    original.write_text(json.dumps(settings), "utf8")
    before = original.read_bytes()
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    control = uuid4().hex
    env = {k:v for k,v in os.environ.items() if k.upper() in {
        "PATH", "PATHEXT", "SYSTEMROOT", "SYSTEMDRIVE", "WINDIR", "COMSPEC"
    }}
    env.update(OMP_TRAY_TEST_DIR=str(app), OMP_WORKBENCH_PORT=str(port),
               OMP_WORKBENCH_DB=str(root / "isolated.sqlite"),
               OMP_WORKBENCH_TOKEN=control, OMP_WORKBENCH_SOURCE_TOKEN=uuid4().hex,
               OMP_WORKBENCH_NOTIFICATIONS="off", HOME=str(root), USERPROFILE=str(root),
               LOCALAPPDATA=str(root), APPDATA=str(root))
    url = f"http://127.0.0.1:{port}"
    args = [driver, "--ignored", "--exact", "tray::tests::private_desktop", "--nocapture"]
    wait = desktop.wait_for
    CAPTURES.mkdir(parents=True, exist_ok=True)
    for step in ("repair", "plain", "old-shortcut", "modified"):
        current = dict(env)
        if step in ("repair", "old-shortcut"):
            current["OMP_WORKBENCH_LAUNCH"] = str(original)
        if step == "modified":
            new_path.write_bytes(new_path.read_bytes()+b" ")
        with patch.dict(os.environ, current, clear=True), desktop.desktop() as (name, desk):
            with desktop.launch(name, args, root, False) as (job, pid, _):
                def dialog(title="OMP 工作台"):
                    return next((h for p,h,k,t in windows(desk) if p==pid and k=="#32770" and t==title and desktop.visible(h)),None)

                def board():
                    return next(((p,h) for p,h,k,t in windows(desk)
                                 if k!="#32770" and t=="OMP 工作台" and desktop.visible(h)),None)

                def respond(text, choice):
                    dlg = wait(dialog,"prompt "+text)
                    def ready():
                        desc=" ".join(t for _,_,_,t in windows(desk,dlg))
                        if text not in desc and len(desc)>18:
                            raise AssertionError(desc)
                        return text in desc
                    wait(ready, "prompt body",6)
                    button = get_item(dlg,choice)
                    if not button and choice==1:
                        buttons=[h for _,h,k,_ in windows(desk,dlg) if k=="Button"]
                        if len(buttons)==1:
                            button=buttons[0]
                    assert button, windows(desk,dlg)
                    desktop.check(post(button,0xF5,0,0))
                    wait(lambda: dialog()!=dlg,"acknowledge")

                def options():
                    return request(url, "/v2/board/settings", control).body

                tray = wait(lambda: next((h for p,h,k,_ in windows(desk)
                            if p==pid and k==f"OMPWorkbench.Tray.Window.{port}"),None),"tray")
                if step=="modified":
                    respond("重新选择",1)
                p, hwnd=wait(board, "board", 17)
                time.sleep(1.8)
                if step=="repair":
                    old=options()
                    assert not old["dispatch"] and old["worker"][0]=="missing"
                    dpi=desktop.fit(hwnd,"gpui")["dpi"]
                    time.sleep(1)
                    click(hwnd,300,27,dpi)
                    time.sleep(1)
                    for ch in "保留草稿":
                        desktop.check(post(hwnd,0x102,ord(ch),1))
                    time.sleep(0.7)
                    path=capture(hwnd,"worker-repair")
                    ys=filled_rows(path,935,dpi,TEAL)
                    assert len(ys)>=2,ys
                    click(hwnd,935,ys[0],dpi)
                    respond("修复主 Worker",7)
                    assert options()==old and not list(owner.glob("board-*.json"))
                    time.sleep(0.8)
                    click(hwnd,935,ys[0],dpi)
                    respond("修复主 Worker",6)
                    def applied():
                        try:
                            return options().get("dispatch") and list((owner / "preferences").glob("*.json"))
                        except (OSError, AttributeError):
                            return False
                    wait(applied, "switched and remembered",20)
                    assert board()==(p,hwnd)
                    now=options()
                    new_path=Path(now["launchFile"])
                    assert new_path.parent==owner and new_path!=original and original.read_bytes()==before
                    fixed=json.loads(new_path.read_bytes())
                    assert fixed==dict(settings, boardWorker=router+["--extension",str(ext)],boardInheritApproval=True)
                    assert now["config"]==hashlib.sha256(new_path.read_bytes()).hexdigest()
                    time.sleep(2.3)
                    # Only Submit should remain enabled. Its text relies on the retained input.
                    updated=filled_rows(capture(hwnd,"worker-repaired"),965,dpi,TEAL)
                    assert updated and updated[0]>ys[0]+140,updated
                if step=="modified":
                    assert not options()["dispatch"] and not options().get("launchFile")
                else:
                    check=options()
                    assert check["dispatch"] and check["worker"]==["boardWorker",False,"inherit"]
                    assert Path(check["launchFile"])==new_path
                if step=="plain":
                    dpi=desktop.fit(hwnd,"gpui")["dpi"]
                    time.sleep(0.8)
                    click(hwnd,200,28,dpi)
                    time.sleep(1.2)
                    capture(hwnd,"worker-settings")
                if step=="modified":
                    # Select the changed file explicitly in the Windows chooser.
                    desktop.check(post(tray,0x8000+84,0,0))
                    picker=wait(lambda: dialog("选择可信的工作台启动配置"),"file picker")
                    def fields():
                        return [h for x,h,k,_ in windows(desk,picker)
                                if x==pid and k=="Edit" and desktop.visible(h)]
                    edits=wait(fields, "filename")
                    assert len(edits)==1
                    buf=C.create_unicode_buffer(str(new_path))
                    assert send(edits[0],0x000C,0,C.addressof(buf))
                    time.sleep(.5)
                    desktop.check(post(get_item(picker,1),0x00F5,0,0))
                    wait(lambda:not desktop.visible(picker),"picker closed")
                    respond("切换并记住",6)
                    def started():
                        try:
                            return options().get("dispatch")
                        except (OSError,AttributeError):
                            return False
                    wait(started,"reselected",20)
                    assert options()["config"]==hashlib.sha256(new_path.read_bytes()).hexdigest()
                assert not request(url,"/v2/snapshot",control).body["tickets"]
                desktop.check(post(tray,0x10,0,0))
                respond("退出",6)
                wait(lambda: not desktop.info(job,1,desktop.Accounting).active, "exit",18)
                print("PASS",step,flush=True)


if __name__=="__main__":
    desktop.api(desktop.U,"SetProcessDpiAwarenessContext",W.BOOL,desktop.H)(-4)
    with tempfile.TemporaryDirectory(prefix="wb-launch-") as temp:
        try:
            run(Path(sys.argv[1]).resolve(strict=True), Path(sys.argv[2]).resolve(strict=True), Path(temp))
        finally:
            time.sleep(1.5)
