//! Owner-only result decisions. A submission and a human acceptance are separate facts.
use super::*;
use serde_json::{Value, json};

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capacity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub route_id: Option<i64>,
    pub ticket_id: String,
    pub event_id: String,
    pub revision: i64,
    pub delivery: Option<i64>,
    pub action: String,
    pub text: Option<String>,
    pub instance: Option<String>,
    pub config: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Sample {
    pub ticket_id: String,
    pub session_id: String,
    pub instance_id: String,
    pub tools: Vec<String>,
    pub activity: String,
}

pub fn submission(db: &Connection, ticket: &str) -> rusqlite::Result<Option<Value>> {
    let mut value=db.query_row("SELECT id,submitted,summary,disposition,feedback,needs_check,proof IS NOT NULL,decision_revision
      FROM deliveries WHERE ticket=?1 ORDER BY id DESC LIMIT 1",[ticket],|r|Ok(json!({
        "id":r.get::<_,i64>(0)?,"submitted":r.get::<_,Option<i64>>(1)?,
        "summary":r.get::<_,Option<String>>(2)?,"decision":r.get::<_,Option<String>>(3)?,
        "feedback":r.get::<_,Option<String>>(4)?,"needsCheck":r.get::<_,bool>(5)?,
        "verified":r.get::<_,bool>(6)?,"basis":r.get::<_,u64>(7)?
    }))).optional()?;
    if let Some(v) = &mut value
        && v["decision"].is_null()
    {
        v["blocked"] = json!(accept_blocker(db, ticket)?);
    }
    Ok(value)
}

// The UI may explain this check, but the write transaction must also enforce it.
fn accept_blocker(db: &Connection, ticket: &str) -> rusqlite::Result<Option<String>> {
    db.query_row("SELECT CASE
      WHEN EXISTS(SELECT 1 FROM ticket_routes x WHERE x.ticket=t.id AND x.state='queued') THEN '还有会话在排队，请先让本轮退出。'
      WHEN d.needs_check THEN '先检查中断后的改动'
      WHEN d.decision_revision<>t.decision_revision THEN '要求已变化，请退回修改'
      WHEN EXISTS(SELECT 1 FROM ticket_children WHERE ticket_id=t.id AND state NOT IN ('completed','stopped')) THEN '仍有未完成的子任务'
      WHEN EXISTS(SELECT 1 FROM questions WHERE ticket_id=t.id AND pending=1) THEN '请先处理待答问题'
      WHEN (t.scope='implement' OR d.proof IS NOT NULL OR EXISTS(SELECT 1 FROM board_targets WHERE ticket_id=t.id AND verification_required=1))
         AND NOT EXISTS(SELECT 1 FROM ticket_verifications v WHERE v.ticket_id=t.id AND v.id=d.proof
            AND v.id=(SELECT max(id) FROM ticket_verifications WHERE ticket_id=t.id)
            AND v.verifier_run IS NOT NULL AND v.basis=v.current_basis
            AND json_extract(v.basis,'$.decisionRevision')=t.decision_revision
            AND json_extract(v.assessment,'$.status')='verified')
         THEN '验证依据已更新，请要求修改并重新验证'
       END FROM tickets t JOIN deliveries d ON t.id=d.ticket WHERE t.id=?1 ORDER BY d.id DESC LIMIT 1",
       [ticket],|r|r.get(0))
}

pub fn worker(
    db: &Connection,
    run: Option<&str>,
    instance: &str,
) -> rusqlite::Result<Option<Value>> {
    let Some(run) = run else { return Ok(None) };
    db.query_row("SELECT source,limited,approval,tools,activity,sampled,CASE WHEN request GLOB 'ask:*' THEN NULL ELSE request END,instance,r.role,r.state FROM worker_info w JOIN runs r ON r.token=w.run WHERE w.run=?1",
    [run], |r|{
        let same=r.get::<_,Option<String>>(7)?.as_deref()==Some(instance);
        let tools=if same{r.get::<_,Option<String>>(3)?}else{None};
        let sampled=r.get::<_,Option<i64>>(5)?;
        let active=if same && sampled.is_some_and(|s|s>=now()-LEASE_SECONDS){r.get::<_,Option<String>>(4)?}else{None};
        Ok(json!({"role":r.get::<_,String>(8)?,"running":r.get::<_,String>(9)?=="active","source":r.get::<_,String>(0)?,"limited":r.get::<_,bool>(1)?,"approval":r.get::<_,String>(2)?,
            "tools":tools.and_then(|v|serde_json::from_str::<Vec<String>>(&v).ok()),
            "sampled":sampled,"activity":active,"request":r.get::<_,Option<String>>(6)?}))
    }).optional()
}

