use rusqlite::{Connection, OptionalExtension, params};
use std::time::{SystemTime, UNIX_EPOCH};

const COALESCE_MS: i64 = 750;

pub struct Batch {
    ticket: String,
    session: String,
    items: Vec<Item>,
}

struct Item {
    id: String,
    version: i64,
    kind: String,
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

pub fn enroll(db: &Connection, question: &str, version: i64, now: i64) -> rusqlite::Result<()> {
    // A transferred question already brought to the owner's attention stays on the
    // board. The new origin gets a notification only if no version was attempted.
    db.execute(
        "INSERT INTO question_notifications(question_id,version,due_ms)
         SELECT ?1,?2,?3 WHERE NOT EXISTS(
             SELECT 1 FROM question_notifications WHERE question_id=?1 AND status NOT IN ('queued','retired'))
         ON CONFLICT(question_id,version) DO NOTHING",
        params![question, version, now + COALESCE_MS],
    )?;
    Ok(())
}

const CURRENT: &str = "q.pending=1 AND q.version=n.version AND t.visibility='board' AND t.finished_at IS NULL AND t.queue_mode<>'waiting' AND t.state NOT IN ('delivered','stopped')";

pub fn has_due(db: &Connection, now: i64) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM question_notifications WHERE status='queued' AND due_ms<=?1)",
        [now],
        |row| row.get(0),
    )
}

