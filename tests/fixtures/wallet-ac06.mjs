// Isolated browser fixture for the synthetic electronic-wallet AC-06 and decisions
// Q2 (warning confirmation), Q6 (latest settings), and Q8 (credit/replay).
// Run with Node 22 and .runtime/node_modules/puppeteer-core. Use --report=SCENARIO
// to emit the basis and browser evidence for one verification report.
import { strict as assert } from "node:assert";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { fileURLToPath, pathToFileURL } from "node:url";

const fixtureVersion = process.argv.find(arg => arg.startsWith("--fixture-version="))?.split("=")[1] ?? "1";
if (!["1", "2"].includes(fixtureVersion)) throw Error("unknown fixture version");
const basis = {
  integration: "wallet-fixture-feature-" + fixtureVersion,
  environment: "wallet-fixture-loopback",
  deployment: "wallet-fixture-service-" + fixtureVersion,
  assets: "wallet-fixture-ui-" + fixtureVersion,
  suite: "wallet-fixture-ac06-1",
  decisionRevision: 1,
};
const scenarios = [
  "current", "missing-credit", "old-deployment", "cached-assets",
  "switch-build", "transient-build", "missing-observation",
];

const pageHtml = "<!doctype html><meta charset='utf-8'><title>Synthetic wallet</title>" +
  ["order", "confirm", "strict", "warn", "settle", "prepay", "discount", "replay", "conflict"]
    .map(key => '<button type="button" data-action="' + key + '">' + key + "</button>").join("") +
  '<pre id="result" data-sequence="0"></pre><script src="/wallet.js"></script>';

function wallet(missingCredit) {
  const balances = { prepay: 400, discount: 50 };
  const held = { prepay: 0, discount: 0 };
  const amounts = { prepay: 500, discount: 100 };
  const ledger = [];
  const credits = new Map();
  let order = false;
  let warned = false;
  let strict = false;
  let draft = false;

  function credit(id, account, details) {
    const fingerprint = JSON.stringify([account, details]);
    if (credits.has(id)) return credits.get(id) === fingerprint ? "replayed" : "credit-conflict";
    const total = details.reduce((sum, detail) => sum + detail, 0);
    credits.set(id, fingerprint);
    if (!missingCredit || account !== "prepay") balances[account] += total;
    ledger.push({ kind: "credit", account, amount: total });
    return "credited";
  }

  function action(command) {
    switch (command) {
      case "order":
        // The original quote exceeds both balances in the synthetic warning mode.
        warned = true;
        return "warning";
      case "confirm":
        if (!warned || strict) return "blocked";
        order = true;
        draft = true;
        Object.assign(held, amounts);
        return "held";
      case "strict":
        strict = true;
        return "strict";
      case "warn":
        strict = false;
        warned = false;
        return "warn";
      case "settle":
        if (!draft) return "no-draft";
        if (strict && Object.keys(held).some(account => balances[account] < held[account])) return "shortfall";
        for (const account of Object.keys(held)) {
          balances[account] -= held[account];
          ledger.push({ kind: "settlement", account, amount: -held[account] });
          held[account] = 0;
        }
        draft = false;
        return "settled";
      case "prepay":
      case "replay":
        return credit("ac06-prepay", "prepay", [60, 40]);
      case "discount":
        return credit("ac06-discount", "discount", [20, 30]);
      case "conflict":
        return credit("ac06-prepay", "prepay", [60, 41]);
      default:
        return "unknown";
    }
  }
  return command => ({ status: action(command), balances, held, ledger, order, draft });
}

