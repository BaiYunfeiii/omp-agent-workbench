"""Drive only the native viewer launched in the isolated test job. No global window input."""
from pathlib import Path
from contextlib import ExitStack
import ctypes as C
from ctypes import wintypes as W
import json
import os
import subprocess
import sys
import tempfile
import time
from unittest.mock import patch

from board_window_smoke import desktop, click, close, POST, CAPTURES, board_env, filled_rows, TEAL

ROOT = Path(__file__).resolve().parents[1]
HERE = Path(__file__).resolve()


def wait(check, description, timeout=35):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        result = check()
        if result:
            return result
        time.sleep(0.12)
    raise RuntimeError(description)


def drive_console(pid, second):
    class Info(C.Structure):
        _fields_ = [
            ("size", W._COORD),
            ("pos", W._COORD),
            ("attr", W.WORD),
            ("rect", W.SMALL_RECT),
            ("max", W._COORD),
        ]

    class Key(C.Structure):
        _fields_ = [
            ("type", W.WORD),
            ("down", W.BOOL),
            ("repeat", W.WORD),
            ("key", W.WORD),
            ("scan", W.WORD),
            ("char", W.WCHAR),
            ("mod", W.DWORD),
        ]

    k = desktop.K
    k.FreeConsole()
    desktop.check(desktop.api(k, "AttachConsole", W.BOOL, W.DWORD)(pid))
    try:
        create = desktop.api(
            k,
            "CreateFileW",
            W.HANDLE,
            W.LPCWSTR,
            W.DWORD,
            W.DWORD,
            C.c_void_p,
            W.DWORD,
            W.DWORD,
            W.HANDLE,
        )
        hi = desktop.check(create("CONIN$", 0xC0000000, 3, None, 3, 0, None))
        ho = desktop.check(create("CONOUT$", 0xC0000000, 3, None, 3, 0, None))
        try:
            info = Info()
            query = desktop.api(k, "GetConsoleScreenBufferInfo", W.BOOL, W.HANDLE, C.POINTER(Info))
            desktop.check(query(ho, C.byref(info)))
            read = desktop.api(
                k,
                "ReadConsoleOutputCharacterW",
                W.BOOL,
                W.HANDLE,
                W.LPWSTR,
                W.DWORD,
                W.DWORD,
                C.POINTER(W.DWORD),
            )
            write = desktop.api(
                k, "WriteConsoleInputW", W.BOOL, W.HANDLE, C.POINTER(Key), W.DWORD, C.POINTER(W.DWORD)
            )
            n = W.DWORD()

            def screen():
                desktop.check(query(ho, C.byref(info)))
                r = info.rect
                text = C.create_unicode_buffer(info.size.X * (r.Bottom - r.Top + 1) + 1)
                desktop.check(read(ho, text, len(text) - 1, r.Top << 16, C.byref(n)))
                return "".join(text[: n.value]).replace("\0", "")

            def type_key(c, vk, mods=0):
                pair = (Key * 2)(*[Key(1, down, 1, vk, 0, c, mods) for down in (1, 0)])
                desktop.check(write(hi, pair, 2, C.byref(n)))

            if sys.argv[3].startswith("step"):
                nstep=sys.argv[3][4:]
                text=json.loads(Path("step"+nstep+".json").read_text("utf8"))["text"]
                time.sleep(1.05)
                if nstep=="1" and Path("router-question").is_file():
                    wait(lambda: "report format" in screen(), "Router question is not visible in OMP", 7)
                if text:
                    for c in text:
                        type_key(c,ord(c.upper()))
                        time.sleep(.015)
                    time.sleep(.25)
                    type_key(chr(13),13)
                else:
                    type_key(chr(29),0xDD,8)
                return
            wait(lambda: "report format" in screen(), "waiting for the original OMP screen", 8)
            if not second:
                rect = W.SMALL_RECT(0, 0, min(info.rect.Right, 96), min(info.rect.Bottom, 23))
                desktop.check(
                    desktop.api(
                        k, "SetConsoleWindowInfo", W.BOOL, W.HANDLE, W.BOOL, C.POINTER(W.SMALL_RECT)
                    )(ho, True, C.byref(rect))
                )
                time.sleep(0.7)
                for c in "中文abc":
                    type_key(c, ord(c.upper()) if c.isascii() else 0xE7)
            wait(lambda: "中文abc" in screen().replace(" ", ""), "unsent Chinese input missing", 6)
            type_key(chr(29), 0xDD, 8)
        finally:
            desktop.close(hi)
            desktop.close(ho)
    finally:
        k.FreeConsole()