pub fn claim(db: &Connection, now: i64, session_cutoff: i64) -> rusqlite::Result<Option<Batch>> {
    db.execute(
        &format!("UPDATE question_notifications AS n SET status='retired' WHERE n.status='queued' AND NOT EXISTS(
            SELECT 1 FROM questions q JOIN tickets t ON t.id=q.ticket_id
            WHERE q.id=n.question_id AND {CURRENT})"), [],
    )?;
    // Cover newly registered items while the same live session already has an
    // unsettled alert. The board continues to show each distinct question.
    db.execute(
        "UPDATE question_notifications AS n SET status='covered' WHERE n.status='queued' AND EXISTS(
            SELECT 1 FROM questions q JOIN questions previous
                ON previous.ticket_id=q.ticket_id AND previous.session_id=q.session_id
            JOIN question_notifications sent ON sent.question_id=previous.id AND sent.version=previous.version
            WHERE q.id=n.question_id AND previous.pending=1 AND sent.status IN ('attempted','submitted')
        )", [],
    )?;
    let ready = format!(
        "FROM question_notifications n JOIN questions q ON q.id=n.question_id
         JOIN tickets t ON t.id=q.ticket_id JOIN sessions s ON s.ticket_id=q.ticket_id AND s.id=q.session_id
         WHERE n.status='queued' AND n.due_ms<=?1 AND s.seen>=?2 AND {CURRENT}",
    );
    let first: Option<(String, String)> = db
        .query_row(
            &format!("SELECT q.ticket_id,q.session_id {ready} ORDER BY n.due_ms,n.rowid LIMIT 1"),
            params![now, session_cutoff],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((ticket, session)) = first else {
        return Ok(None);
    };
    let items = {
        let mut query = db.prepare(&format!(
            "SELECT q.id,q.version,q.kind {ready} AND q.ticket_id=?3 AND q.session_id=?4"
        ))?;
        query
            .query_map(params![now, session_cutoff, ticket, session], |row| {
                Ok(Item {
                    id: row.get(0)?,
                    version: row.get(1)?,
                    kind: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for item in &items {
        db.execute(
            "UPDATE question_notifications SET status='attempted' WHERE question_id=?1 AND version=?2 AND status='queued'",
            params![item.id,item.version],
        )?;
    }
    Ok(Some(Batch {
        ticket,
        session,
        items,
    }))
}

pub fn content(
    db: &Connection,
    batch: &Batch,
    session_cutoff: i64,
) -> rusqlite::Result<Option<(&'static str, String)>> {
    let mut statement = db.prepare(&format!(
        "SELECT EXISTS(SELECT 1 FROM question_notifications n JOIN questions q ON q.id=n.question_id
         JOIN tickets t ON t.id=q.ticket_id JOIN sessions s ON s.ticket_id=q.ticket_id AND s.id=q.session_id
         WHERE n.question_id=?1 AND n.version=?2 AND q.ticket_id=?3 AND q.session_id=?4 AND {CURRENT} AND s.seen>=?5)"
    ))?;
    let mut live = 0;
    let mut approval = false;
    let mut coordination = false;
    for item in &batch.items {
        let current: bool = statement.query_row(
            params![
                item.id,
                item.version,
                batch.ticket,
                batch.session,
                session_cutoff
            ],
            |row| row.get(0),
        )?;
        if current {
            live += 1;
            approval |= item.kind == "approval";
            coordination |= item.kind == "coordination";
        }
    }
    let title = if approval {
        "OMP 工作台 · 有原生审批"
    } else if coordination {
        "OMP 工作台 · 需要协调"
    } else {
        "OMP 工作台 · 需要回复"
    };
    Ok((live > 0).then(|| {
        (
            title,
            format!("有 {live} 项需要你处理。打开工作台查看会话。"),
        )
    }))
}

pub enum Offer {
    Submitted,
    Unavailable,
    Obsolete,
}

pub fn finish(db: &Connection, batch: &Batch, offer: Offer) -> rusqlite::Result<()> {
    let status = match offer {
        Offer::Submitted => "submitted",
        Offer::Unavailable => "unavailable",
        Offer::Obsolete => "retired",
    };
    for item in &batch.items {
        db.execute("UPDATE question_notifications SET status=?3 WHERE question_id=?1 AND version=?2 AND status='attempted'",
            params![item.id,item.version,status])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Connection {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::apply_embedded(&mut conn).unwrap();
        conn.execute_batch(
            "INSERT INTO tickets(id,title,text,tags,state,paused) VALUES ('t','wallet','scoped','[]','working',1);
             INSERT INTO sessions(ticket_id,id,cwd,instance,seen) VALUES ('t','a','one','a',100),('t','b','one','b',0);
             INSERT INTO questions(id,ticket_id,origin,session_id,summary,kind,field_count) VALUES
                ('q1','t','a','a','one form','ask',5),('q2','t','a','a','restricted','approval',NULL),
                ('q3','t','b','b','coord','coordination',NULL);",
        ).unwrap();
        conn
    }

    #[test]
    fn only_active_sessions_are_batched_and_attempted_only_once() {
        let conn = sample();
        for question in ["q1", "q2", "q3"] {
            enroll(&conn, question, 1, 1000).unwrap();
        }
        assert!(claim(&conn, 1100, 80).unwrap().is_none());
        let batch = claim(&conn, 2000, 80).unwrap().unwrap();
        assert_eq!(batch.items.len(), 2);
        let (title, body) = content(&conn, &batch, 80).unwrap().unwrap();
        assert_eq!(title, "OMP 工作台 · 有原生审批");
        assert!(!body.contains("restricted"));
        assert!(claim(&conn, 2001, 80).unwrap().is_none());
        finish(&conn, &batch, Offer::Submitted).unwrap();
        conn.execute("UPDATE sessions SET seen=100 WHERE id='b'", [])
            .unwrap();
        let ready = claim(&conn, 2100, 80).unwrap().unwrap();
        assert_eq!(
            content(&conn, &ready, 80).unwrap().unwrap().0,
            "OMP 工作台 · 需要协调"
        );
        finish(&conn, &ready, Offer::Unavailable).unwrap();
        assert!(claim(&conn, 2300, 80).unwrap().is_none());
    }

    #[test]
    fn reassign_resolve_and_stop_keep_old_notifications_out_of_shell() {
        let conn = sample();
        enroll(&conn, "q1", 1, 1000).unwrap();
        conn.execute(
            "UPDATE questions SET version=2,session_id='b' WHERE id='q1'",
            [],
        )
        .unwrap();
        enroll(&conn, "q1", 2, 1100).unwrap();
        assert!(claim(&conn, 2000, 80).unwrap().is_none());
        conn.execute("UPDATE sessions SET seen=100 WHERE id='b'", [])
            .unwrap();
        let batch = claim(&conn, 2100, 80).unwrap().unwrap();
        assert_eq!(batch.items[0].version, 2);
        conn.execute("UPDATE questions SET pending=0,version=3 WHERE id='q1'", [])
            .unwrap();
        assert!(content(&conn, &batch, 80).unwrap().is_none());
        finish(&conn, &batch, Offer::Obsolete).unwrap();
        enroll(&conn, "q2", 1, 2000).unwrap();
        conn.execute("UPDATE tickets SET state='stopped' WHERE id='t'", [])
            .unwrap();
        assert!(claim(&conn, 9999, 80).unwrap().is_none());
    }
}
