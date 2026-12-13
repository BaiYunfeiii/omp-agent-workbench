import React, { memo, useCallback, useLayoutEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { colors, columns, tickets, frames } from "../board.json";
import "./board.css";

const scenes = [{ tickets }];
for (const { note, updates } of frames) {
  const cards = scenes.at(-1).tickets.map(card => {
    const patch = updates.find(update => update.id === card.id);
    return patch ? { ...card, ...patch } : card;
  });
  scenes.push({ note, tickets: cards });
}
const scene = step => scenes[step % scenes.length];
const pad = n => String(n).padStart(2, "0");
const lanes = ["attention", "progress", "done"];
// Only inline the local SVGs shared with the native board.
const icons = import.meta.glob("../icons/*.svg", { query: "?raw", import: "default", eager: true });
function Icon({ name }) {
  const svg = icons[`../icons/${name}.svg`].trim().replaceAll("#000", "currentColor");
  return <span className="icon" aria-hidden="true" dangerouslySetInnerHTML={{ __html: svg }} />;
}

// Only replaceable, scripted summaries. No timer while hidden, no replay backlog.
function usePlayback(bench, handover) {
  const [step, setStep] = useState(handover ? 1 : 0);
  const [playing, setPlaying] = useState(bench);
  useLayoutEffect(() => {
    if (!bench) return;
    const mark = () => {
      document.title = `OMPBENCH ${step} W${innerWidth} H${innerHeight} D${devicePixelRatio}`;
    };
    mark();
    window.addEventListener("resize", mark);
    return () => window.removeEventListener("resize", mark);
  }, [step, bench]);
  useLayoutEffect(() => {
    if (!playing) return;
    const first = step;
    const interval = bench ? 500 : 3000;
    const start = performance.now() + (bench ? 4000 : 0);
    let timer;
    function refresh() {
      clearTimeout(timer);
      if (document.hidden) return;
      const elapsed = performance.now() - start;
      const delta = Math.max(0, Math.floor(elapsed / interval));
      setStep(first + delta);
      timer = setTimeout(refresh, Math.ceil((delta + 1) * interval - elapsed));
    }
    document.addEventListener("visibilitychange", refresh);
    refresh();
    return () => {
      clearTimeout(timer);
      document.removeEventListener("visibilitychange", refresh);
    };
  }, [playing, bench]);
  return { step, setStep, playing, setPlaying };
}

function Tag({ name, active, toggle }) {
  const [background, color] = colors[name];
  const style = { background, color };
  if (!toggle) return <span className="tag" style={style}>{name}</span>;
  return <button className="tag" style={style} aria-pressed={active}
    onClick={() => toggle(name)}>{name}</button>;
}

function WaitStatus({ card }) {
  if (!card.waiting) return null;
  const coordinate = card.col === 0;
  return <span className={coordinate ? "status coordinate" : "status"}>
    <Icon name="clock" />{coordinate ? "需协调" : "等待"}
  </span>;
}

// A simulated reply applies only to the prompt that was open in this session.
const replyKey = (ticketId, entry) => JSON.stringify([ticketId, entry.id, entry.question]);
function projectReplies(card, replied) {
  if (!card.parallel) return card;
  const sessions = card.sessions.map(entry => {
    if (entry.status !== "reply" || !replied.has(replyKey(card.id, entry))) return entry;
    return { ...entry, status: "running", summary: entry.afterReply, question: "", notes: [] };
  });
  const pending = sessions.filter(entry => entry.status === "reply");
  const others = sessions.filter(entry => entry.status !== "reply");
  const ci = others.filter(entry => entry.status === "waiting").length;
  return { ...card, sessions, pending, others, ci, col: pending.length ? 0 : 1, waiting: false };
}

function ParallelSummary({ card }) {
  const topics = card.pending.map(e => e.topic).filter(Boolean).join("、");
  return <p className="parallel-summary">
    {topics && <span className="topics">{topics}</span>}
    <span className="session-states">
      <span className="running"><i className="dot" />{card.others.length - card.ci} 执行中</span>
      <span className="ci"><Icon name="clock" />{card.ci} 等 CI</span>
    </span>
  </p>;
}

const Card = memo(function Card({ card, filters, toggle, select }) {
  return <article data-ticket={card.id}>
    <div className="row">
      <button className="open" onClick={() => select({ id: card.id })} aria-haspopup="dialog">
        <strong>{card.title}</strong>
      </button>
      <WaitStatus card={card} />
    </div>
    {card.parallel ? <ParallelSummary card={card} /> : <p>{card.next}</p>}
    <div className="row">
      <div className="meta">
        {card.tags.map(name => <Tag key={name} name={name} active={filters.includes(name)} toggle={toggle} />)}
      </div>
      <span className="count"><Icon name="chat" />{card.sessions.length} 会话</span>
    </div>
  </article>;
});

function relation({ kind, from }) {
  switch (kind) {
    case "root": return "主线起点";
    case "fork": return `从 ${from} 分叉 · Fork`;
    case "handover": return `由 ${from} 交接 · Handover`;
    case "pending": return `等待 ${from} 交接 · 尚未接手`;
  }
}

function recordLabel(record, current) {
  if (record.kind === "fork") return "分叉记录 · 只读";
  if (record.kind === "pending") return "等待交接";
  if (!current) return "历史记录 · 只读";
  return record.kind === "handover" ? "交接记录" : "会话摘要";
}

function actionLabel({ question, sessions, session }) {
  if (sessions.length === 1) return question ? "去会话" : "看记录";
  return question ? `去会话 ${session}` : `看 ${session} 的记录`;
}

// Browsing a record never changes the destination of the card's action.
function SessionHistory({ card, viewed, view, demonstrate }) {
  const record = card.sessions.find(entry => entry.id === viewed)
    ?? card.sessions.find(entry => entry.id === card.session);
  const currentRecord = record.id === card.session;
  const currentStatus = card.col === 2 ? "已交付" : card.question ? "当前待答" : "当前";
  return <>
    <div className="history-title">
      <h3>会话脉络 <span className="badge">{card.sessions.length}</span></h3>
      {demonstrate && <button onClick={demonstrate}>演示交接 →</button>}
    </div>
    <div className="history">
      <ol className="session-tree" aria-label="会话脉络">
        {card.sessions.map(entry => {
          const current = entry.id === card.session;
          const status = current ? currentStatus : entry.status;
          return <li key={entry.id} className={entry.kind}>
            <button data-session={entry.id} onClick={() => view(entry.id)}
              aria-current={current} aria-pressed={entry.id === record.id} aria-controls="record">
              <b className="initial">{entry.id}</b>
              <span className="session-body">
                <span className="session-info">
                  <strong>{entry.title}</strong>
                  <span>{relation(entry)}</span>
                </span>
                {status && <span className="session-state">{status}</span>}
              </span>
            </button>
          </li>;
        })}
      </ol>
      <div id="record" aria-live="polite" data-kind={record.kind}>
        <div className="record-title">
          <Icon name="chat" />
          <h4>会话 {record.id} · {record.title}</h4>
          <span>{recordLabel(record, currentRecord)}</span>
        </div>
        <p>{record.summary}</p>
        <dl>
          {record.notes.map(([title, text]) => <div key={title}><dt>{title}</dt><dd>{text}</dd></div>)}
          {currentRecord && <div className="latest"><dt>最新进展</dt><dd>{card.detail}</dd></div>}
        </dl>
      </div>
    </div>
  </>;
}

function ParallelGroup({ title, entries, open }) {
  if (!entries.length) return null;
  return <div className="parallel-group">
    <h3>{title} <span className="badge">{entries.length}</span></h3>
    {entries.map(entry => {
      const reply = entry.status === "reply";
      return <div key={entry.id} className="parallel-row" data-session={entry.id} data-status={entry.status}>
        <b className="initial">{entry.id}</b>
        <div className="parallel-copy">
          <div className="row">
            <strong>{entry.title}</strong>
            {entry.status === "running" && <span className="running"><i className="dot" />执行中</span>}
            {entry.status === "waiting" && <span className="ci"><Icon name="clock" />等待</span>}
          </div>
          <p>{entry.summary}</p>
        </div>
        <button className={reply ? "primary" : "inspect"} onClick={() => open(entry)}
          aria-label={reply ? undefined : "查看会话 " + entry.id}>
          {reply ? "去会话 " + entry.id : "查看"}
        </button>
      </div>;
    })}
  </div>;
}

function SessionPreview({ card, preview, stale, back, reply }) {
  const { entry } = preview;
  const question = entry ? entry.question : preview.question;
  const pending = entry?.status === "reply" && !stale;
  return <>
    {stale && <p className="stale" role="alert">此预览已失效，请返回详情核对当前会话。</p>}
    <div className="terminal">
      <b>OMP · 会话 {entry ? entry.id + " · " + entry.title : preview.session}</b>
      {question && <p>{question}</p>}
      <p>{entry ? entry.summary : stale ? preview.next : card.next}</p>
      {entry?.notes.map(([title, text]) => <p key={title}><b>{title}</b>　{text}</p>)}
    </div>
    <p className="caption">{pending
      ? "离线演练，模拟原生会话已收到回复，不会发送消息。"
      : "离线演练，仅预览会话。不会发送答复。"}</p>
    <footer>
      <button className={pending ? "inspect" : "primary"} onClick={back}>返回详情</button>
      {pending && <button className="primary" onClick={() => { reply(entry); back(); }}>模拟已回复</button>}
    </footer>
  </>;
}

function Detail({ card, initialRecord, step, advance, close, reply }) {
  const dialog = useRef(null);
  const panel = useRef(null);
  const [preview, setPreview] = useState(null);
  const cardAt = n => scene(n).tickets.find(t => t.id === card.id);
  const [inspection, inspect] = useState({ target: card.session, id: initialRecord });
  // Reuse a historical selection only while the same session owns the task.
  useLayoutEffect(() => {
    inspect(previous => previous?.target === card.session ? previous : null);
  }, [card.session]);
  // Check skipped frames too. A stale preview must stay stale even after a full loop.
  let stale = false;
  if (preview?.entry) {
    const { id, status, question } = preview.entry;
    stale = !card.sessions.some(entry => entry.id === id && entry.status === status && entry.question === question);
  } else if (preview) {
    const end = Math.min(step, preview.step + scenes.length);
    for (let n = preview.step + 1; n <= end; n++) {
      const current = cardAt(n);
      if (current.question !== preview.question || current.session !== preview.session) {
        stale = true;
        break;
      }
    }
  }
  useLayoutEffect(() => {
    const node = dialog.current;
    node.showModal();
    return () => node.close();
  }, []);
  // Start at the top of each view, with its first action one Tab away.
  useLayoutEffect(() => {
    dialog.current.scrollTop = 0;
    panel.current.focus({ preventScroll: true });
  }, [preview]);
  const back = () => preview ? setPreview(null) : close();
  const openPreview = () => {
    inspect(null);
    setPreview({ session: card.session, question: card.question, next: card.next, step });
  };
  const demonstrate = card.id === "T01" && step % scenes.length === 0 ? advance : null;
  const openParallel = entry => setPreview({ entry });
  return <dialog ref={dialog} aria-labelledby="heading" className={preview ? "preview" : "detail"}
    onCancel={e => { e.preventDefault(); back(); }}
    onClick={e => { if (e.target === e.currentTarget) back(); }}>
    <div className="panel" ref={panel} tabIndex={-1}>
      <div className="row panel-top">
        {preview ? <b className="eyebrow">模拟终端</b> :
          <div className="meta">{card.tags.map(name => <Tag name={name} key={name} />)}</div>}
        {!preview && card.parallel && <span className="count"><Icon name="chat" />{card.sessions.length} 个并行会话</span>}
        {!preview && <button className="close" onClick={back}>关闭</button>}
      </div>
      <h2 id="heading">{card.title}</h2>
      {!preview && <p className="goal"><b>原始委托</b>{card.goal}</p>}
      {preview ? <SessionPreview card={card} preview={preview} stale={stale} back={back} reply={reply} />
      : card.parallel ? <>
        <ParallelGroup title="等你回复" entries={card.pending} open={openParallel} />
        <ParallelGroup title={card.pending.length ? "其他会话" : "全部会话"} entries={card.others} open={openParallel} />
      </> : <>
        <div className="next">
          <div>
            <div className="target">
              <span><i className="dot" />{columns[card.col].label} · 会话 {card.session}{card.question && " · " + card.question}</span>
              <WaitStatus card={card} />
            </div>
            <strong>{card.next}</strong>
          </div>
          <button className="primary" onClick={openPreview}>
            {actionLabel(card)}
          </button>
        </div>
        <SessionHistory card={card} demonstrate={demonstrate} viewed={inspection?.id}
          view={id => inspect({ target: card.session, id })} />
      </>}
    </div>
  </dialog>;
}

function App({ hash }) {
  const bench = hash === "#bench";
  const handover = hash === "#handover" || hash === "#fork";
  const { step, setStep, playing, setPlaying } = usePlayback(bench, handover);
  const board = useRef(null);
  const [filters, setFilters] = useState([]);
  const [replied, setReplied] = useState(() => new Set());
  const [selected, select] = useState(handover
    ? { id: "T01", initialRecord: hash === "#fork" ? "B" : null }
    : hash === "#parallel" ? { id: "T03" } : null);
  const toggle = useCallback(name => setFilters(tags =>
    tags.includes(name) ? tags.filter(tag => tag !== name) : [...tags, name]), []);
  const { note, tickets } = scene(step);
  const projected = tickets.map(card => projectReplies(card, replied));
  const shown = projected.filter(card => filters.every(tag => card.tags.includes(tag)));
  const attention = shown.filter(card => card.col === 0).length + " 件待我处理";
  const advance = () => {
    setPlaying(false);
    setStep(step + 1);
  };
  const reset = () => {
    setPlaying(false);
    setStep(0);
    setFilters([]);
    setReplied(new Set());
    select(null);
    for (const list of board.current.querySelectorAll(".cards")) list.scrollTop = 0;
  };
  useLayoutEffect(() => {
    if (bench || selected || !filters.length) return;
    const clear = e => { if (e.key === "Escape") setFilters([]); };
    window.addEventListener("keydown", clear);
    return () => window.removeEventListener("keydown", clear);
  }, [selected, filters]);
  return <div className="app" inert={bench}>
    <header>
      <div className="toolbar">
        <i className="mark" aria-hidden="true"><i/><i/><i/></i>
        <b>OMP 工作台</b>
        <span className="mode">离线演练</span>
        <span className="number">{pad(step % scenes.length + 1)} / {pad(scenes.length)}</span>
        <button onClick={advance}><Icon name="step" />下一步</button>
        <button className="primary" onClick={() => setPlaying(!playing)}>
          <Icon name={playing ? "pause" : "play"} />{playing ? "暂停" : "自动演示"}
        </button>
        <button onClick={reset}><Icon name="reset" />重置</button>
      </div>
    </header>
    <main>
      <div className="summary">
        <div>
          <div className="row"><h1>工作看板</h1><span className="total">{shown.length} 件</span></div>
          <div className="filters">
            {filters.length ? <>
              {filters.map(name => <Tag name={name} key={name} active toggle={toggle} />)}
              <button onClick={() => setFilters([])}>清空</button>
            </> : "点卡片查看详情，点标签组合筛选。"}
          </div>
        </div>
        <span className="note"><i className="dot" />{filters.length ? "筛选结果 · " + attention : note ?? attention}</span>
      </div>
      <div className="board" ref={board}>
        {columns.map(({ label, color }, index) => {
          const cards = shown.filter(card => card.col === index);
          const lane = lanes[index];
          const waiting = lane === "progress" ? cards.filter(card => card.waiting).length : 0;
          return <section key={label} className={lane} aria-label={label} style={{ "--accent": color }}>
            <h2>
              <Icon name={lane} />{label}<span className="badge">{cards.length}</span>
              {waiting > 0 && <span className="waiting-count"><Icon name="clock" />{waiting} 件等待</span>}
            </h2>
            <div className="cards">
              {!cards.length && <p className="empty">暂无匹配的工作</p>}
              {cards.map(card => <Card key={card.id} card={card} filters={filters} toggle={toggle} select={select} />)}
            </div>
          </section>;
        })}
      </div>
    </main>
    {selected && <Detail card={projected.find(card => card.id === selected.id)} initialRecord={selected.initialRecord}
      step={step} advance={advance} close={() => select(null)}
      reply={entry => setReplied(done => new Set(done).add(replyKey(selected.id, entry)))} />}
  </div>;
}

const root = createRoot(document.getElementById("root"));
function loadScene() {
  const hash = location.hash;
  document.title = "OMP 工作台";
  root.render(<App key={hash} hash={hash} />);
}
window.addEventListener("hashchange", loadScene);
loadScene();
