"""Exercise the native board on an isolated desktop with temporary local data."""
from pathlib import Path
import os
import sys
import time
from unittest.mock import patch
from backlog_e2e import Backlog
from board_window_smoke import board_env, desktop, capture, click, close, POST, point, CAPTURES


def show(test,board):
    test.start_gateway(launch=True)
    one=test.new("整理本周销售数据")
    two=test.new("补充优惠券叠加用例")
    three=test.new("核对上月结算差额")
    active=test.bind()
    pending=test.bind()
    test.ok(test.report(pending,"question",questionId="sample",nodeId="n",kind="discussion",summary="周报要包含周末的数据吗？"))
    finished=test.new("更新退货流程图")
    test.ok(test.edit(finished,"finish"))
    env=board_env(test.url,test.control)
    env["LOCALAPPDATA"]=str(test.directory)
    with patch.dict(os.environ,env,clear=True), desktop.desktop() as (name,desk):
        with desktop.launch(name,[board],test.directory,False) as (job,pid,_):
            hwnd=desktop.wait_for(lambda: desktop.first_window(desk,pid),"board")
            dpi=desktop.fit(hwnd,"gpui")["dpi"]
            def mark(name):
                time.sleep(1.55)
                capture(hwnd,"queue-"+name)
            def press(x,y):
                click(hwnd,x,y,dpi)
            def drag(x,y,dx,dy):
                def post(m,button,x,y):
                    desktop.check(POST(hwnd,m,button,point(x,y,dpi)))
                    time.sleep(0.045)
                post(0x200,0,x,y)
                post(0x201,1,x,y)
                for step in range(1,13):
                    post(0x200,1,x+(dx-x)*step/12,y+(dy-y)*step/12)
                post(0x202,0,dx,dy)
            try:
                mark("board")
                drag(56,389,128,190)
                mark("ordered")
                order=sorted(test.snapshot(),key=lambda t:t["queue"]["pos"])
                assert order[0]["id"]==three, [t["title"] for t in order]
                drag(725,174,126,189)
                mark("deferred")
                assert test.ticket(pending["ticketId"])["queue"]["mode"]=="waiting"
                drag(390,175,128,315)
                mark("return")
                assert test.ticket(active["ticketId"])["queue"]["mode"]=="normal"
                press(721,435)
                mark("manual")
                assert test.ticket(active["ticketId"])["queue"]["mode"]=="manual"
                press(214,32)
                mark("settings")
                assert test.options()["idleMinutes"]==10
                press(549,405)
                time.sleep(.3)
                desktop.check(POST(hwnd,0x102,ord("5"),1))
                time.sleep(.45)
                from board_window_smoke import filled_rows,TEAL
                buttons=filled_rows(capture(hwnd,"queue-before-save"),935,dpi,TEAL)
                assert buttons
                press(935,buttons[-1])
                mark("settings-applied")
                assert test.options()["idleMinutes"]==105, test.options()["idleMinutes"]
            finally:
                close(job,hwnd)


if __name__=="__main__":
    desktop.api(desktop.U, "SetProcessDpiAwarenessContext", desktop.W.BOOL, desktop.H)(-4)
    root=Path(sys.argv[1]).resolve(strict=True)/"app"
    CAPTURES.mkdir(parents=True,exist_ok=True)
    task=Backlog()
    task.gateway=root/"omp-workbench-gateway.exe"
    task.setUp()
    try:
        show(task,root/"omp-workbench-board.exe")
    finally:
        task.doCleanups()
