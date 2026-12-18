//! Owner-opened conversations keep the existing ticket and delivery unchanged
//! until the extension confirms an interactive message on the bound branch.
use super::*;
use crate::diagnostics::open::{Issue, Outcome};
use handoff::SessionAction;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Turn {
    #[serde(default)]
    pub epoch: i64,
    pub ticket_id: String,
    pub session_id: String,
    pub instance_id: String,
    pub node: String,
    pub delivery: Option<i64>,
    pub question: Option<String>,
    pub version: Option<i64>,
    pub anchor: Option<String>,
}

pub fn waiting(db: &Connection, token: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM conversation_opens WHERE run=?1)",
        [token],
        |r| r.get(0),
    )
}

// Only one exact, previously attached board Worker can be restored. A manual
// window, external intake, archived ticket or verifier never inherits its grant.
pub fn candidate(db: &Connection, ticket: &str, launch: Option<&Launch>) -> Result<Option<String>> {
    if routing::queued(db, ticket)? > 0
        && routing::held_head(db, ticket)?.is_none()
        && handoff::saved(db, ticket)?.is_none()
        && queue::position(db, ticket)?.mode != "waiting"
    {
        return Ok(None);
    }
    if queue::closed(db,ticket)? && let Some(s)=db.query_row(
        "SELECT s.id FROM sessions s JOIN tickets t ON s.ticket_id=t.id WHERE t.id=?1
         AND t.state='stopped' AND t.scope='manual' AND t.visibility='board'
         AND s.run IS NULL AND s.seen>=?2 AND s.activation IS NOT NULL
         AND NOT EXISTS(SELECT 1 FROM board_targets WHERE ticket_id=t.id)
         AND NOT EXISTS(SELECT 1 FROM next_requests WHERE ticket=t.id)
         AND NOT EXISTS(SELECT 1 FROM sessions ss WHERE ss.ticket_id=t.id AND ss.id<>s.id AND ss.seen>=?2)",
         params![ticket,now()-LEASE_SECONDS],|r|r.get(0)).optional()?{return Ok(Some(s))}
    if let Some(s) = db
        .query_row(
            "SELECT s.id FROM sessions s JOIN tickets t ON t.id=s.ticket_id
          JOIN activities d ON d.ticket=t.id AND s.id=d.session_id
          WHERE t.id=?1 AND t.scope='manual' AND t.visibility='board' AND t.state='delivered'
            AND s.run IS NULL AND s.seen>=?2 AND s.activation IS NOT NULL
            AND d.id=(SELECT max(id) FROM activities WHERE ticket=t.id)
            AND NOT EXISTS(SELECT 1 FROM next_requests WHERE ticket=t.id)
            AND NOT EXISTS(SELECT 1 FROM board_targets WHERE ticket_id=t.id)",
            params![ticket, now() - LEASE_SECONDS],
            |r| r.get(0),
        )
        .optional()?
    {
        return Ok(Some(s));
    }
    let Some(l) = launch.filter(|l| l.board_enabled() && l.host_omp()) else {
        return Ok(None);
    };
    if queue::closed(db, ticket)? {
        return Ok(db.query_row("SELECT s.id FROM sessions s JOIN runs r ON s.run=r.token JOIN worker_info w ON w.run=r.token
         JOIN tickets t ON s.ticket_id=t.id JOIN board_targets b ON t.id=b.ticket_id
         JOIN ticket_endings e ON e.seq=(SELECT max(seq) FROM ticket_endings WHERE ticket=t.id)
         WHERE t.id=?1 AND t.visibility='board' AND NOT t.paused AND t.state IN ('stopped','delivered')
           AND w.config_key=b.config_key AND b.config_key=?2 AND r.role='worker' AND w.source='boardWorker'
           AND length(w.journal_digest)=64 AND r.state='done' AND s.seen<0 AND s.file IS NOT NULL AND s.cwd=b.cwd AND b.resume_id IS NULL
           AND r.rowid=(SELECT max(rowid) FROM runs WHERE ticket_id=t.id AND role='worker')
           AND NOT EXISTS(SELECT 1 FROM next_requests WHERE ticket=t.id)
           AND NOT EXISTS(SELECT 1 FROM activities WHERE ticket=t.id AND needs_check)
           AND NOT EXISTS(SELECT 1 FROM runs WHERE ticket_id=t.id AND state<>'done')
           AND NOT EXISTS(SELECT 1 FROM sessions WHERE ticket_id=t.id AND seen>=?3)",
           params![ticket,l.config_key,now()-LEASE_SECONDS],|r|r.get(0)).optional()?);
    }
    Ok(db.query_row("SELECT s.id FROM sessions s
        JOIN tickets t ON t.id=s.ticket_id JOIN board_targets b ON b.ticket_id=t.id
        JOIN runs r ON s.run=r.token JOIN worker_info w ON w.run=r.token
        WHERE t.id=?1 AND t.visibility='board' AND t.paused=0 AND b.config_key=?2
        AND w.config_key=b.config_key AND w.source='boardWorker' AND r.role='worker' AND r.state='done'
        AND w.journal_digest IS NOT '' AND s.seen<0 AND s.file IS NOT NULL AND s.cwd=b.cwd AND b.resume_id IS NULL
        AND NOT EXISTS(SELECT 1 FROM runs WHERE ticket_id=t.id AND state<>'done')
        AND NOT EXISTS(SELECT 1 FROM sessions WHERE ticket_id=t.id AND seen>=?3)
        AND ((t.state='delivered' AND EXISTS(SELECT 1 FROM activities d WHERE d.ticket=t.id AND d.needs_check=0
            AND d.id=(SELECT max(id) FROM activities WHERE ticket=t.id) AND d.session_id=s.id
            AND (d.event_id IS NULL OR d.event_id=b.event_id) AND (d.kind IN ('reply','idle','release','external_chat') OR d.decision_revision=t.decision_revision)))
        OR (t.state='parked' AND EXISTS(SELECT 1 FROM session_parks p WHERE p.ticket_id=t.id AND p.run=r.token
            AND p.status='saved' AND p.session_id=s.id AND p.instance=s.instance AND p.file=s.file
            AND p.decision_revision=t.decision_revision AND p.digest IS NOT NULL)))",
        params![ticket,l.config_key,now()-LEASE_SECONDS],|r|r.get(0)).optional()?)
}

