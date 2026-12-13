// Real Gateway, native Windows OMP approval and a loopback-only synthetic model.
import assert from "node:assert/strict";
import { dlopen } from "bun:ffi";
import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { withTerminals } from "../experiments/terminal/fixture.mjs";

const repo = resolve(import.meta.dir, "..");
const gatewayArg = process.argv.find(argument => argument.startsWith("--gateway="));
const gatewayPath = gatewayArg
  ? resolve(repo, gatewayArg.slice("--gateway=".length))
  : join(repo, "gateway", "target", "debug", "omp-workbench-gateway.exe");
const extension = join(repo, "omp", "workbench.ts");
const control = "approval-fixture-control-token";
const source = "approval-fixture-source-token";
const proposedFile = "approval-must-not-write.txt";
const observations = [];
let workerExited;

function stream(delta, finish) {
  const chunk = (value, finish_reason = null) => "data: " + JSON.stringify({
    id: "fixture", model: "unused", object: "chat.completion.chunk", created: 1,
    choices: [{ index: 0, delta: value, finish_reason }],
  }) + "\n\n";
  return new Response(chunk({ role: "assistant" }) + chunk(delta) +
    chunk({}, finish) + "data: [DONE]\n\n", {
    headers: { "content-type": "text/event-stream" },
  });
}

await withTerminals(import.meta.path, root => {
  const probe = join(root, "observe.ts");
  writeFileSync(probe, `
    import { writeFileSync } from "node:fs";
    export default function observe(pi) {
      pi.on("tool_approval_requested", (event, ctx) => {
        if (event.toolName !== "write") return;
        writeFileSync("approval-requested.json", JSON.stringify({
          pid: process.pid, sessionId: ctx.sessionManager.getSessionId(),
          hasUI: ctx.hasUI, tty: Boolean(process.stdin.isTTY),
        }));
      });
      pi.on("tool_approval_resolved", (event) => {
        if (event.toolName !== "write") return;
        writeFileSync("approval-resolved.json", JSON.stringify({ approved: event.approved }));
      });
    }
  `);
  const server = Bun.serve({
    hostname: "127.0.0.1", port: 0, async fetch(request) {
      if (new URL(request.url).pathname !== "/v1/chat/completions") {
        return new Response(null, { status: 404 });
      }
      const { messages } = await request.json();
      const last = messages.at(-1);
      const content = JSON.stringify(last?.content);
      if (content.includes("按照当前 OMP Harness")) {
        const next = content.includes("fixture-next-after-stop");
        if (!observations.some(event => event.kind === "router" && event.next === next)) {
          observations.push({ kind: "router", next, workerExited: workerExited?.() });
        }
        return stream({ content: JSON.stringify({
          action: next ? "clarify" : "research", reason: "synthetic routing decision",
        }) }, "stop");
      }
      if (last?.role === "user" && content.includes("fixture-pending-native-approval")) {
        return stream({ tool_calls: [{ index: 0, id: "fixture-requires-approval", type: "function",
          function: { name: "write", arguments: JSON.stringify({ path: proposedFile, content: "synthetic" }) },
        }] }, "tool_calls");
      }
      return stream({ content: "Synthetic model received a subsequent turn." }, "stop");
    },
  });
  return { extension: probe, origin: server.url.origin, dispose: () => server.stop(true) };
}, async ({ root }) => {
  const cwd = join(root, "project");
  mkdirSync(cwd);
  const cli = join(resolve(process.argv[2]), "@oh-my-pi", "pi-coding-agent", "dist", "cli.js");
  const launch = join(root, "launch.json");
  writeFileSync(launch, JSON.stringify({
    cwd,
    router: [process.execPath, join(repo, "omp", "router.mjs")],
    worker: [process.execPath, "--preload", join(root, "offline.ts"), cli,
      "--model", "fixture/unused", "--tools", "write", "--approval-mode", "always-ask",
      "--no-lsp", "--extension", join(root, "observe.ts"), "--extension", extension],
  }));
  const gateway = Bun.spawn([gatewayPath], {
    cwd, stdin: "ignore", stdout: "pipe", stderr: "inherit",
    env: {
      ...process.env, OMP_ROUTER_BUN: process.execPath, OMP_ROUTER_CLI: cli, OMP_ROUTER_MODEL: "fixture/unused",
      OMP_WORKBENCH_TOKEN: control, OMP_WORKBENCH_SOURCE_TOKEN: source, OMP_WORKBENCH_PORT: "0",
      OMP_WORKBENCH_LIMIT: "1", OMP_WORKBENCH_DB: join(root, "workbench.sqlite"), OMP_WORKBENCH_NOTIFICATIONS: "off",
      OMP_WORKBENCH_LAUNCH: launch,
    },
  });
  let receive;
  let first;
  let monitor;
  try {
    const address = await gatewayAddress(gateway);
    receive = async (path, body, token = control) => {
      const result = await fetch(address + path, {
        method: body === undefined ? "GET" : "POST",
        headers: { authorization: "Bearer " + token, "content-type": "application/json" },
        ...(body === undefined ? {} : { body: JSON.stringify(body) }),
        signal: AbortSignal.timeout(5000),
      });
      assert.ok(result.ok, path + ": HTTP " + result.status);
      const raw = await result.text();
      return { status: result.status, body: raw ? JSON.parse(raw) : undefined };
    };
    const snapshot = async () => (await receive("/v2/snapshot")).body;
    const ticket = async id => (await snapshot()).tickets.find(item => item.id === id);
    const ingress = text => receive("/v2/inbox", { eventId: text, kind: "request", text }, source);
    const accepted = await ingress("fixture-pending-native-approval");
    assert.equal(accepted.status, 202);
    first = accepted.body.ticketId;
    const waiting = await until("real Worker approval", async () => (await ticket(first))?.sessions
      .find(session => session.managed && session.active && session.questions.some(q => q.kind === "approval")),
    snapshot);
    const approval = waiting.questions.find(q => q.kind === "approval");
    assert.match(approval.summary, /write/);
    const probe = await Bun.file(join(cwd, "approval-requested.json")).json();
    assert.equal(probe.sessionId, waiting.id);
    assert.ok(probe.hasUI && probe.tty, "approval must be raised by the native interactive Worker");
    monitor = observeProcess(probe.pid);
    workerExited = monitor.exited;
    assert.equal(workerExited(), false);
    assert.equal(existsSync(join(cwd, proposedFile)), false);

    const next = await ingress("fixture-next-after-stop");
    assert.equal(next.status, 202);
    assert.equal((await ingress("fixture-next-after-stop")).status, 200);
    await Bun.sleep(400);
    assert.equal((await ticket(next.body.ticketId)).state, "queued");
    assert.equal(observations.some(event => event.kind === "router" && event.next), false);
    assert.equal((await ticket(first)).sessions.find(session => session.id === waiting.id).active, true);

    assert.equal((await receive("/v2/tickets/" + first + "/stop", {})).status, 200);
    await until("native Worker process exit", workerExited, snapshot);
    await until("next Router dispatch after slot release", async () =>
      (await ticket(next.body.ticketId))?.state === "clarify", snapshot);
    assert.deepEqual(observations, [
      { kind: "router", next: false, workerExited: undefined },
      { kind: "router", next: true, workerExited: true },
    ]);
    const stopped = await ticket(first);
    assert.equal(stopped.state, "stopped");
    const closedSession = stopped.sessions.find(session => session.id === waiting.id);
    assert.equal(closedSession.active, false);
    assert.deepEqual(closedSession.questions.find(q => q.id === approval.id), approval);
    assert.equal(existsSync(join(cwd, "approval-resolved.json")), false);
    assert.equal(existsSync(join(cwd, proposedFile)), false);
    console.log("PASS native approval occupies the last slot, stop exits the tracked Worker without approval, and the next Router starts after exit");
  } finally {
    if (receive && first) {
      await receive("/v2/tickets/" + first + "/stop", {}).catch(() => {});
      if (workerExited) await until("cleanup Worker exit", workerExited, () => ({}), 3000).catch(() => {});
      else await Bun.sleep(500);
    }
    monitor?.close();
    gateway.kill();
    await gateway.exited;
  }
});

