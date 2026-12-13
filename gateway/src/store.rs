use std::{
    fs::{File, OpenOptions},
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub type Result<T> = std::result::Result<T, Failure>;

#[derive(Debug)]
pub enum Failure {
    Database(rusqlite::Error),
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

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Inbox {
    pub event_id: String,
    pub kind: String,
    pub text: String,
    pub title: Option<String>,
    #[serde(default)]
    pub references: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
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
pub struct Snapshot {
    pub protocol: u8,
    pub tickets: Vec<TicketView>,
}

#[derive(Serialize)]
pub struct TicketView {
    id: String,
    title: String,
    text: String,
    state: String,
    revision: i64,
    tags: Vec<String>,
    execution: Option<String>,
    waiting: Option<String>,
    sessions: Vec<SessionView>,
}

#[derive(Serialize)]
struct SessionView {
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

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssignedQuestion {
    pub id: String,
    pub version: i64,
    pub summary: String,
    pub kind: String,
    pub node_id: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Router,
    Worker,
}

impl Role {
    fn name(self) -> &'static str {
        match self {
            Self::Router => "router",
            Self::Worker => "worker",
        }
    }
}

pub struct Run {
    pub token: String,
    pub ticket_id: String,
    pub role: Role,
    pub text: String,
    pub references: Vec<String>,
}

pub struct Store {
    db: Connection,
    _instance_lock: File,
}

impl Store {
    pub fn open(path: &Path) -> std::result::Result<Self, Box<dyn std::error::Error>> {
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
        tx.execute_batch(
            "UPDATE tickets SET state='unknown', revision=revision+1,
                waiting='先核对上次进程，当前名额仍保留'
             WHERE state NOT IN ('stopped','delivered') AND id IN
                (SELECT ticket_id FROM runs WHERE state='active');
             UPDATE runs SET state='unknown' WHERE state='active';
             UPDATE sessions SET seen=0 WHERE seen>0;",
        )?;
        tx.commit()?;
        Ok(Self {
            db,
            _instance_lock: lock,
        })
    }

    pub fn accept(&mut self, event: Inbox) -> Result<(Receipt, bool)> {
        let body = serde_json::to_string(&event).expect("inbox serializes");
        let tx = self.db.transaction()?;
        let previous = tx
            .query_row(
                "SELECT body,response FROM receipts WHERE event_id=?1",
                [&event.event_id],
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

        let receipt = Receipt {
            receipt_id: id(),
            ticket_id: id(),
            state: "queued".into(),
            revision: 1,
        };
        let title = event
            .title
            .unwrap_or_else(|| event.text.trim().chars().take(72).collect());
        let tags = serde_json::to_string(&event.tags).expect("tags serialize");
        tx.execute(
            "INSERT INTO tickets(id,title,text,tags,state,waiting)
             VALUES (?1,?2,?3,?4,'queued','等 Router 分派')",
            params![receipt.ticket_id, title, event.text, tags],
        )?;
        tx.execute(
            "INSERT INTO receipts(event_id,body,id,ticket_id,response) VALUES (?1,?2,?3,?4,?5)",
            params![
                event.event_id,
                body,
                receipt.receipt_id,
                receipt.ticket_id,
                serde_json::to_string(&receipt).expect("receipt serializes")
            ],
        )?;
        tx.commit()?;
        Ok((receipt, false))
    }

    pub fn receipt(&self, id: &str) -> Result<Receipt> {
        self.db
            .query_row("SELECT response FROM receipts WHERE id=?1", [id], |row| {
                row.get::<_, String>(0)
            })
            .optional()?
            .map(|response| serde_json::from_str(&response).expect("saved receipt"))
            .ok_or(Failure::Missing)
    }

    fn validate_worker(&self, ticket: &str, token: &str) -> Result<()> {
        let valid: bool = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM runs WHERE ticket_id=?1
                AND token=?2 AND role='worker' AND state='active')",
            params![ticket, token],
            |row| row.get(0),
        )?;
        if !valid {
            return Err(Failure::Unauthorized);
        }
        Ok(())
    }

    pub fn bind(&mut self, binding: Binding, worker: Option<&str>) -> Result<String> {
        let ticket = match (&binding.ticket_id, worker) {
            (Some(ticket), Some(token)) => {
                self.validate_worker(ticket, token)?;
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
        let state: String = tx
            .query_row("SELECT state FROM tickets WHERE id=?1", [&ticket], |row| {
                row.get(0)
            })
            .optional()?
            .ok_or(Failure::Missing)?;
        if state == "stopped" || state == "delivered" {
            return Err(Failure::Conflict);
        }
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
            if cwd != binding.cwd
                || run.as_deref() != worker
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
                file=excluded.file, instance=excluded.instance, activation=excluded.activation, seen=excluded.seen",
            params![ticket, binding.session_id, binding.cwd, binding.session_file, binding.instance_id,
                binding.activation, worker, now()],
        )?;
        if worker.is_some() {
            tx.execute(
                "UPDATE tickets SET state='working', waiting=NULL, execution='OMP Worker 已关联',
                 revision=revision+1 WHERE id=?1",
                [&ticket],
            )?;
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
            self.validate_worker(&report.ticket_id, token)?;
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
        if matches!(state.as_str(), "stopped" | "delivered") || seen < now() - LEASE_SECONDS {
            return Err(Failure::Conflict);
        }

        match report.operation.as_str() {
            "question" => {
                let id = report.question_id.as_deref().ok_or(Failure::Invalid)?;
                let summary = report.summary.as_deref().ok_or(Failure::Invalid)?;
                let kind = report.kind.as_deref().unwrap_or("discussion");
                if !matches!(kind, "discussion" | "ask" | "approval") {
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
            }
            "accept" => {
                let id = report.question_id.as_deref().ok_or(Failure::Invalid)?;
                let version = report.version.ok_or(Failure::Invalid)?;
                let node = report.node_id.as_deref().ok_or(Failure::Invalid)?;
                let updated = tx.execute(
                    "UPDATE questions SET node=?5 WHERE id=?1 AND version=?2 AND version>1 AND pending=1
                        AND ticket_id=?3 AND session_id=?4 AND kind='discussion' AND (node IS NULL OR node=?5)",
                    params![id, version, report.ticket_id, report.session_id, node],
                )?;
                if updated != 1 {
                    return Err(Failure::Conflict);
                }
            }
            "resolve" => {
                let id = report.question_id.as_deref().ok_or(Failure::Invalid)?;
                let version = report.version.ok_or(Failure::Invalid)?;
                let (kind, node): (String, Option<String>) = tx
                    .query_row(
                        "SELECT kind,node FROM questions WHERE id=?1 AND version=?2 AND pending=1
                        AND ticket_id=?3 AND session_id=?4",
                        params![id, version, report.ticket_id, report.session_id],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()?
                    .ok_or(Failure::Conflict)?;
                if node != report.node_id || (version > 1 && node.is_none()) {
                    return Err(Failure::Conflict);
                }
                let outcome = report.tool_outcome.as_deref();
                match (kind.as_str(), outcome) {
                    ("discussion", None)
                        if report
                            .summary
                            .as_ref()
                            .is_some_and(|s| !s.trim().is_empty()) =>
                    {
                        ()
                    }
                    ("ask", Some("submitted" | "cancelled" | "timedOut" | "invalid")) => (),
                    ("approval", Some("approved" | "denied" | "cancelled" | "timedOut")) => (),
                    _ => return Err(Failure::Invalid),
                }
                // Preserve the observation; it never changes launch scope or releases a stop.
                tx.execute(
                    "UPDATE questions SET pending=0, version=version+1, outcome=?2,
                        field_count=COALESCE(?3,field_count) WHERE id=?1",
                    params![
                        id,
                        outcome.or(report.summary.as_deref()),
                        report.field_count
                    ],
                )?;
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
            "deliver" => {
                let summary = report.summary.as_deref().ok_or(Failure::Invalid)?;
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
                "SELECT q.ticket_id,s.file,s.cwd,s.instance,s.activation,q.node,s.seen,t.state
             FROM questions q JOIN sessions s ON s.id=q.session_id AND s.ticket_id=q.ticket_id
             JOIN tickets t ON t.id=q.ticket_id
             WHERE q.id=?1 AND q.pending=1 AND q.version=?2 AND q.session_id=?3",
                params![id, reference.version, reference.session_id],
                |row| {
                    Ok((
                        Target {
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
        if next == target.session_id {
            return Err(Failure::Invalid);
        }
        let tx = self.db.transaction()?;
        let updated = tx.execute(
            "UPDATE questions SET session_id=?2, version=version+1, node=NULL
             WHERE id=?1 AND kind='discussion' AND EXISTS (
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
        tx.commit()?;
        Ok(reference.version + 1)
    }

    pub fn stop(&self, ticket: &str) -> Result<()> {
        let updated = self.db.execute(
            "UPDATE tickets SET state='stopped', execution='已收到停止指令', waiting=NULL, revision=revision+1
             WHERE id=?1 AND state<>'stopped'", [ticket],
        )?;
        if updated == 0 {
            self.db
                .query_row("SELECT 1 FROM tickets WHERE id=?1", [ticket], |_| Ok(()))
                .optional()?
                .ok_or(Failure::Missing)?;
        }
        Ok(())
    }

    pub fn snapshot(&self) -> Result<Snapshot> {
        let mut tickets = self.db.prepare(
            "SELECT id,title,text,state,revision,tags,execution,waiting FROM tickets ORDER BY rowid DESC",
        )?;
        let mut sessions = self
            .db
            .prepare("SELECT id,cwd,seen,run,execution,waiting FROM sessions WHERE ticket_id=?1 ORDER BY rowid")?;
        let mut questions = self.db.prepare(
            "SELECT id,version,summary,kind FROM questions WHERE ticket_id=?1 AND session_id=?2
                AND pending=1 ORDER BY rowid",
        )?;
        let mut cards = Vec::new();
        let mut rows = tickets.query([])?;
        while let Some(row) = rows.next()? {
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
            cards.push(TicketView {
                id: ticket,
                title: row.get(1)?,
                text: row.get(2)?,
                state,
                revision: row.get(4)?,
                tags: serde_json::from_str(&row.get::<_, String>(5)?).expect("saved tags"),
                execution,
                waiting,
                sessions: linked,
            });
        }
        Ok(Snapshot {
            protocol: 2,
            tickets: cards,
        })
    }

    pub fn reserve(&mut self, limit: u32) -> Result<Option<Run>> {
        let tx = self.db.transaction()?;
        let used: u32 = tx.query_row(
            "SELECT count(*) FROM runs WHERE state IN ('active','unknown')",
            [],
            |row| row.get(0),
        )?;
        if used >= limit {
            return Ok(None);
        }
        let job = tx.query_row(
            "SELECT t.id,t.state,t.text,r.body FROM tickets t JOIN receipts r ON r.ticket_id=t.id
             WHERE t.state IN ('queued','ready') ORDER BY t.rowid LIMIT 1",
            [], |row| Ok((row.get::<_, String>(0)?,row.get::<_, String>(1)?,
                         row.get::<_, String>(2)?,row.get::<_, String>(3)?)),
        ).optional()?;
        let Some((ticket_id, state, text, event)) = job else {
            return Ok(None);
        };
        let role = if state == "queued" {
            Role::Router
        } else {
            Role::Worker
        };
        let token = id();
        tx.execute(
            "INSERT INTO runs(token,ticket_id,role,state) VALUES(?1,?2,?3,'active')",
            params![token, ticket_id, role.name()],
        )?;
        let (state, waiting) = if role == Role::Router {
            ("routing", "等 Router 判断")
        } else {
            ("working", "等 OMP Worker 关联")
        };
        tx.execute(
            "UPDATE tickets SET state=?2, waiting=?3, revision=revision+1 WHERE id=?1",
            params![ticket_id, state, waiting],
        )?;
        tx.commit()?;
        let event: Inbox = serde_json::from_str(&event).expect("saved event");
        Ok(Some(Run {
            token,
            ticket_id,
            role,
            text,
            references: event.references,
        }))
    }

    pub fn stopped(&self, run: &Run) -> Result<bool> {
        Ok(self.db.query_row(
            "SELECT state='stopped' FROM tickets WHERE id=?1",
            [&run.ticket_id],
            |row| row.get(0),
        )?)
    }

    pub fn finish(&mut self, run: &Run, result: Completion) -> Result<()> {
        let tx = self.db.transaction()?;
        let run_state = if matches!(result, Completion::Unconfirmed) {
            "unknown"
        } else {
            "done"
        };
        tx.execute(
            "UPDATE runs SET state=?2 WHERE token=?1 AND state='active'",
            params![run.token, run_state],
        )?;
        tx.execute("UPDATE sessions SET seen=-1 WHERE run=?1", [&run.token])?;
        let (state, waiting) = match &result {
            Completion::Research(_) => ("ready", "等 OMP Worker 名额"),
            Completion::Clarify(_) => ("clarify", "需核对委托范围"),
            Completion::Exited => ("unknown", "OMP Worker 已退出，需核对交付情况"),
            Completion::Failed => ("failed", "启动或执行失败，待核对"),
            Completion::Unconfirmed => ("unknown", "进程结局未确认，名额保留"),
        };
        let reason = match &result {
            Completion::Research(reason) | Completion::Clarify(reason) => Some(reason.as_str()),
            _ => None,
        };
        tx.execute(
            "UPDATE tickets SET state=?2, waiting=?3, execution=COALESCE(?4,execution), revision=revision+1
             WHERE id=?1 AND state NOT IN ('stopped','delivered')",
            params![run.ticket_id,state,waiting,reason],
        )?;
        tx.commit()?;
        Ok(())
    }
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
    Research(String),
    Clarify(String),
    Exited,
    Failed,
    Unconfirmed,
}