#[derive(PartialEq, Eq)]
pub struct Original {
    pub file: String,
    pub prior: String,
    pub park: Option<String>,
    pub digest: Option<String>,
    delivery: Option<i64>,
    ending: Option<i64>,
    // A closed, unanswered Router session may have no assistant message or session_exit.
    // Use its verified marker to open the journal, never to reopen the old question.
    closed_marker: Option<String>,
}
impl Original {
    pub fn verify(&self, session: &str) -> Outcome<(String, bool)> {
        let marker = self
            .park
            .clone()
            .or(self.closed_marker.clone())
            .unwrap_or_else(|| "@delivery".into());
        let (_, digest, chat) = handoff::checked_proof(
            (marker, self.file.clone()),
            self.digest.as_deref().map(|digest| (digest, session)),
        )?;
        Ok((digest, chat && self.ending.is_none()))
    }
}

fn original(db: &Connection, l: &Launch, a: &SessionAction) -> Outcome<Original> {
    if !l.hosted_worker(Scope::Agent, None) {
        return Err(Issue::config());
    }
    if candidate(db, &a.ticket_id, Some(l))?.as_deref() != Some(a.session_id.as_str()) {
        return Err(explain_target(db, l, a)?);
    }
    db.query_row("SELECT s.file,s.run,p.id,coalesce(p.digest,w.journal_digest),
        CASE WHEN t.state='delivered' AND finished_at IS NULL THEN (SELECT max(id) FROM activities WHERE ticket=t.id) END,
        CASE WHEN finished_at IS NOT NULL THEN (SELECT max(seq) FROM ticket_endings WHERE ticket=t.id) END,
        CASE WHEN finished_at IS NOT NULL AND t.state='stopped' AND length(w.journal_digest)=64 THEN
          (SELECT old.id FROM session_parks old JOIN questions q ON q.id=old.question
           WHERE old.ticket_id=t.id AND old.session_id=s.id AND old.file=s.file AND old.status='cancelled'
           AND old.digest IS NOT NULL AND old.saved_at IS NOT NULL AND q.outcome='closed'
           ORDER BY old.rowid DESC LIMIT 1) END
        FROM sessions s JOIN tickets t ON t.id=s.ticket_id JOIN worker_info w ON w.run=s.run
        LEFT JOIN session_parks p ON p.run=s.run AND p.status='saved'
        WHERE s.ticket_id=?1 AND s.id=?2 AND s.instance=?3 AND t.revision=?4
        AND NOT EXISTS(SELECT 1 FROM sessions o WHERE o.id=s.id AND o.ticket_id<>t.id)
        AND NOT EXISTS(SELECT 1 FROM board_targets WHERE resume_id=s.id)
        AND NOT EXISTS(SELECT 1 FROM run_effect_claims c JOIN runs rr ON rr.token=c.run_token WHERE rr.ticket_id=t.id
            AND (p.id IS NULL OR c.run_token<>p.run OR c.state<>'held'))
        AND NOT EXISTS(SELECT 1 FROM questions q WHERE q.ticket_id=t.id AND q.pending AND
            (p.id IS NULL OR q.id<>p.question OR q.session_id<>s.id OR q.version<>p.version OR q.node IS NOT p.node))
        AND (p.id IS NULL OR EXISTS(SELECT 1 FROM questions WHERE id=p.question AND pending))",
        params![a.ticket_id,a.session_id,a.instance_id,a.revision],
        |r|Ok(Original{file:r.get(0)?,prior:r.get(1)?,park:r.get(2)?,digest:r.get(3)?,delivery:r.get(4)?,ending:r.get(5)?,closed_marker:r.get(6)?})).optional()?.map_or_else(||Err(explain_target(db,l,a).unwrap_or_else(Issue::from)),Ok)
}