def host(folder, package, standalone, gui):
    args = [
        ROOT / ".runtime/node_modules/bun/bin/bun.exe",
        ROOT / "tests/omp-integrated.mjs",
        ROOT / ".runtime/node_modules",
        "--package=" + str(package),
        "--session-lifecycle",
        "--signals=" + str(folder),
    ]
    args += ["--drive-board"] if gui else ["--viewer-test", "--drive-window"]
    if "--shared-directory" in sys.argv:
        args.append("--shared-directory")
    if "--image-task" in sys.argv:
        args.append("--image-task")
    args.extend(a for a in sys.argv if a in ("--follow","--park-open","--external-chat","--card-flow","--router-question","--exit-first","--auto-sleep","--finish-round","--finish-before-answer"))
    args.extend(a for a in sys.argv if a.startswith("--previous-gateway="))
    if "--card-summary" in sys.argv:
        args=[arg for arg in args if arg not in ("--session-lifecycle","--viewer-test","--drive-window")]
        args+=["--board-delivery","--card-summary"]
    if standalone:
        args += ["--omp=" + str(standalone)]
    env = {
        k: v
        for k, v in os.environ.items()
        if k.upper()
        in ("PATH", "SYSTEMROOT", "WINDIR", "SYSTEMDRIVE", "TEMP", "TMP", "PATHEXT", "COMSPEC")
    }
    for key in env:
        if key.upper() == "PATH":
            env[key] = os.pathsep.join(
                p
                for p in env[key].split(os.pathsep)
                if p and not (Path(p) / "bun.exe").exists() and not (Path(p) / "bun.cmd").exists()
            )
    with (folder / "test.log").open("wb") as log:
        r = subprocess.run(args, env=env, cwd=folder, stdout=log, stderr=subprocess.STDOUT, timeout=150)
    (folder / "result").write_text(str(r.returncode))


def drive_board(folder, package, name, desk, ready, signal, parent):
    from PIL import Image

    ui = package / "app/omp-workbench-board.exe"
    env = board_env(ready["address"], ready["control"])
    env["LOCALAPPDATA"] = str(folder)
    with patch.dict(os.environ, env, clear=True), desktop.launch(name, [ui], folder, False) as (
        job,
        pid,
        _,
    ):
        hwnd = desktop.wait_for(lambda: desktop.first_window(desk, pid), "board")
        dpi = desktop.fit(hwnd, "gpui")["dpi"]

        def capture(label):
            time.sleep(0.5)
            path = CAPTURES / ("session-" + label + ".png")
            CAPTURES.mkdir(exist_ok=True, parents=True)
            assert desktop.screenshot(hwnd, path, sparse=True) == "saved"
            with Image.open(path) as image:
                image.thumbnail((1366, 768))
                image.save(ROOT / (".runtime/d48-" + label + ".png"))
            return path

        def button(label, x):
            path = capture(label)
            ys = filled_rows(path, x, dpi, TEAL)
            assert ys, (label, x)
            return ys[-1]

        def press(x, y):
            click(hwnd, x, y, dpi)
            time.sleep(0.5)

        time.sleep(1.6)
        press(277,82)  # view occupied tasks to access optional resource controls
        press(807,174)
        try:
            press(1268, button("idle", 1298) + 76)
            press(1232, button("confirm-save", 1232))
            signal("parked.json")
            time.sleep(1.6)
            capture("saved")
            press(1298, button("reopen-saved",1298))
            signal("viewer.json")
            def owned_viewer():
                import psutil
                for proc in parent.children(recursive=True):
                    try:
                        if proc.name().lower()=="omp-workbench-gateway.exe" and "terminal-view" in proc.cmdline():
                            return proc.pid
                    except (psutil.NoSuchProcess,psutil.AccessDenied):
                        continue
            viewer=wait(owned_viewer,"restored terminal")
            (folder/"step7.json").write_text(json.dumps({"text":"resumetest"}))
            subprocess.run([sys.executable,"-B",HERE,"--console",str(viewer),"step7"],cwd=folder,
                           creationflags=subprocess.CREATE_NO_WINDOW,timeout=15,check=True)
            signal("answered.json")
            time.sleep(1.5)
            capture("resumed")
            (folder/"step8.json").write_text(json.dumps({"text":""}))
            subprocess.run([sys.executable,"-B",HERE,"--console",str(viewer),"step8"],cwd=folder,
                           creationflags=subprocess.CREATE_NO_WINDOW,timeout=15,check=True)
            (folder / "checked").touch()
            print("PASS GPUI save, release slot, open original session and review via TUI")
        finally:
            close(job, hwnd)


