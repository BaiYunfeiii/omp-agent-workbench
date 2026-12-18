"""One test-only native window and an unreachable synthetic journal."""
import os
from pathlib import Path
import sys
import time
from ctypes import wintypes
from unittest.mock import patch
from contextlib import closing
import sqlite3

from conversation_e2e import Conversation
from board_window_smoke import board_env,desktop,capture,click,close,POST,TEAL,filled_rows,CAPTURES
from gateway_e2e import request


def run(app,previous):
    desktop.api(desktop.U,"SetProcessDpiAwarenessContext",wintypes.BOOL,desktop.H)(-4)
    t=Conversation()
    t.gateway=app / "omp-workbench-gateway.exe"
    t.previous=previous
    t.setUp()
    try:
        tid,args,journal,_=t.legacy_card()
        journal.rename(t.project/"renamed.jsonl")
        with closing(sqlite3.connect(t.db_path)) as db:
            # The missing fixture intentionally lives under a synthetic location,
            # so screenshots contain no profile, actual session path or title.
            sample_dir="C:/Workbench-Demo/shop"
            sample_file="C:/Workbench-Demo/sessions/example-missing.jsonl"
            db.execute("UPDATE sessions SET cwd=?,file=? WHERE ticket_id=?",[sample_dir,sample_file,tid])
            db.execute("UPDATE board_targets SET cwd=?,request_text=? WHERE ticket_id=?",
                       [sample_dir,"导出订单时，区分退款中和已退款两种状态。",tid])
            db.execute("UPDATE tickets SET title='订单导出增加退款状态',text='订单导出增加退款状态' WHERE id=?",[tid])
            summary = ("已在订单导出中增加退款状态。退款中和已退款分开显示，空值保留原有格式。\n\n"
                       "已检查单笔退款、多次部分退款、整单退款和无退款四种情况。导出前后的行数与金额一致。\n\n"
                       "原有列名和顺序保持不变，新字段追加到最后。")
            db.execute("UPDATE activities SET summary=? WHERE ticket=?",[summary,tid])
            db.execute("INSERT INTO session_subjects VALUES(?,?,?)",[tid,args["sessionId"],"调整订单导出字段"])
            db.execute("INSERT INTO sessions(ticket_id,id,cwd,file,instance,seen) VALUES(?,'018e06ed-f434-4d1c-917f-ccbd8b925a68',?,NULL,'old-instance',-1)",[tid,sample_dir])
            db.execute("INSERT INTO session_subjects VALUES(?,?,?)",[tid,"018e06ed-f434-4d1c-917f-ccbd8b925a68","核对旧版格式"])
            db.commit()
        def history():
            return t.ok(request(t.url,"/v2/tickets/"+tid+"/diagnostics",t.control))["attempts"]
        env=board_env(t.url,t.control)
        env["LOCALAPPDATA"]=str(t.directory)
        CAPTURES.mkdir(exist_ok=True,parents=True)
        with patch.dict(os.environ,env,clear=True),desktop.desktop() as (name,desk):
            with desktop.launch(name,[app/"omp-workbench-board.exe"],t.directory,False) as (job,pid,_):
                hwnd=desktop.wait_for(lambda:desktop.first_window(desk,pid),"board")
                dpi=desktop.fit(hwnd,"gpui")["dpi"]
                def mark(name):
                    time.sleep(1.25)
                    return capture(hwnd,"b098-"+name)
                def press(x,y):
                    click(hwnd,x,y,dpi)
                try:
                    mark("before")
                    press(1110,175)
                    shot=mark("row")
                    ys=[y for y in filled_rows(shot,1298,dpi,TEAL) if 98<y<320]
                    assert ys, "no button on session row"
                    press(1298,ys[0])
                    result=t.wait_for("open rejection",lambda:history() and history()[0])
                    assert result["open"]["code"]=="journal_missing",result["open"]
                    mark("error")
                    press(364,488)
                    technical=mark("technical")
                    assert len(filled_rows(technical,870,dpi,TEAL))>0

                    assert t.ticket(tid)["revision"]==args["revision"]
                    assert not t.ticket(tid)["card"]["running"]
                finally:
                    close(job,hwnd)
    finally:
        t.doCleanups()


if __name__=="__main__":
    run(Path(sys.argv[1]).resolve(strict=True)/"app",Path(sys.argv[2]).resolve(strict=True))
