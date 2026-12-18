// omp-workbench-terminal-v1
// omp-workbench-question-v1
import type { ExtensionAPI, ExtensionContext } from "@oh-my-pi/pi-coding-agent";
import { createHash, randomUUID } from "node:crypto";
import { isAbsolute } from "node:path";
import { closeSync, fstatSync, openSync, readSync, realpathSync, statSync } from "node:fs";

function fileDigest(file: string) {
  const fd = openSync(file, "r");
  try {
    const hash = createHash("sha256");
    const buffer = Buffer.alloc(65536);
    const length = fstatSync(fd).size;
    if (length > 512 * 1024 * 1024) throw new Error("会话文件太大，请手动核对");
    for (let offset = 0; offset < length;) {
      const n = readSync(fd, buffer, 0, Math.min(length - offset, buffer.length), offset);
      if (!n) throw new Error("会话文件已变化");
      hash.update(buffer.subarray(0, n));
      offset += n;
    }
    return "sha256:" + hash.digest("hex");
  } finally { closeSync(fd); }
}

// A read-only open does not acquire OMP's writer lease. A first write under
// contention may fork the journal. Confirm the actual, persisted leaf before
// exchanging the one-time claim for the task and its normal run credential.
async function checkBoardSession(pi: ExtensionAPI, ctx: ExtensionContext) {
  const manager = ctx.sessionManager;
  const file = manager.getSessionFile();
  const cwd = process.env.OMP_WORKBENCH_EXPECTED_CWD;
  const expected = process.env.OMP_WORKBENCH_EXPECTED_SESSION;
  const stamp = process.env.OMP_WORKBENCH_EXPECTED_STAMP;
  const id = manager.getSessionId();
  if (!file || !cwd || realpathSync.native(cwd) !== realpathSync.native(ctx.cwd) ||
      (expected && expected !== id) || ctx.hasPendingMessages()) {
    throw new Error("原生会话或启动目录不符，未派发任务");
  }
  const branch = manager.getBranch();
  if (expected) {
    const last = branch.findLast(e => e.type === "message" || (e.type === "custom" && e.customType === "session_exit"));
    const exit = last?.type === "custom" ? last.data as { kind?: string; pendingToolCalls?: unknown[] } : undefined;
    const saved = process.env.OMP_WORKBENCH_PARK_ID;
    const waiting = process.env.OMP_WORKBENCH_WAIT_INPUT;
    const bound = process.env.OMP_WORKBENCH_BOUND_FILE;
    if ((waiting && waiting !== file) || (bound && bound !== file)) throw new Error("会话文件与原记录不符");
    if (saved && (file !== process.env.OMP_WORKBENCH_PARK_FILE ||
        !branch.some(e => e.type === "custom" && e.customType === "omp-workbench-saved" &&
          (e.data as { id?:string })?.id === saved))) {
      throw new Error("找不到保存时的会话分支");
    }
    const untouched = saved && waiting && !last &&
      !manager.getEntries().some(entry=>entry.type==="message") &&
      branch.some(e=>e.type==="custom" && e.customType==="omp-workbench-saved" &&
        (e.data as {id?:string})?.id===saved && (e.data as {firstQuestion?:boolean})?.firstQuestion===true);
    if (!stamp || (saved || waiting || bound ? fileDigest(file) : statSync(file).mtime.toISOString()) !== stamp ||
        (!untouched && exit?.kind !== "normal") || exit?.pendingToolCalls?.length) {
      throw new Error("原会话已变化或未正常退出，请先核对");
    }
  } else if (manager.getEntries().some(e => e.type === "message")) {
    throw new Error("独立新办不能沿用历史对话");
  }
  const nonce = randomUUID();
  pi.appendEntry("omp-workbench-claim", { nonce });
  await manager.ensureOnDisk();
  for (let attempt = 0; attempt < 30; attempt++) {
    if (manager.getSessionId() !== id || manager.getSessionFile() !== file) break;
    const leaf = manager.getLeafEntry();
    if (leaf?.type !== "custom" || leaf.customType !== "omp-workbench-claim" ||
        (leaf.data as {nonce?: string})?.nonce !== nonce) break;
    const fd = openSync(file, "r");
    try {
      const size = fstatSync(fd).size;
      const tail = Buffer.alloc(Math.min(4096, size));
      readSync(fd, tail, 0, tail.length, size - tail.length);
      if (tail.toString("utf8").trimEnd().split("\n").at(-1)?.includes(nonce)) return;
    } finally { closeSync(fd); }
    await Bun.sleep(40);
  }
  throw new Error("未核实原生会话写入归属，未派发任务");
}

// Called only after the mailbox authenticates the exact session and question.
// Keep the short foreground attempt synchronous so the binding cannot switch mid-call.
function activateConsole(isCurrent: () => boolean) {
  const unavailable = (reason: string) => ({ status: "unavailable", reason });
  const manual = "已核对原生会话，请手动切回对应终端";
  const gateway = process.env.OMP_WORKBENCH_GATEWAY_EXE;
  if (process.platform !== "win32" || !gateway || !isAbsolute(gateway)) return unavailable(manual);
  const changed = "当前原生会话的身份已变化";
  if (!isCurrent()) return unavailable(changed);
  try {
    const result = Bun.spawnSync([gateway, "foreground"], {
      windowsHide: true, stdin: "ignore", stdout: "pipe", stderr: "ignore", timeout: 800,
    });
    if (!isCurrent()) return unavailable(changed);
    if (!result.success) return unavailable(manual);
    const status = result.stdout.toString().trim();
    if (status === "attached") return { status };
    if (status === "unconfirmed") return unavailable("未确认原生窗口已切到前台，请手动切回对应终端");
  } catch { /* The terminal remains usable without the helper. */ }
  return unavailable(manual);
}

const markerType = "omp-workbench-question";
const toolName = "workbench_report";
const verifyToolName = "workbench_verify";
const childToolName = "workbench_child";

type Kind = "discussion" | "coordination" | "ask" | "approval";
type Outcome = "submitted" | "cancelled" | "timedOut" | "invalid" | "approved" | "denied";
type Identity = {
  ticketId: string;
  sessionId: string;
  sessionFile?: string;
  cwd: string;
  instanceId: string;
};
type Question = { questionId: string; version: number; nodeId: string; kind: Kind };
type NativeResult = { toolOutcome: Outcome; fieldCount?: number };
type NativeObservation = {
  question: Question;
  summary: string;
  registered: boolean;
  result?: NativeResult;
};
type Binding = Identity & {
  context: ExtensionContext;
  anchor?: string;
  questions: Map<string, Question>;
  native: Map<string, NativeObservation>;
  nativeAbort: AbortController;
  syncing: boolean;
  syncRequested: boolean;
  waitingForHeartbeat: boolean;
};
type AssignedQuestion = { id: string; version: number; summary: string; kind: Kind; nodeId?: string | null };

