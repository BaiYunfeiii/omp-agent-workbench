//! Versioned defaults and pinned execution targets for the board only.
use super::*;
use crate::media;
use crate::picker::Candidate;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub config_stamp: String,
    pub idle_minutes: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch_file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker: Option<(&'static str, bool, &'static str)>,
    pub instance: String,
    pub revision: i64,
    pub cwd: Option<String>,
    pub dispatch: bool,
    pub sessions: bool,
    pub config: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingUpdate {
    // Empty string pins "no launch configuration". Old clients omit this field.
    pub expected_config: Option<String>,
    pub idle_minutes: Option<u32>,
    pub instance: String,
    pub revision: i64,
    pub cwd: Option<String>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Submission {
    /// Authenticated owner requests only. A Router proposal cannot set this.
    #[serde(default, skip_serializing_if = "super::is_false")]
    pub independent_verification: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<String>,
    #[serde(default, skip_serializing_if = "super::is_false")]
    pub manual: bool,
    pub instance: String,
    pub event_id: String,
    pub revision: i64,
    pub config: Option<String>,
    pub text: String,
    pub cwd: String,
    pub one_time: bool,
    pub session: Option<Candidate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clarify: Option<Clarification>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub route: Option<routing::Routing>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Clarification {
    pub ticket_id: String,
    pub ticket_revision: i64,
}

const NO_IMAGE_INPUT: &str = "当前 OMP 扩展或模型不支持图片";
const IMAGE_MISSING: &str = "任务图片无法读取，请重新添加";
pub(super) fn image_failure(message: Option<&str>) -> Option<Code> {
    match message {
        Some(NO_IMAGE_INPUT) => Some(Code::ImageInput),
        Some(IMAGE_MISSING) => Some(Code::ImageFile),
        _ => None,
    }
}

fn workspace(db: &Connection) -> Result<String> {
    Ok(db.query_row(
        "SELECT instance FROM board_settings WHERE singleton=1",
        [],
        |r| r.get(0),
    )?)
}

pub(super) fn check_images(db: &Connection, ids: &[String]) -> Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    if ids.len() > media::LIMIT {
        return Err(Failure::Images);
    }
    let instance = workspace(db)?;
    for (i, id) in ids.iter().enumerate() {
        if ids[..i].contains(id) || media::load(&instance, id).is_err() {
            return Err(Failure::Images);
        }
    }
    Ok(())
}

// Only the current event owns the prompt. A legacy clarification appends to
// that prompt, so include the preceding request up to the first non-clarification.
fn current_images(db: &Connection, ticket: &str) -> Result<Vec<String>> {
    let mut stmt=db.prepare(
        "SELECT coalesce(json_extract(s.body,'$.images'),'[]'),json_extract(s.body,'$.clarify') IS NOT NULL
         FROM board_targets b JOIN board_submissions s ON s.ticket_id=b.ticket_id
         LEFT JOIN ticket_routes x ON x.actor='board' AND x.event_id=s.event_id AND x.ticket=b.ticket_id
         WHERE b.ticket_id=?1 AND (s.event_id=b.event_id OR x.state='past')
         ORDER BY s.event_id=b.event_id DESC, x.seq DESC")?;
    let mut rows = stmt.query([ticket])?;
    let mut ids = Vec::new();
    while let Some(row) = rows.next()? {
        let mut earlier: Vec<String> =
            serde_json::from_str(&row.get::<_, String>(0)?).map_err(|_| Failure::Images)?;
        if earlier.len() + ids.len() > media::LIMIT {
            return Err(Failure::Images);
        }
        earlier.append(&mut ids);
        ids = earlier;
        if !row.get::<_, bool>(1)? {
            break;
        }
    }
    Ok(ids)
}

fn image_parts(db: &Connection, ticket: &str, binding: &Binding) -> Result<Vec<serde_json::Value>> {
    let ids = current_images(db, ticket)?;
    if ids.is_empty() {
        return Ok(vec![]);
    }
    // A rejected binding must not change the outcome of the authentic claim.
    let key: String = db.query_row(
        "SELECT location_key FROM board_targets WHERE ticket_id=?1",
        [ticket],
        |r| r.get(0),
    )?;
    if directory(&binding.cwd)?.1 != key {
        return Err(Failure::Conflict);
    }
    let instance = workspace(db)?;
    let mut parts = Vec::new();
    for id in ids {
        let result = if binding.image_input == Some(true) {
            media::load(&instance, &id).map_err(|_| IMAGE_MISSING)
        } else {
            Err(NO_IMAGE_INPUT)
        };
        match result{
            Ok(bytes)=>parts.push(serde_json::json!({"type":"image","mimeType":"image/png","data":STANDARD.encode(bytes)})),
            Err(reason)=>{
                db.execute("UPDATE tickets SET waiting=?2,revision=revision+1 WHERE id=?1 AND state='working' AND waiting IS NOT ?2",params![ticket,reason])?;
                return Err(Failure::Images)
            }
        }
    }
    Ok(parts)
}

/// A directory choice can change between displaying the draft and starting the process.
/// Store a normalized path plus the OS directory identity, independent of its contents.
pub fn directory(value: &str) -> Result<(PathBuf, String)> {
    let path = Path::new(value);
    if !path.is_absolute() || value.len() > 4096 || value.chars().any(char::is_control) {
        return Err(Failure::Invalid);
    }
    #[cfg(windows)]
    if !matches!(path.components().next(),Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)))
    {
        return Err(Failure::Invalid);
    }
    let real = path.canonicalize().map_err(|_| Failure::Invalid)?;
    let meta = fs::metadata(&real).map_err(|_| Failure::Invalid)?;
    if !meta.is_dir() || fs::read_dir(&real).is_err() {
        return Err(Failure::Invalid);
    }
    #[cfg(windows)]
    let identity = {
        use std::os::windows::fs::MetadataExt;
        meta.creation_time().to_string()
    };
    #[cfg(unix)]
    let identity = {
        use std::os::unix::fs::MetadataExt;
        format!("{}:{}", meta.dev(), meta.ino())
    };
    let tag = format!(
        "{:x}",
        Sha256::digest(format!("{}\0{}", real.display(), identity).as_bytes())
    );
    Ok((real, tag))
}

