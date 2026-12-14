"""Windows 10/11 x64, Python 3.9+. Run from the repository root.

python experiments/desktop-board/measure.py --rounds 1 --screenshot
python experiments/desktop-board/measure.py --rounds 3 --gpu
python experiments/desktop-board/measure.py --idle-seconds 30 --gpu

Each process group gets a new desktop that never becomes the input desktop.
Visibility and the application's title markers are proxies. Neither certifies
a presented frame, a responsive control, or foreground performance.
"""
import argparse
from contextlib import contextmanager
import ctypes as C
from ctypes import wintypes as W
from hashlib import sha256
import json
import os
from pathlib import Path
import re
from statistics import median
import struct
import subprocess
import sys
import tempfile
from time import perf_counter as clock, sleep
import uuid
import zlib

LAB = Path(__file__).resolve().parents[2] / '.runtime' / 'gui-lab'
GPUI = LAB / 'target/release/omp-board.exe'
REACT = LAB / 'board.html'
WIDTH, HEIGHT = 1366, 768
K, U, G = [C.WinDLL(k, use_last_error=True) for k in ('kernel32', 'user32', 'gdi32')]
H, D, P, S = W.HANDLE, W.DWORD, C.c_void_p, C.c_size_t
CALLBACK = C.WINFUNCTYPE(W.BOOL, H, W.LPARAM)


def api(lib, name, result, *params):
    f = getattr(lib, name)
    f.restype, f.argtypes = result, params
    return f


def check(value):
    if not value:
        raise C.WinError(C.get_last_error())
    return value


class Startup(C.Structure):
    _fields_ = [('cb', D), ('reserved', P), ('desktop', W.LPWSTR), ('title', P),
                ('position_size_flags', D * 8), ('show', W.WORD), ('cb2', W.WORD),
                ('reserved2', P), ('stdio', H * 3)]


class Process(C.Structure):
    _fields_ = [('process', H), ('thread', H), ('pid', D), ('tid', D)]


class Limits(C.Structure):  # JOBOBJECT_EXTENDED_LIMIT_INFORMATION
    _fields_ = [('times', C.c_int64 * 2), ('flags', D), ('ws', S * 2),
                ('count', D), ('affinity', S), ('priority', D), ('scheduling', D),
                ('io', C.c_uint64 * 6), ('memory', S * 4)]


class Accounting(C.Structure):
    _fields_ = [('user', C.c_int64), ('kernel', C.c_int64), ('period', C.c_int64 * 2),
                ('faults', D), ('total', D), ('active', D), ('terminated', D)]


class Members(C.Structure):
    _fields_ = [('assigned', D), ('count', D), ('ids', S * 128)]


class Memory(C.Structure):
    _fields_ = [('cb', D), ('faults', D), ('peak', S), ('ws', S),
                ('pool_pagefile', S * 6), ('private', S)]


create_process = api(K, 'CreateProcessW', W.BOOL, W.LPCWSTR, W.LPWSTR, P, P, W.BOOL,
                     D, P, W.LPCWSTR, P, P)
close = api(K, 'CloseHandle', W.BOOL, H)
query = api(K, 'QueryInformationJobObject', W.BOOL, H, D, P, D, P)
open_process = api(K, 'OpenProcess', H, D, W.BOOL, D)
is_member = api(K, 'IsProcessInJob', W.BOOL, H, H, P)
read_memory = api(K, 'K32GetProcessMemoryInfo', W.BOOL, H, P, D)
set_desktop = api(U, 'SetThreadDesktop', W.BOOL, H)
pid_for = api(U, 'GetWindowThreadProcessId', D, H, P)
visible = api(U, 'IsWindowVisible', W.BOOL, H)
iconic = api(U, 'IsIconic', W.BOOL, H)
show = api(U, 'ShowWindowAsync', W.BOOL, H, C.c_int)
title_of = api(U, 'GetWindowTextW', C.c_int, H, W.LPWSTR, C.c_int)
client = api(U, 'GetClientRect', W.BOOL, H, P)
outer = api(U, 'GetWindowRect', W.BOOL, H, P)
resize = api(U, 'SetWindowPos', W.BOOL, H, H, C.c_int, C.c_int, C.c_int, C.c_int, D)
enumerate_windows = api(U, 'EnumDesktopWindows', W.BOOL, H, CALLBACK, W.LPARAM)


