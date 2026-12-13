// Verifies the offline design guide and renders its print edition into .runtime.
import { chromium } from 'playwright-core';
import { strict as assert } from 'node:assert';
import { join, resolve } from 'node:path';
import { existsSync, mkdirSync } from 'node:fs';
import { fileURLToPath, pathToFileURL } from 'node:url';

const repo = resolve(import.meta.dirname, '../..');
const url = pathToFileURL(join(repo,'docs/poc/008-prd-to-test/design.html')).href;
const output = join(repo,'.runtime/design-check');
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
  const checkBoard=async counts=>{
    assert.deepEqual(await $('#boardgrid .col h3').evaluateAll(heads=>heads.map(h=>h.childNodes[1].textContent)),['待我处理','进行中','已交付']);
    assert.deepEqual(await $('#boardgrid .col h3 span').allTextContents(),counts.map(String));
    assert.deepEqual(await $('#boardgrid .col').evaluateAll(cols=>cols.map(col=>col.querySelectorAll('.ticket').length)),counts);
    const cards=await $('.ticket').evaluateAll(cards=>cards.map(c=>c.dataset.ticket));
    assert.equal(new Set(cards).size,cards.length);
    assert.equal(await $('.col:not(:nth-child(2)) .waiting, .waiting[data-filter], .labels .waiting').count(),0);
  };
  assert.equal(await $('.sheet').count(),8);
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
  await page.pdf({path:join(output,'design.pdf'),preferCSSPageSize:true,printBackground:true,
    displayHeaderFooter:false, tagged:true,outline:true});
  if(space.some(n=>n<12))faults.push('Print overflow');
  await page.emulateMedia({media:'screen'});
  for (const width of [1366,1024,850,768,390,320]) {
    await page.setViewportSize({width,height:844});
    await page.goto(url,{timeout:45000});
    await checkBoard([2,4,2]);
    assert.deepEqual(await $('#boardgrid .waiting').allTextContents(),['等待','等待']);
    assert.equal(await $('.tag[data-filter="ID-0010"]').count(),1);
    await $('.opentk').filter({hasText:'对账服务重试'}).click();
    assert.match(await $('#detail').innerText(),/进行中 · 等待.*维护者合并/s);
    await $('.opentk').first().click();
    const overflow = await page.evaluate(()=>Array.from(document.querySelectorAll('.sheet,.sheet .body,.ticket, .col,.tabset,.pathrow,nav, .sheet table,.pair,.toc,.hero,.ledger,.flat'))
      .filter(e=>e.scrollWidth>e.clientWidth+2).map(e=>[e.className,e.id,e.scrollWidth,e.clientWidth]));
    if(overflow.length)faults.push([width,overflow]);
    if(width===1366||width===390)await $('#board').screenshot({path:join(output,'board'+width+'.png'),style:'nav{visibility:hidden}'});
    await $('.tag[data-filter="ID-001"]').first().click();
    await checkBoard([1,0,1]);
    assert.equal(await $('.tag[data-filter="ID-0010"]').count(),0);
    await $('.tag[data-filter="订单"]').click();
    await checkBoard([1,0,0]);
    await $('#openSession').click();
    assert.equal(await $('#sessionExample').isVisible(),true);
    assert.match(await $('#exampleText').innerText(),/A · 方案讨论/);
    await $('#dismiss').click();
    assert.match(await $('#detail').innerText(),/待我处理/);
    await $('#clearAll').click();
    await checkBoard([2,4,2]);
    await $('.opentk').nth(1).click();
    assert.match(await $('#detail').innerText(),/评审草稿/);
    for(const [n,pattern] of [/只到方案/,/已委托实现/,/停点仍有效/].entries()){
      await $('[data-scope="'+n+'"]').click();
      assert.match(await $('#scopeOut').innerText(),pattern);
    }
    for(const [n,v] of ['672','336','0'].entries()){
      await $('[data-rule="'+n+'"]').click();
      assert.equal(await $('#oldRule').getAttribute('width'),v);
    }
    for(const n of [1,2,4,7]){
      await $('#limit').fill(String(n));
      assert.equal(await $('.slot.busy').count(),Math.min(n,4));
    }
    await $('#limit').fill('0');
    await $('#limit').blur();
    assert.equal(await $('#limit').inputValue(),'7');
    await $('.tag[data-filter="报表"]').first().click();
    await checkBoard([1,1,0]);
    await page.evaluate(()=>window.dispatchEvent(new Event('beforeprint')));
    await checkBoard([2,4,2]);
    assert.equal(await $('.slot.busy').count(),2);
    await page.evaluate(()=>window.dispatchEvent(new Event('afterprint')));
    await checkBoard([1,1,0]);
    assert.match(await $('#detail').innerText(),/评审草稿/);
    assert.equal(await $('#limit').inputValue(),'7');
    console.log(width,'checked');
  }
  assert.deepEqual(faults,[]);
} finally {await browser.close();}