#[derive(Clone)]
pub struct BoardRun {
    pub first_question: Option<String>,
    pub view_file: Option<String>,
    pub bound_file: Option<String>,
    pub cwd: PathBuf,
    pub location_key: String,
    pub resume_id: Option<String>,
    pub stamp: Option<String>,
    pub claim: Option<String>,
    pub checkpoint: Option<(String, String)>,
}

impl BoardRun {
    pub fn check(&self) -> bool {
        self.cwd
            .to_str()
            .and_then(|s| directory(s).ok())
            .is_some_and(|(_, k)| k == self.location_key)
    }
}
/// Only a genuine Router question can be opened as a conversation. An
/// implementation rejected for missing verification has the same legacy
/// ticket state but a different immutable proposal.
pub fn clarification(
    db: &Connection,
    ticket: &str,
    launch: Option<&Launch>,
) -> Result<&'static str> {
    let row=db.query_row("SELECT rr.proposal,rr.outcome,b.config_key,
          json_extract(rr.facts,'$.decisionRevision') IS t.decision_revision, b.verification_required,
          t.profile_id,t.profile_pin
        FROM tickets t JOIN board_targets b ON b.ticket_id=t.id
        LEFT JOIN route_rounds rr ON rr.id=(SELECT max(id) FROM route_rounds WHERE ticket=t.id)
        WHERE t.id=?1 AND t.state='clarify' AND t.visibility='board'",
        [ticket],|r|Ok((r.get::<_,Option<String>>(0)?,r.get::<_,Option<String>>(1)?,r.get::<_,Option<String>>(2)?,
            r.get::<_,bool>(3)?,r.get::<_,bool>(4)?,r.get::<_,Option<String>>(5)?,r.get::<_,Option<String>>(6)?))).optional()?;
    let Some((action, outcome, config, current, verify, profile, pin)) = row else {
        return Ok("external");
    };
    if verify && (action.as_deref() != Some("clarify") || launch.is_none()) {
        return Ok("configuration");
    }
    if action.as_deref() != Some("clarify") || outcome.as_deref() != Some("clarify") || !current {
        return Ok("recheck");
    }
    let Some(l) = launch.filter(|l| l.board_enabled() && config.as_ref() == Some(&l.config_key))
    else {
        return Ok("configuration");
    };
    let Ok(project) = l.pinned_profile(profile.as_deref(), pin.as_deref()) else {
        return Ok("configuration");
    };
    if verify && l.verifier_args(project).is_none() {
        return Ok("configuration");
    }
    if !l.supports_question() {
        return Ok("extension");
    }
    Ok("question")
}