def exercise(folder, package, standalone, gui):
    import psutil

    desktop.api(desktop.U, "SetProcessDpiAwarenessContext", W.BOOL, desktop.H)(-4)
    command = [sys.executable, "-B", HERE, "--inner", package, standalone or "-", str(int(gui))]
    if "--card-summary" in sys.argv:
        command.append("--card-summary")
    if "--router-question" in sys.argv:
        (folder / "router-question").touch()
    if "--shared-directory" in sys.argv:
        command.append("--shared-directory")
    if "--image-task" in sys.argv:
        command.append("--image-task")
    if "--router-question" in sys.argv or "--shared-directory" in sys.argv:
        for value in sys.argv:
            if value.startswith("--previous-gateway="):
                command.append("--previous-gateway=" + str(Path(value.split("=",1)[1]).resolve(strict=True)))
    command.extend(a for a in sys.argv if a in ("--follow","--park-open","--external-chat","--card-flow","--router-question","--exit-first","--auto-sleep","--finish-round","--finish-before-answer"))
    with desktop.desktop() as (name, desk), desktop.launch(name, command, folder, False) as (_, pid, _):

        def signal(key):
            def poll():
                if (folder / key).exists():
                    return True
                if (folder / "result").exists():
                    raise RuntimeError("Fixture ended before " + key)

            wait(poll, key, 105 if "--auto-sleep" in sys.argv else 35)

        if "--card-summary" in sys.argv:
            signal("result")
            assert (folder/"result").read_text()=="0"
            return
        if gui:
            signal("ready.json")
            ready = json.loads((folder / "ready.json").read_text())
            drive_board(folder, package, name, desk, ready, signal, psutil.Process(pid))
        else:
            parent = psutil.Process(pid)

            def processes():
                result = {}
                for p in parent.children(recursive=True):
                    try:
                        if p.name().lower() not in ("omp-workbench-gateway.exe", "bun.exe", "omp.exe"):
                            continue
                        args = p.cmdline()
                        if "terminal-view" in args:
                            result["viewer"] = p
                        if "--extension" in args and "fixture/unused" in args:
                            result["worker"] = p
                    except (psutil.NoSuchProcess, psutil.AccessDenied):
                        pass
                return result

            first = None
            drive_steps = "--follow" in sys.argv or "--shared-directory" in sys.argv
            if drive_steps:
                with ExitStack() as stack:
                    if "--card-flow" in sys.argv:
                        signal("open.json")
                        ready=json.loads((folder/"open.json").read_text())
                        env=board_env(ready["address"],ready["control"])
                        env["LOCALAPPDATA"]=str(folder)
                        with patch.dict(os.environ,env,clear=True):
                            job,ui_pid,_=stack.enter_context(desktop.launch(name,[package/"app/omp-workbench-board.exe"],folder,False))
                        hwnd=wait(lambda:desktop.first_window(desk,ui_pid),"board")
                        dpi=desktop.fit(hwnd,"gpui")["dpi"]
                        def click_action(label,x):
                            signal(label+".json")
                            time.sleep(1.85)
                            path=CAPTURES/("conversation-"+label+".png")
                            assert desktop.screenshot(hwnd,path,sparse=True)=="saved"
                            def ready_button():
                                desktop.check(POST(hwnd,0x200,0,0))
                                time.sleep(.2)
                                if desktop.screenshot(hwnd,path,sparse=True)=="saved":
                                    ys=[y for y in filled_rows(path,x,dpi,TEAL) if y>150]
                                    if ys:return ys[-1]
                            y=wait(ready_button,label,8)
                            click(hwnd,x,y,dpi)
                            (folder/(label+".clicked")).touch()
                        click_action("open",878)
                    sequence = [6] if "--auto-sleep" in sys.argv and "--router-question" in sys.argv else []
                    sequence += ([0] if "--park-open" in sys.argv or "--exit-first" in sys.argv else []) + [1,2,3,4,5]
                    for n in ([0] if "--shared-directory" in sys.argv else sequence):
                        if "--card-flow" in sys.argv and n==3:
                            click_action("complete",963)
                            click_action("reopen1",1306)
                        if "--card-flow" in sys.argv and n==4:
                            click_action("reopen2",1306)
                        signal("step"+str(n)+".json")
                        viewer=wait(lambda: processes().get("viewer"),"viewer missing")
                        child=[sys.executable,"-B",HERE,"--console",str(viewer.pid),"step"+str(n)]
                        result=subprocess.run(child,cwd=folder,creationflags=subprocess.CREATE_NO_WINDOW,timeout=16)
                        if result.returncode:
                            raise RuntimeError((folder/"console-error").read_text("utf8"))
                        (folder/("typed"+str(n))).touch()
                        if "--card-flow" in sys.argv and n in (1,2,4):
                            time.sleep(1.4)
                            desktop.screenshot(hwnd,CAPTURES/("conversation-active-"+str(n)+".png"),sparse=True)
                    if "--card-flow" in sys.argv:
                        close(job,hwnd)
            for step in (() if drive_steps else (1, 2)):
                signal("first.json" if step == 1 else "second.json")
                live = processes()
                viewer, worker = live["viewer"], live["worker"]
                if first:
                    assert first == worker, "Worker changed when the viewer closed"
                first = worker
                child = [sys.executable, "-B", HERE, "--console", str(viewer.pid), str(step)]
                result = subprocess.run(
                    child, cwd=folder, creationflags=subprocess.CREATE_NO_WINDOW, timeout=20
                )
                if result.returncode:
                    raise RuntimeError(
                        (folder / "console-error").read_text("utf8")
                        if (folder / "console-error").is_file()
                        else str(result.returncode)
                    )
                wait(lambda: not viewer.is_running(), "viewer detach", 6)
                assert worker.is_running()
                (folder / ("detached" if step == 1 else "checked")).touch()
            if not drive_steps:
                print("PASS Chinese input, resize, Ctrl+], same process, reattached draft")
        wait(lambda: (folder / "result").exists(), "fixture completion")
        assert (folder / "result").read_text() == "0"


