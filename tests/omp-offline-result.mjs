// Real OMP ConPTY and Rust Gateway, with controlled failure at their local link.
import assert from "node:assert/strict";
import { Database } from "bun:sqlite";
import { existsSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { withTerminals } from "../experiments/terminal/fixture.mjs";

const repo = resolve(import.meta.dir, "..");
const flag = process.argv.find(argument => argument.startsWith("--gateway="));
const gatewayPath = flag ? resolve(repo, flag.slice("--gateway=".length)) : join(repo, "gateway/target/debug/omp-workbench-gateway.exe");
const extension = join(repo, "omp/workbench.ts");
const control = "fixture-offline-result-control-token";
const source = "fixture-offline-result-source-token";
const answer = "fixture-form-answer-not-for-gateway";
const proposed = "native-denial-must-not-write.txt";
const modelObserved = [];
let call = 0;

function stream(delta, finish = "stop") {
  const chunk = (value, finish_reason = null) => `data: ${JSON.stringify({
    id: "offline-fixture", model: "unused", object: "chat.completion.chunk", created: 1,
    choices: [{ index: 0, delta: value, finish_reason }],
  })}\n\n`;
  return new Response(chunk({ role: "assistant" }) + chunk(delta) + chunk({}, finish) + "data: [DONE]\n\n",
    { headers: { "content-type": "text/event-stream" } });
}

await withTerminals(import.meta.path, root => {
  const probe = join(root, "observe.ts");
  writeFileSync(probe, `
    import {writeFileSync} from "node:fs";
    export default function observe(pi) {
      pi.on("session_start", (_,ctx) => writeFileSync("ready", JSON.stringify({
        id:ctx.sessionManager.getSessionId(), ui:ctx.hasUI, tty:!!process.stdin.isTTY,
      })));
      pi.on("session_switch", (_,ctx) => writeFileSync("session-switched", JSON.stringify({
        id:ctx.sessionManager.getSessionId(),
      })));
      pi.on("tool_approval_requested", (event) => {
        if (event.toolName === "write") writeFileSync("approval-requested", JSON.stringify({native:true}));
      });
      pi.on("tool_approval_resolved", (event) => {
        if (event.toolName === "write") writeFileSync("approval-resolved", JSON.stringify({approved:event.approved}));
      });
    }
  `);
  const model = Bun.serve({ hostname: "127.0.0.1", port: 0, async fetch(request) {
    if (new URL(request.url).pathname !== "/v1/chat/completions") return new Response(null, { status: 404 });
    const { messages } = await request.json();
    const last = messages.at(-1);
    const content = JSON.stringify(last?.content ?? "");
    const form = "<form><label>Fixture offline form<input name='answer' type='text'></label></form>";
    if (last?.role === "tool" && content.includes(answer)) modelObserved.push("answered");
    if (last?.role === "user" && content.includes("fixture-offline-ask")) {
      return stream({ tool_calls: [{ index: 0, id: `offline-ask-${++call}`, type: "function",
        function: { name: "ask", arguments: JSON.stringify({ html: form }) } }] }, "tool_calls");
    }
    if (last?.role === "user" && content.includes("fixture-offline-approval")) {
      return stream({ tool_calls: [{ index: 0, id: "offline-write", type: "function",
        function: { name: "write", arguments: JSON.stringify({ path: proposed, content: "synthetic" }) } }] }, "tool_calls");
    }
    return stream({ content: "Fixture native turn complete." });
  } });
  return { extension: probe, extraExtensions: [extension], nativeDiscovery: true,
    extraArgs: ["--approval-mode", "always-ask"], ask: { timeout: 24 },
    origin: model.url.origin, dispose: () => model.stop(true) };
}, async ({ root, open }) => {
  const databasePath = join(root, "workbench.sqlite");
  const gateway = Bun.spawn([gatewayPath], { cwd: root, stdin: "ignore", stdout: "pipe", stderr: "inherit", env: {
    ...process.env, OMP_WORKBENCH_DB: databasePath, OMP_WORKBENCH_TOKEN: control, OMP_WORKBENCH_SOURCE_TOKEN: source,
    OMP_WORKBENCH_PORT: "0", OMP_WORKBENCH_NOTIFICATIONS: "off",
  } });
  const requests = [];
  let mode = "pass";
  let proxy;
  let a;
  try {
    const address = await gatewayAddress(gateway);
    const access = (path, data) => fetch(address + path, {
      method: data === undefined ? "GET" : "POST", redirect: "error", signal: AbortSignal.timeout(3500),
      headers: { authorization: `Bearer ${control}`, "content-type": "application/json" },
      ...(data === undefined ? {} : { body: JSON.stringify(data) }),
    });
    const snapshot = async () => (await (await access("/v2/snapshot")).json()).tickets;
    const startProxy = port => Bun.serve({ hostname: "127.0.0.1", port, async fetch(incoming) {
      const path = new URL(incoming.url).pathname;
      assert.equal(incoming.headers.get("authorization"), `Bearer ${control}`);
      assert.equal(incoming.method, "POST");
      const body = await incoming.json();
      const operation = path === "/v2/session/report" ? body.operation : undefined;
      const observation = { operation, body, mode };
      requests.push(observation);
      if (mode === "fail" && operation) return new Response(null, { status: 503 });
      const response = await access(path, body);
      observation.status = response.status;
      if (mode === "lose-resolve-ack" && operation === "resolve" && response.ok) {
        mode = "pass";
        observation.lost = true;
        return new Response(null, { status: 503 });
      }
      return response;
    } });
    proxy = startProxy(0);
    const proxyPort = proxy.port;
    a = await open("project", undefined, { OMP_WORKBENCH_URL: proxy.url.origin, OMP_WORKBENCH_TOKEN: control });
    a.write("/workbench new Synthetic offline native outcomes");
    const linked = await until(() => snapshot().then(list => list.find(card => card.sessions.some(session => session.id === a.initial.id))), "manual association");

    async function submitForm(terminal = a) {
      const before = modelObserved.length;
      terminal.keys(answer);
      await Bun.sleep(160);
      terminal.keys("\t");
      await Bun.sleep(160);
      terminal.keys("\r");
      await until(() => modelObserved.length > before, "native model received its form result");
      await Bun.sleep(250);
    }

    function saved(sessionId = a.initial.id) {
      const db = new Database(databasePath, { readonly: true });
      try {
        return db.query("SELECT id,kind,outcome,field_count,pending,version FROM questions WHERE session_id=? ORDER BY rowid").all(sessionId);
      } finally {
        db.close();
      }
    }

    a.write("fixture-offline-ask");
    const registered = await until(() => snapshot().then(list => list.find(card => card.id === linked.id).sessions
      .find(session => session.id === a.initial.id).questions.find(question => question.kind === "ask")), "original native form is registered");
    mode = "fail";
    await submitForm();
    await until(() => requests.some(entry => entry.mode === "fail" && entry.operation === "heartbeat"), "offline result reauthorization failed");
    assert.equal(saved()[0].pending, 1);
    assert.ok(!requests.some(entry => entry.mode === "fail" && entry.operation === "resolve"));

    mode = "lose-resolve-ack";
    await until(() => requests.filter(entry => entry.operation === "resolve" && entry.status === 204).length === 2,
      "accepted resolve is replayed once after its ACK was lost", 135);
    const restores = requests.filter(entry => entry.operation === "resolve");
    assert.equal(restores.length, 2);
    assert.equal(restores[0].lost, true);
    assert.deepEqual(restores[0].body, restores[1].body);
    assert.equal(restores[0].body.questionId, registered.id);
    assert.deepEqual(saved(), [{ id: registered.id, kind: "ask", outcome: "submitted", field_count: 1, pending: 0, version: 2 }]);

    proxy.stop(true);
    proxy = undefined;
    a.write("fixture-offline-approval");
    assert.deepEqual(await a.mark("approval-requested", false), { native: true });
    await Bun.sleep(220);
    a.keys("\x1b");
    assert.deepEqual(await a.mark("approval-resolved", false), { approved: false });
    await Bun.sleep(300);
    assert.equal(saved().length, 1, "approval completed with no Gateway transport");
    assert.equal(existsSync(join(root, "project", proposed)), false);

    const resume = requests.length;
    proxy = startProxy(proxyPort);
    const closed = await until(() => saved().find(row => row.kind === "approval"), "retrospective native denial stored in original session");
    assert.deepEqual([closed.outcome, closed.pending, closed.version], ["denied", 0, 2]);
    await until(() => requests.slice(resume).some(entry => entry.operation === "native_finished" && entry.status === 204),
      "Gateway accepted the retrospective observation");
    const after = requests.slice(resume);
    const recovered = after.find(entry => entry.operation === "native_finished");
    assert.equal(after[0].operation, "heartbeat");
    assert.equal(recovered.status, 204);
    assert.equal(recovered.body.questionId, closed.id);
    assert.equal(recovered.body.sessionId, a.initial.id);
    assert.equal(recovered.body.instanceId, restores[0].body.instanceId);
    assert.ok(!after.some(entry => entry.operation === "question" && entry.body.kind === "approval"));
    assert.ok(!JSON.stringify(requests).includes(answer), "native form contents must not be copied to Gateway");

    a.write("fixture-offline-ask stopped-case");
    const retired = await until(() => snapshot().then(list => list.find(card => card.id === linked.id).sessions
      .find(session => session.id === a.initial.id).questions.find(question => question.kind === "ask")), "second native form registered");
    const interruption = requests.length;
    mode = "fail";
    await submitForm();
    await until(() => requests.slice(interruption).some(entry => entry.mode === "fail" && entry.operation === "heartbeat"),
      "second offline form retained for reauthorization");
    assert.equal((await access(`/v2/tickets/${linked.id}/stop`, {})).status, 200);
    mode = "pass";
    const refused = await until(() => requests.find(entry => entry.operation === "resolve" && entry.body.questionId === retired.id && entry.status === 409),
      "stopped ticket rejects the old observation");
    const rejectedAt = requests.indexOf(refused);
    await until(() => requests.slice(rejectedAt + 1).some(entry => entry.operation === "heartbeat" && entry.status === 204),
      "subsequent live heartbeat after definitive rejection");
    assert.equal(requests.filter(entry => entry.operation === "resolve" && entry.body.questionId === retired.id).length, 1);
    assert.equal(saved().find(row => row.id === retired.id).pending, 1);

    await a.close();
    const b = await open("project", undefined, { OMP_WORKBENCH_URL: proxy.url.origin, OMP_WORKBENCH_TOKEN: control });
    b.write("/workbench new Synthetic switch while offline");
    await until(() => snapshot().then(list => list.find(card => card.sessions.some(session => session.id === b.initial.id))), "second real session association");
    b.write("fixture-offline-ask switch-case");
    const abandoned = await until(() => saved(b.initial.id).find(row => row.pending === 1), "original switch-case form registered");
    const abandoning = requests.length;
    mode = "fail";
    await submitForm(b);
    await until(() => requests.slice(abandoning).some(entry => entry.mode === "fail" && entry.operation === "heartbeat"), "switch-case result waiting for transport");
    b.write("/new");
    const fresh = (await b.mark("session-switched", false)).id;
    assert.notEqual(fresh, b.initial.id);
    mode = "pass";
    b.write("/workbench new Synthetic fresh session fixture");
    await until(() => requests.slice(abandoning).some(entry => entry.operation === "heartbeat" && entry.status === 204 && entry.body.sessionId === fresh), "fresh session can reach Gateway");
    assert.ok(!requests.slice(abandoning).some(entry => entry.body.questionId === abandoned.id));
    assert.equal(saved(b.initial.id).find(row => row.id === abandoned.id).pending, 1);
    assert.deepEqual(saved(fresh), []);
    await b.close();
    console.log("PASS native form across 503/lost ACK, retrospective approval denial, definitive rejection and native session switch");
  } finally {
    proxy?.stop(true);
    gateway.kill();
    await gateway.exited;
  }
});

async function until(probe, label, attempts = 100) {
  for (let attempt = 0; attempt < attempts; attempt++) {
    const result = await probe();
    if (result) return result;
    await Bun.sleep(110);
  }
  throw new Error(`Timed out: ${label}`);
}

async function gatewayAddress(gateway) {
  const reader = gateway.stdout.getReader();
  const deadline = setTimeout(() => { void reader.cancel().catch(() => {}); }, 10_000);
  const decoder = new TextDecoder();
  let greeting = "";
  try {
    while (!greeting.includes("\n")) {
      const read = await reader.read();
      if (read.done) break;
      greeting += decoder.decode(read.value, { stream: true });
    }
    const address = /OMP_WORKBENCH_URL=(http:\/\/127\.0\.0\.1:\d+)/.exec(greeting)?.[1];
    assert.ok(address, "Gateway did not publish its loopback address");
    return address;
  } finally {
    clearTimeout(deadline);
    reader.releaseLock();
  }
}
