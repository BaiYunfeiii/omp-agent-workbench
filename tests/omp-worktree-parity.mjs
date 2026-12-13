// Compare standard and Gateway-launched native OMP in a synthetic Git repo
// and its linked worktree. The loopback model issues only a read of skill://.
import assert from "node:assert/strict";
import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { withTerminals } from "../experiments/terminal/fixture.mjs";

const repo = resolve(import.meta.dir, "..");
const customGateway = process.argv.find(arg => arg.startsWith("--gateway="))?.split("=").slice(1).join("=");
const gatewayPath = resolve(repo, customGateway ?? "gateway/target/debug/omp-workbench-gateway.exe");
const branchProof = process.argv.includes("--branch-proof");
const extension = join(repo, "omp", "workbench.ts");
const skill = "wallet-scope-fixture";
const names = ["wallet-primary", "wallet-linked"];
const markers = ["cinnabarprimary", "octarineworktree"];
const skillBodies = ["Fixture primary skill body 719", "Fixture linked skill body 349"];
const skillDescriptions = ["Scope Fixture Primary", "Scope Fixture Linked"];
const control = "scope-fixture-control-2026-only";
const source = "scope-fixture-source-2026-only";
const reads = [];
const branchAnchor = "Fixture branch anchor";
const branchTask = "Trace accepted wallet evidence";
const rejectedQuote = "Rejected fork speculation: settle all accounts even when one has insufficient funds.";
const decoyTask = "Independent fixture ticket in the same checkout";
const decoyQuote = "Other ticket decision: test unrelated credit duplicates.";
const acceptedQuote = "Irrelevant introduction for the wallet example. ".repeat(34) +
  "我的决定是使用提交时的设置。任一账户失败，整张出库草稿保持原状。" +
  "Additional fixture background after the decision. ".repeat(19).trimEnd();
const branchEvidence = [];
const branchContext = [];
const modelSeen = [];

function git(cwd, ...args) {
  const result = Bun.spawnSync(["git", "-c", "user.name=Test Fixture",
    "-c", "user.email=fixture@example.invalid", "-c", "commit.gpgsign=false", ...args],
  { cwd, stdout: "pipe", stderr: "pipe" });
  assert.equal(result.exitCode, 0, result.stderr.toString());
  return result.stdout.toString().trim();
}

function stream(delta, finish) {
  const chunk = (value, finish_reason = null) => "data: " + JSON.stringify({
    id: "scope-fixture", model: "unused", object: "chat.completion.chunk", created: 1,
    choices: [{ index: 0, delta: value, finish_reason }],
  }) + "\n\n";
  return new Response(chunk({ role: "assistant" }) + chunk(delta) + chunk({}, finish) + "data: [DONE]\n\n", {
    headers: { "content-type": "text/event-stream" },
  });
}

