"""End-to-end Windows update on a hidden, disposable test desktop.
Use cargo test --no-run's launcher, never a live installation.
Only the test build substitutes the download and Windows shell icon.
"""
import ctypes as C
from ctypes import wintypes as W
import hashlib
from io import BytesIO
import json
import os
from pathlib import Path
import socket
import sys
import tempfile
import time
from unittest.mock import patch
from uuid import uuid4
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

from tray_window_smoke import api, desktop, post, send, request, windows
from board_window_smoke import click, CAPTURES, detail_edges


def digest(data):
    return hashlib.sha256(data).hexdigest()


def bundle(entries, tag, schema=22):
    out = BytesIO()
    data = dict(entries)
    data["QUICKSTART.md"] = ("Update fixture " + tag).encode()
    data["BUILDINFO.json"] = json.dumps(
        dict(
            version=tag,
            target="x86_64-pc-windows-msvc",
            schemaVersion=schema,
            sha256={name: digest(b) for name, b in data.items()},
        )
    ).encode()
    with ZipFile(out, "w") as z:
        for name, payload in data.items():
            info = ZipInfo(name)
            info.create_system = 0
            info.external_attr = 32
            z.writestr(info, payload, compress_type=ZIP_DEFLATED)
    return out.getvalue()


def verify(driver, app, scenario):
    with tempfile.TemporaryDirectory(prefix="workbench-upgrade-") as tmp:
        folder = Path(tmp)
        try:
            run(driver, app, folder, scenario)
        finally:
            time.sleep(2)


