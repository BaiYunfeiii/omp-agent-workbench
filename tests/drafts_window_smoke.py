"""On an isolated desktop, check per-ticket recovery with the production DPAPI store."""
from contextlib import contextmanager
from pathlib import Path
from unittest.mock import patch
from ctypes import wintypes
import os
import sys
import time
from backlog_e2e import Backlog
from board_window_smoke import board_env,desktop,click,close,capture,POST,TEAL,filled_rows,CAPTURES

def exercise(app):
    desktop.api(desktop.U,"SetProcessDpiAwarenessContext",wintypes.BOOL,desktop.H)(-4)
    test=Backlog()
    test.gateway=app/"omp-workbench-gateway.exe"
    test.setUp()
    try:
        test.start_gateway(launch=True)
        (test.directory/"release").touch()
        first=test.new("请帮我整理本周的仓储报表，合并出入库记录")
        second=test.new("请帮我核对订单退款金额，先找出跨月退款")
        for ticket in (first,second):
            test.ok(test.edit(ticket,"finish"))
        env=board_env(test.url,test.control)
        env["LOCALAPPDATA"]=str(test.directory)
        path=test.directory/"OMP-Agent-Workbench"/"drafts"/(test.options()["instance"]+".bin")
        CAPTURES.mkdir(exist_ok=True,parents=True)
        with patch.dict(os.environ,env,clear=True),desktop.desktop() as (name,desk):
            @contextmanager
            def window():
                with desktop.launch(name,[app/"omp-workbench-board.exe"],test.directory,False) as (job,pid,_):
                    hwnd=desktop.wait_for(lambda:desktop.first_window(desk,pid),"draft window")
                    dpi=desktop.fit(hwnd,"gpui")["dpi"]
                    time.sleep(1.6)
                    def mark(label):
                        time.sleep(.5)
                        return capture(hwnd,"drafts-"+label)
                    def press(x,y):
                        click(hwnd,x,y,dpi)
                        time.sleep(.55)
                    def enter(value):
                        for c in value:desktop.check(POST(hwnd,0x102,ord(c),1))
                        time.sleep(.9)
                    def back():
                        for event in [0x100,0x101]:desktop.check(POST(hwnd,event,27,1))
                        time.sleep(.45)
                    def buttons(x,label):
                        return [y for y in filled_rows(mark(label),x,dpi,TEAL) if y>120]
                    try:
                        yield mark,press,enter,back,buttons
                    finally:
                        close(job,hwnd)
            a="草稿甲请补发票字段"
            b="草稿乙请核对单价"
            n="草稿丙只调研物流接口"
            with window() as (mark,press,enter,back,buttons):
                targets=buttons(1300,"home")
                assert len(targets)==2,targets
                press(1300,targets[0]);enter(a)
                mark("first")
                back()
                test.wait_for("protected file",lambda:path.exists())
                initial=path.read_bytes()
                press(1300,targets[1]);enter(b);back()
                assert path.read_bytes()!=initial
                press(287,28);enter(n)
                area=buttons(935,"new")[-1]
                press(457,area-42)
                mark("manual")
                # Close the window while still in the editor.
            assert len(test.snapshot())==2
            data=path.read_bytes()
            for value in [a,b,n,str(test.project)]:
                for encoding in ("utf-8","utf-16le"): assert value.encode(encoding) not in data
            assert not list(path.parent.glob("*.tmp"))
            assert not list((path.parent.parent/"pending").rglob("*.json"))
            with window() as (mark,press,enter,back,buttons):
                press(370,28);choices=buttons(900,"reopened")
                assert len(choices)==3,choices
                back()
                press(287,28)
                press(935,buttons(935,"restored-new")[-1])
                new=test.wait_for("original draft submitted",lambda:next((c for c in test.snapshot() if c["text"]==n),None))
                assert new["queue"]["mode"]=="manual",new["queue"]
                assert not test.observations("board-router")
                time.sleep(1.4)
                press(1285,34)
                for i in (0,1):
                    targets=buttons(1300,"resume-"+str(i))
                    assert targets,targets
                    press(1300,targets[0])
                    # A close/reopen must still yield the original body for this ticket.
                    press(824,buttons(824,"ticket-"+str(i))[-1])
                    expected=second if i==0 else first
                    test.wait_for("correct original card",lambda:test.ticket(expected)["instruction"]==(a if i==0 else b))
                    test.wait_for("run complete",lambda:test.ticket(expected)["state"]=="delivered" and not test.ticket(expected)["card"]["running"])
                    time.sleep(1.5)
                mark("after")
            assert len(test.snapshot())==3
            print("PASS private draft storage, 3 drafts survive process exit, manual start and correct original tickets")
    finally:
        test.doCleanups()

if __name__=="__main__":
    exercise(Path(sys.argv[1]).resolve(strict=True))
