// Exercises the offline scenario model only. No application, Git, deployment or OMP access.
import assert from 'node:assert/strict';
import {chromium} from 'playwright-core';
import {resolve,join} from 'node:path';
import {pathToFileURL} from 'node:url';
import {mkdirSync} from 'node:fs';

const shots=process.env.OSA_BOARD_SHOTS;
if(shots)mkdirSync(shots,{recursive:true});
const browser=await chromium.launch({headless:true,chromiumSandbox:true,
  executablePath:process.env.CHROME_PATH||'C:/Program Files/Google/Chrome/Application/chrome.exe'});
try {
 for(const width of [1366,1024,820,390,320]){
  const page=await browser.newPage({viewport:{width,height:width>1000?768:844}});
  page.setDefaultTimeout(15000);
  page.setDefaultNavigationTimeout(45000);
  const errors=[];
  page.on('pageerror',e=>errors.push(e.message));
  page.on('request',r=>{if(!r.url().startsWith('file:///'))errors.push('external request')});
  await page.goto(pathToFileURL(resolve(import.meta.dirname,'../../docs/poc/008-prd-to-test/walkthrough.html')).href);
  const set=(s,v)=>s==='cap'?page.locator('#cap').fill(v):page.locator('#'+s).selectOption(v);
  const click=s=>page.locator('#'+s).click();
  const board=async counts=>{
   const columns=await page.locator('.lane').evaluateAll(lanes=>lanes.map(l=>{
    const header=l.querySelector('h3');
    return [header.firstChild.textContent,Number(header.querySelector('span').textContent),l.querySelectorAll('.card').length];
   }));
   assert.deepEqual(columns,['待我处理','进行中','已交付'].map((name,i)=>[name,counts[i],counts[i]]));
   const ids=await page.locator('.card').evaluateAll(cards=>cards.map(c=>c.dataset.id));
   assert.equal(new Set(ids).size,ids.length);
   assert.equal(await page.locator('.lane:not(:nth-child(2)) .ext,.lane:not(:nth-child(2)) .queue,.badge[data-filter],.labels .badge').count(),0);
   assert.equal(await page.locator('.tui').count(),counts[0]);
   assert.ok(await page.evaluate(()=>[...document.querySelectorAll('.lane,.card,body')].every(e=>e.scrollWidth<=e.clientWidth+1)));
  };
  const cardA=page.locator('[data-id=A]');
  const meter=async (cap,running,held=0)=>{
   assert.equal(await page.locator('#meter').innerText(),`全部会话占用 ${running+held} / ${cap} · 执行 ${running} · 审批保活 ${held} · 空闲 ${cap-running-held}`);
  };
  const check=async phrase=>{
   assert.ok((await page.locator('#decision').innerText()).includes(phrase),phrase);
   assert.equal(await page.locator('.card').count(),4);
   assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1));
  };
  const shot=async name=>{
   if(shots&&width===1366)await page.screenshot({path:join(shots,name+'.png'),fullPage:true});
  };
  await check('等待维护者合并');await shot('delivery');
  await board([0,4,0]);
  assert.equal(await cardA.locator('.badge').innerText(),'等待');
  assert.match(await cardA.innerText(),/维护者合并 MR !42/);
  assert.equal(await page.locator('.queue').innerText(),'等待');
  await meter(2,2);
  await set('env','risk');await check('请联系维护者');await board([1,3,0]);
  assert.match(await cardA.innerText(),/需协调.*?MR !42.*?转测.*?OMP TUI/s);
  await cardA.locator('[data-filter="ID-001"]').click();await board([1,1,0]);
  assert.equal(await page.locator('[data-id=B]').count(),0);
  await cardA.locator('[data-filter="订单"]').click();await board([1,0,0]);
  await meter(2,2);
  await set('env','old');await board([0,1,0]);
  assert.equal(await cardA.locator('.badge').innerText(),'等待');
  assert.match(await cardA.innerText(),/部署.*?MR !42 已合并/s);
  assert.doesNotMatch(await cardA.innerText(),/协调/);
  await click('clearAll');await board([0,4,0]);await check('撤销失效的协调待办');
  await set('cap','1');await set('env','approval');await board([1,3,0]);
  await meter(1,0,1);
  assert.equal(await page.locator('.queue').count(),3);
  await set('cap','5');await meter(5,3,1);
  await set('env','other');await meter(5,3);
  await set('cap','2');
  await set('env','me');await check('请审阅 MR');
  await board([1,3,0]);
  await set('scope','mr');await check('MR !42 已创建');
  await board([0,3,1]);
  await set('scope','plan');await check('技术方案已交付');
  await set('choice','idea');await check('保留现行 24 小时规则');
  assert.equal(await page.locator('#env').isVisible(),false);
  await set('choice','yes');
  await set('scope','test');await set('env','old');await check('等待目标版本');
  await set('policy','local');await check('在本地验证');
  assert.equal(await page.locator('#env').isVisible(),false);
  await set('localEnv','old');await check('核对本地服务版本');
  await set('localEnv','mixed');await check('核对换版影响');
  await set('scope','mr');await check('本次 MR 应该投到哪里');
  assert.equal(await page.locator('#policy').inputValue(),'local');
  await set('scope','test');await set('localEnv','ready');await set('policy','shared');
  await check('等待目标版本');
  await set('env','mixed');await check('核对换版影响');
  await set('env','ready');await check('独立测试者验证');
  await set('choice','idea');await check('退回实现者修复');
  await set('choice','unclear');await check('老订单具体放宽到多久');
  await set('choice','yes');await set('env','other');await set('policy','local');
  await check('在本地验证');
  for(const n of [1,2,3,4,5,6,11]){
   await set('cap',String(n));await check('独立测试者验证');
   await meter(n,Math.min(n,4));
   assert.equal(await page.locator('.badge.run').count(),Math.min(n,4));
  }
  await set('cap','0');await page.locator('#cap').blur();
  assert.equal(await page.locator('#cap').inputValue(),'11');
  await set('cap','1');await set('policy','shared');
  assert.equal(await page.locator('.badge.ext').count(),1);
  assert.equal(await page.locator('.badge.run').count(),1);
  await click('boot');await check('重启后');await shot('recover');
  await board([1,2,1]);
  assert.equal(await page.locator('.badge.action').count(),1);
  assert.match(await page.locator('[data-id=D]').innerText(),/系统正在核对/);
  assert.equal(await page.locator('[data-id=B] .badge').innerText(),'等待');
  assert.equal((await page.locator('#evidence').innerText()).split('？').length,2);
  await click('reset');await check('等待维护者合并');
  assert.deepEqual(errors,[]);
  console.log(width,'PASS three lanes, MR handoff, tags, policy, authority, deployment, quota, approval and restart fixtures');
  await page.close();
 }
} finally {await browser.close()}