async function serve(scenario) {
  let deployment = scenario === "old-deployment" ? "wallet-fixture-service-0" : basis.deployment;
  const assets = scenario === "cached-assets" ? "wallet-fixture-ui-0" : basis.assets;
  const switchedDeployment = "wallet-fixture-service-" + (Number(fixtureVersion) + 1);
  const perform = wallet(scenario === "missing-credit");
  const script = [
    "window.walletAsset = " + JSON.stringify(assets) + ";",
    "const result = document.querySelector('#result');",
    "for (const button of document.querySelectorAll('[data-action]')) {",
    "  button.onclick = async () => {",
    "    const response = await fetch('/action/' + button.dataset.action, {method:'POST'});",
    "    result.textContent = await response.text();",
    "    result.dataset.sequence = Number(result.dataset.sequence) + 1;",
    "  };",
    "}",
  ].join("\n");
  const server = createServer((request, response) => {
    response.setHeader("Cache-Control", "no-store");
    if (request.method === "GET" && request.url === "/") {
      response.setHeader("Content-Security-Policy", "default-src 'self'; frame-ancestors 'none'");
      return response.writeHead(200, { "Content-Type": "text/html; charset=utf-8" }).end(pageHtml);
    }
    if (request.method === "GET" && request.url === "/wallet.js") {
      return response.writeHead(200, { "Content-Type": "text/javascript" }).end(script);
    }
    if (request.method === "GET" && request.url === "/version") {
      const { integration, environment } = basis;
      return response.writeHead(200, { "Content-Type": "application/json" })
        .end(JSON.stringify({ integration, environment, deployment }));
    }
    if (request.method === "POST" && request.url.startsWith("/action/")) {
      const command = request.url.slice("/action/".length);
      if (scenario === "switch-build" && command === "prepay") deployment = switchedDeployment;
      const servedBy = scenario === "transient-build" && command === "prepay"
        ? switchedDeployment
        : deployment;
      const { integration, environment } = basis;
      return response.writeHead(200, { "Content-Type": "application/json" })
        .end(JSON.stringify({
          state: perform(command), service: { integration, environment, deployment: servedBy },
        }));
    }
    response.writeHead(404).end();
  });
  await new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolve);
  });
  return { origin: "http://127.0.0.1:" + server.address().port, close: () => server.close() };
}

async function browserReport(browser, scenario) {
  const server = await serve(scenario);
  const page = await browser.newPage();
  try {
    await page.setRequestInterception(true);
    page.on("request", request => {
      if (new URL(request.url()).origin === server.origin) void request.continue();
      else void request.abort();
    });
    await page.goto(server.origin);
    const observe = () => page.evaluate(async suite => {
      const service = await fetch("/version").then(response => response.json());
      return { ...service, assets: window.walletAsset, suite };
    }, basis.suite);
    const before = await observe();
    const observations = [];
    const click = async action => {
      const sequence = await page.$eval("#result", node => node.dataset.sequence);
      await page.click('[data-action="' + action + '"]');
      await page.waitForFunction(last => document.querySelector("#result").dataset.sequence !== last, {}, sequence);
      const { state, service } = await page.$eval("#result", node => JSON.parse(node.textContent));
      observations.push({ ...service, assets: await page.evaluate(() => window.walletAsset), suite: basis.suite });
      return state;
    };

    const cases = [];
    const capture = async (id, verify) => {
      const start = observations.length;
      let verdict = "pass";
      let details;
      try {
        await verify();
      } catch (error) {
        // Unexpected browser failures leave missing evidence. Only comparison
        // against the independently chosen case assertions is a product defect.
        verdict = error.code === "ERR_ASSERTION" ? "defect" : "inconclusive";
        details = String(error.message ?? error).slice(0, 1200);
      }
      const mismatchedAction = observations.slice(start).find(observation =>
        Object.keys(observation).some(key => observation[key] !== basis[key]));
      cases.push({ id, target: mismatchedAction ?? await observe(), verdict, details });
    };

    await capture("AC-06/Q2-warning", async () => {
      const notice = await click("order");
      assert.equal(notice.status, "warning");
      assert.equal(notice.order, false);
      assert.deepEqual(notice.held, { prepay: 0, discount: 0 });
      await click("strict");
      const blocked = await click("confirm");
      assert.equal(blocked.status, "blocked");
      assert.equal(blocked.order, false);
      assert.deepEqual(blocked.held, { prepay: 0, discount: 0 });
      await click("warn");
      await click("order");
      const confirmed = await click("confirm");
      assert.equal(confirmed.status, "held");
      assert.deepEqual(confirmed.held, { prepay: 500, discount: 100 });
    });

    await capture("AC-06/Q6-current-settings", async () => {
      await click("strict");
      const blocked = await click("settle");
      assert.equal(blocked.status, "shortfall");
      assert.equal(blocked.draft, true);
      assert.deepEqual(blocked.balances, { prepay: 400, discount: 50 });
      assert.deepEqual(blocked.held, { prepay: 500, discount: 100 });
      assert.deepEqual(blocked.ledger, []);
    });

    await capture("AC-06/Q8-credit-and-retry", async () => {
      await click("prepay");
      const credited = await click("discount");
      assert.deepEqual(credited.balances, { prepay: 500, discount: 100 });
      assert.deepEqual(credited.held, { prepay: 500, discount: 100 });
      assert.deepEqual(credited.ledger, [
        { kind: "credit", account: "prepay", amount: 100 },
        { kind: "credit", account: "discount", amount: 50 },
      ]);
      const settled = await click("settle");
      assert.equal(settled.status, "settled");
      assert.equal(settled.draft, false);
      assert.deepEqual(settled.balances, { prepay: 0, discount: 0 });
      assert.deepEqual(settled.held, { prepay: 0, discount: 0 });
      assert.deepEqual(settled.ledger.slice(2), [
        { kind: "settlement", account: "prepay", amount: -500 },
        { kind: "settlement", account: "discount", amount: -100 },
      ]);
      const replayed = await click("replay");
      const conflicting = await click("conflict");
      assert.equal(replayed.status, "replayed");
      assert.equal(conflicting.status, "credit-conflict");
      for (const subsequent of [replayed, conflicting]) {
        assert.deepEqual(subsequent.balances, settled.balances);
        assert.deepEqual(subsequent.ledger, settled.ledger);
      }
    });
    return { before, after: scenario === "missing-observation" ? null : await observe(), cases };
  } finally {
    await page.close();
    server.close();
  }
}

