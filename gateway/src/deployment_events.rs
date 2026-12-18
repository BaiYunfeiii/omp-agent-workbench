use rusqlite::{Connection, OptionalExtension, Transaction, params, types::Type};
use serde::{Deserialize, Serialize};

use crate::store::{Failure, Result, id};

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeploymentEvent {
    pub event_id: String,
    pub kind: DeploymentKind,
    pub ticket_id: String,
    pub integration: String,
    pub environment: String,
    pub deployment: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DeploymentKind {
    Deployment,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeploymentReceipt {
    pub receipt_id: String,
    pub event_id: String,
    pub ticket_id: String,
    pub state: DeploymentState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeploymentState {
    Observed,
    VerificationReady,
}

impl DeploymentState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Observed => "observed",
            Self::VerificationReady => "verification_ready",
        }
    }

    fn from_database(value: &str) -> rusqlite::Result<Self> {
        match value {
            "observed" => Ok(Self::Observed),
            "verification_ready" => Ok(Self::VerificationReady),
            _ => Err(rusqlite::Error::InvalidColumnType(
                3,
                "state".to_owned(),
                Type::Text,
            )),
        }
    }
}

// Add the wait to the new verification attempt in the same handoff transaction.
pub fn arm(conn: &Connection, ticket: &str) -> Result<()> {
    let inserted = conn.execute(
        "INSERT INTO deployment_waits(verification_id)
         SELECT id FROM ticket_verifications WHERE ticket_id=?1 AND assessment IS NULL
         AND verifier_run IS NULL AND basis=current_basis",
        [ticket],
    )?;
    if inserted != 1 {
        return Err(Failure::Conflict);
    }
    Ok(())
}

// An already-satisfied wait still identifies what the original handoff elected.
pub fn is_armed(conn: &Connection, ticket: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM deployment_waits d JOIN ticket_verifications v
         ON v.id=d.verification_id WHERE v.ticket_id=?1 AND v.assessment IS NULL
         AND v.verifier_run IS NULL AND v.basis=v.current_basis)",
        [ticket],
        |row| row.get(0),
    )?)
}

// A listener cannot reuse an event ID from the context endpoint as a new request.
pub fn event_id_is_used(conn: &Connection, event_id: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM deployment_receipts WHERE event_id=?1)",
        [event_id],
        |row| row.get(0),
    )?)
}

pub fn accept(tx: &Transaction<'_>, event: &DeploymentEvent) -> Result<(DeploymentReceipt, bool)> {
    if [&event.integration, &event.environment, &event.deployment]
        .iter()
        .any(|value| value.len() > 512 || value.trim().is_empty() || value.contains('\0'))
    {
        return Err(Failure::Invalid);
    }
    let body = serde_json::to_string(event).map_err(|_| Failure::Invalid)?;
    let previous = tx
        .query_row(
            "SELECT id,event_id,ticket_id,state,body FROM deployment_receipts WHERE event_id=?1",
            [&event.event_id],
            |row| Ok((receipt_row(row)?, row.get::<_, String>(4)?)),
        )
        .optional()?;
    if let Some((saved, saved_body)) = previous {
        return if saved_body == body {
            Ok((saved, true))
        } else {
            Err(Failure::Conflict)
        };
    }
    let request_id_used: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM receipts WHERE actor='listener' AND event_id=?1)",
        [&event.event_id],
        |row| row.get(0),
    )?;
    if request_id_used {
        return Err(Failure::Conflict);
    }
    let known_ticket: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM tickets WHERE id=?1)",
        [&event.ticket_id],
        |row| row.get(0),
    )?;
    if !known_ticket {
        return Err(Failure::Missing);
    }
    let matching_wait: Option<i64> = tx
        .query_row(
            "SELECT d.verification_id FROM deployment_waits d JOIN ticket_verifications v
             ON v.id=d.verification_id JOIN tickets t ON t.id=v.ticket_id
             WHERE t.id=?1 AND t.state='waiting_deployment' AND (t.scope='implement' OR EXISTS(SELECT 1 FROM board_targets b WHERE b.ticket_id=t.id AND b.verification_required=1)) AND v.retired=0
             AND d.receipt_id IS NULL AND v.assessment IS NULL AND v.verifier_run IS NULL
             AND v.basis=v.current_basis AND json_extract(v.basis, '$.decisionRevision')=t.decision_revision
             AND v.integration=?2 AND json_extract(v.basis, '$.environment')=?3
             AND json_extract(v.basis, '$.deployment')=?4",
            params![event.ticket_id, event.integration, event.environment, event.deployment],
            |row| row.get(0),
        )
        .optional()?;
    let receipt = DeploymentReceipt {
        receipt_id: id(),
        event_id: event.event_id.clone(),
        ticket_id: event.ticket_id.clone(),
        state: if matching_wait.is_some() {
            DeploymentState::VerificationReady
        } else {
            DeploymentState::Observed
        },
    };
    tx.execute(
        "INSERT INTO deployment_receipts(event_id,id,ticket_id,body,state) VALUES(?1,?2,?3,?4,?5)",
        params![
            receipt.event_id,
            receipt.receipt_id,
            receipt.ticket_id,
            body,
            receipt.state.as_str()
        ],
    )?;
    if let Some(wait) = matching_wait {
        tx.execute(
            "UPDATE deployment_waits SET receipt_id=?2 WHERE verification_id=?1",
            params![wait, receipt.receipt_id],
        )?;
        // Readiness records the observed deployment. Only the owner can release pause.
        tx.execute(
            "UPDATE tickets SET state='verification_ready', waiting='部署版本已核对，等待独立验证',
             revision=revision+1 WHERE id=?1",
            [&receipt.ticket_id],
        )?;
    }
    Ok((receipt, false))
}