pub(super) fn awaiting_answer(db: &Connection, ticket: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM worker_info w JOIN runs r ON w.run=r.token
         WHERE r.ticket_id=?1 AND r.state='active' AND w.request GLOB 'ask:*')",
        [ticket],
        |r| r.get(0),
    )
}

pub(super) fn question_id(db: &Connection, token: &str) -> rusqlite::Result<Option<String>> {
    db.query_row(
        "SELECT substr(request,5) FROM worker_info WHERE run=?1 AND request GLOB 'ask:*'",
        [token],
        |r| r.get(0),
    )
    .optional()
}

// Marker and session are claimed in the same transaction. A pre-upgrade
// extension must never mistake the question for a normal executable prompt.
pub(super) fn register_question(
    db: &Connection,
    token: &str,
    ticket: &str,
    b: &Binding,
) -> Result<()> {
    let Some(q) = question_id(db, token)? else {
        if b.question_node.is_some() {
            return Err(Failure::Conflict);
        }
        return Ok(());
    };
    let node = b
        .question_node
        .as_deref()
        .filter(|n| !n.trim().is_empty() && n.len() <= 256)
        .ok_or(Failure::Conflict)?;
    if b.activation.is_none() || b.wait_for_input != Some(true) {
        return Err(Failure::Conflict);
    }
    let inserted = db.execute(
        "INSERT INTO questions(id,ticket_id,origin,session_id,node,origin_node,summary,kind)
        SELECT ?1,t.id,?3,?3,?4,?4,rr.reason,'discussion' FROM tickets t
        JOIN route_rounds rr ON rr.id=(SELECT max(id) FROM route_rounds WHERE ticket=t.id)
        WHERE t.id=?2 AND t.state='working' AND t.visibility='board' AND NOT t.paused
          AND rr.proposal='clarify' AND rr.outcome='clarify' AND length(trim(rr.reason))>0
          AND json_extract(rr.facts,'$.decisionRevision')=t.decision_revision",
        params![q, ticket, b.session_id, node],
    )?;
    if inserted != 1 {
        return Err(Failure::Conflict);
    }
    Ok(())
}

pub(super) fn consume_claim(
    db: &Connection,
    claim: &str,
    token: &str,
    ticket: &str,
    binding: &Binding,
) -> Result<bool> {
    let (cwd, key, resume): (String, String, Option<String>) = db
        .query_row(
            "SELECT b.cwd,b.location_key,b.resume_id FROM board_targets b
         JOIN tickets t ON t.id=b.ticket_id JOIN runs r ON r.ticket_id=t.id
         JOIN board_claims a ON a.token=r.token
         WHERE t.id=?1 AND a.claim=?2 AND r.token=?3 AND r.state='active' AND r.role='worker'
           AND t.paused=0 AND t.state='working'
           AND NOT EXISTS(SELECT 1 FROM worker_info WHERE run=r.token AND request='interrupt')",
            params![ticket, claim, token],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .ok_or(Failure::Conflict)?;
    if directory(&binding.cwd)?.1 != key
        || directory(&cwd)?.1 != key
        || resume.as_ref().is_some_and(|s| *s != binding.session_id)
        || binding.session_file.is_none()
    {
        return Err(Failure::Conflict);
    }
    if db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1 AND (ticket_id<>?2 OR ?3 IS NULL))",
        params![binding.session_id, ticket, resume],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(Failure::Conflict);
    }
    db.execute("DELETE FROM board_claims WHERE token=?1", [token])?;
    db.execute(
        "UPDATE board_targets SET resume_id=NULL,stamp=NULL WHERE ticket_id=?1",
        [ticket],
    )?;
    Ok(resume.is_some())
}

