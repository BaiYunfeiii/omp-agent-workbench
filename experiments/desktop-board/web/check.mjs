import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { chromium } from "playwright-core";

const out = resolve(import.meta.dirname, "../../../.runtime/gui-lab");
const board = pathToFileURL(join(out, "board.html")).href;
const fixture = JSON.parse(await readFile(new URL("../board.json", import.meta.url)));
const laneIds = rows => fixture.columns.map((_, i) => rows.filter(t => t.col === i).map(t => t.id));
const initial = laneIds(fixture.tickets);
const browser = await chromium.launch({
  executablePath: process.env.CHROME_PATH || "C:/Program Files/Google/Chrome/Application/chrome.exe",
  headless: true, chromiumSandbox: true,
});
try {
  const page = await browser.newPage({
    viewport: { width: 1366, height: 768 }, offline: true, serviceWorkers: "block",
  });
  page.setDefaultTimeout(5000);
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  page.on("console", entry => { if (entry.type() === "error") errors.push(entry.text()); });
  page.on("request", request => { if (!request.url().startsWith(board)) errors.push(request.url()); });
  const click = name => page.getByRole("button", { name, exact: true }).click();
  const card = id => page.locator('[data-ticket="' + id + '"]');
  const tag = (id, name) => card(id).getByRole("button", { name, exact: true }).click();
  const ids = () => page.locator("article").evaluateAll(nodes => nodes.map(n => n.dataset.ticket));
  const counts = () => page.locator("section .badge, .waiting-count").allTextContents();
  const lanes = page.locator(".cards");
  const visible = () => lanes.evaluateAll(lists => lists.map(list => {
    const viewport = list.getBoundingClientRect();
    return [...list.querySelectorAll("article")].filter(card => {
      const rect = card.getBoundingClientRect();
      return rect.top >= viewport.top && rect.bottom <= viewport.bottom;
    }).map(card => card.dataset.ticket);
  }));
  const checkDesktop = async note => {
    assert.ok(await page.evaluate(() => document.documentElement.scrollHeight <= innerHeight &&
      document.documentElement.scrollWidth <= innerWidth), note);
    assert.ok(await lanes.evaluateAll(lists => lists.every(list => list.scrollWidth <= list.clientWidth)), note);
  };
  const escape = () => page.keyboard.press("Escape");
  // Headless Chrome keeps the document visible on CDP minimize. Exercise the
  // listener deterministically here. Actual window behavior needs a desktop run.
  const hide = hidden => page.evaluate(hidden => {
    Object.defineProperty(document, "hidden", { configurable: true, value: hidden });
    document.dispatchEvent(new Event("visibilitychange"));
  }, hidden);
  const dialog = page.locator("dialog");
  const number = text => page.locator(".number", { hasText: text }).waitFor({ state: "attached" });
  await page.clock.install({ time: new Date("2026-12-13T00:00:00Z") });
  await page.clock.pauseAt(new Date("2026-12-13T00:00:05Z"));
  await page.goto(board);
  await number("01 / 09");
  assert.equal(await page.title(), "OMP 工作台");
  assert.equal(await dialog.count(), 0);
  assert.deepEqual(await ids(), initial.flat());
  assert.deepEqual(await page.locator("section").evaluateAll(nodes => nodes.map(n => n.ariaLabel)),
    ["待我处理", "进行中", "已交付"]);
  assert.deepEqual(await counts(), ["5", "10", "5 件等待", "5"]);
  assert.equal(await page.locator(".note").innerText(), "5 件待我处理");
  assert.equal(await page.locator("article .count svg").count(), 20);
  assert.equal(await page.locator("header button svg").count(), 3);
  assert.ok(await page.locator("article").evaluateAll(cards => cards.every(card =>
    card.offsetHeight === (card.dataset.ticket === "T03" ? 118 : 104))));
  const checkStack = async () => {
    assert.ok(await card("T03").evaluate(node => {
      const rect = sel => node.querySelector(sel).getBoundingClientRect();
      const box = node.getBoundingClientRect();
      const rows = [".open", ".topics", ".session-states", ".meta"].filter(sel => node.querySelector(sel)).map(rect);
      return rows.every((r, i) => (!i || rows[i-1].bottom <= r.top) &&
        r.left >= box.left && r.right <= box.right && r.bottom <= box.bottom) &&
        rect(".running").top === rect(".ci").top && node.scrollWidth <= node.clientWidth;
    }), "T03 keeps topics, progress and tags on separate lines within the card");
  };
  await checkStack();
  await page.screenshot({ path: join(out, "react.png") });
  const firstCard = await card("T03").boundingBox();
  await page.screenshot({ path: join(out, "react-parallel-card.png"), clip: {
    x: firstCard.x - 8, y: firstCard.y - 8, width: firstCard.width + 16, height: firstCard.height + 16,
  }});
  await checkDesktop("initial frame");
  const firstPage = initial.map(group => group.slice(0, 5));
  assert.deepEqual(await visible(), firstPage);
  await lanes.nth(1).locator("article").last().scrollIntoViewIfNeeded();
  assert.deepEqual(await visible(), [initial[0], initial[1].slice(5), initial[2]]);
  await click("重置");
  assert.deepEqual(await visible(), firstPage);
  console.log("PASS Chrome", browser.version(), "15 full cards at 1366×768, 5 more by scrolling, reset to top");

  await page.setViewportSize({ width: 1920, height: 1080 });
  await checkDesktop("full HD");
  for (const selector of [".toolbar", "main"]) {
    const box = await page.locator(selector).boundingBox();
    assert.equal(box.width, 1392);
    assert.equal(box.x, (1920 - box.width) / 2);
  }
  await page.screenshot({ path: join(out, "react-1920.png") });
  await page.setViewportSize({ width: 1366, height: 768 });
  await tag("T01", "ID-001");
  assert.deepEqual(await ids(), ["T01", "T10", "T16"]);
  assert.deepEqual(await counts(), ["1", "1", "1"]);
  assert.equal(await page.locator(".waiting-count").count(), 0);
  assert.equal(await page.locator(".note").innerText(), "筛选结果 · 1 件待我处理");
  await tag("T01", "订单");
  assert.deepEqual(await ids(), ["T01"]);
  assert.deepEqual(await page.locator(".empty").allTextContents(), ["暂无匹配的工作", "暂无匹配的工作"]);
  await page.locator(".filters").getByText("ID-001").click();
  assert.deepEqual(await ids(), ["T01", "T12"]);
  assert.deepEqual(await counts(), ["1", "1", "1 件等待", "0"]);
  await click("清空");
  assert.equal((await ids()).length, 20);
  assert.equal(await page.locator(".empty").count(), 0);

  const session = id => dialog.locator('[data-session="' + id + '"]');
  const order = [fixture.tickets.find(ticket => ticket.id === "T01")];
  for (const { updates } of fixture.frames) {
    order.push({ ...order.at(-1), ...updates.find(update => update.id === "T01") });
  }
  const checkSession = async (ticket, viewed = ticket.session) => {
    const entry = ticket.sessions.find(record => record.id === viewed);
    assert.equal(await dialog.locator('[aria-current="true"]').getAttribute("data-session"), ticket.session);
    assert.equal(await dialog.locator('[aria-pressed="true"]').getAttribute("data-session"), viewed);
    assert.equal(await dialog.locator(".history-title .badge").innerText(), String(ticket.sessions.length));
    assert.equal(await dialog.locator(".target").innerText(), [fixture.columns[ticket.col].label,
      "会话 " + ticket.session, ticket.question].filter(Boolean).join(" · "));
    assert.equal(await dialog.locator(".next button").innerText(),
      ticket.question ? "去会话 " + ticket.session : "看 " + ticket.session + " 的记录");
    if (entry.kind === "fork") assert.match(await dialog.locator(".record-title").innerText(), /分叉记录 · 只读/);
    assert.equal(await dialog.locator("#record h4").innerText(), "会话 " + viewed + " · " + entry.title);
    assert.equal(await dialog.locator("#record p").innerText(), entry.summary);
    const notes = entry.notes.flat();
    if (ticket.session === viewed) notes.push("最新进展", ticket.detail);
    assert.deepEqual(await dialog.locator("#record dt, #record dd").allTextContents(), notes);
    assert.ok(await dialog.evaluate(node => node.scrollWidth <= node.clientWidth));
  };
  const capture = name => page.screenshot({ path: join(out, "react-" + name + ".png") });
  const parallel = fixture.tickets.find(ticket => ticket.id === "T03");
  assert.equal(initial[0][0], parallel.id);
  const [p1, p2, p3, p4] = parallel.sessions;
  const checkParallel = async remaining => {
    const parent = card(parallel.id);
    const n = remaining.length;
    assert.equal(await parent.count(), 1);
    assert.equal(await parent.locator(".count").innerText(), "4 会话");
    assert.equal(await parent.locator(".status").count(), 0);
    assert.doesNotMatch(await parent.innerText(), /等你回复/);
    assert.deepEqual(await parent.locator(".topics").allTextContents(), n ? [remaining.map(e => e.topic).join("、")] : []);
    assert.equal(await parent.locator(".running").innerText(), 3 - n + " 执行中");
    assert.equal(await parent.locator(".ci").innerText(), "1 等 CI");
    await checkStack();
    assert.equal(await lanes.nth(n ? 0 : 1).locator('[data-ticket="T03"]').count(), 1);
    assert.deepEqual(await dialog.locator(".parallel-group h3").allTextContents(),
      n ? ["等你回复 " + n, "其他会话 " + (4 - n)] : ["全部会话 4"]);
    assert.equal(await dialog.locator(".next, .session-tree, input, textarea").count(), 0);
    for (const entry of parallel.sessions) {
      const answered = entry.status === "reply" && !remaining.includes(entry);
      const row = session(entry.id);
      assert.equal(await row.getAttribute("data-status"), answered ? "running" : entry.status);
      assert.equal(await row.locator("p").innerText(), answered ? entry.afterReply : entry.summary);
      assert.equal(await row.locator("button").innerText(), remaining.includes(entry) ? "去会话 " + entry.id : "查看");
    }
    assert.ok(await dialog.evaluate(node => node.scrollWidth <= node.clientWidth));
  };
  const checkTerminal = async (entry, answered = false) => {
    const text = await dialog.locator(".terminal").innerText();
    assert.ok(text.includes("会话 " + entry.id + " · " + entry.title));
    assert.ok(text.includes(answered ? entry.afterReply : entry.summary));
    for (const note of entry.notes.flat()) assert.equal(text.includes(note), !answered);
    if (entry.question) assert.equal(text.includes(entry.question), !answered);
    assert.equal(await dialog.getByRole("button", { name: "模拟已回复" }).count(),
      entry.status === "reply" && !answered ? 1 : 0);
    assert.equal(await dialog.locator("input, textarea").count(), 0);
  };
  for (const [first, second] of [[p1, p2], [p2, p1]]) {
    await click(parallel.title);
    await checkParallel([p1, p2]);
    if (first === p1) {
      await capture("parallel");
      await dialog.screenshot({ path: join(out, "react-parallel-detail.png") });
      for (const entry of [p3, p4]) {
        await click("查看会话 " + entry.id);
        await checkTerminal(entry);
        await escape();
      }
    }
    await click("去会话 " + first.id);
    await checkTerminal(first);
    await capture("parallel-" + first.id);
    await click("模拟已回复");
    await checkParallel([second]);
    if (first === p1) await capture("parallel-one");
    await click("查看会话 " + first.id);
    await checkTerminal(first, true);
    await click("返回详情");
    await click("关闭");
    assert.deepEqual(await counts(), ["5", "10", "5 件等待", "5"]);
    await tag(parallel.id, "ID-014");
    await click("自动演示");
    await page.clock.fastForward(12000);
    await number("05 / 09");
    await click(parallel.title);
    await checkParallel([second]);
    await click("去会话 " + second.id);
    await checkTerminal(second);
    await click("模拟已回复");
    await checkParallel([]);
    await click("关闭");
    assert.deepEqual(await counts(), ["0", "1", "0"]);
    assert.equal(await page.locator(".note").innerText(), "筛选结果 · 0 件待我处理");
    await page.clock.fastForward(15000);
    await number("01 / 09");
    await click("暂停");
    await click("清空");
    assert.deepEqual(await counts(), ["4", "11", "5 件等待", "5"]);
    assert.equal(await page.locator(".note").innerText(), "4 件待我处理");
    await click(parallel.title);
    await checkParallel([]);
    if (first === p1) await capture("parallel-running");
    await escape();
    await click("重置");
    assert.deepEqual(await ids(), initial.flat());
    assert.equal(await page.locator(".note").innerText(), "5 件待我处理");
  }
  console.log("PASS parallel replies in either order, isolated progress and CI, filtered playback, loop, reset");

  await click("自动演示");
  await click("订单取消时限");
  await checkSession(order[0]);
  assert.match(await session("C").innerText(), /尚未接手/);
  assert.match(await session("B").innerText(), /从 A 分叉 · Fork/);
  await capture("sessions");
  await session("C").click();
  await checkSession(order[0], "C");
  await session("B").click();
  await checkSession(order[0], "B");
  await click("去会话 A");
  assert.match(await dialog.locator(".terminal").innerText(), /会话 A\s+Q2 · v3/);
  await click("返回详情");
  await session("B").click();
  await click("演示交接 →");
  await page.clock.fastForward(6000);
  await number("02 / 09");
  await checkSession(order[1]);
  assert.match(await session("C").innerText(), /由 A 交接 · Handover/);
  assert.equal(await dialog.locator(".history-title button").count(), 0);
  await session("A").click();
  await checkSession(order[1], "A");
  await click("关闭");
  await click("自动演示");
  await click("订单取消时限");
  await session("B").click();
  await page.clock.fastForward(3000);
  await number("03 / 09");
  await checkSession(order[2], "B");
  await click("看 C 的记录");
  await page.clock.fastForward(12000);
  await number("07 / 09");
  assert.match(await dialog.locator(".terminal").innerText(), /会话 C/);
  assert.equal(await dialog.locator(".stale").count(), 1);
  await escape();
  await checkSession(order[6]);
  assert.match(await session("D").innerText(), /由 C 交接 · Handover/);
  await capture("retest");
  await session("C").click();
  await checkSession(order[6], "C");
  await page.clock.fastForward(9000);
  await number("01 / 09");
  await checkSession(order[0]);
  assert.equal(await session("D").count(), 0);
  await click("关闭");
  await click("重置");
  console.log("PASS pending, fork, handover, current destination, stale C preview, D retest, loop to A");

  await click("自动演示");
  await tag("T01", "订单");
  // The card's title button extends over the progress text.
  const progress = await card("T01").locator("p").boundingBox();
  await page.mouse.click(progress.x + 8, progress.y + 8);
  assert.match(await dialog.innerText(), /会话 A · Q2 · v3/);
  await click("去会话 A");
  assert.match(await dialog.innerText(), /会话 A/);
  await page.clock.fastForward(3000);
  await number("02 / 09");
  assert.match(await dialog.innerText(), /已失效/);
  await escape();
  assert.match(await dialog.innerText(), /会话 C · Q2 · v4/);
  await click("去会话 C");
  assert.match(await dialog.innerText(), /会话 C/);
  await escape();
  await escape();
  assert.equal(await dialog.count(), 0);
  assert.deepEqual(await ids(), ["T01", "T12"]);
  await escape();
  assert.equal((await ids()).length, 20);
  await click("下一步");
  await page.clock.fastForward(6000);
  assert.equal(await page.locator(".number").innerText(), "03 / 09");
  assert.equal(await page.locator("section").nth(1).locator('[data-ticket="T01"]').count(), 1);
  await click("订单取消时限");
  await click("看 C 的记录");
  assert.match(await dialog.innerText(), /会话 C/);
  await click("返回详情");
  await click("关闭");
  await tag("T01", "订单");
  await click("重置");
  assert.deepEqual(await ids(), initial.flat());
  console.log("PASS exact tag intersection, transfer A→C, stale preview, Escape, pause, reset");

  // The badge shares the card hit area. It is never an independent tag filter.
  await tag("T11", "退款");
  await click("自动演示");
  const badge = card("T11").locator(".status");
  assert.equal(await badge.innerText(), "等待");
  assert.equal(await badge.evaluate(n => getComputedStyle(n).backgroundColor), "rgb(239, 232, 252)");
  const rect = await badge.boundingBox();
  await page.mouse.click(rect.x + rect.width / 2, rect.y + rect.height / 2);
  const status = dialog.locator(".next .status");
  assert.equal(await status.innerText(), "等待");
  await click("看 W 的记录");
  await page.clock.fastForward(9000);
  await number("04 / 09");
  assert.match(await dialog.innerText(), /已失效/);
  await escape();
  assert.equal(await status.innerText(), "需协调");
  assert.equal(await badge.innerText(), "需协调");
  assert.equal(await badge.evaluate(n => getComputedStyle(n).backgroundColor), "rgb(253, 237, 221)");
  assert.deepEqual(await counts(), ["1", "1", "0"]);
  assert.match(await dialog.innerText(), /MR !42 · v1/);
  await click("去会话 W");
  await page.clock.fastForward(3000);
  await number("05 / 09");
  assert.match(await dialog.innerText(), /已失效/);
  await escape();
  assert.equal(await status.innerText(), "等待");
  assert.deepEqual(await counts(), ["0", "2", "1 件等待", "0"]);
  await page.clock.fastForward(3000);
  await number("06 / 09");
  assert.equal(await status.innerText(), "等待");
  assert.match(await dialog.innerText(), /已合并/);
  await page.clock.fastForward(3000);
  await number("07 / 09");
  assert.equal(await status.count(), 0);
  assert.equal(await badge.count(), 0);
  assert.deepEqual(await counts(), ["0", "2", "0"]);
  await click("关闭");
  assert.deepEqual(await page.locator(".filters .tag").allTextContents(), ["退款"]);
  await click("重置");
  console.log("PASS T11 waiting → coordination → waiting → verification, filtered counts, stale previews");

  const rows = structuredClone(fixture.tickets);
  for (const { updates, note } of fixture.frames) {
    await click("下一步");
    for (const update of updates) Object.assign(rows.find(t => t.id === update.id), update);
    assert.equal(await page.locator(".note").innerText(), note);
    assert.deepEqual(await ids(), laneIds(rows).flat());
    await checkDesktop(note);
  }
  await click("下一步");
  assert.deepEqual(await ids(), initial.flat());
  await click("自动演示");
  await tag("T01", "ID-001");
  await click("订单取消时限");
  await click("去会话 A");
  await hide(true);
  await page.clock.fastForward(27000);
  assert.equal(await dialog.locator(".stale").count(), 0);
  await hide(false);
  await dialog.locator(".stale").waitFor();
  await escape();
  await escape();
  assert.deepEqual(await ids(), ["T01", "T10", "T16"]);
  await click("重置");
  await click("自动演示");
  await click("批量导入校验");
  await click("看 I 的记录");
  await page.clock.fastForward(21000);
  await number("08 / 09");
  assert.match(await dialog.innerText(), /两条异常数据用例均已通过/);
  assert.equal(await dialog.locator(".stale").count(), 0);
  await escape();
  await escape();
  await click("重置");
  await page.setViewportSize({ width: 1366, height: 400 });
  const middleHeader = page.locator("section h2").nth(1);
  const headerPosition = await middleHeader.boundingBox();
  await card("T15").locator(".open").focus();
  const scroll = await lanes.evaluateAll(nodes => nodes.map(node => node.scrollTop));
  assert.ok(scroll[0] === 0 && scroll[1] > 0 && scroll[2] === 0);
  for (const list of await lanes.all()) await list.locator("article").last().scrollIntoViewIfNeeded();
  assert.deepEqual((await visible()).map(group => group.at(-1)), initial.map(group => group.at(-1)));
  assert.deepEqual(await middleHeader.boundingBox(), headerPosition);
  assert.equal(await page.evaluate(() => scrollY), 0);
  await click("重置");
  for (const width of [980, 851, 800, 721]) {
    await page.setViewportSize({width,height:500});
    await checkDesktop("three-column width "+width);
    await checkStack();
    assert.ok(await card("T03").evaluate(node => {
      const title = node.querySelector(".open");
      const line = node.querySelector(".parallel-summary");
      return !node.querySelector(".status") && title.scrollWidth <= title.clientWidth+1 &&
        line.scrollWidth <= line.clientWidth+1 &&
        title.getBoundingClientRect().bottom <= line.getBoundingClientRect().top;
    }), "parallel title and progress fit at " + width);
    if (width === 800) await page.screenshot({path:join(out, "react-800.png")});
  }
  await click("重置");
  await page.setViewportSize({ width: 360, height: 780 });
  await checkStack();
  await page.screenshot({ path: join(out, "react-360.png") });
  const labelsFit = () => page.locator("article .tag, article .count").evaluateAll(nodes => nodes.every(node => {
    const rect = node.getBoundingClientRect();
    const card = node.closest("article").getBoundingClientRect();
    return rect.left >= card.left && rect.right <= card.right && rect.bottom <= card.bottom &&
      node.scrollWidth <= node.clientWidth && node.scrollHeight <= node.clientHeight;
  }));
  assert.ok(await labelsFit());
  // The fixture's short tags fit in one row at default size. Force wrapping without changing the data.
  const magnified = await page.addStyleTag({ content: "article .meta { zoom: 2.5 }" });
  assert.ok(await card("T01").locator(".tag").evaluateAll(tags =>
    tags.at(-1).getBoundingClientRect().top >= tags[0].getBoundingClientRect().bottom));
  assert.ok(await labelsFit());
  await magnified.evaluate(node => node.remove());
  console.log("PASS 1920×1080 centered layout, filtered empty lanes, 360×780 tag bounds and wrap at 2.5×");
  for (const width of [320, 640, 720]) {
    await page.setViewportSize({ width, height: 500 });
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth &&
      document.documentElement.scrollHeight > innerHeight));
  }
  await click("库存差异 Review");
  assert.match(await dialog.innerText(), /会话 E/);
  await escape();
  console.log("PASS all frames, loop, independent desktop scrolling, fixed headers, narrow viewport scroll");

  await page.setViewportSize({ width: 1366, height: 768 });
  for (const name of ["handover", "fork"]) {
    await page.goto("about:blank");
    await page.goto(board + "#" + name);
    await number("02 / 09");
    await checkSession(order[1], name === "fork" ? "B" : "C");
    await capture(name);
    await page.keyboard.press("Tab");
    assert.equal(await dialog.locator("button:focus").innerText(), "关闭");
    await page.keyboard.press("Tab");
    assert.equal(await dialog.locator("button:focus").innerText(), "去会话 C");
    await page.keyboard.press("Enter");
    assert.match(await dialog.locator(".terminal").innerText(), /会话 C\s+Q2 · v4/);
    await escape();
    await checkSession(order[1]);
    await click("关闭");
    await click("订单取消时限");
    await checkSession(order[1]);
  }
  await page.setViewportSize({ width: 360, height: 780 });
  await checkSession(order[1]);
  await capture("handover-360");
  await session("B").click();
  await checkSession(order[1], "B");
  await dialog.locator("#record").scrollIntoViewIfNeeded();
  await capture("fork-360");
  await click("去会话 C");
  assert.match(await dialog.locator(".terminal").innerText(), /会话 C/);
  await click("返回详情");
  await click("关闭");
  await page.setViewportSize({ width: 720, height: 500 });
  await page.goto(board);
  await number("01 / 09");
  await click("Review 导出权限");
  await click("去会话");
  assert.match(await dialog.locator(".terminal").innerText(), /会话 R/);
  await page.goto(board + "#fork");
  await number("02 / 09");
  await checkSession(order[1], "B");
  await page.goto(board + "#handover");
  await dialog.locator('[data-session="C"][aria-pressed="true"]').waitFor();
  await checkSession(order[1]);
  await page.goto(board);
  await number("01 / 09");
  assert.equal(await dialog.count(), 0);
  console.log("PASS #handover and #fork direct links and hash changes, mobile inspection and return");

  await page.setViewportSize({ width: 360, height: 780 });
  await page.goto("about:blank");
  await page.goto(board + "#parallel");
  await number("01 / 09");
  await checkParallel([p1, p2]);
  await capture("parallel-360");
  await page.keyboard.press("Tab");
  await page.keyboard.press("Tab");
  assert.equal(await dialog.locator("button:focus").innerText(), "去会话 P1");
  await page.keyboard.press("Enter");
  await checkTerminal(p1);
  await escape();
  await checkParallel([p1, p2]);
  await page.setViewportSize({ width: 320, height: 500 });
  await session("P4").scrollIntoViewIfNeeded();
  assert.ok(await dialog.evaluate(node => node.scrollTop > 0));
  await click("查看会话 P4");
  await checkTerminal(p4);
  await click("返回详情");
  await click("去会话 P2");
  await click("模拟已回复");
  await checkParallel([p1]);
  await escape();
  assert.equal(await dialog.count(), 0);
  await page.setViewportSize({ width: 720, height: 500 });
  console.log("PASS #parallel direct link, keyboard back, narrow modal scrolling and per-session reply");

  await page.goto("about:blank");
  await page.goto(board + "#bench");
  await page.locator("[inert] article").first().waitFor({ state: "attached" });
  assert.equal(await page.title(), "OMPBENCH 0 W720 H500 D1");
  await page.setViewportSize({ width: 1366, height: 768 });
  await page.waitForFunction(() => document.title === "OMPBENCH 0 W1366 H768 D1");
  await page.clock.fastForward(4499);
  assert.equal(await page.title(), "OMPBENCH 0 W1366 H768 D1");
  await page.clock.fastForward(1);
  await number("02 / 09");
  assert.equal(await page.title(), "OMPBENCH 1 W1366 H768 D1");
  await hide(true);
  await page.clock.fastForward(5500);
  assert.equal(await page.title(), "OMPBENCH 1 W1366 H768 D1");
  await hide(false);
  await number("04 / 09");
  assert.equal(await page.title(), "OMPBENCH 12 W1366 H768 D1");
  assert.deepEqual(errors, []);
  console.log("PASS #bench title, simulated visibility 1→12 (virtual time), no page errors or external requests");
} finally {
  await browser.close();
}
