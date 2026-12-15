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

from tray_window_smoke import api, desktop, post, request, windows
from board_window_smoke import click, CAPTURES, detail_edges


def digest(data):
    return hashlib.sha256(data).hexdigest()


def bundle(entries, tag, schema=18):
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
    before = bundle(files, "v0.1.5" if scenario=="online" else "v1.2.9", 17 if scenario == "schema" else 18)
    with ZipFile(BytesIO(before)) as z:
        z.extractall(live)
    (live / "unrelated.txt").write_text("preserve me")
    official = bundle(files, new_version, 999 if scenario == "migration" else 18)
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
    if scenario!="online":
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
        OMP_TEST_FIXTURE_UPDATE=scenario,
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
                    raise

            def press(h, button):
                target = get_item(h, button)
                if not target and button == 1:
                    only = [x for p, x, k, t in windows(desk, h) if k == "Button"]
                    assert len(only) == 1, message(h)
                    target = only[0]
                assert target, message(h)
                desktop.check(post(target, 0xF5, 0, 0))

            p, handle = wait(tray, "old tray")
            old_board = wait(board, "old board")
            assert p == pid
            time.sleep(2.6)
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

            def trigger(yes, from_board=False):
                if from_board:
                    click(old_board[1], 440, bottom-64, dpi)
                else:
                    desktop.check(post(handle, 0x8000 + 83, 0, 0))
                q = wait(lambda: dialog(pid), "installation prompt")
                wait(lambda: new_version in message(q), "prompt with target version")
                press(q, 6 if yes else 7)
                wait(lambda: not dialog(pid), "decision acknowledged")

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

            if scenario in ("success", "draft"):
                geometry = desktop.fit(old_board[1], "gpui")
                dpi = geometry["dpi"]
                time.sleep(0.9)

                def press_board(x, y):
                    click(old_board[1], x, y, dpi)
                    time.sleep(0.8)

                CAPTURES.mkdir(parents=True, exist_ok=True)
                if scenario == "success":
                    press_board(200, 28)
                    assert (
                        desktop.screenshot(old_board[1], CAPTURES / "update-settings.png", sparse=True)
                        == "saved"
                    )

                    _,bottom=detail_edges(old_board[1],dpi)

                    def preferences():
                        return json.loads((data / "updates.json").read_text("utf8"))

                    for expected in (True, False):
                        press_board(818, bottom-132)
                        wait(lambda: preferences().get("auto") == expected, "auto check toggle")
                    for expected in (new_version, ""):
                        press_board(529, bottom-64)
                        wait(lambda: preferences().get("skipped") == expected, "skip toggle")
                else:
                    press_board(312, 28)
                    for char in "保留草稿":
                        desktop.check(post(old_board[1], 0x102, ord(char), 1))
                    time.sleep(0.6)
            trigger(False, scenario == "success")
            assert board() == old_board and not (live / ".workbench-installing").exists()
            if scenario == "custom":
                (live / "app/omp/independent.yml").write_text("user-edited fixture")
            time.sleep(0.9)  # A second install click must not be a double click.
            locked=(live/"app/omp/workbench.ts").open("rb") if scenario=="locked" else None
            trigger(True, scenario == "success")
            if scenario in ("success", "schema"):

                def switched():
                    if dialog(pid):
                        raise AssertionError(message(dialog(pid)))
                    new = tray()
                    return new if new and new[0] != pid and board() and board() != old_board else None

                p, handle = wait(switched, "new tray, job transfer and board", 53)
                assert (live / "QUICKSTART.md").read_text().endswith(new_version)
                backups = list(live.glob(".workbench-*/old"))
                assert len(backups) == 1
                with ZipFile(BytesIO(before)) as archive:
                    for key in archive.namelist():
                        assert (backups[0] / key).read_bytes() == archive.read(key)
                time.sleep(2)
            else:
                error = wait(lambda: dialog(pid), "upgrade error", 55)
                why = wait(lambda: message(error) if len(message(error)) > 12 else None, "error body")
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
                    assert "仍使用原版本" in why, why
                press(error, 1)
                wait(lambda: not dialog(pid), "dismiss error")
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
    for mode in sys.argv[3:] or ["success", "migration", "rollback", "custom", "draft", "schema", "locked"]:
        verify(driver, package, mode)