pub fn receipt(conn: &Connection, receipt_id: &str) -> Result<DeploymentReceipt> {
    conn.query_row(
        "SELECT id,event_id,ticket_id,state FROM deployment_receipts WHERE id=?1",
        [receipt_id],
        receipt_row,
    )
    .optional()?
    .ok_or(Failure::Missing)
}

fn receipt_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<DeploymentReceipt> {
    Ok(DeploymentReceipt {
        receipt_id: row.get(0)?,
        event_id: row.get(1)?,
        ticket_id: row.get(2)?,
        state: DeploymentState::from_database(&row.get::<_, String>(3)?)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{verification::VerificationBasis, verification_store};

    fn fixture() -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "PRAGMA foreign_keys=ON;
                 CREATE TABLE tickets(
                   id TEXT PRIMARY KEY,state TEXT,scope TEXT,paused INTEGER,
                   waiting TEXT,revision INTEGER,decision_revision INTEGER
                 );
                 CREATE TABLE runs(token TEXT PRIMARY KEY,ticket_id TEXT,role TEXT);
                 CREATE TABLE receipts(actor TEXT,event_id TEXT,PRIMARY KEY(actor,event_id));
                 INSERT INTO tickets VALUES
                    ('wallet','waiting_deployment','implement',0,NULL,1,0),
                    ('other','waiting_deployment','implement',1,NULL,1,0);
                 INSERT INTO runs VALUES ('worker-wallet','wallet','worker'),('worker-other','other','worker');",
            )
            .unwrap();
        connection
            .execute_batch(include_str!(
                "../migrations/V5__independent_verification.sql"
            ))
            .unwrap();
        connection
            .execute_batch(
                "ALTER TABLE ticket_verifications ADD COLUMN retired INTEGER NOT NULL DEFAULT 0; CREATE TABLE board_targets(ticket_id TEXT,verification_required INTEGER);",
            )
            .unwrap();
        connection
            .execute_batch(include_str!("../migrations/V9__deployment_context.sql"))
            .unwrap();
        let basis = VerificationBasis {
            integration: "feature-1".into(),
            environment: "fixture-test".into(),
            deployment: "service-1".into(),
            assets: "ui-1".into(),
            suite: "ac06".into(),
            decision_revision: 0,
        };
        for (ticket, run) in [("wallet", "worker-wallet"), ("other", "worker-other")] {
            verification_store::prepare(&connection, ticket, run, &basis).unwrap();
            arm(&connection, ticket).unwrap();
        }
        connection
    }

    fn event(id: &str, ticket: &str, deployment: &str) -> DeploymentEvent {
        DeploymentEvent {
            event_id: id.into(),
            kind: DeploymentKind::Deployment,
            ticket_id: ticket.into(),
            integration: "feature-1".into(),
            environment: "fixture-test".into(),
            deployment: deployment.into(),
        }
    }

    fn receive(
        conn: &mut Connection,
        event: &DeploymentEvent,
    ) -> Result<(DeploymentReceipt, bool)> {
        let tx = conn.transaction()?;
        let accepted = accept(&tx, event)?;
        tx.commit()?;
        Ok(accepted)
    }

    fn ticket(conn: &Connection, ticket: &str) -> (String, bool, i64) {
        conn.query_row(
            "SELECT state,paused,revision FROM tickets WHERE id=?1",
            [ticket],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap()
    }

    #[test]
    fn only_exact_observations_unlock_their_wait_and_pause_is_preserved() {
        let mut conn = fixture();
        let old = event("old", "wallet", "service-0");
        assert_eq!(
            receive(&mut conn, &old).unwrap().0.state,
            DeploymentState::Observed
        );
        for (id, field) in [
            ("wrong-environment", "environment"),
            ("wrong-integration", "integration"),
        ] {
            let mut wrong = event(id, "wallet", "service-1");
            if field == "environment" {
                wrong.environment = "wrong".into();
            } else {
                wrong.integration = "wrong".into();
            }
            assert_eq!(
                receive(&mut conn, &wrong).unwrap().0.state,
                DeploymentState::Observed
            );
        }
        assert_eq!(
            ticket(&conn, "wallet"),
            ("waiting_deployment".into(), false, 1)
        );
        let exact = event("exact", "other", "service-1");
        let (first, replay) = receive(&mut conn, &exact).unwrap();
        assert!(!replay);
        assert_eq!(first.state, DeploymentState::VerificationReady);
        assert_eq!(receipt(&conn, &first.receipt_id).unwrap(), first);
        assert_eq!(
            ticket(&conn, "other"),
            ("verification_ready".into(), true, 2)
        );
        assert_eq!(
            ticket(&conn, "wallet"),
            ("waiting_deployment".into(), false, 1)
        );
        assert_eq!(receive(&mut conn, &exact).unwrap(), (first, true));
        assert_eq!(
            ticket(&conn, "other"),
            ("verification_ready".into(), true, 2)
        );
        assert!(event_id_is_used(&conn, "exact").unwrap());
        assert!(is_armed(&conn, "other").unwrap());
        assert!(matches!(
            receive(&mut conn, &event("exact", "wallet", "service-1")),
            Err(Failure::Conflict)
        ));
    }

    #[test]
    fn old_decisions_stops_and_request_id_collisions_cannot_unlock() {
        let mut conn = fixture();
        conn.execute("UPDATE tickets SET state='stopped' WHERE id='wallet'", [])
            .unwrap();
        assert!(verification_store::invalidate_decisions(&conn, "other", 1).unwrap());
        conn.execute(
            "UPDATE tickets SET decision_revision=1 WHERE id='other'",
            [],
        )
        .unwrap();
        for name in ["wallet", "other"] {
            assert_eq!(
                receive(&mut conn, &event(name, name, "service-1"))
                    .unwrap()
                    .0
                    .state,
                DeploymentState::Observed
            );
        }
        assert_eq!(ticket(&conn, "wallet"), ("stopped".into(), false, 1));
        assert_eq!(
            ticket(&conn, "other"),
            ("waiting_deployment".into(), true, 1)
        );
        conn.execute(
            "INSERT INTO receipts VALUES('listener','inbox-used'),('owner','owner-only')",
            [],
        )
        .unwrap();
        assert!(matches!(
            receive(&mut conn, &event("inbox-used", "wallet", "service-1")),
            Err(Failure::Conflict)
        ));
        assert_eq!(
            receive(&mut conn, &event("owner-only", "wallet", "service-1"))
                .unwrap()
                .0
                .state,
            DeploymentState::Observed
        );
        assert!(matches!(
            receive(&mut conn, &event("unknown", "missing-ticket", "service-1")),
            Err(Failure::Missing)
        ));
        assert!(!event_id_is_used(&conn, "unknown").unwrap());
    }

    #[test]
    fn replay_of_an_observation_does_not_become_a_new_signal_after_the_wait_is_armed() {
        let mut conn = fixture();
        conn.execute("UPDATE tickets SET state='working' WHERE id='wallet'", [])
            .unwrap();
        let early = event("early", "wallet", "service-1");
        let observed = receive(&mut conn, &early).unwrap().0;
        assert_eq!(observed.state, DeploymentState::Observed);
        conn.execute(
            "UPDATE tickets SET state='waiting_deployment' WHERE id='wallet'",
            [],
        )
        .unwrap();
        assert_eq!(receive(&mut conn, &early).unwrap(), (observed, true));
        assert_eq!(
            ticket(&conn, "wallet"),
            ("waiting_deployment".into(), false, 1)
        );
        let fresh = event("fresh", "wallet", "service-1");
        assert_eq!(
            receive(&mut conn, &fresh).unwrap().0.state,
            DeploymentState::VerificationReady
        );
    }
}
