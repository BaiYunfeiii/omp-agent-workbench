"""Board directory, request identity and launch boundaries. Temporary state only."""
from pathlib import Path
from uuid import uuid4
import json
import os
import sys
import unittest
from gateway_e2e import GatewayE2E, request, record


def helper(mode, directory):
    if mode == "route":
        message = json.load(sys.stdin)
        record(directory, "board-router", {"cwd":str(Path.cwd()), "scope":message["scope"]})
        action = "clarify" if message["text"] == "Please clarify" else "dispatch"
        if message["text"] == "Implement and verify":
            action = "implement"
        print(json.dumps({"action": action, "reason":"Synthetic board task"}))
        return
    url = os.environ["OMP_WORKBENCH_URL"]
    ticket = os.environ["OMP_WORKBENCH_TICKET"]
    claim = os.environ["OMP_WORKBENCH_CLAIM"]
    assert "OMP_WORKBENCH_RUN" not in os.environ and "OMP_WORKBENCH_PROMPT" not in os.environ
    assert all(key not in os.environ for key in ("OMP_WORKBENCH_TOKEN","OMP_WORKBENCH_SOURCE_TOKEN"))
    ref = {"sessionId": str(uuid4()), "instanceId":str(uuid4()), "ticketId":ticket}
    payload = {**ref,"cwd":str(Path.cwd()),"sessionFile":str(directory / "synthetic.jsonl"),
               "imageInput": not (directory / "text-only").exists()}
    assert request(url, "/v2/session/bind", claim, payload).status == 401
    assert request(url, "/v2/board/claim", claim, {**payload, "cwd":str(directory)}).status == 409
    receipt = request(url, "/v2/board/claim", claim, payload)
    if receipt.status == 415:
        record(directory,"refused-images",{"status":receipt.status})
        return
    assert receipt.status == 200, receipt.body
    assert request(url, "/v2/board/claim", claim, payload).status == 401
    token = receipt.body["token"]
    assert token != claim
    assert "restricted" not in receipt.body
    record(directory, "board-profile", {"mode":mode, "args":sys.argv[4:]})
    assert request(url,"/v2/session/report",token,{**ref,"operation":"deliver","summary":"Checked."}).status == 204
    record(directory,"board-worker",{"cwd":str(Path.cwd()), "text":receipt.body["request"]})
    if receipt.body.get("images"):
        import base64,hashlib
        record(directory,"received-images",[hashlib.sha256(base64.b64decode(b["data"],validate=True)).hexdigest() for b in receipt.body["images"]])


