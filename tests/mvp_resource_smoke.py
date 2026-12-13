"""Measure matched OMP workloads on isolated Windows desktops and owned Jobs.

Requires Pillow, the production Gateway and GPUI builds, and the isolated Bun
and OMP packages. Both runs use a loopback script model and one real OMP ConPTY.
The workbench run adds an explicit association, the Gateway, a GPUI window, and
three queued cards. No GPU or unrelated process counters are collected.
"""

import argparse
from contextlib import ExitStack, contextmanager
import json
import os
from pathlib import Path
import platform
import socket
from statistics import median
from tempfile import TemporaryDirectory, gettempdir
import time
from unittest.mock import patch
from urllib.error import URLError
from uuid import uuid4

from board_window_smoke import Image, board_env, close, desktop, wintypes
from gateway_e2e import request


ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / ".runtime/mvp-resource"
FIXTURE = ROOT / "tests/fixtures/mvp-resource.mjs"


def launch(stack, name, command, folder, env):
    with patch.dict(os.environ, env, clear=True):
        return stack.enter_context(desktop.launch(name, command, folder, False))


def wait_marker(folder, name):
    def observed():
        failure = folder / "failure.json"
        if failure.exists():
            raise RuntimeError(json.loads(failure.read_text(encoding="utf-8")))
        path = folder / f"{name}.json"
        return json.loads(path.read_text(encoding="utf-8")) if path.exists() else None

    return desktop.wait_for(observed, name, 25)


@contextmanager
def temporary_workspace(mode):
    # Keep fixture Git discovery outside the product checkout. Only report
    # artifacts are written under the repository's ignored .runtime directory.
    base = Path(gettempdir()).resolve()
    prefix = f"omp-resource-{mode}-"
    workspace = TemporaryDirectory(prefix=prefix, dir=base)
    folder = Path(workspace.name)
    try:
        yield folder
    finally:
        if folder.resolve().parent != base or not folder.name.startswith(prefix):
            raise RuntimeError("Unexpected resource fixture cleanup path")
        # A just-terminated process can leave a mapped SQLite view briefly
        # locked even after its Job reports zero active processes.
        deadline = time.perf_counter() + 6
        while True:
            try:
                workspace.cleanup()
                break
            except (PermissionError, NotADirectoryError):
                if time.perf_counter() >= deadline:
                    raise
                time.sleep(0.1)


def sample(jobs, duration):
    before = {name: desktop.cpu_ms(job) for name, job in jobs.items()}
    readings = []
    start = time.perf_counter()
    while time.perf_counter() - start < duration:
        row = {}
        for name, job in jobs.items():
            live = desktop.info(job, 1, desktop.Accounting).active
            private, working, count = desktop.memory(job) if live else (0, 0, 0)
            row[name] = (private, working, count)
        row["total"] = tuple(sum(values) for values in zip(*row.values()))
        readings.append(row)
        time.sleep(0.4)
    elapsed = time.perf_counter() - start
    cpu = {name: desktop.cpu_ms(job) - before[name] for name, job in jobs.items()}
    cpu["total"] = sum(cpu.values())
    return {
        "seconds": round(elapsed, 3), "samples": len(readings),
        "memory_samples": readings,
        "memory_sample_columns": ["private_mib", "working_set_mib", "process_count"],
        "groups": {
            name: {
                "cpu_ms": round(cpu[name], 2),
                "cpu_pct_one_core": round(cpu[name] / (10 * elapsed), 3),
                "private_mib": round(median(row[name][0] for row in readings), 2),
                "working_set_mib_sum": round(median(row[name][1] for row in readings), 2),
                "processes_min_max": [min(row[name][2] for row in readings), max(row[name][2] for row in readings)],
            }
            for name in cpu
        },
    }


def checked(response, status):
    if response.status != status:
        raise RuntimeError(f"Expected HTTP {status}, got {response.status}: {response.body!r}")
    return response.body