if __name__ == "__main__":
    if sys.argv[1] == "--inner":
        host(
            Path.cwd(),
            Path(sys.argv[2]),
            None if sys.argv[3] == "-" else Path(sys.argv[3]),
            sys.argv[4] == "1",
        )
    elif sys.argv[1] == "--console":
        try:
            drive_console(int(sys.argv[2]), sys.argv[3] == "2")
        except Exception:
            import traceback

            Path("console-error").write_text(traceback.format_exc(), encoding="utf8")
            os._exit(1)
        os._exit(0)
    else:
        if "--exit-first" in sys.argv and ("--router-question" not in sys.argv or "--park-open" in sys.argv):
            raise SystemExit("Use --exit-first with --router-question only.")
        if "--card-flow" in sys.argv and "--park-open" in sys.argv:
            raise SystemExit("Run --follow --card-flow and --follow --park-open separately.")
        package = Path(sys.argv[1]).resolve(strict=True)
        standalone = next(
            (Path(a[6:]).resolve(strict=True) for a in sys.argv[2:] if a.startswith("--omp=")), None
        )
        with tempfile.TemporaryDirectory(prefix="workbench-view-") as tmp:
            folder = Path(tmp)
            try:
                exercise(folder, package, standalone, "--board" in sys.argv)
            finally:
                if (folder / "test.log").exists():
                    print((folder / "test.log").read_text("utf8", errors="replace")[-2600:])
                time.sleep(0.55)