fn explain_target(db: &Connection, l: &Launch, a: &SessionAction) -> Outcome<Issue> {
    // Called under the same lock/transaction as the refused selection. This is
    // explanatory only. Authorization still comes exclusively from original().
    let row=db.query_row("SELECT t.revision,s.instance=?3,
        b.config_key IS ?4 AND w.config_key IS ?4,t.paused,t.visibility='board',
        EXISTS(SELECT 1 FROM runs WHERE ticket_id=t.id AND state<>'done'),
        EXISTS(SELECT 1 FROM run_effect_claims c JOIN runs rr ON c.run_token=rr.token WHERE rr.ticket_id=t.id),
        EXISTS(SELECT 1 FROM next_requests WHERE ticket=t.id), t.state,
        EXISTS(SELECT 1 FROM questions WHERE ticket_id=t.id AND pending),s.file IS NOT NULL,
        EXISTS(SELECT 1 FROM activities WHERE ticket=t.id AND needs_check)
        FROM tickets t JOIN sessions s ON s.ticket_id=t.id LEFT JOIN board_targets b ON b.ticket_id=t.id
        LEFT JOIN worker_info w ON w.run=s.run WHERE t.id=?1 AND s.id=?2",
        params![a.ticket_id,a.session_id,a.instance_id,l.config_key],|r|Ok((
           r.get::<_,i64>(0)?,r.get::<_,bool>(1)?,r.get::<_,bool>(2)?,r.get::<_,bool>(3)?,r.get::<_,bool>(4)?,
           r.get::<_,bool>(5)?,r.get::<_,bool>(6)?,r.get::<_,bool>(7)?,r.get::<_,String>(8)?,r.get::<_,bool>(9)?,r.get::<_,bool>(10)?,r.get::<_,bool>(11)?
        ))).optional()?;
    let Some((
        revision,
        same,
        config,
        paused,
        visible,
        active,
        held,
        queued,
        state,
        pending,
        file,
        check,
    )) = row
    else {
        return Ok(Issue::stale());
    };
    Ok(if revision != a.revision || !same || !visible {
        Issue::stale().fact(format!(
            "expectedRevision={} currentRevision={} sameInstance={}",
            a.revision, revision, same
        ))
    } else if !config {
        Issue::config()
    } else if paused {
        Issue::new(
            "paused",
            "检查工单",
            "任务尚未恢复执行",
            "请先在原卡加入排队。",
        )
    } else if active {
        Issue::new(
            "run_pending",
            "检查占用",
            "上一次执行还未确认退出",
            "请在「查看占用」核对这张卡，稍后再打开。",
        )
    } else if held || check {
        Issue::new(
            "check_required",
            "检查占用",
            "上一次操作仍需核对",
            "请在原卡检查占用和已有文件改动。",
        )
    } else if !file {
        Issue::journal(
            "no_journal",
            "原会话没有可用的日志记录",
            "如需继续，请在原卡另开会话。",
        )
    } else if queued || routing::queued(db, &a.ticket_id)? > 0 {
        Issue::new(
            "queued",
            "检查工单",
            "此工单还有待启动的新要求",
            "请在分派记录中核对这次排队。",
        )
    } else if pending {
        Issue::new(
            "question_changed",
            "检查待答",
            "待答问题与原保存点不匹配",
            "请刷新后核对原问题和对应会话。",
        )
    } else {
        Issue::new(
            "ineligible",
            "检查会话",
            "当前无法确认这段会话可以安全恢复",
            "请核对它是否仍是这张卡本轮的主会话。",
        )
        .fact(format!(
            "eligibleState={}",
            matches!(state.as_str(), "stopped" | "delivered" | "parked")
        ))
    })
}