impl Store {
    #[cfg(windows)]
    pub fn discussion_session(&self, token: &str) -> Result<Option<String>> {
        self.db
            .query_row(
                "SELECT s.id FROM runs r JOIN tickets t ON t.id=r.ticket_id
            LEFT JOIN sessions s ON s.run=r.token AND s.seen>=?2
            WHERE r.token=?1 AND r.state='active' AND t.state='working'",
                params![token, now() - LEASE_SECONDS],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(Failure::Conflict)
    }

    #[cfg(windows)]
    pub fn expire_discussion(&self, token: &str) -> Result<()> {
        self.db.execute(
            "UPDATE worker_info SET request='interrupt' WHERE run=?1 AND request GLOB 'ask:*'
            AND EXISTS(SELECT 1 FROM board_claims WHERE token=?1)",
            [token],
        )?;
        Ok(())
    }

    pub fn claim_board(&mut self, claim: &str, binding: Binding) -> Result<serde_json::Value> {
        let ticket = binding.ticket_id.as_deref().ok_or(Failure::Invalid)?;
        let (token, text, verification): (String, String, bool) = self
            .db
            .query_row(
                "SELECT c.token,b.request_text,b.verification_required FROM board_claims c
            JOIN runs r ON r.token=c.token JOIN board_targets b ON b.ticket_id=r.ticket_id
            WHERE r.ticket_id=?1 AND c.claim=?2 AND r.state='active'",
                params![ticket, claim],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .ok_or(Failure::Unauthorized)?;
        let session = binding.session_id.clone();
        // Viewing a saved conversation or delivering its pending answer
        // already has the original history. Never replay its image payload.
        let viewing = conversation::waiting(&self.db, &token)?;
        let continuing: bool = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM session_parks WHERE resume_run=?1)",
            [&token],
            |r| r.get(0),
        )?;
        let images = if viewing || continuing {
            Vec::new()
        } else {
            image_parts(&self.db, ticket, &binding)?
        };
        let ticket = self.bind_inner(binding, Some(&token), Some(claim))?;
        if viewing {
            let verification = verification
                && self.db.query_row(
                    "SELECT park IS NOT NULL FROM conversation_opens WHERE run=?1",
                    [&token],
                    |r| r.get::<_, bool>(0),
                )?;
            return Ok(
                serde_json::json!({"ticketId":ticket,"sessionId":session,"token":token,"waitForInput":true,"verificationRequired":verification}),
            );
        }
        if let Some(q) = question_id(&self.db, &token)? {
            let summary: String = self.db.query_row(
                "SELECT summary FROM questions WHERE id=?1 AND pending=1",
                [&q],
                |r| r.get(0),
            )?;
            let decisions = effective_decisions(&self.db, &ticket)?;
            return Ok(
                serde_json::json!({"ticketId":ticket,"sessionId":session,"token":token,
                "waitForInput":true,"verificationRequired":verification,"images":images,
                "question":{"id":q,"summary":summary,"instruction":text,"decisions":decisions}}),
            );
        }
        let answer: Option<String> = self
            .db
            .query_row(
                "SELECT answer FROM session_parks WHERE resume_run=?1 AND status='delivering'",
                [&token],
                |r| r.get(0),
            )
            .optional()?;
        let reply = answer.is_some();
        let text = answer.unwrap_or(text);
        Ok(
            serde_json::json!({"ticketId":ticket,"sessionId":session,"token":token,
           "request":text,"verificationRequired":verification,"reply":reply,"images":images}),
        )
    }

    pub fn board_gate(
        &mut self,
        ticket: &str,
        paused: bool,
        revision: i64,
        launch: Option<&Launch>,
    ) -> Result<()> {
        let pending = self
            .db
            .query_row(
                "SELECT b.cwd,b.location_key,b.config_key FROM board_targets b WHERE ticket_id=?1",
                [ticket],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?,
                    ))
                },
            )
            .optional()?;
        if !paused && let Some((cwd, expected, config)) = pending {
            let launch = launch
                .filter(|l| l.board_enabled())
                .ok_or(Failure::Conflict)?;
            if directory(&cwd)?.1 != expected
                || config.as_ref().is_some_and(|c| c != &launch.config_key)
            {
                return Err(Failure::Conflict);
            }
            let profile = launch.board_profile(Path::new(&cwd))?;
            if config.is_none() {
                let tx = self.db.transaction()?;
                let n=tx.execute("UPDATE tickets SET paused=0,queue_mode=CASE WHEN queue_mode='manual' THEN 'normal' ELSE queue_mode END,revision=revision+1,profile_id=?3,profile_pin=?4,waiting='等 Router 分派'
                    WHERE id=?1 AND revision=?2 AND state='queued' AND paused=1",
                    params![ticket,revision,profile.as_ref().map(|p|&p.id),profile.as_ref().map(|p|&p.pin)])?;
                if n != 1 {
                    return Err(Failure::Conflict);
                }
                tx.execute(
                    "UPDATE board_targets SET config_key=?2 WHERE ticket_id=?1",
                    params![ticket, launch.config_key],
                )?;
                tx.commit()?;
                return Ok(());
            }
        }
        self.set_gate(ticket, paused, revision)
    }
}

