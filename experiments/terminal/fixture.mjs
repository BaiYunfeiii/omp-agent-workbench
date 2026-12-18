// Windows-only. The harness owns independent terminals, as a terminal host would.
import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

export async function withTerminals(script, setup, test) {
  const modules = resolve(process.argv[2] ?? "node_modules");
  if (process.argv[3] !== "--host") {
    const temp = resolve(tmpdir());
    const root = mkdtempSync(join(temp, "omp-tty-"));
    const env = Object.fromEntries(Object.entries(process.env).filter(([k]) =>
      /^(path|pathext|systemroot|systemdrive|windir|comspec|temp|tmp)$/i.test(k)));
    Object.assign(env, {
      OMP_FIXTURE_ROOT: root, HOME: root, USERPROFILE: root, APPDATA: root, LOCALAPPDATA: root,
      PI_CODING_AGENT_DIR: join(root, "agent"), OMP_DAEMON_DIR: join(root, "daemon"),
      OMP_DAEMON_IDLE_EXIT_GRACE_MS: "250", PI_NOTIFICATIONS: "off",
      HTTP_PROXY: "http://127.0.0.1:1", HTTPS_PROXY: "http://127.0.0.1:1", NO_PROXY: "127.0.0.1",
      TERM: "xterm-256color", GIT_CONFIG_NOSYSTEM: "1", GIT_CONFIG_GLOBAL: join(root, "no-git-config"),
    });
    try {
      process.exitCode = await Bun.spawn([process.execPath, script, modules, "--host", ...process.argv.slice(3)], {
        cwd: root, env, stdout: "inherit", stderr: "inherit",
      }).exited;
    } finally {
      assert.ok(dirname(root) === temp && basename(root).startsWith("omp-tty-"));
      rmSync(root, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 });
    }
  } else {
    const root = process.env.OMP_FIXTURE_ROOT;
    assert.equal(root, process.cwd());
    const pkg = join(modules, "@oh-my-pi");
    const { PtySession } = await import(pathToFileURL(join(pkg, "pi-natives/native/index.js")).href);
    const cli = join(pkg, "pi-coding-agent/dist/cli.js");
    const agent = process.env.PI_CODING_AGENT_DIR;
    mkdirSync(agent);
    const options = await setup(root);
    const {extension, origin, dispose, ask, extraExtensions = [], extraArgs = [], config = {},
      nativeDiscovery = false} = typeof options === "string" ? {extension:options} : options;
    if (origin) assert.match(origin, /^http:\/\/127\.0\.0\.1:\d+$/);
    writeFileSync(join(agent, "config.yml"), JSON.stringify({
      startup: { setupWizard: false, checkUpdate: false }, update: { auto: false }, task: { crossInstance: false },
      composer: { predictions: false }, spelling: { autocomplete: "off" },
      ...(ask ? {ask: {timeout: ask.timeout, notify: "off"}} : {}),
      ...config,
    }));
    writeFileSync(join(agent, "models.yml"), JSON.stringify({ providers: {
      fixture: { api: "openai-completions", baseUrl: (origin ?? "http://127.0.0.1:1") + "/v1", apiKey: "local",
        models: [{ id: "unused", name: "Unused", reasoning: false, input: options.vision ? ["text","image"] : ["text"], contextWindow: 64000, maxTokens: 2048 }] },
    }}));
    const guard = join(root, "offline.ts");
    writeFileSync(guard, `
      const send = globalThis.fetch;
      globalThis.fetch = (input, init) => {
        const target = new URL(input.url ?? input).origin;
        if (target !== ${JSON.stringify(origin)} &&
            !(target === process.env.OMP_WORKBENCH_URL && new URL(target).hostname === "127.0.0.1"))
          throw Error("network disabled outside the terminal fixture");
        return send(input, init);
      };`);
    const terminals = [];
    async function open(name, resume, env = {}) {
      const cwd = join(root, name);
      mkdirSync(cwd, {recursive:true});
      const ready = join(cwd,"ready");
      const previous = existsSync(ready) ? readFileSync(ready,"utf8") : undefined;
      const tty = new PtySession();
      let tail = "", ended;
      const exit = tty.startArgv({ application: process.execPath, cwd, cols: 110, rows: 36, timeoutMs: 90000,
        env: { ...process.env, ...env },
        args: ["--preload", guard, cli,
          ...(origin ? (nativeDiscovery ? [] : ["--tools", ask ? "ask" : "write"]) : ["--offline"]),
          ...(process.argv.includes("--external-chat") ? [] : ["--no-title"]), ...(!nativeDiscovery ? ["--no-skills", "--no-rules", "--no-context-files"] : []), "--no-lsp",
          "--model", "fixture/unused", "--extension", extension,
          ...extraExtensions.flatMap(path => ["--extension", path]), ...extraArgs,
          ...(resume ? ["--resume",resume] : [])],
      }, (error, text) => { tail = (tail + (error || text)).slice(-64000); }).then(r => ended = r);
      terminals.push({ tty, exit });
      async function mark(key, requireTui = true) {
        const file = join(cwd, key);
        for (let i = 0; i < 300; i++) {
          const text = existsSync(file) && readFileSync(file,"utf8");
          if (text && (key !== "ready" || text !== previous)) {
            const value = JSON.parse(text);
            if (requireTui) assert.ok(value.tty && value.ui && value.id);
            return value;
          }
          if (ended) break;
          await Bun.sleep(100);
        }
        throw Error(name + " missing " + key + " " + JSON.stringify({ended,tail}));
      }
      const initial = await mark("ready");
      if (resume) assert.equal(initial.id,resume,"unexpected session fork");
      await Bun.sleep(600);
      return {
        initial, mark, tail: () => tail, write: text => tty.write(text + "\r"),
        keys: text => tty.write(text),
        async close() {
          tty.write("/quit\r");
          const result = await exit;
          assert.equal(result.exitCode, 0, JSON.stringify(result));
          assert.ok(!result.timedOut && !result.cancelled);
        },
        async crash() {
          tty.kill();
          const result = await exit;
          assert.ok(!result.timedOut && (result.cancelled || result.exitCode !== 0));
        },
      };
    }
    try {
      await test({root, open});
    } finally {
      for (const {tty} of terminals) if (tty.pid()) tty.kill();
      await Promise.allSettled(terminals.map(t => t.exit));
      await dispose?.();
    }
  }
}
