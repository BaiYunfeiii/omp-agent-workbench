"""Local DPAPI fixtures and end-to-end checks. No desktop clipboard or user profile."""
from pathlib import Path
from uuid import uuid4
import ctypes as C
import hashlib
import json
import struct
import sys
import unittest
import zlib

from board_tasks_e2e import BoardTasks
from gateway_e2e import request


class Blob(C.Structure):
    _fields_ = [("size", C.c_uint32), ("data", C.c_void_p)]


def encrypt(data, entropy):
    inputs = [C.create_string_buffer(v) for v in (data, entropy)]
    a, b = [Blob(len(buf)-1, C.addressof(buf)) for buf in inputs]
    result = Blob()
    assert C.windll.crypt32.CryptProtectData(
        C.byref(a), None, C.byref(b), None, None, 1, C.byref(result)
    )
    try:
        return C.string_at(result.data, result.size)
    finally:
        C.windll.kernel32.LocalFree(C.c_void_p(result.data))


def picture(rgb):
    def chunk(name, payload):
        return struct.pack(">I", len(payload)) + name + payload + struct.pack(">I", zlib.crc32(name+payload))
    raw = (b"\0" + bytes(rgb)*96)*72
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB",96,72,8,2,0,0,0))
            + chunk(b"IDAT",zlib.compress(raw)) + chunk(b"IEND",b""))


def seed(root, instance):
    folder = root/"OMP-Agent-Workbench"/"images"/instance
    folder.mkdir(parents=True, exist_ok=True)
    result = {}
    for color in [(239,38,35), (0,117,217)]:
        identity = uuid4().hex
        raw = picture(color)
        data = encrypt(raw, f"OMP-Agent-Workbench/images/1/{instance}/{identity}".encode())
        assert raw not in data
        (folder/(identity+".bin")).write_bytes(data)
        result[identity] = hashlib.sha256(raw).hexdigest()
    return result


class Images(BoardTasks):
    def begin(self):
        self.start_gateway(launch=True)
        opts = self.options()
        fixture = seed(self.directory, opts["instance"])
        data = dict(self.submission(opts), images=list(fixture))
        return data, list(fixture.values())

    def test_replay_order_identity_and_finished_card(self):
        data, expected = self.begin()
        result = self.ok(self.post("submit",data))
        ticket = result["ticketId"]
        self.assertEqual(self.ok(self.post("submit",data)), result)
        self.assertEqual(self.post("submit",dict(data,images=list(reversed(data["images"])))).status,409)
        self.wait_for("first exit",lambda:self.ticket(ticket)["state"]=="delivered" and not self.ticket(ticket)["card"]["running"])
        self.assertEqual(self.observations("received-images"),[expected])
        self.assertNotIn(data["images"][0], json.dumps(self.snapshot()))
        def edit(action, **fields):
            return self.post("queue",dict(action=action,ticketId=ticket,revision=self.ticket(ticket)["revision"],**fields))
        self.ok(edit("finish"))
        self.ok(edit("continue",text="Different goal",images=data["images"][1:]))
        self.wait_for("second exit",lambda:len(self.observations("received-images"))==2 and not self.ticket(ticket)["card"]["running"])
        self.assertEqual(self.observations("received-images"),[expected,expected[1:]])
        self.ok(edit("finish"))
        self.ok(edit("continue",text="No picture this time"))
        self.wait_for("third exit",lambda:len(self.observations("board-worker"))==3 and not self.ticket(ticket)["card"]["running"])
        self.assertEqual(len(self.observations("received-images")),2)

    def test_queue_survives_restart_and_invalid_images_never_dispatch(self):
        data, expected = self.begin()
        for bad in (["../path"],["0"*32],data["images"]*3,[data["images"][0]]*2):
            self.assertEqual(self.post("submit",dict(data,images=bad)).status,415)
        self.assertEqual(self.snapshot(),[])
        t = self.ok(self.post("submit",dict(data,manual=True)))["ticketId"]
        self.kill_gateway()
        self.start_gateway(launch=True)
        self.ok(self.post("queue",dict(action="auto",ticketId=t,revision=self.ticket(t)["revision"])))
        self.wait_for("queued worker",lambda:self.observations("received-images") and not self.ticket(t)["card"]["running"])
        self.assertEqual(self.observations("received-images"),[expected])

    def test_unsupported_model_or_lost_file_is_an_error(self):
        data,_ = self.begin()
        for i in range(2):
            t = self.ok(self.post("submit",dict(data,eventId=str(uuid4()),manual=True)))["ticketId"]
            flag=self.directory/"text-only"
            if not i:
                flag.touch()
            else:
                flag.unlink()
                folder=self.directory/"OMP-Agent-Workbench"/"images"/data["instance"]
                (folder/(data["images"][0]+".bin")).write_bytes(b"invalid")
            self.ok(self.post("queue",dict(action="auto",ticketId=t,revision=self.ticket(t)["revision"])))
            self.wait_for("refused worker",lambda:self.ticket(t)["state"]=="review" and not self.ticket(t)["card"]["running"])
            d = self.ok(request(self.url,f"/v2/tickets/{t}/diagnostics",self.control))
            self.assertEqual(d["attempts"][0]["code"], ("image_input","image_file")[i])
            self.assertNotIn(data["images"][0],json.dumps(d))
        self.assertEqual(len(self.observations("refused-images")),2)
        self.assertEqual(self.observations("board-worker"),[])

    def test_lost_receipt_can_be_checked_even_after_an_image_disappears(self):
        data,_=self.begin()
        data["manual"]=True
        original=self.ok(self.post("submit",data))
        folder=self.directory/"OMP-Agent-Workbench"/"images"/data["instance"]
        (folder/(data["images"][0]+".bin")).unlink()
        self.assertEqual(self.ok(self.post("submit",data)),original)
        self.assertEqual(self.post("submit",dict(data,eventId=str(uuid4()))).status,415)
        self.assertEqual(len(self.snapshot()),1)


if __name__=="__main__":
    if sys.argv[1]=="--seed":
        print(json.dumps(list(seed(Path(sys.argv[2]),sys.argv[3]))))
    else:
        Images.gateway=Path(sys.argv[1]).resolve(strict=True)
        tests=[Images(t) for t in Images.__dict__ if t.startswith("test_")]
        sys.exit(not unittest.TextTestRunner(verbosity=2).run(unittest.TestSuite(tests)).wasSuccessful())
