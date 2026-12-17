use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;

use crate::store::{Failure, Result, id};

#[derive(Clone, Copy)]
pub struct ProfileSelection<'a> {
    pub id: &'a str,
    pub pin: &'a str,
}

pub struct ChildRequest<'a> {
    pub request_id: &'a str,
    pub objective: &'a str,
    pub expected_decision_revision: u64,
    /// Already resolved by trusted owner/parent authorization. None inherits the ticket.
    pub profile: Option<ProfileSelection<'a>>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChildView {
    pub id: String,
    pub request_id: String,
    pub objective: String,
    pub scope: String,
    pub decision_revision: u64,
    pub project_id: Option<String>,
    pub state: String,
    pub result: Option<String>,
}

pub struct ChildCandidate {
    pub cursor: i64,
    pub id: String,
    pub ticket_id: String,
    pub objective: String,
    pub scope: String,
    pub decision_revision: u64,
    pub profile_id: Option<String>,
    pub profile_pin: Option<String>,
}

pub fn enqueue(
    db: &Connection,
    ticket: &str,
    request: &ChildRequest<'_>,
) -> Result<(ChildView, bool)> {
    if request.request_id.is_empty()
        || request.request_id.len() > 256
        || !request
            .request_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.:".contains(&byte))
        || !acceptable(request.objective, 30_000)
    {
        return Err(Failure::Invalid);
    }
    let (scope, basis, state, inherited_id, inherited_pin): (
        String,
        u64,
        String,
        Option<String>,
        Option<String>,
    ) = db
        .query_row(
            "SELECT CASE WHEN EXISTS(SELECT 1 FROM board_targets WHERE ticket_id=?1) THEN 'research' ELSE COALESCE(worker_scope,scope) END,decision_revision,state,profile_id,profile_pin
             FROM tickets WHERE id=?1",
            [ticket],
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
        .ok_or(Failure::Missing)?;
    let (profile_id, profile_pin) = match request.profile {
        Some(profile) => (Some(profile.id), Some(profile.pin)),
        None => (inherited_id.as_deref(), inherited_pin.as_deref()),
    };
    let existing = db
        .query_row(
            "SELECT id,request_id,objective,scope,decision_revision,profile_id,state,result
             FROM ticket_children WHERE ticket_id=?1 AND request_id=?2",
            params![ticket, request.request_id],
            read_view,
        )
        .optional()?;
    if let Some(child) = existing {
        return if child.objective == request.objective && child.project_id.as_deref() == profile_id
        {
            Ok((child, true))
        } else {
            Err(Failure::Conflict)
        };
    }
    if !matches!(scope.as_str(), "research" | "implement")
        || matches!(state.as_str(), "stopped" | "delivered")
        || basis != request.expected_decision_revision
    {
        return Err(Failure::Conflict);
    }

    let child = ChildView {
        id: id(),
        request_id: request.request_id.to_owned(),
        objective: request.objective.to_owned(),
        scope,
        decision_revision: basis,
        project_id: profile_id.map(str::to_owned),
        state: "queued".into(),
        result: None,
    };
    db.execute(
        "INSERT INTO ticket_children(id,ticket_id,request_id,objective,scope,decision_revision,profile_id,profile_pin)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        params![
            child.id, ticket, child.request_id, child.objective, child.scope, basis, profile_id, profile_pin,
        ],
    )?;
    Ok((child, false))
}

