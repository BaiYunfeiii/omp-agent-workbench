// Synthetic model, real OMP ask and ConPTY. No personal settings, network model or Gateway.
import assert from "node:assert/strict";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { withTerminals } from "../terminal/fixture.mjs";

const scenario = process.argv.at(-1);
assert.ok(["submit", "cancel", "timeout", "invalid", "text"].includes(scenario));
const html = scenario === "invalid" ? "<form>No input</form>" : "<form><p>TEST-FORM</p>" +
  [1,2,3,4,5].map(i => '<label>Field-' + i + '<input type="text" name="q' + i + '"' +
    (scenario === "timeout" ? ' value="suggested"' : "") + '></label>').join("") + "</form>";

function response(delta,finish) {
  const chunk = (delta,finish_reason=null) => "data: "+JSON.stringify({
    id:"fixture", object:"chat.completion.chunk", created:1, model:"unused",
    choices:[{index:0,delta,finish_reason}]
  })+"\n\n";
  return new Response(chunk({role:"assistant"})+chunk(delta)+chunk({},finish)+"data: [DONE]\n\n",
    {headers:{"Content-Type":"text/event-stream"}});
}

await withTerminals(import.meta.path, root => {
  const extension = join(root,"ask-probe.ts");
  writeFileSync(extension, String.raw`
    import { writeFileSync, appendFileSync } from "node:fs";
    export default function probe(pi) {
      pi.on("session_start", (_,ctx) => {
        writeFileSync("ready", JSON.stringify({ui:ctx.hasUI, tty:!!process.stdin.isTTY, id:ctx.sessionManager.getSessionId()}));
      });
      for(const type of ["tool_call","tool_execution_start","tool_result","tool_execution_end","agent_end"]) {
        pi.on(type, event => {
          if(type !== "agent_end" && event.toolName !== "ask") return;
          const detail = event.details ?? event.result?.details;
          const answers = detail?.answers;
          appendFileSync("events", JSON.stringify({
            type, id:event.toolCallId, hasForm: (event.input ?? event.args)?.html?.includes("<form>"),
            error:event.isError, timedOut:detail?.timedOut, fields:answers?.length,
            nonempty:answers?.filter(x=>!!x.answer).length
          })+"\n");
        });
      }
    }
  `);
  let requested = false;
  const server = Bun.serve({hostname:"127.0.0.1",port:0,async fetch(req) {
    if(!req.url.endsWith("/chat/completions")) return new Response(null,{status:404});
    if(scenario==="text") return response({content:"Should we keep the old limit?"},"stop");
    if(requested) return response({content:"fixture-complete"},"stop");
    requested = true;
    return response({tool_calls:[{index:0,id:"ask_fixture",type:"function",
      function:{name:"ask",arguments:JSON.stringify({html})}}]},"tool_calls");
  }});
  return {extension,origin:server.url.origin,ask:{timeout:scenario==="timeout"?2:0},dispose:()=>server.stop(true)};
}, async ({root,open}) => {
  const t=await open("work");
  const log=join(root,"work","events");
  function events() {
    // Ignore the trailing partial line if the process is still appending an event.
    return existsSync(log)?readFileSync(log,"utf8").split("\n").slice(0,-1).map(s=>JSON.parse(s)):[];
  }
  const wait=async check=>{
    for(let n=0;n<100;n++) {
      if(check()) return;
      await Bun.sleep(100);
    }
    console.log(events(),Bun.stripANSI(t.tail()).slice(-750));
    throw Error("Unexpected TUI state in "+scenario);
  };
  t.write("fixture ask");
  if(scenario!=="invalid" && scenario!=="text") {
    // This check synchronizes synthetic keystrokes only. No production terminal parsing.
    await wait(()=>Bun.stripANSI(t.tail()).includes("Field-1"));
    await Bun.sleep(180);
    assert.deepEqual(events().map(e=>e.type),["tool_call","tool_execution_start"]);
    if(scenario==="submit") {
      t.keys("chosen");
      for(let i=0;i<5;i++) { await Bun.sleep(135); t.keys("\t"); }
      await Bun.sleep(130);
      t.keys("\r");
    } else if (scenario==="cancel") {
      t.keys("\x1b");
      await Bun.sleep(320);
      t.keys("\x1b");
    }
  }
  await wait(()=>events().some(e=>e.type==="agent_end"));
  const trace=events();
  if(scenario==="text") {
    assert.deepEqual(trace.map(e=>e.type),["agent_end"]);
    assert.ok(Bun.stripANSI(t.tail()).includes("old limit"));
    console.log("PASS text: no ask event");
  } else {
    assert.deepEqual(trace.map(e=>e.type),["tool_call","tool_execution_start","tool_result","tool_execution_end","agent_end"]);
    assert.ok(trace.slice(0,4).every(e=>e.id==="ask_fixture"));
    assert.ok(trace[0].hasForm && trace[1].hasForm);
    const expected={
      submit: [false,false,5,1], cancel: [true,false,undefined,undefined],
      timeout: [false,true,5,5], invalid: [false,false,0,0],
    }[scenario];
    for(const e of trace.slice(2,4)) {
      assert.deepEqual([e.error,e.timedOut===true,e.fields,e.nonempty],expected);
    }
    console.log("PASS",scenario,JSON.stringify(trace[2]));
  }
  await Bun.sleep(400);
  await t.close();
});
