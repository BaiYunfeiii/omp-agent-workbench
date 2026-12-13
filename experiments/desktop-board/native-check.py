"""Run python -B experiments/desktop-board/native-check.py after the release build.

Append --small to check independent scrolling and Escape at 980 x 540 logical pixels.
Exercise the GPUI board on measure.py's isolated desktop. Posted client messages
and application title markers test click handling, not physical input or display
latency. Inspect the PNGs separately for layout and visible text.
"""
import argparse
import ctypes as C
from ctypes import wintypes as W
import json
import os
from pathlib import Path
import tempfile
from unittest.mock import patch

import measure as m


post = m.api(m.U, 'PostMessageW', W.BOOL, m.H, m.D, W.WPARAM, W.LPARAM)


def marker(step, ticket='-', session='-', preview='-', *, stale=False, playing=False,
           total=20, counts=(5, 5, 5), reading=None):
    # All counts reflect active filters. Waiting is a subset of in-progress work.
    mine, waiting, delivered = counts
    return (f'{step} {total} {ticket} {session} {preview} {int(stale)} {int(playing)} '
            f'{mine} {waiting} {delivered} {reading or session}')


def exercise(job, pid, hwnd, small=False):
    def title():
        owner = m.D()
        m.pid_for(hwnd, C.byref(owner))
        if owner.value != pid or not m.info(job, 1, m.Accounting).active:
            raise RuntimeError('Lost the GPUI test window')
        text = C.create_unicode_buffer(200)
        m.title_of(hwnd, text, len(text))
        return text.value

    initial = marker(0)
    m.wait_for(lambda: title() == 'OMPCHECK ' + initial, 'initial OMPCHECK title')
    geometry = m.fit(hwnd, 'gpui')
    if not geometry['matched']:
        raise RuntimeError(f'Unexpected GPUI client size: {geometry}')
    scale = geometry['dpi'] / 96
    current = geometry
    steps, images = [], {}

    def verify_target():
        if not title().startswith('OMPCHECK ') or m.size(hwnd) != current['client_px']:
            raise RuntimeError('Test window identity or size changed')

    def capture(name):
        verify_target()
        path = m.LAB / f'native-{name}.png'
        images[path.name] = m.screenshot(hwnd, path)
        print(path.name, images[path.name], flush=True)

    # Each action must produce a distinct state.
    def expect(action, state, point=None):
        if point:
            verify_target()
            x, y = (round(v * scale) for v in point)
            xy = (y << 16) | x
            # WM_MOUSEMOVE, WM_LBUTTONDOWN (MK_LBUTTON), WM_LBUTTONUP
            for message, buttons in [(0x200, 0), (0x201, 1), (0x202, 0)]:
                m.check(post(hwnd, message, buttons, xy))
        expected = 'OMPCHECK ' + state
        try:
            actual = m.wait_for(lambda: (value := title()) == expected and value, action, 5)
        except RuntimeError as error:
            raise RuntimeError(f'{action} {point}: expected {expected!r}, got {title()!r}') from error
        steps.append(dict(action=action, click_dip=point, title=actual))
        print(action, actual, flush=True)

    def escape(action, state):
        verify_target()
        # VK_ESCAPE down and up, repeat count 1, scan code 1.
        m.check(post(hwnd, 0x100, 0x1b, 0x00010001))
        m.check(post(hwnd, 0x101, 0x1b, 0xc0010001))
        expect(action, state)

    def scroll_to_bottom(x):
        verify_target()
        # WM_MOUSEWHEEL takes signed screen coordinates, unlike WM_MOUSEMOVE.
        p = W.POINT(round(x * scale), round(300 * scale))
        m.check(post(hwnd, 0x200, 0, (p.y << 16) | p.x))
        m.check(m.api(m.U, 'ClientToScreen', W.BOOL, m.H, m.P)(hwnd, C.byref(p)))
        xy = ((p.y & 0xffff) << 16) | (p.x & 0xffff)
        m.check(post(hwnd, 0x20a, ((-32 * 120) & 0xffff) << 16, xy))
        m.sleep(.3)

    try:
        m.sleep(.3)  # allow the resize to paint before the first capture
        expect('initial', initial)
        capture('initial')
        # Logical client coordinates in the 1366 x 768 fixture.
        next_button, play, reset = (1086, 28), (1198, 28), (1302, 28)
        scrim, t03, t01, id_tag = (150, 380), (130, 200), (130, 326), (76, 385)
        def parallel(pending='P1+P2', viewing='-', step=0):
            return marker(step, 'T03', pending, viewing, reading=viewing,
                          counts=(4 if pending == '-' else 5, 5, 5))
        p1, p2, p3, p4 = (1006, 316), (1006, 392), (1020, 506), (1020, 582)
        simulate = (920, 538)
        expect('parallel detail', parallel(), t03)
        capture('parallel')
        for key, point in [('P3', p3), ('P4', p4), ('P2', p2)]:
            expect('inspect ' + key, parallel(viewing=key), point)
            escape('return without answering ' + key, parallel())
        expect('enter P1', parallel(viewing='P1'), p1)
        capture('parallel-preview')
        expect('reply only to P1', parallel('P2'), simulate)
        capture('parallel-one')
        escape('return to board, P2 pending', initial)
        capture('parallel-card-one')
        expect('advance after partial reply', marker(1), next_button)
        expect('P2 remains through advance', parallel('P2', step=1), t03)
        expect('P2 is now first', parallel('P2','P2',1), p1)
        expect('second reply moves card into progress', parallel('-',step=1), simulate)
        capture('parallel-running')
        escape('four cards needing attention', marker(1,counts=(4,5,5)))
        expect('open T03 from progress', parallel('-',step=1), (610,200))
        escape('close T03 in progress', marker(1,counts=(4,5,5)))
        expect('reset both replies', initial, reset)
        expect('reopen parallel', parallel(), t03)
        expect('P2 first', parallel(viewing='P2'), p2)
        expect('P1 still needs a reply', parallel('P1'), simulate)
        expect('P1 second', parallel('P1','P1'), p1)
        expect('reverse order, no outstanding reply', parallel('-'), simulate)
        escape('reverse order back to board', marker(0,counts=(4,5,5)))
        capture('parallel-board-running')
        expect('reset before tag checks', initial, reset)
        enter, demo, fork = (1018, 281), (1024, 349), (431, 467)
        by_id = marker(0, total=3, counts=(1, 0, 1))
        orders = marker(0, total=1, counts=(1, 0, 0))
        details = marker(0, 'T01', 'A', total=1, counts=(1, 0, 0))
        preview = marker(0, 'T01', 'A', 'A', total=1, counts=(1, 0, 0))
        expect('ID-001', by_id, id_tag)
        expect('ID-001 + orders', orders, (128, 259))
        expect('open filtered T01', details, (130, 200))
        capture('before-transfer')
        expect('C prepared, A still owns Q2', marker(0, 'T01', 'A', total=1, counts=(1, 0, 0), reading='C'), (430, 529))
        expect('B trial is readable', marker(0, 'T01', 'A', total=1, counts=(1, 0, 0), reading='B'), fork)
        expect('preview filtered A from B', preview, enter)
        escape('Escape returns to filtered details', details)
        escape('Escape preserves both filters', orders)
        expect('clear', initial, (145, 110))
        expect('select ID-001 again', by_id, id_tag)
        escape('Escape clears filters', initial)
        expect('open a single session', marker(0, 'T02', 'R'), (130, 438))
        capture('single')
        expect('preview single R', marker(0, 'T02', 'R', 'R'), (929, 303))
        escape('single return to detail', marker(0, 'T02', 'R'))
        escape('single close', initial)
        expect('open T11 waiting on MR', marker(0, 'T11', 'W'), (600, 200))
        expect('close T11', initial, scrim)
        # Reveal the last card with the track, then reset the view back to the first row.
        expect('jump to end using middle scrollbar', initial, (892, 726))
        m.sleep(.15)
        expect('open last middle card', marker(0, 'T15', 'H'), (600, 660))
        escape('close last middle card', initial)
        expect('return to top', initial, reset)
        m.sleep(.15)
        expect('open T11 again after reset', marker(0, 'T11', 'W'), (600, 200))
        escape('return from T11', initial)
        expect('open T01 before handover', marker(0, 'T01', 'A'), t01)
        expect('read B before handover', marker(0, 'T01', 'A', reading='B'), fork)
        expect('handover in detail selects C', marker(1, 'T01', 'C'), demo)
        capture('handover')
        expect('review A after handover', marker(1, 'T01', 'C', reading='A'), (431, 405))
        expect('review fork after handover', marker(1, 'T01', 'C', reading='B'), fork)
        capture('fork')
        expect('preview still opens C from B', marker(1, 'T01', 'C', 'C'), enter)
        escape('return to current C', marker(1, 'T01', 'C'))
        expect('close T01 using button', marker(1), (1037, 161))
        expect('open T01 after transfer', marker(1, 'T01', 'C'), t01)
        expect('preview C', marker(1, 'T01', 'C', 'C'), enter)
        expect('back to details', marker(1, 'T01', 'C'), scrim)
        expect('close details', marker(1), scrim)
        expect('decision received', marker(2), next_button)
        escalated = (6, 4, 5)
        expect('MR needs coordination', marker(3, counts=escalated), next_button)
        capture('escalated')
        expect('open T11 on the left', marker(3, 'T11', 'W', counts=escalated), (130, 438))
        expect('close escalation', marker(3, counts=escalated), scrim)
        expect('coordination withdrawn', marker(4), next_button)
        expect('open T11 back in progress', marker(4, 'T11', 'W'), (600, 314))
        expect('close updated T11', marker(4), scrim)
        expect('MR merged, waiting on deployment', marker(5), next_button)
        expect('deployment verified, wait cleared', marker(6, counts=(5, 4, 5)), next_button)
        expect('verification uses D', marker(6, 'T01', 'D', counts=(5, 4, 5)), (600, 200))
        capture('testing')
        expect('read prior C', marker(6, 'T01', 'D', reading='C', counts=(5, 4, 5)), (431, 529))
        expect('current record is still D', marker(6, 'T01', 'D', 'D', counts=(5, 4, 5)), enter)
        escape('return to the current test record', marker(6, 'T01', 'D', counts=(5, 4, 5)))
        expect('review B from D', marker(6, 'T01', 'D', reading='B', counts=(5, 4, 5)), fork)
        expect('return to D', marker(6, 'T01', 'D', counts=(5, 4, 5)), (431, 591))
        escape('close T01 after verification starts', marker(6, counts=(5, 4, 5)))
        expect('reset', initial, reset)
        expect('play', marker(0, playing=True), play)
        expect('open T01 before transfer', marker(0, 'T01', 'A', playing=True), t01)
        expect('preview A', marker(0, 'T01', 'A', 'A', playing=True), enter)
        expect('A stale after transfer to C', marker(1, 'T01', 'C', 'A', stale=True, playing=True))
        capture('stale')
        if small:
            expect('dismiss stale preview', marker(1, 'T01', 'C', playing=True), scrim)
            expect('dismiss updated details', marker(1, playing=True), scrim)
            expect('reset before resizing', initial, reset)
            verify_target()
            with patch.multiple(m, WIDTH=980, HEIGHT=540):
                current = m.fit(hwnd, 'gpui')
            if not current['matched']:
                raise RuntimeError(f'Unexpected small client size: {current}')
            scale = current['dpi'] / 96
            m.sleep(.3)
            # At 980 x 540 even the five delivered cards require scrolling.
            middle_last = (460, 441)
            scroll_to_bottom(490)
            capture('small')
            expect('parallel at minimum size', parallel(), t03)
            capture('parallel-small')
            expect('P2 at minimum size', parallel(viewing='P2'), (813, 278))
            expect('small simulated reply', parallel('P1'), (727, 424))
            escape('close parallel at minimum size', initial)
            expect('open T01 at minimum size', marker(0, 'T01', 'A'), t01)
            expect('small handover', marker(1, 'T01', 'C'), (831, 235))
            capture('small-detail')
            expect('small fork', marker(1, 'T01', 'C', reading='B'), (238, 353))
            expect('small current C from B', marker(1, 'T01', 'C', 'C'), (825, 167))
            escape('small return to C', marker(1, 'T01', 'C'))
            escape('small close', marker(1))
            expect('reset after small detail', initial, (916, 28))
            scroll_to_bottom(490)
            expect('open T15 after middle scroll', marker(0, 'T15', 'H'), middle_last)
            expect('close T15', initial, (38, 270))
            expect('right column still starts at T16', marker(0, 'T16', 'J'), (780, 200))
            escape('Escape closes T16', initial)
            scroll_to_bottom(810)
            expect('open T20 after right scroll', marker(0, 'T20', 'E'), (780, 441))
            escape('Escape closes T20', initial)
            expect('middle column still ends at T15', marker(0, 'T15', 'H'), middle_last)
            escape('Escape closes T15', initial)
    except Exception:
        if title().startswith('OMPCHECK '):
            capture('failure')
        raise

    verify_target()
    m.check(post(hwnd, 0x10, 0, 0))  # WM_CLOSE
    m.wait_for(lambda: not m.info(job, 1, m.Accounting).active, 'normal window exit', 5)
    result = dict(geometry=geometry, steps=steps, screenshots=images, closed=True)
    if small:
        result['small_geometry'] = current
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--small', action='store_true', help='include the 980 x 540 scroll check')
    options = parser.parse_args()
    if C.sizeof(m.P) != 8 or not m.GPUI.is_file():
        raise SystemExit('Use 64-bit Python and build the release omp-board.exe first')
    m.check(m.api(m.U, 'SetProcessDpiAwarenessContext', W.BOOL, m.H)(-4))
    os.environ.update(OMP_BOARD_CHECK='1', OMP_BOARD_BENCH='0')
    with tempfile.TemporaryDirectory(dir=m.LAB, prefix='native-') as tmp, m.desktop() as (name, desk):
        with m.launch(name, [m.GPUI], Path(tmp), False) as (job, pid, _):
            hwnd = m.wait_for(lambda: m.first_window(desk, pid), 'GPUI window')
            result = exercise(job, pid, hwnd, options.small)
    out = m.LAB / ('native-check-small.json' if options.small else 'native-check.json')
    out.write_text(json.dumps(result, indent=2) + '\n', encoding='utf-8')
    print('Saved', out.name)


if __name__ == '__main__':
    main()
