"""Windows-only comparison on a single local client. No user data, OMP or production server."""
import argparse
import ctypes as C
import http.client
import itertools
import json
import math
from pathlib import Path
import platform
import sqlite3
import statistics as st
import subprocess
import tempfile
import threading
import time
from ctypes import wintypes as W

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
LAB = ROOT / '.runtime' / 'stack-lab'
BUN = ROOT / '.runtime' / 'node_modules' / 'bun' / 'bin' / 'bun.exe'
READS, WRITES = 2000, 100
kernel = C.WinDLL('kernel32', use_last_error=True)
psapi = C.WinDLL('psapi', use_last_error=True)


class Memory(C.Structure):
    _fields_ = [('cb', W.DWORD), ('faults', W.DWORD)] + [
        (k, C.c_size_t) for k in
        ('peak_ws', 'ws', 'peak_page', 'page', 'peak_nonpage', 'nonpage',
         'pagefile', 'max_pagefile', 'private')]


def sample(proc):
    # Query only this child process. Windows process CPU is quantized.
    handle = W.HANDLE(int(proc._handle))
    m = Memory()
    m.cb = C.sizeof(m)
    ts = [C.c_ulonglong() for _ in range(4)]
    if not psapi.GetProcessMemoryInfo(handle, C.byref(m), m.cb):
        raise C.WinError(C.get_last_error())
    if not kernel.GetProcessTimes(handle, *[C.byref(t) for t in ts]):
        raise C.WinError(C.get_last_error())
    return {'ws': m.ws/1048576, 'private': m.private/1048576,
            'cpu_ms': (ts[2].value+ts[3].value)/10000}


def percentile(data, frac):
    return sorted(data)[math.ceil(frac*len(data))-1]


def run(name, command, idle_s):
    with tempfile.TemporaryDirectory(prefix='omp-stack-', dir=LAB) as folder:
        path = Path(folder) / 'test.db'
        db = sqlite3.connect(path)
        db.executescript((HERE/'seed.sql').read_text(encoding='utf-8'))
        db.commit()
        db.close()
        conn = None
        clock = time.perf_counter_ns
        start = clock()
        proc = subprocess.Popen([*command, str(path)], cwd=folder,
                                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                creationflags=subprocess.CREATE_NO_WINDOW)
        killer = threading.Timer(45, proc.kill)
        killer.start()
        try:
            line = proc.stdout.readline().decode().strip()
            assert line.startswith('READY '), (name, line, proc.poll())
            _, port, wal, sync, version = line.split()
            assert wal.lower() == 'wal' and sync == '2', line
            conn = http.client.HTTPConnection('127.0.0.1', int(port), timeout=5)
            def board():
                t = clock()
                conn.request('GET', '/board')
                resp = conn.getresponse()
                raw = resp.read()
                cost = (clock()-t)/1e6
                assert resp.status == 200 and not resp.will_close
                return raw, cost
            def post(i, status, suffix=''):
                data = json.dumps({'event': 'e'+str(i), 'title': '订单取消时限 '+str(i)+suffix},
                                  ensure_ascii=False).encode()
                t = clock()
                conn.request('POST', '/inbox', body=data, headers={'Content-Type': 'application/json'})
                resp = conn.getresponse()
                raw = resp.read()
                cost = (clock()-t)/1e6
                assert resp.status == status and not resp.will_close, (resp.status, raw[:100])
                assert json.loads(raw) == {'id': 257+i}
                return cost
            raw, _ = board()
            first = (clock()-start)/1e6
            assert len(json.loads(raw)) == 40 and json.loads(raw)[0]['id'] == 256
            for _ in range(50):
                board()
            post(0,202)
            post(0,200)
            post(0,409,'changed')
            time.sleep(0.4)
            idle = sample(proc)
            time.sleep(idle_s)
            pre = sample(proc)
            read = [board()[1] for _ in range(READS)]
            mid = sample(proc)
            write = [post(i,202) for i in range(1,WRITES+1)]
            end = sample(proc)
            for i in range(1,WRITES+1):
                post(i,200)
            cards = json.loads(board()[0])
            assert cards == [{'id': 257+i, 'title': '订单取消时限 '+str(i),
                              'state': 'queued','tag': '订单', 'next': '等待分派'}
                             for i in range(WRITES,WRITES-40,-1)]
            time.sleep(0.5)
            final = sample(proc)
            row = dict(name=name, sqlite=version, first_ms=first, private=pre['private'],
                       ws=pre['ws'], idle_cpu_ms=pre['cpu_ms']-idle['cpu_ms'],
                       get50=st.median(read), get95=percentile(read,.95),
                       post50=st.median(write), post95=percentile(write,.95),
                       get_cpu_ms=(mid['cpu_ms']-pre['cpu_ms'])*1000/READS,
                       post_cpu_ms=(end['cpu_ms']-mid['cpu_ms'])*1000/WRITES,
                       after_private=final['private'], after_ws=final['ws'])
        finally:
            killer.cancel()
            if conn:
                conn.close()
            if proc.poll() is None:
                proc.terminate()
            proc.wait(timeout=10)
            proc.stdout.close()
        db = sqlite3.connect(path)
        try:
            for table in ['receipt','ticket','intent']:
                assert db.execute('select count(*) from '+table).fetchone()[0] == 257+WRITES
            assert db.execute('pragma integrity_check').fetchall() == [('ok',)]
            assert not db.execute('pragma foreign_key_check').fetchall()
        finally:
            db.close()
        return row


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--smoke', action='store_true')
    parser.add_argument('--rust', type=Path, default=LAB/'target/release/omp-stack-probe.exe')
    args = parser.parse_args()
    LAB.mkdir(exist_ok=True, parents=True)
    services = {'rust':[str(args.rust.resolve())], 'bun':[str(BUN),str(HERE/'bun.mjs')],
                'smol':[str(BUN),'--smol',str(HERE/'bun.mjs')]}
    orders = list(itertools.permutations(services))
    if args.smoke:
        orders = orders[:1]
    rows = []
    idle = 0.25 if args.smoke else 3.0
    for index, order in enumerate(orders):
        for name in order:
            row = run(name,services[name],idle)
            rows.append(row)
            print(index+1, name, row['sqlite'], 'first(ms), private/WS(MiB), read95/write95(ms)',
                  *[round(row[k],3) for k in ('first_ms','private','ws','get95','post95')],flush=True)
    data = dict(os=platform.platform(),reads=READS,writes=WRITES,idle_s=idle,runs=rows)
    for name in services:
        summary = {k:round(st.median(r[k] for r in rows if r['name']==name),3)
                   for k in rows[0] if k not in ['name','sqlite']}
        print(name,summary)
    out = LAB/('smoke.json' if args.smoke else 'raw.json')
    out.write_text(json.dumps(data,indent=2)+'\n',encoding='utf-8')


if __name__ == '__main__':
    main()