pub fn target(db: &Connection, ticket: &str, launch: &Launch) -> Result<Option<BoardRun>> {
    let result=db.query_row("SELECT cwd,location_key,config_key,resume_id,stamp FROM board_targets WHERE ticket_id=?1",
        [ticket],|r| Ok((BoardRun{first_question:None,view_file:None,bound_file:None,cwd:PathBuf::from(r.get::<_,String>(0)?),location_key:r.get(1)?,resume_id:r.get(3)?,stamp:r.get(4)?,claim:None,checkpoint:None},r.get::<_,Option<String>>(2)?))).optional()?;
    let Some((mut run, config)) = result else {
        return Ok(None);
    };
    if !launch.board_enabled() || config.as_ref() != Some(&launch.config_key) || !run.check() {
        return Err(Failure::Conflict);
    }
    if run
        .stamp
        .as_ref()
        .is_some_and(|stamp| stamp.starts_with("sha256:"))
    {
        let proof=db.query_row("SELECT id,file FROM session_parks WHERE ticket_id=?1 AND status='queued' AND session_id=?2 AND 'sha256:' || digest=?3",
            params![ticket,run.resume_id,run.stamp],|r|Ok((r.get(0)?,r.get(1)?))).optional()?.ok_or(Failure::Conflict)?;
        run.checkpoint = Some(proof);
    }
    if let Some(stamp) = run.stamp.as_deref().and_then(|v| v.strip_prefix("bound:")) {
        let file=db.query_row("SELECT s.file FROM sessions s JOIN worker_info w ON w.run=s.run
            JOIN ticket_routes x ON x.ticket=s.ticket_id AND s.id=x.resume_id AND x.state='current'
            WHERE s.ticket_id=?1 AND s.id=?2 AND s.seen<0 AND w.journal_digest=?3 AND x.stamp=?4 AND s.file IS NOT NULL",
            params![ticket,run.resume_id,stamp,run.stamp],|r|r.get(0)).optional()?.ok_or(Failure::Conflict)?;
        run.bound_file = Some(file);
        run.stamp = Some(format!("sha256:{stamp}"));
    }
    launch.board_profile(&run.cwd)?;
    Ok(Some(run))
}

impl Store {
    pub fn settings(&self, launch: Option<&Launch>) -> Result<Settings> {
        let launch_file = launch
            .and_then(|l| l.config_path.to_str())
            .map(str::to_owned);
        let config_stamp = launch.map_or("", |l| l.config_key.as_str()).to_owned();
        let launch = launch.filter(|l| l.dispatch_enabled());
        let ready = launch.filter(|l| l.board_enabled());
        Ok(self.db.query_row(
            "SELECT instance,revision,cwd,idle_minutes FROM board_settings WHERE singleton=1",
            [],
            |row| {
                Ok(Settings {
                    config_stamp,
                    idle_minutes: row.get(3)?,
                    launch_file: launch_file.clone(),
                    worker: launch.map(|l| l.worker_settings(super::Scope::Agent, None)),
                    instance: row.get(0)?,
                    revision: row.get(1)?,
                    cwd: row
                        .get::<_, Option<String>>(2)?
                        .or_else(|| launch.map(|l| l.root().to_string_lossy().into_owned())),
                    dispatch: ready.is_some(),
                    sessions: ready.is_some_and(|l| l.omp_cli().is_some()),
                    config: ready.map(|l| l.config_key.clone()),
                })
            },
        )?)
    }