/// Bounded FIFO page. Keep scanning past locally blocked resource claims.
pub fn candidates(
    db: &Connection,
    after: i64,
    limit: u32,
) -> rusqlite::Result<Vec<ChildCandidate>> {
    let mut query = db.prepare(
        "SELECT c.rowid,c.id,c.ticket_id,c.objective,c.scope,c.decision_revision,c.profile_id,c.profile_pin
         FROM ticket_children c JOIN tickets t ON t.id=c.ticket_id
         WHERE c.rowid>?1 AND c.state='queued' AND t.paused=0 AND t.finished_at IS NULL AND t.queue_mode IN ('normal','auto')
           AND (t.queue_mode='normal' OR NOT EXISTS(SELECT 1 FROM runs WHERE ticket_id=t.id AND state<>'done'))
           AND t.state NOT IN ('stopped','delivered') AND t.decision_revision=c.decision_revision
           AND (c.scope='research' OR COALESCE(t.worker_scope,t.scope)='implement')
         ORDER BY c.rowid LIMIT ?2",
    )?;
    query
        .query_map(params![after, limit], |row| {
            Ok(ChildCandidate {
                cursor: row.get(0)?,
                id: row.get(1)?,
                ticket_id: row.get(2)?,
                objective: row.get(3)?,
                scope: row.get(4)?,
                decision_revision: row.get(5)?,
                profile_id: row.get(6)?,
                profile_pin: row.get(7)?,
            })
        })?
        .collect()
}

/// The scheduler calls this in the same transaction as inserting the run and reserving effects.
pub fn reserve(db: &Connection, child: &str, run: &str) -> Result<()> {
    let changed = db.execute(
        "UPDATE ticket_children SET state='running',run_token=?2 WHERE id=?1 AND state='queued'
         AND EXISTS(SELECT 1 FROM tickets t WHERE t.id=ticket_children.ticket_id
             AND t.paused=0 AND t.finished_at IS NULL AND t.queue_mode IN ('normal','auto') AND t.state NOT IN ('stopped','delivered')
             AND t.decision_revision=ticket_children.decision_revision
             AND (ticket_children.scope='research' OR COALESCE(t.worker_scope,t.scope)='implement'))
         AND EXISTS(SELECT 1 FROM runs r WHERE r.token=?2 AND r.ticket_id=ticket_children.ticket_id
             AND r.role='child' AND r.state='active')",
        params![child, run],
    )?;
    if changed == 0 {
        return Err(Failure::Conflict);
    }
    Ok(())
}

pub fn report(db: &Connection, ticket: &str, child: &str, run: &str, summary: &str) -> Result<()> {
    if !acceptable(summary, 8192) {
        return Err(Failure::Invalid);
    }
    let (state, existing): (String, Option<String>) = db
        .query_row(
            "SELECT c.state,c.result FROM ticket_children c JOIN tickets t ON t.id=c.ticket_id
             JOIN runs r ON r.token=c.run_token AND r.ticket_id=c.ticket_id
             WHERE c.id=?1 AND c.ticket_id=?2 AND c.run_token=?3
             AND r.role='child' AND r.state='active' AND t.state NOT IN ('stopped','delivered')
             AND t.decision_revision=c.decision_revision
             AND (c.scope='research' OR COALESCE(t.worker_scope,t.scope)='implement')",
            params![child, ticket, run],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or(Failure::Conflict)?;
    match state.as_str() {
        "running" => {
            db.execute(
                "UPDATE ticket_children SET state='reported',result=?3 WHERE id=?1 AND run_token=?2",
                params![child, run, summary],
            )?;
            Ok(())
        }
        "reported" if existing.as_deref() == Some(summary) => Ok(()),
        _ => Err(Failure::Conflict),
    }
}

/// Record only the child's outcome. Process exit cannot alter the parent ticket or release effects.
pub enum ChildExit {
    Clean,
    Unclean,
    Unconfirmed,
}

pub fn finish(db: &Connection, run: &str, exit: ChildExit) -> Result<()> {
    let exit_confirmed = !matches!(exit, ChildExit::Unconfirmed);
    let clean_exit = matches!(exit, ChildExit::Clean);
    let changed = db.execute(
        "UPDATE ticket_children SET state=CASE
               WHEN NOT ?2 THEN 'unknown'
               WHEN EXISTS(SELECT 1 FROM tickets t WHERE t.id=ticket_children.ticket_id
                           AND t.state='stopped') THEN 'stopped'
               WHEN NOT ?3 THEN 'unknown'
               WHEN state='reported' AND EXISTS(SELECT 1 FROM tickets t WHERE t.id=ticket_children.ticket_id
                           AND t.decision_revision=ticket_children.decision_revision
                           AND (ticket_children.scope='research'
                                OR COALESCE(t.worker_scope,t.scope)='implement')) THEN 'completed'
               ELSE 'unknown' END
         WHERE run_token=?1 AND state IN ('running','reported')
           AND EXISTS(SELECT 1 FROM runs r WHERE r.token=?1 AND r.ticket_id=ticket_children.ticket_id
               AND r.role='child' AND r.state=CASE WHEN ?2 THEN 'done' ELSE 'unknown' END)",
        params![run, exit_confirmed, clean_exit],
    )?;
    if changed == 0 {
        return Err(Failure::Conflict);
    }
    Ok(())
}

pub fn stop_queued(db: &Connection, ticket: &str) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE ticket_children SET state='stopped' WHERE ticket_id=?1 AND state='queued'
         AND EXISTS(SELECT 1 FROM tickets WHERE id=?1 AND state='stopped')",
        [ticket],
    )?;
    Ok(())
}

