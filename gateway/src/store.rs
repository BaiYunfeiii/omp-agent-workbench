use std::{
    fs::{File, OpenOptions},
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub mod board;
pub mod conversation;
pub mod handoff;
pub mod presentation;
pub mod queue;
pub mod review;
pub mod routing;
pub mod visibility;

use crate::{
    child_work::{self, ChildView},
    deployment_events::{self, DeploymentEvent, DeploymentReceipt},
    deployment_review::{self, ReviewView},
    diagnostics::{Attempt, Code},
    launch::Launch,
    limits::{self, ExecutionLimit},
    projects::Project,
    reminders,
    resources::{self, Resource},
    verification::{Assessment, VerificationBasis, VerificationReport},
    verification_store::{self, VerificationView},
};

pub type Result<T> = std::result::Result<T, Failure>;

#[derive(Debug)]
pub enum Failure {
    Database(rusqlite::Error),
    Images,
    ExternalImages,
    Invalid,
    Unauthorized,
    Forbidden,
    Missing,
    Conflict,
}
impl From<rusqlite::Error> for Failure {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error)
    }
}

pub fn id() -> String {
    Uuid::new_v4().to_string()
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

const LEASE_SECONDS: i64 = 30;

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Manual,
    Research,
    Implement,
    Agent,
}

impl Scope {
    pub fn name(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Research => "research",
            Self::Implement => "implement",
            Self::Agent => "agent",
        }
    }

    fn from_database(value: &str) -> Self {
        match value {
            "manual" => Self::Manual,
            "research" => Self::Research,
            "implement" => Self::Implement,
            _ => unreachable!("scope is constrained by SQLite"),
        }
    }
}

#[derive(Clone, Copy)]
pub enum Ingress {
    Listener,
    Owner,
}

pub struct ProfilePin {
    pub id: String,
    pub pin: String,
}

impl Ingress {
    fn name(self) -> &'static str {
        match self {
            Self::Listener => "listener",
            Self::Owner => "owner",
        }
    }
}

