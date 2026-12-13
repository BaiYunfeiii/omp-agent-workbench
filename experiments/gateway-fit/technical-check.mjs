// Verifies the offline technical guide and renders its print edition into .runtime.
import { chromium } from 'playwright-core';
import { strict as assert } from 'node:assert';
import { join, resolve } from 'node:path';
import { existsSync, mkdirSync } from 'node:fs';
import { fileURLToPath, pathToFileURL } from 'node:url';

const repo = resolve(import.meta.dirname, '../..');
const url = pathToFileURL(join(repo,'docs/poc/009-gateway-architecture/technical.html')).href;
const output = join(repo,'.runtime/technical-check');
mkdirSync(output,{recursive:true});
const browser = await chromium.launch({headless:true,chromiumSandbox:true,
  executablePath:process.env.CHROME_PATH || 'C:/Program Files/Google/Chrome/Application/chrome.exe'});
const faults = [];
try {
  const page = await browser.newPage({viewport:{width:1366,height:850},reducedMotion:'reduce'});
  page.on('pageerror',err=>faults.push(err.message));
  page.on('request',req=>{if (!req.url().startsWith('file:')) faults.push(req.url());});
  page.setDefaultTimeout(12000);
  await page.goto(url, {timeout:45000});
  await page.evaluate(()=>document.fonts.ready);
  const $ = s=>page.locator(s);
  assert.equal(await $('.sheet').count(),6);
  // Offline HTML is the document format, not the implementation of the desktop client.
  const topology=await $('#p1 svg').textContent();
  for(const label of ['Rust Gateway','Rust + GPUI','OMP Worker','OMP Router']){
    assert.ok(topology.includes(label),label);
  }
  assert.match(await $('#p1 .mobile').textContent(),/Rust Gateway.*Rust \+ GPUI/);
  assert.doesNotMatch(await $('#p1').textContent(),/Bun|Hono|React 看板/);
  assert.equal(await $('.sheet header .brand').filter({hasText:'D32'}).count(),6);
  const lost = await page.evaluate(()=>Array.from(document.links)
    .filter(a=>a.getAttribute('href').startsWith('#') && !document.getElementById(a.hash.slice(1)))
    .map(a=>a.href));
  assert.deepEqual(lost,[]);
  for(const href of await page.evaluate(()=>Array.from(document.links,a=>a.href))) {
    assert.ok(href.startsWith('file:') && existsSync(fileURLToPath(href)),href);
  }
  await page.emulateMedia({media:'print'});
  await page.setViewportSize({width:1122,height:794});
  const space = await page.locator('.sheet').evaluateAll(sheets=>sheets.map(s=>{
    const footer=s.querySelector('footer').getBoundingClientRect();
    return Math.round(s.getBoundingClientRect().bottom-footer.bottom);
  }));
  console.log('Print footer clearance in CSS pixels',space);
  await page.pdf({path:join(output,'technical.pdf'),preferCSSPageSize:true,printBackground:true,
    displayHeaderFooter:false, tagged:true,outline:true});
  if(space.some(n=>n<12))faults.push('Print overflow');
  await page.emulateMedia({media:'screen'});
  for (const width of [1366,1024,850,768,390,320]) {
    await page.setViewportSize({width,height:844});
    await page.goto(url,{timeout:45000});
    const overflow = await page.evaluate(()=>Array.from(document.querySelectorAll('.sheet,.sheet .body,nav,table,.pair,.cols,.casegrid,.shell,.flat,.flow'))
      .filter(e=>e.scrollWidth>e.clientWidth+2).map(e=>[e.className,e.id,e.scrollWidth,e.clientWidth]));
    if(overflow.length)faults.push([width,overflow]);
    for(const [i,re] of [/接回 A/,/暂不可恢复/,/按原身份恢复/,/入口已失效/].entries()){
      await $('#returns button').nth(i).click();
      assert.match(await $('#target').innerText(),re);
    }
    for(const [i,re] of [/已有 MR/,/未产生/,/待核对/].entries()){
      await $('#outcomes button').nth(i).click();
      assert.match(await $('#verdict').innerText(),re);
    }
    await page.evaluate(()=>window.dispatchEvent(new Event('beforeprint')));
    assert.match(await $('#target').innerText(),/接回 A/);
    assert.match(await $('#verdict').innerText(),/已有 MR/);
    await page.evaluate(()=>window.dispatchEvent(new Event('afterprint')));
    assert.match(await $('#target').innerText(),/入口已失效/);
    if(width===390)await $('#p4').screenshot({path:join(output,'mobile.png')});
    console.log(width,'checked');
  }
  assert.deepEqual(faults,[]);
} finally {await browser.close()}