pub fn retire_stale_queued(db: &Connection, ticket: &str) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE ticket_children SET state='stopped' WHERE ticket_id=?1 AND state='queued'
         AND EXISTS(SELECT 1 FROM tickets t WHERE t.id=?1
             AND (t.decision_revision<>ticket_children.decision_revision
                  OR (ticket_children.scope='implement' AND COALESCE(t.worker_scope,t.scope)<>'implement')))",
        [ticket],
    )?;
    Ok(())
}

pub fn mark_interrupted(db: &Connection) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE ticket_children SET state='unknown' WHERE state IN ('running','reported')
         AND run_token IN (SELECT token FROM runs WHERE role='child' AND state='unknown')",
        [],
    )?;
    Ok(())
}

pub fn has_unsettled_children(db: &Connection, ticket: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM ticket_children WHERE ticket_id=?1
         AND state IN ('queued','running','reported','unknown'))",
        [ticket],
        |row| row.get(0),
    )
}

pub fn view(db: &Connection, ticket: &str) -> rusqlite::Result<Vec<ChildView>> {
    let mut query = db.prepare(
        "SELECT id,request_id,objective,scope,decision_revision,profile_id,state,result
         FROM ticket_children WHERE ticket_id=?1 ORDER BY rowid",
    )?;
    query.query_map([ticket], read_view)?.collect()
}

fn read_view(row: &Row<'_>) -> rusqlite::Result<ChildView> {
    Ok(ChildView {
        id: row.get(0)?,
        request_id: row.get(1)?,
        objective: row.get(2)?,
        scope: row.get(3)?,
        decision_revision: row.get(4)?,
        project_id: row.get(5)?,
        state: row.get(6)?,
        result: row.get(7)?,
    })
}

