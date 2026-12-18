//! Personal board order is independent of the execution state and its guards.
use super::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Change {
    #[serde(default)]
    images: Vec<String>,
    ticket_id: String,
    revision: i64,
    action: String,
    order_revision: Option<i64>,
    head: Option<i64>,
    anchor: Option<String>,
    #[serde(default)]
    after: bool,
    text: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Position {
    pos: i64,
    pub(super) mode: String,
    finished: Option<i64>,
    next: bool,
    inspecting: bool,
    pub(super) up_next: bool,
    pub(super) held_head: Option<i64>,
}

pub fn position(db: &Connection, id: &str) -> Result<Position> {
    Ok(db.query_row("SELECT queue_pos,queue_mode,finished_at,EXISTS(SELECT 1 FROM next_requests WHERE ticket=t.id),
          EXISTS(SELECT 1 FROM conversation_opens o JOIN runs r ON o.run=r.token WHERE r.ticket_id=t.id AND o.ending IS NOT NULL)
          FROM tickets t WHERE id=?1",[id],|r|Ok(Position{pos:r.get(0)?,mode:r.get(1)?,finished:r.get(2)?,next:r.get(3)?,inspecting:r.get(4)?,up_next:false,held_head:routing::held_head(db,id)?}))?)
}

pub fn order(db: &Connection) -> rusqlite::Result<i64> {
    db.query_row("SELECT queue_revision FROM board_settings", [], |r| {
        r.get(0)
    })
}

pub fn closed(db: &Connection, ticket: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM tickets WHERE id=?1 AND finished_at IS NOT NULL)",
        [ticket],
        |r| r.get(0),
    )
}

// Only an acknowledged reply can release an explicitly deferred human action.
pub fn answered(db: &Connection, ticket: &str) -> rusqlite::Result<()> {
    db.execute("UPDATE tickets SET queue_mode='normal',revision=revision+1
        WHERE id=?1 AND queue_mode='waiting' AND finished_at IS NULL AND state IN ('working','active','waiting_children')
          AND NOT EXISTS(SELECT 1 FROM questions WHERE ticket_id=?1 AND pending)",[ticket])?;
    Ok(())
}

fn reorder(db: &Connection, c: &Change) -> Result<()> {
    if c.order_revision != Some(order(db)?) {
        return Err(Failure::Conflict);
    }
    let id = &c.ticket_id;
    // Place relative to a real neighbour, even when some rows are filtered out.
    let at = if let Some(a) = &c.anchor {
        db.query_row("SELECT queue_pos+?3 FROM tickets WHERE id=?1 AND id<>?2 AND visibility='board'
          AND finished_at IS NULL AND state<>'stopped' AND (queue_mode<>'normal' OR state IN ('queued','ready'))",
          params![a,id,c.after],|r|r.get::<_,i64>(0)).optional()?.ok_or(Failure::Conflict)?
    } else {
        db.query_row("SELECT max(queue_pos)+1 FROM tickets", [], |r| r.get(0))?
    };
    db.execute(
        "UPDATE tickets SET queue_pos=queue_pos+1 WHERE queue_pos>=?1 AND id<>?2",
        params![at, id],
    )?;
    db.execute(
        "UPDATE tickets SET queue_pos=?2 WHERE id=?1",
        params![id, at],
    )?;
    Ok(())
}

impl Store {
    pub fn change_queue(&mut self, c: Change, launch: Option<&Launch>) -> Result<()> {
        if c.action != "continue" && !c.images.is_empty() {
            return Err(Failure::Invalid);
        }
        if self.draining {
            return Err(Failure::Conflict);
        }
        let tx = self.db.transaction()?;
        let ticket = &c.ticket_id;
        let (state,mode,ended,needs,accepted,paused):(String,String,bool,bool,bool,bool)=tx.query_row(
            "SELECT state,queue_mode,finished_at IS NOT NULL,
              EXISTS(SELECT 1 FROM questions WHERE ticket_id=t.id AND pending) OR state IN ('parked','clarify','failed','review','unknown')
              OR (state='delivered' AND NOT EXISTS(SELECT 1 FROM ticket_routes WHERE ticket=t.id AND state='queued'))
              OR EXISTS(SELECT 1 FROM runs WHERE ticket_id=t.id AND state='unknown'),
              state='delivered' AND coalesce((SELECT disposition='accept' FROM activities WHERE ticket=t.id ORDER BY id DESC LIMIT 1),0),paused
             FROM tickets t WHERE id=?1 AND visibility='board' AND revision=?2",
            params![ticket,c.revision],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?))).optional()?.ok_or(Failure::Conflict)?;
        let held = routing::held_head(&tx, ticket)?;
        let needs = needs || held.is_some();
        let done = ended || state == "stopped" || accepted;
        let queued = mode != "normal" || matches!(state.as_str(), "queued" | "ready");
        match c.action.as_str() {
            // A historical acceptance still appears under Ended. It must not
            // strand a newly confirmed request or release it automatically.
            "advance" if !ended && !paused && held.is_some() && held == c.head => {
                let l = launch
                    .filter(|l| l.board_enabled())
                    .ok_or(Failure::Conflict)?;
                board::target(&tx, ticket, l)?.ok_or(Failure::Conflict)?;
                routing::advance_ready(&tx, Some((ticket, held.unwrap())))?;
            }
            "finish" if !done => finish(&tx, ticket)?,
            "continue" if done => {
                if position(&tx, ticket)?.next {
                    return Err(Failure::Conflict);
                }
                // A legacy stop could leave pending questions and unfinished evidence.
                if !ended {
                    finish(&tx, ticket)?;
                }
                let text = c
                    .text
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && s.len() <= 32000 && !s.contains('\0'))
                    .ok_or(Failure::Invalid)?;
                let l = launch
                    .filter(|l| l.dispatch_enabled())
                    .ok_or(Failure::Conflict)?;
                let cwd = if let Some(external) = external_directory(&tx, ticket, l)? {
                    if !c.images.is_empty() {
                        return Err(Failure::ExternalImages);
                    }
                    external
                } else {
                    if !l.board_enabled() {
                        return Err(Failure::Conflict);
                    }
                    let cwd:String=tx.query_row("SELECT coalesce((SELECT cwd FROM board_targets WHERE ticket_id=?1),
                   (SELECT cwd FROM sessions WHERE ticket_id=?1 ORDER BY rowid DESC LIMIT 1), (SELECT cwd FROM board_settings))",[ticket],|r|r.get::<_,Option<String>>(0))?.unwrap_or_else(||l.root().to_string_lossy().into_owned());
                    l.board_profile(Path::new(&cwd))?;
                    cwd
                };
                let (_, key) = board::directory(&cwd)?;
                board::check_images(&tx, &c.images)?;
                let event = id();
                tx.execute("INSERT INTO board_submissions(event_id,body,response,ticket_id) VALUES(?1,?2,?3,?4)",
                    params![event,serde_json::json!({"text":text,"cwd":cwd,"images":c.images}).to_string(),serde_json::json!({"receiptId":id(),"ticketId":ticket,"state":"attached","revision":c.revision+1}).to_string(),ticket])?;
                tx.execute("INSERT INTO next_requests(ticket,event_id,config,body,cwd,location) VALUES(?1,?2,?3,?4,?5,?6)",
                    params![ticket,event,l.config_key,text,cwd,key])?;
                tx.execute("UPDATE tickets SET revision=revision+1,finished_at=coalesce(finished_at,unixepoch()),queue_pos=(SELECT max(queue_pos)+1 FROM tickets) WHERE id=?1",[ticket])?;
                advance(&tx, l)?;
            }
            "cancelNext" if done => {
                if tx.execute("DELETE FROM next_requests WHERE ticket=?1", [ticket])? != 1 {
                    return Err(Failure::Conflict);
                }
                tx.execute(
                    "UPDATE tickets SET revision=revision+1 WHERE id=?1",
                    [ticket],
                )?;
            }
            "prioritize" if queued && !done && !needs && mode != "waiting" && !paused => {
                if c.order_revision != Some(order(&tx)?) {
                    return Err(Failure::Conflict);
                }
                tx.execute("UPDATE tickets SET queue_pos=(SELECT min(queue_pos)-1 FROM tickets),queue_mode='auto',revision=revision+1 WHERE id=?1",[ticket])?;
            }
            "move" if queued && !done => {
                reorder(&tx, &c)?;
                tx.execute(
                    "UPDATE tickets SET revision=revision+1 WHERE id=?1",
                    [ticket],
                )?;
            }
            "returnWaiting" if !done && needs && !queued => {
                reorder(&tx, &c)?;
                tx.execute(
                    "UPDATE tickets SET queue_mode='waiting',revision=revision+1 WHERE id=?1",
                    [ticket],
                )?;
            }
            "returnAuto" | "returnManual" | "manual" | "auto"
                if !done && !needs && mode != "waiting" =>
            {
                let returning = c.action.starts_with("return");
                if returning == queued {
                    return Err(Failure::Conflict);
                }
                if returning {
                    reorder(&tx, &c)?;
                }
                let auto = matches!(c.action.as_str(), "auto" | "returnAuto");
                if auto && paused {
                    return Err(Failure::Conflict);
                }
                tx.execute(
                    "UPDATE tickets SET queue_mode=?2,revision=revision+1 WHERE id=?1",
                    params![ticket, if auto { "auto" } else { "manual" }],
                )?;
            }
            _ => return Err(Failure::Conflict),
        }
        tx.commit()?;
        Ok(())
    }
}