fn is_false(value: &bool) -> bool {
    !value
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Inbox {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work_item: Option<routing::WorkItem>,
    pub event_id: String,
    pub kind: String,
    pub text: String,
    pub title: Option<String>,
    #[serde(default)]
    pub references: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Scope>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub paused: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Receipt {
    pub receipt_id: String,
    pub ticket_id: String,
    pub state: String,
    pub revision: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Binding {
    pub image_input: Option<bool>,
    pub wait_for_input: Option<bool>,
    pub question_node: Option<String>,
    pub ticket_id: Option<String>,
    pub title: Option<String>,
    pub text: Option<String>,
    pub session_id: String,
    pub session_file: Option<String>,
    pub cwd: String,
    pub instance_id: String,
    pub activation: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub ticket_id: String,
    pub session_id: String,
    pub instance_id: String,
    pub operation: String,
    pub question_id: Option<String>,
    pub version: Option<i64>,
    pub summary: Option<String>,
    pub kind: Option<String>,
    pub node_id: Option<String>,
    pub field_count: Option<i64>,
    pub tool_outcome: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionRef {
    pub version: i64,
    pub session_id: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    #[serde(skip)]
    pub run: Option<String>,
    pub ticket_id: String,
    pub session_id: String,
    pub session_file: Option<String>,
    pub cwd: String,
    pub instance_id: String,
    pub question_id: String,
    pub version: i64,
    pub activation: Option<String>,
    pub node_id: Option<String>,
    #[serde(skip)]
    pub active: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub board_instance: String,
    pub order_revision: i64,
    pub views: visibility::Views,
    #[serde(skip_serializing_if = "Option::is_none")]
    occupied_hint: Option<i64>,
    pub protocol: u8,
    pub tickets: Vec<TicketView>,
    pub execution_limit: ExecutionLimit,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketView {
    display_title: String,
    display_goal: Option<String>,
    queue: queue::Position,
    #[serde(skip_serializing_if = "Option::is_none")]
    clarification: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    queued_sessions: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reopen: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    delivery: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error_summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    current_error: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    saved: Option<handoff::Saved>,
    card: visibility::Card,
    #[serde(skip_serializing_if = "Option::is_none")]
    working_directory: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    instruction: Option<String>,
    id: String,
    title: String,
    text: String,
    state: String,
    revision: i64,
    tags: Vec<String>,
    tags_revision: i64,
    scope: Scope,
    paused: bool,
    project_id: Option<String>,
    resource_claims: Vec<resources::ClaimView>,
    deployment_review: Option<ReviewView>,
    children: Vec<ChildView>,
    decision_revision: u64,
    decisions: Vec<Decision>,
    verification: Option<VerificationView>,
    execution: Option<String>,
    waiting: Option<String>,
    sessions: Vec<SessionView>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionView {
    #[serde(skip_serializing_if = "Option::is_none")]
    subject: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<serde_json::Value>,
    instance: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    terminal: Option<handoff::Controls>,
    #[serde(skip_serializing_if = "Option::is_none")]
    waiting_since: Option<i64>,
    id: String,
    cwd: String,
    active: bool,
    managed: bool,
    execution: Option<String>,
    waiting: Option<String>,
    questions: Vec<QuestionView>,
}

#[derive(Serialize)]
struct QuestionView {
    id: String,
    version: i64,
    summary: String,
    kind: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRef {
    pub ticket_id: String,
    pub session_id: String,
    pub instance_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DecisionInput {
    pub ticket_id: String,
    pub session_id: String,
    pub instance_id: String,
    pub subject: String,
    pub quote: String,
    pub node_id: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Decision {
    pub subject: String,
    pub quote: String,
    pub session_id: String,
    pub node_id: String,
    pub revision: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Handoff {
    pub ticket_id: String,
    pub session_id: String,
    pub instance_id: String,
    pub basis: VerificationBasis,
    #[serde(default)]
    pub wait_for_deployment: bool,
    pub review_at_ms: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionContext {
    pub decision_revision: u64,
    pub decisions: Vec<Decision>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionContext {
    #[serde(flatten)]
    evidence: DecisionContext,
    ticket_revision: i64,
    text: String,
    references: Vec<String>,
    continuation: Option<String>,
    verification: Option<VerificationView>,
    children: Vec<ChildView>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ContinuationInput {
    pub ticket_id: String,
    pub session_id: String,
    pub instance_id: String,
    pub event_id: String,
    pub revision: i64,
    pub decision_revision: u64,
    pub text: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssignedQuestion {
    pub id: String,
    pub version: i64,
    pub summary: String,
    pub kind: String,
    pub node_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChildInput {
    #[serde(flatten)]
    pub session: SessionRef,
    pub request_id: String,
    pub objective: String,
    pub decision_revision: u64,
    pub project_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChildResult {
    #[serde(flatten)]
    pub session: SessionRef,
    pub child_id: String,
    pub summary: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YieldInput {
    #[serde(flatten)]
    pub session: SessionRef,
    pub decision_revision: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Router,
    Worker,
    Verifier,
    Child,
}

impl Role {
    fn name(self) -> &'static str {
        match self {
            Self::Router => "router",
            Self::Worker => "worker",
            Self::Verifier => "verifier",
            Self::Child => "child",
        }
    }
}

pub struct Run {
    pub board: Option<board::BoardRun>,
    pub token: String,
    pub ticket_id: String,
    pub role: Role,
    pub text: String,
    pub references: Vec<String>,
    pub scope: Scope,
    pub console_job: Option<String>,
    pub evidence: DecisionContext,
    pub verification: Option<VerificationBasis>,
    pub previous_verification: Option<VerificationView>,
    pub project: Option<Project>,
    pub effects: Vec<Resource>,
    pub continuation: Option<String>,
    pub child_id: Option<String>,
    pub children: Vec<ChildView>,
}

#[cfg(windows)]
pub fn upgrade_blocker(db: &Connection) -> rusqlite::Result<&'static str> {
    let code:i32=db.query_row("SELECT CASE
        WHEN EXISTS(SELECT 1 FROM session_parks WHERE status IN ('saving','saved','queued','opening','delivering')) THEN 1
        WHEN EXISTS(SELECT 1 FROM runs WHERE state IN ('active','unknown')) THEN 2
        WHEN EXISTS(SELECT 1 FROM run_effect_claims) OR EXISTS(SELECT 1 FROM ticket_children WHERE state IN ('running','unknown')) THEN 3
        WHEN EXISTS(SELECT 1 FROM sessions WHERE seen>=?1) THEN 4
        WHEN EXISTS(SELECT 1 FROM tickets t WHERE visibility='board' AND paused=0 AND finished_at IS NULL
                AND queue_mode IN ('normal','auto') AND (state IN ('queued','ready','verification_ready')
                OR EXISTS(SELECT 1 FROM ticket_routes x WHERE x.ticket=t.id AND x.state='queued'))) THEN 5
        ELSE 0 END",[now()-LEASE_SECONDS],|r|r.get(0))?;
    Ok(match code {
        1 => "saved",
        2 => "busy",
        3 => "effects",
        4 => "sessions",
        5 => "queue",
        _ => "ready",
    })
}

pub struct Store {
    next_hint: Option<(i64, Option<String>, std::time::Instant)>,
    permit: Option<queue::Permit>,
    idle: std::collections::HashMap<String, handoff::Idle>,
    db: Connection,
    _instance_lock: File,
    notifications_enabled: bool,
    draining: bool,
    occupied_hint: Option<i64>,
}

impl Store {
    pub fn open(
        path: &Path,
        initial_limit: u32,
        notifications_enabled: bool,
    ) -> std::result::Result<Self, Box<dyn std::error::Error>> {
        let parent = path
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        std::fs::create_dir_all(parent)?;
        let parent = parent.canonicalize()?;
        let path = parent.join(path.file_name().ok_or("invalid database path")?);
        let lock_path = path.with_file_name(format!(
            "{}.lock",
            path.file_name().unwrap().to_string_lossy()
        ));
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path)?;
        fs2::FileExt::try_lock_exclusive(&lock)?;
        let mut db = Connection::open(path)?;
        db.busy_timeout(Duration::from_secs(2))?;
        db.pragma_update(None, "foreign_keys", true)?;
        crate::migrations::apply_embedded(&mut db)?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        let tx = db.transaction()?;
        limits::initialize(&tx, initial_limit)?;
        tx.execute_batch(
            "UPDATE route_rounds SET finished=unixepoch()*1000,outcome='unknown',explanation='工作台重启时分派尚未结束' WHERE finished IS NULL;
             UPDATE activities SET needs_check=1 WHERE disposition IS NULL AND id IN
                (SELECT max(a.id) FROM activities a JOIN tickets t ON t.id=a.ticket
                 JOIN runs r ON r.ticket_id=t.id AND r.state='active'
                 WHERE t.state='delivered' OR EXISTS(SELECT 1 FROM conversation_opens o WHERE o.run=r.token AND o.delivery=a.id)
                 GROUP BY a.ticket);
             UPDATE worker_info SET request=NULL,activity=NULL WHERE request IS NOT NULL;
             UPDATE tickets SET state='unknown', revision=revision+1,
                waiting='先核对上次进程，当前名额仍保留'
             WHERE state NOT IN ('stopped','delivered') AND id IN
                (SELECT ticket_id FROM runs WHERE state='active');
             UPDATE runs SET state='unknown' WHERE state='active';
             UPDATE sessions SET seen=0 WHERE seen>0;",
        )?;
        resources::mark_interrupted(&tx)?;
        resources::retire_board_worktrees(&tx)?;
        tx.execute("UPDATE session_parks SET status='failed' WHERE status='saved' AND id IN(SELECT park FROM conversation_opens)",[])?;
        tx.execute("DELETE FROM conversation_opens", [])?;
        tx.execute(
            "UPDATE session_parks SET status='failed' WHERE status IN ('saving','opening','delivering')",
            [],
        )?;
        child_work::mark_interrupted(&tx)?;
        tx.commit()?;
        let mut store = Self {
            db,
            next_hint: None,
            permit: None,
            idle: Default::default(),
            _instance_lock: lock,
            notifications_enabled,
            draining: false,
            occupied_hint: None,
        };
        store.reconcile_console_jobs()?;
        Ok(store)
    }

    pub fn accept(
        &mut self,
        actor: Ingress,
        event: Inbox,
        selection: Result<Option<ProfilePin>>,
        launch: Option<&Launch>,
    ) -> Result<(Receipt, bool)> {
        let scope = match (actor, event.scope) {
            (Ingress::Listener, None)
                if !event.paused && event.project_id.is_none() && event.cwd.is_none() =>
            {
                Scope::Research
            }
            (Ingress::Listener, _) => return Err(Failure::Forbidden),
            (Ingress::Owner, Some(scope @ (Scope::Research | Scope::Implement))) => scope,
            (Ingress::Owner, _) => return Err(Failure::Invalid),
        };
        let body = serde_json::to_string(&event).expect("inbox serializes");
        let tx = self.db.transaction()?;
        let previous = tx
            .query_row(
                "SELECT body,response FROM receipts WHERE actor=?1 AND event_id=?2
                UNION ALL SELECT request,response FROM ticket_routes WHERE actor=?1 AND event_id=?2 AND response IS NOT NULL",
                params![actor.name(), event.event_id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()?;
        if let Some((saved, response)) = previous {
            return if saved == body {
                Ok((
                    serde_json::from_str(&response).expect("saved receipt"),
                    true,
                ))
            } else {
                Err(Failure::Conflict)
            };
        }
        if matches!(actor, Ingress::Listener)
            && deployment_events::event_id_is_used(&tx, &event.event_id)?
        {
            return Err(Failure::Conflict);
        }
        let selected = selection?;
        if let Some(key) = &event.work_item
            && let Some(ticket) = key.lookup(&tx)?
        {
            let response = routing::intake(
                &tx,
                actor,
                &event,
                selected.as_ref(),
                launch
                    .filter(|l| l.dispatch_enabled())
                    .map(|l| l.config_key.as_str()),
                key,
                &ticket,
                &body,
            )?;
            tx.commit()?;
            return Ok((response, false));
        }
        let receipt = Receipt {
            receipt_id: id(),
            ticket_id: id(),
            state: if event.paused { "paused" } else { "queued" }.into(),
            revision: 1,
        };
        let title = event
            .title
            .unwrap_or_else(|| event.text.trim().chars().take(72).collect());
        let tags = serde_json::to_string(&event.tags).expect("tags serialize");
        tx.execute(
            "INSERT INTO tickets(id,title,text,tags,state,waiting,scope,paused,profile_id,profile_pin)
             VALUES (?1,?2,?3,?4,'queued','等 Router 分派',?5,?6,?7,?8)",
            params![
                receipt.ticket_id,
                title,
                event.text,
                tags,
                scope.name(),
                event.paused,
                selected.as_ref().map(|profile| &profile.id),
                selected.as_ref().map(|profile| &profile.pin),
            ],
        )?;
        tx.execute(
            "INSERT INTO receipts(actor,event_id,body,id,ticket_id,response) VALUES (?1,?2,?3,?4,?5,?6)",
            params![
                actor.name(),
                event.event_id,
                body,
                receipt.receipt_id,
                receipt.ticket_id,
                serde_json::to_string(&receipt).expect("receipt serializes")
            ],
        )?;
        let reason = if let Some(key) = event.work_item {
            key.bind(&tx, &receipt.ticket_id)?;
            format!("首次收到工单 {} / {}。", key.project, key.id)
        } else if matches!(actor, Ingress::Listener) {
            "外部新委托，按来源权限分派。".into()
        } else {
            "本人明确交办新任务。".into()
        };
        tx.execute("INSERT INTO ticket_routes(ticket,actor,event_id,state,reason,created,decision_revision,config)
                VALUES(?1,?2,?3,'current',?4,?5,0,?6)",params![receipt.ticket_id,actor.name(),event.event_id,
                reason,reminders::now_ms(),launch.map(|l|&l.config_key)])?;
        tx.commit()?;
        Ok((receipt, false))
    }

    pub fn receipt(&self, actor: Ingress, id: &str) -> Result<Receipt> {
        self.db
            .query_row(
                "SELECT response FROM receipts WHERE actor=?1 AND id=?2
                UNION ALL SELECT response FROM ticket_routes WHERE actor=?1 AND receipt_id=?2",
                params![actor.name(), id],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .map(|response| serde_json::from_str(&response).expect("saved receipt"))
            .ok_or(Failure::Missing)
    }

    pub fn record_deployment(
        &mut self,
        event: &DeploymentEvent,
    ) -> Result<(DeploymentReceipt, bool)> {
        let tx = self.db.transaction()?;
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM ticket_routes WHERE actor='listener' AND event_id=?1)",
            [&event.event_id],
            |r| r.get::<_, bool>(0),
        )? {
            return Err(Failure::Conflict);
        }
        let receipt = deployment_events::accept(&tx, event)?;
        tx.commit()?;
        Ok(receipt)
    }

    pub fn deployment_receipt(&self, id: &str) -> Result<DeploymentReceipt> {
        deployment_events::receipt(&self.db, id)
    }

    #[cfg(windows)]
    pub fn claim_notification(&mut self) -> Result<Option<reminders::Batch>> {
        if !reminders::has_due(&self.db, reminders::now_ms())? {
            return Ok(None);
        }
        let tx = self.db.transaction()?;
        let batch = reminders::claim(&tx, reminders::now_ms(), now() - LEASE_SECONDS)?;
        tx.commit()?;
        Ok(batch)
    }

    #[cfg(windows)]
    pub fn notification_content(
        &self,
        batch: &reminders::Batch,
    ) -> Result<Option<(&'static str, String)>> {
        Ok(reminders::content(&self.db, batch, now() - LEASE_SECONDS)?)
    }

    #[cfg(windows)]
    pub fn finish_notification(
        &mut self,
        batch: &reminders::Batch,
        offer: reminders::Offer,
    ) -> Result<()> {
        let tx = self.db.transaction()?;
        reminders::finish(&tx, batch, offer)?;
        tx.commit()?;
        Ok(())
    }

    pub fn review_deployments(&self) -> Result<()> {
        deployment_review::due(&self.db, reminders::now_ms())?;
        Ok(())
    }

    pub fn execution_limit(&self) -> Result<ExecutionLimit> {
        Ok(limits::view(&self.db)?)
    }

    // Installation may neither interrupt a session nor invalidate its
    // checkpoint. Admission runs under the same mutex as reserve + spawn.
    #[cfg(windows)]
    pub fn upgrade_gate(&mut self, commit: bool) -> Result<&'static str> {
        let reason = upgrade_blocker(&self.db)?;
        if reason == "ready" && commit {
            self.draining = true;
        }
        Ok(reason)
    }

    /// The scheduler holds this same store lock from reservation through spawn.
    /// A successful stop cannot race a new reservation. Never persist this gate.
    #[cfg(windows)]
    pub fn begin_tray_shutdown(&mut self, exit_all: bool) -> Result<bool> {
        if !exit_all && self.execution_limit()?.occupied != 0 {
            return Ok(false);
        }
        self.draining = true;
        Ok(true)
    }

    pub fn set_execution_limit(&self, limit: u32, revision: i64) -> Result<ExecutionLimit> {
        limits::update(&self.db, limit, revision)
    }

    pub fn set_gate(&self, ticket: &str, paused: bool, revision: i64) -> Result<()> {
        let (state, actual, current): (String, i64, bool) = self
            .db
            .query_row(
                "SELECT state,revision,paused FROM tickets WHERE id=?1 AND (scope<>'manual' OR EXISTS(SELECT 1 FROM board_targets WHERE ticket_id=?1))",
                [ticket],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?
            .ok_or(Failure::Missing)?;
        if queue::closed(&self.db, ticket)?
            || matches!(state.as_str(), "stopped" | "parked")
            || (state == "delivered" && (paused || !current))
            || revision != actual
            || handoff::saved(&self.db, ticket)?.is_some()
        {
            return Err(Failure::Conflict);
        }
        if current != paused {
            self.db.execute(
                "UPDATE tickets SET paused=?2, queue_mode=CASE WHEN NOT ?2 AND queue_mode='manual' THEN 'normal' ELSE queue_mode END,revision=revision+1 WHERE id=?1",
                params![ticket, paused],
            )?;
        }
        Ok(())
    }

    pub fn set_tags(&self, ticket: &str, tags: &[String], revision: i64) -> Result<()> {
        visibility::visible(&self.db, ticket)?;
        let (current, actual): (String, i64) = self
            .db
            .query_row(
                "SELECT tags,tags_revision FROM tickets WHERE id=?1",
                [ticket],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or(Failure::Missing)?;
        if revision != actual {
            return Err(Failure::Conflict);
        }
        let next = serde_json::to_string(tags).expect("tags serialize");
        if current != next {
            self.db.execute(
                "UPDATE tickets SET tags=?2, tags_revision=tags_revision+1 WHERE id=?1",
                params![ticket, next],
            )?;
        }
        Ok(())
    }

    pub fn reconcile_effects(&mut self, ticket: &str, revision: i64, evidence: &str) -> Result<()> {
        let tx = self.db.transaction()?;
        let reconciliable: bool = tx
            .query_row(
                "SELECT visibility='board' AND state IN ('stopped','unknown','review','failed','delivered') AND revision=?2
             AND NOT EXISTS(SELECT 1 FROM runs WHERE ticket_id=?1 AND state<>'done')
             FROM tickets WHERE id=?1",
                params![ticket, revision],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(Failure::Missing)?;
        if !reconciliable {
            return Err(Failure::Conflict);
        }
        let released = tx.execute(
            "DELETE FROM run_effect_claims WHERE state='uncertain' AND run_token IN
             (SELECT token FROM runs WHERE ticket_id=?1 AND state='done')",
            [ticket],
        )?;
        let checked = tx.execute(
            "UPDATE activities SET needs_check=0 WHERE ticket=?1 AND needs_check=1",
            [ticket],
        )?;
        if released == 0 && checked == 0 {
            return Err(Failure::Conflict);
        }
        tx.execute(
            "INSERT INTO effect_reconciliations(ticket_id,ticket_revision,evidence) VALUES(?1,?2,?3)",
            params![ticket,revision,evidence],
        )?;
        tx.execute(
            "UPDATE tickets SET revision=revision+1, waiting=CASE WHEN state IN ('stopped','delivered') THEN NULL
                ELSE '已核对在途资源，等待明确续办' END WHERE id=?1",
            [ticket],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn owner_decision(&mut self, decision: &DecisionInput) -> Result<()> {
        visibility::visible(&self.db, &decision.ticket_id)?;
        if handoff::saved(&self.db, &decision.ticket_id)?.is_some()
            || board::awaiting_answer(&self.db, &decision.ticket_id)?
        {
            return Err(Failure::Conflict);
        }
        let tx = self.db.transaction()?;
        let (state, scope, current): (String, String, u64) = tx.query_row(
            "SELECT t.state,t.scope,t.decision_revision FROM tickets t JOIN sessions s ON s.ticket_id=t.id
             WHERE s.ticket_id=?1 AND s.id=?2 AND s.instance=?3 AND s.run IS NULL AND s.seen>=?4 AND t.finished_at IS NULL",
            params![decision.ticket_id, decision.session_id, decision.instance_id, now()-LEASE_SECONDS],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).optional()?.ok_or(Failure::Conflict)?;
        if state == "stopped" || state == "delivered" {
            return Err(Failure::Conflict);
        }
        let prior: Option<String> = tx.query_row(
            "SELECT quote FROM ticket_decisions WHERE ticket_id=?1 AND session_id=?2 AND node_id=?3 AND subject=?4",
            params![decision.ticket_id, decision.session_id, decision.node_id, decision.subject],
            |row| row.get(0),
        ).optional()?;
        if let Some(prior) = prior {
            return if prior == decision.quote {
                Ok(())
            } else {
                Err(Failure::Conflict)
            };
        }
        let revision = current + 1;
        tx.execute(
            "INSERT INTO ticket_decisions(ticket_id,revision,subject,quote,session_id,node_id)
             VALUES(?1,?2,?3,?4,?5,?6)",
            params![
                decision.ticket_id,
                revision,
                decision.subject,
                decision.quote,
                decision.session_id,
                decision.node_id
            ],
        )?;
        let retired = verification_store::invalidate_decisions(&tx, &decision.ticket_id, revision)?;
        let review = retired
            || (state == "delivered" && scope == "implement")
            || state == "waiting_children";
        child_work::retire_stale_queued(&tx, &decision.ticket_id)?;
        if state == "waiting_children" {
            mark_yield_uncertain(&tx, &decision.ticket_id)?;
        }
        tx.execute(
            "UPDATE tickets SET decision_revision=?2, revision=revision+1,
             state=CASE WHEN ?3 THEN 'review' ELSE state END,
             waiting=CASE WHEN ?3 THEN '依据已变，等待重新交接验证' ELSE waiting END WHERE id=?1",
            params![decision.ticket_id, revision, review],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn context(&self, session: &SessionRef, worker: Option<&str>) -> Result<SessionContext> {
        if self.draining && worker.is_some() {
            return Err(Failure::Conflict);
        }
        if let Some(token) = worker {
            self.validate_worker(&session.ticket_id, token)?;
        }
        let (run, decision_revision, ticket_revision, text, body): (Option<String>, u64, i64, String, Option<String>) = self.db.query_row(
            "SELECT s.run,t.decision_revision,t.revision,coalesce((SELECT request_text FROM board_targets WHERE ticket_id=t.id),json_extract(x.request,'$.text'),t.text),coalesce(x.request,r.body) FROM tickets t JOIN sessions s ON t.id=s.ticket_id
             LEFT JOIN receipts r ON r.ticket_id=t.id LEFT JOIN ticket_routes x ON x.ticket=t.id AND x.state='current'
             WHERE s.ticket_id=?1 AND s.id=?2 AND s.instance=?3 AND s.seen>=?4
             AND t.finished_at IS NULL AND t.state<>'stopped' AND (t.paused=0 OR NOT EXISTS(SELECT 1 FROM board_targets b WHERE b.ticket_id=t.id))",
            params![session.ticket_id, session.session_id, session.instance_id, now()-LEASE_SECONDS],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        ).optional()?.ok_or(Failure::Conflict)?;
        if run.as_deref() != worker {
            return Err(Failure::Forbidden);
        }
        Ok(SessionContext {
            evidence: DecisionContext {
                decision_revision,
                decisions: effective_decisions(&self.db, &session.ticket_id)?,
            },
            ticket_revision,
            text,
            references: body
                .map(|value| {
                    serde_json::from_str::<Inbox>(&value)
                        .expect("saved event")
                        .references
                })
                .unwrap_or_default(),
            continuation: self
                .db
                .query_row(
                    "SELECT request_text FROM board_targets WHERE ticket_id=?1",
                    [&session.ticket_id],
                    |r| r.get(0),
                )
                .optional()?
                .or(latest_continuation(&self.db, &session.ticket_id)?),
            verification: verification_store::view(&self.db, &session.ticket_id)?,
            children: completed_children(&self.db, &session.ticket_id, decision_revision)?,
        })
    }

    pub fn owner_continuation(&mut self, input: &ContinuationInput) -> Result<()> {
        visibility::visible(&self.db, &input.ticket_id)?;
        if handoff::saved(&self.db, &input.ticket_id)?.is_some() {
            return Err(Failure::Conflict);
        }
        let tx = self.db.transaction()?;
        let (state, scope, revision, decisions, paused): (String, String, i64, u64, bool) = tx
            .query_row(
                "SELECT t.state,t.scope,t.revision,t.decision_revision,t.paused FROM tickets t
             JOIN sessions s ON s.ticket_id=t.id WHERE s.ticket_id=?1 AND s.id=?2
             AND s.instance=?3 AND s.run IS NULL AND s.seen>=?4 AND t.finished_at IS NULL",
                params![
                    input.ticket_id,
                    input.session_id,
                    input.instance_id,
                    now() - LEASE_SECONDS
                ],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )
            .optional()?
            .ok_or(Failure::Conflict)?;
        let prior: Option<(String, i64, u64, String)> = tx
            .query_row(
                "SELECT session_id,ticket_revision,decision_revision,text FROM ticket_continuations
             WHERE ticket_id=?1 AND event_id=?2",
                params![input.ticket_id, input.event_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        if let Some((session, revision, decisions, text)) = prior {
            if session == input.session_id
                && revision == input.revision
                && decisions == input.decision_revision
                && text == input.text
            {
                return Ok(());
            }
            return Err(Failure::Conflict);
        }
        if paused
            || scope == "manual"
            || !matches!(state.as_str(), "clarify" | "review" | "failed" | "unknown")
            || revision != input.revision
            || decisions != input.decision_revision
        {
            return Err(Failure::Conflict);
        }
        let blocked: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM runs WHERE ticket_id=?1 AND state<>'done')
                OR EXISTS(SELECT 1 FROM run_effect_claims c JOIN runs r ON r.token=c.run_token WHERE r.ticket_id=?1)",
            [&input.ticket_id], |row| row.get(0),
        )?;
        if blocked {
            return Err(Failure::Conflict);
        }
        tx.execute(
            "INSERT INTO ticket_continuations(ticket_id,event_id,session_id,ticket_revision,decision_revision,text)
             VALUES(?1,?2,?3,?4,?5,?6)",
            params![input.ticket_id,input.event_id,input.session_id,revision,decisions,input.text],
        )?;
        tx.execute(
            "UPDATE tickets SET state='queued',queue_mode='normal', waiting='已明确续办，等 Router 复核',revision=revision+1
             WHERE id=?1", [&input.ticket_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn enqueue_child(
        &mut self,
        input: &ChildInput,
        worker: Option<&str>,
        launch: &Launch,
    ) -> Result<(ChildView, bool)> {
        let tx = self.db.transaction()?;
        let (profile_id, pin, state) = primary_binding(&tx, &input.session, worker)?;
        if !matches!(state.as_str(), "working" | "waiting_children") {
            return Err(Failure::Conflict);
        }
        let parent = launch.pinned_profile(profile_id.as_deref(), pin.as_deref())?;
        let profile = if let Some(id) = &input.project_id {
            if worker.is_some()
                && !parent
                    .is_some_and(|project| project.id == *id || project.child_profiles.contains(id))
            {
                return Err(Failure::Forbidden);
            }
            Some(launch.configured_profile(id).ok_or(Failure::Invalid)?)
        } else {
            None
        };
        let request = child_work::ChildRequest {
            request_id: &input.request_id,
            objective: &input.objective,
            expected_decision_revision: input.decision_revision,
            profile: profile.map(|project| child_work::ProfileSelection {
                id: &project.id,
                pin: &project.pin,
            }),
        };
        let (child, duplicate) = child_work::enqueue(&tx, &input.session.ticket_id, &request)?;
        if !duplicate {
            tx.execute(
                "UPDATE tickets SET revision=revision+1 WHERE id=?1",
                [&input.session.ticket_id],
            )?;
        }
        tx.commit()?;
        Ok((child, duplicate))
    }

    pub fn child_result(&mut self, result: &ChildResult, worker: &str) -> Result<()> {
        let tx = self.db.transaction()?;
        let live: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sessions WHERE ticket_id=?1 AND id=?2 AND instance=?3 AND run=?4 AND seen>=?5)",
            params![result.session.ticket_id,result.session.session_id,result.session.instance_id,worker,now()-LEASE_SECONDS],
            |row| row.get(0),
        )?;
        if !live {
            return Err(Failure::Conflict);
        }
        let unanswered: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM questions WHERE ticket_id=?1 AND session_id=?2 AND pending=1)",
            params![result.session.ticket_id,result.session.session_id], |row| row.get(0),
        )?;
        if unanswered {
            return Err(Failure::Conflict);
        }
        let new_report: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM ticket_children WHERE id=?1 AND run_token=?2 AND state='running')",
            params![result.child_id, worker], |row| row.get(0),
        )?;
        child_work::report(
            &tx,
            &result.session.ticket_id,
            &result.child_id,
            worker,
            &result.summary,
        )?;
        if new_report {
            tx.execute(
                "UPDATE tickets SET revision=revision+1, waiting=CASE WHEN state='waiting_children' AND NOT EXISTS(
                    SELECT 1 FROM ticket_children WHERE ticket_id=?1 AND state IN ('queued','running','unknown')
                 ) THEN '等待子工作退场' ELSE waiting END WHERE id=?1",
                [&result.session.ticket_id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn yield_to_children(
        &mut self,
        input: &YieldInput,
        worker: &str,
        launch: &Launch,
    ) -> Result<()> {
        let tx = self.db.transaction()?;
        let (_, _, state) = primary_binding(&tx, &input.session, Some(worker))?;
        let ticket = &input.session.ticket_id;
        if state == "waiting_children" {
            let same: bool = tx.query_row(
                "SELECT yielding_run=?2 AND decision_revision=?3 FROM tickets WHERE id=?1",
                params![ticket, worker, input.decision_revision],
                |row| row.get(0),
            )?;
            return if same { Ok(()) } else { Err(Failure::Conflict) };
        }
        let ready: bool = tx.query_row(
            "SELECT decision_revision=?2 AND EXISTS(
                SELECT 1 FROM ticket_children WHERE ticket_id=?1 AND state IN ('queued','running','reported')
             ) AND NOT EXISTS(
                SELECT 1 FROM questions WHERE ticket_id=?1 AND session_id=?3 AND pending=1
             ) FROM tickets WHERE id=?1",
            params![ticket,input.decision_revision,input.session.session_id], |row| row.get(0),
        )?;
        if state != "working" || !ready {
            return Err(Failure::Conflict);
        }
        {
            let mut query = tx.prepare("SELECT scope,profile_id,profile_pin FROM ticket_children
                WHERE ticket_id=?1 AND state IN ('queued','running','reported','completed') AND decision_revision=?2")?;
            let mut children = query.query(params![ticket, input.decision_revision])?;
            while let Some(row) = children.next()? {
                let id: Option<String> = row.get(1)?;
                let pin: Option<String> = row.get(2)?;
                launch.pinned_profile(id.as_deref(), pin.as_deref())?;
            }
        }
        tx.execute(
            "UPDATE tickets SET state='waiting_children', yielding_run=?2,
             waiting='等待子工作回报',revision=revision+1 WHERE id=?1",
            params![ticket, worker],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn handoff_for_verification(
        &mut self,
        request: &Handoff,
        worker: &str,
        launch: &Launch,
    ) -> Result<()> {
        self.validate_worker(&request.ticket_id, worker)?;
        let tx = self.db.transaction()?;
        let (revision, state, project, pin): (u64, String, Option<String>, Option<String>) = tx
            .query_row(
                "SELECT t.decision_revision,t.state,t.profile_id,t.profile_pin FROM tickets t JOIN sessions s ON s.ticket_id=t.id
             WHERE t.id=?1 AND s.id=?2 AND s.instance=?3 AND s.run=?4 AND s.seen>=?5
             AND t.state IN ('working','verification_ready','waiting_deployment')
             AND ((t.scope='implement' AND t.worker_scope='implement') OR EXISTS(SELECT 1 FROM board_targets WHERE ticket_id=t.id AND verification_required=1))",
                params![
                    request.ticket_id,
                    request.session_id,
                    request.instance_id,
                    worker,
                    now() - LEASE_SECONDS
                ],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?
            .ok_or(Failure::Conflict)?;
        if revision != request.basis.decision_revision {
            return Err(Failure::Conflict);
        }
        let project = launch.pinned_profile(project.as_deref(), pin.as_deref())?;
        if launch.verifier_args(project).is_none() {
            return Err(Failure::Conflict);
        }
        if request.review_at_ms.is_some() && !request.wait_for_deployment {
            return Err(Failure::Invalid);
        }
        if state != "working" {
            return if verification_store::same_queued_handoff(
                &tx,
                &request.ticket_id,
                worker,
                &request.basis,
            )? && deployment_events::is_armed(&tx, &request.ticket_id)?
                == request.wait_for_deployment
                && deployment_review::view(&tx, &request.ticket_id)?.map(|point| point.deadline_ms)
                    == request.review_at_ms
            {
                Ok(())
            } else {
                Err(Failure::Conflict)
            };
        }
        let pending_here: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM questions WHERE ticket_id=?1 AND session_id=?2 AND pending=1)",
            params![request.ticket_id, request.session_id], |row| row.get(0),
        )?;
        if pending_here || child_work::has_unsettled_children(&tx, &request.ticket_id)? {
            return Err(Failure::Conflict);
        }
        verification_store::prepare(&tx, &request.ticket_id, worker, &request.basis)?;
        let (state, waiting) = if request.wait_for_deployment {
            deployment_events::arm(&tx, &request.ticket_id)?;
            if let Some(deadline) = request.review_at_ms {
                deployment_review::arm(&tx, &request.ticket_id, deadline)?;
            }
            ("waiting_deployment", "等待约定版本部署")
        } else {
            ("verification_ready", "等待独立验证")
        };
        tx.execute(
            "UPDATE tickets SET state=?2, waiting=?3,
             revision=revision+1 WHERE id=?1",
            params![request.ticket_id, state, waiting],
        )?;
        tx.commit()?;
        Ok(())
    }

    fn validate_worker(&self, ticket: &str, token: &str) -> Result<()> {
        self.bound_worker(ticket, token)?;
        if queue::closed(&self.db, ticket)?
            || conversation::waiting(&self.db, token)?
            || board::question_id(&self.db, token)?.is_some()
        {
            return Err(Failure::Forbidden);
        }
        Ok(())
    }
    fn bound_worker(&self, ticket: &str, token: &str) -> Result<()> {
        let valid: bool = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM runs WHERE ticket_id=?1
                AND token=?2 AND role IN ('worker','child') AND state='active'
                AND NOT EXISTS(SELECT 1 FROM board_claims WHERE token=?2))",
            params![ticket, token],
            |row| row.get(0),
        )?;
        if !valid {
            return Err(Failure::Unauthorized);
        }
        Ok(())
    }

    pub fn bind(&mut self, binding: Binding, worker: Option<&str>) -> Result<String> {
        self.bind_inner(binding, worker, None)
    }

    fn bind_inner(
        &mut self,
        binding: Binding,
        worker: Option<&str>,
        claim: Option<&str>,
    ) -> Result<String> {
        if self.draining && worker.is_some() {
            return Err(Failure::Conflict);
        }
        let ticket = match (&binding.ticket_id, worker) {
            (Some(ticket), Some(token)) => {
                if claim.is_none() {
                    self.validate_worker(ticket, token)?;
                }
                ticket.clone()
            }
            (Some(ticket), None) => ticket.clone(),
            (None, None) => id(),
            (None, Some(_)) => return Err(Failure::Forbidden),
        };
        let tx = self.db.transaction()?;
        if binding.ticket_id.is_none() {
            let title = binding.title.as_deref().ok_or(Failure::Invalid)?;
            let text = binding.text.as_deref().unwrap_or(title);
            tx.execute(
                "INSERT INTO tickets(id,title,text,tags,state) VALUES(?1,?2,?3,'[]','active')",
                params![ticket, title, text],
            )?;
        }
        visibility::visible(&tx, &ticket)?;
        let state: String = tx
            .query_row("SELECT state FROM tickets WHERE id=?1", [&ticket], |row| {
                row.get(0)
            })
            .optional()?
            .ok_or(Failure::Missing)?;
        if claim.is_none() && handoff::saved(&tx, &ticket)?.is_some() {
            return Err(Failure::Conflict);
        }
        let viewing = if let Some(token) = worker {
            claim.is_some() && conversation::waiting(&tx, token)?
        } else {
            false
        };
        if !viewing
            && (state == "stopped"
                || queue::closed(&tx, &ticket)?
                || (state == "delivered" && worker.is_some()))
        {
            return Err(Failure::Conflict);
        }
        let converting = if let Some(claim) = claim {
            if viewing {
                conversation::claim(&tx, worker.ok_or(Failure::Unauthorized)?, &binding)?;
                true
            } else {
                let question =
                    board::question_id(&tx, worker.ok_or(Failure::Unauthorized)?)?.is_some();
                if (binding.wait_for_input == Some(true)) != question
                    || binding.question_node.is_some() != question
                {
                    return Err(Failure::Conflict);
                }
                board::consume_claim(
                    &tx,
                    claim,
                    worker.ok_or(Failure::Unauthorized)?,
                    &ticket,
                    &binding,
                )?
            }
        } else {
            if tx.query_row("SELECT EXISTS(SELECT 1 FROM board_targets b JOIN tickets t ON b.ticket_id=t.id
                  WHERE b.resume_id=?1 AND (t.state<>'stopped' OR EXISTS(SELECT 1 FROM runs WHERE ticket_id=t.id AND state<>'done'))
                  UNION ALL SELECT 1 FROM ticket_routes WHERE resume_id=?1 AND state='queued'
                  UNION ALL SELECT 1 FROM sessions WHERE id=?1 AND ticket_id<>?2)",params![binding.session_id,ticket],|r|r.get::<_,bool>(0))?{
                return Err(Failure::Conflict);
            }
            false
        };
        let previous = tx
            .query_row(
                "SELECT instance,cwd,file,run,seen FROM sessions WHERE ticket_id=?1 AND id=?2",
                params![ticket, binding.session_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, i64>(4)?,
                    ))
                },
            )
            .optional()?;
        if let Some((instance, cwd, file, run, seen)) = previous {
            let parked = match (&run, worker, converting) {
                (Some(_), Some(_), true) if viewing => true,
                (Some(old), Some(new), true) if old != new => {
                    routing::resuming(&tx, &ticket, old, &binding)?
                        || handoff::consume(&tx, &ticket, old, new, &binding)?
                }
                _ => false,
            };
            if cwd != binding.cwd
                || (run.as_deref() != worker && !(converting && (run.is_none() || parked)))
                || (file.is_some() && file != binding.session_file)
                || (instance != binding.instance_id && seen >= now() - LEASE_SECONDS)
            {
                return Err(Failure::Conflict);
            }
        }
        // One native session per managed launch in this slice. Different launches can
        // bind independent sessions to the same ticket once dispatch supports it.
        if let Some(token) = worker {
            let other: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM sessions WHERE run=?1 AND id<>?2)",
                params![token, binding.session_id],
                |row| row.get(0),
            )?;
            if other {
                return Err(Failure::Conflict);
            }
        }
        tx.execute(
            "INSERT INTO sessions(ticket_id,id,cwd,file,instance,activation,run,seen)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
             ON CONFLICT(ticket_id,id) DO UPDATE SET
                file=excluded.file, instance=excluded.instance, activation=excluded.activation, seen=excluded.seen,run=excluded.run",
            params![ticket, binding.session_id, binding.cwd, binding.session_file, binding.instance_id,
                binding.activation, worker, now()],
        )?;
        if let Some(worker) = worker {
            if claim.is_some() && !viewing {
                board::register_question(&tx, worker, &ticket, &binding)?;
            }
            let child: bool = tx.query_row(
                "SELECT role='child' FROM runs WHERE token=?1",
                [worker],
                |row| row.get(0),
            )?;
            if viewing {
                tx.execute(
                    "UPDATE worker_info SET instance=?1,submitted=1,request='defer' WHERE run=?2",
                    params![binding.instance_id, worker],
                )?;
            } else if child {
                tx.execute(
                    "UPDATE tickets SET revision=revision+1 WHERE id=?1",
                    [&ticket],
                )?;
            } else {
                tx.execute(
                    "UPDATE tickets SET state='working', waiting=NULL, execution='OMP Worker 已关联',
                     revision=revision+1 WHERE id=?1", [&ticket],
                )?;
            }
        }
        if worker.is_some() && !viewing {
            tx.execute("INSERT OR IGNORE INTO session_subjects(ticket,session_id,subject)
                SELECT ?1,?2,substr(coalesce(
                (SELECT objective FROM ticket_children WHERE run_token=?3),
                (SELECT request_text FROM board_targets WHERE ticket_id=?1),
                (SELECT json_extract(request,'$.text') FROM ticket_routes WHERE ticket=?1 AND state='current'),
                t.text),1,72) FROM tickets t WHERE t.id=?1",params![ticket,binding.session_id,worker])?;
        }
        if worker.is_none() {
            routing::native(&tx, &ticket, &binding)?;
        }
        tx.commit()?;
        Ok(ticket)
    }

    pub fn assigned(
        &self,
        session: &SessionRef,
        worker: Option<&str>,
    ) -> Result<Vec<AssignedQuestion>> {
        if let Some(token) = worker {
            self.validate_worker(&session.ticket_id, token)?;
        }
        let (run, state, seen): (Option<String>, String, i64) = self
            .db
            .query_row(
                "SELECT s.run,t.state,s.seen FROM sessions s JOIN tickets t ON t.id=s.ticket_id
             WHERE s.ticket_id=?1 AND s.id=?2 AND s.instance=?3",
                params![session.ticket_id, session.session_id, session.instance_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?
            .ok_or(Failure::Conflict)?;
        if run.as_deref() != worker {
            return Err(Failure::Forbidden);
        }
        if matches!(state.as_str(), "stopped" | "delivered") || seen < now() - LEASE_SECONDS {
            return Err(Failure::Conflict);
        }
        let mut questions = self.db.prepare(
            "SELECT id,version,summary,kind,node FROM questions WHERE ticket_id=?1
                AND session_id=?2 AND pending=1 ORDER BY rowid",
        )?;
        Ok(questions
            .query_map(params![session.ticket_id, session.session_id], |row| {
                Ok(AssignedQuestion {
                    id: row.get(0)?,
                    version: row.get(1)?,
                    summary: row.get(2)?,
                    kind: row.get(3)?,
                    node_id: row.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn report(&mut self, report: &Report, worker: Option<&str>) -> Result<()> {
        if let Some(token) = worker {
            if matches!(report.operation.as_str(), "heartbeat" | "inactive") {
                self.bound_worker(&report.ticket_id, token)?;
            } else {
                self.validate_worker(&report.ticket_id, token)?;
            }
        }
        let tx = self.db.transaction()?;
        let (run, state, seen): (Option<String>, String, i64) = tx
            .query_row(
                "SELECT s.run,t.state,s.seen FROM sessions s JOIN tickets t ON t.id=s.ticket_id
             WHERE s.ticket_id=?1 AND s.id=?2 AND s.instance=?3",
                params![report.ticket_id, report.session_id, report.instance_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?
            .ok_or(Failure::Conflict)?;
        if run.as_deref() != worker {
            return Err(Failure::Forbidden);
        }
        if matches!(report.operation.as_str(), "inactive" | "heartbeat") {
            let refreshed = if report.operation == "inactive" {
                -1
            } else {
                now()
            };
            if seen < 0 && report.operation == "heartbeat" {
                return Err(Failure::Conflict);
            }
            tx.execute(
                "UPDATE sessions SET seen=?3 WHERE ticket_id=?1 AND id=?2",
                params![report.ticket_id, report.session_id, refreshed],
            )?;
            tx.commit()?;
            return Ok(());
        }
        if queue::closed(&tx, &report.ticket_id)?
            || matches!(state.as_str(), "stopped" | "delivered")
            || seen < now() - LEASE_SECONDS
        {
            return Err(Failure::Conflict);
        }

        match report.operation.as_str() {
            "question" => {
                let id = report.question_id.as_deref().ok_or(Failure::Invalid)?;
                let summary = report.summary.as_deref().ok_or(Failure::Invalid)?;
                let kind = report.kind.as_deref().unwrap_or("discussion");
                if !matches!(kind, "discussion" | "coordination" | "ask" | "approval") {
                    return Err(Failure::Invalid);
                }
                let previous = tx
                    .query_row(
                        "SELECT ticket_id,origin,summary,kind,origin_node FROM questions WHERE id=?1",
                        [id],
                        |row| {
                            Ok((
                                row.get::<_, String>(0)?,
                                row.get::<_, String>(1)?,
                                row.get::<_, String>(2)?,
                                row.get::<_, String>(3)?,
                                row.get::<_, Option<String>>(4)?,
                            ))
                        },
                    )
                    .optional()?;
                if let Some((ticket, origin, text, saved_kind, node)) = previous {
                    return if ticket == report.ticket_id
                        && origin == report.session_id
                        && text == summary
                        && saved_kind == kind
                        && node == report.node_id
                    {
                        Ok(())
                    } else {
                        Err(Failure::Conflict)
                    };
                }
                tx.execute(
                    "INSERT INTO questions(id,ticket_id,origin,session_id,node,origin_node,summary,kind,field_count)
                    VALUES(?1,?2,?3,?3,?4,?4,?5,?6,?7)",
                    params![id, report.ticket_id, report.session_id, report.node_id, summary, kind,
                            report.field_count],
                )?;
                if self.notifications_enabled {
                    reminders::enroll(&tx, id, 1, reminders::now_ms())?;
                }
            }
            "accept" => {
                let id = report.question_id.as_deref().ok_or(Failure::Invalid)?;
                let version = report.version.ok_or(Failure::Invalid)?;
                let node = report.node_id.as_deref().ok_or(Failure::Invalid)?;
                let updated = tx.execute(
                    "UPDATE questions SET node=?5 WHERE id=?1 AND version=?2 AND version>1 AND pending=1
                        AND ticket_id=?3 AND session_id=?4 AND kind IN ('discussion','coordination') AND (node IS NULL OR node=?5)",
                    params![id, version, report.ticket_id, report.session_id, node],
                )?;
                if updated != 1 {
                    return Err(Failure::Conflict);
                }
            }
            "resolve" | "native_finished" => {
                if !resolve_observation(&tx, report)? {
                    return Ok(());
                }
                if report
                    .tool_outcome
                    .as_deref()
                    .is_none_or(|v| matches!(v, "submitted" | "approved" | "denied"))
                {
                    queue::answered(&tx, &report.ticket_id)?;
                }
                tx.execute("UPDATE tickets SET state='delivered', waiting=NULL WHERE id=?1 AND state='review'
                      AND waiting='独立验证已通过，仍有本人待答'
                      AND NOT EXISTS(SELECT 1 FROM questions WHERE ticket_id=?1 AND pending)
                      AND (SELECT json_extract(assessment,'$.status')='verified' AND basis=current_basis
                         FROM ticket_verifications WHERE ticket_id=?1 ORDER BY id DESC LIMIT 1)",[&report.ticket_id])?;
            }
            "running" | "waiting" => {
                let summary = report.summary.as_deref().ok_or(Failure::Invalid)?;
                let change = if report.operation == "running" {
                    "UPDATE sessions SET execution=?3,waiting=NULL WHERE ticket_id=?1 AND id=?2"
                } else {
                    "UPDATE sessions SET execution=NULL,waiting=?3 WHERE ticket_id=?1 AND id=?2"
                };
                tx.execute(
                    change,
                    params![report.ticket_id, report.session_id, summary],
                )?;
            }
            "deliver" | "reply" | "release" => {
                // A manual binding must not submit on behalf of a running
                // managed process. Only its own lease can authorize that exit.
                if worker.is_none()
                    && tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM runs WHERE ticket_id=?1 AND state<>'done')",
                        [&report.ticket_id],
                        |r| r.get::<_, bool>(0),
                    )?
                {
                    return Err(Failure::Conflict);
                }
                let summary = report.summary.as_deref().ok_or(Failure::Invalid)?;
                if worker.is_some()
                    && tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM runs WHERE token=?1 AND role='child')",
                        [worker],
                        |row| row.get::<_, bool>(0),
                    )?
                {
                    return Err(Failure::Forbidden);
                }
                if child_work::has_unsettled_children(&tx, &report.ticket_id)? {
                    return Err(Failure::Conflict);
                }
                let needs_verification: bool = tx.query_row(
                    "SELECT scope='implement' OR EXISTS(SELECT 1 FROM board_targets WHERE ticket_id=?1 AND verification_required=1) FROM tickets WHERE id=?1",
                    [&report.ticket_id],
                    |row| row.get(0),
                )?;
                if needs_verification {
                    return Err(Failure::Conflict);
                }
                let pending: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM questions WHERE ticket_id=?1 AND pending=1)",
                    [&report.ticket_id],
                    |row| row.get(0),
                )?;
                if pending {
                    return Err(Failure::Conflict);
                }
                tx.execute(
                    "UPDATE tickets SET state='delivered', execution=?2, waiting=NULL WHERE id=?1",
                    params![report.ticket_id, summary],
                )?;
                // A regular turn, including an old extension's implicit "deliver",
                // does not entitle the scheduler to start another request.
                let release = report.operation == "release" && worker.is_some();
                tx.execute("UPDATE activities SET session_id=?2,kind=CASE WHEN ?3 AND kind='reply' THEN 'release' ELSE kind END
                            WHERE id=(SELECT max(id) FROM activities WHERE ticket=?1)",
                           params![report.ticket_id,report.session_id,release])?;
                if let Some(run) = worker {
                    tx.execute(
                        "UPDATE worker_info SET request='defer',submitted=1,instance=?2 WHERE run=?1 AND (instance=?2 OR instance IS NULL)",
                        params![run, report.instance_id],
                    )?;
                }
            }
            _ => return Err(Failure::Invalid),
        }
        tx.execute(
            "UPDATE tickets SET revision=revision+1 WHERE id=?1",
            [&report.ticket_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn target(&self, id: &str, reference: &QuestionRef) -> Result<Target> {
        let ticket_state = self
            .db
            .query_row(
                "SELECT q.ticket_id,s.file,s.cwd,s.instance,s.activation,q.node,s.seen,t.state,s.run
             FROM questions q JOIN sessions s ON s.id=q.session_id AND s.ticket_id=q.ticket_id
             JOIN tickets t ON t.id=q.ticket_id
             WHERE t.visibility='board' AND q.id=?1 AND q.pending=1 AND q.version=?2 AND q.session_id=?3",
                params![id, reference.version, reference.session_id],
                |row| {
                    Ok((
                        Target {
                    run:row.get(8)?,
                    ticket_id: row.get(0)?,
                            session_id: reference.session_id.clone(),
                            session_file: row.get(1)?,
                            cwd: row.get(2)?,
                            instance_id: row.get(3)?,
                            activation: row.get(4)?,
                            node_id: row.get(5)?,
                            active: row.get::<_, i64>(6)? >= now() - LEASE_SECONDS,
                            question_id: id.to_owned(),
                            version: reference.version,
                        },
                        row.get::<_, String>(7)?,
                    ))
                },
            )
            .optional()?
            .ok_or(Failure::Conflict)?;
        if matches!(ticket_state.1.as_str(), "stopped" | "delivered") {
            return Err(Failure::Conflict);
        }
        Ok(ticket_state.0)
    }

    pub fn transfer(&mut self, id: &str, reference: &QuestionRef, next: &str) -> Result<i64> {
        let target = self.target(id, reference)?;
        if handoff::saved(&self.db, &target.ticket_id)?.is_some()
            || board::awaiting_answer(&self.db, &target.ticket_id)?
        {
            return Err(Failure::Conflict);
        }
        if next == target.session_id {
            return Err(Failure::Invalid);
        }
        let tx = self.db.transaction()?;
        let updated = tx.execute(
            "UPDATE questions SET session_id=?2, version=version+1, node=NULL
             WHERE id=?1 AND kind IN ('discussion','coordination') AND EXISTS (
                SELECT 1 FROM sessions s WHERE s.ticket_id=?3 AND s.id=?2 AND s.seen>=?4)",
            params![id, next, target.ticket_id, now() - LEASE_SECONDS],
        )?;
        if updated != 1 {
            return Err(Failure::Conflict);
        }
        tx.execute(
            "UPDATE tickets SET revision=revision+1 WHERE id=?1",
            [&target.ticket_id],
        )?;
        if self.notifications_enabled {
            reminders::enroll(&tx, id, reference.version + 1, reminders::now_ms())?;
        }
        tx.commit()?;
        Ok(reference.version + 1)
    }

    pub fn stop(&mut self, ticket: &str, revision: Option<i64>) -> Result<()> {
        let tx = self.db.transaction()?;
        visibility::visible(&tx, ticket)?;
        if let Some(revision) = revision {
            let current: i64 = tx.query_row(
                "SELECT revision FROM tickets WHERE id=?1",
                [ticket],
                |row| row.get(0),
            )?;
            if current != revision {
                return Err(Failure::Conflict);
            }
        }
        let updated = tx.execute(
            "UPDATE tickets SET state='stopped', execution='已收到停止指令', waiting=NULL, revision=revision+1
             WHERE id=?1 AND state NOT IN ('stopped','delivered')", [ticket],
        )?;
        if updated == 0 {
            let state: String = tx
                .query_row("SELECT state FROM tickets WHERE id=?1", [ticket], |row| {
                    row.get(0)
                })
                .optional()?
                .ok_or(Failure::Missing)?;
            if state == "delivered" {
                return Err(Failure::Conflict);
            }
        }
        handoff::stop(&tx, ticket)?;
        child_work::stop_queued(&tx, ticket)?;
        mark_yield_uncertain(&tx, ticket)?;
        tx.execute(
            "UPDATE run_effect_claims SET state='uncertain' WHERE run_token IN (
            SELECT run_token FROM ticket_children WHERE ticket_id=?1 AND state='completed')",
            [ticket],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn open_error(
        &self,
        ticket: &str,
        session: Option<&str>,
        endpoint: &'static str,
        issue: &crate::diagnostics::open::Issue,
        status: u16,
        start: std::time::Instant,
    ) -> Option<serde_json::Value> {
        crate::diagnostics::open::record_open_error(
            &self.db, ticket, session, endpoint, issue, status, start,
        )
    }

    pub fn diagnostics(&self, ticket: &str) -> Result<crate::diagnostics::History> {
        crate::diagnostics::history(&self.db, ticket)
    }

    pub fn snapshot(&self, page: visibility::Page, launch: Option<&Launch>) -> Result<Snapshot> {
        const HISTORY_LIMIT: usize = 40;
        let view = if page.view.is_empty() {
            "board"
        } else {
            &page.view
        };
        if !matches!(view, "board" | "archived" | "trash")
            || page.search.len() > 512
            || page.before.is_some_and(|id| id <= 0 || view == "board")
            || page
                .ticket_id
                .as_ref()
                .is_some_and(|s| s.is_empty() || s.len() > 256)
        {
            return Err(Failure::Invalid);
        }
        let mut views = visibility::counts(&self.db, launch)?;
        let paged = view != "board" && page.ticket_id.is_none();
        let mut cursor = None;
        let mut tickets = self.db.prepare(
            "SELECT t.id,title,text,state,revision,tags,execution,waiting,tags_revision,scope,paused,decision_revision,profile_id,b.cwd,coalesce(b.request_text,(SELECT json_extract(x.request,'$.text') FROM ticket_routes x WHERE x.ticket=t.id AND x.state='current')),t.move_seq,
             COALESCE(diag.summary,(SELECT summary FROM run_diagnostics WHERE ticket_id=t.id ORDER BY seq DESC LIMIT 1)), diag.ticket_revision=t.revision AND t.state IN ('failed','review','unknown'),
             json_extract(first.facts,'$.display.title'),
             CASE WHEN json_extract(first.facts,'$.request')=b.request_text AND t.turn_epoch=0
               AND first.id=(SELECT max(id) FROM route_rounds WHERE ticket=t.id)
               AND NOT EXISTS(SELECT 1 FROM conversation_turns WHERE ticket=t.id)
               THEN json_extract(first.facts,'$.display.goal') END
             FROM tickets t LEFT JOIN board_targets b ON b.ticket_id=t.id
             LEFT JOIN route_rounds first ON first.id=(SELECT min(id) FROM route_rounds WHERE ticket=t.id)
             LEFT JOIN run_diagnostics diag ON diag.seq=(
                SELECT d.seq FROM run_diagnostics d WHERE d.ticket_id=t.id AND json_extract(d.report,'$.component') IS NOT 'session_open' ORDER BY d.seq DESC LIMIT 1)
             WHERE ((?1 IS NULL AND t.visibility=?2) OR t.id=?1)
             AND (?3 IS NULL OR t.move_seq<?3)
             AND (?4='' OR instr(lower(t.title),lower(?4)) OR instr(lower(json_extract(first.facts,'$.display.title')),lower(?4)) OR instr(lower(substr(t.text,1,300)),lower(?4)) OR instr(lower(t.id),lower(?4)) OR EXISTS(
                 SELECT 1 FROM json_each(t.tags) WHERE instr(lower(value),lower(?4))))
             ORDER BY t.move_seq DESC,t.rowid DESC LIMIT ?5",
        )?;
        let mut sessions = self
            .db
            .prepare("SELECT id,cwd,seen,run,execution,waiting,instance,
            (SELECT min(opened_at) FROM questions WHERE ticket_id=?1 AND session_id=s.id AND pending=1),
            (SELECT subject FROM session_subjects WHERE ticket=?1 AND session_id=s.id)
            FROM sessions s WHERE ticket_id=?1 ORDER BY rowid")?;
        let mut questions = self.db.prepare(
            "SELECT id,version,summary,kind FROM questions WHERE ticket_id=?1 AND session_id=?2
                AND pending=1 ORDER BY rowid",
        )?;
        let order_revision = queue::order(&self.db)?;
        let mut cards = Vec::new();
        let mut rows = tickets.query(params![
            page.ticket_id,
            view,
            page.before,
            page.search.trim(),
            if paged { HISTORY_LIMIT as i64 + 1 } else { -1 }
        ])?;
        while let Some(row) = rows.next()? {
            if paged && cards.len() == HISTORY_LIMIT {
                views.next = cursor;
                break;
            }
            cursor = Some(row.get::<_, i64>(15)?);
            let ticket: String = row.get(0)?;
            let mut linked = Vec::new();
            let mut entries = sessions.query([&ticket])?;
            while let Some(entry) = entries.next()? {
                let session: String = entry.get(0)?;
                let pending = questions
                    .query_map(params![ticket, session], |q| {
                        Ok(QuestionView {
                            id: q.get(0)?,
                            version: q.get(1)?,
                            summary: q.get(2)?,
                            kind: q.get(3)?,
                        })
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                linked.push(SessionView {
                    subject: entry
                        .get::<_, Option<String>>(8)?
                        .map(|s| s.lines().next().unwrap_or("").to_owned()),
                    instance: entry.get(6)?,
                    tools: review::worker(
                        &self.db,
                        entry.get::<_, Option<String>>(3)?.as_deref(),
                        &entry.get::<_, String>(6)?,
                    )?,
                    terminal: handoff::controls(
                        &self.db,
                        entry.get::<_, Option<String>>(3)?.as_deref(),
                        entry.get(6)?,
                        entry.get::<_, i64>(2)? >= now() - LEASE_SECONDS,
                    )?,
                    waiting_since: entry.get(7)?,
                    id: session,
                    cwd: entry.get(1)?,
                    active: entry.get::<_, i64>(2)? >= now() - LEASE_SECONDS,
                    managed: entry.get::<_, Option<String>>(3)?.is_some(),
                    execution: entry.get(4)?,
                    waiting: entry.get(5)?,
                    questions: pending,
                });
            }
            let state: String = row.get(3)?;
            let mut execution = row.get(6)?;
            let mut waiting = row.get(7)?;
            if matches!(state.as_str(), "working" | "active") {
                execution = session_summary(linked.iter().filter_map(|s| s.execution.as_deref()))
                    .or(execution);
                waiting =
                    session_summary(linked.iter().filter_map(|s| s.waiting.as_deref())).or(waiting);
            }
            let queued = routing::queued(&self.db, &ticket)?;
            let mut queue = queue::position(&self.db, &ticket)?;
            queue.up_next = self
                .next_hint
                .as_ref()
                .is_some_and(|(v, id, _)| *v == order_revision && id.as_ref() == Some(&ticket));
            let title: String = row.get(1)?;
            let request: String = row.get(2)?;
            cards.push(TicketView {
                display_title: row
                    .get::<_, Option<String>>(18)?
                    .unwrap_or_else(|| presentation::local_title(&title, &request)),
                display_goal: row.get(19)?,
                queue,
                clarification: if state == "clarify" {
                    Some(board::clarification(&self.db, &ticket, launch)?)
                } else {
                    None
                },
                queued_sessions: (queued > 0).then_some(queued),
                reopen: if matches!(state.as_str(), "delivered" | "parked" | "stopped") {
                    conversation::candidate(&self.db, &ticket, launch)?
                } else {
                    None
                },
                delivery: review::submission(&self.db, &ticket)?,
                error_summary: row.get(16)?,
                current_error: row.get::<_, Option<bool>>(17)?.filter(|current| *current),
                saved: handoff::saved(&self.db, &ticket)?,
                card: visibility::card(&self.db, &ticket, launch)?.0,
                decision_revision: row.get(11)?,
                project_id: row.get(12)?,
                resource_claims: resources::view(&self.db, &ticket)?,
                deployment_review: deployment_review::view(&self.db, &ticket)?,
                children: child_work::view(&self.db, &ticket)?,
                decisions: effective_decisions(&self.db, &ticket)?,
                verification: verification_store::view(&self.db, &ticket)?,
                id: ticket,
                title,
                text: request,
                state,
                revision: row.get(4)?,
                tags: serde_json::from_str(&row.get::<_, String>(5)?).expect("saved tags"),
                tags_revision: row.get(8)?,
                working_directory: row.get(13)?,
                instruction: row.get(14)?,
                scope: if row.get::<_, Option<String>>(13)?.is_some() {
                    Scope::Agent
                } else {
                    Scope::from_database(&row.get::<_, String>(9)?)
                },
                paused: row.get(10)?,
                execution,
                waiting,
                sessions: linked,
            });
        }
        Ok(Snapshot {
            board_instance: self.db.query_row(
                "SELECT instance FROM board_settings WHERE singleton=1",
                [],
                |r| r.get(0),
            )?,
            order_revision,
            occupied_hint: self
                .occupied_hint
                .filter(|v| reminders::now_ms() - *v < 30000),
            views,
            protocol: 2,
            tickets: cards,
            execution_limit: self.execution_limit()?,
        })
    }

    pub fn reserve(&mut self, owned_console: bool, launch: &Launch) -> Result<Option<Run>> {
        self.reserve_next(owned_console, launch, None)
    }

    #[cfg(windows)]
    pub fn discuss(&mut self, launch: &Launch, ticket: &str, revision: i64) -> Result<Run> {
        self.reserve_next(true, launch, Some((ticket, revision)))?
            .ok_or(Failure::Conflict)
    }

    fn reserve_next(
        &mut self,
        owned_console: bool,
        launch: &Launch,
        discussion: Option<(&str, i64)>,
    ) -> Result<Option<Run>> {
        if self.draining {
            return Ok(None);
        }
        self.reconcile_console_jobs()?;
        let tx = self.db.transaction()?;
        if let Some((ticket, _)) = discussion {
            if queue::closed(&tx,ticket)? || board::clarification(&tx,ticket,Some(launch))? != "question"
                || handoff::saved(&tx,ticket)?.is_some() || child_work::has_unsettled_children(&tx,ticket)?
                || tx.query_row("SELECT EXISTS(SELECT 1 FROM questions WHERE ticket_id=?1 AND pending
                    UNION ALL SELECT 1 FROM run_effect_claims c JOIN runs r ON c.run_token=r.token WHERE r.ticket_id=?1)",
                    [ticket],|r|r.get::<_,bool>(0))?{return Err(Failure::Conflict)}
        } else {
            queue::advance(&tx, launch)?;
            advance_yielded(&tx)?;
            routing::advance(&tx)?;
        }
        let limit = limits::view(&tx)?;
        // When saturated, show the same eligible primary that the real scheduler
        // would pick. A preview never claims resources or changes a ticket.
        let preview = discussion.is_none() && limit.occupied >= limit.limit;
        let order = queue::order(&tx)?;
        if preview
            && self
                .next_hint
                .as_ref()
                .is_some_and(|(v, _, at)| *v == order && at.elapsed() < Duration::from_secs(2))
        {
            tx.commit()?;
            return Ok(None);
        }
        self.next_hint = None;
        let candidates = {
            let mut query = tx.prepare(
                "SELECT t.id,t.state,coalesce(b.request_text,json_extract(x.request,'$.text'),t.text),coalesce(x.request,r.body),
                CASE WHEN t.state='ready' THEN COALESCE(t.worker_scope,t.scope) ELSE t.scope END,
                t.decision_revision,t.profile_id,t.profile_pin
             FROM tickets t LEFT JOIN receipts r ON r.ticket_id=t.id
             LEFT JOIN board_targets b ON b.ticket_id=t.id
             LEFT JOIN ticket_routes x ON x.ticket=t.id AND x.state='current'
             WHERE t.visibility='board' AND (r.body IS NOT NULL OR b.ticket_id IS NOT NULL)
                AND t.finished_at IS NULL
                AND ((?1 IS NULL AND t.state IN ('queued','ready','verification_ready')
                    AND t.queue_mode IN ('normal','auto') AND (NOT EXISTS(SELECT 1 FROM questions WHERE ticket_id=t.id AND pending)
                       OR EXISTS(SELECT 1 FROM session_parks p WHERE p.ticket_id=t.id AND p.status='queued')))
                   OR (t.id=?1 AND t.revision=?2 AND t.state='clarify' AND b.ticket_id IS NOT NULL))
                AND t.paused=0 AND NOT EXISTS (
                    SELECT 1 FROM runs x WHERE x.ticket_id=t.id AND x.state IN ('active','unknown'))
             ORDER BY t.queue_pos,t.rowid",
            )?;
            query
                .query_map(
                    params![discussion.map(|x| x.0), discussion.map(|x| x.1)],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, Option<String>>(3)?,
                            row.get::<_, String>(4)?,
                            row.get::<_, u64>(5)?,
                            row.get::<_, Option<String>>(6)?,
                            row.get::<_, Option<String>>(7)?,
                        ))
                    },
                )?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let mut next = None;
        for (ticket, state, text, event, scope, revision, profile_id, profile_pin) in candidates {
            if tx.query_row("SELECT EXISTS(SELECT 1 FROM ticket_routes WHERE ticket=?1 AND state='current' AND actor IN ('owner','listener') AND request IS NOT NULL AND config IS NOT ?2)",params![ticket,launch.config_key],|r|r.get::<_,bool>(0))?{
                if preview {continue}
                tx.execute("UPDATE tickets SET state='review',waiting='启动配置已变化，请核对原授权',revision=revision+1 WHERE id=?1",[&ticket])?;
                continue;
            }
            let board = match board::target(&tx, &ticket, launch) {
                Ok(target) => target,
                Err(Failure::Invalid | Failure::Conflict | Failure::Forbidden) => {
                    if preview {
                        continue;
                    }
                    tx.execute("UPDATE tickets SET state='review',waiting='工作目录或启动配置已变化，请核对',revision=revision+1 WHERE id=?1",[&ticket])?;
                    continue;
                }
                Err(e) => return Err(e),
            };
            let project = match launch.pinned_profile(profile_id.as_deref(), profile_pin.as_deref())
            {
                Ok(project) => project,
                Err(_) => {
                    if preview {
                        continue;
                    }
                    tx.execute(
                        "UPDATE tickets SET state='review',waiting='项目运行配置已变化，待本人核对',
                         revision=revision+1 WHERE id=?1", [&ticket],
                    )?;
                    continue;
                }
            };
            let role = match state.as_str() {
                "queued" => Role::Router,
                "ready" | "clarify" => Role::Worker,
                _ => Role::Verifier,
            };
            if role == Role::Worker
                && board.is_some()
                && launch.verifier_args(project).is_none()
                && tx.query_row(
                    "SELECT verification_required FROM board_targets WHERE ticket_id=?1",
                    [&ticket],
                    |r| r.get::<_, bool>(0),
                )?
            {
                if !preview {
                    tx.execute("UPDATE tickets SET state='clarify',waiting='本次委托指定了独立验证，请检查验证配置',revision=revision+1 WHERE id=?1",[&ticket])?;
                }
                continue;
            }
            if role == Role::Verifier && launch.verifier_args(project).is_none() {
                if preview {
                    continue;
                }
                tx.execute(
                    "UPDATE tickets SET state='review',waiting='缺少原项目独立验证配置，待核对',
                     revision=revision+1 WHERE id=?1",
                    [&ticket],
                )?;
                continue;
            }
            let scope = if board.is_some() {
                Scope::Agent
            } else {
                Scope::from_database(&scope)
            };
            let effects = launch.resources(role, scope, project);
            let transferable = if role == Role::Worker {
                resources::transferable(&tx, &ticket)?
            } else {
                Vec::new()
            };
            if let Some(reason) = resources::wait_reason(&tx, &effects, &transferable)? {
                if preview {
                    continue;
                }
                tx.execute(
                    "UPDATE tickets SET waiting=?2,revision=revision+1
                     WHERE id=?1 AND waiting IS NOT ?2",
                    params![ticket, reason],
                )?;
                continue;
            }
            next = Some((
                board,
                ticket,
                role,
                text,
                event,
                scope,
                revision,
                project.cloned(),
                effects,
                transferable,
            ));
            break;
        }
        if preview {
            self.next_hint = Some((
                order,
                next.as_ref().map(|row| row.1.clone()),
                std::time::Instant::now(),
            ));
            tx.commit()?;
            return Ok(None);
        }
        let Some((
            mut board,
            ticket_id,
            role,
            text,
            event,
            scope,
            decision_revision,
            project,
            effects,
            transferable,
        )) = next
        else {
            if discussion.is_some() {
                return Err(Failure::Conflict);
            }
            let child = reserve_child_run(&tx, launch, owned_console)?;
            tx.commit()?;
            return Ok(child);
        };
        let token = id();
        let console_job = (role == Role::Worker
            && (owned_console || launch.hosted_worker(scope, project.as_ref())))
        .then(id);
        tx.execute(
            "INSERT INTO runs(token,ticket_id,role,state,console_job) VALUES(?1,?2,?3,'active',?4)",
            params![token, ticket_id, role.name(), console_job],
        )?;
        resources::transfer_yielded(&tx, &transferable, &token, &effects)?;
        if role == Role::Worker
            && let Some(target) = &mut board
        {
            let claim = id();
            tx.execute(
                "INSERT INTO board_claims(token,claim) VALUES(?1,?2)",
                params![token, claim],
            )?;
            target.claim = Some(claim);
            if discussion.is_some() {
                if target.checkpoint.is_some()
                    || launch.board_profile(&target.cwd)?.as_ref().map(|p| &p.id)
                        != project.as_ref().map(|p| &p.id)
                {
                    return Err(Failure::Conflict);
                }
                target.first_question = Some(id());
            }
            if target.checkpoint.is_some() && tx.execute("UPDATE session_parks SET resume_run=?1,status='opening' WHERE ticket_id=?2 AND status='queued'",params![token,ticket_id])?!=1{return Err(Failure::Conflict)}
        }
        if !resources::try_claim(&tx, &token, &effects)? {
            return Err(Failure::Conflict);
        }
        let verification = if role == Role::Verifier {
            Some(verification_store::assign(&tx, &ticket_id, &token)?)
        } else {
            None
        };
        let previous_verification = if role == Role::Worker {
            verification_store::view(&tx, &ticket_id)?
        } else {
            None
        };
        let (state, waiting) = match role {
            Role::Router => ("routing", "等 Router 判断"),
            Role::Worker => ("working", "等 OMP Worker 关联"),
            Role::Verifier => ("verifying", "独立验证进行中"),
            Role::Child => unreachable!("child work uses separate state"),
        };
        let evidence = DecisionContext {
            decision_revision,
            decisions: effective_decisions(&tx, &ticket_id)?,
        };
        let continuation = latest_continuation(&tx, &ticket_id)?;
        let children = completed_children(&tx, &ticket_id, decision_revision)?;
        tx.execute(
            "UPDATE tickets SET state=?2, waiting=?3, revision=revision+1,
             yielding_run=CASE WHEN ?4 THEN NULL ELSE yielding_run END WHERE id=?1",
            params![ticket_id, state, waiting, role == Role::Worker],
        )?;
        if discussion.is_none() {
            tx.execute("UPDATE tickets SET queue_mode='normal' WHERE id=?1 AND queue_mode='auto' AND ?2<>'router'",params![ticket_id,role.name()])?;
        }
        let references = event
            .map(|v| {
                serde_json::from_str::<Inbox>(&v)
                    .expect("saved event")
                    .references
            })
            .unwrap_or_default();
        let run = Run {
            board,
            token,
            ticket_id,
            role,
            text,
            references,
            scope,
            console_job,
            evidence,
            verification,
            previous_verification,
            project,
            effects,
            continuation,
            child_id: None,
            children,
        };
        if role == Role::Router {
            review::start_router(&tx, &run, launch)?;
        }
        if role == Role::Worker {
            launch.remember_worker(&tx, &run.token, scope, run.project.as_ref())?;
            if let Some(q) = run.board.as_ref().and_then(|b| b.first_question.as_ref()) {
                tx.execute(
                    "UPDATE worker_info SET request='ask:'||?2 WHERE run=?1",
                    params![run.token, q],
                )?;
            }
        }
        tx.commit()?;
        Ok(Some(run))
    }

    #[cfg(windows)]
    fn reconcile_console_jobs(&mut self) -> rusqlite::Result<()> {
        let candidates = {
            let mut query = self.db.prepare(
                "SELECT token,ticket_id,console_job FROM runs WHERE state='unknown' AND console_job IS NOT NULL",
            )?;
            query
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let ended: Vec<_> = candidates
            .into_iter()
            .filter(|(_, _, job)| crate::windows_job::known_empty(job))
            .collect();
        if ended.is_empty() {
            return Ok(());
        }
        let tx = self.db.transaction()?;
        for (run, ticket, job) in ended {
            tx.execute("UPDATE runs SET state='done' WHERE token=?1 AND console_job=?2 AND state='unknown'",
                params![run, job])?;
            tx.execute(
                "UPDATE tickets SET waiting='进程已退出，仍需核对在途结果', revision=revision+1
                 WHERE id=?1 AND state='unknown' AND NOT EXISTS(
                   SELECT 1 FROM runs WHERE ticket_id=?1 AND state IN ('active','unknown'))",
                [ticket],
            )?;
        }
        tx.commit()
    }

    #[cfg(not(windows))]
    fn reconcile_console_jobs(&mut self) -> rusqlite::Result<()> {
        Ok(())
    }

    #[cfg(windows)]
    pub fn show_occupied(&mut self) {
        self.occupied_hint = Some(reminders::now_ms())
    }

    pub fn worker_started(&self, token: &str) {
        let _ = self
            .db
            .execute("UPDATE worker_info SET launched=1 WHERE run=?1", [token]);
    }

    pub fn stopped(&self, run: &Run) -> Result<bool> {
        if self.draining {
            return Ok(true);
        }
        Ok(self.db.query_row(
            "SELECT (state='stopped' AND NOT EXISTS(SELECT 1 FROM conversation_opens WHERE run=?2)) OR EXISTS(SELECT 1 FROM worker_info WHERE run=?2 AND request='interrupt') FROM tickets WHERE id=?1",
            params![run.ticket_id,run.token],
            |row| row.get(0),
        )?)
    }

    pub fn finish(
        &mut self,
        run: &Run,
        result: Completion,
        proof: Option<(String, String)>,
        attempt: &mut Attempt,
    ) -> Result<()> {
        self.idle.remove(&run.token);
        if self.stopped(run)? {
            attempt.stop()
        }
        if matches!(result, Completion::Unconfirmed) {
            attempt.unconfirmed()
        }
        let tx = self.db.transaction()?;
        let outcome = match &result {
            Completion::Dispatch(_) => ("dispatch", None),
            Completion::Implement(_) => ("implement", None),
            Completion::Research(_) => ("research", None),
            Completion::Clarify(reason) => ("clarify", Some(reason.clone())),
            _ => ("failed", Some(attempt.summary().to_owned())),
        };
        Self::finish_run(&tx, run, result, proof, attempt)?;
        if run.role == Role::Router {
            review::finish_router(&tx, run, attempt, outcome.0, outcome.1.as_deref())?;
        }
        // A rejected diagnostic row must not leave a completed process active.
        if attempt.settle(&tx).is_err() {
            attempt.store_error();
        }
        tx.commit()?;
        Ok(())
    }

    fn finish_run(
        tx: &rusqlite::Transaction<'_>,
        run: &Run,
        result: Completion,
        proof: Option<(String, String)>,
        attempt: &mut Attempt,
    ) -> Result<()> {
        let run_state = if matches!(result, Completion::Unconfirmed) {
            "unknown"
        } else {
            "done"
        };
        let finished = tx.execute(
            "UPDATE runs SET state=?2 WHERE token=?1 AND state='active'",
            params![run.token, run_state],
        )?;
        if finished != 1 {
            return Err(Failure::Conflict);
        }
        tx.execute("UPDATE sessions SET seen=-1 WHERE run=?1", [&run.token])?;
        // A late result must not revive an ended round, even for a Router or a verifier.
        if queue::closed(tx,&run.ticket_id)? && !tx.query_row("SELECT EXISTS(SELECT 1 FROM conversation_opens WHERE run=?1 AND ending IS NOT NULL)",[&run.token],|r|r.get::<_,bool>(0))? {
            tx.execute("DELETE FROM conversation_opens WHERE run=?1",[&run.token])?;
            let clean=matches!(result,Completion::Exited) && !attempt.was_stopped();
            tx.execute("UPDATE worker_info SET journal_digest=?2 WHERE run=?1",params![run.token,
                if clean {proof.as_ref().map(|(_,d)|d.as_str()).unwrap_or("")}else{""}])?;
            if run.role==Role::Child {
                tx.execute("UPDATE ticket_children SET state=?2 WHERE run_token=?1",params![run.token,if run_state=="done"{"stopped"}else{"unknown"}])?;
            }
            if clean || matches!(result,Completion::NotStarted) || (run.role==Role::Router && run_state=="done"){
                resources::release_confirmed(tx,&run.token,&run.effects)?;
            }else{
                resources::mark_uncertain(tx,&run.token)?;
            }
            queue::settle(tx,&run.ticket_id)?;
            return Ok(())
        }
        if run.role == Role::Worker && run.board.is_some() {
            let clean = matches!(result, Completion::Exited) && !attempt.was_stopped();
            tx.execute(
                "UPDATE worker_info SET journal_digest=?2 WHERE run=?1",
                params![
                    run.token,
                    if clean {
                        proof
                            .as_ref()
                            .map(|(_, digest)| digest.as_str())
                            .unwrap_or("")
                    } else {
                        ""
                    }
                ],
            )?;
            if conversation::finish(tx, run, clean, proof.as_ref())? {
                return Ok(());
            }
            if clean
                && let Some((marker, _)) = proof.as_ref()
                && run.board.as_ref().and_then(|b| b.first_question.as_ref()) == Some(marker)
                && board::question_id(tx, &run.token)?.as_ref() == Some(marker)
            {
                // A normal exit with the untouched first question can reuse
                // the verified saved-session path. Never infer this on a crash.
                tx.execute("INSERT INTO session_parks(id,ticket_id,run,session_id,instance,file,question,version,node,decision_revision,status)
                    SELECT q.id,t.id,s.run,s.id,s.instance,s.file,q.id,q.version,q.node,t.decision_revision,'saving'
                    FROM tickets t JOIN sessions s ON s.ticket_id=t.id JOIN questions q ON q.ticket_id=t.id AND q.session_id=s.id
                    WHERE t.id=?1 AND t.state='working' AND t.visibility='board' AND s.run=?2
                      AND q.id=?3 AND q.pending AND q.version=1 AND q.node IS NOT NULL AND t.decision_revision=?4
                      AND NOT EXISTS(SELECT 1 FROM session_parks WHERE ticket_id=t.id AND status IN ('saving','saved','queued','opening','delivering'))",
                    params![run.ticket_id,run.token,marker,run.evidence.decision_revision])?;
            }
            let saving: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM session_parks WHERE run=?1 AND status='saving')",
                [&run.token],
                |r| r.get(0),
            )?;
            if handoff::settle_save(tx, run, proof.as_ref())? {
                return Ok(());
            }
            if saving {
                attempt.outcome(Code::Save);
            }
            if tx.execute("UPDATE session_parks SET status='failed' WHERE resume_run=?1 AND status='delivering'",[&run.token])?!=0{
                resources::mark_uncertain(tx,&run.token)?;
                attempt.outcome(Code::Reply);
                tx.execute("UPDATE tickets SET state='review',waiting='未确认回复是否送达，请检查原会话',revision=revision+1 WHERE id=?1 AND state<>'stopped'",[&run.ticket_id])?;

                return Ok(())
            }
            // Failure before a resumed claim cannot discard the previous run's effects.
            if run.board.as_ref().is_some_and(|b| b.checkpoint.is_some())
                && tx.execute("DELETE FROM board_claims WHERE token=?1", [&run.token])? != 0
            {
                resources::mark_uncertain(tx, &run.token)?;
                tx.execute(
                    "UPDATE session_parks SET status='failed' WHERE resume_run=?1",
                    [&run.token],
                )?;
                attempt.outcome(Code::Resume);
                tx.execute("UPDATE tickets SET state='review',waiting='恢复未通过检查，没有发送回复',revision=revision+1 WHERE id=?1 AND state<>'stopped'",[&run.ticket_id])?;

                return Ok(());
            }
        }
        if run.role == Role::Worker
            && tx.query_row(
                "SELECT state='delivered' FROM tickets WHERE id=?1",
                [&run.ticket_id],
                |r| r.get::<_, bool>(0),
            )?
        {
            if matches!(result, Completion::Exited) && !attempt.was_stopped() {
                resources::release_confirmed(tx, &run.token, &run.effects)?;
            } else {
                resources::mark_uncertain(tx, &run.token)?;
                tx.execute(
                    "UPDATE activities SET needs_check=1 WHERE id=(SELECT max(id) FROM activities WHERE ticket=?1) AND disposition IS NULL",
                    [&run.ticket_id],
                )?;
            }
            tx.execute(
                "UPDATE worker_info SET request=NULL WHERE run=?1",
                [&run.token],
            )?;
            return Ok(());
        }
        if matches!(result, Completion::NotStarted) {
            resources::release_confirmed(tx, &run.token, &run.effects)?;
        }
        if run.role == Role::Child {
            let exit = match result {
                Completion::Exited => child_work::ChildExit::Clean,
                Completion::Unconfirmed => child_work::ChildExit::Unconfirmed,
                _ => child_work::ChildExit::Unclean,
            };
            child_work::finish(tx, &run.token, exit)?;
            let completed: bool = tx.query_row(
                "SELECT state='completed' FROM ticket_children WHERE run_token=?1",
                [&run.token],
                |row| row.get(0),
            )?;
            if !completed {
                attempt.fail(Code::ChildNoResult);
                resources::mark_uncertain(tx, &run.token)?;
            }
            tx.execute(
                "UPDATE tickets SET revision=revision+1 WHERE id=?1",
                [&run.ticket_id],
            )?;

            return Ok(());
        }
        if run.role == Role::Verifier && run_state == "done" {
            finish_verification(tx, run, result, attempt)?;

            return Ok(());
        }
        if run.role == Role::Worker && matches!(result, Completion::Exited) {
            let handed_off: bool = tx.query_row(
                "SELECT (state IN ('verification_ready','waiting_deployment','review') AND EXISTS(
                    SELECT 1 FROM ticket_verifications WHERE ticket_id=?1 AND implementation_run=?2))
                    OR (state IN ('waiting_children','review') AND yielding_run=?2)
                 FROM tickets WHERE id=?1",
                params![run.ticket_id, run.token],
                |row| row.get(0),
            )?;
            if handed_off {
                return Ok(());
            }
        }
        if run.board.is_some() && run.role == Role::Worker && run_state == "done" {
            let unclaimed =
                tx.execute("DELETE FROM board_claims WHERE token=?1", [&run.token])? != 0;
            let delivered = tx.query_row(
                "SELECT state='delivered' FROM tickets WHERE id=?1",
                [&run.ticket_id],
                |r| r.get::<_, bool>(0),
            )?;
            // A clean, bound OMP may exit without posting any summary. Keep
            // the session reachable, but grant no permission to advance.
            let closed = !unclaimed && !delivered && matches!(result, Completion::Exited)
                && !attempt.was_stopped() && proof.as_ref().is_some_and(|(marker,_)| marker=="@delivery")
                && !child_work::has_unsettled_children(tx,&run.ticket_id)?
                && tx.execute("UPDATE tickets SET state='delivered',waiting=NULL,
                    execution='本轮已退出，可打开会话继续',revision=revision+1 WHERE id=?1
                    AND state='working' AND finished_at IS NULL AND NOT paused
                    AND EXISTS(SELECT 1 FROM board_targets WHERE ticket_id=?1 AND NOT verification_required)
                    AND EXISTS(SELECT 1 FROM sessions s JOIN worker_info w ON w.run=s.run
                        WHERE s.ticket_id=?1 AND s.run=?2 AND s.instance=w.instance AND w.source='boardWorker'
                        AND w.activity='idle' AND w.request IS NULL AND w.submitted=0)
                    AND NOT EXISTS(SELECT 1 FROM questions WHERE ticket_id=?1 AND pending)",
                    params![run.ticket_id,run.token])?==1;
            if closed {
                tx.execute(
                    "UPDATE activities SET kind='idle',session_id=(SELECT id FROM sessions WHERE run=?2)
                    WHERE id=(SELECT max(id) FROM activities WHERE ticket=?1)",
                    params![run.ticket_id, run.token],
                )?;
            }
            if unclaimed || delivered || closed {
                resources::release_confirmed(tx, &run.token, &run.effects)?;
                if unclaimed {
                    let waiting: Option<String> = tx.query_row(
                        "SELECT waiting FROM tickets WHERE id=?1",
                        [&run.ticket_id],
                        |r| r.get(0),
                    )?;
                    if let Some(code) = board::image_failure(waiting.as_deref()) {
                        attempt.outcome(code);
                        tx.execute("UPDATE tickets SET state='review',revision=revision+1 WHERE id=?1 AND state<>'stopped'",[&run.ticket_id])?;
                        return Ok(());
                    }
                    attempt.outcome(
                        if run.board.as_ref().is_some_and(|b| b.resume_id.is_some()) {
                            Code::Resume
                        } else {
                            Code::NoClaim
                        },
                    );
                    if run
                        .board
                        .as_ref()
                        .is_some_and(|b| b.first_question.is_some())
                    {
                        tx.execute("UPDATE tickets SET state='clarify',waiting='打开会话失败，请确认启动配置和扩展版本',revision=revision+1 WHERE id=?1 AND state<>'stopped'",[&run.ticket_id])?;
                    } else {
                        tx.execute("UPDATE tickets SET state='review',waiting='会话未通过接续检查，未派发本次任务',revision=revision+1 WHERE id=?1 AND state<>'stopped'",[&run.ticket_id])?;
                    }
                }

                return Ok(());
            }
        }
        resources::mark_uncertain(tx, &run.token)?;
        if run.role == Role::Router
            && matches!(
                result,
                Completion::Dispatch(_)
                    | Completion::Research(_)
                    | Completion::Implement(_)
                    | Completion::Clarify(_)
            )
        {
            let decision_revision: u64 = tx.query_row(
                "SELECT decision_revision FROM tickets WHERE id=?1",
                [&run.ticket_id],
                |row| row.get(0),
            )?;
            if decision_revision != run.evidence.decision_revision {
                tx.execute(
                    "UPDATE tickets SET state='queued', waiting='委托依据有更新，等 Router 复核', revision=revision+1
                     WHERE id=?1 AND state='routing'", [&run.ticket_id],
                )?;

                return Ok(());
            }
        }
        if matches!(result, Completion::Exited)
            && tx.query_row(
                "SELECT state<>'delivered' FROM tickets WHERE id=?1",
                [&run.ticket_id],
                |r| r.get::<_, bool>(0),
            )?
        {
            attempt.fail(Code::NoDelivery);
        }
        let (state, waiting) = match &result {
            Completion::Dispatch(_) | Completion::Research(_) | Completion::Implement(_) => {
                ("ready", "等 OMP Worker 名额")
            }
            Completion::Clarify(_) => ("clarify", "需核对委托范围"),
            Completion::Exited => ("unknown", "会话意外退出，请检查运行记录"),
            Completion::Failed | Completion::NotStarted => ("failed", attempt.summary()),
            Completion::Unconfirmed => ("unknown", "进程结局未确认，名额保留"),
            Completion::Verification(_) => unreachable!("verified report belongs to verifier"),
        };
        let reason = match &result {
            Completion::Dispatch(reason)
            | Completion::Research(reason)
            | Completion::Implement(reason)
            | Completion::Clarify(reason) => Some(reason.as_str()),
            _ => None,
        };
        let worker_scope = match result {
            _ if run.scope == Scope::Agent => None,
            Completion::Research(_) => Some(Scope::Research.name()),
            Completion::Implement(_) => Some(Scope::Implement.name()),
            _ => None,
        };
        tx.execute(
            "UPDATE tickets SET state=?2, waiting=?3, execution=COALESCE(?4,execution),
                worker_scope=COALESCE(?5,worker_scope), revision=revision+1
             WHERE id=?1 AND state NOT IN ('stopped','delivered')",
            params![run.ticket_id, state, waiting, reason, worker_scope],
        )?;
        child_work::retire_stale_queued(tx, &run.ticket_id)?;

        Ok(())
    }
}

fn resolve_observation(db: &Connection, report: &Report) -> Result<bool> {
    let id = report.question_id.as_deref().ok_or(Failure::Invalid)?;
    let version = report.version.ok_or(Failure::Invalid)?;
    let retrospective = report.operation == "native_finished";
    let outcome = report.tool_outcome.as_deref();
    if retrospective
        && (version != 1
            || report.node_id.is_none()
            || !matches!(report.kind.as_deref(), Some("ask" | "approval"))
            || report.summary.is_none())
    {
        return Err(Failure::Invalid);
    }
    let existing = db
        .query_row(
            "SELECT kind,node,version,pending,outcome,field_count,summary FROM questions
         WHERE id=?1 AND ticket_id=?2 AND session_id=?3",
            params![id, report.ticket_id, report.session_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, bool>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<i64>>(5)?,
                    row.get::<_, String>(6)?,
                ))
            },
        )
        .optional()?;
    let kind = existing
        .as_ref()
        .map(|row| row.0.as_str())
        .or(report.kind.as_deref())
        .ok_or(Failure::Conflict)?;
    if retrospective && report.kind.as_deref() != Some(kind) {
        return Err(Failure::Conflict);
    }
    let observed = match (kind, outcome, report.summary.as_deref()) {
        ("discussion" | "coordination", None, Some(reply)) if !reply.trim().is_empty() => reply,
        ("ask", Some(result @ ("submitted" | "cancelled" | "timedOut" | "invalid")), _) => result,
        ("approval", Some(result @ ("approved" | "denied" | "cancelled" | "timedOut")), _) => {
            result
        }
        _ => return Err(Failure::Invalid),
    };
    let Some((_, node, current, pending, old_outcome, old_count, summary)) = existing else {
        if !retrospective {
            return Err(Failure::Conflict);
        }
        // A native action that finished while disconnected is already history.
        // Keep its exact identity without creating a transient reminder.
        let inserted = db.execute(
            "INSERT OR IGNORE INTO questions(id,ticket_id,origin,session_id,node,origin_node,summary,kind,
                version,pending,field_count,outcome)
             VALUES(?1,?2,?3,?3,?4,?4,?5,?6,2,0,?7,?8)",
            params![id,report.ticket_id,report.session_id,report.node_id,report.summary,kind,report.field_count,observed],
        )?;
        return if inserted == 1 {
            Ok(true)
        } else {
            Err(Failure::Conflict)
        };
    };
    if node != report.node_id
        || (version > 1 && node.is_none())
        || (retrospective && report.summary.as_deref() != Some(summary.as_str()))
    {
        return Err(Failure::Conflict);
    }
    if !pending {
        return if version.checked_add(1) == Some(current)
            && old_outcome.as_deref() == Some(observed)
            && (report.field_count.is_none() || report.field_count == old_count)
        {
            Ok(false)
        } else {
            Err(Failure::Conflict)
        };
    }
    if version != current {
        return Err(Failure::Conflict);
    }
    db.execute(
        "UPDATE questions SET pending=0,version=version+1,outcome=?2,
            field_count=COALESCE(?3,field_count) WHERE id=?1",
        params![id, observed, report.field_count],
    )?;
    Ok(true)
}

fn reserve_child_run(db: &Connection, launch: &Launch, owned_console: bool) -> Result<Option<Run>> {
    let mut cursor = 0;
    loop {
        let queued = child_work::candidates(db, cursor, 32)?;
        if queued.is_empty() {
            return Ok(None);
        }
        for child in queued {
            cursor = child.cursor;
            let (state, text, origin, parent_id, parent_pin): (String,String,String,Option<String>,Option<String>) = db.query_row(
                "SELECT t.state,coalesce(b.request_text,json_extract(x.request,'$.text'),t.text),coalesce(x.request,r.body,'{}'),t.profile_id,t.profile_pin
                 FROM tickets t LEFT JOIN receipts r ON t.id=r.ticket_id LEFT JOIN board_targets b ON b.ticket_id=t.id
                 LEFT JOIN ticket_routes x ON x.ticket=t.id AND x.state='current'
                 WHERE t.id=?1", [&child.ticket_id], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?)),
            )?;
            if !matches!(state.as_str(), "working" | "waiting_children") {
                continue;
            }
            let project = match (
                launch.pinned_profile(parent_id.as_deref(), parent_pin.as_deref()),
                launch.pinned_profile(child.profile_id.as_deref(), child.profile_pin.as_deref()),
            ) {
                (Ok(_), Ok(project)) => project,
                _ => {
                    db.execute("UPDATE ticket_children SET state='stopped',result='原项目配置已变化，子工作未开始'
                        WHERE id=?1 AND state='queued'", [&child.id])?;
                    db.execute(
                        "UPDATE tickets SET revision=revision+1 WHERE id=?1",
                        [&child.ticket_id],
                    )?;
                    continue;
                }
            };
            let role = Role::Child;
            let mut target = match board::target(db, &child.ticket_id, launch) {
                Ok(value) => value,
                Err(_) => {
                    db.execute("UPDATE ticket_children SET state='stopped',result='原工作目录已变化' WHERE id=?1",[&child.id])?;
                    continue;
                }
            };
            if child.profile_id != parent_id
                && let Some(parent) = target.as_mut()
                && let Some(p) = project
            {
                parent.cwd = p.cwd.clone();
                parent.location_key = board::directory(p.cwd.to_str().ok_or(Failure::Invalid)?)?.1;
            }
            let scope = Scope::from_database(&child.scope);
            let effects = launch.resources(role, scope, project);
            let transferable = resources::transferable(db, &child.ticket_id)?;
            if resources::wait_reason(db, &effects, &transferable)?.is_some() {
                continue;
            }
            let token = id();
            let console_job = (owned_console || launch.hosted_worker(scope, project)).then(id);
            db.execute(
                "INSERT INTO runs(token,ticket_id,role,state,console_job) VALUES(?1,?2,'child','active',?3)",
                params![token,child.ticket_id,console_job],
            )?;
            launch.remember_worker(db, &token, scope, project)?;
            resources::transfer_yielded(db, &transferable, &token, &effects)?;
            if !resources::try_claim(db, &token, &effects)? {
                return Err(Failure::Conflict);
            }
            child_work::reserve(db, &child.id, &token)?;
            db.execute(
                "UPDATE tickets SET queue_mode='normal',revision=revision+1 WHERE id=?1",
                [&child.ticket_id],
            )?;
            let references = if origin == "{}" {
                Vec::new()
            } else {
                serde_json::from_str::<Inbox>(&origin)
                    .expect("saved event")
                    .references
            };
            let evidence = DecisionContext {
                decision_revision: child.decision_revision,
                decisions: effective_decisions(db, &child.ticket_id)?,
            };
            let continuation = latest_continuation(db, &child.ticket_id)?;
            return Ok(Some(Run {
                board: target,
                token,
                ticket_id: child.ticket_id,
                role,
                text: format!(
                    "Child objective: {}\nOriginal commission: {}",
                    child.objective, text
                ),
                references,
                scope,
                console_job,
                evidence,
                verification: None,
                previous_verification: None,
                project: project.cloned(),
                effects,
                continuation,
                child_id: Some(child.id),
                children: Vec::new(),
            }));
        }
    }
}

fn completed_children(
    db: &Connection,
    ticket: &str,
    revision: u64,
) -> rusqlite::Result<Vec<ChildView>> {
    Ok(child_work::view(db, ticket)?
        .into_iter()
        .filter(|child| child.state == "completed" && child.decision_revision == revision)
        .collect())
}

fn advance_yielded(db: &Connection) -> rusqlite::Result<()> {
    let mut statement = db.prepare(
        "SELECT t.id, EXISTS (SELECT 1 FROM ticket_children c WHERE c.ticket_id=t.id
                 AND c.decision_revision=t.decision_revision AND c.state='completed') AND NOT EXISTS(
                 SELECT 1 FROM ticket_children c WHERE c.ticket_id=t.id
                 AND c.decision_revision=t.decision_revision AND c.state IN ('unknown','stopped'))
         FROM tickets t JOIN runs r ON r.token=t.yielding_run AND r.state='done'
         WHERE t.state='waiting_children' AND t.finished_at IS NULL AND t.queue_mode IN ('normal','auto') AND NOT EXISTS(
            SELECT 1 FROM ticket_children c WHERE c.ticket_id=t.id AND c.state IN ('queued','running','reported'))",
    )?;
    let ready = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (ticket, healthy) in ready {
        let (state, waiting) = if healthy {
            ("ready", "子工作已退场，等待原委托接续")
        } else {
            ("review", "子工作结果待核对")
        };
        db.execute(
            "UPDATE tickets SET state=?2,waiting=?3,revision=revision+1 WHERE id=?1",
            params![ticket, state, waiting],
        )?;
        if !healthy {
            mark_yield_uncertain(db, &ticket)?;
        }
    }
    Ok(())
}

fn primary_binding(
    db: &Connection,
    session: &SessionRef,
    worker: Option<&str>,
) -> Result<(Option<String>, Option<String>, String)> {
    if queue::closed(db, &session.ticket_id)? {
        return Err(Failure::Conflict);
    }
    let (run, primary, profile, pin, state): (Option<String>,bool,Option<String>,Option<String>,String) = db.query_row(
        "SELECT s.run, COALESCE(r.role='worker' AND r.state='active', FALSE), t.profile_id,t.profile_pin,t.state
         FROM sessions s JOIN tickets t ON t.id=s.ticket_id LEFT JOIN runs r ON r.token=s.run
         WHERE s.ticket_id=?1 AND s.id=?2 AND s.instance=?3 AND s.seen>=?4",
        params![session.ticket_id, session.session_id, session.instance_id, now()-LEASE_SECONDS],
        |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?)),
    ).optional()?.ok_or(Failure::Conflict)?;
    if run.as_deref() != worker {
        return Err(Failure::Forbidden);
    }
    if let Some(token) = worker
        && (!primary || board::question_id(db, token)?.is_some())
    {
        return Err(Failure::Forbidden);
    }
    Ok((profile, pin, state))
}

fn mark_yield_uncertain(db: &Connection, ticket: &str) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE run_effect_claims SET state='uncertain' WHERE run_token IN (
        SELECT yielding_run FROM tickets WHERE id=?1)",
        [ticket],
    )?;
    Ok(())
}

fn latest_continuation(db: &Connection, ticket: &str) -> rusqlite::Result<Option<String>> {
    db.query_row(
        "SELECT group_concat(text,char(10)) FROM (
          SELECT text,rev FROM (
            SELECT text,ticket_revision AS rev FROM ticket_continuations WHERE ticket_id=?1 ORDER BY rowid DESC LIMIT 1)
          UNION ALL SELECT feedback,feedback_revision FROM activities WHERE id=(
              SELECT max(id) FROM activities WHERE ticket=?1 AND disposition='revise')
              AND NOT EXISTS(SELECT 1 FROM board_targets WHERE ticket_id=?1)
          ORDER BY rev) WHERE rev>=coalesce((SELECT started_revision FROM ticket_routes WHERE ticket=?1 AND state='current'),0)",
        [ticket],
        |row| row.get(0),
    )
}

fn effective_decisions(db: &Connection, ticket: &str) -> rusqlite::Result<Vec<Decision>> {
    let mut query = db.prepare(
        "SELECT d.subject,d.quote,d.session_id,d.node_id,d.revision FROM ticket_decisions d
         WHERE d.ticket_id=?1 AND NOT EXISTS (
            SELECT 1 FROM ticket_decisions x WHERE x.ticket_id=d.ticket_id
            AND x.subject=d.subject AND x.revision>d.revision) ORDER BY d.revision",
    )?;
    query
        .query_map([ticket], |row| {
            Ok(Decision {
                subject: row.get(0)?,
                quote: row.get(1)?,
                session_id: row.get(2)?,
                node_id: row.get(3)?,
                revision: row.get(4)?,
            })
        })?
        .collect()
}

fn finish_verification(
    db: &Connection,
    run: &Run,
    result: Completion,
    attempt: &mut Attempt,
) -> Result<()> {
    let unavailable = VerificationReport {
        before: None,
        after: None,
        cases: Vec::new(),
    };
    let report = match &result {
        Completion::Verification(report) => report,
        _ => &unavailable,
    };
    let assessment = match verification_store::complete(db, &run.ticket_id, &run.token, report) {
        Err(Failure::Invalid) => {
            verification_store::complete(db, &run.ticket_id, &run.token, &unavailable)?
        }
        result => result?,
    };
    let pending: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM questions WHERE ticket_id=?1 AND pending=1)",
        [&run.ticket_id],
        |row| row.get(0),
    )?;
    let (state, waiting) = match assessment {
        Assessment::Verified if !pending => ("delivered", None),
        Assessment::Verified => ("review", Some("独立验证已通过，仍有本人待答")),
        Assessment::ActionableFailure
            if db.query_row(
                "SELECT EXISTS(SELECT 1 FROM board_targets WHERE ticket_id=?1)",
                [&run.ticket_id],
                |r| r.get::<_, bool>(0),
            )? =>
        {
            ("review", Some("独立验证发现问题，请查看验证记录"))
        }
        Assessment::ActionableFailure
            if verification_store::repeated_failure(db, &run.ticket_id)? =>
        {
            ("review", Some("同一缺陷重复出现，等待核对修复方向"))
        }
        Assessment::ActionableFailure => ("ready", Some("已定位缺陷，等待范围内修复并复测")),
        Assessment::Stale(_) => ("review", Some("验证依据或版本已变化，当前结果待核对")),
        Assessment::Incomplete(_) | Assessment::Rejected(_) => {
            attempt.fail(Code::Verification);
            ("review", Some("独立验证证据不足，待核对"))
        }
    };
    if matches!(
        assessment,
        Assessment::Verified | Assessment::ActionableFailure
    ) {
        resources::release_confirmed(db, &run.token, &run.effects)?;
        resources::release_verified_work(db, &run.ticket_id, &run.token)?;
    } else {
        resources::mark_uncertain(db, &run.token)?;
        resources::mark_unverified_work(db, &run.ticket_id, &run.token)?;
    }
    let summary = if matches!(assessment, Assessment::Verified) {
        Some(format!(
            "独立验证通过，共 {} 项。请核对实施结果和下方验证依据。",
            report.cases.len()
        ))
    } else {
        None
    };
    db.execute(
        "UPDATE tickets SET state=?2, waiting=?3,execution=COALESCE(?4,execution), revision=revision+1
         WHERE id=?1 AND state NOT IN ('stopped','delivered')",
        params![run.ticket_id, state, waiting,summary],
    )?;
    Ok(())
}

fn session_summary<'a>(summaries: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut summaries = summaries.peekable();
    let first = summaries.next()?;
    let mut text = first.chars().take(160).collect::<String>();
    if let Some(second) = summaries.next() {
        text.push_str(" · ");
        text.extend(second.chars().take(160));
    }
    if summaries.peek().is_some() {
        text.push_str(" · 另有会话");
    }
    Some(text)
}

pub enum Completion {
    Dispatch(String),
    Research(String),
    Implement(String),
    Verification(VerificationReport),
    Clarify(String),
    Exited,
    Failed,
    NotStarted,
    Unconfirmed,
}