    pub fn update_settings(
        &self,
        change: SettingUpdate,
        launch: Option<&Launch>,
    ) -> Result<Settings> {
        if change.idle_minutes.is_some_and(|n| n > 1440)
            || (change.cwd.is_none() && change.idle_minutes.is_none())
        {
            return Err(Failure::Invalid);
        }
        if change
            .expected_config
            .as_deref()
            .is_some_and(|pin| pin != launch.map_or("", |l| l.config_key.as_str()))
        {
            return Err(Failure::Conflict);
        }
        let key = if let Some(cwd) = change.cwd.as_deref() {
            let (_, key) = directory(cwd)?;
            if let Some(l) = launch.filter(|l| l.dispatch_enabled()) {
                l.board_profile(Path::new(cwd))?;
            }
            Some(key)
        } else {
            None
        };
        // Missing cwd means keep the stored value (including a NULL which
        // tracks the launch directory), not today's resolved default.
        if self.db.execute("UPDATE board_settings SET cwd=coalesce(?1,cwd),location_key=coalesce(?2,location_key),
              idle_minutes=coalesce(?3,idle_minutes),
              revision=revision+((?1 IS NOT NULL AND (cwd IS NOT ?1 OR location_key IS NOT ?2)) OR (?3 IS NOT NULL AND idle_minutes<>?3))
              WHERE singleton=1 AND instance=?4 AND revision=?5",
              params![change.cwd,key,change.idle_minutes,change.instance,change.revision])?!=1{return Err(Failure::Conflict)}
        self.settings(launch)
    }