fn acceptable(value: &str, length: usize) -> bool {
    value.len() <= length && !value.trim().is_empty() && !value.contains('\0')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn database() -> Connection {
        let mut db = Connection::open_in_memory().unwrap();
        db.pragma_update(None, "foreign_keys", true).unwrap();
        crate::migrations::apply_embedded(&mut db).unwrap();
        db.execute_batch(
            "INSERT INTO tickets(id,title,text,tags,state,scope,worker_scope,profile_id,profile_pin) VALUES
             ('ticket','A','A','[]','working','implement','research','wallet','pin-one'),
             ('other','B','B','[]','working','implement','implement',NULL,NULL);
             INSERT INTO runs(token,ticket_id,role,state) VALUES
             ('child-run','ticket','child','active'), ('other-run','other','child','active'),
             ('main-run','ticket','worker','active');",
        )
        .unwrap();
        db
    }

    fn request<'a>(request_id: &'a str) -> ChildRequest<'a> {
        ChildRequest {
            request_id,
            objective: "Check the two wallet balances",
            expected_decision_revision: 0,
            profile: None,
        }
    }

    #[test]
    fn enqueue_inherits_narrower_scope_and_rejects_changed_replay() {
        let db = database();
        let (child, duplicate) = enqueue(&db, "ticket", &request("start")).unwrap();
        assert!(!duplicate);
        assert_eq!(child.scope, "research");
        assert_eq!(child.project_id.as_deref(), Some("wallet"));
        assert_eq!(
            candidates(&db, 0, 1).unwrap()[0].profile_pin.as_deref(),
            Some("pin-one")
        );
        let (replay, duplicate) = enqueue(&db, "ticket", &request("start")).unwrap();
        assert!(duplicate);
        assert_eq!(replay, child);
        let mut repinned = request("start");
        repinned.profile = Some(ProfileSelection {
            id: "wallet",
            pin: "different-active-pin",
        });
        assert!(enqueue(&db, "ticket", &repinned).unwrap().1);
        assert_eq!(
            candidates(&db, 0, 1).unwrap()[0].profile_pin.as_deref(),
            Some("pin-one")
        );
        let mut changed = request("start");
        changed.objective = "Unrelated work";
        assert!(matches!(
            enqueue(&db, "ticket", &changed),
            Err(Failure::Conflict)
        ));
        changed = request("start");
        changed.profile = Some(ProfileSelection {
            id: "new-project",
            pin: "pin-two",
        });
        assert!(matches!(
            enqueue(&db, "ticket", &changed),
            Err(Failure::Conflict)
        ));
    }

    #[test]
    fn child_result_cannot_finish_parent_or_count_as_exit() {
        let db = database();
        let (child, _) = enqueue(&db, "ticket", &request("start")).unwrap();
        assert!(matches!(
            reserve(&db, &child.id, "other-run"),
            Err(Failure::Conflict)
        ));
        assert!(matches!(
            reserve(&db, &child.id, "main-run"),
            Err(Failure::Conflict)
        ));
        reserve(&db, &child.id, "child-run").unwrap();
        assert!(matches!(
            report(&db, "ticket", &child.id, "main-run", "forged"),
            Err(Failure::Conflict)
        ));
        report(&db, "ticket", &child.id, "child-run", "Original result").unwrap();
        report(&db, "ticket", &child.id, "child-run", "Original result").unwrap();
        assert!(matches!(
            report(&db, "ticket", &child.id, "child-run", "changed"),
            Err(Failure::Conflict)
        ));
        assert_eq!(view(&db, "ticket").unwrap()[0].state, "reported");
        assert!(has_unsettled_children(&db, "ticket").unwrap());
        assert!(matches!(
            finish(&db, "child-run", ChildExit::Clean),
            Err(Failure::Conflict)
        ));
        db.execute("UPDATE runs SET state='done' WHERE token='child-run'", [])
            .unwrap();
        finish(&db, "child-run", ChildExit::Clean).unwrap();
        let child = &view(&db, "ticket").unwrap()[0];
        assert_eq!(child.state, "completed");
        assert_eq!(child.result.as_deref(), Some("Original result"));
        assert!(!has_unsettled_children(&db, "ticket").unwrap());
        let parent: String = db
            .query_row("SELECT state FROM tickets WHERE id='ticket'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(parent, "working");
        assert!(!serde_json::to_string(child).unwrap().contains("child-run"));
    }

    #[test]
    fn pause_stop_and_restart_do_not_replay_or_accept_late_results() {
        let db = database();
        let (child, _) = enqueue(&db, "ticket", &request("start")).unwrap();
        db.execute("UPDATE tickets SET paused=1 WHERE id='ticket'", [])
            .unwrap();
        assert!(candidates(&db, 0, 1).unwrap().is_empty());
        assert!(reserve(&db, &child.id, "child-run").is_err());
        db.execute("UPDATE tickets SET paused=0 WHERE id='ticket'", [])
            .unwrap();
        let queue = candidates(&db, 0, 1).unwrap();
        assert_eq!(queue[0].ticket_id, "ticket");
        assert_eq!(queue[0].decision_revision, 0);
        assert_eq!(queue[0].objective, child.objective);
        assert_eq!(queue[0].scope, child.scope);
        assert_eq!(queue[0].profile_id, child.project_id);
        assert!(candidates(&db, queue[0].cursor, 1).unwrap().is_empty());
        reserve(&db, &child.id, "child-run").unwrap();
        report(&db, "ticket", &child.id, "child-run", "Tentative result").unwrap();
        enqueue(&db, "ticket", &request("another")).unwrap();
        db.execute("UPDATE tickets SET state='stopped' WHERE id='ticket'", [])
            .unwrap();
        stop_queued(&db, "ticket").unwrap();
        assert_eq!(view(&db, "ticket").unwrap()[1].state, "stopped");
        assert!(report(&db, "ticket", &child.id, "child-run", "Tentative result").is_err());
        db.execute(
            "UPDATE runs SET state='unknown' WHERE token='child-run'",
            [],
        )
        .unwrap();
        mark_interrupted(&db).unwrap();
        assert_eq!(view(&db, "ticket").unwrap()[0].state, "unknown");
        assert_eq!(
            view(&db, "ticket").unwrap()[0].result.as_deref(),
            Some("Tentative result")
        );
        assert!(candidates(&db, 0, 10).unwrap().is_empty());
        assert!(has_unsettled_children(&db, "ticket").unwrap());
    }

    #[test]
    fn changed_decision_retires_queued_child_and_invalidates_report_before_exit() {
        let db = database();
        let (child, _) = enqueue(&db, "ticket", &request("start")).unwrap();
        enqueue(&db, "ticket", &request("waiting")).unwrap();
        reserve(&db, &child.id, "child-run").unwrap();
        report(&db, "ticket", &child.id, "child-run", "Old basis").unwrap();
        db.execute(
            "UPDATE tickets SET decision_revision=1 WHERE id='ticket'",
            [],
        )
        .unwrap();
        retire_stale_queued(&db, "ticket").unwrap();
        assert!(candidates(&db, 0, 3).unwrap().is_empty());
        assert!(report(&db, "ticket", &child.id, "child-run", "Old basis").is_err());
        db.execute("UPDATE runs SET state='done' WHERE token='child-run'", [])
            .unwrap();
        finish(&db, "child-run", ChildExit::Clean).unwrap();
        assert_eq!(view(&db, "ticket").unwrap()[0].state, "unknown");
        assert_eq!(view(&db, "ticket").unwrap()[1].state, "stopped");
        assert!(enqueue(&db, "ticket", &request("stale")).is_err());
    }

    #[test]
    fn narrowed_parent_scope_prevents_pending_implementation() {
        let db = database();
        let (child, _) = enqueue(&db, "other", &request("implement")).unwrap();
        assert_eq!(child.scope, "implement");
        db.execute(
            "UPDATE tickets SET worker_scope='research' WHERE id='other'",
            [],
        )
        .unwrap();
        assert!(candidates(&db, 0, 2).unwrap().is_empty());
        assert!(reserve(&db, &child.id, "other-run").is_err());
        retire_stale_queued(&db, "other").unwrap();
        assert_eq!(view(&db, "other").unwrap()[0].state, "stopped");
    }

    #[test]
    fn reported_child_with_unclean_exit_preserves_the_report_for_review() {
        let db = database();
        let (child, _) = enqueue(&db, "ticket", &request("start")).unwrap();
        reserve(&db, &child.id, "child-run").unwrap();
        report(&db, "ticket", &child.id, "child-run", "Unconfirmed result").unwrap();
        db.execute("UPDATE runs SET state='done' WHERE token='child-run'", [])
            .unwrap();
        finish(&db, "child-run", ChildExit::Unclean).unwrap();
        let child = &view(&db, "ticket").unwrap()[0];
        assert_eq!(child.state, "unknown");
        assert_eq!(child.result.as_deref(), Some("Unconfirmed result"));
        assert!(has_unsettled_children(&db, "ticket").unwrap());
    }
}