class BoardTasks(GatewayE2E):
    def launch_config(self):
        config = super().launch_config()
        for key, action in (("router","route"),("worker","work")):
            config[key]=[sys.executable,str(Path(__file__).resolve()),"--fixture",action,str(self.directory)]
        config["boardWorker"]=config["worker"][:]
        config["boardInheritApproval"]=True
        return config

    def post(self, path, data=None, credential=None):
        return request(self.url, "/v2/board/"+path, credential or self.control, data)

    def options(self):
        return self.ok(self.post("settings"))

    def change(self, path, previous=None):
        current=previous or self.options()
        return self.post("settings", {"instance":current["instance"],"revision":current["revision"],"cwd":str(path)})

    def submission(self, cfg, path=None):
        return {"eventId":str(uuid4()),"instance":cfg["instance"],"revision":cfg["revision"],
                "config":cfg["config"], "cwd":str(path or cfg["cwd"]),"oneTime":path is not None,
                "text":"Check the sample\nStop before edits","session":None}

    def test_directory_retry_restart_and_override(self):
        self.start_gateway()
        settings=self.options()
        self.assertFalse(settings["dispatch"])
        self.assertIsNone(settings["cwd"])
        self.assertEqual(self.post("settings",credential=self.source).status,403)
        self.assertEqual(self.post("sessions",{},self.source).status,403)
        self.assertEqual(self.change("relative").status,422)
        self.assertEqual(self.change(self.project/"missing").status,422)
        a=self.ok(self.change(self.project))
        self.assertEqual(self.change(self.directory,settings).status,409)
        data=self.submission(a)
        self.assertEqual(self.post("submit",data,self.source).status,403)
        self.assertEqual(self.post("submit",{**data,"scope":"implement"}).status,422)
        self.assertEqual(self.post("submit",{**data,"text":" "}).status,422)
        self.assertEqual(self.post("submit",{**data,"cwd":str(self.directory)}).status,409)
        accepted=self.post("submit",data)
        self.assertEqual(accepted.status,202)
        self.assertEqual(accepted.body["state"],"paused")
        b=self.ok(self.change(self.directory))
        self.assertEqual(self.post("submit",self.submission(a)).status,409)
        self.assertEqual(self.post("submit",{**data,"cwd":b["cwd"]}).status,409)
        override=self.ok(self.post("submit",self.submission(b,self.project)))
        self.assertEqual(self.ticket(override["ticketId"])["workingDirectory"], str(self.project))
        self.kill_gateway()
        self.start_gateway()
        self.assertEqual(self.options(),b)
        replay=self.post("submit",data)
        self.assertEqual(replay.status,200)
        self.assertEqual(replay.body,accepted.body)
        self.assertEqual(self.ticket(accepted.body["ticketId"])["workingDirectory"],str(self.project))
        self.assertEqual(len(self.snapshot()),2)

    def test_board_only_inherits_approval_when_explicitly_configured(self):
        base = self.launch_config()
        board = [sys.executable, str(Path(__file__).resolve()), "--fixture", "native", str(self.directory)]
        base.pop("boardInheritApproval")
        for index, (options, mode, args) in enumerate([
            ({"boardWorker":board}, "native", ["--approval-mode", "always-ask"]),
            ({"boardWorker":board, "boardInheritApproval":True}, "native", []),
        ]):
            self.launch_config = lambda: {**base, **options}
            self.start_gateway(launch=True)
            ticket = self.ok(self.post("submit", self.submission(self.options())))["ticketId"]
            self.wait_for("board profile", lambda: self.ticket(ticket)["state"] == "delivered")
            self.assertEqual(self.observations("board-profile")[index],
                             {"mode":mode, "args":args})
            self.wait_for("worker exit", lambda: not self.ticket(ticket)["card"]["running"])
            self.assertEqual(self.ticket(ticket)["card"]["unknown"], 0)
            self.kill_gateway()

    def test_missing_board_worker_only_saves_until_owner_starts_with_new_configuration(self):
        normal = self.launch_config()
        old = {k:v for k,v in normal.items() if k not in ("boardWorker","boardInheritApproval")}
        self.launch_config = lambda: old
        self.start_gateway(launch=True)
        cfg=self.options()
        self.assertEqual(cfg["worker"][0],"missing")
        self.assertFalse(cfg["dispatch"])
        self.assertFalse(cfg["sessions"])
        self.assertIsNone(cfg["config"])
        self.assertEqual(self.post("sessions",{}).status,404)
        data=self.submission(cfg)
        receipt=self.ok(self.post("submit",data))
        ticket=receipt["ticketId"]
        self.assertEqual(receipt["state"],"paused")
        self.assertEqual(self.post("submit",data).body,receipt)
        gate="/v2/tickets/"+ticket+"/execution-gate"
        self.assertEqual(request(self.url,gate,self.control,{"paused":False,"revision":1}).status,409)
        self.assertFalse(self.observations("board-router"))
        self.assertFalse(self.observations("board-worker"))
        self.kill_gateway()
        self.launch_config = lambda: normal
        self.start_gateway(launch=True)
        self.assertTrue(self.ticket(ticket)["paused"])
        self.assertEqual(self.post("submit",data).body,receipt)
        self.assertEqual(self.post("submit",dict(data,eventId=str(uuid4()))).status,409)
        self.ok(request(self.url,gate,self.control,{"paused":False,"revision":1}))
        self.wait_for("explicit start",lambda:self.ticket(ticket)["state"]=="delivered")
        self.assertEqual(len(self.observations("board-worker")),1)

    def test_explicit_tools_visible_before_start(self):
        config=self.launch_config()
        for flag in (["--tools","read"], ["--no-tools"], ["--tools=read"]):
            custom=config["boardWorker"]+flag
            self.launch_config=lambda:{**config,"boardWorker":custom}
            self.start_gateway(launch=True)
            self.assertEqual(self.options()["worker"],["boardWorker",True,"inherit"])
            self.assertTrue(self.options()["dispatch"])
            self.assertFalse(self.observations("board-router"))
            self.kill_gateway()

    def test_approval_flag_requires_separate_board_worker(self):
        base = self.launch_config()
        base.pop("boardWorker")
        self.launch_config = lambda: {**base, "boardInheritApproval":True}
        self.spawn_gateway(launch=True)
        self.assertNotEqual(self.process.wait(timeout=5), 0)
        self.assertIn("boardInheritApproval requires boardWorker", self.read_log())

    def test_native_board_worker_does_not_replace_independent_verification(self):
        base = self.launch_config()
        self.launch_config = lambda: {**base, "boardWorker":base["worker"], "boardInheritApproval":True}
        self.start_gateway(launch=True)
        data = {**self.submission(self.options()), "text":"Implement and verify", "independentVerification":True}
        ticket = self.ok(self.post("submit",data))["ticketId"]
        self.wait_for("missing verifier", lambda: self.ticket(ticket)["state"] == "clarify")
        t = self.ticket(ticket)
        self.assertEqual(t["clarification"], "configuration")
        action = dict(ticketId=ticket, revision=t["revision"], eventId="no-override", action="discuss")
        self.assertEqual(self.post("review", action).status, 409)
        old = dict(self.submission(self.options()), clarify=dict(ticketId=ticket, ticketRevision=t["revision"]))
        self.assertEqual(self.post("submit", old).status, 409)
        self.assertEqual(self.ticket(ticket)["state"], "clarify")
        self.assertEqual(self.observations("board-worker"), [])

    def test_launch_exact_cwd_and_gate(self):
        sub=self.project/"nested space"
        sub.mkdir()
        self.start_gateway()
        data=self.submission(self.ok(self.change(sub)))
        receipt=self.ok(self.post("submit",data))
        ticket=receipt["ticketId"]
        self.ok(self.change(self.project))
        self.kill_gateway()
        self.start_gateway(launch=True)
        opts=self.options()
        self.assertTrue(opts["dispatch"])
        self.assertTrue(self.ticket(ticket)["paused"])
        self.assertEqual(self.change(self.directory).status,403)
        self.assertEqual(self.post("submit",self.submission(opts,self.directory)).status,403)
        self.assertEqual(self.post("submit",data).body,receipt)
        self.ok(request(self.url,"/v2/tickets/"+ticket+"/execution-gate",self.control,
                        {"paused":False,"revision":1}))
        self.wait_for("single claim and exact cwd",lambda:self.observations("board-worker"))
        self.assertEqual(self.observations("board-router"),[{"cwd":str(sub),"scope":"agent"}])
        self.assertEqual(self.observations("board-worker"),[{"cwd":str(sub),"text":data["text"]}])
        self.assertEqual(self.ticket(ticket)["state"],"delivered")
        self.assertEqual(self.options()["cwd"],str(self.project))

    def test_missing_directory_does_not_fall_back(self):
        sub=self.project/"removed"
        sub.mkdir()
        self.start_gateway()
        data=self.submission(self.ok(self.change(sub)))
        ticket=self.ok(self.post("submit",data))["ticketId"]
        self.kill_gateway()
        sub.rename(self.project/"moved")
        self.start_gateway(launch=True)
        self.assertEqual(request(self.url,"/v2/tickets/"+ticket+"/execution-gate",self.control,
                                 {"paused":False,"revision":1}).status,422)
        self.assertTrue(self.ticket(ticket)["paused"])
        self.assertEqual(self.observations("board-router"),[])

    def test_clarification_on_original_card_retains_receipts_and_cwd(self):
        self.start_gateway(launch=True)
        cfg=self.options()
        first={**self.submission(cfg), "text":"Please clarify"}
        original=self.ok(self.post("submit",first))
        ticket=original["ticketId"]
        self.wait_for("router clarification",lambda:self.ticket(ticket)["state"]=="clarify")
        t = self.ticket(ticket)
        self.assertEqual(t["clarification"], "extension")
        op = dict(ticketId=ticket, revision=t["revision"], eventId="old-extension", action="discuss")
        self.assertEqual(self.post("review", op).status, 409)
        self.assertEqual(self.observations("board-worker"), [])
        follow={**self.submission(cfg), "text":"Only check the local example",
                "clarify":{"ticketId":ticket,"ticketRevision":self.ticket(ticket)["revision"]}}
        self.assertEqual(self.post("submit",{**follow,"cwd":str(self.directory)}).status,403)
        second=self.ok(self.post("submit",follow))
        self.assertEqual(second["ticketId"],ticket)
        self.assertNotEqual(second["receiptId"],original["receiptId"])
        self.assertEqual(self.post("submit",first).body,original)
        self.assertEqual(self.post("submit",follow).body,second)
        worker=self.wait_for("clarified worker",lambda:self.observations("board-worker"))[0]
        self.assertIn(first["text"],worker["text"])
        self.assertIn(follow["text"],worker["text"])
        self.assertEqual(len(self.snapshot()),1)
        self.assertEqual(self.ticket(ticket)["text"],first["text"])


if __name__=="__main__":
    if sys.argv[1]=="--fixture":
        helper(sys.argv[2],Path(sys.argv[3]))
    else:
        BoardTasks.gateway=Path(sys.argv[1]).resolve(strict=True)
        cases=[BoardTasks(name) for name in BoardTasks.__dict__ if name.startswith("test_")]
        sys.exit(not unittest.TextTestRunner(verbosity=2).run(unittest.TestSuite(cases)).wasSuccessful())
