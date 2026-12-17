use rusqlite::{Connection, OptionalExtension, params, types::Type};
use serde::{Serialize, de::DeserializeOwned};

use crate::{
    store::{Failure, Result},
    verification::{
        Assessment, StaleReason, Verdict, VerificationBasis, VerificationReport, assess,
    },
};

const MAX_VERSION_LENGTH: usize = 512;
const MAX_CASE_COUNT: usize = 256;
const MAX_CASE_ID_LENGTH: usize = 128;
const MAX_CASE_DETAIL_LENGTH: usize = 4096;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerificationView {
    pub basis: VerificationBasis,
    pub assigned: bool,
    pub assessment: Option<Assessment>,
    pub failed_cases: Vec<DefectSummary>,
}

#[derive(PartialEq, Eq, Serialize)]
pub struct DefectSummary {
    pub id: String,
    pub details: Option<String>,
}

// Called within the transaction that records the implementer's handoff.
pub fn prepare(
    conn: &Connection,
    ticket: &str,
    implementation_run: &str,
    basis: &VerificationBasis,
) -> Result<()> {
    if [
        &basis.integration,
        &basis.environment,
        &basis.deployment,
        &basis.assets,
        &basis.suite,
    ]
    .iter()
    .any(|value| !bounded(value, MAX_VERSION_LENGTH) || value.trim().is_empty())
    {
        return Err(Failure::Invalid);
    }
    require_run(conn, ticket, implementation_run, "worker")?;
    let blocked: bool = conn.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM ticket_verifications WHERE ticket_id=?1 AND retired=0 AND
            (assessment IS NULL OR (integration=?2 AND
                json_extract(assessment, '$.status')='actionableFailure'))
        )",
        params![ticket, basis.integration],
        |row| row.get(0),
    )?;
    if blocked {
        return Err(Failure::Conflict);
    }
    conn.execute(
        "INSERT INTO ticket_verifications(ticket_id,basis,current_basis,integration,implementation_run)
         VALUES(?1,?2,?2,?3,?4)",
        params![ticket, encode(basis)?, basis.integration, implementation_run],
    )?;
    Ok(())
}

pub fn same_queued_handoff(
    conn: &Connection,
    ticket: &str,
    implementation_run: &str,
    basis: &VerificationBasis,
) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM ticket_verifications WHERE ticket_id=?1
            AND implementation_run=?2 AND basis=?3 AND current_basis=?3
            AND assessment IS NULL AND verifier_run IS NULL)",
        params![ticket, implementation_run, encode(basis)?],
        |row| row.get(0),
    )?)
}