def start_workbench(stack, name, desk, folder, args):
    control, source = uuid4().hex, uuid4().hex
    with socket.socket() as reservation:
        reservation.bind(("127.0.0.1", 0))
        port = reservation.getsockname()[1]
    address = f"http://127.0.0.1:{port}"
    env = board_env(address, control)
    gateway, _, _ = launch(stack, name, [args.gateway], folder, dict(env,
        OMP_WORKBENCH_DB=str(folder / "workbench.sqlite"), OMP_WORKBENCH_PORT=str(port),
        OMP_WORKBENCH_NOTIFICATIONS="off",
        OMP_WORKBENCH_LIMIT="4", OMP_WORKBENCH_SOURCE_TOKEN=source))

    def snapshot():
        return checked(request(address, "/v2/snapshot", control), 200)

    def ready():
        try:
            return snapshot().get("protocol") == 2
        except URLError:
            return False

    desktop.wait_for(ready, "isolated Gateway address")
    board, pid, _ = launch(stack, name, [args.board], folder, env)
    hwnd = desktop.wait_for(lambda: desktop.first_window(desk, pid), "isolated GPUI window")
    geometry = desktop.fit(hwnd, "gpui")
    assert geometry["matched"], geometry
    return address, control, source, gateway, board, hwnd, geometry["dpi"], snapshot


def show_four_cards(hwnd, dpi, path):
    assert desktop.screenshot(hwnd, path) == "saved"
    # All four in-progress cards have a white body, separated by the real blue lane.
    scale = dpi / 96
    with Image.open(path) as image:
        rows = [y for y in range(round(143 * scale), round(705 * scale))
                if image.getpixel((round(842 * scale), y)) == (255, 255, 255)]
    groups = []
    for y in rows:
        if groups and y - groups[-1][-1] <= 4 * scale:
            groups[-1].append(y)
        else:
            groups.append([y])
    count = sum(len(group) >= round(40 * scale) for group in groups)
    assert count == 4, f"Expected four rendered cards; observed {count} white card bands"