await withTerminals(import.meta.path, root => {
  const roots = names.map(name => join(root, name));
  mkdirSync(roots[0]);
  git(roots[0], "init", "-b", "main");
  function writeSkill(index) {
    const folder = join(roots[index], ".omp", "skills", skill);
    mkdirSync(folder, { recursive: true });
    writeFileSync(join(folder, "SKILL.md"), [
      "---", "name: " + skill, "description: " + skillDescriptions[index], "---", skillBodies[index], "",
    ].join("\n"));
    git(roots[index], "add", ".omp");
    git(roots[index], "commit", "-m", "Set fixture skill provenance " + index);
  }
  writeSkill(0);
  git(roots[0], "worktree", "add", "-b", "fixture-linked", roots[1], "main");
  writeSkill(1);
  assert.notEqual(git(roots[0], "rev-parse", "HEAD"), git(roots[1], "rev-parse", "HEAD"));
  assert.equal(git(roots[0], "worktree", "list", "--porcelain").split("\n")
    .filter(line => line.startsWith("worktree ")).length, 2);

  const probe = join(root, "scope-probe.ts");
  writeFileSync(probe, [
    'import { writeFileSync } from "node:fs";',
    "export default function observe(pi) {",
    '  pi.on("session_start", (_,ctx) => writeFileSync("ready", JSON.stringify({',
    "    ui:ctx.hasUI, tty:Boolean(process.stdin.isTTY), id:ctx.sessionManager.getSessionId()",
    "  })));",
    '  pi.registerCommand("scope-remember", {',
    '    description:"Store the note for one synthetic scope",',
    '    handler:async (note, ctx) => writeFileSync("fixture-remembered.json", JSON.stringify(',
    '      await ctx.memory.save({content:note, importance:1})',
    "    )),",
    "  });",
    '  pi.registerCommand("fixture-branch", {',
    '    description:"Branch before the explicit fixture decision",',
    "    handler:async (_,ctx) => {",
    "      const entry = ctx.sessionManager.getBranch().find(item => item.type === 'message' &&",
    "        item.message.role === 'user' && JSON.stringify(item.message.content).includes(" + JSON.stringify(branchAnchor) + "));",
    '      if (!entry) throw Error("Fixture branch anchor not found");',
    "      const sourceId = ctx.sessionManager.getSessionId();",
    "      const { cancelled } = await ctx.branch(entry.id);",
    '      writeFileSync("fixture-branched.json", JSON.stringify({ sourceId, cancelled }));',
    "    },",
    "  });",
    '  pi.registerCommand("fixture-fork-identity", {',
    '    description:"Record the current fixture branch identity",',
    '    handler:async (_,ctx) => writeFileSync("fixture-fork.json", JSON.stringify({id:ctx.sessionManager.getSessionId()})),',
    "  });",
    '  pi.on("agent_end", async (_, ctx) => {',
    '    const phase = process.env.OMP_WORKBENCH_RUN ? "managed" : "ordinary";',
    "    const status = await ctx.memory.status();",
    "    const prompt = ctx.getSystemPrompt().join('\\n');",
    "    const lastUser = ctx.sessionManager.getBranch().findLast(item => item.type === 'message' && item.message.role === 'user');",
    "    const content = lastUser?.message.content;",
    "    const lastText = typeof content === 'string' ? content : content?.filter(part => part.type === 'text').map(part => part.text).join('\\n');",
    "    const match = async token => (await ctx.memory.search(token, {limit:8})).items",
    "      .some(item => item.content.includes(token));",
    '    writeFileSync("fixture-" + phase + ".json", JSON.stringify({',
    "      cwd: ctx.cwd, sessionId:ctx.sessionManager.getSessionId(), ui:ctx.hasUI, tty:Boolean(process.stdin.isTTY),",
    "      tools:pi.getActiveTools().sort(), memory:status.backend, active:status.active,",
    '      recalls: await Promise.all(' + JSON.stringify(markers) + '.map(match)),',
    "      skills: " + JSON.stringify(skillDescriptions) + ".map(text => prompt.includes(text)),",
    "      lastText, lastNode:lastUser?.id,",
    "    }));",
    "  });",
    "}",
  ].join("\n"));

  const server = Bun.serve({
    hostname: "127.0.0.1", port: 0,
    async fetch(request) {
      if (new URL(request.url).pathname !== "/v1/chat/completions") return new Response(null, { status: 404 });
      const { messages } = await request.json();
      const last = messages.at(-1);
      const content = JSON.stringify(last?.content);
      if (content.includes("按照当前 OMP Harness")) {
        return stream({ content: '{"action":"implement","reason":"isolated native scope fixture"}' }, "stop");
      }
      const full = JSON.stringify(messages);
      const workerPrompt = full.includes("You are the Worker for a local workbench ticket.");
      modelSeen.push({ role: last?.role, workerPrompt, branchTask: full.includes(branchTask) });
      if (last?.role === "user" && workerPrompt && full.includes(branchTask)) {
        branchEvidence.push(full);
        return stream({ tool_calls: [{ index: 0, id: "branch-context", type: "function",
          function: { name: "workbench_report", arguments: '{"kind":"context"}' } }] }, "tool_calls");
      }
      if (last?.role === "user" && content.includes("Read the wallet fixture skill")) {
        return stream({ tool_calls: [{ index: 0, id: "scope-read", type: "function",
          function: { name: "read", arguments: JSON.stringify({ path: "skill://" + skill }) } }] }, "tool_calls");
      }
      if (last?.role === "tool") {
        if (content.includes("decisionRevision")) branchContext.push(content);
        else reads.push(content);
      }
      return stream({ content: "Synthetic scope inspection complete." }, "stop");
    },
  });
  return {
    extension: probe, extraExtensions: [extension], origin: server.url.origin,
    nativeDiscovery: true, extraArgs: ["--tools", "read", "--approval-mode", "yolo"],
    config: { memory: { backend: "mnemopi" },
      mnemopi: { scoping: "per-project", noEmbeddings: true, autoRecall: false, autoRetain: false, llmMode: "none" } },
    dispose: () => server.stop(true),
  };
}, async ({ root, open }) => {
  const ordinary = [];
  if (!branchProof) {
    for (let index = 0; index < names.length; index++) {
      const session = await open(names[index]);
      session.write("/scope-remember " + markers[index]);
      const remembered = await session.mark("fixture-remembered.json", false);
      assert.equal(remembered.stored, 1, JSON.stringify(remembered));
      await session.close();
    }
    for (let index = 0; index < names.length; index++) {
      const session = await open(names[index]);
      session.write("Read the wallet fixture skill");
      ordinary.push(await session.mark("fixture-ordinary.json", false));
      checkScope(ordinary[index], index);
      assert.ok(reads.at(-1).includes(skillBodies[index]), JSON.stringify(reads));
      await session.close();
    }
  }

  const cli = join(resolve(process.argv[2]), "@oh-my-pi", "pi-coding-agent", "dist", "cli.js");
  const developmentWorker = [process.execPath, "--preload", join(root, "offline.ts"), cli,
    "--model", "fixture/unused", "--tools", "read", "--approval-mode", "yolo", "--no-lsp",
    "--extension", join(root, "scope-probe.ts"), "--extension", extension];
  const config = join(root, "gateway.json");
  writeFileSync(config, JSON.stringify({
    cwd: root, router: [process.execPath, join(repo, "omp", "router.mjs")], worker: developmentWorker,
    ownedConsoleJob: true,
    projects: Object.fromEntries(names.map(name => [name, { cwd: join(root, name), developmentWorker }])),
  }));
  const tokenEnv = { ...process.env, OMP_WORKBENCH_TOKEN: control, OMP_WORKBENCH_SOURCE_TOKEN: source,
    OMP_WORKBENCH_DB: join(root, "scope.sqlite"), OMP_WORKBENCH_PORT: "0", OMP_WORKBENCH_LIMIT: "1",
    OMP_WORKBENCH_LAUNCH: config, OMP_WORKBENCH_NOTIFICATIONS: "off",
    OMP_ROUTER_BUN: process.execPath, OMP_ROUTER_CLI: cli,
    OMP_ROUTER_MODEL: "fixture/unused" };
  const gateway = Bun.spawn([gatewayPath], { cwd: root, env: tokenEnv,
    stdin: "ignore", stdout: "pipe", stderr: "inherit" });
  let receive;
  let live;
  let openTui;
  try {
    const address = await startAddress(gateway);
    receive = async (path, data) => {
      const result = await fetch(address + path, {
        method: data === undefined ? "GET" : "POST",
        headers: { authorization: "Bearer " + control, "content-type": "application/json" },
        ...(data === undefined ? {} : { body: JSON.stringify(data) }), signal: AbortSignal.timeout(5000),
      });
      return { status: result.status, data: (await result.text()) || null };
    };
    if (branchProof) {
      const snapshot = async () => JSON.parse((await receive("/v2/snapshot")).data).tickets;
      const tui = await open(names[0], undefined, { OMP_WORKBENCH_URL: address, OMP_WORKBENCH_TOKEN: control });
      openTui = tui;
      const probe = join(root, names[0], "fixture-ordinary.json");
      const turnFinished = text => until(async () => {
        const latest = existsSync(probe) && await Bun.file(probe).json().catch(() => null);
        return latest?.lastText === text && latest;
      }, "complete fixture turn: " + text.slice(0, 55));
      tui.write("/workbench dispatch hold implement " + branchTask);
      const held = await until(async () => (await snapshot()).find(card => card.text === branchTask), "held ticket");
      live = held.id;
      tui.write("/workbench link " + live);
      await until(async () => (await snapshot()).find(card =>
        card.id === live && card.sessions.some(session => session.id === tui.initial.id)), "owner link");
      tui.write(branchAnchor);
      await turnFinished(branchAnchor);
      tui.keys("\x1b[200~" + acceptedQuote + "\x1b[201~\r");
      const submitted = await turnFinished(acceptedQuote);
      tui.write("/workbench decide wallet-scope");
      const chosen = await until(async () => (await snapshot()).find(card =>
        card.id === live && card.decisionRevision === 1), "explicit owner decision");
      const [source] = chosen.decisions;
      assert.ok(source.quote === acceptedQuote,
        "Captured fixture quote differs from the submitted text (length " + source.quote.length + ")");
      assert.equal(source.sessionId, tui.initial.id);
      assert.equal(source.nodeId, submitted.lastNode);
      tui.write("/fixture-branch");
      assert.deepEqual(await tui.mark("fixture-branched.json", false), { sourceId: tui.initial.id, cancelled: false });
      await until(() => Bun.stripANSI(tui.tail()).includes("Branched to new session"), "native branch input ready");
      // Native branching preloads the anchor text for editing.
      tui.keys("\x15");
      tui.write("/fixture-fork-identity");
      const fork = await tui.mark("fixture-fork.json", false);
      assert.notEqual(fork.id, source.sessionId);
      tui.write(rejectedQuote);
      await turnFinished(rejectedQuote);
      tui.write("/workbench decide wallet-scope");
      await until(() => Bun.stripANSI(tui.tail()).includes("用法 /workbench"), "unlinked fork decision refused");
      tui.write("/workbench new " + decoyTask);
      const decoy = await until(async () => (await snapshot()).find(card => card.text === decoyTask), "distinct ticket");
      await turnFinished(decoyTask);
      tui.write(decoyQuote);
      await turnFinished(decoyQuote);
      tui.write("/workbench decide wallet-scope");
      const separated = await until(async () => (await snapshot()).find(card =>
        card.id === decoy.id && card.decisionRevision === 1), "other ticket decision");
      assert.equal(separated.decisions[0].quote, decoyQuote);
      assert.equal(separated.decisions[0].sessionId, fork.id);
      const original = (await snapshot()).find(card => card.id === live);
      assert.deepEqual(original.decisions, [source]);
      assert.ok(original.sessions.every(session => session.id !== fork.id));
      const resumed = await receive("/v2/tickets/" + live + "/execution-gate", {
        paused: false, revision: original.revision,
      });
      assert.equal(resumed.status, 204, resumed.data);
      const packet = await until(async () => {
        const card = (await snapshot()).find(item => item.id === live);
        if (["failed", "review", "unknown"].includes(card.state) && !branchEvidence.length) {
          throw Error("Worker did not start: " + JSON.stringify({ state: card.state, waiting: card.waiting, modelSeen }));
        }
        return branchEvidence[0];
      }, "Worker launch evidence");
      assert.ok(packet.includes(branchTask) && packet.includes("decisionRevision"));
      assert.ok(!packet.includes(rejectedQuote) && !packet.includes(decoyQuote));
      const context = await until(() => branchContext[0], "Worker's native scoped context result");
      assert.ok(context.includes(source.nodeId) && context.includes(source.sessionId), "context lost the accepted source locator");
      assert.ok(context.includes(source.quote), "context lost the complete accepted quote");
      assert.ok(!context.includes(rejectedQuote) && !context.includes(decoyQuote), "context mixed separate conversation evidence");
      await tui.close();
      openTui = undefined;
      console.log("PASS real OMP branch isolates speculative fork and other-ticket decision, managed context preserves exact owner source");
      return;
    }
    for (let index = 0; index < names.length; index++) {
      const name = names[index];
      const accepted = await receive("/v2/owner/inbox", { eventId: "scope-" + name, kind: "request",
        projectId: name, scope: "implement", text: "Read the wallet fixture skill" });
      assert.equal(accepted.status, 202, accepted.data);
      live = JSON.parse(accepted.data).ticketId;
      const output = join(root, name, "fixture-managed.json");
      const managed = await until(() => existsSync(output) && Bun.file(output).json(), name);
      assert.deepEqual(managed.recalls, ordinary[index].recalls, JSON.stringify({
        ordinaryCwd: ordinary[index].cwd, managedCwd: managed.cwd,
      }));
      checkScope(managed, index);
      assert.deepEqual(managed.tools.filter(tool => !tool.startsWith("workbench_")), ordinary[index].tools);
      assert.ok(managed.tools.includes("workbench_verify"));
      assert.notEqual(managed.sessionId, ordinary[index].sessionId);
      assert.ok(reads.at(-1).includes(skillBodies[index]), JSON.stringify(reads));
      assert.equal((await receive("/v2/tickets/" + live + "/stop", {})).status, 200);
      await until(async () => JSON.parse((await receive("/v2/execution-limit")).data).occupied === 0, "Worker exit");
      live = undefined;
    }
    assert.equal(reads.length, 4);
    console.log("PASS parent and linked Git worktree: native skill text, same-cwd Mnemopi recall, cross-cwd isolation and Gateway-managed parity");
  } finally {
    await openTui?.close().catch(() => {});
    if (live && receive) {
      await receive("/v2/tickets/" + live + "/stop", {}).catch(() => {});
      await until(async () => JSON.parse((await receive("/v2/execution-limit")).data).occupied === 0,
        "fixture Worker cleanup").catch(() => {});
    }
    gateway.kill();
    await gateway.exited;
  }
});

function checkScope(value, index) {
  const expected = names.map((_, item) => item === index);
  assert.ok(value.ui && value.tty);
  assert.equal(value.memory, "mnemopi");
  assert.ok(value.active);
  assert.deepEqual(value.recalls, expected, JSON.stringify(value));
  assert.deepEqual(value.skills, expected, JSON.stringify(value));
}

async function startAddress(child) {
  const reader = child.stdout.getReader();
  const timer = setTimeout(() => { void reader.cancel().catch(() => {}); }, 10_000);
  let text = "";
  const decoder = new TextDecoder();
  try {
    while (!text.includes("\n")) {
      const line = await reader.read();
      if (line.done) break;
      text += decoder.decode(line.value, { stream: true });
    }
  } finally {
    clearTimeout(timer);
    reader.releaseLock();
  }
  const address = /OMP_WORKBENCH_URL=(http:\/\/127\.0\.0\.1:\d+)/.exec(text)?.[1];
  assert.ok(address, text);
  return address;
}

async function until(check, description) {
  for (let tick = 0; tick < 150; tick++) {
    const value = await check();
    if (value) return value;
    await Bun.sleep(100);
  }
  throw Error("Not observed: " + description);
}