impl Store {
    pub fn manual_focus(&self, a: &SessionAction) -> Result<Option<Value>> {
        if candidate(&self.db, &a.ticket_id, None)?.as_ref() != Some(&a.session_id) {
            return Ok(None);
        }
        Ok(Some(self.db.query_row("SELECT s.activation,s.cwd,s.file FROM sessions s JOIN tickets t ON t.id=s.ticket_id WHERE s.ticket_id=?1 AND s.id=?2 AND s.instance=?3 AND t.revision=?4",
           params![a.ticket_id,a.session_id,a.instance_id,a.revision],|r|Ok(json!({"operation":"focus","ticketId":a.ticket_id,"sessionId":a.session_id,"instanceId":a.instance_id,
              "activation":r.get::<_,String>(0)?,"cwd":r.get::<_,String>(1)?,"sessionFile":r.get::<_,Option<String>>(2)?}))).optional()?.ok_or(Failure::Conflict)?))
    }
    pub fn original(&self, l: &Launch, a: &SessionAction) -> Outcome<Original> {
        original(&self.db, l, a)
    }
    pub fn reserve_view(
        &mut self,
        l: &Launch,
        a: &SessionAction,
        proof: &Original,
        digest: &str,
        external_chat: bool,
    ) -> Outcome<Run> {
        if self.draining {
            return Err(Issue::new(
                "draining",
                "准备打开",
                "工作台正在退出",
                "请稍后重新打开工作台。",
            ));
        }
        let tx = self.db.transaction()?;
        let ticket = &a.ticket_id;
        // The owner-only caller checked capacity while holding this same Store lock.
        if original(&tx, l, a)? != *proof {
            return Err(Issue::stale());
        }
        if child_work::has_unsettled_children(&tx, ticket)? {
            return Err(Issue::new(
                "children_pending",
                "检查占用",
                "还有子任务未结束",
                "请在原卡查看子任务的进展。",
            ));
        }
        let (pid, pin, decision_revision): (Option<String>, Option<String>, u64) = tx.query_row(
            "SELECT profile_id,profile_pin,decision_revision FROM tickets WHERE id=?1",
            [ticket],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let project = l
            .pinned_profile(pid.as_deref(), pin.as_deref())
            .map_err(|f| Issue::config().cause(f))?
            .cloned();
        let mut target = board::target(&tx, ticket, l)
            .map_err(|f| Issue::folder().cause(f))?
            .ok_or_else(Issue::config)?;
        if l.board_profile(&target.cwd)
            .map_err(|f| Issue::folder().cause(f))?
            .as_ref()
            .map(|p| &p.id)
            != pid.as_ref()
        {
            return Err(Issue::config());
        }
        if external_chat
            && proof.park.is_some()
            && tx.query_row(
                "SELECT verification_required FROM board_targets WHERE ticket_id=?1",
                [ticket],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Err(Issue::new(
                "verification_pending",
                "检查待答",
                "会话已在外部继续，本轮仍有独立验证要求",
                "请先核对原会话和验证记录。可完成原卡后另开会话。",
            ));
        }
        let effects = l.resources(Role::Worker, Scope::Agent, project.as_ref());
        let transferable = if proof.park.is_some() {
            vec![proof.prior.clone()]
        } else {
            vec![]
        };
        if let Some(issue) = resources::open_conflict(&tx, &effects, &transferable)? {
            return Err(issue);
        }
        let token = id();
        let job = id();
        tx.execute("INSERT INTO runs(token,ticket_id,role,state,console_job) VALUES(?1,?2,'worker','active',?3)",params![token,ticket,job])?;
        resources::transfer_yielded(&tx, &transferable, &token, &effects)?;
        if !resources::try_claim(&tx, &token, &effects)? {
            return Err(Issue::new(
                "claim_changed",
                "检查资源占用",
                "会话或环境占用刚刚变化",
                "请刷新后检查占用。",
            ));
        }
        l.remember_worker(&tx, &token, Scope::Agent, project.as_ref())?;
        let claim = id();
        tx.execute(
            "INSERT INTO board_claims(token,claim) VALUES(?1,?2)",
            params![token, claim],
        )?;
        tx.execute("INSERT INTO conversation_opens(run,prior,session_id,delivery,park,ending,external_chat) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![token,proof.prior,a.session_id,proof.delivery,proof.park,proof.ending,external_chat])?;
        tx.execute(
            "UPDATE tickets SET revision=revision+1 WHERE id=?1",
            [ticket],
        )?;
        target.claim = Some(claim);
        target.resume_id = Some(a.session_id.clone());
        target.stamp = Some(format!("sha256:{digest}"));
        target.checkpoint = proof
            .park
            .as_ref()
            .or(proof.closed_marker.as_ref())
            .map(|p| (p.clone(), proof.file.clone()));
        target.view_file = Some(proof.file.clone());
        let run = Run {
            board: Some(target),
            token,
            ticket_id: ticket.clone(),
            role: Role::Worker,
            text: String::new(),
            scope: Scope::Agent,
            references: vec![],
            console_job: Some(job),
            project,
            effects,
            verification: None,
            previous_verification: None,
            continuation: None,
            child_id: None,
            children: vec![],
            evidence: DecisionContext {
                decision_revision,
                decisions: effective_decisions(&tx, ticket)?,
            },
        };
        tx.commit()?;
        Ok(run)
    }
    pub fn opening(&self, token: &str) -> Result<bool> {
        Ok(waiting(&self.db, token)?)
    }
    pub fn viewer_ready(&self, token: &str) -> Result<bool> {
        Ok(self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM conversation_opens o JOIN runs r ON r.token=o.run
           JOIN sessions s ON s.run=r.token WHERE r.state='active' AND r.token=?1 AND s.seen>=?2)",
            params![token, now() - LEASE_SECONDS],
            |r| r.get(0),
        )?)
    }
    pub fn viewed(&self, token: &str, success: bool) -> Result<()> {
        if !success {
            // The viewer handshake timed out. An unclaimed process cannot
            // safely accept input. Only interrupt that owned attempt.
            self.db.execute("UPDATE worker_info SET request=CASE WHEN EXISTS(SELECT 1 FROM board_claims WHERE token=?1)
                THEN 'interrupt' ELSE 'leave' END WHERE run=?1 AND EXISTS(SELECT 1 FROM conversation_opens WHERE run=?1)",[token])?;
            return Ok(());
        }
        self.db.execute(
            "UPDATE conversation_opens SET attached=1 WHERE run=?1",
            [token],
        )?;
        Ok(())
    }
    pub fn journal(&self, run: &Run) -> Result<Option<(String, String)>> {
        if run.board.is_none() {
            return Ok(None);
        }
        let view = waiting(&self.db, &run.token)?;
        let question = board::question_id(&self.db, &run.token)?;
        Ok(self
            .db
            .query_row(
                "SELECT file FROM sessions WHERE run=?1 AND file IS NOT NULL",
                [&run.token],
                |r| {
                    Ok((
                        question.unwrap_or_else(|| {
                            if view { "@view" } else { "@delivery" }.to_string()
                        }),
                        r.get(0)?,
                    ))
                },
            )
            .optional()?)
    }
}

// A view-only claim cannot fall through to the normal prompt-bearing claim.
pub fn claim(db: &Connection, token: &str, a: &Binding) -> Result<()> {
    let ok:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM conversation_opens o
        JOIN runs r ON r.token=o.run JOIN tickets t ON t.id=r.ticket_id
        JOIN sessions s ON s.run=o.prior AND s.id=o.session_id AND s.ticket_id=t.id
        JOIN runs previous ON previous.token=o.prior AND previous.state='done'
        JOIN board_targets b ON b.ticket_id=t.id
        WHERE o.run=?1 AND r.state='active' AND r.role='worker' AND t.visibility='board' AND NOT t.paused
        AND s.id=?2 AND s.cwd=?3 AND s.file=?4 AND s.seen<0 AND s.cwd=b.cwd
        AND NOT EXISTS(SELECT 1 FROM worker_info WHERE run=o.run AND request='interrupt')
        AND ((t.finished_at IS NOT NULL AND o.ending=(SELECT max(seq) FROM ticket_endings WHERE ticket=t.id))
        OR (t.state='delivered' AND o.delivery=(SELECT max(id) FROM activities WHERE ticket=t.id))
        OR (t.state='parked' AND EXISTS(SELECT 1 FROM session_parks p WHERE p.id=o.park AND p.status='saved'
            AND p.run=o.prior AND p.instance=s.instance AND p.session_id=s.id))))",
        params![token,a.session_id,a.cwd,a.session_file],|r|r.get(0))?;
    let location:String=db.query_row("SELECT location_key FROM board_targets WHERE ticket_id=(SELECT ticket_id FROM runs WHERE token=?1)",[token],|r|r.get(0))?;
    if !ok || a.wait_for_input != Some(true) || board::directory(&a.cwd)?.1 != location {
        return Err(Failure::Conflict);
    }
    // The extension has checked the file, active branch and original marker.
    // Expire precisely this question in the claim transaction, never at preflight.
    let (chat, parked): (bool, bool) = db.query_row(
        "SELECT external_chat,park IS NOT NULL FROM conversation_opens WHERE run=?1",
        [token],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if chat && parked {
        let n = db.execute("UPDATE questions SET pending=0,outcome='superseded',version=version+1
            WHERE pending AND kind='discussion' AND EXISTS(
                SELECT 1 FROM conversation_opens o JOIN session_parks p ON p.id=o.park
                JOIN tickets t ON t.id=p.ticket_id JOIN board_targets b ON b.ticket_id=t.id
                WHERE o.run=?1 AND p.question=questions.id AND p.ticket_id=questions.ticket_id
                  AND p.session_id=questions.session_id AND p.node=questions.node AND p.version=questions.version
                  AND t.finished_at IS NULL AND t.decision_revision=p.decision_revision
                  AND p.status='saved' AND p.reply_id IS NULL AND NOT b.verification_required
                  AND NOT EXISTS(SELECT 1 FROM questions q WHERE q.ticket_id=t.id AND q.pending AND q.id<>p.question))",
            [token])?;
        if n != 1 {
            return Err(Failure::Conflict);
        }
        db.execute("UPDATE session_parks SET status='cancelled' WHERE id=(SELECT park FROM conversation_opens WHERE run=?1)",[token])?;
    }
    if chat {
        let ticket: String =
            db.query_row("SELECT ticket_id FROM runs WHERE token=?1", [token], |r| {
                r.get(0)
            })?;
        // Outside activity may make even an explicit previous release stale.
        // Keep the original entry and start from the current OMP context.
        if !parked {
            db.execute("INSERT INTO activities(ticket,submitted,decision_revision,summary,event_id,kind)
                SELECT t.id,unixepoch(),t.decision_revision,'已在工作台外继续，请打开会话查看',b.event_id,'external_chat'
                FROM tickets t JOIN board_targets b ON t.id=b.ticket_id WHERE t.id=?1",[&ticket])?;
        }
        if db.execute("UPDATE tickets SET state='delivered',waiting=NULL,
                execution=CASE WHEN ?2 THEN '已在工作台外继续，原问题已过期' ELSE '已在工作台外继续，请打开会话查看' END,
                revision=revision+1,turn_epoch=turn_epoch+1 WHERE id=?1 AND finished_at IS NULL AND
                state=CASE WHEN ?2 THEN 'parked' ELSE 'delivered' END",params![ticket,parked])? != 1 {
            return Err(Failure::Conflict)
        }
        db.execute("UPDATE activities SET session_id=?2,kind='external_chat' WHERE id=(SELECT max(id) FROM activities WHERE ticket=?1)",
            params![ticket,a.session_id])?;
        db.execute("UPDATE conversation_opens SET park=NULL,delivery=(SELECT max(id) FROM activities WHERE ticket=?2)
            WHERE run=?1",params![token,ticket])?;
    }
    if db.execute("DELETE FROM board_claims WHERE token=?1", [token])? != 1 {
        return Err(Failure::Conflict);
    }
    Ok(())
}

pub fn finish(
    db: &Connection,
    run: &Run,
    clean: bool,
    proof: Option<&(String, String)>,
) -> Result<bool> {
    let Some((prior, park)) = db
        .query_row(
            "SELECT prior,park FROM conversation_opens WHERE run=?1",
            [&run.token],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
        )
        .optional()?
    else {
        return Ok(false);
    };
    let unbound = db.execute("DELETE FROM board_claims WHERE token=?1", [&run.token])? != 0;
    if unbound {
        // No prompt and no claim. Only a confirmed process exit frees reservations.
        if db.query_row(
            "SELECT state='done' FROM runs WHERE token=?1",
            [&run.token],
            |r| r.get::<_, bool>(0),
        )? {
            if park.is_some() && !db.query_row("SELECT EXISTS(SELECT 1 FROM session_parks p JOIN tickets t ON t.id=p.ticket_id
                      WHERE p.id=?1 AND p.run=?2 AND p.status='saved' AND t.id=?3 AND t.state='parked')",
                      params![park,prior,run.ticket_id],|r|r.get::<_,bool>(0))? {
                resources::mark_uncertain(db,&run.token)?;
            } else if park.is_some() {
                db.execute(
                    "UPDATE run_effect_claims SET run_token=?1 WHERE run_token=?2 AND state='held'",
                    params![prior, run.token],
                )?;
            } else {
                resources::release_confirmed(db, &run.token, &run.effects)?;
            }
        } else {
            resources::mark_uncertain(db, &run.token)?;
        }
    } else if clean
        && let Some((marker, digest)) = proof
        && marker == "@view"
    {
        if let Some(p) = park {
            if db.execute("UPDATE session_parks SET run=?1,instance=(SELECT instance FROM sessions WHERE run=?1),digest=?2
                WHERE id=?3 AND status='saved' AND run=?4",params![run.token,digest,p,prior])?==0{
                resources::mark_uncertain(db,&run.token)?;
            }
        } else {
            resources::release_confirmed(db, &run.token, &run.effects)?;
        }
    } else {
        resources::mark_uncertain(db, &run.token)?;
        db.execute(
            "UPDATE session_parks SET status='failed' WHERE id=?1 AND status='saved'",
            [park],
        )?;
        db.execute("UPDATE tickets SET state='review',waiting='原会话未正常关闭，请核对' WHERE id=?1 AND state='parked'",[&run.ticket_id])?;
        db.execute(
            "UPDATE activities SET needs_check=1 WHERE id=(SELECT max(id) FROM activities WHERE ticket=?1) AND disposition IS NULL",
            [&run.ticket_id],
        )?;
    }
    db.execute("DELETE FROM conversation_opens WHERE run=?1", [&run.token])?;
    Ok(true)
}
fn target(db: &Connection, s: &SessionRef, worker: Option<&str>) -> Result<(String, Option<i64>)> {
    let row=db.query_row("SELECT t.state,s.run,t.scope,
            EXISTS(SELECT 1 FROM board_targets WHERE ticket_id=t.id),
            d.id,d.session_id,d.needs_check,d.disposition
        FROM tickets t JOIN sessions s ON t.id=s.ticket_id
        LEFT JOIN activities d ON d.id=(SELECT max(id) FROM activities WHERE ticket=t.id)
        WHERE t.visibility='board' AND t.id=?1 AND s.id=?2 AND s.instance=?3 AND s.seen>=?4
        AND (s.run IS NULL OR EXISTS(SELECT 1 FROM runs r WHERE r.ticket_id=t.id AND r.token=s.run AND r.state='active'
                 AND r.role IN ('worker','child') AND NOT EXISTS(SELECT 1 FROM board_claims WHERE token=r.token)))",
        params![s.ticket_id,s.session_id,s.instance_id,now()-LEASE_SECONDS],
        |r| Ok((r.get::<_,String>(0)?,r.get::<_,Option<String>>(1)?,r.get::<_,String>(2)?,r.get::<_,bool>(3)?,
            r.get::<_,Option<i64>>(4)?,r.get::<_,Option<String>>(5)?,r.get::<_,Option<bool>>(6)?,r.get::<_,Option<String>>(7)?)))
        .optional()?.ok_or(Failure::Conflict)?;
    let (state, run, scope, board, id, source, needs_check, decision) = row;
    if run.as_deref() != worker {
        return Err(Failure::Forbidden);
    }
    if let Some(run) = worker
        && db.query_row(
            "SELECT EXISTS(SELECT 1 FROM conversation_opens WHERE run=?1 AND attached<>1)",
            [run],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Err(Failure::Conflict);
    }
    if queue::closed(db, &s.ticket_id)? {
        if worker.is_none()
            && !board
            && scope == "manual"
            && ((state == "delivered" && source.as_ref() == Some(&s.session_id))
                || state == "stopped")
            && !db.query_row(
                "SELECT EXISTS(SELECT 1 FROM next_requests WHERE ticket=?1)",
                [&s.ticket_id],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Ok(("ended".into(), None));
        }
        if let Some(run)=worker && db.query_row("SELECT EXISTS(SELECT 1 FROM conversation_opens o
           WHERE o.run=?1 AND o.attached AND o.ending=(SELECT max(seq) FROM ticket_endings WHERE ticket=?2)
           AND NOT EXISTS(SELECT 1 FROM next_requests WHERE ticket=?2))",params![run,s.ticket_id],|r|r.get::<_,bool>(0))? {
            return Ok(("ended".into(),None))
        }
        return Err(Failure::Conflict);
    }
    match state.as_str() {
        "working" | "active" => Ok((state, None)),
        "parked" if worker.is_some() && waiting(db, worker.unwrap())? => Ok((state, None)),
        "delivered"
            if source.as_ref() == Some(&s.session_id)
                && id.is_some()
                && needs_check == Some(false)
                && (board || decision.is_none() || decision.as_deref() == Some("accept")) =>
        {
            let allowed = if let Some(run) = worker {
                board
                    && db.query_row(
                        "SELECT EXISTS(SELECT 1 FROM worker_info i JOIN runs r ON r.token=i.run
                    WHERE i.run=?1 AND r.role='worker' AND i.source='boardWorker' AND i.submitted=1
                    AND i.instance=?2 AND i.request IS NOT 'interrupt')",
                        params![run, s.instance_id],
                        |r| r.get::<_, bool>(0),
                    )?
            } else {
                !board && scope == "manual"
            };
            if !allowed {
                return Err(Failure::Conflict);
            }
            Ok((state, id))
        }
        _ => Err(Failure::Conflict),
    }
}
impl Store {
    pub fn turn_target(&self, s: &SessionRef, worker: Option<&str>) -> Result<Value> {
        let (state, delivery) = target(&self.db, s, worker)?;
        let mut query=self.db.prepare("SELECT id,version,node,kind,summary FROM questions WHERE ticket_id=?1 AND session_id=?2 AND pending=1 ORDER BY rowid")?;
        let qs=query.query_map(params![s.ticket_id,s.session_id],|r|Ok(json!({"id":r.get::<_,String>(0)?,"version":r.get::<_,i64>(1)?,
              "nodeId":r.get::<_,Option<String>>(2)?,"kind":r.get::<_,String>(3)?,"summary":r.get::<_,String>(4)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let epoch: i64 = self.db.query_row(
            "SELECT turn_epoch FROM tickets WHERE id=?1",
            [&s.ticket_id],
            |r| r.get(0),
        )?;
        Ok(json!({"delivery":delivery,"questions":qs,"ended":state=="ended","epoch":epoch}))
    }
    // A run token alone is not evidence of TUI input. Challenge the exact
    // extension mailbox before taking the action lock, then recheck the binding.
    pub fn confirm_turn(&self, a: &Turn, worker: &str) -> Result<Value> {
        self.bound_worker(&a.ticket_id, worker)?;
        self.db.query_row("SELECT activation,cwd,file FROM sessions WHERE ticket_id=?1 AND id=?2 AND instance=?3 AND run=?4 AND seen>=?5 AND activation IS NOT NULL",
            params![a.ticket_id,a.session_id,a.instance_id,worker,now()-LEASE_SECONDS],|r|Ok(json!({
                "operation":"confirm-turn","activation":r.get::<_,String>(0)?,
                "cwd":r.get::<_,String>(1)?,"sessionFile":r.get::<_,Option<String>>(2)?,
                "ticketId":a.ticket_id,"sessionId":a.session_id,"instanceId":a.instance_id,
                "node":a.node,"delivery":a.delivery,"epoch":a.epoch,"question":a.question,"version":a.version,"anchor":a.anchor
            }))).optional()?.ok_or(Failure::Forbidden)
    }
    pub fn interactive_turn(&mut self, a: Turn, worker: Option<&str>) -> Result<()> {
        if self.draining {
            return Err(Failure::Conflict);
        }
        let tx = self.db.transaction()?;
        let s = SessionRef {
            ticket_id: a.ticket_id,
            session_id: a.session_id,
            instance_id: a.instance_id,
        };
        let id = &s.ticket_id;
        let (state, delivery) = target(&tx, &s, worker)?;
        if let Some(same) = tx
            .query_row(
                "SELECT instance=?4 AND delivery IS ?5 AND question IS ?6 AND version IS ?7 AND turn_epoch=?8
             FROM conversation_turns WHERE ticket=?1 AND session_id=?2 AND node=?3",
                params![
                    id,
                    s.session_id,
                    a.node,
                    s.instance_id,
                    a.delivery,
                    a.question,
                    a.version, a.epoch
                ],
                |r| r.get::<_, bool>(0),
            )
            .optional()?
        {
            return if same { Ok(()) } else { Err(Failure::Conflict) };
        }
        if delivery != a.delivery
            || !tx.query_row(
                "SELECT turn_epoch=?2 FROM tickets WHERE id=?1",
                params![id, a.epoch],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Err(Failure::Conflict);
        }
        if let Some(token) = worker
            && let Some(q) = board::question_id(&tx, token)?
        {
            if state!="working" || a.question.as_deref()!=Some(q.as_str()) || a.version!=Some(1) ||
                tx.execute("UPDATE worker_info SET request=NULL WHERE run=?1 AND request='ask:'||?2
                    AND EXISTS(SELECT 1 FROM tickets t JOIN route_rounds d ON d.id=(SELECT max(id) FROM route_rounds WHERE ticket=t.id)
                      WHERE t.id=?3 AND t.visibility='board' AND t.paused=0 AND json_extract(d.facts,'$.decisionRevision')=t.decision_revision)",
                    params![token,q,id])?!=1 { return Err(Failure::Conflict) }
        }
        if let Some(q) = &a.question {
            let n=tx.execute("UPDATE questions SET pending=0,outcome='answered',version=version+1
                WHERE id=?1 AND ticket_id=?2 AND session_id=?3 AND version=?4 AND node=?5
                AND pending=1 AND kind IN ('discussion','coordination')
                AND NOT EXISTS(SELECT 1 FROM questions WHERE ticket_id=?2 AND session_id=?3 AND pending AND kind IN ('approval','ask'))",
                params![q,id,s.session_id,a.version,a.anchor])?;
            if n != 1 {
                return Err(Failure::Conflict);
            }
        } else if state == "parked" || a.anchor.is_some() || a.version.is_some() {
            return Err(Failure::Conflict);
        }
        if state == "parked" {
            let n=tx.execute("UPDATE session_parks SET status='resumed',resume_run=?1
              WHERE id=(SELECT park FROM conversation_opens WHERE run=?1) AND ticket_id=?2 AND status='saved' AND question=?3 AND version=?4",
              params![worker,id,a.question,a.version])?;
            if n != 1 {
                return Err(Failure::Conflict);
            }
        }
        if delivery.is_some() || state == "ended" {
            // A new conversation turn is not a repeat of an earlier verification order.
            if tx.execute("UPDATE board_targets SET verification_required=0 WHERE ticket_id=?1 AND verification_required=1",[id])? != 0 {
                tx.execute("UPDATE ticket_verifications SET retired=1 WHERE ticket_id=?1 AND retired=0",[id])?;
            }
        }
        // The new node continues the conversation. It carries no quality judgment.
        tx.execute("INSERT INTO conversation_turns(ticket,session_id,instance,node,delivery,question,version,turn_epoch)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",params![id,s.session_id,s.instance_id,a.node,delivery,a.question,a.version,a.epoch])?;
        if delivery.is_some() || state == "parked" || state == "ended" {
            tx.execute("UPDATE tickets SET state=?2,decision_revision=decision_revision+(finished_at IS NOT NULL),finished_at=NULL,waiting=NULL,execution='正在执行',revision=revision+1 WHERE id=?1",
                params![id,if worker.is_some(){"working"}else{"active"}])?;
            tx.execute("DELETE FROM conversation_opens WHERE run=?1", [worker])?;
            tx.execute(
                "UPDATE worker_info SET submitted=0,request=NULL,activity='busy' WHERE run=?1",
                [worker],
            )?;
        } else if a.question.is_some() {
            tx.execute("UPDATE tickets SET revision=revision+1 WHERE id=?1", [id])?;
        }
        queue::answered(&tx, id)?;
        tx.execute(
            "UPDATE sessions SET waiting=NULL,execution='正在执行' WHERE ticket_id=?1 AND id=?2",
            params![id, s.session_id],
        )?;
        tx.commit()?;
        Ok(())
    }
}
