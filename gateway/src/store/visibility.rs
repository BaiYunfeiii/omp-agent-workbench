//! The same eligibility checks drive the menu and the transactional command.
//! Moving a card does not grant execution rights or revoke a receipt.
use super::*;

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Page {
    pub view: String,
    pub search: String,
    pub before: Option<i64>,
    pub ticket_id: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Views {
    pub board: i64,
    pub archived: i64,
    pub trash: i64,
    pub dispatch: bool,
    pub next: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    pub location: String,
    pub moved_at: Option<i64>,
    pub trash_origin: Option<String>,
    pub running: u32,
    pub unknown: u32,
    pub can_reconcile: bool,
    pub can_cancel: bool,
    pub first_start: bool,
    pub blocked: Option<&'static str>,
    pub resume_blocked: Option<&'static str>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Move {
    pub event_id: String,
    pub action: String,
    pub revision: i64,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Moved {
    pub location: String,
    pub revision: i64,
}

pub fn visible(db: &Connection, ticket: &str) -> Result<()> {
    match db
        .query_row(
            "SELECT visibility FROM tickets WHERE id=?1",
            [ticket],
            |r| r.get::<_, String>(0),
        )
        .optional()?
    {
        Some(v) if v == "board" => Ok(()),
        Some(_) => Err(Failure::Conflict),
        None => Err(Failure::Missing),
    }
}

pub fn counts(db: &Connection, launch: Option<&Launch>) -> Result<Views> {
    let dispatch = launch.is_some_and(Launch::dispatch_enabled);
    Ok(db.query_row("SELECT count(*) FILTER (WHERE visibility='board'),
        count(*) FILTER (WHERE visibility='archived'), count(*) FILTER (WHERE visibility='trash') FROM tickets",[],
        |r|Ok(Views{board:r.get(0)?,archived:r.get(1)?,trash:r.get(2)?,dispatch,next:None}))?)
}

pub fn card(db: &Connection, ticket: &str, launch: Option<&Launch>) -> Result<(Card, i64)> {
    let mut query=db.prepare_cached(
        "SELECT t.visibility,t.moved_at,t.trash_origin,t.revision,t.state,
          (SELECT count(*) FROM runs WHERE ticket_id=t.id AND state='active'),
          (SELECT count(*) FROM runs WHERE ticket_id=t.id AND state='unknown'),
          EXISTS(SELECT 1 FROM run_effect_claims c JOIN runs r ON c.run_token=r.token WHERE r.ticket_id=t.id),
          EXISTS(SELECT 1 FROM run_effect_claims c JOIN runs r ON c.run_token=r.token WHERE r.ticket_id=t.id AND c.state='uncertain'),
          EXISTS(SELECT 1 FROM ticket_children WHERE ticket_id=t.id AND state NOT IN ('completed','stopped')),
          EXISTS(SELECT 1 FROM questions WHERE ticket_id=t.id AND pending=1),
          b.ticket_id IS NOT NULL AND b.resume_id IS NULL AND
            NOT EXISTS(SELECT 1 FROM runs WHERE ticket_id=t.id) AND
            NOT EXISTS(SELECT 1 FROM sessions WHERE ticket_id=t.id) AND
            NOT EXISTS(SELECT 1 FROM ticket_children WHERE ticket_id=t.id) AND
            NOT EXISTS(SELECT 1 FROM receipts WHERE ticket_id=t.id) AND
            (SELECT count(*) FROM board_submissions WHERE ticket_id=t.id)=1,
          t.paused,b.config_key,b.ticket_id IS NOT NULL
         FROM tickets t LEFT JOIN board_targets b ON t.id=b.ticket_id WHERE t.id=?1")?;
    let mut rows = query.query([ticket])?;
    let r = rows.next()?.ok_or(Failure::Missing)?;
    let state: String = r.get(4)?;
    let running = r.get::<_, u32>(5)?;
    let unknown = r.get::<_, u32>(6)?;
    let claims = r.get::<_, bool>(7)?;
    let needs_review: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM deliveries WHERE ticket=?1 AND needs_check=1)",
        [ticket],
        |r| r.get(0),
    )?;
    let uncertain = r.get::<_, bool>(8)? || needs_review;
    let children = r.get::<_, bool>(9)?;
    let pending = r.get::<_, bool>(10)?;
    let location: String = r.get(0)?;
    let ended = queue::closed(db, ticket)?;
    let can_cancel = !ended
        && location == "board"
        && state == "queued"
        && r.get::<_, bool>(11)?
        && !claims
        && !pending
        && routing::queued(db, ticket)? == 0;
    let can_reconcile = location == "board"
        && uncertain
        && running == 0
        && unknown == 0
        && matches!(
            state.as_str(),
            "stopped" | "failed" | "unknown" | "review" | "delivered"
        );
    let blocked = if unknown > 0 {
        Some("请先确认进程是否已退出。")
    } else if running > 0 {
        Some("请先结束运行中的任务。")
    } else if claims || needs_review {
        Some("请先检查资源占用。")
    } else if children {
        Some("还有子任务未结束。")
    } else if db.query_row(
        "SELECT EXISTS(SELECT 1 FROM next_requests WHERE ticket=?1)",
        [ticket],
        |r| r.get::<_, bool>(0),
    )? {
        Some("还有新要求在排队")
    } else if ended || state == "stopped" {
        None
    } else if routing::queued(db, ticket)? > 0 {
        Some("还有会话在排队")
    } else if pending {
        Some("请先回复，或点「完成」。")
    } else if state == "delivered" {
        let approved:bool=db.query_row("SELECT COALESCE((SELECT disposition='accept' FROM deliveries WHERE ticket=?1 ORDER BY id DESC LIMIT 1),0)",[ticket],|r|r.get(0))?;
        if approved {
            None
        } else {
            Some("请先点「完成」。")
        }
    } else {
        Some("任务结束后才能归档或删除。")
    };
    let resume_blocked = if !r.get::<_, bool>(12)? {
        None
    } else if !launch.is_some_and(Launch::dispatch_enabled) {
        Some("自动执行未开启")
    } else if r.get::<_, bool>(14)? && !launch.is_some_and(Launch::board_enabled) {
        Some("请在设置中修复主 Worker 配置")
    } else if r.get::<_, bool>(14)?
        && r.get::<_, Option<String>>(13)?
            .is_some_and(|key| launch.is_none_or(|l| l.config_key != key))
    {
        Some("配置已变，请检查原设置")
    } else {
        None
    };
    Ok((
        Card {
            location,
            moved_at: r.get(1)?,
            trash_origin: r.get(2)?,
            running,
            unknown,
            can_reconcile,
            can_cancel,
            first_start: state == "queued"
                && r.get::<_, bool>(14)?
                && r.get::<_, Option<String>>(13)?.is_none(),
            blocked,
            resume_blocked,
        },
        r.get(3)?,
    ))
}

impl Store {
    pub fn move_card(&mut self, ticket: &str, change: Move) -> Result<Moved> {
        if change.revision < 1
            || !matches!(
                change.action.as_str(),
                "archive" | "trash" | "cancel" | "restore"
            )
        {
            return Err(Failure::Invalid);
        }
        let tx = self.db.transaction()?;
        let prior: Option<(String, String, i64, String)> = tx
            .query_row(
                "SELECT ticket_id,action,revision,destination FROM card_moves WHERE event_id=?1",
                [&change.event_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        if let Some((id, action, revision, location)) = prior {
            if id != ticket || action != change.action || revision != change.revision {
                return Err(Failure::Conflict);
            }
            return Ok(Moved {
                location,
                revision: revision + 1,
            });
        }
        let (card, revision) = card(&tx, ticket, None)?;
        if revision != change.revision {
            return Err(Failure::Conflict);
        }
        let destination = match (card.location.as_str(), change.action.as_str()) {
            ("board", "archive") if card.blocked.is_none() => "archived",
            ("board" | "archived", "trash") if card.blocked.is_none() => "trash",
            ("board", "cancel") if card.can_cancel => "trash",
            ("archived", "restore") => "board",
            ("trash", "restore") => card.trash_origin.as_deref().ok_or(Failure::Conflict)?,
            _ => return Err(Failure::Conflict),
        };
        let time = reminders::now_ms();
        tx.execute("INSERT INTO card_moves(event_id,ticket_id,action,revision,previous,destination,moved_at)
            VALUES(?1,?2,?3,?4,?5,?6,?7)",params![change.event_id,ticket,change.action,revision,card.location,destination,time])?;
        let seq = tx.last_insert_rowid();
        // No process has ever been reserved on a cancellable card.
        if change.action == "cancel" {
            tx.execute("UPDATE tickets SET state='stopped',paused=0,execution='排队已取消',waiting=NULL WHERE id=?1",[ticket])?;
        }
        if tx.execute(
            "UPDATE tickets SET visibility=?2,moved_at=?3,move_seq=?4,
            trash_origin=CASE WHEN ?2='trash' THEN visibility ELSE NULL END,
            revision=revision+1 WHERE id=?1 AND revision=?5",
            params![ticket, destination, time, seq, revision],
        )? != 1
        {
            return Err(Failure::Conflict);
        }
        tx.commit()?;
        Ok(Moved {
            location: destination.to_owned(),
            revision: revision + 1,
        })
    }
}
