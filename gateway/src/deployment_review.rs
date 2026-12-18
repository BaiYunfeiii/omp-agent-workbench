use rusqlite::{Connection, OptionalExtension, params, types::Type};
use serde::Serialize;

use crate::store::{Failure, Result};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewView {
    pub deadline_ms: i64,
    pub reviewed_at_ms: Option<i64>,
    pub state: ReviewState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewState {
    Pending,
    StillWaiting,
    Satisfied,
    Retired,
}

/// Set the point in the same transaction that first arms the deployment wait.
pub fn arm(db: &Connection, ticket: &str, deadline_ms: i64) -> Result<()> {
    if deadline_ms < 0 {
        return Err(Failure::Invalid);
    }
    let inserted = db.execute(
        "INSERT INTO deployment_reviews(verification_id,deadline_ms)
         SELECT v.id,?2 FROM ticket_verifications v
         JOIN deployment_waits w ON w.verification_id=v.id JOIN tickets t ON t.id=v.ticket_id
         WHERE t.id=?1 AND t.state IN ('working','waiting_deployment') AND (t.scope='implement' OR EXISTS(SELECT 1 FROM board_targets b WHERE b.ticket_id=t.id AND b.verification_required=1)) AND v.retired=0
           AND v.assessment IS NULL AND v.verifier_run IS NULL AND w.receipt_id IS NULL
           AND v.basis=v.current_basis
           AND json_extract(v.basis,'$.decisionRevision')=t.decision_revision
         ON CONFLICT(verification_id) DO NOTHING",
        params![ticket, deadline_ms],
    )?;
    if inserted != 1 {
        return Err(Failure::Conflict);
    }
    Ok(())
}

/// Recheck only authoritative local evidence. A review point never releases
/// the deployment gate, creates a question, or starts a process.
pub fn due(db: &Connection, now_ms: i64) -> rusqlite::Result<usize> {
    db.execute(
        "UPDATE deployment_reviews SET reviewed_at_ms=?1,state=(
           SELECT CASE
                WHEN t.state='stopped' OR v.retired OR (t.scope<>'implement' AND NOT EXISTS(SELECT 1 FROM board_targets b WHERE b.ticket_id=t.id AND b.verification_required=1))
                  OR v.basis<>v.current_basis
                  OR json_extract(v.basis,'$.decisionRevision') IS NOT t.decision_revision
                    THEN 'retired'
                WHEN w.receipt_id IS NOT NULL THEN 'satisfied'
                WHEN t.state='waiting_deployment' AND v.assessment IS NULL AND v.verifier_run IS NULL
                    THEN 'still_waiting'
                ELSE 'retired' END
           FROM deployment_waits w JOIN ticket_verifications v ON v.id=w.verification_id
           JOIN tickets t ON t.id=v.ticket_id
           WHERE w.verification_id=deployment_reviews.verification_id
         ) WHERE reviewed_at_ms IS NULL AND deadline_ms<=?1",
        [now_ms],
    )
}