def run(driver, app, folder, scenario):
    live = folder / "测试安装"
    new_version = "v1.2.10"
    files = {
        path: (app / path).read_bytes()
        for path in (
            "app/omp-workbench-board.exe",
            "app/omp-workbench-gateway.exe",
            "app/omp/workbench.ts",
            "app/omp/independent.yml",
        )
    }
    files["omp-workbench.exe"] = driver.read_bytes()
    files["THIRD-PARTY-NOTICES.txt"] = b"fixture"
    previous = files
    legacy_schema = next((v for v in (21,19) if os.environ.get(f"WORKBENCH_TEST_V{v}")),18)
    old_gateway = os.environ.get(f"WORKBENCH_TEST_V{legacy_schema}")
    if scenario == "schema" and old_gateway:
        previous = dict(files)
        previous["app/omp-workbench-gateway.exe"] = Path(old_gateway).read_bytes()
    before = bundle(previous, "v0.1.5" if scenario in ("online","tray-online") else "v1.2.9", legacy_schema if scenario == "schema" else 22)
    with ZipFile(BytesIO(before)) as z:
        z.extractall(live)
    (live / "unrelated.txt").write_text("preserve me")
    official = bundle(files, new_version, 999 if scenario == "migration" else 22)
    data = folder / "OMP-Agent-Workbench"
    (data / "updates").mkdir(parents=True)
    sha = digest(official)
    (data / "updates" / (sha + ".zip")).write_bytes(official)
    metadata = {
        "tag": new_version,
        "id": 1,
        "zip_id": 2,
        "checksum_id": 3,
        "bytes": len(official),
        "hash": sha,
        "checksum_hash": "a" * 64,
    }
    if scenario in ("flow","rate"):
        (data / "test-release.json").write_text(json.dumps(metadata))
        (data / "updates" / (sha + ".zip")).rename(data / "test-package.zip")
        if scenario=="rate":
            (data / "updates.json").write_text(json.dumps({
                "failure":"GitHub 暂时限制访问。", "rate_until":int(time.time())+10
            }),"utf8")
    elif scenario not in ("online","tray-online"):
        (data / "updates.json").write_text(
            json.dumps({"release": metadata, "last": int(time.time())}), encoding="utf8"
        )
    config = folder / "launch.json"
    config.write_text(
        json.dumps(
            {"cwd": str(folder), "activation": [str(live / "app/omp-workbench-gateway.exe"), "activate"]}
        )
    )
    original_config = config.read_bytes()
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    control = uuid4().hex
    db = folder / "custom.sqlite"
    env = {
        k: v
        for k, v in os.environ.items()
        if k.upper() in {"PATH", "PATHEXT", "SYSTEMROOT", "SYSTEMDRIVE", "WINDIR", "COMSPEC"}
    }
    env.update(
        OMP_TRAY_TEST_DIR=str(live),
        OMP_TEST_FIXTURE_UPDATE={"rate":"flow","tray-online":"online"}.get(scenario,scenario),
        OMP_WORKBENCH_PORT=str(port),
        OMP_WORKBENCH_DB=str(db),
        OMP_WORKBENCH_LAUNCH=str(config),
        OMP_WORKBENCH_TOKEN=control,
        OMP_WORKBENCH_SOURCE_TOKEN=uuid4().hex,
        OMP_WORKBENCH_NOTIFICATIONS="off",
        HOME=str(folder),
        USERPROFILE=str(folder),
        LOCALAPPDATA=str(folder),
        APPDATA=str(folder),
    )
    prefix = f"http://127.0.0.1:{port}"
    get_item = api(desktop.U, "GetDlgItem", desktop.H, desktop.H, C.c_int)
    args = [
        live / "omp-workbench.exe",
        "--ignored",
        "--exact",
        "tray::tests::private_desktop",
        "--nocapture",
    ]
    with patch.dict(os.environ, env, clear=True), desktop.desktop() as (name, desk):
        with desktop.launch(name, args, folder, False) as (job, pid, _):

            def tray():
                return next(
                    ((p, h) for p, h, k, _ in windows(desk) if k == f"OMPWorkbench.Tray.Window.{port}"),
                    None,
                )

            def board():
                return next(
                    (
                        (p, h)
                        for p, h, k, t in windows(desk)
                        if k != "#32770" and t == "OMP 工作台" and desktop.visible(h)
                    ),
                    None,
                )

            def dialog(p):
                return next((h for x, h, k, _ in windows(desk) if x == p and k == "#32770"), None)

            def message(h):
                return " ".join(t for _, _, _, t in windows(desk, h) if t)

            def wait(fn, label, timeout=15):
                try:
                    return desktop.wait_for(fn, label, timeout)
                except RuntimeError:
                    print(
                        "Test-owned windows",
                        [(p, k, t) for p, h, k, t in windows(desk) if "OMP" in t or k == "#32770"],
                    )
                    if dialog(pid):
                        print(message(dialog(pid)))
                    for x,h,k,_ in windows(desk):
                        if x==pid and k=="OMPWorkbench.Update":
                            print("update", [(t,desktop.visible(w)) for _,w,_,t in windows(desk,h) if t])
                    raise

            def press(h, button):
                target = get_item(h, button)
                if not target and button == 1:
                    only = [x for p, x, k, t in windows(desk, h) if k == "Button"]
                    assert len(only) == 1, message(h)
                    target = only[0]
                if not target:
                    target=wait(lambda: get_item(h,button), "native button",4)
                desktop.check(post(target, 0xF5, 0, 0))

            p, handle = wait(tray, "old tray")
            old_board = wait(board, "old board")
            assert p == pid
            # Size the actual GPUI client before the first background render.
            geometry=desktop.fit(old_board[1],"gpui") if scenario in ("success","draft","saved-draft") else None
            time.sleep(1.2 if geometry else 2.6)
            ticket = request(
                prefix,
                "/v2/owner/inbox",
                control,
                dict(
                    kind="request",
                    scope="research",
                    text="Synthetic paused ticket",
                    eventId="fixture-keep",
                    paused=True,
                ),
            )
            assert ticket.status == 202, ticket.body
            tid = ticket.body["ticketId"]

            def panel():
                return next((h for x,h,k,_ in windows(desk)
                             if x==pid and k=="OMPWorkbench.Update" and desktop.visible(h)),None)

            def has(item):
                h=panel()
                return h and desktop.visible(get_item(h,item))

            def photo(label):
                CAPTURES.mkdir(parents=True,exist_ok=True)
                time.sleep(0.32)
                assert desktop.screenshot(panel(),CAPTURES / ("tray-update-"+label+".png"), sparse=True)=="saved"

            def from_menu():
                # One shell context menu selection. No menu is needed afterwards.
                desktop.check(post(handle,0x8000+30,(620<<16)|700,(7<<16)|0x7B))
                popup=wait(lambda:next((h for x,h,k,_ in windows(desk)
                                          if x==pid and k=="#32768"),None),"menu")
                menu=wait(lambda:send(popup,0x1E1,0,0),"menu handle")
                count=api(desktop.U,"GetMenuItemCount",C.c_int,desktop.H)(menu)
                labels=[]
                read=api(desktop.U,"GetMenuStringW",C.c_int,desktop.H,W.UINT,W.LPWSTR,C.c_int,W.UINT)
                for i in range(count):
                    label=C.create_unicode_buffer(160)
                    read(menu,i,label,160,0x400)
                    labels.append(label.value)
                assert [name for name in labels if name][-2] in ("检查更新…","更新暂不可用…"),labels
                assert "下载新版" not in labels and "安装并重启…" not in labels
                def keypress(key):
                    desktop.check(post(handle,0x100,key,1))
                    desktop.check(post(handle,0x101,key,1))
                    time.sleep(.1)
                flags=api(desktop.U,"GetMenuState",W.UINT,desktop.H,W.UINT,W.UINT)
                index=labels.index([name for name in labels if name][-2])
                keypress(0x24)
                for _ in range(count+1):
                    if flags(menu,index,0x400)&0x80:
                        break
                    keypress(0x28)
                else:
                    raise AssertionError(labels)
                keypress(13)
                return wait(panel,"update window")

            def reveal(from_board=False):
                if from_board:
                    click(old_board[1], 440, bottom-64, dpi)
                else:
                    desktop.check(post(handle, 0x8000 + 83, 0, 0))
                return wait(panel,"update window from board")

            def exit_fixture():
                desktop.check(post(handle,0x10,0,0))
                press(wait(lambda:dialog(pid),"exit"),6)
                wait(lambda:not desktop.info(job,1,desktop.Accounting).active,"exit after check",18)
                print("PASS",scenario,flush=True)

            if scenario=="board-rate":
                from board_window_smoke import capture
                dpi=desktop.fit(old_board[1],"gpui")["dpi"]
                time.sleep(.8)
                click(old_board[1],200,28,dpi)
                time.sleep(.7)
                state_path=data/"updates.json"
                until=int(time.time())+8
                state_path.write_text(json.dumps({"rate_until":until,
                       "failure":"GitHub 匿名请求额度已用完。","last":0}),"utf8")
                time.sleep(3.8)
                limited=capture(old_board[1],"board-throttle").read_bytes()
                time.sleep(max(0,until-time.time())+1.8)
                clear=capture(old_board[1],"board-retry").read_bytes()
                assert limited!=clear
                assert json.loads(state_path.read_text("utf8"))["rate_until"]==until
                assert not (data/"backups").exists()
                exit_fixture()
                return

            if scenario=="tray-online":
                q=from_menu()
                wait(lambda:has(315) or has(314) or "秒后可重试" in message(q),"public check",24)
                assert has(315),message(q)
                photo("public-release")
                press(q,315)
                wait(lambda:has(316) or "下载失败" in message(q) or "秒后可重试" in message(q),"public download",130)
                assert has(316),message(q)
                metadata=json.loads((data/"updates.json").read_text("utf8"))
                assert metadata["notes"]
                release=metadata["release"]
                archive=data/"updates"/(release["hash"]+".zip")
                assert digest(archive.read_bytes())==release["hash"]
                print("Public ZIP",release["tag"],archive.stat().st_size)
                assert not (data/"backups").exists()
                photo("public-ready")
                exit_fixture()
                return
            if scenario=="online":
                # Only fetch the public release into this empty temporary cache.
                # This branch never asks the tray to install or run a download.
                dpi=desktop.fit(old_board[1],"gpui")["dpi"]
                time.sleep(.9)
                CAPTURES.mkdir(parents=True,exist_ok=True)
                click(old_board[1],200,28,dpi)
                time.sleep(1)
                click(old_board[1],940,485,dpi)
                state_path=data/"updates.json"
                wait(lambda:state_path.is_file(),"manual version check",22)
                state=json.loads(state_path.read_text("utf8"))
                assert state["release"] and not state["failure"],state
                release=state["release"]
                assert release["hash"] and not state["auto"]
                time.sleep(1)
                desktop.check(post(old_board[1],0x200,0,0))
                time.sleep(.3)
                assert desktop.screenshot(old_board[1],CAPTURES/"update-available.png",sparse=True)=="saved"
                click(old_board[1],425,detail_edges(old_board[1],dpi)[1]-64,dpi)
                zip_path=data/"updates"/(release["hash"]+".zip")
                wait(lambda:zip_path.is_file(),"package downloaded",137)
                assert digest(zip_path.read_bytes())==release["hash"]
                assert not (data/"backups").exists()
                assert board()==old_board
                print("PASS online native check and verified cache",release["tag"],zip_path.stat().st_size)
                desktop.check(post(handle,0x10,0,0))
                press(wait(lambda:dialog(p),"exit"),6)
                wait(lambda:not desktop.info(job,1,desktop.Accounting).active,"exit after download",18)
                return

            if scenario in ("success", "draft", "saved-draft"):
                dpi = geometry["dpi"]
                time.sleep(0.9)

                def press_board(x, y):
                    click(old_board[1], x, y, dpi)
                    time.sleep(0.8)

                CAPTURES.mkdir(parents=True, exist_ok=True)
                if scenario == "success":
                    press_board(222, 29)
                    # A hidden desktop can defer compositing until the next move.
                    def painted_settings():
                        desktop.check(post(old_board[1],0x200,0,0))
                        time.sleep(.35)
                        try:
                            return detail_edges(old_board[1],dpi)
                        except AssertionError:
                            press_board(200,28)
                            return None
                    _,bottom=wait(painted_settings,"settings painted")
                    assert (
                        desktop.screenshot(old_board[1], CAPTURES / "update-settings.png", sparse=True)
                        == "saved"
                    )

                    def preferences():
                        return json.loads((data / "updates.json").read_text("utf8"))

                    for expected in (True, False):
                        press_board(818, bottom-132)
                        wait(lambda: preferences().get("auto") == expected, "auto check toggle")
                    for expected in (new_version, ""):
                        press_board(529, bottom-64)
                        wait(lambda: preferences().get("skipped") == expected, "skip toggle")
                else:
                    if scenario=="draft":
                        (data/"drafts").write_bytes(b"prevent directory creation")
                    press_board(285, 28)
                    for char in "保留草稿":
                        desktop.check(post(old_board[1], 0x102, ord(char), 1))
                    time.sleep(1.3)
                    if scenario=="saved-draft":
                        protected=next((data/"drafts").glob("*.bin"))
                        sealed=protected.read_bytes()
                        assert sealed and "保留草稿".encode() not in sealed
            if scenario=="busy":
                import sqlite3
                with sqlite3.connect(db) as con:
                    con.execute("INSERT INTO runs(token,ticket_id,role,state) VALUES('occupied',?,'worker','active')",[tid])
                con.close()
                q=reveal()
                wait(lambda:has(317),"open occupied tasks")
                assert not has(316)
                photo("busy")
                press(q,317)
                wait(lambda:request(prefix,"/v2/snapshot",control).body.get("occupiedHint",0)>0, "occupied filter")
                with sqlite3.connect(db) as con:
                    con.execute("UPDATE runs SET state='done' WHERE token='occupied'")
                con.close()
                wait(lambda:has(316),"owner choice restored")
                time.sleep(1.2)
                assert board()==old_board and not (data/"backups").exists()
                exit_fixture()
                return
            if scenario in ("flow","rate"):
                q=from_menu()
                if scenario=="rate":
                    wait(lambda:"秒后可重试" in message(q),"rate notice")
                    assert not has(314) and has(311)
                    photo("rate")
                    wait(lambda:has(314),"retry enabled",14)
                    press(q,314)
                wait(lambda:has(315),"download available")
                photo("found")
                if scenario=="rate":
                    press(q,312)
                    wait(lambda:has(204),"inline release notes")
                    notes=C.create_unicode_buffer(4096)
                    send(get_item(q,204),0x000D,len(notes),C.addressof(notes))
                    assert "新版本说明" in notes.value
                    press(q,312)
                    wait(lambda:not has(204),"collapse release notes")
                press(q,315)
                wait(lambda:has(203),"measured progress")
                photo("progress")
                if scenario=="rate":
                    press(q,310)
                    wait(lambda:not panel(),"download continues hidden")
                    time.sleep(1.6)
                    assert reveal()==q
                wait(lambda:has(316),"ready after download")
                assert panel()==q
                if scenario=="rate":
                    assert not (data/"backups").exists()
                    exit_fixture()
                    return
            else:
                q=reveal(scenario=="success")
                if scenario=="draft":
                    wait(lambda:has(318) and "草稿" in message(q),"draft notice")
                    assert not has(316) and board()==old_board and not (live/".workbench-installing").exists()
                    photo("draft")
                    press(q,318)
                    time.sleep(1)
                    assert board()==old_board and not (data/"backups").exists()
                    (data/"drafts").unlink()
                    wait(lambda: list((data/"drafts").glob("*.bin")), "automatic retry after storage recovers")
                    exit_fixture()
                    return
                wait(lambda:has(316),"install action")
                assert new_version in message(q)
                assert reveal()==q
                assert not (live/".workbench-installing").exists()
                if scenario=="change":
                    newer=dict(metadata,zip_id=2002)
                    (data/"updates.json").write_text(json.dumps({"release":newer,"last":int(time.time())}))
                    # Another board signal may race the pending button click.
                    # The hash/IDs on screen remain authoritative even with the same tag.
                    desktop.check(post(handle,0x8000+83,0,0))
                    press(q,316)
                    wait(lambda:"已变化" in message(q),"target changed")
                    assert not has(316) and not (data/"backups").exists()
                    exit_fixture()
                    return
                press(q,310)
                wait(lambda:not panel(),"later")
                assert board()==old_board and not (live / ".workbench-installing").exists()
            if scenario == "custom":
                (live / "app/omp/independent.yml").write_text("user-edited fixture")
            time.sleep(0.9)  # A second install click must not be a double click.
            locked=(live/"app/omp/workbench.ts").open("rb") if scenario=="locked" else None
            if scenario!="flow":
                assert reveal(scenario=="success")==q
                wait(lambda:has(316),"resume same window")
            if scenario=="success":
                photo("ready")
                press(q,312)
                wait(lambda:has(204),"backup paths")
                info=C.create_unicode_buffer(4096)
                send(get_item(q,204),0x000D,len(info),C.addressof(info))
                assert "backups" in info.value,info.value
                photo("details")
                press(q,312)
                wait(lambda:not has(204),"collapse details")
            press(q,316)
            if scenario in ("success", "schema","flow","saved-draft"):

                def switched():
                    if dialog(pid):
                        raise AssertionError(message(dialog(pid)))
                    new = tray()
                    return new if new and new[0] != pid and board() and board() != old_board else None

                p, handle = wait(switched, "new tray, job transfer and board", 53)
                assert (live / "QUICKSTART.md").read_text().endswith(new_version)
                if scenario=="saved-draft":
                    assert protected.read_bytes()==sealed
                backups = list(live.glob(".workbench-*/old"))
                assert len(backups) == 1
                with ZipFile(BytesIO(before)) as archive:
                    for key in archive.namelist():
                        assert (backups[0] / key).read_bytes() == archive.read(key)
                time.sleep(2)
            else:
                # Windows publishes the banner and its detail in separate controls.
                def failure_text():
                    text=message(q) if panel()==q else ""
                    return text if "未完成安装" in text and "正在备份" not in text else None
                why=wait(failure_text,"inline error and reason",55)
                print("Expected refusal", scenario, why[:90])
                if locked:
                    locked.close()
                    assert "workbench.ts" in why and "仍使用原版本" in why,why
                if scenario == "draft":
                    assert board() == old_board and "看板" in why, why
                if scenario == "migration":
                    assert "试迁移" in why, why
                if scenario == "custom":
                    assert "已更改" in why, why
                if scenario == "rollback":
                    assert "未能就绪" in why and "仍使用原版本" in why, why
                press(q,310)
                wait(lambda: not panel(),"dismiss inline error")
                assert (live / "QUICKSTART.md").read_text().endswith("v1.2.9")
                with ZipFile(BytesIO(before)) as archive:
                    for key in archive.namelist():
                        if scenario != "custom" or key != "app/omp/independent.yml":
                            assert (live / key).read_bytes() == archive.read(key)
                        else:
                            assert (live / key).read_text() == "user-edited fixture"
                wait(board, "original board restored")
            assert not (live / ".workbench-installing").exists()
            assert config.read_bytes() == original_config
            assert (live / "unrelated.txt").read_text() == "preserve me"
            if scenario not in ("custom", "draft"):
                snapshots = list((data / "backups").glob("*/workbench.sqlite"))
                assert len(snapshots) == 1 and snapshots[0].stat().st_size > 0
                assert snapshots[0].with_name("launch.json").read_bytes() == original_config
            if scenario=="schema":
                import sqlite3
                def schema(path):
                    conn=sqlite3.connect(path)
                    try:
                        return conn.execute("SELECT max(version) FROM refinery_schema_history").fetchone()[0]
                    finally:
                        conn.close()
                assert schema(db)==22
                if old_gateway:
                    assert schema(snapshots[0]) == legacy_schema
            snapshot = request(prefix, "/v2/snapshot", control).body
            assert [(t["id"], t["paused"]) for t in snapshot["tickets"]] == [(tid, True)]
            desktop.check(post(handle, 0x10, 0, 0))
            press(wait(lambda: dialog(p), "exit"), 6)
            wait(lambda: not desktop.info(job, 1, desktop.Accounting).active, "entire group exited", 18)
            print("PASS", scenario, "cancel, package, configuration, database, process group")


if __name__ == "__main__":
    desktop.api(desktop.U, "SetProcessDpiAwarenessContext", W.BOOL, desktop.H)(-4)
    driver = Path(sys.argv[1]).resolve(strict=True)
    package = Path(sys.argv[2]).resolve(strict=True)
    for mode in sys.argv[3:] or ["flow","rate","board-rate","busy","change","success", "migration", "rollback", "custom", "draft", "saved-draft", "schema", "locked"]:
        verify(driver, package, mode)
