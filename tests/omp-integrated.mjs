// Windows integration with the Rust Gateway, real OMP, and loopback-only synthetic model responses.
import assert from "node:assert/strict";
import { dlopen } from "bun:ffi";
import { existsSync, mkdirSync, renameSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { withTerminals } from "../experiments/terminal/fixture.mjs";

const repo = resolve(import.meta.dir, "..");
const packageArg = process.argv.find(arg => arg.startsWith("--package="));
const packageRoot = packageArg && resolve(packageArg.slice("--package=".length));
const unpacked = packageRoot && existsSync(join(packageRoot, "app", "omp-workbench-gateway.exe"))
  ? join(packageRoot, "app") : packageRoot;
const gatewayArg = process.argv.find(argument => argument.startsWith("--gateway="));
const binary = unpacked ? join(unpacked, "omp-workbench-gateway.exe") : gatewayArg
  ? resolve(repo, gatewayArg.slice("--gateway=".length))
  : join(repo, "gateway", "target", "debug", "omp-workbench-gateway.exe");
const boardArg = process.argv.find(argument => argument.startsWith("--board-fixture="));
const boardFixture = boardArg && resolve(boardArg.slice("--board-fixture=".length));
const restartManual = process.argv.includes("--restart-manual");
const boardApproval = process.argv.includes("--board-approval");
const sleepTest=process.argv.includes("--auto-sleep");
const finishRound=process.argv.includes("--finish-round")||process.argv.includes("--card-flow");
const externalChat = process.argv.includes("--external-chat");
const lifecycle = process.argv.includes("--session-lifecycle");
const sharedDirectory = process.argv.includes("--shared-directory");
const routerQuestion = process.argv.includes("--router-question");
const viewerTest = process.argv.includes("--viewer-test");
const manualViewer=process.argv.includes("--drive-window");
const guiProof=process.argv.includes("--drive-board");
const fixtureSignal=resolve(process.argv.find(a=>a.startsWith("--signals="))?.slice(10)??".");
function eventFile(name,data={}) {
  const out=join(fixtureSignal,name);
  writeFileSync(out+".tmp",JSON.stringify(data));
  renameSync(out+".tmp",out);
}
const cardDisplay=process.argv.includes("--card-summary");
const boardDelivery = process.argv.includes("--board-delivery");
const imageTask = process.argv.includes("--image-task");
const imageRequests = [];
const legacyTools = process.argv.includes('--board-legacy-tools');
const boardSubmit = legacyTools || boardDelivery || lifecycle || boardApproval || process.argv.includes("--board-submit");
const nativeBoard = boardSubmit && Boolean(unpacked);
assert.ok(!(lifecycle || boardApproval) || unpacked, "Use --package for the native board approval check");
const dispatchOwner = process.argv.includes("--dispatch-owner");
const decisionOwner = process.argv.includes("--decision-owner");
const nativeParallel = process.argv.includes("--native-parallel");
const nativeChild = nativeParallel || process.argv.includes("--native-child");
const verifyNative = nativeChild || process.argv.includes("--verify-native");
const restartOwned = process.argv.includes("--restart-owned");
assert.ok(!restartOwned || !(boardFixture || restartManual || dispatchOwner || decisionOwner || verifyNative || process.argv.includes("--manual-only")));
const extension = join(unpacked ?? repo, "omp", "workbench.ts");
const control = "fixture-control-token-2026-only";
const source = "fixture-ingress-token-2026-only";
const modelEvidence = [];
let sawParallel = false;
const form = "<form><label>Fixture scope<input name='scope' type='text'></label></form>";
const toolProbe = [
  ["read", { path: "sample.txt" }, "sample-evidence"],
  ["glob", { path: "*.txt" }, "sample.txt"],
  ["grep", { pattern: "sample-evidence", path: "sample.txt" }, "sample-evidence"],
  ["bash", { command: "echo board-shell-ok" }, "board-shell-ok"],
];
function callTool(name, args) {
  return completion({ tool_calls: [{ index: 0, id: "board-probe-" + name, type: "function",
    function: { name, arguments: JSON.stringify({ i: "Check the isolated test fixture", ...args }) } }] }, "tool_calls");
}
const nativeBasis = {
  integration: "wallet-native-feature-1", environment: "wallet-native-loopback",
  deployment: "wallet-native-service-1", assets: "wallet-native-assets-1",
  suite: "wallet-ac06-native-fixture", decisionRevision: 0,
};
let ownedMonitor;

function publishFixture(name, value) {
  const path = join(boardFixture, name);
  writeFileSync(path + ".tmp", JSON.stringify(value));
  renameSync(path + ".tmp", path);
}

function completion(delta, finish) {
  const chunk = (value, finish_reason = null) => `data: ${JSON.stringify({
    id: "fixture", model: "unused", object: "chat.completion.chunk", created: 1,
    choices: [{ index: 0, delta: value, finish_reason }],
  })}\n\n`;
  return new Response(chunk({ role: "assistant" }) + chunk(delta) + chunk({}, finish) + "data: [DONE]\n\n",
    { headers: { "content-type": "text/event-stream" } });
}

await withTerminals(import.meta.path, root => {
  const probe = join(root, "observe.ts");
  writeFileSync(probe, `
    import { dlopen } from "bun:ffi";
    import { writeFileSync } from "node:fs";
    export default function observe(pi) {
      pi.on("session_start", (_,ctx) => {
        const state = { ui: ctx.hasUI, tty: !!process.stdin.isTTY, id: ctx.sessionManager.getSessionId() };
        if (${Boolean(boardFixture)}) {
          const kernel = dlopen("kernel32.dll", { GetConsoleWindow: { args: [], returns: "ptr" } });
          const user = dlopen("user32.dll", { IsWindowVisible: { args: ["ptr"], returns: "i32" } });
          try {
            state.window = kernel.symbols.GetConsoleWindow();
            state.visible = Boolean(state.window && user.symbols.IsWindowVisible(state.window));
          } finally {
            user.close();
            kernel.close();
          }
          state.pid = process.pid;
        }
        if (${restartOwned} && process.env.OMP_WORKBENCH_RUN) {
          const descendant = Bun.spawn([process.execPath, "-e", "await Bun.sleep(20_000)"],
            { stdin: "ignore", stdout: "ignore", stderr: "ignore" });
          state.pid = process.pid;
          state.descendant = descendant.pid;
        }
        writeFileSync("ready", JSON.stringify(state));
      });
    }
  `);
  const server = Bun.serve({ hostname: "127.0.0.1", port: 0, async fetch(request) {
    if (new URL(request.url).pathname !== "/v1/chat/completions") return new Response(null, { status: 404 });
    const { messages, tools = [] } = await request.json();
    const context = JSON.stringify(messages);
    const last = messages.at(-1);
    const content = JSON.stringify(last?.content ?? "");
    const names = tools.map(t => t.function.name);
    if(externalChat && last.role==="user" && !names.includes("workbench_report")){
      for(const word of ["outsideone","outsidetwo"]){
        if(content.includes(word) && content.length<160){
          if(word==="outsidetwo")assert.ok(context.includes("response-outsideone"));
          return completion({content:"response-"+word},"stop");
        }
      }
    }
    if(lifecycle && guiProof && last.role==="user" && content.includes("resumetest") && names.includes("workbench_report")){
      modelEvidence.push({guiReply:true,history:context.includes("board-new-unique")});
      return completion({content:"Reply received in original conversation"},"stop");
    }
    if(lifecycle && process.argv.includes("--follow") && last.role==="user"){
      const follow=["firstanswer","myreview","morework"].find(t=>content.includes(t));
      if(follow && names.includes("workbench_report")){
        if(follow==="morework")assert.ok(context.includes("Result myreview"));
        if(routerQuestion && follow==="firstanswer"){
          assert.ok(context.includes("board-new-unique"), "missing original task in OMP");
          assert.ok(context.includes("Choose the report format"), "missing Router question in OMP");
          if (imageTask) {
            const images = messages.flatMap(m=>Array.isArray(m.content) ? m.content.filter(p=>p.type==="image_url") : []);
            assert.equal(images.length,2,"missing or duplicated images after Router question");
            console.log("PASS two images delivered with the first real answer to the Router question");
          }
        }
        if(externalChat && follow==="firstanswer"){
          assert.ok(context.includes("response-outsideone") && context.includes("response-outsidetwo"));
          console.log("PASS both outside responses visible in the next real turn");
        }
        modelEvidence.push({follow});
        await Bun.sleep(1700);
        return completion({content:"Result "+follow},"stop");
      }
    }
    if (lifecycle && last.role === "user" && content.includes("You are continuing a saved workbench discussion")) {
      modelEvidence.push({ reply:true, history:context.includes("board-new-unique"),
        fresh:content.includes("owner-reply-unique") && !content.split("Scoped ticket context")[0].includes("board-new-unique") });
      return callTool("ask", { html: form });
    }
    if (boardSubmit && content.includes("previous-owner-conversation") && !content.includes("You are the Worker")) {
      modelEvidence.push({original:true, names});
    }
    if (lifecycle && last.role === "tool" && last.tool_call_id === "board-probe-workbench_report") {
      modelEvidence.push({ idle:true });
      return completion({content:"Waiting for the owner to choose the report format."},"stop");
    }
    // A resumed OMP deduplicates a repeated synthetic tool call id.
    if (boardDelivery && last.role === "tool" && /^board-probe-workbench_report(?:_dup\d+)?$/.test(last.tool_call_id)) {
      return completion({content:"Synthetic result ready."},"stop");
    }
    if (nativeBoard && last.role === "tool" && last.tool_call_id?.startsWith("board-probe-")) {
      const index = toolProbe.findIndex(([name]) => last.tool_call_id === "board-probe-" + name);
      assert.ok(index >= 0, "Unexpected tool result " + last.tool_call_id);
      const [name, , expected] = toolProbe[index];
      modelEvidence.push({ result: name, matched: content.includes(expected) });
      const next = toolProbe[index+1];
      return next ? callTool(next[0], next[1]) : callTool("ask", { html: form });
    }
    if (nativeChild && last?.role === "tool" && content.includes("wallet-native-child")) {
      if (nativeParallel) await until(() => sawParallel, () => modelEvidence);
      return completion({ tool_calls: [{ index: 0, id: "fixture-yield", type: "function",
        function: { name: "workbench_child", arguments: JSON.stringify({ action: "yield", decisionRevision: 0 }) } }] }, "tool_calls");
    }
    if (context.includes("按照当前 OMP Harness")) {
      if(imageTask) assert.ok(!context.includes("data:image/") && !context.includes("image_url"));
      if (nativeBoard) assert.deepEqual(names, []);
      const research = context.includes("ROUTER-HARNESS-RESEARCH");
      const clarify = context.includes("ROUTER-HARNESS-CLARIFY");
      modelEvidence.push({
        router: true, research, clarify,
        ...(restartOwned && clarify ? { previousOwnedExited: ownedMonitor?.exited() } : {}),
      });
      return completion({ content: JSON.stringify({
        ...(cardDisplay ? {display:context.includes("display") ?
          {title:"检查订单导出失败",goal:"检查订单导出列缺失的原因。"}: {title:"not requested"}}:{}),
        action: routerQuestion ? "clarify" : verifyNative ? "implement" : research ? "research" : "clarify",
        reason: routerQuestion ? "Choose the report format" : research ? "synthetic harness permits private research" : "synthetic harness requires clarification",
      }) }, "stop");
    }
    if (last.role === "user" && JSON.stringify(last.content).includes("You are the Worker for a local workbench ticket")) {
      if(imageTask) imageRequests.push(Array.isArray(last.content) ?
        last.content.filter(p=>p.type==="image_url").map(p=>p.image_url.url) : []);
      modelEvidence.push({ worker: true, ...(boardSubmit ? {history:context.includes("previous-owner-conversation"), names,
        restricted:content.includes("Only research tools are authorized")} : {}) });
      assert.ok(!legacyTools, "missing boardWorker must never start a worker");
      if (boardDelivery) return callTool("workbench_report", {kind:"deliver",summary:"Synthetic result ready"});
      if (lifecycle) return callTool("workbench_report", { kind:"discussion",summary:"Choose the report format" });
      if (nativeBoard) {
        if (boardApproval) return callTool("write", {path:"must-not-write.txt", content:"fixture"});
        return callTool(toolProbe[0][0], toolProbe[0][1]);
      }
      let name = verifyNative ? "workbench_verify" : "ask";
      let args = verifyNative ? nativeBasis : { html: form };
      if (nativeChild && content.includes("Child objective:")) {
        if (nativeParallel) await until(() => sawParallel, () => modelEvidence);
        name = "workbench_child";
        args = { action: "result", summary: "子会话确认预付款与折扣占用分开核对。" };
      } else if (nativeChild && /completedChildCount\\?":0/.test(content)) {
        name = "workbench_child";
        args = { action: "delegate", requestId: "wallet-native-child", objective: "核对钱包两账户占用", decisionRevision: 0,
          ...(nativeParallel ? {projectId: "wallet-child"} : {}) };
      }
      return completion({ tool_calls: [{ index: 0, id: "fixture-worker-ask", type: "function",
        function: { name, arguments: JSON.stringify(args) } }] }, "tool_calls");
    }
    if (last.role === "user" && JSON.stringify(last.content).includes("fixture-native-answer")) {
      return completion({ tool_calls: [{ index: 0, id: "fixture-manual-ask", type: "function",
        function: { name: "ask", arguments: JSON.stringify({ html: form }) } }] }, "tool_calls");
    }
    if (last.role === "tool" && JSON.stringify(last.content).includes("scope-choice")) {
      modelEvidence.push({ nativeAnswer: true });
    }
    if (decisionOwner && last.role === "user" && JSON.stringify(last.content).includes("原话夹具")) {
      modelEvidence.push({ sourceMessage: true, hypothesis: JSON.stringify(last.content).includes("暂未决定") });
    }
    return completion({ content: "fixture private response" }, "stop");
  } });
  return {
    nativeDiscovery: nativeBoard, vision:imageTask, config: {autoResume:boardSubmit,
      ...(nativeBoard ? {tools:{approvalMode:boardApproval ? "always-ask" : "yolo"}} : {})},
    extension: probe, extraExtensions: [extension], origin: server.url.origin, ask: { timeout: 22 },
    dispose: () => server.stop(true),
  };
}, async ({ root, open }) => {
  const cwd = join(root, "project");
  const harness = join(cwd, "AGENTS.md");
  mkdirSync(cwd);
  writeFileSync(harness, "# Fixture Router Harness\nROUTER-HARNESS-RESEARCH\n");
  const cli = join(resolve(process.argv[2]), "@oh-my-pi", "pi-coding-agent", "dist", "cli.js");
  process.env.OMP_WORKBENCH_GATEWAY_EXE = binary;
  const activation = [binary, "activate"];
  if (boardFixture) {
    const observation = join(root, "observe-activation.ts");
    writeFileSync(observation, `
      import { appendFileSync } from "node:fs";
      const input = await Bun.stdin.text();
      const { ticketId, sessionId, questionId, version } = JSON.parse(input);
      const child = Bun.spawnSync([process.env.OMP_WORKBENCH_GATEWAY_EXE, "activate"],
        { stdin: Buffer.from(input), stdout: "pipe" });
      const { status, reason } = JSON.parse(child.stdout.toString());
      appendFileSync(${JSON.stringify(join(boardFixture, "activation.jsonl"))},
        JSON.stringify({ ticketId, sessionId, questionId, version, status, reason }) + "\\n");
      console.log(child.stdout.toString());
    `);
    activation.splice(0, 2, process.execPath, observation);
  }
  const launch = join(root, "launch.json");
  const verifier = join(root, "verify-native.mjs");
  const childCwd = join(root, "wallet-child");
  const developmentWorker = [process.execPath, "--preload", join(root, "offline.ts"), cli,
    "--model", "fixture/unused", "--tools", "workbench_child,workbench_verify", "--approval-mode", "yolo",
    "--no-lsp", "--extension", extension];
  if (nativeParallel) mkdirSync(childCwd);
  if (verifyNative) {
    writeFileSync(join(cwd, "installed-version.json"), JSON.stringify(nativeBasis));
    writeFileSync(verifier, `
      if (process.env.OMP_WORKBENCH_RUN || process.env.OMP_WORKBENCH_TOKEN) throw Error("unscoped verification credential");
      const { basis } = JSON.parse(await Bun.stdin.text());
      const { decisionRevision, ...observed } = await Bun.file("installed-version.json").json();
      if (basis.integration !== observed.integration) throw Error("unexpected integration");
      console.log(JSON.stringify({ before: observed, after: observed, cases: [
        { id: "AC-06", target: observed, verdict: "pass" }
      ] }));
    `);
  }
  if (unpacked) {
    assert.ok(!verifyNative && !boardFixture && !restartOwned);
    assert.equal(Bun.which("bun"), null, "remove standalone Bun from PATH for this test");
    const shim = process.argv.find(arg=>arg.startsWith("--omp="))?.slice(6) ?? join(resolve(process.argv[2]), ".bin", "omp.cmd");
    const setup = Bun.spawnSync([binary, "configure", launch, cwd, shim, "fixture/unused"]);
    assert.equal(setup.exitCode, 0, setup.stderr.toString());
    const generated = await Bun.file(launch).json();
    assert.deepEqual(generated.activation, [binary, "activate"]);
    assert.deepEqual(generated.boardWorker, [...generated.ompRouter, "--extension", extension]);
    assert.equal(generated.boardInheritApproval, true);
    assert.deepEqual(generated.worker, [...generated.ompRouter, "--tools", "ask,workbench_report", "--extension", extension]);
    assert.equal(Bun.spawnSync([binary, "configure", launch, cwd]).success, false);
    if (legacyTools) {
      delete generated.boardWorker;
      delete generated.boardInheritApproval;
      writeFileSync(launch, JSON.stringify(generated));
    }
  } else writeFileSync(launch, JSON.stringify({
    cwd, ompRouter: [process.execPath, cli, "--model", "fixture/unused"],
    ...(boardSubmit ? {boardWorker: [process.execPath, "--preload", join(root, "offline.ts"), cli, "--model", "fixture/unused",
      "--no-lsp", "--extension", extension], boardInheritApproval:true}:{}),
    worker: [process.execPath, "--preload", join(root, "offline.ts"), cli, "--model", "fixture/unused",
      "--tools", "ask,workbench_report", "--no-lsp",
      ...(restartOwned ? ["--extension", join(root, "observe.ts")] : []), "--extension", extension],
    ...(restartOwned ? { ownedConsoleJob: true } : {}),
    ...(verifyNative ? {
      developmentWorker, verifier: [process.execPath, verifier],
      ...(nativeParallel ? {projects: {
        "wallet-parent": { cwd, developmentWorker, verifier: [process.execPath, verifier], childProfiles: ["wallet-child"] },
        "wallet-child": { cwd: childCwd, developmentWorker },
      }} : {}),
    } : {}),
    activation,
  }));
  const previous = (routerQuestion || sharedDirectory) && process.argv.find(arg=>arg.startsWith("--previous-gateway="))?.slice("--previous-gateway=".length);
  const startGateway = (port = "0", exe = binary) => Bun.spawn([exe], { cwd, env: { ...process.env,
    OMP_WORKBENCH_TOKEN: control, OMP_WORKBENCH_SOURCE_TOKEN: source, OMP_WORKBENCH_PORT: port,
    OMP_WORKBENCH_LIMIT: nativeParallel || sharedDirectory ? "2" : "1", OMP_WORKBENCH_DB: join(root, "workbench.sqlite"), OMP_WORKBENCH_LAUNCH: launch,
    OMP_WORKBENCH_NOTIFICATIONS: "off",
  }, stdin: "ignore", stdout: "pipe", stderr: "inherit" });
  let gateway = startGateway("0", previous || binary);
  let receive, first, listener;
  try {
    const address = await gatewayAddress(gateway);
    receive = async (path, body, token = control) => {
      const result = await fetch(`${address}${path}`, { method: body === undefined ? "GET" : "POST",
        headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
        ...(body === undefined ? {} : { body: JSON.stringify(body) }), signal: AbortSignal.timeout(7000),
      });
      const value = await result.text();
      return { status: result.status, body: value ? JSON.parse(value) : undefined };
    };
    const snapshot = async () => (await receive("/v2/snapshot")).body;
    const env = { OMP_WORKBENCH_URL: address, OMP_WORKBENCH_TOKEN: control };
    if (boardSubmit) {
      const settings = (await receive("/v2/board/settings")).body;
      assert.equal(settings.cwd, cwd);
      const child = join(cwd, "session fixture");
      mkdirSync(child);
      if (nativeBoard) writeFileSync(join(child, "sample.txt"), "sample-evidence\n");
      const saved = await receive("/v2/board/settings", {
        instance: settings.instance, revision: settings.revision, cwd: child,
      });
      assert.equal(saved.status, 200);
      const input = { instance: settings.instance, revision: saved.body.revision, config: settings.config,
        text: cardDisplay ? "帮我检查一下，现在这个商城工作台的订单导出失败，查一下订单导出列缺失的原因。":"board-new-unique", oneTime:false, cwd:child, eventId:"new-on-board" };
      if (legacyTools) {
        assert.equal(settings.worker[0],"missing");
        assert.ok(!settings.dispatch && !settings.sessions && settings.config===null);
        const result=await receive("/v2/board/submit",input);
        assert.equal(result.status,202);
        assert.equal(result.body.state,"paused");
        assert.equal((await receive("/v2/board/sessions",{})).status,404);
        await Bun.sleep(900);
        const t=(await snapshot()).tickets.find(item=>item.id===result.body.ticketId);
        assert.ok(t.paused && t.sessions.length===0 && !modelEvidence.some(e=>e.worker || e.router));
        console.log("PASS missing boardWorker never starts legacy Worker, saves only");
        return;
      }
      if(imageTask){
        const result=Bun.spawnSync(["python.exe","-B",join(repo,"tests","images_e2e.py"),"--seed",root,settings.instance]);
        assert.equal(result.exitCode,0,result.stderr.toString());
        input.images=JSON.parse(result.stdout.toString());
      }
      if (boardDelivery) {
        first=(await receive("/v2/board/submit",input)).body.ticketId;
        const read=async()=> (await snapshot()).tickets.find(x=>x.id===first);
        const t=await until(async()=>{const t=await read();return t.state==="delivered" && t.card.running===0 && t},read,160);
        if(cardDisplay){
          assert.equal(t.displayTitle,"检查订单导出失败",JSON.stringify(t));
          assert.equal(t.displayGoal,"检查订单导出列缺失的原因。");
          assert.equal(t.text,input.text);
          assert.equal(modelEvidence.filter(e=>e.router).length,1);
          console.log("PASS native summary, original preserved and one routing call");
        }
        assert.equal(t.delivery.decision,null);
        if(imageTask){
          assert.equal(imageRequests.length,1);
          assert.equal(imageRequests[0].length,2,"both pictures must reach the provider");
          assert.ok(imageRequests[0].every(url=>url.startsWith("data:image/")));
          assert.notEqual(imageRequests[0][0],imageRequests[0][1]);
          console.log("PASS real OMP delivered two distinct images in the first Worker message, Router text only");
        }
        assert.equal(t.resourceClaims.length,0);
        assert.deepEqual(t.sessions[0].tools.tools,["read","glob","grep","bash"]);
        assert.equal(t.sessions[0].tools.source,"boardWorker");
        assert.ok(t.card.blocked);
        const action={ticketId:first,revision:t.revision,delivery:t.delivery.id,action:"accept",eventId:"approval-1"};
        const ok=await receive("/v2/board/review",action);
        assert.equal(ok.status,409);
        assert.equal((await read()).delivery.decision,null);
        assert.equal(t.delivery.kind,"release");
        console.log("PASS explicit queue release, four tools sampled, no verdict");
        if (process.argv.includes("--ticket-routing")) {
          const original = t.sessions[0];
          const submit = req => receive("/v2/board/submit",req);
          const next = {...input,route:{},eventId:"follow-up",text:input.text+" - test in another session"};
          delete next.images;
          const offer = (await submit(next)).body.recommendation;
          assert.equal(offer.ticketId,first);
          assert.equal(offer.completed,false);
          assert.equal(modelEvidence.filter(e=>e.worker).length,1);
          const confirm = {...next,route:{choice:{offerId:offer.offerId,join:true}}};
          const reply = await submit(confirm);
          assert.equal(reply.status,202);
          assert.equal(reply.body.ticketId,first);
          assert.deepEqual((await submit(confirm)).body,reply.body);
          const waitNext = d => until(async()=>{
            const c=await read();
            return c.state==="delivered" && c.delivery.id!==d && c.card.running===0 && c;
          },read,210);
          const second = await waitNext(t.delivery.id);
          if(imageTask) assert.deepEqual(imageRequests[1],[],"no stale pictures on the same ticket");
          assert.equal(second.sessions.length,2);
          assert.ok(second.sessions.every(s=>s.subject));
          assert.equal(second.delivery.decision,null);
          assert.equal(second.reopen,second.sessions[1].id);
          assert.equal((await snapshot()).tickets.length,1);
          const list = (await receive("/v2/board/sessions",{})).body.sessions;
          const session = list.find(s=>s.sessionId===original.id);
          assert.ok(session && !session.blocked,JSON.stringify(session));
          assert.equal(session.ticketId,first);
          const follow = await submit({...input,images:undefined,route:{},eventId:"target-a",text:"continue in the first session",session});
          assert.equal(follow.status,202,JSON.stringify(follow));
          assert.equal(follow.body.ticketId, first);
          const third = await waitNext(second.delivery.id);
          if(imageTask) assert.deepEqual(imageRequests[2],[],"no duplicated image in the new turn of a resumed session");
          assert.equal(third.sessions.length,2);
          assert.equal(third.reopen,original.id);
          assert.notEqual(third.sessions[0].instance,original.instance);
          const info=(await receive("/v2/tickets/"+first+"/inspection")).body;
          assert.deepEqual(info.history.map(d=>d.decision),[null,null,null]);
          assert.equal(info.rounds.length,3);
          assert.equal(modelEvidence.filter(e=>e.worker).length,3);
          assert.equal((await snapshot()).tickets.length,1);
          console.log("PASS one card, two OMP sessions, owner confirmed recommendation and resumed the selected first session");
        }
        first=undefined;return;
      }
      if (lifecycle) {
        const post = (op,body) => receive("/v2/board/"+op,body);
        const accepted = await post("submit",input);
        assert.equal(accepted.status,202);
        first=accepted.body.ticketId;
        const read = async () => (await snapshot()).tickets.find(t => t.id===first);
        if (routerQuestion) {
          let ask=await until(async()=>{const t=await read();return t.state==="clarify" && t},read);
          if(previous) {
            assert.equal(ask.clarification,undefined);
            gateway.kill();
            await gateway.exited;
            gateway=startGateway(new URL(address).port);
            assert.equal(await gatewayAddress(gateway),address);
            ask=await read();
            console.log("PASS prior Gateway ticket restored without launching a Worker");
          }
          assert.equal(ask.clarification,"question",JSON.stringify(ask));
          assert.equal(ask.card.running,0);
          assert.equal(ask.sessions.length,0);
          const op={ticketId:first,action:"discuss",revision:ask.revision,eventId:"open-1"};
          const gate=async paused=>receive("/v2/tickets/"+first+"/execution-gate",{paused,revision:(await read()).revision});
          assert.equal((await gate(true)).status,204);
          assert.equal((await post("review",{...op,revision:(await read()).revision})).status,409);
          assert.equal((await read()).sessions.length,0);
          assert.equal((await gate(false)).status,204);
          op.revision=(await read()).revision;
          assert.equal((await receive("/v2/board/review",op,source)).status,403);
          assert.equal((await post("review",{...op,revision:0})).status,409);
          if (process.argv.includes("--card-flow")) {
            eventFile("open.json",{address,control});
            await until(()=>existsSync(join(fixtureSignal,"open.clicked")),read,270);
          } else {
            const response=await post("review",op);
            assert.equal(response.status,200,JSON.stringify({response,t:await read()}));
          }
          await until(async()=> (await read()).sessions[0]?.terminal?.viewing,read);
          assert.equal((await post("review",op)).status,409);
          await Bun.sleep(1200);
          const bound=await read();
          assert.equal(bound.sessions[0].questions[0].summary,"Choose the report format");
          assert.equal(bound.sessions[0].terminal.canSave,false);
          assert.equal(bound.delivery,undefined);
          assert.equal(modelEvidence.filter(e=>e.worker || e.follow).length,0);
          // The synthetic credentials belong solely to this private fixture.
          const { Database }=await import("bun:sqlite");
          const fixtureDb=new Database(join(root,"workbench.sqlite"),{readonly:true});
          const {token}=fixtureDb.query("SELECT token FROM runs WHERE ticket_id=?1 AND role='worker' AND state='active'").get(first);
          fixtureDb.close();
          const session=bound.sessions[0], ref={ticketId:first,sessionId:session.id,instanceId:session.instance};
          const check=async (route,body)=>receive("/v2/session/"+route,{...ref,...body},token);
          for(const [route,payload] of [
            ["report",{operation:"deliver",summary:"premature"}],
            ["report",{operation:"resolve",questionId:session.questions[0].id,version:1,summary:"not an answer"}],
            ["children",{requestId:"premature",objective:"no",decisionRevision:0}],
            ["yield",{decisionRevision:0}],
            ["verification",{basis:nativeBasis}],
            ["turn",{node:"not-from-tui",question:session.questions[0].id,version:1,anchor:"stale"}],
          ]){
            const denial=await check(route,payload);
            assert.equal(denial.status,403,JSON.stringify({route,status:denial.status}));
          }
          assert.equal((await read()).sessions[0].questions.length,1);
          console.log("PASS displayed the question, no automatic task, ignored synthetic answers and blocked early delivery, delegation and verification");
        }
        const ready = async () => {
          const t = await read();
          if(routerQuestion) return t.sessions[0]?.questions.length===1 && t;
          return t.sessions.some(s=>s.terminal?.canSave) && modelEvidence.some(m=>m.idle) && t;
        };
        const old = await until(ready,read);
        const original=old.sessions[0];
        assert.equal(original.questions[0].kind,"discussion");
        assert.ok(original.waitingSince);
        const req={ticketId:first, sessionId:original.id, instanceId:original.terminal.instance, revision:old.revision};
        assert.equal((await post("terminal",{...req,instanceId:"stale"})).status,409);
        assert.equal((await receive("/v2/board/save-session",req,source)).status,403);
        await Bun.sleep(1200);
        if (sharedDirectory) {
          assert.equal((await post("save-session", req)).status, 200);
          const saved = await until(async () => { const t = await read(); return t.state === "parked" && t; }, read);
          if (previous) {
            assert.ok(saved.resourceClaims.some(c => c.namespace === "worktree" && !c.uncertain));
            gateway.kill();
            await gateway.exited;
            gateway = startGateway(address.split(":").at(-1));
            assert.equal(await gatewayAddress(gateway), address);
          }
          const paused = await read();
          assert.equal(paused.saved.id, saved.saved.id);
          assert.deepEqual(paused.resourceClaims, []);
          assert.equal(paused.reopen, original.id);
          const other = await post("submit", {...input, eventId:"parallel", text:"independent account check"});
          assert.equal(other.status, 202);
          const second = other.body.ticketId;
          assert.notEqual(second, first);
          const otherCard = async () => (await snapshot()).tickets.find(t => t.id === second);
          try {
            const ready = await until(async () => {
              const t = await otherCard();
              return t.sessions[0]?.terminal?.canSave && t;
            }, otherCard);
            assert.equal(ready.workingDirectory, paused.workingDirectory);
            assert.deepEqual(ready.resourceClaims, []);
            assert.notEqual(ready.sessions[0].id, original.id);
            const action = {...req, revision: paused.revision};
            const opened = await post("reopen", action);
            assert.equal(opened.status, 200, JSON.stringify(opened));
            assert.equal((await post("reopen", action)).status, 409);
            const current = await read();
            assert.equal(current.sessions[0].id, original.id);
            assert.equal(current.sessions[0].questions[0].id, original.questions[0].id);
            assert.equal((await otherCard()).sessions[0].instance, ready.sessions[0].instance);
            assert.equal((await snapshot()).executionLimit.occupied, 2);
            eventFile("step0.json", {text:""});
            await until(() => existsSync(join(fixtureSignal, "typed0")), read);
            await until(async () => !(await read()).card.running, read);
            assert.equal((await read()).saved.id, saved.saved.id);
            assert.equal((await otherCard()).card.running, 1);
            console.log("PASS saved session reopens beside a second OMP in the same directory, preserving both identities and rejecting duplicate open");
          } finally {
            await receive("/v2/tickets/" + second + "/stop", {});
            await receive("/v2/tickets/" + first + "/stop", {});
            await until(async () => (await snapshot()).executionLimit.occupied === 0, snapshot);
            first = undefined;
          }
          return;
        }
        if (sleepTest){
          const prefs=(await post("settings")).body;
          assert.equal(prefs.idleMinutes,10);
          assert.equal((await post("settings",{instance:prefs.instance,revision:prefs.revision,idleMinutes:1})).status,200);
        }
        if (process.argv.includes("--follow")) {
          const viaBoard=process.argv.includes("--card-flow");
          const card=async (name)=>{
            eventFile(name+".json",{address,control});
            await until(()=>existsSync(join(fixtureSignal,name+".clicked")),read,270);
          };
          let wake=0;
          const assertStep=async (fn,label)=>until(async()=>{const t=await read();return fn(t)&&t},async()=>({label,t:await read()}),115);
          // Only edit the fixture's private, closed JSONL. A sibling appends
          // the same two entry types and bytes, but points to an earlier node.
          const journal = () => {
            const folder=process.env.PI_CODING_AGENT_DIR;
            assert.ok(folder.startsWith(root));
            const paths=Array.from(new Bun.Glob("sessions/**/*"+original.id+".jsonl").scanSync({cwd:folder,absolute:true}));
            assert.equal(paths.length,1);
            return paths[0];
          };
          const outside = async () => {
            const file=journal();
            const before=Buffer.from(await Bun.file(file).arrayBuffer());
            const other=await open(join("project","session fixture"),original.id);
            assert.equal(other.initial.id,original.id);
            for(const word of ["outsideone","outsidetwo"]){
              other.write(word);
              await until(async()=> (await Bun.file(file).text()).includes("response-"+word),read);
              await Bun.sleep(550);
            }
            await other.close();
            const bytes=Buffer.from(await Bun.file(file).arrayBuffer());
            assert.ok(!bytes.subarray(0,256).equals(before.subarray(0,256)),"expected OMP to update its title");
            assert.ok(bytes.subarray(256,before.length).equals(before.subarray(256)));
            const suffix=bytes.subarray(before.length).toString().trim().split("\n").map(s=>JSON.parse(s));
            assert.equal(suffix.at(-1).data.kind,"normal");
            assert.equal(suffix.filter(r=>r.message?.role==="user").length,2);
          };
          const appendFixture = async (before, savedQuestion) => {
            const file=journal();
            const bytes=Buffer.from(await Bun.file(file).arrayBuffer());
            const rows=bytes.toString().split("\n").filter(s=>s.trim()).map(s=>JSON.parse(s));
            const leaf=rows.at(-1);
            const id=()=>crypto.randomUUID().slice(0,8);
            const timestamp=new Date().toISOString();
            const runtime={version:"19.2.1"};
            const extra={type:"custom",customType:"ui-test",data:"x",id:id(),parentId:leaf.id,timestamp,runtime};
            const exit={type:"custom",customType:"session_exit",data:{reason:"dispose",kind:"normal",recordedAt:timestamp},
              id:id(),parentId:extra.id,timestamp,runtime};
            const tail=e=>Buffer.from([e,exit].map(x=>JSON.stringify(x)+"\n").join(""));
            const refused=async (suffix,code)=>{
              const changed=Buffer.concat([bytes,suffix]);
              writeFileSync(file,changed);
              const reply=await post("reopen",{...req,revision:before.revision,instanceId:before.sessions[0].instance});
              assert.equal(reply.status,409);
              assert.equal(reply.body.diagnostic.open.code,code);
              assert.equal((await snapshot()).executionLimit.occupied,0);
              assert.equal((await read()).revision,before.revision);
              assert.deepEqual(Buffer.from(await Bun.file(file).arrayBuffer()),changed);
            };
            try {
              const sibling={...extra,parentId:leaf.parentId};
              assert.equal(tail(sibling).length,tail(extra).length);
              await refused(tail(sibling),"journal_branch");
              await refused(tail({...extra,activeLeafId:leaf.parentId}),"journal_branch");
              await refused(tail({...extra,activeLeafId:null}),"journal_branch");
              await refused(tail({type:"reset_boundary",id:extra.id,parentId:leaf.id,timestamp}),"journal_reset");
              await refused(tail(extra).subarray(0,-1),"journal_incomplete");
              await refused(Buffer.concat([Buffer.from('{"type":\n'),tail({...extra,data:"x".repeat(270*1024)})]),"journal_json");
              await refused(tail({...extra,customType:"tool_execution_start",data:{toolCallId:"pending"}}),"pending_tools");
              if(savedQuestion) {
                await refused(tail({...extra,customType:"omp-workbench-answer"}),"question_changed");
                await refused(tail({type:"message",id:extra.id,parentId:leaf.id,timestamp,message:{role:"user",content:"external reply"}}).subarray(0,-1),"journal_incomplete");
              }
            } finally {writeFileSync(file,bytes);}
            // Missing session_exit before the first assistant turn is valid
            // only for the original pristine saved Router question.
            const safe = savedQuestion && routerQuestion ? Buffer.from("\n") : tail(extra);
            writeFileSync(file,Buffer.concat([bytes,safe]));
            console.log("PASS blocked branch switch, corruption and pending tools; reopening with",safe.length,"appended bytes");
          };
          const reopen=async (before)=>{
            assert.equal(before.reopen,original.id,"missing original session "+JSON.stringify(before));
            const action={...req,revision:before.revision,instanceId:before.sessions[0].instance};
            assert.equal((await receive("/v2/board/reopen",action,source)).status,403);
            if(viaBoard)await card("reopen"+(++wake));
            else {
              if(finishRound && before.queue.finished && wake++===0){
                // An isolated unknown reservation counts until reconciled.
                const {Database}=await import("bun:sqlite");
                const db=new Database(join(root,"workbench.sqlite"));
                try {
                  db.exec("INSERT INTO tickets(id,title,text,tags,state) VALUES('held','hold','hold','[]','unknown'); INSERT INTO runs(token,ticket_id,role,state) VALUES('held','held','worker','unknown')");
                  const warning=await post("reopen",{...action,capacity:""});
                  assert.deepEqual([warning.body.occupied,warning.body.limit],[1,1]);
                  assert.ok(warning.body.capacity && !(await read()).card.running);
                  const receipt=await post("reopen",{...action,capacity:warning.body.capacity});
                  assert.equal(receipt.status,200,JSON.stringify(receipt));
                  const during=(await snapshot()).executionLimit;
                  assert.deepEqual([during.occupied,during.limit],[2,1]);
                  assert.equal((await post("reopen",{...action,capacity:warning.body.capacity})).status,409);
                  console.log("PASS explicit one-use exceed, unchanged limit, no duplicate");
                } finally {
                  db.exec("DELETE FROM runs WHERE token='held';DELETE FROM tickets WHERE id='held'");
                  db.close();
                }
              }else{
                const receipt=await post("reopen",action);
                assert.equal(receipt.status,200,JSON.stringify({receipt,t:await read()}));
              }
            }
            const active=await assertStep(t=>t.sessions[0].terminal?.viewing,"reopen");
            assert.equal((await post("reopen",action)).status,409);
            if(externalChat && before.saved){
              assert.equal(active.delivery.kind,"external_chat");
              assert.equal(active.sessions[0].questions.length,0);
              assert.ok(!active.saved);
              assert.equal(modelEvidence.filter(e=>e.follow).length,0);
            }else assert.equal(active.state,before.state);
            assert.equal(active.delivery?.decision??null,before.delivery?.decision??null);
            assert.equal(active.sessions.length,1);
            assert.equal(active.sessions[0].id,original.id);
            assert.notEqual(active.sessions[0].instance,action.instanceId);
            return active;
          };
          const step=async (n,text)=>{
            eventFile("step"+n+".json",{text});
            await until(()=>existsSync(join(fixtureSignal,"typed"+n)),read,260);
          };
          const closed=async()=>assertStep(t=>!t.card.running,"exit");
          const sent=async (n,text)=>{
            await step(n,text);
            const active=await assertStep(t=>t.state==="working"&&!t.sessions[0].questions.length&&!t.saved,"user turn");
            assert.equal(active.sessions[0].id,original.id);
            const t=await assertStep(t=>t.state==="delivered"&&t.delivery.summary==="Result "+text&&t.sessions[0].tools?.activity==="idle","fresh result");
            assert.equal(t.delivery.decision,null);
            assert.equal(t.sessions.length,1);
            assert.equal(t.card.running,1);
            assert.equal(t.sessions[0].terminal.viewing,true);
            console.log("PASS original conversation answered",text);
            return t;
          };
          if (routerQuestion && process.argv.includes("--exit-first")) {
            await step(0,"/exit");
            const parked=await closed();
            assert.equal(parked.state,"parked");
            assert.equal(parked.saved.sessionId,original.id);
            assert.equal(parked.sessions[0].questions[0].id,original.questions[0].id);
            assert.equal((await post("reply",{ticketId:first,checkpoint:parked.saved.id,eventId:"stale-answer",revision:parked.revision,answer:"skip"})).status,409);
            if(process.argv.includes("--finish-before-answer")){
              const finish=await post("queue",{ticketId:first,action:"finish",revision:parked.revision});
              assert.equal(finish.status,200);
              const done=await read();
              assert.ok(done.queue.finished);
              assert.equal(done.sessions[0].questions.length,0);
              const viewed=await reopen(done);
              assert.ok(viewed.queue.finished);
              assert.equal(viewed.sessions[0].questions.length,0);
              const again=await post("terminal",{...req,instanceId:viewed.sessions[0].instance,revision:viewed.revision});
              assert.equal(again.status,200,JSON.stringify(again));
              assert.equal((await snapshot()).executionLimit.occupied,1);
              console.log("PASS ended unanswered first question opens without restoring the old question or duplicating a process");
            }else{
              const wake=await post("reopen",{...req,revision:parked.revision});
              assert.equal(wake.status,200,JSON.stringify({wake,t:await read()}));
            }
            assert.equal((await read()).sessions[0].id,original.id);
            console.log("PASS normal exit before answering preserves the original session");
          }
          if(process.argv.includes("--park-open")) {
            if(routerQuestion && sleepTest){
              await step(6,"");
              await assertStep(t=>!t.sessions[0].terminal.viewing,"detach first question");
            }
            const start=Date.now();
            if(!sleepTest){
              const saved=await post("save-session",req);
              assert.equal(saved.status,200);
            }
            const initial=await until(async()=>{const t=await read();return t.state==="parked"&&t},read,sleepTest?880:115);
            if(sleepTest){
              assert.ok(Date.now()-start>=59000);
              assert.equal(initial.card.running,0);
              assert.equal(initial.sessions[0].questions[0].id,original.questions[0].id);
              console.log("PASS automatic sleep in",Math.round((Date.now()-start)/1000),"seconds");
            }
            if(externalChat)await outside();
            else await appendFixture(initial,true);
            await reopen(initial);
            await step(0,"");
            const again=await closed();
            if(externalChat){
              assert.equal(again.state,"delivered");
              assert.ok(!again.saved);
              assert.equal((await post("reply",{ticketId:first,checkpoint:initial.saved.id,eventId:"expired",
                revision:again.revision,answer:"do not send"})).status,409);
              console.log("PASS title change, old question expired on attach and stale answer refused");
            }else {
              assert.equal(again.state,"parked",JSON.stringify(again));
              assert.equal(again.saved.id,initial.saved.id);
            }
            assert.deepEqual(again.resourceClaims, []);
            assert.equal(again.card.canReconcile, false);
            await reopen(again);
            console.log("PASS saved, viewed without sending, released and re-opened");
          }else if (!routerQuestion) {
            const q=original.questions[0];
            if(viaBoard){
              await card("open");
              await assertStep(t=>t.sessions[0].terminal?.viewing,"terminal");
            }else{
              const opened=await receive("/v2/questions/"+q.id+"/open",{sessionId:original.id,version:q.version});
              assert.equal(opened.body.status,"attached", JSON.stringify(opened));
            }
          }
          await sent(1,"firstanswer");
          const second=await sent(2,"myreview");
          if(viaBoard)await card("complete");
          else {
            const response=await post("queue",{action:"finish",ticketId:first,revision:second.revision});
            assert.equal(response.status,200,JSON.stringify({response,t:await read()}));
          }
          await closed();
          await assertStep(t=>t.queue.finished,"owner ended");
          const done=await read();
          await appendFixture(done,false);
          assert.equal((await read()).delivery.decision,null);
          await reopen(done);
          await step(3,"");
          const same=await closed();
          assert.equal(same.delivery.id,done.delivery.id);
          assert.equal(same.delivery.decision,null);
          assert.equal(modelEvidence.filter(m=>m.follow).length,2);
          console.log("PASS finished, viewed, same activity, no new model call");
          await reopen(same);
          await sent(4,"morework");
          await step(5,"");
          const last=await closed();
          assert.notEqual(last.delivery.id,done.delivery.id);
          assert.equal(last.delivery.decision,null);
          const audit=(await receive("/v2/tickets/"+first+"/inspection")).body;
          assert.deepEqual(audit.history.map(d=>d.decision),Array(externalChat?4:3).fill(null));
          if(externalChat)assert.equal(audit.history.at(-1).kind,"external_chat");
          assert.equal(last.queue.finished,null);
          assert.equal(modelEvidence.filter(m=>m.router).length,1);
          assert.equal(modelEvidence.filter(m=>m.worker).length,routerQuestion?0:1);
          assert.deepEqual(modelEvidence.filter(m=>m.follow).map(m=>m.follow),["firstanswer","myreview","morework"]);
          assert.equal((await snapshot()).tickets.length,1);
          console.log("PASS continued ended card, original context, one task and no duplicate");
          return;
        }
        if(viewerTest){
          const opened=await post("terminal",req);
          assert.equal(opened.status,200,JSON.stringify(opened));
          assert.equal(opened.body.opened,true);
          assert.equal((await post("terminal",req)).body.opened,false);
          assert.equal((await post("save-session",req)).status,409);
          const q=original.questions[0];
          const active=await receive("/v2/questions/"+q.id+"/open",{sessionId:original.id,version:q.version});
          assert.equal(active.body.status,"attached",JSON.stringify(active));
          console.log("PASS single viewer, verified question and no parking while attached");
          if (manualViewer) {
            eventFile("first.json",{id:original.id});
            await until(()=>existsSync(join(fixtureSignal,"detached")),read,360);
            await until(async()=>!(await read()).sessions[0].terminal?.viewing,read);
            assert.equal((await read()).sessions[0].terminal.instance,req.instanceId);
            assert.equal((await snapshot()).executionLimit.occupied,1);
            assert.equal((await post("save-session",req)).status,409,"must not park unsent draft");
            const second=await read();
            assert.equal((await post("terminal",{...req,revision:second.revision})).body.opened,true);
            eventFile("second.json");
            await until(()=>existsSync(join(fixtureSignal,"checked")),read,300);
            assert.equal((await read()).sessions[0].terminal.instance,req.instanceId);
          }
          return;
        }
        if(guiProof) eventFile("ready.json",{address,control,question:original.questions[0].summary});
        else {
          const saved=await post("save-session",req);
          assert.equal(saved.status,200,JSON.stringify({saved,t:await read()}));
        }
        const parked=await until(async()=>{const t=await read();return t.state==="parked" && t;},read,guiProof?480:200);
        assert.equal(parked.sessions[0].active,false);
        assert.equal(parked.sessions[0].terminal,undefined);
        assert.equal((await receive("/v2/tickets/"+first+"/visibility",{
            action:"archive",revision:parked.revision,eventId:"cannot-hide-saved"})).status,409);
        if (process.argv.includes("--stop-saved")) {
          assert.equal((await receive("/v2/tickets/"+first+"/stop",{})).status,200);
          const stopped=await read();
          assert.equal(stopped.state,"stopped");
          assert.equal(stopped.saved,undefined);
          assert.equal(stopped.card.canReconcile, false);
          assert.deepEqual(stopped.resourceClaims, []);
          assert.equal((await post("reply",{ticketId:first,checkpoint:parked.saved.id,revision:parked.revision,
            eventId:"after-stop",answer:"do not start"})).status,409);
          console.log("PASS stopping a parked session leaves no directory claim and forbids a late reply");
          return;
        }
        assert.equal(parked.sessions[0].questions.length,1);
        assert.equal((await snapshot()).executionLimit.occupied,0);
        assert.deepEqual(parked.resourceClaims, []);
        console.log("PASS saved discussion and released slot");
        if (guiProof) {
          eventFile("parked.json");
          const opened=await until(async()=>{const t=await read();return t.sessions[0].terminal?.viewing&&t;},read,260);
          assert.equal(opened.state,"parked");
          assert.equal(opened.sessions[0].id,original.id);
          assert.equal(opened.sessions[0].questions.length,1);
          eventFile("viewer.json");
          const received=await until(async()=>{const t=await read();return t.state==="delivered"&&t},read,260);
          assert.equal(received.sessions[0].id,original.id);
          assert.equal(received.sessions[0].questions.length,0);
          assert.equal(received.saved,undefined);
          assert.equal(received.delivery.decision,null);
          assert.equal(modelEvidence.filter(e=>e.guiReply && e.history).length,1);
          eventFile("answered.json");
          await until(()=>existsSync(join(fixtureSignal,"checked")),read,300);
          await until(async()=>!(await read()).card.running,read,120);
          first=undefined;
          return;
        } else {
          const port=address.split(":").at(-1);
          gateway.kill();await gateway.exited;
          gateway=startGateway(port);
          assert.equal(await gatewayAddress(gateway),address);
        }
        const after=await read();
        assert.equal(after.saved.id,parked.saved.id);
        const answer={ticketId:first,checkpoint:after.saved.id,revision:after.revision,
          eventId:"reply-1",answer:"owner-reply-unique"};
        assert.equal((await post("reply",{...answer,revision:1})).status,409);
        {
          const folder = process.env.PI_CODING_AGENT_DIR;
          assert.ok(folder.startsWith(root));
          const journal=Array.from(new Bun.Glob("sessions/**/*"+original.id+".jsonl").scanSync({cwd:folder, absolute:true}));
          assert.equal(journal.length,1);
          const prior=await Bun.file(journal[0]).arrayBuffer();
          try {
            writeFileSync(journal[0],Buffer.concat([Buffer.from(prior),Buffer.from("\n")]));
            assert.equal((await post("reply",answer)).status,409);
            assert.equal((await read()).state,"parked");
            assert.equal((await snapshot()).executionLimit.occupied,0);
          } finally { writeFileSync(journal[0],Buffer.from(prior)); }
          assert.equal((await post("reply",answer)).status,200);
          assert.equal((await post("reply",answer)).status,200);
          assert.equal((await post("reply",{...answer,answer:"conflicting answer"})).status,409);
        }
        const live=await until(async()=>{const t=await read();return t.sessions.some(s=>s.active && s.questions.some(q=>q.kind==="ask")) && t},read,guiProof?480:200);
        assert.equal(live.sessions.length,1);
        const resumed=live.sessions[0];
        assert.equal(resumed.id,original.id);
        assert.notEqual(resumed.terminal.instance,original.terminal.instance);
        assert.ok(!resumed.terminal.canSave);
        assert.equal(live.saved,undefined);
        assert.ok(modelEvidence.find(m=>m.reply&&m.history&&m.fresh),JSON.stringify(modelEvidence));
        assert.equal(modelEvidence.filter(m=>m.reply).length,1);
        assert.equal(modelEvidence.filter(m=>m.router).length,1);
        assert.equal((await post("save-session",{...req,revision:live.revision,instanceId:resumed.terminal.instance})).status,409);
        assert.equal((await post("terminal",req)).status,409);
        console.log("PASS same session and history, answer once, stale requests and pending ask rejected");
        return;
      }
      const tui = await open(join("project","session fixture"), undefined, env);
      tui.write("/workbench new previous-owner-conversation");
      const original = await until(async () => (await snapshot()).tickets.find(t =>
        t.sessions.some(s => s.id === tui.initial.id)), () => tui.tail().slice(-500));
      await until(() => modelEvidence.some(e=>e.original), ()=>modelEvidence);
      await Bun.sleep(700);
      const list = async () => {
        const answer=await receive("/v2/board/sessions",{});
        assert.equal(answer.status,200,JSON.stringify(answer));
        return answer.body.sessions.find(s=>s.sessionId===tui.initial.id);
      };
      assert.ok((await list())?.blocked);
      await tui.close();
      const session=await list();
      assert.ok(session && !session.blocked,JSON.stringify(session));
      assert.equal(session.cwd,child);
      assert.equal(session.ticketId,original.id);
      const run = async (data, resume) => {
        const accepted=await receive("/v2/board/submit",data);
        assert.equal(accepted.status,202,JSON.stringify(accepted));
        first=accepted.body.ticketId;
        const replay=await receive("/v2/board/submit",data);
        assert.deepEqual(replay.body,accepted.body);
        assert.equal(replay.status,200);
        assert.equal(resume, first===original.id);
        const card=await until(async () => (await snapshot()).tickets.find(t=>t.id===first &&
          t.sessions.some(s=>s.managed && s.questions.length)),snapshot);
        assert.equal(card.workingDirectory,child);
        assert.equal(card.sessions.length,1);
        assert.equal(card.sessions[0].cwd,child);
        assert.equal(card.sessions[0].id===session.sessionId,resume);
        const worker = modelEvidence.filter(e=>e.worker).at(-1);
        assert.equal(worker.history,resume);
        if (nativeBoard) {
          const observed=card.sessions[0].tools;
          assert.equal(observed.source,"boardWorker");
          assert.equal(observed.limited,false);
          assert.deepEqual(observed.tools,toolProbe.map(([name])=>name).filter(name=>worker.names.includes(name)));
        }
        if (nativeBoard) {
          assert.equal(worker.restricted, false);
          const manual = modelEvidence.find(e => e.original).names;
          for (const [name] of toolProbe) assert.ok(manual.includes(name), name);
          for (const name of [...manual, "workbench_report", "workbench_child"]) {
            assert.ok(worker.names.includes(name), "Missing on first worker turn: " + name);
          }
          assert.equal(card.sessions[0].questions[0].kind, boardApproval ? "approval" : "ask");
          if (!boardApproval) assert.deepEqual(modelEvidence.filter(e=>e.result),
            Array(resume ? 2 : 1).fill(toolProbe).flat().map(([name]) => ({result:name, matched:true})));
        }
        await receive("/v2/tickets/"+first+"/stop",{});
        await until(async () => (await snapshot()).executionLimit.occupied===0,snapshot);
        if (nativeBoard) {
          const stopped = (await snapshot()).tickets.find(t=>t.id===first);
          assert.deepEqual(stopped.resourceClaims, []);
          assert.equal(stopped.card.canReconcile, false);
          assert.equal(await Bun.file(join(child, "sample.txt")).text(), "sample-evidence\n");
          assert.ok(!existsSync(join(child,"must-not-write.txt")));
        }
        first=undefined;
      };
      await run(input,false);
      await run({...input,eventId:"resume-on-board",text:"board-resume-unique",session},true);
      assert.equal(modelEvidence.filter(e=>e.worker).length,2);
      assert.equal(modelEvidence.filter(e=>e.router).length,2);
      if (nativeBoard) console.log("PASS native tools in new and resumed OMP sessions,",
        boardApproval ? "local approval blocked write" : "local auto-approval, read/glob/grep/bash results");
      console.log("PASS board autoResume isolation, ACP/lease, directory, same-card resume and retry");
      return;
    }
    if (verifyNative) {
      const accepted = await receive("/v2/owner/inbox", {
        eventId: "wallet-native-handoff", kind: "request", text: "实现并验证电子钱包 AC-06", scope: "implement",
        ...(nativeParallel ? {projectId: "wallet-parent"} : {}),
      });
      assert.equal(accepted.status, 202);
      first = accepted.body.ticketId;
      if (nativeParallel) {
        const concurrent = await until(async () => (await snapshot()).tickets.find(item =>
          item.id === first && item.sessions.filter(session => session.active && session.managed).length === 2), snapshot);
        assert.equal(new Set(concurrent.sessions.map(session => session.cwd)).size, 2);
        sawParallel = true;
      }
      const delivered = await until(async () => (await snapshot()).tickets.find(item =>
        item.id === first && item.verification?.assessment?.status === "verified" && item.state === "delivered"), snapshot, 260);
      assert.equal(delivered.sessions.length, nativeChild ? 3 : 1);
      assert.ok(delivered.sessions.every(session => session.managed && !session.active));
      if (nativeChild) {
        assert.equal(delivered.children.length, 1);
        assert.equal(delivered.children[0].state, "completed");
        assert.match(delivered.children[0].result, /子会话确认/);
        assert.deepEqual(delivered.resourceClaims, []);
        console.log(nativeParallel ? "PASS two real native OMP sessions execute distinct directories on one ticket"
          : "PASS native OMP child serializes same-worktree work, preserves the same card, and hands back at limit one");
      }
      assert.ok(modelEvidence.some(item => item.worker));
      console.log("PASS native OMP hands off to an independent verifier and releases the implementation slot");
      return;
    }
    if (dispatchOwner || decisionOwner) {
      const tui = await open("project", undefined, env);
      assert.deepEqual((await snapshot()).tickets, []);
      const text = "电子钱包：核对双账户余额占用和资金单幂等";
      tui.write(`/workbench dispatch hold implement ${text}`);
      const held = await until(async () => (await snapshot()).tickets.find(ticket => ticket.text === text),
        () => tui.tail().slice(-2400));
      assert.equal(held.scope, "implement");
      assert.equal(held.paused, true);
      assert.deepEqual(held.sessions, []);
      await Bun.sleep(500);
      assert.deepEqual(modelEvidence, []);
      if (decisionOwner) {
        tui.write(`/workbench link ${held.id}`);
        await until(async () => (await snapshot()).tickets.find(ticket =>
          ticket.id === held.id && ticket.sessions.some(session => session.id === tui.initial.id)), snapshot);
        const original = "原话夹具。" + "核对已登记的电子钱包原始需求。".repeat(14) +
          "明确决定：处于冻结状态仍可入金，原有余额占用保持。" + "继续保留核对上下文。".repeat(14);
        tui.write(original);
        await until(() => modelEvidence.some(item => item.sourceMessage), () => tui.tail().slice(-1600));
        tui.write("/workbench decide wallet-freeze");
        const tagged = await until(async () => (await snapshot()).tickets.find(ticket =>
          ticket.id === held.id && ticket.decisionRevision === 1), snapshot);
        assert.deepEqual(tagged.decisions.map(item => [item.subject, item.quote, item.sessionId]), [
          ["wallet-freeze", original, tui.initial.id],
        ]);
        assert.ok(tagged.decisions[0].nodeId && tagged.paused);
        tui.write("原话夹具。只讨论另一条路径：是否试验将入金也冻结，暂未决定。");
        await until(() => modelEvidence.some(item => item.hypothesis),
          () => tui.tail().slice(-1600));
        const unchanged = (await snapshot()).tickets.find(ticket => ticket.id === held.id);
        assert.deepEqual(unchanged.decisions, tagged.decisions);
        assert.ok(unchanged.paused);
        console.log("PASS a native owner can pin exact long source text while unmarked discussion leaves it unchanged");
      }
      await tui.close();
      console.log("PASS explicit native OMP commission records implementation scope and hold before any Router run");
      return;
    }
    if (!boardFixture && !restartManual && !process.argv.includes("--manual-only")) {
      const ingress = { eventId: "fixture-router-01", kind: "request", text: "调研合成订单取消期限", tags: ["合成"] };
      let deliver = () => receive("/v2/inbox", ingress, source);
      if (unpacked) {
        const key = "fixture-listener-token-2026-only";
        listener = Bun.spawn([binary, "listener"], { env: { ...process.env,
          OMP_WORKBENCH_URL: address, OMP_WORKBENCH_SOURCE_TOKEN: source, OMP_WORKBENCH_LISTENER_TOKEN: key,
        }, stdout: "pipe", stderr: "inherit" });
        const line = await listener.stdout.getReader().read();
        const origin = new TextDecoder().decode(line.value).trim().match(/^OMP_WORKBENCH_LISTENER_URL=(http:\/\/127\.0\.0\.1:\d+)$/)?.[1];
        assert.ok(origin);
        deliver = async () => {
          const result = await fetch(origin + "/events", { method: "POST", body: JSON.stringify(ingress),
            headers: { authorization: "Bearer " + key, "content-type": "application/json" } });
          return { status: result.status, body: await result.json() };
        };
      }
      const accepted = await deliver();
      assert.equal(accepted.status, 202);
      first = accepted.body.ticketId;
      const duplicated = await deliver();
      assert.equal(duplicated.status, 200);
      assert.equal(duplicated.body.ticketId, first);
      const workerTicket = await until(async () => (await snapshot()).tickets.find(item => item.id === first &&
        item.sessions.some(session => session.managed && session.questions.some(question => question.kind === "ask"))),
      () => snapshot());
      assert.equal((await snapshot()).tickets.length, 1);
      assert.deepEqual(modelEvidence.filter(item => item.router), [{ router: true, research: true, clarify: false }]);
      assert.ok(modelEvidence.some(item => item.worker));
      assert.equal(workerTicket.sessions.filter(session => session.managed).length, 1);
      const worker = workerTicket.sessions.find(session => session.managed);
      const ask = worker.questions.find(question => question.kind === "ask");
      if (restartOwned) {
        const probe = await Bun.file(join(cwd, "ready")).json();
        assert.equal(probe.id, worker.id);
        assert.ok(probe.ui && probe.tty && probe.pid && probe.descendant);
        ownedMonitor = observeProcesses([probe.pid, probe.descendant]);
        assert.ok(ownedMonitor.running());
        const running = (await receive("/v2/execution-limit")).body;
        assert.deepEqual([running.limit, running.occupied, running.uncertain], [1, 1, 0]);
        const workerCalls = modelEvidence.filter(item => item.worker).length;

        writeFileSync(harness, "# Fixture Router Harness\nROUTER-HARNESS-CLARIFY\n");
        const next = await receive("/v2/inbox", { ...ingress, eventId: "fixture-after-owned-crash" }, source);
        assert.equal(next.status, 202);
        assert.equal((await snapshot()).tickets.find(item => item.id === next.body.ticketId).state, "queued");

        gateway.kill();
        await gateway.exited;
        gateway = startGateway(new URL(address).port);
        assert.equal(await gatewayAddress(gateway), address);
        const recovered = await until(async () => {
          const current = await snapshot();
          return current.tickets.find(item => item.id === next.body.ticketId)?.state === "clarify" && current;
        }, snapshot);
        assert.equal(ownedMonitor.exited(), true);
        assert.equal(modelEvidence.find(item => item.clarify).previousOwnedExited, true);
        const unknown = recovered.tickets.find(item => item.id === first);
        assert.equal(unknown.state, "unknown");
        assert.deepEqual(unknown.sessions, [{ ...worker, active: false }]);
        assert.ok(unknown.sessions[0].questions.some(question => question.id === ask.id));
        assert.equal(recovered.tickets.length, 2);
        const replayed = await receive("/v2/inbox", ingress, source);
        assert.equal(replayed.status, 200);
        assert.deepEqual(replayed.body, duplicated.body);
        await Bun.sleep(350);
        assert.equal(modelEvidence.filter(item => item.worker).length, workerCalls);
        assert.equal(modelEvidence.filter(item => item.router).length, 2);
        const idle = (await receive("/v2/execution-limit")).body;
        assert.deepEqual([idle.limit, idle.occupied, idle.uncertain], [1, 0, 0]);
        console.log("PASS Gateway crash terminated the owned native OMP tree, released the slot without replay, and preserved unknown effects");
        return;
      }
      const opened = await receive(`/v2/questions/${ask.id}/open`, { sessionId: worker.id, version: ask.version });
      assert.equal(opened.status, 200);
      assert.equal(opened.body.sessionId, worker.id);
      assert.ok(["attached", "unavailable"].includes(opened.body.status));
      console.log("Native Worker foreground:", opened.body.status, opened.body.reason ?? "");
      assert.equal((await receive(`/v2/tickets/${first}/stop`, {})).status, 200);

      writeFileSync(harness, "# Fixture Router Harness\nROUTER-HARNESS-CLARIFY\n");
      const changed = await receive("/v2/inbox", { ...ingress, eventId: "fixture-router-02" }, source);
      assert.equal(changed.status, 202);
      await until(() => modelEvidence.find(entry => entry.clarify), () => snapshot());
      console.log("PASS native OMP Router Harness change, dedupe, native Worker ask/stop with a one-slot limit");
    }

    const a = await open("project", undefined, env);
    a.write("/workbench new 合成手开任务");
    const manual = await until(async () => (await snapshot()).tickets.find(item =>
      item.sessions.some(session => session.id === a.initial.id)), () => a.tail().slice(-2400));
    const b = await open("project", undefined, env);
    b.write(`/workbench link ${manual.id}`);
    await until(async () => (await snapshot()).tickets.find(item => item.id === manual.id && item.sessions.length === 2),
      () => b.tail().slice(-2400));
    assert.notEqual(a.initial.id, b.initial.id);
    a.write("/workbench question 合成问题一");
    await until(async () => (await snapshot()).tickets.find(item => item.id === manual.id &&
      item.sessions.some(session => session.questions.length === 1)), () => a.tail().slice(-2400));
    a.write("/workbench question 合成问题二");
    const questions = await until(async () => (await snapshot()).tickets.find(item => item.id === manual.id)?.sessions
      .find(session => session.id === a.initial.id && session.questions.length === 2), () => a.tail().slice(-2400));
    if (boardFixture) {
      assert.ok(a.initial.tty && !a.initial.visible && b.initial.tty && !b.initial.visible);
      b.write("/workbench question 合成问题三");
      const target = await until(async () => (await snapshot()).tickets.find(item => item.id === manual.id)?.sessions
        .find(session => session.id === b.initial.id && session.questions.length === 1), () => b.tail().slice(-2400));
      const tickets = (await snapshot()).tickets;
      assert.equal(tickets.length, 1);
      assert.equal(tickets[0].sessions.length, 2);
      const [wanted] = target.questions;
      publishFixture("ready.json", {
        address, control, native: b.initial, ticketId: manual.id, questionId: wanted.id, version: wanted.version,
      });
      await until(() => existsSync(join(boardFixture, "done")), () => snapshot(), 500);
      const after = (await snapshot()).tickets;
      assert.equal(after.length, 1);
      assert.deepEqual(after[0].sessions.map(session => [session.id, session.questions]), [
        [a.initial.id, questions.questions], [b.initial.id, target.questions],
      ]);
      await b.close();
      await a.close();
      publishFixture("verified.json", { verified: true });
      return;
    }
    const question = questions.questions.find(item => item.summary === "合成问题一");
    const ref = { sessionId: a.initial.id, version: question.version };
    const openPath = `/v2/questions/${question.id}/open`;
    if (restartManual) {
      const before = (await snapshot()).tickets.find(item => item.id === manual.id);
      gateway.kill();
      await gateway.exited;
      gateway = startGateway(new URL(address).port);
      assert.equal(await gatewayAddress(gateway), address);
      const recovered = await until(async () => {
        const ticket = (await snapshot()).tickets.find(item => item.id === manual.id);
        return ticket?.sessions.length === 2 && ticket.sessions.every(session => session.active) && ticket;
      }, () => snapshot());
      assert.deepEqual(recovered.sessions, before.sessions);
      assert.equal((await snapshot()).tickets.length, 1);
      console.log("PASS Gateway restart restores the same two native OMP TUI bindings through heartbeat");
    }
    const beforeTransfer = await Promise.all([receive(openPath, ref), receive(openPath, ref)]);
    for (const result of beforeTransfer) {
      assert.equal(result.status, 200);
      assert.equal(result.body.sessionId, a.initial.id);
      assert.match(result.body.reason ?? "已核对原生会话", /已核对原生会话|Windows 未允许/);
    }
    const transfer = await receive(`/v2/questions/${question.id}/transfer`, { ...ref, toSessionId: b.initial.id });
    assert.equal(transfer.status, 200);
    assert.equal(transfer.body.version, question.version + 1);
    assert.equal((await receive(openPath, ref)).status, 409);
    const moved = await receive(openPath, { sessionId: b.initial.id, version: transfer.body.version });
    assert.equal(moved.status, 200);
    assert.equal(moved.body.sessionId, b.initial.id);
    assert.match(moved.body.reason ?? "已核对原生会话", /已核对原生会话|Windows 未允许/);
    b.write(`/workbench resolve ${question.id} ${transfer.body.version} 合成的本人回复`);
    await until(async () => (await snapshot()).tickets.find(item => item.id === manual.id &&
      item.sessions.some(session => session.id === a.initial.id && session.questions.length === 1) &&
      item.sessions.some(session => session.id === b.initial.id && session.questions.length === 0)),
    () => b.tail().slice(-2400));

    a.write("fixture-native-answer");
    await until(async () => (await snapshot()).tickets.find(item => item.id === manual.id)?.sessions
      .find(session => session.id === a.initial.id && session.questions.some(item => item.kind === "ask")),
    () => a.tail().slice(-2400));
    await until(() => Bun.stripANSI(a.tail()).includes("Fixture scope"), () => a.tail().slice(-2400));
    await Bun.sleep(180);
    a.keys("scope-choice");
    await Bun.sleep(145);
    a.keys("\t");
    await Bun.sleep(145);
    a.keys("\r");
    await until(() => modelEvidence.find(entry => entry.nativeAnswer), () => a.tail().slice(-2400));
    await until(async () => (await snapshot()).tickets.find(item => item.id === manual.id)?.sessions
      .find(session => session.id === a.initial.id && session.questions.length === 1 &&
        session.questions[0].kind === "discussion"), () => snapshot());
    await Bun.sleep(400);
    await b.close();
    await a.close();
    console.log("PASS Rust Gateway and same-directory OMP TUI handover, stale-version rejection, native discussion reply and ask submission");
  } finally {
    if (receive && first) await receive(`/v2/tickets/${first}/stop`, {}).catch(() => {});
    await Bun.sleep(350);
    gateway.kill();
    await gateway.exited;
    if (listener) { listener.kill(); await listener.exited; }
    ownedMonitor?.close();
  }
}).catch(error => {
  if (boardFixture) writeFileSync(join(boardFixture, "failure.txt"), String(error));
  throw error;
});

async function gatewayAddress(gateway) {
  const reader = gateway.stdout.getReader();
  const timer = setTimeout(() => { void reader.cancel().catch(() => {}); }, 10_000);
  const decoder = new TextDecoder();
  let greeting = "";
  try {
    while (!greeting.includes("\n")) {
      const next = await reader.read();
      if (next.done) break;
      greeting += decoder.decode(next.value, { stream: true });
    }
    const address = /OMP_WORKBENCH_URL=(http:\/\/127\.0\.0\.1:\d+)/.exec(greeting)?.[1];
    assert.ok(address, `Gateway did not report its address: ${greeting}`);
    return address;
  } finally {
    clearTimeout(timer);
    reader.releaseLock();
  }
}

function observeProcesses(pids) {
  const kernel = dlopen("kernel32.dll", {
    OpenProcess: { args: ["u32", "i32", "u32"], returns: "ptr" },
    WaitForSingleObject: { args: ["ptr", "u32"], returns: "u32" },
    CloseHandle: { args: ["ptr"], returns: "i32" },
  });
  const handles = [];
  const close = () => {
    for (const handle of handles) kernel.symbols.CloseHandle(handle);
    kernel.close();
  };
  try {
    for (const pid of pids) {
      const handle = kernel.symbols.OpenProcess(0x0010_0000, 0, pid);
      assert.ok(handle, "Cannot observe the exact fixture process " + pid);
      handles.push(handle);
    }
  } catch (error) {
    close();
    throw error;
  }
  const states = () => handles.map(handle => {
    const status = kernel.symbols.WaitForSingleObject(handle, 0);
    assert.ok(status === 0 || status === 258, "unexpected process wait status " + status);
    return status;
  });
  return { close, running: () => states().every(status => status === 258), exited: () => states().every(status => status === 0) };
}

async function until(check, context, attempts = 180) {
  for (let attempt = 0; attempt < attempts; attempt++) {
    const result = await check();
    if (result) return result;
    await Bun.sleep(100);
  }
  throw new Error(JSON.stringify({ evidence: modelEvidence, context: await context() }));
}