def wait_for(probe, label, timeout=12):
    deadline = clock() + timeout
    while clock() < deadline:
        result = probe()
        if result:
            return result
        sleep(.005)
    raise RuntimeError('Timeout waiting for ' + label)


@contextmanager
def desktop():
    name = 'omp-lab-' + uuid.uuid4().hex
    old = check(api(U, 'GetThreadDesktop', H, D)(K.GetCurrentThreadId()))
    create = api(U, 'CreateDesktopW', H, W.LPCWSTR, P, P, D, D, P)
    desk = check(create(name, None, None, 0, 0x01ff, None))
    try:
        check(set_desktop(desk))  # Only this thread. Never call SwitchDesktop.
        yield name, desk
    finally:
        check(set_desktop(old))
        check(api(U, 'CloseDesktop', W.BOOL, H)(desk))


def info(job, kind, cls):
    result = cls()
    check(query(job, kind, C.byref(result), C.sizeof(result), None))
    return result


@contextmanager
def launch(name, command, folder, bench):
    # Suspend until membership is guaranteed. No global PID scan or taskkill.
    start, proc = Startup(), Process()
    start.cb, start.desktop = C.sizeof(start), name
    args = C.create_unicode_buffer(subprocess.list2cmdline(list(map(str, command))))
    env = dict(os.environ, TEMP=str(folder), TMP=str(folder))
    if bench:
        env['OMP_BOARD_BENCH'] = '1'
    else:
        env.pop('OMP_BOARD_BENCH', None)
    block = C.create_unicode_buffer('\0'.join(f'{k}={v}' for k, v in sorted(env.items())) + '\0')
    job = check(api(K, 'CreateJobObjectW', H, P, P)(None, None))
    try:
        limits = Limits()
        limits.flags = 0x2000  # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        configure = api(K, 'SetInformationJobObject', W.BOOL, H, D, P, D)
        check(configure(job, 9, C.byref(limits), C.sizeof(limits)))
        t0 = clock()
        check(create_process(str(command[0]), args, None, None, False,
                             0x08000404, block, str(folder), C.byref(start), C.byref(proc)))
        try:
            if not api(K, 'AssignProcessToJobObject', W.BOOL, H, H)(job, proc.process):
                error = C.WinError(C.get_last_error())
                check(api(K, 'TerminateProcess', W.BOOL, H, D)(proc.process, 1))
                raise error
            if api(K, 'ResumeThread', D, H)(proc.thread) == 0xffffffff:
                raise C.WinError(C.get_last_error())
            yield job, proc.pid, t0
        finally:
            close(proc.thread)
            close(proc.process)
            if info(job, 1, Accounting).active:
                check(api(K, 'TerminateJobObject', W.BOOL, H, D)(job, 0))
                wait_for(lambda: not info(job, 1, Accounting).active, 'job exit', 5)
    finally:
        close(job)


def cpu_ms(job):
    # The job includes CPU used by subprocesses that exited between samples.
    a = info(job, 1, Accounting)
    return (a.user + a.kernel) / 10000


def memory(job):
    # Retry a sample if a short-lived subprocess exits mid-read. Do not accept
    # incomplete sums, including when an existing sandboxed child denies access.
    for _ in range(5):
        group = info(job, 3, Members)
        private = ws = 0
        for pid in group.ids[:group.count]:
            handle = open_process(0x1000, False, pid)  # QUERY_LIMITED_INFORMATION
            if not handle:
                break
            try:
                yes, m = W.BOOL(), Memory()
                check(is_member(handle, job, C.byref(yes)))
                m.cb = C.sizeof(m)
                if not yes.value or not read_memory(handle, C.byref(m), m.cb):
                    break
                private += m.private
                ws += m.ws
            finally:
                close(handle)
        else:
            if group.count and group.count == group.assigned:
                return private / 1048576, ws / 1048576, group.count
        sleep(.01)
    raise RuntimeError('Unable to sample every job process')


def size(hwnd, query_rect=client):
    rect = W.RECT()
    check(query_rect(hwnd, C.byref(rect)))
    return rect.right - rect.left, rect.bottom - rect.top