class GatewayRejection extends Error {
  constructor(readonly status: number) {
    super(`工作台未接受请求（HTTP ${status}）`);
  }
}

export default function workbench(pi: ExtensionAPI) {
  const claim = process.env.OMP_WORKBENCH_CLAIM;
  const managed = claim || process.env.OMP_WORKBENCH_RUN;
  const hosted = !!managed && process.env.OMP_WORKBENCH_PTY === "1";
  const runningTools = new Set<string>();
  let saving = false;
  let expectedAnswer: string | undefined;
  const childId = process.env.OMP_WORKBENCH_CHILD_ID;
  let implementation = Boolean(managed && !childId && process.env.OMP_WORKBENCH_SCOPE === "implement");
  let token = managed || process.env.OMP_WORKBENCH_TOKEN;
  let boardPrompt: string | undefined;
  type BoardImage = { type: "image"; mimeType: "image/png"; data: string };
  let boardImages: BoardImage[] = [];
  function withImages(text: string) {
    return boardImages.length ? [{ type: "text" as const, text }, ...boardImages] : text;
  }
  const firstQuestion = claim ? process.env.OMP_WORKBENCH_FIRST_QUESTION : undefined;
  const configuredUrl = process.env.OMP_WORKBENCH_URL ?? (managed ? undefined : "http://127.0.0.1:41741");
  const ticket = process.env.OMP_WORKBENCH_TICKET;
  const instanceId = randomUUID();
  const activationKey = randomUUID();
  const pendingDispatches = new Map<string, string>();
  let pendingContinuation: { key: string; body: object } | undefined;
  let current: Binding | undefined;
  let mailbox: ReturnType<typeof Bun.serve> | undefined;
  let heartbeat: ReturnType<typeof setInterval> | undefined;
  let handedOff: Binding | undefined;
  let submitted: Binding | undefined;
  let closing: Binding | undefined;
  let polling = false;
  let exitPoll: ReturnType<typeof setInterval> | undefined;

  // A keystroke or an input hook alone is not a delivered message. Correlate
  // interactive input with a new, persisted user entry on the same branch.
  type Intent = {
    binding: Binding; text: string; epoch?:number; delivery?: number; question?: Question;
    before?: string; time: number;
  };
  let intents: Intent[] = [];
  let acknowledging: {input:Intent; node:string} | undefined;
  let focused: Question | undefined;
  let generation = 0;
  let waitingForInput = false;
  let currentTurn: Binding | undefined;
  let syncingTurn: Promise<void> = Promise.resolve();
  let transitioning = 0;
  let attachingUntil = 0;
  const plainText = (m: any): string => typeof m?.content === "string" ? m.content :
    (m?.content ?? []).filter((p: any) => p.type === "text").map((p: any) => p.text).join("");

  // The same session id may contain sibling /tree branches. A claim or
  // delivery can only be continued on the branch that actually contains it.
  function onBoundBranch(b: Binding) {
    return getBinding(b.context) === b && (!b.anchor || b.context.sessionManager.getBranch().some(e => e.id === b.anchor));
  }
  pi.on("session_before_tree", (e,ctx) => {
    const b = getBinding(ctx);
    if (!b?.anchor) return;
    const common = e.preparation.commonAncestorId;
    if (!transitioning && common && ctx.sessionManager.getBranch(common).some(node => node.id === b.anchor)) return;
    ctx.ui.notify("这里已关联任务。请在当前分支继续，或另开会话查看历史。","warning");
    return {cancel:true};
  });

  pi.on("input", async (e,ctx) => {
    const b=getBinding(ctx);
    if(!b || e.source!=="interactive" || !e.text.trim() || /^[\/!]/.test(e.text.trimStart()) || saving || closing || handedOff || b.native.size) return;
    if (!onBoundBranch(b)) {
      ctx.ui.notify("已离开任务所在分支。请回到原会话再发送。","warning");
      ctx.ui.setEditorText(e.text);
      return {handled:true};
    }
    // An idle composer with no queue cannot still owe a prior submission.
    // A cancelled or transformed message must not match a later identical answer.
    if (ctx.isIdle() && !ctx.hasPendingMessages()) intents=[];
    const before=ctx.sessionManager.getLeafEntry()?.id;
    const pinned=focused;
    generation++;
    transitioning++;
    try {
      await syncingTurn;
      const info=await (await post("turn-target",sessionRef(b),true)).json() as {delivery?:number;ended?:boolean;epoch?:number;questions:AssignedQuestion[]};
      if(!onBoundBranch(b) || closing || saving) return {handled:true};
      const qs=info.questions;
      const item=pinned ? qs.find(q=>q.id===pinned.questionId && q.version===pinned.version && q.nodeId===pinned.nodeId)
        : qs.length===1 ? qs[0] : undefined;
      if (pinned && !item) {
        focused=undefined;
        ctx.ui.notify("原问题已变化，请重新选择问题。","warning");
        ctx.ui.setEditorText(e.text);
        return {handled:true};
      }
      const question=item && !qs.some(q=>q.kind==="ask" || q.kind==="approval") ? await hydrate(b,item) : undefined;
      if((waitingForInput && qs.length && !question) || (item && !question)) {
        ctx.ui.notify("会话问题已变化，请重新打开对应问题。","warning");
        ctx.ui.setEditorText(e.text);
        return {handled:true};
      }
      intents=intents.filter(i=>i.binding===b && Date.now()-i.time<3600000).slice(-31);
      if (intents.some(i=>i.text===e.text.trim())) {
        ctx.ui.notify("还有一条相同的输入未确认，请核对原会话。","warning");
        ctx.ui.setEditorText(e.text);
        return {handled:true};
      }
      intents.push({binding:b,text:e.text.trim(),delivery:info.delivery,epoch:info.epoch,question,before,time:Date.now()});
      focused=undefined;
    } catch(error) {
      if(waitingForInput || submitted===b || pinned || b.questions.size || claim) {
        notifyError(ctx,error);
        ctx.ui.setEditorText(e.text);
        return {handled:true};
      }
    } finally { transitioning--; }
  });

  async function receiveTurn(i:Intent,message:any,ctx:ExtensionContext) {
    const b=i.binding;
    try {
      for(let n=0;n<25;n++) {
        if(!onBoundBranch(b) || (i.question && !hasNode(ctx,i.question))) break;
        const branch=ctx.sessionManager.getBranch();
        const start=i.before?branch.findIndex(e=>e.id===i.before):-1;
        if(i.before && start<0) break;
        const entry=branch.slice(start+1).find(e=>e.type==="message" && e.message.role==="user"
          && e.message.attribution==="user" && e.message.timestamp===message.timestamp && plainText(e.message).trim()===i.text);
        if(entry) {
          acknowledging={input:i,node:entry.id};
          try {
            await post("turn",{...sessionRef(b),node:entry.id,delivery:i.delivery,epoch:i.epoch,question:i.question?.questionId,
              version:i.question?.version,anchor:i.question?.nodeId},true);
          } finally {acknowledging=undefined;}
          if(i.question)b.questions.delete(i.question.questionId);
          if(getBinding(ctx)===b){
            submitted=undefined; waitingForInput=false;
            clearInterval(exitPoll);
            currentTurn=b;
          }
          return;
        }
        await Bun.sleep(30);
      }
      throw new Error("没有核对到新的本人消息，请检查会话。");
    } catch(error) {
      notifyError(ctx,error);
    } finally {transitioning--;}
  }

  pi.on("message_end",(e,ctx)=>{
    const b=getBinding(ctx),m=e.message;
    if(!b || m.role!=="user" || m.attribution!=="user" || (m as any).synthetic) return;
    const index=intents.findIndex(i=>i.binding===b && i.text===plainText(m).trim() && Date.now()-i.time<3600000);
    if(index<0)return;
    const [input]=intents.splice(index,1);
    transitioning++;
    generation++;
    syncingTurn=syncingTurn.then(()=>receiveTurn(input,m,ctx));
  });
  pi.on("tool_call",async (_event,ctx)=>{
    const b=getBinding(ctx);
    if(!b)return;
    await syncingTurn;
    if(!onBoundBranch(b) || waitingForInput || submitted || saving || closing) {
      return {block:true,reason:"工作台尚未确认这个会话可以继续。"};
    }
  });

  async function settleReply(event:any,ctx:ExtensionContext){
    const b=getBinding(ctx);
    if(!b || !claim || childId || implementation || event.willContinue || event.awaitingAsyncWork)return;
    const epoch=generation;
    await syncingTurn;
    if(!onBoundBranch(b) || currentTurn!==b || submitted || handedOff || waitingForInput)return;
    if (ctx.getPendingPlanReview()) return;
    const last=event.messages.at(-1);
    if(last?.role!=="assistant" || last.stopReason!=="stop")return;
    const text=plainText(last).trim();
    if(!text)return;
    await Bun.sleep(320);
    if(getBinding(ctx)!==b || generation!==epoch || currentTurn!==b || submitted || handedOff || saving || transitioning ||
       ctx.hasPendingMessages() || b.native.size || runningTools.size)return;
    try{
      const pending=await assigned(b);
      if(pending.length || epoch!==generation || !onBoundBranch(b) || submitted)return;
      const jobs=ctx.getAsyncJobSnapshot();
      if(jobs?.running.length || jobs?.delivery.queued || jobs?.delivery.delivering || jobs?.delivery.pendingJobIds.length)return;
      await report(b,"reply",{summary:Array.from(text).slice(0,2000).join("")});
      currentTurn=undefined;
      if(generation===epoch && getBinding(ctx)===b) watchExit(b);
    }catch(error){if(getBinding(ctx)===b && !submitted)notifyError(ctx,error);}
  }
  function activity(binding: Binding) {
    const ctx = binding.context;
    if (binding.native.size > 0 || ctx.getPendingPlanReview()) return "approval";
    if (runningTools.size) return "tool";
    const jobs = ctx.getAsyncJobSnapshot();
    if (jobs?.running.length || jobs?.delivery.delivering || jobs?.delivery.queued ||
        jobs?.delivery.pendingJobIds.length) return "job";
    if (ctx.ui.getEditorText()) return "draft";
    if (ctx.hasPendingMessages() || expectedAnswer || saving || transitioning || Date.now()<attachingUntil) return "pending";
    return ctx.isIdle() ? "idle" : "busy";
  }

  function watchExit(binding: Binding) {
    if (!onBoundBranch(binding)) return;
    binding.anchor = binding.context.sessionManager.getLeafEntry()?.id ?? binding.anchor;
    submitted = binding;
    clearInterval(exitPoll);
    exitPoll = setInterval(() => void reportTools(binding), 1200);
  }

  async function reportTools(binding: Binding) {
    if (!managed || polling || closing || getBinding(binding.context) !== binding) return;
    polling = true;
    try {
      const active = new Set(pi.getActiveTools());
      const tools = ["read", "glob", "grep", "bash"].filter(name => active.has(name));
      const epoch=generation;
      const state = activity(binding);
      const response = await post("capabilities", { ...sessionRef(binding), tools, activity: state });
      const result = await response.json();
      if(epoch!==generation || transitioning) return;
      // Recover a committed delivery even when the original reply was lost.
      if (result.submitted === true && !childId && submitted !== binding &&
          getBinding(binding.context) === binding) watchExit(binding);
      // A stale observation can never close a different or newly busy session.
      if (result.exit === true && state === "idle" && ((submitted === binding && !childId) || result.ending === true) &&
          !intents.length && onBoundBranch(binding) &&
          getBinding(binding.context) === binding && activity(binding) === "idle") {
        closing = binding;
        binding.context.shutdown();
      }
    } catch {
      // Older Gateways and temporary disconnects cannot authorize exit.
    } finally {
      polling = false;
    }
  }

  function getOrigin() {
    if (!configuredUrl || !token) throw new Error("未配置本机工作台地址和凭据");
    const origin = new URL(configuredUrl);
    if (origin.protocol !== "http:" || origin.hostname !== "127.0.0.1" || !origin.port ||
        origin.pathname !== "/" || origin.search || origin.hash || origin.username || origin.password) {
      throw new Error("工作台地址须为带端口的 HTTP 回环地址");
    }
    return origin;
  }

  async function send(path: string, data: object, retryTransport = false, abort?: AbortSignal) {
    const url = new URL(path, getOrigin());
    const body = JSON.stringify(data);
    const request = () => {
      const timeout = AbortSignal.timeout(path === "/v2/board/claim" ? 15000 : 1500);
      return fetch(url, {
        method: "POST",
        headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
        body,
        redirect: "error",
        signal: abort ? AbortSignal.any([abort, timeout]) : timeout,
      });
    };
    const response = retryTransport ? await request().catch(() => request()) : await request();
    if (!response.ok) throw new GatewayRejection(response.status);
    return response;
  }

  function post(route: string, data: object, retryTransport = false, abort?: AbortSignal) {
    return send(`/v2/session/${route}`, data, retryTransport, abort);
  }

  function identity(ctx: ExtensionContext) {
    return {
      sessionId: ctx.sessionManager.getSessionId(),
      sessionFile: ctx.sessionManager.getSessionFile(),
      cwd: ctx.cwd,
      instanceId,
    };
  }

  function isMainTui(ctx: ExtensionContext) {
    return ctx.agent.kind === "main" && ctx.mode === "tui" && ctx.hasUI;
  }

  function getBinding(ctx: ExtensionContext) {
    const actual = identity(ctx);
    if (!isMainTui(ctx) || !current || actual.sessionId !== current.sessionId ||
        actual.sessionFile !== current.sessionFile || actual.cwd !== current.cwd) return undefined;
    return current;
  }

  function hasNode(ctx: ExtensionContext, question: Question) {
    return ctx.sessionManager.getBranch().some(entry => {
      if (entry.id !== question.nodeId || entry.type !== "custom" || entry.customType !== markerType) return false;
      const data = entry.data as { questionId?: string; version?: number } | undefined;
      return data?.questionId === question.questionId && data.version === question.version;
    });
  }

  function safeToSave(binding: Binding, question: Question) {
    const ctx = binding.context;
    const jobs = ctx.getAsyncJobSnapshot();
    return !!claim && hosted && onBoundBranch(binding) && !handedOff && !implementation &&
      !transitioning && !closing && !intents.length && !expectedAnswer && Date.now()>=attachingUntil &&
      ctx.isIdle() && !ctx.hasPendingMessages() && !ctx.getPendingPlanReview() &&
      !ctx.ui.getEditorText() && !runningTools.size && !binding.native.size &&
      !jobs?.running.length && !jobs?.delivery.delivering && !jobs?.delivery.queued &&
      !jobs?.delivery.pendingJobIds.length && question.kind === "discussion" && hasNode(ctx, question);
  }

  async function saveDiscussion(binding: Binding, marker: {id:string;questionId:string;nodeId:string;version:number}) {
    const deny = () => Response.json({ saved: false });
    const question = binding.questions.get(marker.questionId);
    if (saving || !question || question.nodeId !== marker.nodeId || marker.version !== question.version ||
        !safeToSave(binding, question)) return deny();
    saving = true;
    try {
      const manager = binding.context.sessionManager;
      const file = manager.getSessionFile();
      if (!file) throw new Error("请先把当前会话保存到磁盘");
      pi.appendEntry("omp-workbench-saved", { ...marker, firstQuestion: waitingForInput && marker.questionId===firstQuestion, previousLeaf: manager.getLeafEntry()?.id });
      await manager.ensureOnDisk();
      for (let attempt=0; attempt<30; attempt++) {
        const leaf = manager.getLeafEntry();
        if (leaf?.type !== "custom" || leaf.customType !== "omp-workbench-saved" ||
            (leaf.data as {id?:string})?.id !== marker.id || !safeToSave(binding, question)) break;
        const fd = openSync(file, "r");
        try {
          const size = fstatSync(fd).size;
          const tail = Buffer.alloc(Math.min(4096,size));
          readSync(fd,tail,0,tail.length,size-tail.length);
          if (tail.toString("utf8").trimEnd().split("\n").at(-1)?.includes(marker.id)) {
            binding.context.shutdown();
            return Response.json({saved:marker.id});
          }
        } finally { closeSync(fd); }
        await Bun.sleep(40);
      }
    } catch (error) { notifyError(binding.context, error); }
    saving = false;
    return deny();
  }

  function startMailbox() {
    mailbox ??= Bun.serve({
      hostname: "127.0.0.1", port: 0, maxRequestBodySize: 8192,
      async fetch(request) {
        if (request.method !== "POST" || new URL(request.url).pathname !== "/open") {
          return new Response(null, { status: 404 });
        }
        if (request.headers.get("authorization") !== `Bearer ${activationKey}`) {
          return new Response(null, { status: 401 });
        }
        const binding = current;
        const supplied = await request.json().catch(() => null);
        if (!binding || !supplied || getBinding(binding.context) !== binding ||
            supplied.ticketId !== binding.ticketId || supplied.sessionId !== binding.sessionId ||
            (supplied.sessionFile ?? undefined) !== binding.sessionFile || supplied.cwd !== binding.cwd ||
            supplied.instanceId !== binding.instanceId) {
          return Response.json({ status: "unavailable", reason: "当前原生会话的身份已变化" });
        }
        if (supplied.operation === "confirm-turn") {
        const live=acknowledging, i=live?.input;
        const valid=!!live && !!i && onBoundBranch(binding) && i.binding===binding && live.node===supplied.node &&
          (i.epoch??0)===(supplied.epoch??0) && (i.delivery??null)===supplied.delivery && (i.question?.questionId??null)===supplied.question &&
          (i.question?.version??null)===supplied.version && (i.question?.nodeId??null)===supplied.anchor &&
          (!i.question || hasNode(binding.context,i.question)) &&
          binding.context.sessionManager.getBranch().some(e=>e.id===live.node && e.type==="message" &&
            e.message.role==="user" && e.message.attribution==="user" && plainText(e.message).trim()===i.text);
        return Response.json({confirmed:valid});
      }
      if (supplied.operation === "focus" && !managed) {
        return Response.json(activateConsole(()=>getBinding(binding.context)===binding));
      }
      if (supplied.operation === "terminal") {
        if(!closing && !saving && hosted){generation++;attachingUntil=Date.now()+2200;}
        return Response.json({ verified: hosted && !saving && !closing });
      }
        if (supplied.operation === "save" && supplied.checkpoint) {
          return saveDiscussion(binding, supplied.checkpoint);
        }
        let question = binding.questions.get(supplied.questionId);
        if (supplied.nodeId == null || !question) {
          // Gateway holds the question action lock during open. This endpoint is read-only.
          const assignment = (await assigned(binding).catch(() => [])).find(item =>
            item.id === supplied.questionId && item.version === supplied.version);
          question = assignment && await hydrate(binding, assignment).catch(() => undefined);
        }
        if (getBinding(binding.context) !== binding || !question || supplied.version !== question.version ||
            (supplied.nodeId != null && supplied.nodeId !== question.nodeId) || !hasNode(binding.context, question)) {
          return Response.json({ status: "unavailable", reason: "当前分支已没有这个问题版本" });
        }
        if(question.kind==="discussion" || question.kind==="coordination")focused=question;
      if (hosted && !saving) return Response.json({ status: "attached" });
        const target = question;
        return Response.json(activateConsole(() =>
          getBinding(binding.context) === binding && binding.questions.get(target.questionId) === target &&
          hasNode(binding.context, target)));
      },
    });
    return `${mailbox.port}:${activationKey}`;
  }

  function report(binding: Binding, operation: string, fields: object = {}, abort?: AbortSignal) {
    return post("report", {
      ticketId: binding.ticketId, sessionId: binding.sessionId, instanceId: binding.instanceId,
      operation, ...fields,
    }, false, abort);
  }

  async function assigned(binding: Binding): Promise<AssignedQuestion[]> {
    const response = await post("questions", {
      ticketId: binding.ticketId, sessionId: binding.sessionId, instanceId: binding.instanceId,
    });
    const result = await response.json();
    return result.questions;
  }

  function sessionRef(binding: Binding) {
    return { ticketId: binding.ticketId, sessionId: binding.sessionId, instanceId: binding.instanceId };
  }

  const sharedDirectory = "Other agents may share this directory. Preserve existing changes and decide when to use a separate Git worktree based on the task and project rules. ";

  async function bind(ctx: ExtensionContext, target: { ticketId?: string; title?: string; text?: string }) {
    if (!isMainTui(ctx)) throw new Error("请在原生 OMP 主会话中使用工作台");
    if (current) throw new Error("本会话已关联，请从工单详情查看");
    getOrigin();
    const identified = identity(ctx);
    const opening = firstQuestion ? markQuestion(ctx, firstQuestion, 1, "discussion", "待你回复") : undefined;
    const waitForInput=!!claim && (!!process.env.OMP_WORKBENCH_WAIT_INPUT || !!opening);
    const anchor = claim ? ctx.sessionManager.getLeafEntry()?.id : undefined;
    const body = { ...identified, ...target, activation: startMailbox(),waitForInput, questionNode: opening?.nodeId };
    const imageInput = ctx.model?.input?.includes("image") === true;
    const response = claim ? await send("/v2/board/claim", { ...body, imageInput }) : await post("bind", body);
    const linked = await response.json();
    if (linked.sessionId !== identified.sessionId || !linked.ticketId ||
        identity(ctx).sessionId !== identified.sessionId ||
        (target.ticketId !== undefined && target.ticketId !== linked.ticketId)) {
      throw new Error("工作台返回的会话身份不一致");
    }
    if (claim) {
      if (typeof linked.token !== "string" || !linked.token ||
          (waitForInput ? (linked.waitForInput!==true || linked.request!==undefined) : typeof linked.request!=="string") ||
          identity(ctx).sessionFile !== identified.sessionFile || ctx.cwd !== identified.cwd) {
        throw new Error("尚未核实工作台委托");
      }
      token = linked.token;
      const images = linked.images ?? [];
      if (!Array.isArray(images) || images.length > 4 || (images.length && (!imageInput || linked.reply || (waitForInput && !opening))) ||
          images.some(pic => pic?.type !== "image" || pic.mimeType !== "image/png" || typeof pic.data !== "string" || !pic.data)) {
        throw new Error("工作台图片无法接收，未发送本轮任务");
      }
      boardImages = images;
      implementation = linked.verificationRequired === true;
      waitingForInput=waitForInput;
      if (!waitForInput) {
      const role = linked.reply
        ? "You are continuing a saved workbench discussion. Check the files before continuing. The owner has replied. "
        : "You are the Worker for a local workbench ticket. ";
      boardPrompt = role + "Follow the owner's instruction and project rules. Respect stop points and approvals. Do not replay past work. " +
        sharedDirectory +
        (implementation ? "Independent verification is required. Use workbench_verify before delivery. " : "") +
        "Choose your own implementation and tests. Use workbench_report for progress and pending questions. Report deliver only when this request is done, no answer is needed and the next queued request may start. Never use deliver to ask a question. Keep updates brief and in the owner's language.\n" + linked.request;
      if (linked.reply) expectedAnswer = boardPrompt;
      }
    }
    const binding: Binding = {
      ...identified, anchor, ticketId: linked.ticketId, context: ctx, questions: new Map(), native: new Map(),
      nativeAbort: new AbortController(), syncing: false, syncRequested: false, waitingForHeartbeat: false,
    };
    if (opening) {
      const q = linked.question;
      if (q?.id !== firstQuestion || typeof q?.summary !== "string" || typeof q?.instruction !== "string" ||
          !hasNode(ctx, opening)) throw new Error("原问题已变化，请回到工作台核对。");
      binding.questions.set(opening.questionId, opening);
      focused = opening;
      // Idle display only. The first model turn must come from a real owner
      // message, never from the Router's suggestion or the stored request.
      const rules = implementation ? "Independent verification via workbench_verify is mandatory. " : "";
      pi.sendMessage({
        customType: "workbench-context", display: false,
        content: withImages("You are the assigned Worker. Respect the owner's instructions and stop points. " +
          sharedDirectory + "Keep native approvals. The routing question is not an instruction or a grant of consent. " +
          "Use workbench_report for pending questions. Use deliver only when ready to let the next queued request start. "+rules+
          "\nOriginal ticket and owner decisions: "+JSON.stringify({request:q.instruction,decisions:q.decisions}))
      }, {triggerTurn:false});
      boardImages = [];
      pi.sendMessage({
        customType: "工作台", display: true, content: q.summary
      }, {triggerTurn:false});
      // A normal /exit before the first reply can restore this branch. The
      // Gateway also requires a clean exit and no newer message in the journal.
      if (hosted) pi.appendEntry("omp-workbench-saved", { id: opening.questionId, firstQuestion:true });
    }
    current = binding;
    const tools = [...pi.getActiveTools(), toolName];
    if (implementation) tools.push(verifyToolName);
    if (managed) tools.push(childToolName);
    // OMP rebuilds its tool list asynchronously. Wait before sending the first task.
    await pi.setActiveTools([...new Set(tools)]);
    await reportTools(binding);
    heartbeat = setInterval(() => {
      syncNative(binding, true);
      if (!submitted) void reportTools(binding);
    }, 5000);
    return binding;
  }

  async function deactivate() {
    const binding = current;
    if (!binding) return;
    current = undefined;
    generation++; intents=[]; currentTurn=undefined;focused=undefined;acknowledging=undefined;
    clearInterval(heartbeat);
    clearInterval(exitPoll);
    submitted = undefined;
    closing = undefined;
    clearNative(binding);
    binding.questions.clear();
    try {
      await pi.setActiveTools(pi.getActiveTools().filter(name => name !== toolName && name !== verifyToolName && name !== childToolName));
    } finally {
      await report(binding, "inactive").catch(() => {});
    }
  }

  function markQuestion(ctx: ExtensionContext, questionId: string, version: number, kind: Kind, summary: string) {
    pi.appendEntry(markerType, { questionId, version, kind, summary });
    const entry = ctx.sessionManager.getBranch().find(entry => entry.type === "custom" &&
      entry.customType === markerType &&
      (entry.data as { questionId?: string; version?: number } | undefined)?.questionId === questionId &&
      (entry.data as { version?: number }).version === version);
    if (!entry) throw new Error("无法在当前会话分支找到工作台标记");
    return { questionId, version, nodeId: entry.id, kind };
  }

  async function hydrate(binding: Binding, item: AssignedQuestion) {
    const ctx = binding.context;
    if (getBinding(ctx) !== binding || (item.kind !== "discussion" && item.kind !== "coordination")) return undefined;
    const cached = binding.questions.get(item.id);
    const question = cached?.version === item.version && (!item.nodeId || item.nodeId === cached.nodeId) && hasNode(ctx, cached)
      ? cached
      : item.nodeId
        ? { questionId: item.id, version: item.version, kind: item.kind, nodeId: item.nodeId }
        : markQuestion(ctx, item.id, item.version, item.kind, item.summary);
    if (!hasNode(ctx, question)) return undefined;
    binding.questions.set(item.id, question);
    if (!item.nodeId) await report(binding, "accept", question);
    return question;
  }

  function recordQuestion(binding: Binding, ctx: ExtensionContext, kind: Kind, summary: string) {
    const question = markQuestion(ctx, randomUUID(), 1, kind, summary);
    binding.questions.set(question.questionId, question);
    return question;
  }

  function addQuestion(binding: Binding, ctx: ExtensionContext, kind: Kind, summary: string) {
    const question = recordQuestion(binding, ctx, kind, summary);
    const reported = report(binding, "question", { ...question, summary }).then(() => {});
    return { binding, question, reported };
  }

  function notifyError(ctx: ExtensionContext, error: unknown) {
    ctx.ui.notify(error instanceof Error ? error.message : "工作台未能同步", "warning");
  }

  function authoritative(error: unknown) {
    return error instanceof GatewayRejection && error.status >= 400 && error.status < 500;
  }

  function discardNative(binding: Binding, key: string, record: NativeObservation) {
    if (binding.native.get(key) === record) binding.native.delete(key);
    binding.questions.delete(record.question.questionId);
  }

  function clearNative(binding: Binding) {
    binding.nativeAbort.abort();
    for (const [key, record] of binding.native) discardNative(binding, key, record);
    binding.syncRequested = false;
    binding.waitingForHeartbeat = false;
  }

  function awaitHeartbeat(binding: Binding) {
    if (!binding.waitingForHeartbeat && binding.native.size > 0) {
      binding.context.ui.notify("工作台暂未连通，原生交互将在本会话重新连通后同步", "warning");
    }
    binding.waitingForHeartbeat = true;
  }

  async function flushNative(binding: Binding, abort: AbortSignal) {
    const ctx = binding.context;
    const isCurrent = () => !abort.aborted && getBinding(ctx) === binding;
    try {
      await report(binding, "heartbeat", {}, abort);
    } catch (error) {
      if (!isCurrent()) return;
      if (authoritative(error)) {
        if (binding.native.size > 0) notifyError(ctx, error);
        for (const [key, record] of binding.native) discardNative(binding, key, record);
      } else {
        awaitHeartbeat(binding);
      }
      return;
    }

    for (const [key, record] of binding.native) {
      if (!isCurrent()) return;
      if (!hasNode(ctx, record.question)) {
        discardNative(binding, key, record);
        continue;
      }
      const { question, summary } = record;
      try {
        if (!record.registered) {
          if (record.result) {
            // A finished interaction may have lacked an ACK for registration.
            // Send one closed observation instead of creating a new pending reminder.
            await report(binding, "native_finished", { ...question, summary, ...record.result }, abort);
            discardNative(binding, key, record);
            continue;
          }
          await report(binding, "question", { ...question, summary }, abort);
          record.registered = true;
        }
        if (!isCurrent()) return;
        if (!hasNode(ctx, question)) {
          discardNative(binding, key, record);
          continue;
        }
        if (record.result) {
          await report(binding, "resolve", { ...question, ...record.result }, abort);
          discardNative(binding, key, record);
        }
      } catch (error) {
        if (!isCurrent()) return;
        if (!authoritative(error)) {
          awaitHeartbeat(binding);
          return;
        }
        discardNative(binding, key, record);
        notifyError(ctx, error);
      }
    }
    if (isCurrent()) binding.waitingForHeartbeat = false;
  }

  function syncNative(binding: Binding, heartbeat = false) {
    const ctx = binding.context;
    if (getBinding(ctx) !== binding) return;
    if (binding.syncing) {
      if (!heartbeat) binding.syncRequested = true;
      return;
    }
    if (!heartbeat && binding.waitingForHeartbeat) return;
    binding.syncing = true;
    const abort = binding.nativeAbort.signal;
    void flushNative(binding, abort).catch(error => {
      if (!abort.aborted && getBinding(ctx) === binding) notifyError(ctx, error);
    }).finally(() => {
      binding.syncing = false;
      if (binding.syncRequested) {
        binding.syncRequested = false;
        syncNative(binding);
      }
    });
  }

  function observeStart(ctx: ExtensionContext, callId: string, kind: "ask" | "approval", summary: string) {
    const binding = getBinding(ctx);
    const key = `${kind}:${callId}`;
    if (!binding || binding.native.has(key)) return;
    try {
      const question = recordQuestion(binding, ctx, kind, summary);
      binding.native.set(key, { question, summary, registered: false });
      syncNative(binding);
    } catch (error) {
      notifyError(ctx, error);
    }
  }

  function observeEnd(ctx: ExtensionContext, callId: string, kind: "ask" | "approval", toolOutcome: Outcome, fieldCount?: number) {
    const binding = getBinding(ctx);
    const key = `${kind}:${callId}`;
    const record = binding?.native.get(key);
    if (!binding || !record || record.result) return;
    // OMP has finished the interaction locally. The result metadata is queued,
    // but a user must not be redirected to the now-closed native interaction.
    binding.questions.delete(record.question.questionId);
    record.result = { toolOutcome, fieldCount: fieldCount !== undefined && fieldCount <= 1024 ? fieldCount : undefined };
    syncNative(binding);
  }

  pi.registerTool({
    name: toolName,
    label: "工作台进展",
    description: "用 discussion 或 coordination 登记需要本人回应的问题。running 和 waiting 只同步进度。仅在本轮工作已结束、无需等待回复且可让同卡下一项启动时用 deliver。",
    parameters: pi.zod.object({
      kind: pi.zod.enum(["discussion", "coordination", "running", "waiting", "deliver", "context"]),
      summary: pi.zod.string().min(1).max(2000).optional(),
    }),
    defaultInactive: true,
    approval: "write",
    async execute(_id, { kind, summary }, _signal, _update, ctx) {
      const binding = getBinding(ctx);
      if (!binding) throw new Error("当前会话尚未关联工作台");
      if (kind === "context") {
        const evidence = await (await post("context", sessionRef(binding))).json();
        return { content: [{ type: "text", text: JSON.stringify(evidence) }] };
      }
      if (!summary) throw new Error("请填写要登记的摘要");
      if (kind === "discussion" || kind === "coordination") {
        const { question, reported } = addQuestion(binding, ctx, kind, summary);
        await reported;
        return { content: [{ type: "text", text: `已登记问题 ${question.questionId}（版本 ${question.version}）` }] };
      }
      await report(binding, kind === "deliver" && claim ? "release" : kind, { summary });
      if (kind === "waiting" || kind === "deliver") currentTurn=undefined;
      if (kind === "deliver" && !managed && onBoundBranch(binding)) binding.anchor=ctx.sessionManager.getLeafEntry()?.id;
      if (kind === "deliver" && managed && !childId && getBinding(ctx) === binding) {
        watchExit(binding);
        return { content: [{ type: "text", text: "已记录本轮回复。请结束本轮，不再执行其他操作。" }] };
      }
      return { content: [{ type: "text", text: "已同步工作台" }] };
    },
  });

  pi.registerTool({
    name: verifyToolName,
    label: "交接独立验证",
    description: "将已实施成果与实际集成、部署、资源、用例版本、当前本人决定版本一起交给独立验证。成功后当前执行应退场。",
    parameters: pi.zod.object({
      integration: pi.zod.string().min(1).max(512),
      environment: pi.zod.string().min(1).max(512),
      deployment: pi.zod.string().min(1).max(512),
      assets: pi.zod.string().min(1).max(512),
      suite: pi.zod.string().min(1).max(512),
      decisionRevision: pi.zod.number().int().nonnegative(),
      waitForDeployment: pi.zod.boolean().optional(),
      reviewAtMs: pi.zod.number().int().nonnegative().optional()
        .describe("等待部署时的复查时间，Unix 毫秒"),
    }),
    defaultInactive: true,
    approval: "write",
    async execute(_id, request, _signal, _update, ctx) {
      const binding = getBinding(ctx);
      if (!implementation || !binding) throw new Error("仅已授权的实施 Worker 可以交接独立验证");
      const { waitForDeployment, reviewAtMs, ...basis } = request;
      await post("verification", { ...sessionRef(binding), basis, waitForDeployment, reviewAtMs }, true);
      handedOff = binding;
      return { content: [{ type: "text", text: "已交接独立验证。请结束本轮执行，Gateway 会在会话退场后接续。" }] };
    },
  });

  pi.registerTool({
    name: childToolName,
    label: "同单子工作",
    description: "主 Worker 可在原授权内安排子工作或主动让位。子 Worker 仅报告自己的结论并退场。",
    parameters: pi.zod.object({
      action: pi.zod.enum(["delegate", "yield", "result"]),
      requestId: pi.zod.string().min(1).max(256).optional(),
      objective: pi.zod.string().min(1).max(12000).optional(),
      projectId: pi.zod.string().min(1).max(256).optional(),
      decisionRevision: pi.zod.number().int().nonnegative().optional(),
      summary: pi.zod.string().min(1).max(2000).optional(),
    }),
    defaultInactive: true,
    approval: "write",
    async execute(_id, request, _signal, _update, ctx) {
      const binding = getBinding(ctx);
      if (!managed || !binding) throw new Error("当前不是受管工作台会话");
      const here = sessionRef(binding);
      if (request.action === "result") {
        if (!childId || !request.summary) throw new Error("请在子会话提供该子工作的结论");
        await post("child-result", { ...here, childId, summary: request.summary }, true);
        handedOff = binding;
        return { content: [{ type: "text", text: "已登记本子工作的结论，当前会话应结束本轮。" }] };
      }
      if (childId || request.decisionRevision === undefined) {
        throw new Error("仅主 Worker 可按当前决定版本安排子工作");
      }
      if (request.action === "delegate") {
        if (!request.requestId || !request.objective) throw new Error("请提供稳定请求编号和子工作目标");
        const accepted = await post("children", {
          ...here, requestId: request.requestId, objective: request.objective,
          projectId: request.projectId, decisionRevision: request.decisionRevision,
        }, true);
        return { content: [{ type: "text", text: JSON.stringify(await accepted.json()) }] };
      }
      await post("yield", { ...here, decisionRevision: request.decisionRevision }, true);
      handedOff = binding;
      return { content: [{ type: "text", text: "已登记让位。当前会话退场后，Gateway 会根据子工作结果接续原委托。" }] };
    },
  });

  pi.registerCommand("workbench", {
    description: "工作台关联、登记讨论或同步本人答复",
    async handler(args, ctx) {
      if (!isMainTui(ctx)) return;
      const [action, ...parts] = args.trim().split(/\s+/);
      const argument = args.trim().slice(action.length).trim();
      try {
        if (action === "dispatch" && argument) {
          if (managed || getBinding(ctx)) throw new Error("请从手开的未关联会话显式递交新委托");
          const parsed = /^(?:(hold)\s+)?(research|implement)\s+([\s\S]+)$/.exec(argument);
          if (!parsed) throw new Error("用法 /workbench dispatch [hold] <research|implement> <委托原文>");
          const [, hold, scope, text] = parsed;
          const eventId = pendingDispatches.get(argument) ?? randomUUID();
          pendingDispatches.set(argument, eventId);
          const response = await send("/v2/owner/inbox", { eventId, kind: "request", text, scope, paused: Boolean(hold), cwd: ctx.cwd });
          const receipt = await response.json();
          if (typeof receipt.ticketId !== "string" || typeof receipt.receiptId !== "string") {
            throw new Error("尚未确认工单回执，重试同一条命令可保留投递编号");
          }
          pendingDispatches.delete(argument);
          ctx.ui.notify(`已受理 ${receipt.ticketId}${hold ? " · 暂缓执行" : ""}`, "info");
          return;
        }
        if (action === "new" && argument) {
          if (managed) throw new Error("受管会话无法新建工单");
          const linked = await bind(ctx, { title: argument.slice(0, 100), text: argument });
          ctx.ui.notify(`已关联 ${linked.ticketId}`, "info");
          pi.sendUserMessage(argument);
          return;
        }
        if (action === "link" && parts.length === 1) {
          if (managed) throw new Error("受管会话无法重新关联");
          const linked = await bind(ctx, { ticketId: argument });
          ctx.ui.notify(`已关联 ${linked.ticketId}`, "info");
          return;
        }
        const binding = getBinding(ctx);
        if (action === "continue" && argument && binding) {
          if (managed) throw new Error("使用本人的可信手开会话明确续办");
          const key = `${binding.ticketId}:${binding.sessionId}:${argument}`;
          if (pendingContinuation?.key !== key) {
            const context = await (await post("context", sessionRef(binding))).json();
            pendingContinuation = { key, body: {
              ...sessionRef(binding), eventId: randomUUID(), text: argument,
              revision: context.ticketRevision, decisionRevision: context.decisionRevision,
            } };
          }
          try {
            await post("continue", pendingContinuation.body, true);
          } catch (error) {
            if (error instanceof GatewayRejection && error.status < 500) pendingContinuation = undefined;
            throw error;
          }
          pendingContinuation = undefined;
          ctx.ui.notify("已续办原委托", "info");
          return;
        }
        if (action === "decide" && parts.length === 1 && binding) {
          if (managed) throw new Error("只能从本人的可信手开会话登记生效决定");
          const source = ctx.sessionManager.getBranch().findLast(entry =>
            entry.type === "message" && entry.message.role === "user" && entry.message.attribution !== "agent");
          if (!source || source.type !== "message" || source.message.role !== "user") {
            throw new Error("当前分支没有可引用的本人原话");
          }
          const content = source.message.content;
          const quote = typeof content === "string" ? content : content
            .filter(part => part.type === "text").map(part => part.text).join("\n");
          if (!quote.trim()) throw new Error("所选原话没有可登记的文本");
          await post("decisions", { ...sessionRef(binding), subject: argument, nodeId: source.id, quote });
          ctx.ui.notify(`已登记本人原话 · ${argument}`, "info");
          return;
        }
        if (action === "pending" && !argument && binding) {
          const pending = await Promise.all((await assigned(binding)).map(async item =>
            await hydrate(binding, item) ? `${item.id} ${item.version} ${item.summary}` : ""));
          const description = pending.filter(Boolean).join("\n");
          ctx.ui.notify(description || "本会话没有已核对的待答讨论", "info");
          return;
        }
        if (action === "question" && argument && binding) {
          const { question, reported } = addQuestion(binding, ctx, "discussion", argument);
          await reported;
          ctx.ui.notify(`已登记 ${question.questionId} ${question.version}`, "info");
          return;
        }
        if (action === "resolve" && parts.length >= 3 && binding) {
        if (firstQuestion && waitingForInput) throw new Error("请在本会话直接输入答复。");
          const [id, version] = parts;
          const item = (await assigned(binding)).find(item => item.id === id && String(item.version) === version);
          const question = item && await hydrate(binding, item);
          if (!question || (question.kind !== "discussion" && question.kind !== "coordination") || version !== String(question.version) || !hasNode(ctx, question)) {
            throw new Error("本会话的讨论版本已失效，请从工作台重新定位");
          }
          const summary = argument.replace(/^\S+\s+\S+\s+/, "");
          pi.appendEntry("omp-workbench-answer", { questionId: id, version: question.version, summary });
          await report(binding, "resolve", { ...question, summary });
          binding.questions.delete(id);
      if (focused?.questionId===id) focused=undefined;
          ctx.ui.notify(`已同步本人答复 ${id}`, "info");
          if (getBinding(ctx) === binding) pi.sendUserMessage(summary);
          return;
        }
        ctx.ui.notify("用法 /workbench new <委托>、dispatch [hold] <research|implement> <委托>、link <工单>、decide <主题>、continue <补充>、question <讨论>、pending、resolve <问题 ID> <版本> <本人答复>", "info");
      } catch (error) {
        notifyError(ctx, error);
      }
    },
  });

  pi.on("session_start", async (_event, ctx) => {
    if (!managed || !ticket || !isMainTui(ctx)) return;
    try {
      const fromBoard = Boolean(process.env.OMP_WORKBENCH_EXPECTED_CWD);
      if (fromBoard) await checkBoardSession(pi, ctx);
      const binding = await bind(ctx, { ticketId: ticket });
      if(waitingForInput){
        if (firstQuestion) {
          return;
        }
        ctx.ui.notify("已回到原会话。发送消息后继续处理。","info");
        return;
      }
      const prompt = boardPrompt ?? process.env.OMP_WORKBENCH_PROMPT;
      if (prompt && getBinding(ctx) === binding) {
        const evidence = await post("context", sessionRef(binding)).then(response => response.json()).catch(() => undefined);
        if (getBinding(ctx) === binding) {
          if (fromBoard && (!evidence || ctx.hasPendingMessages())) throw new Error("工作台上下文不完整，未派发任务");
          const message = evidence ? `${prompt}\nScoped ticket context:\n${JSON.stringify(evidence)}` : prompt;
          if (claim && !implementation && !childId && !expectedAnswer) currentTurn=binding;
          const parts = withImages(message);
          boardImages = [];
          void pi.sendUserMessage(parts, { attribution: "agent" }).catch(error => {
            notifyError(ctx, error);
            if (Array.isArray(parts)) ctx.shutdown();
          });
        }
      }
    } catch (error) {
      notifyError(ctx, error);
      ctx.shutdown();
    }
  });
  pi.on("session_switch", deactivate);
  pi.on("session_branch", deactivate);
  pi.on("session_tree", (event, ctx) => {
    const binding = getBinding(ctx);
    if (!binding || event.oldLeafId === event.newLeafId) return;
    intents=[];focused=undefined;currentTurn=undefined;generation++;acknowledging=undefined;
    clearNative(binding);
    binding.nativeAbort = new AbortController();
  });
  pi.on("message_end", async (event, ctx) => {
    if (!expectedAnswer || event.message.role !== "user") return;
    const binding = getBinding(ctx);
    if (!binding) return;
    const value = event.message.content;
    const body = typeof value === "string" ? value : value.filter(part => part.type === "text").map(part => part.text).join("");
    if (!body.includes(expectedAnswer)) return;
    try {
      await post("answer-delivered", sessionRef(binding), true);
      expectedAnswer = undefined;
    } catch (error) { notifyError(ctx, error); }
  });
  pi.on("agent_end", (_event, ctx) => {
    void settleReply(_event,ctx);
    if (handedOff && getBinding(ctx) === handedOff) ctx.shutdown();
    if (submitted && getBinding(ctx) === submitted) {
      const item = submitted;
      setTimeout(() => void reportTools(item), 250);
    }
  });
  pi.on("session_shutdown", async () => {
    await deactivate();
    await mailbox?.stop(true);
  });

  pi.on("tool_execution_end", event => { runningTools.delete(event.toolCallId); });
  pi.on("tool_execution_start", (event, ctx) => {
    if (managed) runningTools.add(event.toolCallId);
    if (event.toolName === "ask") {
      observeStart(ctx, event.toolCallId, "ask", "原生 OMP 正在请求输入");
    }
  });
  pi.on("tool_result", (event, ctx) => {
    if (event.toolName !== "ask") return;
    const details = event.details as { timedOut?: boolean; answers?: Array<{ answer?: string }> } | undefined;
    const fields = details?.answers;
    const outcome = details?.timedOut ? "timedOut" : event.isError ? "cancelled" :
      fields?.some(field => Boolean(field.answer?.trim())) ? "submitted" : "invalid";
    observeEnd(ctx, event.toolCallId, "ask", outcome, fields?.length);
  });
  pi.on("tool_approval_requested", (event, ctx) => {
    if (event.sessionId === identity(ctx).sessionId) {
      observeStart(ctx, event.toolCallId, "approval", `原生 OMP 工具审批 · ${event.toolName}`);
    }
  });
  pi.on("tool_approval_resolved", (event, ctx) => {
    if (event.sessionId === identity(ctx).sessionId) {
      observeEnd(ctx, event.toolCallId, "approval", event.approved ? "approved" : "denied");
    }
  });
}