fn finish(db: &Connection, ticket: &str) -> Result<()> {
    db.execute(
        "INSERT INTO ticket_endings(ticket,ended,revision,previous)
       SELECT id,unixepoch(),revision,state
       FROM tickets t WHERE t.id=?1",
        [ticket],
    )?;
    db.execute(
        "UPDATE ticket_routes SET state='cancelled' WHERE ticket=?1 AND state='queued'",
        [ticket],
    )?;
    db.execute("UPDATE ticket_verifications SET assessment=json_object('status','incomplete','reason','ownerFinished')
        WHERE ticket_id=?1 AND assessment IS NULL",[ticket])?;
    db.execute("DELETE FROM route_offers WHERE ticket=?1", [ticket])?;
    db.execute(
        "UPDATE ticket_children SET state='stopped' WHERE ticket_id=?1 AND state='queued'",
        [ticket],
    )?;
    db.execute("UPDATE questions SET pending=0,version=version+1,outcome='closed' WHERE ticket_id=?1 AND pending",[ticket])?;
    db.execute("UPDATE tickets SET finished_at=unixepoch(),queue_mode='normal',paused=0,revision=revision+1,
        yielding_run=NULL,waiting=NULL WHERE id=?1",[ticket])?;
    db.execute("UPDATE session_parks SET status='cancelled' WHERE ticket_id=?1 AND status IN ('saving','saved','queued','opening','delivering')",[ticket])?;
    db.execute("DELETE FROM run_effect_claims WHERE state='held' AND run_token IN
       (SELECT run FROM session_parks WHERE ticket_id=?1 AND status='cancelled' AND digest IS NOT NULL AND run IN (SELECT token FROM runs WHERE state='done'))",[ticket])?;
    db.execute(
        "UPDATE worker_info SET request='leave' WHERE run IN
        (SELECT o.run FROM conversation_opens o JOIN runs r ON r.token=o.run WHERE r.ticket_id=?1)",
        [ticket],
    )?;
    settle(db, ticket)?;
    Ok(())
}

// Keep the runtime state until the last owned process has actually exited.
// In particular, setting 'stopped' earlier would hard-kill the active Worker.
pub fn settle(db: &Connection, ticket: &str) -> Result<()> {
    if db.execute("UPDATE tickets SET state=CASE WHEN state='delivered' THEN state ELSE 'stopped' END,revision=revision+1
        WHERE id=?1 AND finished_at IS NOT NULL AND NOT EXISTS(SELECT 1 FROM runs WHERE ticket_id=?1 AND state='active')",[ticket])?!=0{
        db.execute("UPDATE run_effect_claims SET state='uncertain' WHERE run_token IN
          (SELECT token FROM runs WHERE ticket_id=?1 AND state='done')",[ticket])?;
    }
    Ok(())
}

// An external ticket must never acquire the local board Worker's tool policy.
fn external_directory(db: &Connection, ticket: &str, l: &Launch) -> Result<Option<String>> {
    let pin:Option<(Option<String>,Option<String>)>=db.query_row(
      "SELECT profile_id,profile_pin FROM tickets t JOIN receipts r ON r.ticket_id=t.id WHERE t.id=?1
       AND NOT EXISTS(SELECT 1 FROM board_targets b WHERE b.ticket_id=t.id)",
       [ticket],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    let Some((pid, version)) = pin else {
        return Ok(None);
    };
    let project = l.pinned_profile(pid.as_deref(), version.as_deref())?;
    Ok(Some(
        project
            .map_or_else(|| l.root(), |p| p.cwd.as_path())
            .to_string_lossy()
            .into_owned(),
    ))
}

// Start only the new instruction. The prior journal, reviews and proofs remain historical.
pub fn advance(db: &Connection, l: &Launch) -> Result<()> {
    let mut q=db.prepare("SELECT n.ticket,n.event_id,n.body,n.cwd,n.location FROM next_requests n JOIN tickets t ON n.ticket=t.id
       WHERE t.finished_at IS NOT NULL AND t.visibility='board' AND n.config=?1
         AND NOT EXISTS(SELECT 1 FROM runs WHERE ticket_id=t.id AND state<>'done')
         AND NOT EXISTS(SELECT 1 FROM sessions WHERE ticket_id=t.id AND seen>=?2)
         AND NOT EXISTS(SELECT 1 FROM run_effect_claims c JOIN runs r ON c.run_token=r.token WHERE r.ticket_id=t.id)
         AND NOT EXISTS(SELECT 1 FROM activities WHERE ticket=t.id AND needs_check)")?;
    let ready = q
        .query_map(params![l.config_key, now() - LEASE_SECONDS], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, event, text, cwd, key) in ready {
        let Ok((_, actual)) = board::directory(&cwd) else {
            continue;
        };
        if key != actual {
            continue;
        }
        let Ok(external) = external_directory(db, &id, l) else {
            continue;
        };
        if let Some(original) = external {
            if original != cwd {
                continue;
            }
            let mut request: serde_json::Value = serde_json::from_str(&db.query_row(
                "SELECT body FROM receipts WHERE ticket_id=?1",
                [&id],
                |r| r.get::<_, String>(0),
            )?)
            .map_err(|_| Failure::Conflict)?;
            request["text"] = serde_json::json!(text);
            request["eventId"] = serde_json::json!(event);
            request["references"] = serde_json::json!([]);
            db.execute(
                "UPDATE ticket_routes SET state='past' WHERE ticket=?1 AND state='current'",
                [&id],
            )?;
            db.execute("UPDATE tickets SET finished_at=NULL,state='queued',queue_mode='normal',paused=0,execution=NULL,
               waiting='等 Router 分派',decision_revision=decision_revision+1,revision=revision+1,worker_scope=NULL WHERE id=?1",[&id])?;
            db.execute("INSERT INTO ticket_routes(ticket,actor,event_id,state,reason,created,decision_revision,config,request,started_revision)
               SELECT id,'owner',?2,'current','沿用原执行范围继续',?3,decision_revision,?4,?5,revision FROM tickets WHERE id=?1",
               params![id,event,reminders::now_ms(),l.config_key,request.to_string()])?;
            db.execute("DELETE FROM next_requests WHERE ticket=?1", [id])?;
            continue;
        }
        let Ok(project) = l.board_profile(Path::new(&cwd)) else {
            continue;
        };
        db.execute(
            "UPDATE ticket_routes SET state='past' WHERE ticket=?1 AND state='current'",
            [&id],
        )?;
        db.execute("UPDATE tickets SET finished_at=NULL,state='queued',queue_mode='normal',paused=0,execution=NULL,
           waiting='等 Router 分派',decision_revision=decision_revision+1,revision=revision+1,worker_scope=NULL,profile_id=?2,profile_pin=?3
           WHERE id=?1",params![id,project.as_ref().map(|p|&p.id),project.as_ref().map(|p|&p.pin)])?;
        db.execute("INSERT INTO board_targets(ticket_id,event_id,cwd,location_key,config_key,request_text)
            VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(ticket_id) DO UPDATE SET event_id=?2,cwd=?3,location_key=?4,config_key=?5,
            resume_id=NULL,stamp=NULL,request_text=?6",params![id,event,cwd,key,l.config_key,text])?;
        db.execute("INSERT INTO ticket_routes(ticket,actor,event_id,state,reason,created,decision_revision,config,started_revision)
            SELECT id,'board',?2,'current','本人在原卡继续',?3,decision_revision,?4,revision FROM tickets WHERE id=?1",params![id,event,reminders::now_ms(),l.config_key])?;
        db.execute("DELETE FROM next_requests WHERE ticket=?1", [id])?;
    }
    Ok(())
}

// Challenges live only until used, replaced, expired or the Gateway exits.
pub struct Permit {
    nonce: String,
    target: (String, i64, String),
    slots: ExecutionLimit,
    issued: std::time::Instant,
}
impl Store {
    pub fn manual_capacity(
        &mut self,
        ticket: &str,
        revision: i64,
        target: &str,
        confirmation: Option<&str>,
    ) -> Result<Option<serde_json::Value>> {
        let slots = limits::view(&self.db)?;
        let key = (ticket.to_owned(), revision, target.to_owned());
        if let Some(p) = self.permit.take()
            && confirmation == Some(p.nonce.as_str())
            && p.target == key
            && p.issued.elapsed() < Duration::from_secs(120)
            && slots.limit == p.slots.limit
            && slots.revision == p.slots.revision
            && slots.occupied <= p.slots.occupied
        {
            return Ok(None);
        }
        if slots.occupied < slots.limit {
            return Ok(None);
        }
        if confirmation.is_none() {
            return Err(Failure::Conflict);
        }
        let nonce = id();
        let prompt =
            serde_json::json!({"capacity":nonce,"occupied":slots.occupied,"limit":slots.limit});
        self.permit = Some(Permit {
            nonce,
            target: key,
            slots,
            issued: std::time::Instant::now(),
        });
        Ok(Some(prompt))
    }
}