def first_window(desk, pid):
    matches = []

    @CALLBACK
    def test(hwnd, _):
        owner = D()
        pid_for(hwnd, C.byref(owner))
        if owner.value == pid and visible(hwnd) and not iconic(hwnd):
            r = W.RECT()
            if client(hwnd, C.byref(r)) and r.right >= 400 and r.bottom >= 300:
                matches.append((r.right * r.bottom, hwnd))
        return True

    C.set_last_error(0)  # Empty desktops can return FALSE with ERROR_SUCCESS.
    if not enumerate_windows(desk, test, 0) and C.get_last_error():
        raise C.WinError(C.get_last_error())
    return max(matches)[1] if matches else None


def window_title(hwnd):
    title = C.create_unicode_buffer(200)
    title_of(hwnd, title, len(title))
    return title.value


def marker_text(hwnd):
    # Only export generated marker fields. Chrome may append its own title.
    match = re.search(r'OMPBENCH \d+(?: W[\d.]+ H[\d.]+ D[\d.]+)?', window_title(hwnd))
    return match[0] if match else None


def marker(hwnd):
    text = marker_text(hwnd)
    return int(text.split()[1]) if text else -1


def fit(hwnd, app):
    # Chromium can include its custom title bar in the top-level client rect.
    # Prefer the renderer child where available and record which rect was used.
    find_child = api(U, 'FindWindowExW', H, H, H, W.LPCWSTR, W.LPCWSTR)
    view = None
    if app == 'react':
        child = find_child(hwnd, None, 'Chrome_RenderWidgetHostHWND', None)
        if child and min(size(child)) > 300:
            view = child
    target = view or hwnd
    dpi = check(api(U, 'GetDpiForWindow', D, H)(hwnd))
    wanted = tuple(round(n * dpi / 96) for n in (WIDTH, HEIGHT))
    for _ in range(3):
        w, h = size(target)
        if (w, h) == wanted:
            break
        x, y = size(hwnd, outer)
        check(resize(hwnd, None, 0, 0, x + wanted[0] - w, y + wanted[1] - h, 0x4016))
        sleep(.1)
    actual = size(target)
    return dict(rect='renderer' if view else 'client', dpi=dpi, target_px=wanted,
                measured_px=actual, measured_dip=[round(n * 96 / dpi, 2) for n in actual],
                client_px=size(hwnd), matched=actual == wanted)


def phase(job, hwnd, seconds, gpu, minimized=False):
    def pids():
        group = info(job, 3, Members)
        return group.ids[:group.count]

    probe = gpu.Gpu(pids) if gpu else None
    seq0 = marker(hwnd)
    begin = cpu_ms(job)
    start = clock()
    samples = []
    while True:
        if bool(iconic(hwnd)) != minimized:
            raise RuntimeError('Unexpected window state during measurement')
        samples.append(memory(job))
        left = start + seconds - clock()
        if left <= 0:
            break
        sleep(min(left, .25))
    busy = cpu_ms(job) - begin
    elapsed = clock() - start
    private, ws, count = zip(*samples)
    data = dict(seq=[seq0, marker(hwnd)], seconds=round(elapsed, 3), samples=len(samples),
                processes=[min(count), max(count)], private_mib=round(median(private), 2),
                ws_sum_mib=round(median(ws), 2), cpu_ms=round(busy, 2),
                cpu_pct_one_core=round(busy / (10 * elapsed), 3))
    if probe:
        data['gpu'] = probe.finish()
    return data


def screenshot(hwnd, path, *, sparse=False):
    # Only the test HWND, after measurement. Never copy pixels from the screen.
    w, h = size(hwnd)
    dc = check(api(G, 'CreateCompatibleDC', H, H)(None))
    select = api(G, 'SelectObject', H, H, H)
    bits = P()
    header = struct.pack('<IiiHH6I', 40, w, -h, 1, 32, 0, 0, 0, 0, 0, 0)
    try:
        dib = api(G, 'CreateDIBSection', H, H, P, D, P, H, D)
        bitmap = check(dib(dc, header, 0, C.byref(bits), None, 0))
        old = check(select(dc, bitmap))
        try:
            if not api(U, 'PrintWindow', W.BOOL, H, H, D)(hwnd, dc, 3):
                return 'unsupported'
            bgrx = C.string_at(bits, 4 * w * h)
        finally:
            select(dc, old)
            api(G, 'DeleteObject', W.BOOL, H)(bitmap)
    finally:
        api(G, 'DeleteDC', W.BOOL, H)(dc)

    # Short history lists can have no content in the middle half of the view.
    sample = bgrx[::44] if sparse else bgrx[w*h:3*w*h:44]
    if len(set(sample)) < 8:
        return 'blank'
    rgb = bytearray(w * h * 3)
    for i in range(3):
        rgb[i::3] = bgrx[2-i::4]
    rows = b''.join(b'\0' + rgb[i:i+w*3] for i in range(0, len(rgb), w*3))

    def chunk(kind, data):
        return struct.pack('>I', len(data)) + kind + data + struct.pack('>I', zlib.crc32(kind+data))

    path.write_bytes(b'\x89PNG\r\n\x1a\n'
                     + chunk(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, 2, 0, 0, 0))
                     + chunk(b'IDAT', zlib.compress(rows)) + chunk(b'IEND', b''))
    return 'saved'