    pub fn replay(&self, request: &Submission) -> Result<Option<Receipt>> {
        let prior = self
            .db
            .query_row(
                "SELECT body,response FROM board_submissions WHERE event_id=?1",
                [&request.event_id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?;
        if let Some((saved, response)) = prior {
            if saved != serde_json::to_string(request).expect("board request") {
                // Recover a committed choice after losing the response to it.
                let prior: Submission =
                    serde_json::from_str(&saved).map_err(|_| Failure::Conflict)?;
                if request.route.as_ref().is_none_or(|r| r.choice.is_some())
                    || routing::base_body(&prior) != routing::base_body(request)
                {
                    return Err(Failure::Conflict);
                }
            }
            return Ok(Some(
                serde_json::from_str(&response).map_err(|_| Failure::Conflict)?,
            ));
        }
        Ok(None)
    }

    pub fn annotate(&self, item: &mut Candidate, launch: Option<&Launch>) -> Result<()> {
        if let Some(ticket) = self
            .db
            .query_row(
                "SELECT ticket FROM ticket_routes WHERE resume_id=?1 AND state='queued'",
                [&item.session_id],
                |r| r.get(0),
            )
            .optional()?
        {
            item.ticket_id = Some(ticket);
            item.blocked = Some("已在原工单排队".into());
            return Ok(());
        }
        let mut stmt=self.db.prepare("SELECT t.id,t.revision,t.state,s.seen,s.cwd,t.paused,
           EXISTS(SELECT 1 FROM runs WHERE ticket_id=t.id AND state IN ('active','unknown')),
           EXISTS(SELECT 1 FROM questions WHERE ticket_id=t.id AND session_id=s.id AND pending=1 AND kind IN ('ask','approval')),t.visibility
           FROM sessions s JOIN tickets t ON t.id=s.ticket_id WHERE s.id=?1")?;
        let mut rows = stmt.query([&item.session_id])?;
        if let Some(r) = rows.next()? {
            let ticket: String = r.get(0)?;
            let state: String = r.get(2)?;
            let cwd: String = r.get(4)?;
            let location: String = r.get(8)?;
            let conflict = r.get::<_, i64>(3)? >= now() - LEASE_SECONDS
                || r.get::<_, bool>(5)?
                || r.get::<_, bool>(6)?
                || r.get::<_, bool>(7)?
                || cwd != item.cwd
                || state != "active";
            item.ticket_id = Some(ticket);
            item.ticket_revision = Some(r.get(1)?);
            let manual:bool=self.db.query_row("SELECT scope='manual' AND NOT EXISTS(SELECT 1 FROM board_targets b WHERE b.ticket_id=tickets.id) FROM tickets WHERE id=?1",[item.ticket_id.as_ref().unwrap()],|r|r.get(0))?;
            if location != "board" {
                item.blocked = Some(
                    if location == "archived" {
                        "原单已归档，请先恢复"
                    } else {
                        "原单在回收站，请先还原"
                    }
                    .into(),
                );
                return Ok(());
            }
            let bound = launch
                .filter(|l| l.host_omp() && l.board_enabled())
                .map(|l| l.config_key.as_str());
            if rows.next()?.is_some()
                || ((!manual || conflict)
                    && routing::resume_digest(&self.db, item, bound)?.is_none())
            {
                item.blocked = Some("请先核对原工单".into())
            }
        }
        if let Some((state,ticket))=self.db.query_row("SELECT CASE WHEN t.visibility='board' THEN t.state ELSE t.visibility END, t.id FROM board_targets b JOIN tickets t ON t.id=b.ticket_id WHERE b.resume_id=?1",[&item.session_id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))).optional()? {
            item.ticket_id=Some(ticket);
            item.blocked=Some(match state.as_str(){
                "archived"=>"原单已归档，请先恢复",
                "trash"=>"原单在回收站，请先还原",
                "stopped"=>"原工单已叫停，请先核对",
                "delivered"=>"原工单已交付，请先核对",
                _=>"已关联接续工单",
            }.into());
        }
        Ok(())
    }

    // The caller revalidates the ACP result outside the database lock. Repeat all
    // mutable database checks after that await and before inserting anything.
    pub fn submit_board(
        &mut self,
        input: Submission,
        launch: Option<&Launch>,
    ) -> Result<(routing::Response, bool)> {
        if let Some(old) = self.replay(&input)? {
            return Ok((routing::Response::Accepted(old), true));
        }
        let settings = self.settings(launch)?;
        if settings.instance != input.instance
            || settings.revision != input.revision
            || settings.config != input.config
        {
            return Err(Failure::Conflict);
        }
        let (_, key) = directory(&input.cwd)?;
        if let Some(c) = &input.clarify {
            let mut ids = current_images(&self.db, &c.ticket_id)?;
            ids.extend_from_slice(&input.images);
            check_images(&self.db, &ids)?;
        } else {
            check_images(&self.db, &input.images)?;
        }
        if let Some(item) = &input.session {
            if !settings.sessions
                || input.one_time
                || input.cwd != item.cwd
                || item.blocked.is_some()
            {
                return Err(Failure::Invalid);
            }
            let mut current = item.clone();
            current.ticket_id = None;
            current.ticket_revision = None;
            self.annotate(&mut current, launch)?;
            if &current != item {
                return Err(Failure::Conflict);
            }
        } else if !input.one_time && input.clarify.is_none() {
            let saved: Option<String> =
                self.db
                    .query_row("SELECT location_key FROM board_settings", [], |r| r.get(0))?;
            if settings.cwd.as_ref() != Some(&input.cwd) || saved.is_some_and(|v| v != key) {
                return Err(Failure::Conflict);
            }
        }
        let profile = launch
            .filter(|l| l.board_enabled())
            .map(|l| l.board_profile(Path::new(&input.cwd)))
            .transpose()?
            .flatten();
        let original = input
            .session
            .as_ref()
            .and_then(|s| s.ticket_id.clone())
            .or_else(|| input.clarify.as_ref().map(|r| r.ticket_id.clone()));
        let paused = !settings.dispatch;
        // A specified session pins the *worker*, not permission to skip the
        // same delivery and verification decision used for a fresh task.
        let state = "queued";
        let waiting = if paused {
            "未开启自动派工，已暂缓"
        } else if input.session.is_some() {
            "等待接续原会话"
        } else {
            "等 Router 分派"
        };
        let title = input
            .session
            .as_ref()
            .and_then(|s| s.title.as_deref())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| input.text.trim().lines().next().unwrap_or("新任务"))
            .chars()
            .take(72)
            .collect::<String>();
        let (pid, pin) = (
            profile.as_ref().map(|p| &p.id),
            profile.as_ref().map(|p| &p.pin),
        );
        let tx = self.db.transaction()?;
        let (target, reason) = match routing::resolve(&tx, &input, &key, original.as_deref())? {
            routing::Destination::Offer(recommendation) => {
                tx.commit()?;
                return Ok((routing::Response::Recommend { recommendation }, true));
            }
            routing::Destination::Ticket { target, reason } => (target, reason),
        };
        let joined = target.is_some();
        let ticket = target.or_else(|| original.clone()).unwrap_or_else(id);
        if joined {
            let changed=tx.execute("UPDATE tickets SET revision=revision+1 WHERE id=?1 AND profile_id IS ?2 AND profile_pin IS ?3",
                params![ticket,pid,pin])?;
            if changed != 1 {
                return Err(Failure::Conflict);
            }
        } else if let Some(reply) = &input.clarify {
            if input.one_time || input.session.is_some() || paused {
                return Err(Failure::Invalid);
            }
            let n=tx.execute("UPDATE tickets SET state='queued',waiting='已补充委托，等 Router 复核',
               execution=NULL,revision=revision+1 WHERE id=?1 AND revision=?2 AND state='clarify' AND paused=0
               AND EXISTS(SELECT 1 FROM board_targets WHERE ticket_id=?1 AND cwd=?3 AND location_key=?4 AND config_key=?5)
               AND EXISTS(SELECT 1 FROM route_rounds WHERE id=(SELECT max(id) FROM route_rounds WHERE ticket=?1)
                   AND proposal='clarify' AND outcome='clarify' AND json_extract(facts,'$.decisionRevision')=tickets.decision_revision)
               AND NOT EXISTS(SELECT 1 FROM runs WHERE ticket_id=?1 AND state<>'done')
               AND NOT EXISTS(SELECT 1 FROM run_effect_claims c JOIN runs r ON c.run_token=r.token WHERE r.ticket_id=?1)",
               params![ticket,reply.ticket_revision,input.cwd,key,settings.config])?;
            if n != 1 {
                return Err(Failure::Conflict);
            }
        } else if original.is_some() {
            let changed=tx.execute("UPDATE tickets SET state=?2,waiting=?3,execution=NULL,revision=revision+1,
                profile_id=?4,profile_pin=?5 WHERE id=?1 AND paused=0 AND scope='manual' AND state='active'
                AND (profile_id IS NULL OR (profile_id=?4 AND profile_pin=?5))
                AND NOT EXISTS(SELECT 1 FROM board_targets WHERE ticket_id=?1)
                AND NOT EXISTS(SELECT 1 FROM run_effect_claims c JOIN runs r ON c.run_token=r.token WHERE r.ticket_id=?1)",
                params![ticket,state,waiting,pid,pin])?;
            if changed != 1 {
                return Err(Failure::Conflict);
            }
        } else {
            tx.execute("INSERT INTO tickets(id,title,text,tags,state,waiting,scope,paused,profile_id,profile_pin)
                VALUES(?1,?2,?3,'[]',?4,?5,'manual',?6,?7,?8)",
                params![ticket,title,input.text,state,waiting,paused,pid,pin])?;
        }
        if input.manual && !joined && input.clarify.is_none() {
            tx.execute(
                "UPDATE tickets SET queue_mode='manual' WHERE id=?1",
                [&ticket],
            )?;
        }
        let receipt = Receipt {
            receipt_id: id(),
            ticket_id: ticket.clone(),
            state: if joined {
                "attached"
            } else if paused {
                "paused"
            } else {
                state
            }
            .into(),
            revision: tx.query_row("SELECT revision FROM tickets WHERE id=?1", [&ticket], |r| {
                r.get(0)
            })?,
        };
        let response = serde_json::to_string(&receipt).expect("receipt");
        let body = serde_json::to_string(&input).expect("board request");
        tx.execute(
            "INSERT INTO board_submissions(event_id,body,response,ticket_id) VALUES (?1,?2,?3,?4)",
            params![input.event_id, body, response, ticket],
        )?;
        // A joined request must not replace the current assignment before
        // the scheduler observes the prior run's verified exit.
        if input.clarify.is_some() {
            tx.execute("UPDATE board_targets SET event_id=?2, request_text=request_text || char(10) || '本人补充：' || ?3
                WHERE ticket_id=?1",params![ticket,input.event_id,input.text])?;
        } else if !joined {
            tx.execute("INSERT INTO board_targets(ticket_id,event_id,cwd,location_key,config_key,resume_id,stamp,request_text)
                VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![ticket,input.event_id,input.cwd,key,settings.config,input.session.as_ref().map(|s|&s.session_id),
                input.session.as_ref().map(|s|&s.updated_at),input.text])?;
        }
        routing::board_order(&tx, &input, &ticket, joined, &reason)?;
        tx.commit()?;
        Ok((routing::Response::Accepted(receipt), false))
    }
}
