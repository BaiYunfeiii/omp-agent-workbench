// A reading test on synthetic text, not a model-quality test. No real session files.
import assert from "node:assert/strict";
import {mkdtempSync,readFileSync} from "node:fs";
import {tmpdir} from "node:os";
import {join,resolve} from "node:path";
import {pathToFileURL} from "node:url";

const dir=mkdtempSync(join(tmpdir(),"osa-transcript-sample-"));
for(const key of Object.keys(process.env)){
  if(!/^(path|pathext|systemroot|windir|comspec|systemdrive)$/i.test(key))delete process.env[key];
}
Object.assign(process.env,{HOME:dir,USERPROFILE:dir,LOCALAPPDATA:dir,APPDATA:dir,
  PI_CODING_AGENT_DIR:dir,TEMP:dir,TMP:dir});
const pkg=resolve(import.meta.dir,"../../.runtime/node_modules/@oh-my-pi/pi-coding-agent");
const src=join(pkg,"src");
const read=p=>readFileSync(join(src,p),"utf8");
const {version}=JSON.parse(readFileSync(join(pkg,"package.json"),"utf8"));
assert.equal(version,"19.2.1");
const budget=Number(read("archive/prelude-definition.ts").match(/DEFAULT_TRANSCRIPT_BUDGET\s*=\s*(\d+)/)?.[1]);
assert.equal(budget,4000);
const {renderTranscriptRecords}=await import(pathToFileURL(join(src,"session/transcript-view.ts")).href);
const record=(kind,text,n)=>({kind,text,at:1700000000000+n*1000});
const changed="修订决定：旧客户端缺少此字段时必须保留旧行为。";
const records=[];
for(let i=1;i<=40;i++){
  const question=i===1?"初步提议：所有客户端都必须传字段。":i===20?changed:i===40?
    "按讨论过的兼容性要求实现，并交给测试。":"核对第 "+i+" 组示例。";
  records.push(record("user",question+" 这是用于模拟需求讨论时的背景说明。".repeat(8),2*i),
    record("assistant","第 "+i+" 轮核对发现。"+" 这是本轮调研的说明。".repeat(16),2*i+1));
}
function show(label,rows,opts={},expect){
  const out=renderTranscriptRecords(rows,{title:"Transcript",detail:"auto",budget,...opts});
  const found=out.text.includes(changed);
  console.log(label,JSON.stringify({records:out.records,omitted:out.omitted,user:out.detail.user,chars:out.text.length,found}));
  assert.equal(found,expect);
  return out;
}
const brief=show("whole/auto",records,{},false);
assert.ok(brief.omitted>0);
show("turn20/full",records,{turns:20,detail:"full"},true);
const long=[record("user","合成资料。".repeat(480)+changed+"其他信息。".repeat(480),0)];
const reduced=show("long/auto",long,{},false);
assert.equal(reduced.omitted,0);
show("long/expanded",long,{budget:10000,detail:"full"},true);