def command(app, folder, chrome, bench=True):
    if app == 'gpui':
        return [GPUI]
    return [chrome, '--user-data-dir=' + str(folder / 'profile'),
            '--app=' + REACT.as_uri() + ('#bench' if bench else ''), f'--window-size={WIDTH},{HEIGHT}',
            '--no-first-run', '--no-default-browser-check', '--disable-background-networking',
            '--disable-component-update', '--disable-sync', '--disable-extensions',
            '--disable-default-apps']


def elapsed_ms(start):
    return round(1000 * (clock() - start), 2)


def playback(row, job, hwnd, gpu):
    sleep(.45)
    row['initial_marker'] = marker_text(hwnd)
    row['idle'] = phase(job, hwnd, 3, gpu)
    if row['idle']['seq'] != [0, 0]:
        raise RuntimeError('Idle period overlapped a board update')

    wait_for(lambda: marker(hwnd) >= 1, 'first update')
    first_seq, anchor = marker(hwnd), clock()
    row['active'] = phase(job, hwnd, 4, gpu)
    row['active_marker'] = marker_text(hwnd)
    if row['active']['seq'][1] <= first_seq:
        raise RuntimeError('No active progress')
    check(show(hwnd, 6))  # SW_MINIMIZE, on the isolated desktop only
    wait_for(lambda: iconic(hwnd), 'minimize')
    row['minimized'] = phase(job, hwnd, 3, gpu, minimized=True)

    # Estimate the current 500 ms tick from the first observed tick.
    # Require at least five new ticks even if the title froze while hidden.
    start = clock()
    target = max(row['active']['seq'][1] + 5, first_seq + int(2 * (start - anchor)))
    row['restore_target_seq'] = target
    check(show(hwnd, 9))  # SW_RESTORE
    wait_for(lambda: visible(hwnd) and not iconic(hwnd), 'restore')
    row['restore_visible_ms'] = elapsed_ms(start)
    row['restore_visible_seq'] = marker(hwnd)
    wait_for(lambda: marker(hwnd) >= target, 'restored board title')
    row['restore_ready_ms'] = elapsed_ms(start)
    row['restore_ready_seq'] = marker(hwnd)