pub fn start_router(db: &Connection, run: &Run, launch: &Launch) -> Result<()> {
    let native = launch.native_router();
    let facts = json!({
        "scope":run.scope.name(),"request":run.text,"decisionRevision":run.evidence.decision_revision,
        "decisions":run.evidence.decisions.len(),"references":run.references.len(),
        "continuation":run.continuation,"resuming":run.board.as_ref().is_some_and(|b|b.resume_id.is_some()),
        "hasBoardWorker":launch.has_board_worker(),"hasVerifier":launch.verifier_args(run.project.as_ref()).is_some(),
        "native":native,
        "allowed":if !native {Value::Null} else {crate::launch::allowed_actions(run.scope)}
    });
    db.execute(
        "INSERT INTO route_rounds(ticket,run,started,facts) VALUES(?1,?2,?3,?4)",
        params![
            run.ticket_id,
            run.token,
            reminders::now_ms(),
            facts.to_string()
        ],
    )?;
    Ok(())
}
pub fn finish_router(
    db: &Connection,
    run: &Run,
    attempt: &Attempt,
    action: &str,
    why: Option<&str>,
) -> Result<()> {
    let (state, decision): (String, u64) = db.query_row(
        "SELECT state,decision_revision FROM tickets WHERE id=?1",
        [&run.ticket_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let (outcome, explanation) = if state == "stopped" || attempt.was_stopped() {
        ("stopped", Some("本轮已停止"))
    } else if state == "queued" && decision != run.evidence.decision_revision {
        ("superseded", Some("任务依据已变，本次未采用"))
    } else {
        (action, why)
    };
    let (proposal, reason) = attempt
        .proposal
        .as_ref()
        .map_or((None, None), |(a, b)| (Some(*a), Some(b.as_str())));
    if let Some(display) = &attempt.display
        && matches!(outcome, "dispatch" | "research" | "implement" | "clarify")
        && decision == run.evidence.decision_revision
    {
        // A failed optional display write cannot prevent settlement of a valid decision.
        let _ = db.execute(
            "UPDATE route_rounds SET facts=json_set(facts,'$.display',json(?2))
           WHERE run=?1 AND id=(SELECT min(id) FROM route_rounds WHERE ticket=?3)
             AND EXISTS(SELECT 1 FROM tickets WHERE id=?3 AND text=?4 AND finished_at IS NULL)",
            params![run.token, display.to_string(), run.ticket_id, run.text],
        );
    }
    db.execute("UPDATE route_rounds SET finished=?2,proposal=?3,reason=?4,outcome=?5,explanation=?6,diagnostic_id=?7 WHERE run=?1",
        params![run.token,reminders::now_ms(),proposal,reason,outcome,explanation,attempt.diagnostic_id()])?;
    Ok(())
}

fn route_view(db: &Connection, ticket: &str) -> Result<Vec<Value>> {
    let mut q=db.prepare("SELECT d.id,d.started,d.finished,d.facts,d.proposal,d.reason,d.outcome,d.explanation,d.diagnostic_id,
        EXISTS(SELECT 1 FROM runs w WHERE w.ticket_id=d.ticket AND w.rowid>r.rowid AND w.role='worker'
        AND NOT EXISTS(SELECT 1 FROM runs n WHERE n.ticket_id=d.ticket AND n.role='router' AND n.rowid>r.rowid AND n.rowid<w.rowid)
        AND EXISTS(SELECT 1 FROM worker_info i WHERE i.run=w.token AND i.launched=1))
        FROM route_rounds d JOIN runs r ON r.token=d.run WHERE ticket=?1 ORDER BY d.id DESC LIMIT 20")?;
    let mut out = vec![];
    for item in q.query_map([ticket], |r| {
        let mut v: Value =
            serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or_else(|_| json!({}));
        v["id"] = json!(r.get::<_, i64>(0)?);
        v["started"] = json!(r.get::<_, i64>(1)?);
        v["finished"] = json!(r.get::<_, Option<i64>>(2)?);
        for (i, key) in [
            "proposal",
            "reason",
            "outcome",
            "explanation",
            "diagnosticId",
        ]
        .into_iter()
        .enumerate()
        {
            v[key] = json!(r.get::<_, Option<String>>(i + 4)?);
        }
        v["workerStarted"] = json!(r.get::<_, bool>(9)?);
        Ok(v)
    })? {
        out.push(item?)
    }
    Ok(out)
}

fn remaining(db: &Connection, id: &str) -> rusqlite::Result<bool> {
    db.query_row("SELECT EXISTS(SELECT 1 FROM questions WHERE ticket_id=?1 AND pending)
        OR EXISTS(SELECT 1 FROM ticket_children WHERE ticket_id=?1 AND state NOT IN ('completed','stopped'))
        OR EXISTS(SELECT 1 FROM session_parks WHERE ticket_id=?1 AND status IN ('saving','saved','queued','opening','delivering'))",
        [id],|r|r.get(0))
}
fn occupied(db: &Connection, id: &str) -> rusqlite::Result<bool> {
    db.query_row("SELECT EXISTS(SELECT 1 FROM runs WHERE ticket_id=?1 AND state<>'done')
        OR EXISTS(SELECT 1 FROM run_effect_claims c JOIN runs r ON c.run_token=r.token WHERE r.ticket_id=?1)",
        [id],|r|r.get(0))
}
fn retry_safe(db: &Connection, id: &str, launch: &Launch) -> Result<bool> {
    let candidate: bool = db.query_row(
        "SELECT visibility='board' AND state IN ('clarify','failed','review','queued')
        AND NOT EXISTS (SELECT 1 FROM runs WHERE ticket_id=?1 AND role<>'router')
        AND NOT EXISTS (SELECT 1 FROM deliveries WHERE ticket=?1)
        AND EXISTS (SELECT 1 FROM board_targets b WHERE b.ticket_id=?1 AND b.resume_id IS NULL)
        AND (state<>'queued' OR paused=1) FROM tickets WHERE id=?1",
        [id],
        |r| r.get(0),
    )?;
    if !candidate || !launch.board_enabled() || occupied(db, id)? || remaining(db, id)? {
        return Ok(false);
    }
    let (cwd,loc,project):(String,String,Option<String>)=db.query_row("SELECT b.cwd,b.location_key,t.profile_id FROM tickets t JOIN board_targets b ON b.ticket_id=t.id WHERE t.id=?1",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
    let (dir, current) = board::directory(&cwd)?;
    Ok(current == loc && launch.board_profile(&dir)?.map(|p| p.id) == project)
}

impl Store {
    pub fn recheck(&mut self, ticket: &str) -> Result<bool> {
        visibility::visible(&self.db, ticket)?;
        self.reconcile_console_jobs()?;
        Ok(self.db.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM runs WHERE ticket_id=?1 AND state='unknown')",
            [ticket],
            |r| r.get(0),
        )?)
    }
    pub fn settled_for_review(&self, req: &Request) -> Result<bool> {
        if self.draining {
            return Err(Failure::Conflict);
        }
        Ok(!occupied(&self.db, &req.ticket_id)?)
    }
    pub fn inspect_task(&self, id: &str, launch: Option<&Launch>) -> Result<Value> {
        let (revision,config):(i64,Option<String>)=self.db.query_row(
            "SELECT t.revision,b.config_key FROM tickets t LEFT JOIN board_targets b ON b.ticket_id=t.id WHERE t.id=?1",
            [id], |r|Ok((r.get(0)?,r.get(1)?))).optional()?.ok_or(Failure::Missing)?;
        let mut q=self.db.prepare("SELECT id,summary,submitted,disposition,feedback,decided,EXISTS(SELECT 1 FROM ticket_routes x WHERE x.prior_delivery=deliveries.id) OR EXISTS(SELECT 1 FROM conversation_turns c WHERE c.delivery=deliveries.id) FROM deliveries WHERE ticket=?1 ORDER BY id DESC LIMIT 20")?;
        let history=q.query_map([id],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"summary":r.get::<_,Option<String>>(1)?,
            "submitted":r.get::<_,Option<i64>>(2)?,"decision":r.get::<_,Option<String>>(3)?,"feedback":r.get::<_,Option<String>>(4)?,"decided":r.get::<_,Option<i64>>(5)?,"continued":r.get::<_,bool>(6)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let current = launch.map(|l| l.config_key.as_str());
        let can_retry = launch.is_some_and(|l| retry_safe(&self.db, id, l).unwrap_or(false));
        let rules = launch.map(|l| l.worker_settings(Scope::Agent, None));
        Ok(
            json!({"routing":routing::timeline(&self.db,id)?,"rounds":route_view(&self.db,id)?,"history":history,"revision":revision,"config":current,"previous":config,
              "canRetry":can_retry,"settings":rules,"worker":launch.is_some_and(Launch::has_board_worker),
              "verifier":launch.is_some_and(|l|{let p:Option<String>=self.db.query_row("SELECT profile_id FROM tickets WHERE id=?1",[id],|r|r.get(0)).ok().flatten();l.verifier_args(p.as_deref().and_then(|v|l.configured_profile(v))).is_some()})}),
        )
    }
    pub fn sample(&mut self, sample: &Sample, token: &str) -> Result<Value> {
        self.bound_worker(&sample.ticket_id, token)?;
        if !matches!(
            sample.activity.as_str(),
            "idle" | "busy" | "draft" | "pending" | "tool" | "job" | "approval"
        ) || sample.tools.len() > 4
            || sample
                .tools
                .iter()
                .any(|x| !matches!(x.as_str(), "read" | "glob" | "grep" | "bash"))
        {
            return Err(Failure::Invalid);
        }
        let tx = self.db.transaction()?;
        let state: String = tx
            .query_row(
                "SELECT t.state FROM tickets t JOIN sessions s ON s.ticket_id=t.id
            WHERE t.id=?1 AND s.id=?2 AND s.instance=?3 AND s.run=?4 AND s.seen>=?5",
                params![
                    sample.ticket_id,
                    sample.session_id,
                    sample.instance_id,
                    token,
                    now() - LEASE_SECONDS
                ],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(Failure::Conflict)?;
        let tools = json!(sample.tools).to_string();
        let fresh=tx.execute("UPDATE worker_info SET tools=?2,activity=?3,sampled=?4,instance=?5 WHERE run=?1 AND (instance IS NULL OR instance=?5)",
           params![token,tools,sample.activity,now(),sample.instance_id])?;
        if fresh == 0 {
            return Err(Failure::Conflict);
        }
        let (request, submitted): (Option<String>, bool) = tx.query_row(
            "SELECT request,submitted FROM worker_info WHERE run=?1",
            [token],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let opening: Option<bool> = tx
            .query_row(
                "SELECT attached FROM conversation_opens WHERE run=?1",
                [token],
                |r| r.get(0),
            )
            .optional()?;
        #[cfg(windows)]
        let visible = crate::terminal::find(token).is_some_and(|h| h.viewing());
        #[cfg(not(windows))]
        let visible = false;
        let ending = queue::closed(&tx, &sample.ticket_id)? && opening.is_none();
        let eligible = submitted && (state == "delivered" || opening.is_some());
        let should_exit = eligible
            && !self.draining
            && (request.as_deref() == Some("leave")
                || (request.as_deref() == Some("defer") && !visible && opening != Some(false)));
        tx.commit()?;
        Ok(json!({"exit":should_exit || ending,"submitted":eligible,"ending":ending}))
    }

    pub fn review(
        &mut self,
        req: &Request,
        launch: Option<&Launch>,
        completing: bool,
    ) -> Result<bool> {
        if self.draining {
            return Err(Failure::Conflict);
        }
        let id = &req.ticket_id;
        let tx = self.db.transaction()?;
        let body = json!(req).to_string();
        let pair = matches!(req.action.as_str(), "acceptExit" | "reviseExit");
        let prior: Option<(String, bool)> = tx
            .query_row(
                "SELECT request,settled FROM review_events WHERE id=?1",
                [&req.event_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match prior {
            Some((prior, done)) if prior == body && done => return Ok(false),
            Some((prior, false)) if prior == body && pair && completing => (),
            None if !completing => (),
            _ => return Err(Failure::Conflict),
        }
        if pair
            && req.action == "reviseExit"
            && req.text.as_deref().is_none_or(|s| s.trim().is_empty())
        {
            return Err(Failure::Invalid);
        }
        visibility::visible(&tx, id)?;
        if queue::closed(&tx, id)? {
            return Err(Failure::Conflict);
        }
        let (state, revision, scope, board_task): (String,i64,String,bool) = tx.query_row(
            "SELECT state,revision,scope,EXISTS(SELECT 1 FROM board_targets WHERE ticket_id=tickets.id)
             FROM tickets WHERE id=?1", [id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
        if req.revision.checked_add(i64::from(completing)) != Some(revision) || state == "stopped" {
            return Err(Failure::Conflict);
        }
        let action = match req.action.as_str() {
            "acceptExit" if completing => "accept",
            "reviseExit" if completing => "revise",
            "acceptExit" | "reviseExit" => "leave",
            action => action,
        };
        if action == "withdraw" {
            let seq = req.route_id.ok_or(Failure::Invalid)?;
            if tx.execute("UPDATE ticket_routes SET state='cancelled' WHERE seq=?1 AND ticket=?2 AND state='queued'",params![seq,id])?!=1{return Err(Failure::Conflict)}
            tx.execute("UPDATE tickets SET revision=revision+1 WHERE id=?1", [id])?;
        } else if action == "retry" {
            let l = launch.ok_or(Failure::Conflict)?;
            if req.config.as_deref() != Some(&l.config_key) || !retry_safe(&tx, id, l)? {
                return Err(Failure::Conflict);
            }
            let cwd: String = tx.query_row(
                "SELECT cwd FROM board_targets WHERE ticket_id=?1",
                [id],
                |r| r.get(0),
            )?;
            let profile = l.board_profile(Path::new(&cwd))?;
            tx.execute(
                "UPDATE board_targets SET config_key=?2 WHERE ticket_id=?1",
                params![id, l.config_key],
            )?;
            tx.execute("UPDATE tickets SET state='queued',queue_mode='normal',revision=revision+1,paused=0,execution=NULL,waiting='等待重新分派',profile_pin=?2 WHERE id=?1",params![id,profile.map(|p|p.pin)])?;
        } else {
            let (version, checked): (i64, bool) = tx
                .query_row(
                    "SELECT id,needs_check FROM deliveries WHERE ticket=?1 AND disposition IS NULL
                 ORDER BY id DESC LIMIT 1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?
                .ok_or(Failure::Conflict)?;
            if state != "delivered"
                || req.delivery != Some(version)
                || tx.query_row(
                    "SELECT max(id)<>?2 FROM deliveries WHERE ticket=?1",
                    params![id, version],
                    |r| r.get::<_, bool>(0),
                )?
                || (matches!(req.action.as_str(), "revise" | "reviseExit")
                    && routing::queued(&tx, id)? > 0)
            {
                return Err(Failure::Conflict);
            }
            if matches!(req.action.as_str(), "accept" | "acceptExit")
                && accept_blocker(&tx, id)?.is_some()
            {
                return Err(Failure::Conflict);
            }
            match action {
                "leave" | "defer" | "cancelExit" | "interrupt" => {
                    let instance = req.instance.as_deref().ok_or(Failure::Invalid)?;
                    let op = if action == "cancelExit" {
                        None
                    } else {
                        Some(action)
                    };
                    let changed=tx.execute("UPDATE worker_info SET request=?1 WHERE run IN
                        (SELECT r.token FROM runs r JOIN sessions s ON s.run=r.token WHERE r.ticket_id=?2 AND r.state='active' AND r.role='worker' AND s.instance=?3 AND s.ticket_id=r.ticket_id)
                        AND request IS NOT 'interrupt' AND
                        (?1='interrupt' OR (?1 IS NULL AND request IS NOT NULL) OR
                         (instance=?3 AND sampled>=?4 AND (?1='defer' OR activity='idle')))",
                        params![op,id,instance,now()-LEASE_SECONDS])?;
                    if changed != 1 {
                        return Err(Failure::Conflict);
                    }
                    tx.execute("UPDATE tickets SET revision=revision+1 WHERE id=?1", [id])?;
                }
                "abandon" => {
                    tx.execute("UPDATE deliveries SET disposition='abandon',decided=unixepoch() WHERE id=?1",[version])?;
                    tx.execute("UPDATE tickets SET state='stopped',waiting=NULL,paused=0,revision=revision+1 WHERE id=?1",[id])?;
                    handoff::stop(&tx, id)?;
                }
                "accept" | "revise" => {
                    if occupied(&tx, id)? || remaining(&tx, id)? || checked {
                        return Err(Failure::Conflict);
                    }
                    let revise = action == "revise";
                    let feedback = if revise {
                        Some(
                            req.text
                                .as_deref()
                                .map(str::trim)
                                .filter(|v| !v.is_empty())
                                .ok_or(Failure::Invalid)?,
                        )
                    } else {
                        None
                    };
                    tx.execute("UPDATE deliveries SET disposition=?2,feedback=?3,feedback_revision=?4,decided=unixepoch() WHERE id=?1",params![version,action,feedback,revision])?;
                    if let Some(feedback) = feedback {
                        let manual = !board_task && scope == "manual";
                        if board_task {
                            let l = launch.ok_or(Failure::Conflict)?;
                            if !l.board_enabled() || board::target(&tx, id, l)?.is_none() {
                                return Err(Failure::Conflict);
                            }
                            if tx.execute("UPDATE board_targets SET request_text=request_text||char(10)||'本人要求修改：'||?2 WHERE ticket_id=?1 AND length(CAST(request_text AS BLOB))+length(CAST(?2 AS BLOB))<60000",params![id,feedback])?!=1{return Err(Failure::Invalid)}
                        } else if !manual {
                            let l = launch.ok_or(Failure::Conflict)?;
                            if !l.dispatch_enabled() {
                                return Err(Failure::Conflict);
                            }
                            let (profile, pin): (Option<String>, Option<String>) = tx.query_row(
                                "SELECT profile_id,profile_pin FROM tickets WHERE id=?1",
                                [id],
                                |r| Ok((r.get(0)?, r.get(1)?)),
                            )?;
                            l.pinned_profile(profile.as_deref(), pin.as_deref())?;
                            if profile.is_none() {
                                let pinned:Option<String>=tx.query_row("SELECT w.config_key FROM worker_info w JOIN runs r ON w.run=r.token
                                    WHERE r.ticket_id=?1 AND r.role='worker' ORDER BY r.rowid DESC LIMIT 1",[id],|r|r.get(0)).optional()?;
                                if pinned.as_ref() != Some(&l.config_key) {
                                    return Err(Failure::Conflict);
                                }
                            }
                        }

                        tx.execute("UPDATE tickets SET state=?2,waiting=?3,execution=NULL,revision=revision+1 WHERE id=?1",
                            params![id,if manual{"active"}else{"queued"},if manual{"已要求修改，请在原会话继续"}else{"已要求修改，等待分派"}])?;
                    } else {
                        tx.execute(
                            "UPDATE tickets SET revision=revision+1,waiting=NULL WHERE id=?1",
                            [id],
                        )?;
                    }
                }
                _ => return Err(Failure::Invalid),
            }
        }
        let wait = pair && !completing;
        if completing {
            tx.execute(
                "UPDATE review_events SET settled=1 WHERE id=?1",
                [&req.event_id],
            )?;
        } else {
            tx.execute(
                "INSERT INTO review_events(id,ticket,request,settled) VALUES(?1,?2,?3,?4)",
                params![req.event_id, id, body, !wait],
            )?;
        }
        tx.commit()?;
        Ok(wait)
    }
}