def run(args, mode, round_number):
    with temporary_workspace(mode) as folder, desktop.desktop() as (name, desk), ExitStack() as stack:
        settings = {"phaseSeconds": args.seconds}
        jobs = {}
        if mode == "workbench":
            address, control, source, gateway, board, hwnd, dpi, snapshot = start_workbench(stack, name, desk, folder, args)
            jobs.update(gateway=gateway, board=board)
            settings.update(address=address, token=control)

        (folder / "settings.json").write_text(json.dumps(settings), encoding="utf-8")
        # The existing ConPTY fixture starts an OMP child with its own HOME, agent
        # directory, daemon state, allowlisted loopback model and terminal settings.
        bun = args.modules / "bun/bin/bun.exe"
        env = {key: value for key, value in board_env("", "").items() if not key.startswith("OMP_")}
        native, _, _ = launch(stack, name, [bun, FIXTURE, args.modules, f"--exchange={folder}"], folder, env)
        jobs["native_fixture"] = native
        observed = wait_marker(folder, "native-ready")
        if mode == "workbench":
            def associated():
                return next((card for card in snapshot()["tickets"] if any(
                    session["id"] == observed["sessionId"] for session in card["sessions"])), None)

            tracked = desktop.wait_for(associated, "real OMP in its own card")["id"]
            for index in range(3):
                checked(request(address, "/v2/inbox", source, {
                    "kind": "request", "eventId": f"resource-queued-{index}",
                    "text": f"调研合成队列事项 {index + 1}", "tags": ["资源夹具"],
                }), 202)
            assert sum(card["state"] == "queued" for card in snapshot()["tickets"]) == 3
        time.sleep(1.6)
        if mode == "workbench":
            show_four_cards(hwnd, dpi, OUT / f"round-{round_number}-four-cards.png")

        phases = {"idle": sample(jobs, args.seconds)}
        (folder / "start-stream").touch()
        wait_marker(folder, "stream-open")
        phases["streaming"] = sample(jobs, args.seconds)
        assert not (folder / "stream-end.json").exists(), "The streaming phase did not last through sampling"
        wait_marker(folder, "stream-end")
        (folder / "start-wait").touch()
        wait_marker(folder, "native-wait")
        if mode == "workbench":
            def waiting():
                return any(question["kind"] == "ask" for card in snapshot()["tickets"] if card["id"] == tracked
                           for session in card["sessions"] for question in session["questions"])

            desktop.wait_for(waiting, "native ask registered in the real Gateway")
            slots = snapshot()["executionLimit"]
            changed = checked(request(address, "/v2/execution-limit", control, {
                "limit": 1, "revision": slots["revision"],
            }), 200)
            assert changed["limit"] == 1 and changed["occupied"] == 0
        phases["native_ask_wait"] = sample(jobs, args.seconds)
        if mode == "workbench":
            checked(request(address, f"/v2/tickets/{tracked}/stop", control, {}), 200)
            card = next(card for card in snapshot()["tickets"] if card["id"] == tracked)
            assert card["state"] == "stopped" and any(session["active"] for session in card["sessions"])

        (folder / "finish").touch()
        wait_marker(folder, "native-closed")
        desktop.wait_for(lambda: not desktop.info(native, 1, desktop.Accounting).active, "native fixture exit")
        phases["after_omp_exit"] = sample(jobs, min(args.seconds, 3))
        if mode == "workbench":
            close(board, hwnd)
            checked(request(address, "/v2/inbox", source, {
                "kind": "request", "eventId": "after-board-close", "text": "隔离看板关闭后的合成收件",
            }), 202)
            assert len(snapshot()["tickets"]) == 5
            phases["after_board_close"] = sample(jobs, min(args.seconds, 3))
        print(f"Round {round_number} {mode}: {', '.join(phases)}", flush=True)
        return {"round": round_number, "mode": mode, "phases": phases}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gateway", type=Path, default=ROOT / "gateway/target/debug/omp-workbench-gateway.exe")
    parser.add_argument("--board", type=Path, default=ROOT / "board/target/debug/omp-workbench-board.exe")
    parser.add_argument("--modules", type=Path, default=ROOT / ".runtime/node_modules")
    parser.add_argument("--seconds", default=4, type=int, choices=range(2, 9), metavar="{2..8}")
    parser.add_argument("--rounds", default=2, type=int, choices=range(1, 5), metavar="{1..4}")
    args = parser.parse_args()
    args.gateway, args.board, args.modules = (path.resolve() for path in (args.gateway, args.board, args.modules))
    if os.name != "nt" or not all(path.is_file() for path in (
        args.gateway, args.board, args.modules / "bun/bin/bun.exe", args.modules / "@oh-my-pi/pi-coding-agent/dist/cli.js",
    )):
        parser.error("Build the Windows Gateway and GPUI binaries, and install isolated Bun and OMP packages")
    OUT.mkdir(parents=True, exist_ok=True)
    desktop.api(desktop.U, "SetProcessDpiAwarenessContext", wintypes.BOOL, desktop.H)(-4)
    results = []
    for ordinal in range(1, args.rounds + 1):
        order = ("native", "workbench") if ordinal % 2 else ("workbench", "native")
        for mode in order:
            results.append(run(args, mode, ordinal))
    measurements = {
        "scope": "Exact owned Windows Job members; one headless ConPTY per arm; no GPU counters",
        "windows_version": platform.version(), "logical_cpu_count": os.cpu_count(),
        "omp_version": json.loads((args.modules / "@oh-my-pi/pi-coding-agent/package.json").read_text(encoding="utf-8"))["version"],
        "phase_target_seconds": args.seconds, "runs": results,
    }
    path = OUT / "results.json"
    path.write_text(json.dumps(measurements, indent=2) + "\n", encoding="utf-8")
    print(path)


if __name__ == "__main__":
    main()