// Called in the same transaction as reserving the verifier's managed run.
pub fn assign(conn: &Connection, ticket: &str, verifier_run: &str) -> Result<VerificationBasis> {
    require_run(conn, ticket, verifier_run, "verifier")?;
    let encoded: String = conn
        .query_row(
            "UPDATE ticket_verifications SET verifier_run=?2 WHERE ticket_id=?1
             AND assessment IS NULL AND verifier_run IS NULL
             AND implementation_run<>?2 AND basis=current_basis RETURNING basis",
            params![ticket, verifier_run],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(Failure::Conflict)?;
    decode(&encoded)
}

pub fn complete(
    conn: &Connection,
    ticket: &str,
    verifier_run: &str,
    report: &VerificationReport,
) -> Result<Assessment> {
    require_run(conn, ticket, verifier_run, "verifier")?;
    if report.cases.len() > MAX_CASE_COUNT
        || report.cases.iter().any(|case| {
            !bounded(&case.id, MAX_CASE_ID_LENGTH)
                || case
                    .details
                    .as_ref()
                    .is_some_and(|details| !bounded(details, MAX_CASE_DETAIL_LENGTH))
        })
        || report
            .before
            .iter()
            .chain(report.after.iter())
            .chain(report.cases.iter().map(|case| &case.target))
            .any(|target| {
                [
                    &target.integration,
                    &target.environment,
                    &target.deployment,
                    &target.assets,
                    &target.suite,
                ]
                .iter()
                .any(|value| !bounded(value, MAX_VERSION_LENGTH))
            })
    {
        return Err(Failure::Invalid);
    }
    let (id, basis, current_basis, implementation_run): (i64, String, String, String) = conn
        .query_row(
            "SELECT id,basis,current_basis,implementation_run FROM ticket_verifications
             WHERE ticket_id=?1 AND verifier_run=?2 AND assessment IS NULL",
            params![ticket, verifier_run],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?
        .ok_or(Failure::Conflict)?;
    let result = assess(
        &decode(&basis)?,
        &decode(&current_basis)?,
        &implementation_run,
        verifier_run,
        verifier_run,
        report,
    );
    let updated = conn.execute(
        "UPDATE ticket_verifications SET assessment=?2,report=?3 WHERE id=?1 AND assessment IS NULL",
        params![id, encode(&result)?, encode(report)?],
    )?;
    if updated != 1 {
        return Err(Failure::Conflict);
    }
    Ok(result)
}

pub fn repeated_failure(conn: &Connection, ticket: &str) -> Result<bool> {
    let latest: Option<(i64, String, String)> = conn
        .query_row(
            "SELECT id,basis,report FROM ticket_verifications
             WHERE ticket_id=?1 AND id=(SELECT max(id) FROM ticket_verifications WHERE ticket_id=?1)
             AND json_extract(assessment, '$.status')='actionableFailure'",
            [ticket],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((id, basis, report)) = latest else {
        return Ok(false);
    };
    let basis: VerificationBasis = decode(&basis)?;
    let decision_revision = i64::try_from(basis.decision_revision).map_err(|_| Failure::Invalid)?;
    let current = defects(&report)?;
    let mut prior = conn.prepare(
        "SELECT report FROM ticket_verifications
         WHERE ticket_id=?1 AND id<?2 AND json_extract(assessment, '$.status')='actionableFailure'
           AND json_extract(basis, '$.suite')=?3 AND json_extract(basis, '$.decisionRevision')=?4
           AND json_extract(basis, '$.environment')=?5
         ORDER BY id DESC",
    )?;
    let mut reports = prior.query(params![
        ticket,
        id,
        basis.suite,
        decision_revision,
        basis.environment
    ])?;
    while let Some(row) = reports.next()? {
        if defects(&row.get::<_, String>(0)?)? == current {
            return Ok(true);
        }
    }
    Ok(false)
}

// A precisely recorded owner decision changes the verification basis.
// An unassigned plan can retire immediately. An assigned run records its
// eventual report as stale, preserving both what it tested and the new basis.
pub fn invalidate_decisions(conn: &Connection, ticket: &str, new_revision: u64) -> Result<bool> {
    let latest: Option<(i64, String, bool)> = conn
        .query_row(
            "SELECT id,current_basis,(assessment IS NULL AND verifier_run IS NULL)
             FROM ticket_verifications WHERE ticket_id=?1 ORDER BY id DESC LIMIT 1",
            [ticket],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((id, encoded, queued)) = latest else {
        return Ok(false);
    };
    let mut basis: VerificationBasis = decode(&encoded)?;
    if new_revision == basis.decision_revision {
        return Ok(false);
    }
    if new_revision < basis.decision_revision {
        return Err(Failure::Conflict);
    }
    basis.decision_revision = new_revision;
    let retired = queued
        .then(|| encode(&Assessment::Stale(StaleReason::BasisChanged)))
        .transpose()?;
    conn.execute(
        "UPDATE ticket_verifications SET current_basis=?2,assessment=COALESCE(?3,assessment)
         WHERE id=?1",
        params![id, encode(&basis)?, retired],
    )?;
    Ok(queued)
}

pub fn view(conn: &Connection, ticket: &str) -> Result<Option<VerificationView>> {
    type Row = (String, String, bool, Option<String>, Option<String>);
    let latest: Option<Row> = conn
        .query_row(
            "SELECT basis,current_basis,verifier_run IS NOT NULL,assessment,report
             FROM ticket_verifications WHERE ticket_id=?1 AND retired=0 ORDER BY id DESC LIMIT 1",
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
        .optional()?;
    let Some((encoded, current, assigned, assessment, report)) = latest else {
        return Ok(None);
    };
    let basis: VerificationBasis = decode(&encoded)?;
    let assessment = if basis != decode::<VerificationBasis>(&current)? {
        Some(Assessment::Stale(StaleReason::BasisChanged))
    } else {
        assessment.as_deref().map(decode).transpose()?
    };
    let failed_cases = if assessment == Some(Assessment::ActionableFailure) {
        defects(report.as_deref().ok_or(Failure::Missing)?)?
    } else {
        Vec::new()
    };
    Ok(Some(VerificationView {
        basis,
        assigned,
        assessment,
        failed_cases,
    }))
}

fn defects(encoded: &str) -> Result<Vec<DefectSummary>> {
    let report: VerificationReport = decode(encoded)?;
    let mut defects: Vec<_> = report
        .cases
        .into_iter()
        .filter(|case| case.verdict == Verdict::Defect)
        .map(|case| DefectSummary {
            id: case.id,
            details: case.details,
        })
        .collect();
    defects.sort_unstable_by(|left, right| left.id.cmp(&right.id));
    Ok(defects)
}

fn require_run(conn: &Connection, ticket: &str, run: &str, role: &str) -> Result<()> {
    let valid: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM runs WHERE ticket_id=?1 AND token=?2 AND role=?3)",
        params![ticket, run, role],
        |row| row.get(0),
    )?;
    if valid {
        Ok(())
    } else {
        Err(Failure::Forbidden)
    }
}

fn bounded(value: &str, limit: usize) -> bool {
    value.len() <= limit && !value.contains('\0')
}

fn encode(value: &impl Serialize) -> Result<String> {
    serde_json::to_string(value).map_err(|_| Failure::Invalid)
}

fn decode<T: DeserializeOwned>(value: &str) -> Result<T> {
    serde_json::from_str(value).map_err(|error| {
        Failure::Database(rusqlite::Error::FromSqlConversionFailure(
            0,
            Type::Text,
            Box::new(error),
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verification::{CaseObservation, Observation};

    fn fixture() -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "PRAGMA foreign_keys = ON;
                 CREATE TABLE tickets(id TEXT PRIMARY KEY);
                 CREATE TABLE runs(token TEXT PRIMARY KEY, ticket_id TEXT, role TEXT);
                 INSERT INTO tickets VALUES ('wallet'), ('other');
                 INSERT INTO runs VALUES
                    ('writer','wallet','worker'), ('qa','wallet','verifier'),
                    ('repair','wallet','worker'), ('recheck','wallet','verifier'),
                    ('foreign-qa','other','verifier');",
            )
            .unwrap();
        connection
            .execute_batch(include_str!(
                "../migrations/V5__independent_verification.sql"
            ))
            .unwrap();
        connection
            .execute_batch(
                "ALTER TABLE ticket_verifications ADD COLUMN retired INTEGER NOT NULL DEFAULT 0;",
            )
            .unwrap();
        connection
    }

    fn basis(integration: &str) -> VerificationBasis {
        VerificationBasis {
            integration: integration.into(),
            environment: "fixture".into(),
            deployment: "wallet-deployment".into(),
            assets: "wallet-assets".into(),
            suite: "wallet-ac06".into(),
            decision_revision: 1,
        }
    }

    fn report(basis: &VerificationBasis, verdict: Verdict) -> VerificationReport {
        let observation = Observation {
            integration: basis.integration.clone(),
            environment: basis.environment.clone(),
            deployment: basis.deployment.clone(),
            assets: basis.assets.clone(),
            suite: basis.suite.clone(),
        };
        VerificationReport {
            before: Some(observation.clone()),
            after: Some(observation.clone()),
            cases: vec![CaseObservation {
                id: "AC-06".into(),
                target: observation,
                verdict,
                details: Some("wallet balance stayed 400 after credit".into()),
            }],
        }
    }

    #[test]
    fn repair_requires_a_new_integration_and_a_separate_verifier() {
        let conn = fixture();
        let broken = basis("broken");
        prepare(&conn, "wallet", "writer", &broken).unwrap();
        assert!(matches!(
            assign(&conn, "wallet", "writer"),
            Err(Failure::Forbidden)
        ));
        assert!(matches!(
            assign(&conn, "wallet", "foreign-qa"),
            Err(Failure::Forbidden)
        ));
        assert_eq!(assign(&conn, "wallet", "qa").unwrap(), broken);
        let failure = report(&broken, Verdict::Defect);
        assert_eq!(
            complete(&conn, "wallet", "qa", &failure).unwrap(),
            Assessment::ActionableFailure
        );
        assert!(matches!(
            complete(&conn, "wallet", "qa", &failure),
            Err(Failure::Conflict)
        ));
        assert_eq!(
            view(&conn, "wallet").unwrap().unwrap().failed_cases[0].id,
            "AC-06"
        );
        assert!(matches!(
            prepare(&conn, "wallet", "repair", &broken),
            Err(Failure::Conflict)
        ));
        let fixed = basis("fixed");
        prepare(&conn, "wallet", "repair", &fixed).unwrap();
        assign(&conn, "wallet", "recheck").unwrap();
        assert_eq!(
            complete(&conn, "wallet", "recheck", &report(&fixed, Verdict::Pass)).unwrap(),
            Assessment::Verified
        );
    }

    #[test]
    fn changing_an_owner_decision_retires_queued_work_and_stales_an_inflight_report() {
        let conn = fixture();
        let mut basis = basis("wallet-feature");
        prepare(&conn, "wallet", "writer", &basis).unwrap();
        assert!(invalidate_decisions(&conn, "wallet", 2).unwrap());
        assert!(matches!(
            assign(&conn, "wallet", "qa"),
            Err(Failure::Conflict)
        ));
        basis.decision_revision = 2;
        prepare(&conn, "wallet", "repair", &basis).unwrap();
        assign(&conn, "wallet", "qa").unwrap();
        assert!(!invalidate_decisions(&conn, "wallet", 3).unwrap());
        assert_eq!(
            complete(&conn, "wallet", "qa", &report(&basis, Verdict::Pass)).unwrap(),
            Assessment::Stale(StaleReason::BasisChanged)
        );
    }

    #[test]
    fn a_new_integration_with_identical_defect_evidence_is_still_a_repeated_failure() {
        let conn = fixture();
        let first = basis("before-repair");
        prepare(&conn, "wallet", "writer", &first).unwrap();
        assign(&conn, "wallet", "qa").unwrap();
        complete(&conn, "wallet", "qa", &report(&first, Verdict::Defect)).unwrap();
        assert!(!repeated_failure(&conn, "wallet").unwrap());

        let second = basis("after-repair");
        prepare(&conn, "wallet", "repair", &second).unwrap();
        assign(&conn, "wallet", "recheck").unwrap();
        complete(
            &conn,
            "wallet",
            "recheck",
            &report(&second, Verdict::Defect),
        )
        .unwrap();
        assert!(repeated_failure(&conn, "wallet").unwrap());
    }
}
