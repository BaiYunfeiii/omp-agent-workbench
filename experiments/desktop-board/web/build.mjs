// Bundle only this fixture. The installed workbench and its assets stay untouched.
import { mkdir, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { build } from "vite";

const root = import.meta.dirname;
const out = resolve(root, "../../../.runtime/gui-lab");
const result = await build({
  root, configFile: false, envFile: false, mode: "production", logLevel: "error",
  define: { "process.env.NODE_ENV": JSON.stringify("production") },
  build: {
    write: false,
    lib: { entry: join(root, "main.jsx"), name: "BoardDemo", formats: ["iife"] },
  },
});
const outputs = [result].flat().flatMap(bundle => bundle.output);
const code = outputs.find(file => file.isEntry)?.code;
const css = outputs.find(file => file.fileName.endsWith(".css"))?.source;
if (outputs.length !== 2 || !code || !css) throw Error("Expected one script and one stylesheet");

const html = `<!doctype html><html lang="zh-CN">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'">
<title>OMP 工作台</title>
<style>${css}</style>
<div id="root"></div>
<script>${code.replaceAll(/<\/script/gi, "<\\/script")}</script></html>`;
await mkdir(out, { recursive: true });
await writeFile(join(out, "board.html"), html);
console.log("Built offline React board at .runtime/gui-lab/board.html", Buffer.byteLength(html), "bytes");