def run(app, chrome, capture, gpu=None, idle_seconds=None, settle_seconds=10):
    with tempfile.TemporaryDirectory(dir=LAB, prefix='windows-') as work, desktop() as (name, desk):
        folder = Path(work)
        bench = idle_seconds is None
        cmd = command(app, folder, chrome, bench)
        with launch(name, cmd, folder, bench and app == 'gpui') as (job, pid, t0):
            def window():
                if not info(job, 1, Accounting).active:
                    raise RuntimeError(app + ' exited before opening a window')
                return first_window(desk, pid)

            hwnd = wait_for(window, app + ' window')
            row = dict(app=app, visible_ms=elapsed_ms(t0), initial_client_px=size(hwnd))
            if bench:
                wait_for(lambda: marker(hwnd) >= 0, app + ' initial title marker')
                row['ready_ms'] = elapsed_ms(t0)
                row['geometry'] = fit(hwnd, app)
                playback(row, job, hwnd, gpu)
            else:
                wait_for(lambda: 'OMP 工作台' in window_title(hwnd), app + ' default title')
                row['title_ms'] = elapsed_ms(t0)
                row['geometry'] = fit(hwnd, app)
                row['settle_seconds'] = settle_seconds
                sleep(row['settle_seconds'])
                row['idle'] = phase(job, hwnd, idle_seconds, gpu)
                del row['idle']['seq']
                if 'OMP 工作台' not in window_title(hwnd):
                    raise RuntimeError('Expected a paused board')
            if capture:
                sleep(.4)
                row['screenshot'] = screenshot(hwnd, LAB / ('native-' + app + '.png'))

            # Give this window a chance to exit normally before job cleanup.
            api(U, 'PostMessageW', W.BOOL, H, D, W.WPARAM, W.LPARAM)(hwnd, 0x10, 0, 0)
            deadline = clock() + 1
            while info(job, 1, Accounting).active and clock() < deadline:
                sleep(.05)
            return row


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--rounds', type=int, default=1)
    parser.add_argument('--only', choices=['gpui', 'react'])
    parser.add_argument('--screenshot', action='store_true', help='capture after the final round')
    parser.add_argument('--gpu', action='store_true', help='sample job GPU engine counters via PDH')
    parser.add_argument('--idle-seconds', type=int, help='normal paused mode, sample only after settling')
    parser.add_argument('--settle-seconds', type=int, default=10, help='wait before sampling a paused window')
    parser.add_argument('--chrome', type=Path)
    options = parser.parse_args()
    if options.rounds < 1:
        parser.error('--rounds must be positive')
    if options.idle_seconds is not None and options.idle_seconds < 1:
        parser.error('--idle-seconds must be positive')
    if options.settle_seconds != 10 and (options.settle_seconds < 0 or not options.idle_seconds):
        parser.error('--settle-seconds requires a paused run and a nonnegative value')
    if C.sizeof(P) != 8:
        parser.error('64-bit Python is required')
    chrome = options.chrome or next(
        (p for env in ['ProgramFiles', 'ProgramFiles(x86)', 'LOCALAPPDATA'] if env in os.environ
         for p in [Path(os.environ[env]) / 'Google/Chrome/Application/chrome.exe'] if p.is_file()), None)
    if options.only != 'gpui' and not (chrome and chrome.is_file() and REACT.is_file()):
        parser.error('Build board.html and install Chrome or specify --chrome')
    if options.only != 'react' and not GPUI.is_file():
        parser.error('Build the release omp-board.exe first')
    check(api(U, 'SetProcessDpiAwarenessContext', W.BOOL, H)(-4))
    gpu = None
    if options.gpu:
        import gpu_probe as gpu
    apps = [options.only] if options.only else ['gpui', 'react']
    prefix = 'measure-' + (options.only + '-' if options.only else '')
    if options.idle_seconds:
        if options.settle_seconds != 10:
            prefix += f'warm-{options.settle_seconds}s-'
        prefix += f'idle-{options.idle_seconds}s-'
    out = LAB / f'{prefix}{options.rounds}.json'
    artifacts = {'react': REACT, 'gpui': GPUI}
    result = dict(windows_build=sys.getwindowsversion().build, target_dip=[WIDTH, HEIGHT],
                  sha256={a:sha256(artifacts[a].read_bytes()).hexdigest() for a in apps},
                  desktop='isolated, never switched to input', chrome_profile='fresh per run',
                  cpu='job kernel + user, 100% = one logical core',
                  memory='median of job process sums, shared pages can repeat in WS',
                  gpu=gpu.available() if gpu else None,
                  timing='HWND visible and title sequence proxies, not presentation',
                  runs=[])
    for i in range(options.rounds):
        for app in (apps[::-1] if i % 2 else apps):
            print('Round', i+1, app, flush=True)
            row = run(app, chrome, options.screenshot and i == options.rounds - 1, gpu, options.idle_seconds, options.settle_seconds)
            if not row['geometry']['matched']:
                raise RuntimeError('Window geometry differs from the comparison viewport')
            if not options.idle_seconds:
                for key in ['initial_marker','active_marker']:
                    if f' W{WIDTH} H{HEIGHT} D' not in (row[key] or ''):
                        raise RuntimeError('Application viewport differs from the comparison viewport')
            result['runs'].append(dict(round=i+1, **row))
            print(json.dumps(row), flush=True)
    if any(sha256(artifacts[a].read_bytes()).hexdigest()!=result['sha256'][a] for a in apps):
        raise RuntimeError('Build changed during measurement')
    out.write_text(json.dumps(result, indent=2) + '\n', encoding='utf-8')
    print('Saved', out.name)


if __name__ == '__main__':
    main()
