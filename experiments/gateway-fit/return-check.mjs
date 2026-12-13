// Isolated OMP TUI experiment. Never connects to a user's OMP, model or browser.
import { strict as assert } from 'node:assert';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { withTerminals } from '../terminal/fixture.mjs';

const empty = process.argv.includes('--empty');
await withTerminals(import.meta.path, root=>{
  const file=join(root,'return-check.ts');
  writeFileSync(file, `
    import { writeFileSync } from 'node:fs';
    export default function probe(pi) {
      function mark(ctx, key) {
        const sm=ctx.sessionManager;
        const nodes=sm.getBranch().filter(x=>x.type==="custom" && x.customType==="return-check");
        // This fixture replaces one question. D34 permits independently outstanding
        // questions on the same branch. Recency must never resolve those bindings.
        const node=nodes.at(-1);
        writeFileSync(key, JSON.stringify({
          ui:ctx.hasUI, tty:!!(process.stdin.isTTY && process.stdout.isTTY),
          pid:process.pid, id:sm.getSessionId(), file:sm.getSessionFile(), dir:ctx.cwd,
          node:node?.id, question:node?.data?.question, history:nodes.map(x=>x.id)
        }));
      }
      pi.on("session_start", (_,ctx)=>mark(ctx,"ready"));
      pi.registerCommand("returncheck",{
        description:"Synthetic marker only",
        handler:async(arg,ctx)=>{
          const key=arg.trim();
          if(!["qa","qb","qc","inspect","again"].includes(key)) throw Error("Invalid fixture key");
          if(key.startsWith("q"))pi.appendEntry("return-check",{question:key});
          mark(ctx,key);
        }
      });
    }
  `);
  if(empty)return file;
  const server=Bun.serve({hostname:'127.0.0.1',port:0,async fetch(req){
    if(!req.url.endsWith('/chat/completions'))return new Response(null,{status:404});
    const chunk=(delta,finish_reason=null)=>'data: '+JSON.stringify({
      id:'fixture',object:'chat.completion.chunk',created:1,model:'unused',choices:[{index:0,delta,finish_reason}]
    })+'\n\n';
    return new Response(chunk({role:'assistant'})+chunk({content:'fixture-question-A'})+
      chunk({},'stop')+'data: [DONE]\n\n',{headers:{'Content-Type':'text/event-stream'}});
  }});
  return {extension:file,origin:server.url.origin,dispose:()=>server.stop(true)};
}, async({open})=>{
  async function inspect(t, key) {
    t.write('/returncheck '+key);
    const m=await t.mark(key);
    assert.equal(m.id,t.initial.id);
    return m;
  }
  function matches(expected,actual) {
    return expected.id===actual.id && expected.file===actual.file && expected.dir===actual.dir &&
      !!expected.node && expected.node===actual.node && expected.question===actual.question;
  }
  const a=await open('same-project');
  const earlier=await inspect(a,'qa');
  const binding=await inspect(a,'qc');
  assert.ok(earlier.node && binding.node && binding.question==='qc');
  assert.ok(binding.history.includes(earlier.node) && !matches(earlier,binding));
  console.log('PASS two question markers on one branch, older marker rejected');
  if(!empty){
    a.write('fixture-prompt-A');
    for(let i=0;i<120;i++){
      if(binding.file && existsSync(binding.file) &&
          readFileSync(binding.file,'utf8').includes('fixture-question-A'))break;
      await Bun.sleep(120);
    }
    assert.ok(binding.file && existsSync(binding.file) &&
      readFileSync(binding.file,'utf8').includes('fixture-question-A'),'missing assistant turn');
  }
  const b=await open('same-project');
  const newer=await inspect(b,'qb');
  assert.notEqual(newer.id,binding.id);
  assert.ok(!matches(binding,newer));
  const same=await inspect(a,'inspect');
  assert.ok(matches(binding,same) && binding.pid===same.pid);
  console.log('PASS same directory, live A still interactive, newer B rejected');
  await a.close();
  if(empty){
    console.log('OBSERVED custom entry only, session file after clean exit:',!!binding.file && existsSync(binding.file));
    await b.close();
    return;
  }
  assert.ok(binding.file && existsSync(binding.file), 'custom entry not durable after exit');
  const restored=await open('same-project',binding.id);
  const checked=await inspect(restored,'again');
  assert.ok(matches(binding,checked),'wrong session, question or node after reload');
  assert.ok(checked.history.includes(earlier.node) && !matches(earlier,checked));
  assert.ok(!matches({...binding,node:'wrong-node'},checked));
  console.log('PASS after clean exit, exact ID/file/cwd/node/question matched; altered node rejected');
  await restored.close();
  await b.close();
});
