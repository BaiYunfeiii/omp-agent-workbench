"""Optional Windows PDH sampling for measure.py. No all-process wildcard query.

Call available() before timed runs to localize the counter. Construct Gpu with
a callable returning the job PIDs. Call finish() at the end of the interval.
Running this module directly checks counter registration only.
"""
import ctypes as C
from ctypes import wintypes as W
from functools import lru_cache
import json
import os
import re
from time import perf_counter


class CounterInfo(C.Structure):
    # Prefix of PDH_COUNTER_INFO_W up to szFullPath.
    _fields_ = [('fields', W.DWORD * 6), ('user', C.c_size_t * 2), ('path', W.LPWSTR)]


class Value(C.Structure):
    _fields_ = [('status', W.DWORD), ('number', C.c_double)]


class Unavailable(Exception):
    pass


MORE_DATA = 0x800007D2
OWN = f'(pid_{os.getpid()}_*)'


def call(name, *args, allowed=()):
    status = getattr(C.windll.pdh, name)(*args) & 0xffffffff
    if status and status not in allowed:
        raise Unavailable(f'{name} 0x{status:08X}')
    return status


@lru_cache(maxsize=1)
def localized():
    # PdhAddEnglishCounterW localizes a path without expanding its wildcard.
    query, counter = W.HANDLE(), W.HANDLE()
    try:
        call('PdhOpenQueryW', None, 0, C.byref(query))
        path = rf'\GPU Engine{OWN}\Utilization Percentage'
        call('PdhAddEnglishCounterW', query, path, 0, C.byref(counter))
        size = W.DWORD()
        call('PdhGetCounterInfoW', counter, False, C.byref(size), None, allowed=(MORE_DATA,))
        buf = C.create_string_buffer(size.value)
        call('PdhGetCounterInfoW', counter, False, C.byref(size), buf)
        path = CounterInfo.from_buffer(buf).path
        if not path or path.count(OWN) != 1:
            raise Unavailable('unknown localized counter path')
        return path, None
    except Unavailable as error:
        return None, str(error)
    except (OSError, AttributeError):
        return None, 'PDH unavailable'
    finally:
        if query:
            C.windll.pdh.PdhCloseQuery(query)


def available():
    _, reason = localized()
    if reason:
        return dict(available=False, reason=reason)
    return dict(available=True, metric='PDH GPU Engine, busiest engine interval mean across job PIDs')


def paths(pids):
    template, reason = localized()
    if reason:
        raise Unavailable(reason)
    found = {}
    for pid in set(pids):
        pattern = template.replace(OWN, f'(pid_{int(pid)}_*)')
        size = W.DWORD()
        expand = 'PdhExpandWildCardPathW'
        code = call(expand, None, pattern, None, C.byref(size), 0, allowed=(MORE_DATA, 0x800007D1))
        if code == 0x800007D1 or not size.value:
            continue
        buf = C.create_unicode_buffer(size.value)
        call(expand, None, pattern, buf, C.byref(size), 0)
        for path in buf[:].split('\0'):
            if not path:
                continue
            m = re.search(r'\(pid_(\d+)_(luid_.+?_phys_\d+_eng_\d+)_engtype_[^)]+\)', path, re.I)
            if not m or int(m[1]) != pid or '*' in path:
                raise Unavailable('unexpected engine name')
            found[path] = pid, m[2].lower()
    return found


class Gpu:
    def __init__(self, pids):
        self.pids = pids
        self.query = W.HANDLE()
        self.counters = []
        self.reason = None
        try:
            self.paths = paths(pids())
            if not self.paths:
                raise Unavailable('no matching GPU engine instances')
            call('PdhOpenQueryW', None, 0, C.byref(self.query))
            for path, (_, engine) in self.paths.items():
                counter = W.HANDLE()
                call('PdhAddCounterW', self.query, path, 0, C.byref(counter))
                self.counters.append((engine, counter))
            self.owners = {pid for pid, _ in self.paths.values()}
            self.start = self.collect()
        except Unavailable as error:
            self.reason = str(error)
            self.close()

    def collect(self):
        if not self.owners.issubset(self.pids()):
            raise Unavailable('GPU process exited')
        call('PdhCollectQueryData', self.query)
        return perf_counter()

    def close(self):
        if self.query:
            C.windll.pdh.PdhCloseQuery(self.query)
            self.query = W.HANDLE()

    def finish(self):
        try:
            if self.reason:
                raise Unavailable(self.reason)
            seconds = self.collect() - self.start
            if self.paths != paths(self.pids()):
                raise Unavailable('GPU engine instances changed')
            engines = {}
            for engine, counter in self.counters:
                value = Value()
                # PDH_FMT_DOUBLE | PDH_FMT_NOCAP100. Reject invalid readings.
                call('PdhGetFormattedCounterValue', counter, 0x8200, None, C.byref(value))
                if value.status not in (0, 1) or not 0 <= value.number <= 100:
                    raise Unavailable('invalid counter value')
                engines[engine] = engines.get(engine, 0) + value.number
            busiest = max(engines.values())
            if busiest > 100:
                raise Unavailable('inconsistent engine total')
            return dict(busiest_engine_pct=round(busiest, 4), processes=len(self.owners),
                        engines=len(engines), seconds=round(seconds, 3))
        except Unavailable as error:
            return dict(busiest_engine_pct=None, reason=str(error))
        finally:
            self.close()


if __name__ == '__main__':
    print(json.dumps(available()))
