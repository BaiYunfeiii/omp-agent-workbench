"""Reopen, enlarge, remove and send a real encrypted image draft on a private desktop."""
from pathlib import Path
from contextlib import contextmanager
from unittest.mock import patch
from ctypes import wintypes
import json
import os
import sys
import time
from PIL import Image
from images_e2e import Images, seed, encrypt
from board_window_smoke import board_env, desktop, click, close, capture, TEAL, filled_rows, CAPTURES


def thumbnail(path, color, dpi):
    with Image.open(path) as image:
        pixels = image.convert("RGB")
        found = [(x,y) for x in range(0,pixels.width,3) for y in range(0,pixels.height,3)
                 if pixels.getpixel((x,y))==color]
    if not found:
        return None
    return tuple((min(axis)+max(axis))*48/dpi for axis in zip(*found))+(len(found),)


def exercise(app):
    desktop.api(desktop.U, "SetProcessDpiAwarenessContext", wintypes.BOOL, desktop.H)(-4)
    t = Images()
    t.gateway = app/"omp-workbench-gateway.exe"
    t.setUp()
    try:
        t.start_gateway(launch=True)
        opts=t.options()
        instance=opts["instance"]
        pics=seed(t.directory,instance)
        folder=t.directory/"OMP-Agent-Workbench"/"drafts"
        folder.mkdir(exist_ok=True,parents=True)
        note="请对照图中的按钮位置"
        draft=dict(text=note,images=list(pics),cwd=str(t.project),manual=False,session=None,
                   revision=None,config=None,ended=False,in_doubt=False,pending=None)
        raw=json.dumps(dict(format=1,instance=instance,slots={"":dict(generation="1",draft=draft)})).encode()
        (folder/(instance+".bin")).write_bytes(encrypt(raw,f"OMP-Agent-Workbench/drafts/1/{instance}".encode()))
        env=board_env(t.url,t.control)
        env["LOCALAPPDATA"]=str(t.directory)
        CAPTURES.mkdir(exist_ok=True,parents=True)
        with patch.dict(os.environ,env,clear=True),desktop.desktop() as (name,desk):
            @contextmanager
            def window():
                with desktop.launch(name,[app/"omp-workbench-board.exe"],t.directory,False) as (job,pid,_):
                    hwnd=desktop.wait_for(lambda:desktop.first_window(desk,pid),"test board")
                    dpi=desktop.fit(hwnd,"gpui")["dpi"]
                    def press(x,y):
                        click(hwnd,x,y,dpi)
                        time.sleep(.84)
                    time.sleep(1.6)
                    press(287,28)
                    try:
                        yield hwnd,dpi,press
                    finally:
                        close(job,hwnd)
            red,blue=(239,38,35),(0,117,217)
            with window() as (hwnd,dpi,press):
                path=capture(hwnd,"images-restored")
                x,y,n=thumbnail(path,red,dpi)
                assert thumbnail(path,blue,dpi)
                press(x,y)
                path=capture(hwnd,"images-preview")
                assert thumbnail(path,red,dpi)[2]>n*4
                # The temporary enlarged preview must not overlap the form below.
                assert thumbnail(path,red,dpi)[2]<n*30
                press(x+38,thumbnail(path,blue,dpi)[1])
                path=capture(hwnd,"images-remove")
                assert not thumbnail(path,red,dpi)
                assert thumbnail(path,blue,dpi)
                assert not (folder.parent/"images"/instance/(next(iter(pics))+".bin")).exists()
            with window() as (hwnd,dpi,press):
                path=capture(hwnd,"images-reopened")
                assert not thumbnail(path,red,dpi)
                assert thumbnail(path,blue,dpi)
                press(935,filled_rows(path,935,dpi,TEAL)[-1])
                t.wait_for("only the remaining image delivered",lambda:t.observations("received-images"))
                assert t.observations("received-images")==[list(pics.values())[1:]]
                assert t.observations("board-worker")[0]["text"]==note
                print("PASS encrypted images restored, previewed, removed and delivered after restart")
    finally:
        t.doCleanups()


if __name__=="__main__":
    exercise(Path(sys.argv[1]).resolve(strict=True))