function assertFixtureReports(reports) {
  const [current, defect, old, cached, changed, transient, missing] = reports;
  assert.deepEqual(current.cases.map(item => item.verdict), ["pass", "pass", "pass"]);
  assert.deepEqual(defect.cases.map(item => item.verdict), ["pass", "pass", "defect"]);
  assert.notEqual(old.before.deployment, basis.deployment);
  assert.equal(cached.before.deployment, basis.deployment);
  assert.notEqual(cached.before.assets, basis.assets);
  assert.equal(changed.before.deployment, basis.deployment);
  assert.notEqual(changed.after.deployment, basis.deployment);
  assert.notEqual(changed.cases.at(-1).target.deployment, basis.deployment);
  assert.deepEqual(transient.before, transient.after);
  assert.notEqual(transient.cases.at(-1).target.deployment, basis.deployment);
  assert.equal(missing.after, null);
}

const scenario = process.argv.find(arg => arg.startsWith("--report="))?.split("=")[1];
if (scenario !== undefined && !scenarios.includes(scenario)) throw Error("unknown fixture scenario");
const runtime = createRequire(fileURLToPath(new URL("../../.runtime/package.json", import.meta.url)));
const { default: puppeteer } = await import(pathToFileURL(runtime.resolve("puppeteer-core")));
const browser = await puppeteer.launch({
  executablePath: process.env.CHROME_PATH || "C:/Program Files/Google/Chrome/Application/chrome.exe",
  headless: true,
  pipe: true,
  args: ["--disable-background-networking", "--no-first-run"],
});
try {
  if (scenario !== undefined) {
    console.log(JSON.stringify({ basis, report: await browserReport(browser, scenario) }));
  } else {
    const reports = [];
    for (const item of scenarios) reports.push(await browserReport(browser, item));
    assertFixtureReports(reports);
    console.log("PASS wallet AC-06 browser fixture, missing credit, stale service/assets, mid-run switch and missing observation");
  }
} finally {
  await browser.close();
}
