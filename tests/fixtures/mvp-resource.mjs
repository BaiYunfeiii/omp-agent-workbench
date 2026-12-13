// Matched real OMP ConPTY workload, with either ordinary or workbench-associated startup.
import assert from "node:assert/strict";
import { existsSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { withTerminals } from "../../experiments/terminal/fixture.mjs";

const exchange = resolve(process.argv.find(arg => arg.startsWith("--exchange=")).slice(11));
const settings = JSON.parse(readFileSync(join(exchange, "settings.json"), "utf8"));
const extension = resolve(import.meta.dir, "../../omp/workbench.ts");
const headers = { "content-type": "text/event-stream" };
const form = "<form><label>Fixture resource choice<input name='choice' type='text'></label></form>";

function mark(name, value = true) {
  const path = join(exchange, name + ".json");
  writeFileSync(path + ".tmp", JSON.stringify(value));
  renameSync(path + ".tmp", path);
}

async function until(predicate, description, terminal) {
  for (let count = 0; count < 300; count++) {
    if (predicate()) return;
    await Bun.sleep(75);
  }
  throw new Error(`${description}\n${terminal ? Bun.stripANSI(terminal.tail()).slice(-1600) : ""}`);
}

function chunk(delta, finish = null) {
  return `data: ${JSON.stringify({
    id: "resource-fixture", model: "unused", object: "chat.completion.chunk", created: 1,
    choices: [{ index: 0, delta, finish_reason: finish }],
  })}\n\n`;
}

function completion(delta, finish = "stop") {
  return new Response(chunk({ role: "assistant" }) + chunk(delta) + chunk({}, finish) + "data: [DONE]\n\n", { headers });
}

function stream() {
  const encoder = new TextEncoder();
  return new Response(new ReadableStream({
    async start(controller) {
      const write = text => controller.enqueue(encoder.encode(text));
      write(chunk({ role: "assistant" }));
      mark("stream-open");
      for (let tick = 0; tick < (settings.phaseSeconds + 2) * 10; tick++) {
        write(chunk({ content: `Synthetic progress ${String(tick).padStart(3, "0")}. ` }));
        await Bun.sleep(100);
      }
      write(chunk({ content: "Fixture stream completed." }) + chunk({}, "stop") + "data: [DONE]\n\n");
      controller.close();
    },
  }), { headers });
}

await withTerminals(import.meta.path, root => {
  const probe = join(root, "resource-probe.ts");
  writeFileSync(probe, `
    import {writeFileSync} from "node:fs";
    export default function resourceProbe(pi) {
      pi.on("session_start", (_,ctx) => writeFileSync("ready", JSON.stringify({
        ui:ctx.hasUI, tty:!!process.stdin.isTTY, id:ctx.sessionManager.getSessionId(),
      })));
    }
  `);
  const model = Bun.serve({ hostname: "127.0.0.1", port: 0, async fetch(request) {
    if (new URL(request.url).pathname !== "/v1/chat/completions") return new Response(null, { status: 404 });
    const data = await request.json();
    const latest = data.messages.at(-1);
    const text = JSON.stringify(latest.content);
    if (latest.role === "user" && text.includes("resource-fixture-stream")) return stream();
    if (latest.role === "user" && text.includes("resource-fixture-wait")) {
      return completion({ tool_calls: [{ index: 0, id: "resource-wait", type: "function",
        function: { name: "ask", arguments: JSON.stringify({ html: form }) } }] }, "tool_calls");
    }
    if (latest.role === "tool" && text.includes("resource-fixture-answer")) mark("answered");
    return completion({ content: "Resource fixture completed." });
  } });
  return {
    extension: probe, extraExtensions: settings.address ? [extension] : [],
    origin: model.url.origin, ask: { timeout: 30 }, dispose: () => model.stop(true),
  };
}, async ({ open }) => {
  const env = settings.address ? { OMP_WORKBENCH_URL: settings.address, OMP_WORKBENCH_TOKEN: settings.token } : {};
  const terminal = await open("project", undefined, env);
  assert.ok(terminal.initial.tty && terminal.initial.ui);
  if (settings.address) terminal.write("/workbench new 合成资源对照 · 原生交互");
  mark("native-ready", { sessionId: terminal.initial.id });
  await until(() => existsSync(join(exchange, "start-stream")), "missing stream signal");
  terminal.write("resource-fixture-stream");
  await until(() => /Fixture\s+stream\s+completed\./.test(Bun.stripANSI(terminal.tail())), "stream output missing", terminal);
  mark("stream-end");
  await until(() => existsSync(join(exchange, "start-wait")), "missing wait signal");
  terminal.write("resource-fixture-wait");
  await until(() => Bun.stripANSI(terminal.tail()).includes("Fixture resource choice"), "native ask did not render", terminal);
  mark("native-wait");
  await until(() => existsSync(join(exchange, "finish")), "missing finish signal");
  terminal.keys("resource-fixture-answer");
  await Bun.sleep(170);
  terminal.keys("\t");
  await Bun.sleep(170);
  terminal.keys("\r");
  await until(() => existsSync(join(exchange, "answered.json")), "native ask was not answered", terminal);
  await Bun.sleep(400);
  await terminal.close();
  mark("native-closed");
}).catch(error => {
  mark("failure", String(error));
  throw error;
});
