// Real OMP and ConPTY. The model and HTTP gateway in this focused integration test are synthetic.
import assert from "node:assert/strict";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { withTerminals } from "../experiments/terminal/fixture.mjs";

const repo = resolve(import.meta.dir, "..");
const requests = [];
const modelCalls = [];
const form = "<form><label>Field-1<input name='limit' type='text' value='unchosen'></label>" +
  "<label>Field-2<input name='note' type='text'></label></form>";

function response(delta, finish) {
  const chunk = (value, finish_reason = null) => `data: ${JSON.stringify({
    id: "fixture", model: "unused", object: "chat.completion.chunk", created: 1,
    choices: [{ index: 0, delta: value, finish_reason }],
  })}\n\n`;
  return new Response(chunk({ role: "assistant" }) + chunk(delta) + chunk({}, finish) + "data: [DONE]\n\n",
    { headers: { "Content-Type": "text/event-stream" } });
}

function call(name, id, args) {
  return response({ tool_calls: [{ index: 0, id, type: "function",
    function: { name, arguments: JSON.stringify(args) } }] }, "tool_calls");
}

let origin;
await withTerminals(import.meta.path, root => {
  const probe = join(root, "observe.ts");
  writeFileSync(probe, `
    import { writeFileSync } from "node:fs";
    export default function observe(pi) {
      pi.on("session_start", (_,ctx) => {
        writeFileSync("ready", JSON.stringify({ui:ctx.hasUI, tty:!!process.stdin.isTTY,
          id:ctx.sessionManager.getSessionId()}));
      });
      pi.on("tool_approval_requested", (event,ctx) => {
        writeFileSync("approval-requested-" + ctx.sessionManager.getSessionId(), JSON.stringify({tool:event.toolName}));
      });
      pi.on("tool_approval_resolved", (event,ctx) => {
        writeFileSync("approval-resolved-" + ctx.sessionManager.getSessionId(), JSON.stringify({approved:event.approved}));
      });
      pi.registerCommand("fixture-remember", {
        description:"Store one synthetic note in the isolated Memory backend",
        handler:async (_,ctx) => writeFileSync("remembered", JSON.stringify(
          await ctx.memory.save({ content: "Synthetic holiday calendar uses octarine dates", importance: 1 }))),
      });
      pi.registerCommand("fixture-capabilities", {
        description:"Inspect synthetic native capabilities",
        handler:async (name,ctx) => {
          const memory = await ctx.memory?.status();
          writeFileSync(name, JSON.stringify({ tools:pi.getActiveTools().sort(),
            skill:ctx.getSystemPrompt().join("\\n").includes("fixture-parity-skill"),
            memory:memory && { backend: memory.backend, active: memory.active,
              stored: (await ctx.memory.search("octarine", {limit:5})).items.some(item => item.content.includes("octarine")) } }));
        },
      });
    }
  `);
  const skill = join(process.env.PI_CODING_AGENT_DIR, "skills", "fixture-parity-skill", "SKILL.md");
  mkdirSync(dirname(skill), { recursive: true });
  writeFileSync(skill, "---\nname: fixture-parity-skill\ndescription: Fixture parity skill\n---\nSynthetic skill contents.\n");
  const server = Bun.serve({ hostname: "127.0.0.1", port: 0, async fetch(request) {
    const route = new URL(request.url).pathname;
    if (route.startsWith("/v2/session/")) {
      const body = await request.json();
      requests.push({ route, body, auth: request.headers.get("authorization") });
      if (route === "/v2/session/bind") {
        return Response.json({ ticketId: body.ticketId ?? "fixture-ticket", sessionId: body.sessionId });
      }
      if (route === "/v2/session/questions") {
        const closed = new Set(requests.filter(entry => entry.body.operation === "resolve")
          .map(entry => entry.body.questionId));
        const questions = requests.filter(entry => entry.body.operation === "question" &&
          entry.body.sessionId === body.sessionId && !closed.has(entry.body.questionId)).map(({ body }) => ({
          id: body.questionId, version: body.version, summary: body.summary, kind: body.kind, nodeId: body.nodeId,
        }));
        return Response.json({ questions });
      }
      return Response.json({ ok: true });
    }
    if (route !== "/v1/chat/completions") return new Response(null, { status: 404 });
    const prompt = await request.json();
    const last = prompt.messages.at(-1);
    modelCalls.push(prompt);
    if (last.role === "user" && JSON.stringify(last.content).includes("fixture-native-ask")) {
      return call("ask", "ask-parity", { html: form });
    }
    if (last.role === "user" && JSON.stringify(last.content).includes("fixture-native-approval")) {
      return call("write", "write-parity", { path: "neither-should-write.txt", content: "synthetic" });
    }
    return response({ content: "fixture-complete" }, "stop");
  } });
  origin = server.url.origin;
  return {
    extension: probe, origin, extraExtensions: [join(repo, "omp", "workbench.ts")], nativeDiscovery: true,
    extraArgs: ["--approval-mode", "always-ask"], ask: { timeout: 3 },
    config: {
      memory: { backend: "mnemopi" },
      mnemopi: { scoping: "per-project", noEmbeddings: true, autoRecall: false, autoRetain: false, llmMode: "none" },
    },
    dispose: () => server.stop(true),
  };
}, async ({ open }) => {
  const clientEnv = { OMP_WORKBENCH_URL: origin, OMP_WORKBENCH_TOKEN: "fixture-person" };
  const a = await open("same-project", undefined, clientEnv);
  assert.equal(requests.length, 0, "normal TUI must not contact the Gateway");
  a.write("/fixture-remember");
  assert.ok((await a.mark("remembered", false)).stored);
  a.write("/fixture-capabilities base-caps");
  const base = await capabilities(a, "base-caps");
  assert.ok(base.skill, JSON.stringify(base));
  assert.deepEqual(base.memory, { backend: "mnemopi", active: true, stored: true });
  assert.ok(base.tools.includes("ask") && base.tools.includes("write"));
  assert.ok(!base.tools.includes("workbench_report"));

  a.write("fixture-native-approval");
  assert.equal((await a.mark(`approval-requested-${a.initial.id}`, false)).tool, "write");
  await Bun.sleep(350);
  a.keys("\x1b");
  const nativeApproval = await a.mark(`approval-resolved-${a.initial.id}`, false);
  assert.equal(nativeApproval.approved, false);
  assert.equal(requests.length, 0, "unassociated approvals must not contact Gateway");
  await Bun.sleep(350);

  a.write("/workbench link fixture-ticket");
  const manual = await observed(entry => entry.route.endsWith("/bind") && entry.body.sessionId === a.initial.id, a);
  assert.equal(manual.auth, "Bearer fixture-person");
  a.write("/workbench question 讨论一");
  const old = await observed(entry => entry.body.summary === "讨论一", a);
  a.write("/workbench question 讨论二");
  const newer = await observed(entry => entry.body.summary === "讨论二", a);
  assert.notEqual(old.body.questionId, newer.body.questionId);

  const b = await open("same-project", undefined, { ...clientEnv, OMP_WORKBENCH_RUN: "fixture-attempt",
    OMP_WORKBENCH_TICKET: "fixture-ticket" });
  const managed = await observed(entry => entry.route.endsWith("/bind") && entry.body.sessionId === b.initial.id, b);
  assert.equal(managed.auth, "Bearer fixture-attempt");
  assert.equal(manual.body.cwd, managed.body.cwd);
  assert.notEqual(manual.body.sessionId, managed.body.sessionId);
  b.write("/fixture-capabilities managed-caps");
  const attached = await capabilities(b, "managed-caps");
  const workbenchTools = new Set(["workbench_report", "workbench_child"]);
  assert.deepEqual({ ...attached, tools: attached.tools.filter(name => !workbenchTools.has(name)) }, base);
  assert.ok([...workbenchTools].every(name => attached.tools.includes(name)));

  const [port, key] = manual.body.activation.split(":");
  const { ticketId, sessionId, sessionFile, cwd, instanceId } = manual.body;
  const target = { ticketId, sessionId, sessionFile, cwd, instanceId, questionId: old.body.questionId,
    nodeId: old.body.nodeId, version: old.body.version };
  const locate = async binding => (await fetch(`http://127.0.0.1:${port}/open`, {
    method: "POST", headers: { authorization: `Bearer ${key}`, "content-type": "application/json" },
    body: JSON.stringify(binding),
  })).json();
  const exact = await locate(target);
  assert.ok(exact.status === "attached" || /已核对原生会话|Windows 未允许/.test(exact.reason), JSON.stringify(exact));
  assert.match((await locate({ ...target, sessionId: b.initial.id })).reason, /身份已变化/);
  assert.match((await locate({ ...target, version: 2 })).reason, /没有这个问题版本/);
  a.write(`/workbench resolve ${old.body.questionId} 1 fixture-owner-answer`);
  await observed(entry => entry.body.operation === "resolve" && entry.body.questionId === old.body.questionId, a);
  for (let tick = 0; tick < 30 && !Bun.stripANSI(a.tail()).includes("已同步本人答复"); tick++) {
    await Bun.sleep(50);
  }
  assert.match((await locate(target)).reason, /没有这个问题版本/);

  // Exercise a real native ask deadline. Its two fields do not resolve either discussion.
  b.write("fixture-native-ask");
  const ask = await observed(entry => entry.body.operation === "resolve" && entry.body.kind === "ask", b);
  assert.equal(ask.body.sessionId, b.initial.id);
  assert.equal(ask.body.toolOutcome, "timedOut");
  assert.equal(ask.body.fieldCount, 2);
  assert.ok(!requests.some(entry => entry.body.operation === "resolve" && entry.body.questionId === newer.body.questionId));

  b.write("fixture-native-approval");
  const approval = await observed(entry => entry.body.operation === "question" && entry.body.kind === "approval", b);
  await Bun.sleep(350);
  b.keys("\x1b");
  const denied = await observed(entry => entry.body.operation === "resolve" &&
    entry.body.questionId === approval.body.questionId, b);
  assert.equal(denied.body.toolOutcome, nativeApproval.approved ? "approved" : "denied");
  assert.ok(modelCalls.some(value => value.tools?.some(tool => tool.function?.name === "ask")));
  await Bun.sleep(400);
  await b.close();
  await a.close();
  console.log("PASS OMP native opt-in and managed bind, same-directory identity, old node, native skill/memory/tools, ask deadline and approval denial");
  console.log("Foreground result:", exact.status, exact.reason ?? "");
});

async function observed(predicate, terminal) {
  for (let attempt = 0; attempt < 120; attempt++) {
    const match = requests.find(predicate);
    if (match) return match;
    await Bun.sleep(100);
  }
  throw new Error(`Missing workbench event\n${Bun.stripANSI(terminal.tail()).slice(-2500)}\n${JSON.stringify(requests)}`);
}

function capabilities(terminal, key) {
  return terminal.mark(key, false);
}
