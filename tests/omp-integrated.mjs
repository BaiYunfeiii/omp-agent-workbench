// Windows integration with the Rust Gateway, real OMP, and loopback-only synthetic model responses.
import assert from "node:assert/strict";
import { dlopen } from "bun:ffi";
import { existsSync, mkdirSync, renameSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { withTerminals } from "../experiments/terminal/fixture.mjs";

const repo = resolve(import.meta.dir, "..");
const gatewayArg = process.argv.find(argument => argument.startsWith("--gateway="));
const binary = gatewayArg
  ? resolve(repo, gatewayArg.slice("--gateway=".length))
  : join(repo, "gateway", "target", "debug", "omp-workbench-gateway.exe");
const boardArg = process.argv.find(argument => argument.startsWith("--board-fixture="));
const boardFixture = boardArg && resolve(boardArg.slice("--board-fixture=".length));
const restartManual = process.argv.includes("--restart-manual");
const dispatchOwner = process.argv.includes("--dispatch-owner");
const restartOwned = process.argv.includes("--restart-owned");
assert.ok(!restartOwned || !(boardFixture || restartManual || dispatchOwner || process.argv.includes("--manual-only")));
const extension = join(repo, "omp", "workbench.ts");
const control = "fixture-control-token-2026-only";
const source = "fixture-ingress-token-2026-only";
const modelEvidence = [];
const form = "<form><label>Fixture scope<input name='scope' type='text'></label></form>";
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
    const { messages } = await request.json();
    const context = JSON.stringify(messages);
    const last = messages.at(-1);
    if (context.includes("按照当前 OMP Harness")) {
      const research = context.includes("ROUTER-HARNESS-RESEARCH");
      const clarify = context.includes("ROUTER-HARNESS-CLARIFY");
      modelEvidence.push({
        router: true, research, clarify,
        ...(restartOwned && clarify ? { previousOwnedExited: ownedMonitor?.exited() } : {}),
      });
      return completion({ content: JSON.stringify({
        action: research ? "research" : "clarify",
        reason: research ? "synthetic harness permits private research" : "synthetic harness requires clarification",
      }) }, "stop");
    }
    if (last.role === "user" && JSON.stringify(last.content).includes("You are the Worker for a local workbench ticket")) {
      modelEvidence.push({ worker: true });
      return completion({ tool_calls: [{ index: 0, id: "fixture-worker-ask", type: "function",
        function: { name: "ask", arguments: JSON.stringify({ html: form }) } }] }, "tool_calls");
    }
    if (last.role === "user" && JSON.stringify(last.content).includes("fixture-native-answer")) {
      return completion({ tool_calls: [{ index: 0, id: "fixture-manual-ask", type: "function",
        function: { name: "ask", arguments: JSON.stringify({ html: form }) } }] }, "tool_calls");
    }
    if (last.role === "tool" && JSON.stringify(last.content).includes("scope-choice")) {
      modelEvidence.push({ nativeAnswer: true });
    }
    return completion({ content: "fixture private response" }, "stop");
  } });
  return {
    extension: probe, extraExtensions: [extension], origin: server.url.origin, ask: { timeout: 22 },
    dispose: () => server.stop(true),
  };
}, async ({ root, open }) => {
  const cwd = join(root, "project");
  const harness = join(cwd, "AGENTS.md");
  mkdirSync(cwd);
  writeFileSync(harness, "# Fixture Router Harness\nROUTER-HARNESS-RESEARCH\n");
  const cli = join(resolve(process.argv[2]), "@oh-my-pi", "pi-coding-agent", "dist", "cli.js");
  const routerEnv = { OMP_ROUTER_BUN: process.execPath, OMP_ROUTER_CLI: cli, OMP_ROUTER_MODEL: "fixture/unused" };
  const router = Bun.spawn([process.execPath, join(repo, "omp", "router.mjs")], { cwd, env: { ...process.env,
    ...routerEnv }, stdin: "pipe", stdout: "pipe", stderr: "pipe" });
  router.stdin.write(JSON.stringify({ ticketId: "fixture-router-probe", scope: "research", text: "synthetic" }));
  router.stdin.end();
  const [routerStatus, routerOutput, routerError] = await Promise.all([
    router.exited, new Response(router.stdout).text(), new Response(router.stderr).text(),
  ]);
  assert.equal(routerStatus, 0, `native Router diagnostic: ${routerError}`);
  assert.equal(JSON.parse(routerOutput).action, "research");
  modelEvidence.length = 0;
  const activation = [process.execPath];
  if (boardFixture) {
    const observation = join(root, "observe-activation.ts");
    writeFileSync(observation, `
      import { appendFileSync } from "node:fs";
      const send = globalThis.fetch;
      globalThis.fetch = async (url, request) => {
        const response = await send(url, request);
        const { ticketId, sessionId, questionId, version } = JSON.parse(request.body);
        const { status, reason } = await response.clone().json();
        appendFileSync(${JSON.stringify(join(boardFixture, "activation.jsonl"))},
          JSON.stringify({ ticketId, sessionId, questionId, version, status, reason }) + "\\n");
        return response;
      };
    `);
    activation.push("--preload", observation);
  }
  activation.push(join(repo, "omp", "activate.mjs"));
  const launch = join(root, "launch.json");
  writeFileSync(launch, JSON.stringify({
    cwd, router: [process.execPath, join(repo, "omp", "router.mjs")],
    worker: [process.execPath, "--preload", join(root, "offline.ts"), cli, "--model", "fixture/unused",
      "--tools", "ask,workbench_report", "--no-lsp",
      ...(restartOwned ? ["--extension", join(root, "observe.ts")] : []), "--extension", extension],
    ...(restartOwned ? { ownedConsoleJob: true } : {}),
    activation,
  }));
  const startGateway = (port = "0") => Bun.spawn([binary], { cwd, env: { ...process.env,
    OMP_WORKBENCH_TOKEN: control, OMP_WORKBENCH_SOURCE_TOKEN: source, OMP_WORKBENCH_PORT: port,
    OMP_WORKBENCH_LIMIT: "1", OMP_WORKBENCH_DB: join(root, "workbench.sqlite"), OMP_WORKBENCH_LAUNCH: launch,
    ...routerEnv,
  }, stdin: "ignore", stdout: "pipe", stderr: "inherit" });
  let gateway = startGateway();
  let receive, first;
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
    if (dispatchOwner) {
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
      await tui.close();
      console.log("PASS explicit native OMP commission records implementation scope and hold before any Router run");
      return;
    }
    if (!boardFixture && !restartManual && !process.argv.includes("--manual-only")) {
      const ingress = { eventId: "fixture-router-01", kind: "request", text: "调研合成订单取消期限", tags: ["合成"] };
      const accepted = await receive("/v2/inbox", ingress, source);
      assert.equal(accepted.status, 202);
      first = accepted.body.ticketId;
      const duplicated = await receive("/v2/inbox", ingress, source);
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