async function gatewayAddress(gateway) {
  const reader = gateway.stdout.getReader();
  const decoder = new TextDecoder();
  const timeout = setTimeout(() => { void reader.cancel().catch(() => {}); }, 10_000);
  let greeting = "";
  try {
    while (!greeting.includes("\n")) {
      const next = await reader.read();
      if (next.done) break;
      greeting += decoder.decode(next.value, { stream: true });
    }
    const address = /OMP_WORKBENCH_URL=(http:\/\/127\.0\.0\.1:\d+)/.exec(greeting)?.[1];
    assert.ok(address, greeting);
    return address;
  } finally {
    clearTimeout(timeout);
    reader.releaseLock();
  }
}

function observeProcess(pid) {
  const kernel = dlopen("kernel32.dll", {
    OpenProcess: { args: ["u32", "i32", "u32"], returns: "ptr" },
    WaitForSingleObject: { args: ["ptr", "u32"], returns: "u32" },
    CloseHandle: { args: ["ptr"], returns: "i32" },
  });
  const synchronize = 0x0010_0000;
  const handle = kernel.symbols.OpenProcess(synchronize, 0, pid);
  if (!handle) {
    kernel.close();
    throw new Error("Cannot observe approval Worker process " + pid);
  }
  return {
    exited() {
      const result = kernel.symbols.WaitForSingleObject(handle, 0);
      assert.ok(result === 0 || result === 258, "unexpected process wait status " + result);
      return result === 0;
    },
    close() {
      kernel.symbols.CloseHandle(handle);
      kernel.close();
    },
  };
}

async function until(label, check, context, timeout = 20_000) {
  const deadline = Date.now() + timeout;
  while (Date.now() < deadline) {
    const value = await check();
    if (value) return value;
    await Bun.sleep(100);
  }
  throw new Error(label + " not observed: " + JSON.stringify({ observations, snapshot: await context() }));
}