/// Only the current verification attempt's review is shown on the ticket.
pub fn view(db: &Connection, ticket: &str) -> rusqlite::Result<Option<ReviewView>> {
    db.query_row(
        "SELECT deadline_ms,reviewed_at_ms,state FROM deployment_reviews
         WHERE verification_id=(SELECT max(id) FROM ticket_verifications WHERE ticket_id=?1)",
        [ticket],
        |row| {
            let state: Option<String> = row.get(2)?;
            let state = match state.as_deref() {
                None => ReviewState::Pending,
                Some("still_waiting") => ReviewState::StillWaiting,
                Some("satisfied") => ReviewState::Satisfied,
                Some("retired") => ReviewState::Retired,
                _ => {
                    return Err(rusqlite::Error::InvalidColumnType(
                        2,
                        "state".into(),
                        Type::Text,
                    ));
                }
            };
            Ok(ReviewView {
                deadline_ms: row.get(0)?,
                reviewed_at_ms: row.get(1)?,
                state,
            })
        },
    )
    .optional()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        deployment_events::{self, DeploymentEvent, DeploymentKind, DeploymentState},
        store::id,
        verification::VerificationBasis,
        verification_store,
    };
    use std::{fs, path::PathBuf};

    struct TestDatabase(PathBuf);

    impl Drop for TestDatabase {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    fn basis() -> VerificationBasis {
        VerificationBasis {
            integration: "wallet-feature".into(),
            environment: "fixture-test".into(),
            deployment: "service-1".into(),
            assets: "ui-1".into(),
            suite: "ac06".into(),
            decision_revision: 0,
        }
    }

    fn wait(db: &Connection, ticket: &str, deadline_ms: i64) {
        let run = format!("run-{ticket}");
        db.execute(
            "INSERT INTO tickets(id,title,text,tags,state,scope) VALUES(?1,?1,?1,'[]','working','implement')",
            [ticket],
        ).unwrap();
        db.execute(
            "INSERT INTO runs(token,ticket_id,role,state) VALUES(?1,?2,'worker','done')",
            params![run, ticket],
        )
        .unwrap();
        verification_store::prepare(db, ticket, &run, &basis()).unwrap();
        deployment_events::arm(db, ticket).unwrap();
        arm(db, ticket, deadline_ms).unwrap();
        db.execute(
            "UPDATE tickets SET state='waiting_deployment' WHERE id=?1",
            [ticket],
        )
        .unwrap();
    }

    fn current(db: &Connection, ticket: &str) -> ReviewView {
        view(db, ticket).unwrap().unwrap()
    }

    fn card(db: &Connection, ticket: &str) -> (String, i64) {
        db.query_row(
            "SELECT state,revision FROM tickets WHERE id=?1",
            [ticket],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
    }

    fn event(
        db: &mut Connection,
        event_id: &str,
        ticket: &str,
        deployment: &str,
    ) -> DeploymentState {
        let tx = db.transaction().unwrap();
        let state = deployment_events::accept(
            &tx,
            &DeploymentEvent {
                event_id: event_id.into(),
                kind: DeploymentKind::Deployment,
                ticket_id: ticket.into(),
                integration: "wallet-feature".into(),
                environment: "fixture-test".into(),
                deployment: deployment.into(),
            },
        )
        .unwrap()
        .0
        .state;
        tx.commit().unwrap();
        state
    }

    #[test]
    fn independent_deadlines_survive_restart_and_recheck_each_wait_once() {
        let database =
            TestDatabase(std::env::temp_dir().join(format!("omp-review-{}.sqlite", id())));
        let mut db = Connection::open(&database.0).unwrap();
        crate::migrations::apply_embedded(&mut db).unwrap();
        wait(&db, "earlier", 100);
        wait(&db, "later", 200);
        assert!(matches!(arm(&db, "earlier", 150), Err(Failure::Conflict)));
        assert_eq!(due(&db, 99).unwrap(), 0);
        assert_eq!(due(&db, 100).unwrap(), 1);
        assert_eq!(current(&db, "earlier").state, ReviewState::StillWaiting);
        assert_eq!(current(&db, "later").state, ReviewState::Pending);
        assert_eq!(card(&db, "earlier"), ("waiting_deployment".into(), 1));
        drop(db);

        let mut db = Connection::open(&database.0).unwrap();
        crate::migrations::apply_embedded(&mut db).unwrap();
        assert_eq!(due(&db, 150).unwrap(), 0);
        assert_eq!(due(&db, 250).unwrap(), 1);
        assert_eq!(current(&db, "earlier").reviewed_at_ms, Some(100));
        assert_eq!(current(&db, "later").reviewed_at_ms, Some(250));
        assert_eq!(due(&db, 300).unwrap(), 0);
        let issues: i64 = db
            .query_row("SELECT count(*) FROM questions", [], |row| row.get(0))
            .unwrap();
        assert_eq!(issues, 0);
    }

    #[test]
    fn stop_changed_basis_and_existing_evidence_do_not_reactivate_work() {
        let mut db = Connection::open_in_memory().unwrap();
        crate::migrations::apply_embedded(&mut db).unwrap();
        for ticket in [
            "stopped-ticket",
            "changed-basis",
            "observed",
            "old-evidence",
        ] {
            wait(&db, ticket, 100);
        }
        db.execute(
            "UPDATE tickets SET state='stopped' WHERE id='stopped-ticket'",
            [],
        )
        .unwrap();
        assert!(verification_store::invalidate_decisions(&db, "changed-basis", 1).unwrap());
        db.execute(
            "UPDATE tickets SET decision_revision=1 WHERE id='changed-basis'",
            [],
        )
        .unwrap();
        assert_eq!(
            event(&mut db, "exact", "observed", "service-1"),
            DeploymentState::VerificationReady
        );
        assert_eq!(
            event(&mut db, "old", "old-evidence", "service-0"),
            DeploymentState::Observed
        );
        assert_eq!(due(&db, 150).unwrap(), 4);
        assert_eq!(current(&db, "stopped-ticket").state, ReviewState::Retired);
        assert_eq!(current(&db, "changed-basis").state, ReviewState::Retired);
        assert_eq!(current(&db, "observed").state, ReviewState::Satisfied);
        assert_eq!(
            current(&db, "old-evidence").state,
            ReviewState::StillWaiting
        );
        assert_eq!(card(&db, "observed"), ("verification_ready".into(), 2));
        assert_eq!(card(&db, "old-evidence"), ("waiting_deployment".into(), 1));
        assert_eq!(due(&db, 250).unwrap(), 0);
    }
}
