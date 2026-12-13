"""Check the recorded Windows PoC run boundaries and show medians and ranges.

Run from the repository root. An optional folder can contain fresh measure*.json files.
"""
import json
import sys
from pathlib import Path
from statistics import median

BASE = Path(__file__).resolve().parents[2] / "docs/poc/010-desktop-board"


def read(filename, rounds, base=BASE):
    data = json.loads((base / filename).read_text(encoding='utf-8'))
    assert len(data['runs']) == rounds * 2
    for index in range(rounds):
        pair = data['runs'][index*2:index*2+2]
        assert {r['app'] for r in pair} == {'gpui', 'react'}
        assert all(r['round'] == index + 1 for r in pair)
    for r in data['runs']:
        assert r['geometry']['matched'] and r['geometry']['measured_dip'] == [1366, 768]
        if 'active' in r:
            assert r['initial_marker'].startswith('OMPBENCH 0 W1366 H768 D')
            a, b = r['active']['seq']
            assert a == 1 and b > a
            # The second title read follows the final PDH sample. A tick can land between reads.
            fields = r['active_marker'].split()
            assert fields[0] == 'OMPBENCH' and fields[2:4] == ['W1366','H768']
            assert b <= int(fields[1]) <= b+1
            assert int(fields[1]) <= r['minimized']['seq'][0] <= b+1
            assert r['minimized']['seq'][0] == r['minimized']['seq'][1]
            assert r['restore_ready_seq'] >= r['restore_target_seq'] >= b + 5
        else:
            assert r['idle']['seconds'] >= 30 and r['settle_seconds'] == 60
    return data['runs']


def show(rows, key):
    def sample(app):
        vals = []
        for row in rows:
            if row['app'] != app:
                continue
            val = row
            for field in key.split('.'):
                val = val.get(field) if isinstance(val, dict) else None
            if val is None:
                return 'n/a'
            vals.append(val)
        return f'{median(vals):.3f} [{min(vals):.3f}, {max(vals):.3f}]'
    print(f"{key:39} {sample('gpui'):30} {sample('react')}")


ACTIVE = 'measure-4.json'
IDLE = 'measure-warm-60s-idle-30s-2.json'


def samples(base=BASE):
    runs = read(ACTIVE, 4, base)
    idle = read(IDLE, 2, base)
    assert len({r['geometry']['dpi'] for r in runs+idle}) == 1
    builds = [json.loads((base/name).read_text(encoding='utf-8'))['sha256'] for name in (ACTIVE, IDLE)]
    assert builds[0] == builds[1]
    return runs, idle, builds[0]


if __name__ == '__main__':
    runs, idle, hashes = samples(Path(sys.argv[1]) if len(sys.argv) > 1 else BASE)
    print('median [min, max]                       GPUI                           React / Chrome')
    for metric in ['visible_ms', 'ready_ms', 'restore_visible_ms', 'restore_ready_ms']:
        show(runs, metric)
    for stage, sample in [('idle', idle), ('active', runs), ('minimized', runs)]:
        for metric in ['private_mib', 'ws_sum_mib', 'cpu_ms', 'cpu_pct_one_core', 'gpu.busiest_engine_pct']:
            show(sample, stage+'.'+metric)
