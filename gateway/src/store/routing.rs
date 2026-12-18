//! Resolve a ticket before reserving execution. The local stage of the Router
//! only ranks visible, same-directory summaries. It never delegates work.
use super::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkItem {
    pub source: String,
    pub project: String,
    pub id: String,
}

impl WorkItem {
    pub fn lookup(&self, db: &Connection) -> Result<Option<String>> {
        for s in [&self.source, &self.project, &self.id] {
            if s.len() > 256
                || s.trim().is_empty()
                || s.trim() != s
                || s.chars().any(char::is_control)
            {
                return Err(Failure::Invalid);
            }
        }
        Ok(db
            .query_row(
                "SELECT ticket FROM work_item_routes WHERE source=?1 AND project=?2 AND item=?3",
                params![self.source, self.project, self.id],
                |r| r.get(0),
            )
            .optional()?)
    }
    pub fn bind(&self, db: &Connection, ticket: &str) -> Result<()> {
        if let Some(prior) = self.lookup(db)? {
            if prior != ticket {
                return Err(Failure::Conflict);
            }
        } else {
            db.execute(
                "INSERT INTO work_item_routes(source,project,item,ticket) VALUES(?1,?2,?3,?4)",
                params![self.source, self.project, self.id, ticket],
            )?;
        }
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Routing {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ticket_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work_item: Option<WorkItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub choice: Option<Choice>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Choice {
    pub offer_id: String,
    pub join: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Offer {
    pub offer_id: String,
    pub ticket_id: String,
    pub title: String,
    pub reason: String,
    pub sessions: i64,
    pub completed: bool,
}
#[derive(Serialize)]
#[serde(untagged)]
pub enum Response {
    Accepted(Receipt),
    Recommend { recommendation: Offer },
}
pub enum Destination {
    Offer(Offer),
    Ticket {
        target: Option<String>,
        reason: String,
    },
}

// Use words for identifiers and languages with spaces. Chinese/Japanese
// adjacent pairs keep a subject recognizable after edits to a sentence.
fn terms(raw: &str) -> BTreeSet<String> {
    let mut tokens = BTreeSet::new();
    let mut word = String::new();
    let mut last = None;
    let mut push = |s: String| {
        if s.chars().count() >= 2
            && !matches!(
                s.as_str(),
                "一个"
                    | "修改"
                    | "任务"
                    | "帮我"
                    | "帮忙"
                    | "处理"
                    | "一下"
                    | "这个"
                    | "需要"
                    | "支持"
                    | "功能"
                    | "增加"
                    | "优化"
                    | "继续"
                    | "新增"
                    | "修复"
                    | "问题"
                    | "检查"
                    | "测试"
                    | "可以"
                    | "创建"
                    | "the"
                    | "to"
                    | "please"
                    | "and"
                    | "in"
                    | "on"
                    | "for"
                    | "fix"
                    | "add"
                    | "check"
                    | "test"
            )
        {
            tokens.insert(s);
        }
    };
    for c in raw.chars().take(720).chain(std::iter::once(' ')) {
        if matches!(c,'\u{3400}'..='\u{9fff}'|'\u{3040}'..='\u{30ff}'|'\u{20000}'..='\u{2fa1f}') {
            if !word.is_empty() {
                push(std::mem::take(&mut word));
            }
            if let Some(old) = last {
                push(format!("{old}{c}"));
            }
            last = Some(c);
        } else {
            last = None;
            if c.is_alphanumeric() {
                word.extend(c.to_lowercase());
            } else if !word.is_empty() {
                push(std::mem::take(&mut word));
            }
        }
    }
    tokens
}
// Give the owner a complete matching phrase, not a two-character fragment
// cut across a Chinese word boundary. Only the best few spans are displayed.
fn match_reason(input: &str, candidate: &str) -> String {
    let text = input.chars().take(720).collect::<String>().to_lowercase();
    let mut spans = Vec::<String>::new();
    for token in candidate.split(|c: char| !c.is_alphanumeric()) {
        let letters: Vec<_> = token.to_lowercase().chars().take(160).collect();
        let mut i = 0;
        while i + 3 <= letters.len() {
            let mut prefix: String = letters[i..i + 3].iter().collect();
            if !text.contains(&prefix) {
                i += 1;
                continue;
            }
            i += 3;
            while i < letters.len() && prefix.chars().count() < 20 {
                prefix.push(letters[i]);
                if !text.contains(&prefix) {
                    prefix.pop();
                    break;
                }
                i += 1;
            }
            if !spans.contains(&prefix) {
                spans.push(prefix);
            }
        }
    }
    spans.sort_by_key(|s| std::cmp::Reverse(s.chars().count()));
    match spans.as_slice() {
        [] => "同一项目，任务内容相近。".into(),
        [one] => format!("同一项目，都提到了「{one}」。"),
        [a, b, ..] => format!("同一项目，都提到了「{a}」和「{b}」。"),
    }
}

fn rank(input: &str, query: &BTreeSet<String>, title: &str, body: &str) -> Option<(usize, String)> {
    if !input.trim().is_empty()
        && (input.trim().eq_ignore_ascii_case(title.trim())
            || input.trim().eq_ignore_ascii_case(body.trim()))
    {
        return Some((5000, "同一项目，任务内容相同。".into()));
    }
    let mut best = None;
    for text in [title, body] {
        let candidate = terms(text);
        let shared: Vec<_> = query.intersection(&candidate).collect();
        let n = shared.len();
        let smaller = query.len().min(candidate.len());
        if n == 0
            || (n < 2 && !shared.iter().any(|v| v.chars().count() >= 5))
            || (n * 3 < smaller && n < 5)
        {
            continue;
        }
        let score = 1000 * n / (query.len() + candidate.len()) + 250 * n / smaller + 12 * n.min(12);
        if best.as_ref().is_none_or(|(prev, _)| *prev < score) {
            best = Some((score, match_reason(input, text)));
        }
    }
    best
}

pub fn base_body(req: &board::Submission) -> String {
    let mut original = req.clone();
    if let Some(r) = original.route.as_mut() {
        r.choice = None;
    }
    serde_json::to_string(&original).expect("serialized submission")
}

fn fingerprint(input: &board::Submission) -> String {
    format!("{:x}", Sha256::digest(base_body(input)))
}

// The initial ranking and the owner's confirmation must share the same
// eligibility rules. Ordinary activity on a live card doesn't invalidate it.
const ELIGIBLE: &str = "
    FROM tickets t JOIN board_targets b ON b.ticket_id=t.id
    WHERE b.location_key=?1 AND b.config_key IS ?2 AND t.visibility='board' AND t.finished_at IS NULL
    AND (t.paused=0 OR (b.config_key IS NULL AND t.state='queued'))
    AND t.state IN ('working','delivered','queued','routing','ready','verifying','waiting_children','waiting_deployment','verification_ready')
    AND NOT EXISTS (SELECT 1 FROM runs WHERE ticket_id=t.id AND state='unknown')
    AND NOT EXISTS (SELECT 1 FROM activities WHERE ticket=t.id AND needs_check)";

fn candidate(
    db: &Connection,
    input: &board::Submission,
    location: &str,
) -> Result<Option<(String, String)>> {
    let query = terms(&input.text);
    let mut q = db.prepare(&format!(
        "SELECT t.id,t.title,substr(b.request_text,1,720)
        {ELIGIBLE} ORDER BY t.rowid DESC LIMIT 256"
    ))?;
    let mut rows = q.query(params![location, input.config])?;
    let mut best = None;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        if let Some((score, why)) = rank(
            &input.text,
            &query,
            &row.get::<_, String>(1)?,
            &row.get::<_, String>(2)?,
        ) && best.as_ref().is_none_or(|(old, _, _)| score > *old)
        {
            best = Some((score, id, why));
        }
    }
    Ok(best.map(|(_, id, why)| (id, why)))
}
fn eligible(
    db: &Connection,
    target: &str,
    location: &str,
    input: &board::Submission,
) -> Result<bool> {
    Ok(db.query_row(
        &format!("SELECT EXISTS(SELECT 1 {ELIGIBLE} AND t.id=?3)"),
        params![location, input.config, target],
        |r| r.get(0),
    )?)
}

fn offer(db: &Connection, input: &board::Submission, location: &str) -> Result<Offer> {
    let mut row=db.query_row("SELECT o.nonce,t.id,t.title,o.reason,
            (SELECT count(*) FROM sessions WHERE ticket_id=t.id),
            t.state='delivered' AND EXISTS(SELECT 1 FROM activities d WHERE d.id=(SELECT max(id) FROM activities WHERE ticket=t.id) AND d.disposition='accept')
        FROM route_offers o JOIN tickets t ON t.id=o.ticket WHERE o.event_id=?1 AND o.location_key=?2
        AND o.decision_revision=t.decision_revision AND o.move_seq IS t.move_seq
        AND o.accepted IS (SELECT max(id) FROM activities WHERE ticket=t.id AND disposition='accept')",
        params![input.event_id,location],|r|Ok(Offer{offer_id:r.get(0)?,ticket_id:r.get(1)?,title:r.get(2)?,reason:r.get(3)?,sessions:r.get(4)?,completed:r.get(5)?})).optional()?.ok_or(Failure::Conflict)?;
    if !eligible(db, &row.ticket_id, location, input)? {
        return Err(Failure::Conflict);
    }
    row.title=db.query_row("SELECT t.text,(SELECT json_extract(facts,'$.display.title') FROM route_rounds WHERE ticket=t.id ORDER BY id LIMIT 1) FROM tickets t WHERE t.id=?1",
        [&row.ticket_id],|r|Ok(r.get::<_,Option<String>>(1)?.unwrap_or_else(||presentation::local_title(&row.title,&r.get::<_,String>(0).unwrap_or_default()))))?;
    Ok(row)
}

// Call inside the receipt transaction. Only an explicit target or the exact
// nonce issued for this event can attach a request. Text is never authority.
pub fn resolve(
    db: &Connection,
    input: &board::Submission,
    location: &str,
    original: Option<&str>,
) -> Result<Destination> {
    let previous = db
        .query_row(
            "SELECT request,nonce FROM route_offers WHERE event_id=?1",
            [&input.event_id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?;
    let plain = |reason: &str| {
        Ok(Destination::Ticket {
            target: None,
            reason: reason.into(),
        })
    };
    let Some(route) = &input.route else {
        if previous.is_some() {
            return Err(Failure::Conflict);
        }
        return plain("按原入口交办");
    };
    let bound = route
        .work_item
        .as_ref()
        .map(|w| w.lookup(db))
        .transpose()?
        .flatten();
    if let Some((body, nonce)) = previous {
        if fingerprint(input) != body || bound.is_some() {
            return Err(Failure::Conflict);
        }
        if let Some(choice) = &route.choice {
            if nonce != choice.offer_id {
                return Err(Failure::Conflict);
            }
            if !choice.join {
                return plain("你选择了新建工单，原卡保持不变。");
            }
            let rec = offer(db, input, location)?;
            return Ok(Destination::Ticket {
                target: Some(rec.ticket_id),
                reason: format!("{}你选择了加入原卡。", rec.reason),
            });
        }
        return Ok(Destination::Offer(offer(db, input, location)?));
    }
    if route.choice.is_some() {
        return Err(Failure::Conflict);
    }
    if let Some(pinned) = original {
        if route.ticket_id.as_deref().is_some_and(|t| t != pinned)
            || bound.as_deref().is_some_and(|t| t != pinned)
        {
            return Err(Failure::Conflict);
        }
        if input.session.is_some() && eligible(db, pinned, location, input)? {
            return Ok(Destination::Ticket {
                target: Some(pinned.into()),
                reason: "已核实原会话和工单，接续该会话。".into(),
            });
        }
        return plain(if input.session.is_some() {
            "沿用原会话绑定的工单。"
        } else {
            "补充原卡的任务说明。"
        });
    }
    if let Some(target) = route.ticket_id.as_ref().or(bound.as_ref()) {
        if bound.as_ref().is_some_and(|b| b != target) || !eligible(db, target, location, input)? {
            return Err(Failure::Conflict);
        }
        return Ok(Destination::Ticket {
            target: Some(target.clone()),
            reason: if route.ticket_id.is_some() {
                "你指定了原工单。"
            } else {
                "来源、项目和工单号与原卡一致。"
            }
            .into(),
        });
    }
    if input.session.is_some() {
        return plain("按指定的 OMP 会话接续。");
    }
    if route.work_item.is_some() {
        return plain("该来源和项目首次收到此工单。");
    }
    // A dedicated, leading workbench reference uses the exact short id
    // displayed by the card. Embedded references and imported text never do.
    if let Some(key) = input
        .text
        .split_whitespace()
        .next()
        .and_then(|w| w.strip_prefix('#'))
    {
        let short = key.starts_with('…');
        let key = key.strip_prefix('…').unwrap_or(key);
        if (short && key.len() == 8 && key.bytes().all(|c| c.is_ascii_hexdigit()))
            || uuid::Uuid::parse_str(key).is_ok()
        {
            let mut q=db.prepare("SELECT id FROM tickets WHERE lower(id)=lower(?1) OR (length(?1)=8 AND lower(substr(id,-8))=lower(?1)) LIMIT 2")?;
            let ids = q
                .query_map([key], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if ids.len() != 1 || !eligible(db, &ids[0], location, input)? {
                return Err(Failure::Conflict);
            }
            return Ok(Destination::Ticket {
                target: Some(ids[0].clone()),
                reason: "任务开头指定了工作台工单号。".into(),
            });
        }
    }
    if let Some((target, why)) = candidate(db, input, location)? {
        db.execute("INSERT INTO route_offers(event_id,nonce,request,ticket,location_key,decision_revision,move_seq,reason,accepted)
            SELECT ?1,?2,?3,id,?4,decision_revision,move_seq,?5,(SELECT max(id) FROM activities WHERE ticket=?6 AND disposition='accept') FROM tickets WHERE id=?6",
            params![input.event_id,id(),fingerprint(input),location,why,target])?;
        return Ok(Destination::Offer(offer(db, input, location)?));
    }
    plain("没有匹配的工单，新建一张卡。")
}

// Each confirmation creates exactly one entry. A busy ticket keeps the
// instruction it is running; only advance() may install the next one.
pub fn board_order(
    db: &Connection,
    input: &board::Submission,
    ticket: &str,
    queued: bool,
    why: &str,
) -> Result<()> {
    if let Some(key) = input.route.as_ref().and_then(|r| r.work_item.as_ref()) {
        key.bind(db, ticket)?;
    }
    let mut stamp = input.session.as_ref().map(|s| s.updated_at.clone());
    if queued && let Some(session) = &input.session {
        if session.ticket_id.as_deref()==Some(ticket){
            let digest=resume_digest(db,session,input.config.as_deref())?.ok_or(Failure::Conflict)?;
            stamp=Some(format!("bound:{digest}"));
        } else if db.query_row("SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1 UNION ALL SELECT 1 FROM board_targets WHERE resume_id=?1 UNION ALL SELECT 1 FROM ticket_routes WHERE resume_id=?1 AND state='queued')",
            [&session.session_id],|r|r.get::<_,bool>(0))?{
            return Err(Failure::Conflict);
        }
    }
    if !queued {
        retire(db, ticket)?;
    }
    db.execute("INSERT INTO ticket_routes(ticket,actor,event_id,state,reason,created,decision_revision,config,resume_id,stamp)
        SELECT id,'board',?2,?3,?4,?5,decision_revision,?6,?7,?8 FROM tickets WHERE id=?1",
        params![ticket,input.event_id,if queued{"queued"}else{"current"},why,reminders::now_ms(),
          input.config,input.session.as_ref().map(|s|&s.session_id),stamp])?;
    db.execute(
        "DELETE FROM route_offers WHERE event_id=?1",
        [&input.event_id],
    )?;
    Ok(())
}
fn retire(db: &Connection, ticket: &str) -> Result<()> {
    db.execute(
        "UPDATE ticket_routes SET state='past' WHERE ticket=?1 AND state='current'",
        [ticket],
    )?;
    Ok(())
}
pub fn queued(db: &Connection, id: &str) -> rusqlite::Result<i64> {
    db.query_row(
        "SELECT count(*) FROM ticket_routes WHERE ticket=?1 AND state='queued'",
        [id],
        |r| r.get(0),
    )
}
// A response is safe to show and to put to sleep. Only an explicit release
// on THIS request allows an automatic handoff. An old Worker cannot tell us
// whether its "deliver" was a question or an actual return of execution.
pub fn held_head(db: &Connection, ticket: &str) -> rusqlite::Result<Option<i64>> {
    db.query_row(
        "SELECT min(x.seq) FROM ticket_routes x JOIN tickets t ON t.id=x.ticket
        JOIN board_targets b ON b.ticket_id=t.id
        JOIN activities a ON a.id=(SELECT max(id) FROM activities WHERE ticket=t.id)
        WHERE x.ticket=?1 AND x.state='queued' AND t.state='delivered' AND t.finished_at IS NULL
          AND (a.event_id IS NOT b.event_id OR a.kind NOT IN ('release','verified'))",
        [ticket],
        |r| r.get(0),
    )
}

pub fn advance(db: &Connection) -> Result<()> {
    advance_ready(db, None)
}

// An owner release is an immediate, versioned transition for exactly one
// queued request. Never persist a release that can be inherited by another.
pub(super) fn advance_ready(db: &Connection, owner: Option<(&str, i64)>) -> Result<()> {
    let mut q=db.prepare("SELECT x.seq,x.ticket,x.actor,x.event_id,x.resume_id,x.stamp,d.id
        FROM ticket_routes x JOIN tickets t ON x.ticket=t.id
        JOIN activities d ON d.id=(SELECT max(id) FROM activities WHERE ticket=t.id)
        LEFT JOIN board_targets b ON b.ticket_id=t.id
        WHERE x.state='queued' AND t.visibility='board' AND t.state='delivered'
        AND ((?2 IS NULL AND (b.ticket_id IS NULL OR (d.event_id=b.event_id AND d.kind IN ('release','verified'))))
          OR (t.id=?2 AND x.seq=?3 AND b.ticket_id IS NOT NULL AND x.actor='board'))
        AND t.finished_at IS NULL AND (?2 IS NOT NULL OR t.queue_mode IN ('normal','auto')) AND t.paused=0 AND x.decision_revision=t.decision_revision AND NOT d.needs_check
        AND x.seq=(SELECT min(seq) FROM ticket_routes WHERE ticket=t.id AND state='queued')
        AND NOT EXISTS(SELECT 1 FROM runs WHERE ticket_id=t.id AND state<>'done')
        AND NOT EXISTS(SELECT 1 FROM run_effect_claims c JOIN runs r ON r.token=c.run_token WHERE r.ticket_id=t.id)
        AND NOT EXISTS(SELECT 1 FROM session_parks WHERE ticket_id=t.id AND status IN ('saved','queued','opening','saving','delivering'))
        AND NOT EXISTS(SELECT 1 FROM questions WHERE ticket_id=t.id AND pending)
        AND NOT EXISTS(SELECT 1 FROM ticket_children WHERE ticket_id=t.id AND state NOT IN ('completed','stopped'))
        AND NOT EXISTS(SELECT 1 FROM sessions WHERE ticket_id=t.id AND seen>=?1)")?;
    let ready = q
        .query_map(
            params![
                now() - LEASE_SECONDS,
                owner.map(|v| v.0),
                owner.map(|v| v.1)
            ],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, i64>(6)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if owner.is_some() && ready.len() != 1 {
        return Err(Failure::Conflict);
    }
    for (seq, ticket, actor, event, resume, stamp, delivery) in ready {
        if actor == "board" {
            let changed=db.execute("UPDATE board_targets SET event_id=?2, request_text=(SELECT json_extract(body,'$.text') FROM board_submissions WHERE ticket_id=?1 AND event_id=?2),
                resume_id=?3,stamp=?4 WHERE ticket_id=?1 AND resume_id IS NULL AND EXISTS(SELECT 1 FROM ticket_routes x WHERE x.seq=?5 AND (x.config IS NULL OR x.config=board_targets.config_key))",
                params![ticket,event,resume,stamp,seq])?;
            if changed != 1 {
                if owner.is_some() {
                    return Err(Failure::Conflict);
                }
                continue;
            }
        }
        retire(db, &ticket)?;
        db.execute(
            "UPDATE ticket_routes SET state='current',prior_delivery=?2,started_revision=(SELECT revision+1 FROM tickets WHERE id=ticket_routes.ticket) WHERE seq=?1",
            params![seq, delivery],
        )?;
        // Only apply this request's preference when it reaches the front.
        // Joining a live ticket cannot change what its current Worker is doing.
        db.execute("UPDATE tickets SET state='queued',revision=revision+1,execution=NULL,waiting='已加入原卡，等待分派',
            queue_mode=CASE WHEN ?2='board' AND EXISTS(
              SELECT 1 FROM board_submissions WHERE ticket_id=?1 AND event_id=?3 AND json_extract(body,'$.manual')=1
            ) THEN 'manual' ELSE 'normal' END WHERE id=?1",params![ticket,actor,event])?;
    }
    Ok(())
}

pub fn native(db: &Connection, ticket: &str, s: &Binding) -> Result<()> {
    // /workbench new and link are explicit owner choices. A reconnect is not
    // another assignment and never sends the original prompt again.
    let why = if s.ticket_id.is_none() {
        "本人从 OMP 新建工单。"
    } else {
        "本人从 OMP 关联这个会话。"
    };
    db.execute("INSERT OR IGNORE INTO ticket_routes(ticket,actor,event_id,state,reason,created,decision_revision)
        SELECT id,'native',?2,'recorded',?3,?4,decision_revision FROM tickets WHERE id=?1",
        params![ticket,format!("{}:{}",ticket,s.session_id),why,reminders::now_ms()])?;
    Ok(())
}

pub fn intake(
    db: &Connection,
    actor: Ingress,
    event: &Inbox,
    profile: Option<&ProfilePin>,
    config: Option<&str>,
    item: &WorkItem,
    ticket: &str,
    body: &str,
) -> Result<Receipt> {
    // Cross-source updates are facts, not commands for the host's full Worker.
    let same:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM tickets t JOIN receipts r ON r.ticket_id=t.id
        WHERE t.id=?1 AND r.actor=?2 AND t.scope=?3 AND t.profile_id IS ?4 AND t.profile_pin IS ?5
          AND t.visibility='board' AND t.finished_at IS NULL AND t.paused=0 AND t.state IN ('working','delivered','ready','routing','queued','verifying','verification_ready','waiting_children','waiting_deployment')
          AND NOT EXISTS(SELECT 1 FROM runs WHERE ticket_id=t.id AND state='unknown')
          AND NOT EXISTS(SELECT 1 FROM board_targets WHERE ticket_id=t.id)
          AND json_extract(r.body,'$.cwd') IS ?6 AND json_extract(r.body,'$.projectId') IS ?7
          AND NOT EXISTS(SELECT 1 FROM worker_info w JOIN runs r ON r.token=w.run WHERE r.ticket_id=t.id AND w.config_key<>?8))",
        params![ticket,actor.name(),event.scope.unwrap_or(Scope::Research).name(),profile.map(|p|&p.id),profile.map(|p|&p.pin),event.cwd,event.project_id,config],|r|r.get(0))?;
    let queued=same && !event.paused && config.is_some() && db.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM activities WHERE ticket=?1 AND disposition='accept' AND id=(SELECT max(id) FROM activities WHERE ticket=?1))",
        [ticket],|r|r.get::<_,bool>(0))?;
    let why = if queued {
        "外部工单匹配，按原来源和授权继续。"
    } else {
        "外部工单匹配，仅记录关联，未派工。"
    };
    if queued {
        db.execute(
            "UPDATE tickets SET revision=revision+1 WHERE id=?1",
            [ticket],
        )?;
    }
    let receipt = Receipt {
        receipt_id: id(),
        ticket_id: ticket.into(),
        revision: db.query_row("SELECT revision FROM tickets WHERE id=?1", [ticket], |r| {
            r.get(0)
        })?,
        state: if queued { "attached" } else { "recorded" }.into(),
    };
    let response = serde_json::to_string(&receipt).expect("receipt");
    db.execute("INSERT INTO ticket_routes(ticket,actor,event_id,state,reason,created,decision_revision,request,response,receipt_id,config)
        SELECT id,?2,?3,?4,?5,?6,decision_revision,?7,?8,?9,?10 FROM tickets WHERE id=?1",
        params![ticket,actor.name(),event.event_id,if queued{"queued"}else{"recorded"},format!("{} {} / {}",why,item.project,item.id),reminders::now_ms(),body,response,receipt.receipt_id,config])?;
    Ok(receipt)
}

pub fn timeline(db: &Connection, ticket: &str) -> Result<Vec<Value>> {
    let mut q=db.prepare("SELECT x.actor,x.state,x.reason,x.created,
        substr(coalesce(json_extract(b.body,'$.text'),json_extract(x.request,'$.text')),1,240),x.seq
        FROM ticket_routes x LEFT JOIN board_submissions b ON x.actor='board' AND b.event_id=x.event_id
        WHERE x.ticket=?1 ORDER BY x.state='queued' DESC,x.seq DESC LIMIT 20")?;
    let result=q.query_map([ticket],|r|Ok(json!({"id":r.get::<_,i64>(5)?,"origin":r.get::<_,String>(0)?,"state":r.get::<_,String>(1)?,
        "reason":r.get::<_,String>(2)?,"created":r.get::<_,i64>(3)?,"request":r.get::<_,Option<String>>(4)?})))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rank_by_subject_not_generic_task_words() {
        let q = "单独开个会话，补测订单导出里的退款状态。";
        let why = rank(q, &terms(q), "订单导出增加退款状态", "").unwrap().1;
        assert!(why.contains("订单导出") && why.contains("退款状态"));
        assert!(rank(q, &terms(q), "修复密码重置失败", "").is_none());
        assert!(rank("帮我检查一下", &terms("帮我检查一下"), "帮我测试一下", "").is_none());
    }
}

// Picking a previously managed session is an explicit instruction to use
// that session. Only a clean prior primary, in this ticket, may be reused.
pub fn resume_digest(
    db: &Connection,
    item: &crate::picker::Candidate,
    config: Option<&str>,
) -> Result<Option<String>> {
    Ok(db.query_row("SELECT i.journal_digest FROM sessions s JOIN runs r ON r.token=s.run JOIN worker_info i ON i.run=r.token
        JOIN board_targets b ON b.ticket_id=s.ticket_id JOIN tickets t ON t.id=s.ticket_id
        WHERE s.id=?1 AND t.id=?2 AND s.cwd=?3 AND b.cwd=s.cwd AND s.seen<0 AND s.file IS NOT NULL
        AND r.state='done' AND r.role='worker' AND i.source='boardWorker' AND i.config_key=?4 AND b.config_key=?4
        AND length(i.journal_digest)=64 AND t.visibility='board' AND t.state='delivered' AND NOT t.paused
        AND b.resume_id IS NULL AND EXISTS(SELECT 1 FROM activities WHERE ticket=t.id AND session_id=s.id AND NOT needs_check)
        AND NOT EXISTS(SELECT 1 FROM sessions WHERE id=s.id AND ticket_id<>t.id)
        AND NOT EXISTS(SELECT 1 FROM sessions WHERE ticket_id=t.id AND seen>=?5)
        AND NOT EXISTS(SELECT 1 FROM runs WHERE ticket_id=t.id AND state<>'done')
        AND NOT EXISTS(SELECT 1 FROM questions WHERE ticket_id=t.id AND pending)
        AND NOT EXISTS(SELECT 1 FROM ticket_routes WHERE ticket=t.id AND state='queued')
        AND NOT EXISTS(SELECT 1 FROM run_effect_claims c JOIN runs v ON v.token=c.run_token WHERE v.ticket_id=t.id)
        AND NOT EXISTS(SELECT 1 FROM activities WHERE ticket=t.id AND needs_check)",
        params![item.session_id,item.ticket_id,item.cwd,config,now()-LEASE_SECONDS],|r|r.get(0)).optional()?)
}

pub fn resuming(db: &Connection, ticket: &str, old: &str, b: &Binding) -> Result<bool> {
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM ticket_routes x JOIN sessions s ON s.id=x.resume_id AND s.ticket_id=x.ticket
            JOIN runs r ON r.token=s.run JOIN worker_info w ON w.run=r.token
            WHERE x.ticket=?1 AND x.actor='board' AND x.state='current' AND x.resume_id=?2
             AND s.file=?3 AND s.run=?4 AND s.seen<0 AND r.state='done' AND w.source='boardWorker'
             AND x.config=w.config_key AND x.stamp='bound:' || w.journal_digest AND length(w.journal_digest)=64)",
            params![ticket,b.session_id,b.session_file,old],|r|r.get(0))?)
}
