use std::{fs, io, path::Path};

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

/// Keys selected through trusted operator configuration, independent of ticket text and labels.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Resource {
    namespace: &'static str,
    key: String,
}

impl Resource {
    pub fn worktree(path: &Path) -> io::Result<Self> {
        if !path.is_absolute() {
            return Err(invalid_key("worktree path must be absolute"));
        }
        // The OS resolves symlinks and returns its normalized path. Do not
        // case-fold it: some Windows directories are case-sensitive.
        let path = fs::canonicalize(path)?;
        if !fs::metadata(&path)?.is_dir() {
            return Err(invalid_key("worktree path must name a directory"));
        }
        let key = path
            .to_str()
            .ok_or_else(|| invalid_key("worktree path must be UTF-8"))?;
        Ok(Self {
            namespace: "worktree",
            key: key.to_owned(),
        })
    }

    pub fn integration(name: &str) -> io::Result<Self> {
        Self::named("integration", name)
    }

    pub fn environment(name: &str) -> io::Result<Self> {
        Self::named("environment", name)
    }

    fn named(namespace: &'static str, name: &str) -> io::Result<Self> {
        if name.is_empty() || name.trim() != name || name.chars().any(char::is_control) {
            return Err(invalid_key(
                "resource name must be a nonempty, exact operator name",
            ));
        }
        Ok(Self {
            namespace,
            key: name.to_owned(),
        })
    }
}

fn invalid_key(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn encode(resources: &[Resource]) -> String {
    serde_json::to_string(resources).expect("resource keys serialize")
}

#[cfg(test)]
pub fn blocked(connection: &Connection, resources: &[Resource]) -> rusqlite::Result<bool> {
    Ok(wait_reason(connection, resources, &[])?.is_some())
}

pub fn wait_reason(
    connection: &Connection,
    resources: &[Resource],
    transferable: &[String],
) -> rusqlite::Result<Option<&'static str>> {
    Ok(
        conflict(connection, resources, transferable)?.map(|(kind, _, _)| match kind.as_str() {
            "integration" => "等待集成环境空闲",
            "environment" => "等待测试环境空闲",
            _ => "等待工作目录空闲",
        }),
    )
}

fn conflict(
    db: &Connection,
    resources: &[Resource],
    transferable: &[String],
) -> rusqlite::Result<Option<(String, String, bool)>> {
    if resources.is_empty() {
        return Ok(None);
    }
    db.query_row(
        "SELECT held.namespace, coalesce(r.ticket_id,''), held.state='uncertain'
             FROM json_each(?1) requested JOIN run_effect_claims held
             ON held.namespace=json_extract(requested.value,'$.namespace')
             AND held.resource_key=json_extract(requested.value,'$.key')
             LEFT JOIN runs r ON r.token=held.run_token
             WHERE held.state='uncertain' OR held.run_token NOT IN (SELECT value FROM json_each(?2))
             ORDER BY held.state='uncertain' DESC LIMIT 1",
        params![
            encode(resources),
            serde_json::to_string(transferable).expect("owners serialize")
        ],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
    .optional()
}

pub fn open_conflict(
    db: &Connection,
    resources: &[Resource],
    transferable: &[String],
) -> rusqlite::Result<Option<crate::diagnostics::open::Issue>> {
    use crate::diagnostics::open::Issue;
    Ok(
        conflict(db, resources, transferable)?.map(|(kind, owner, uncertain)| {
            let (code, reason) = match kind.as_str() {
                "worktree" => ("worktree_busy", "工作目录正被占用"),
                "integration" => ("integration_busy", "集成环境正被占用"),
                _ => ("environment_busy", "测试环境正被占用"),
            };
            let next = if uncertain {
                "占用状态待核对。请在对应工单点「检查占用」。"
            } else {
                "请等占用这项资源的任务结束后再试。"
            };
            let label = uuid::Uuid::parse_str(&owner)
                .map(|id| id.to_string())
                .unwrap_or_else(|_| "unknown".into());
            Issue::new(code, "检查资源占用", reason, next).fact(format!(
                "ownerTicket={}  claim={}",
                label,
                if uncertain { "uncertain" } else { "held" }
            ))
        }),
    )
}

pub fn transferable(db: &Connection, ticket: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.prepare(
        "SELECT r.token FROM runs r JOIN tickets t ON t.id=r.ticket_id
         WHERE r.ticket_id=?1 AND r.state='done' AND (
             (t.state IN ('waiting_children','ready') AND t.yielding_run=r.token)
             OR EXISTS(SELECT 1 FROM session_parks p WHERE p.run=r.token AND p.ticket_id=t.id AND p.status='queued' AND t.state='ready')
             OR EXISTS(SELECT 1 FROM ticket_children c WHERE c.run_token=r.token AND c.state='completed'
                 AND c.decision_revision=t.decision_revision))",
    )?;
    statement.query_map([ticket], |row| row.get(0))?.collect()
}

pub fn transfer_yielded(
    db: &Connection,
    old_runs: &[String],
    next_run: &str,
    resources: &[Resource],
) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE run_effect_claims SET run_token=?2 WHERE run_token IN (SELECT value FROM json_each(?1)) AND state='held'
         AND EXISTS(SELECT 1 FROM runs a JOIN runs b ON a.ticket_id=b.ticket_id
           WHERE a.token=run_effect_claims.run_token AND a.state='done' AND b.token=?2 AND b.state='active')
         AND EXISTS(SELECT 1 FROM json_each(?3) requested
           WHERE json_extract(value,'$.namespace')=run_effect_claims.namespace
           AND json_extract(value,'$.key')=run_effect_claims.resource_key)",
        params![serde_json::to_string(old_runs).expect("owners serialize"), next_run, encode(resources)],
    )?;
    Ok(())
}

/// Reserve all requested resources for an active run, or reserve none.
/// The caller reserves execution capacity and these claims in one transaction.
/// A live claim can be acquired again by its same run without changing ownership.
pub fn try_claim(
    connection: &Connection,
    run: &str,
    resources: &[Resource],
) -> rusqlite::Result<bool> {
    if resources.is_empty() {
        return connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM runs WHERE token=?1 AND state='active')",
            [run],
            |row| row.get(0),
        );
    }
    let changed = connection.execute(
        "WITH requested(namespace,resource_key) AS (
             SELECT DISTINCT json_extract(value,'$.namespace'),json_extract(value,'$.key')
             FROM json_each(?2)
         )
         INSERT INTO run_effect_claims(namespace,resource_key,run_token)
         SELECT namespace,resource_key,?1 FROM requested
         WHERE EXISTS(SELECT 1 FROM runs WHERE token=?1 AND state='active')
           AND NOT EXISTS (
               SELECT 1 FROM requested item JOIN run_effect_claims held
               USING(namespace,resource_key)
               WHERE held.run_token<>?1 OR held.state='uncertain'
           )
         ON CONFLICT(namespace,resource_key) DO UPDATE SET run_token=excluded.run_token
         WHERE run_effect_claims.run_token=excluded.run_token AND run_effect_claims.state='held'",
        params![run, encode(resources)],
    )?;
    Ok(changed != 0)
}

/// Mark effects for an incomplete run while retaining its resource claims.
pub fn mark_uncertain(connection: &Connection, run: &str) -> rusqlite::Result<()> {
    connection.execute(
        "UPDATE run_effect_claims SET state='uncertain' WHERE run_token=?1 AND state='held'",
        [run],
    )?;
    Ok(())
}

/// Call after the startup active-to-unknown transition and before process reconciliation.
pub fn mark_interrupted(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute(
        "UPDATE run_effect_claims SET state='uncertain' WHERE state='held'
         AND run_token IN (SELECT token FROM runs WHERE state='unknown')",
        [],
    )?;
    Ok(())
}

/// Before v0.1.16 a saved or yielded board session kept its worktree
/// reservation. A resumed agent no longer requests that key, so it would
/// never transfer. Keep interrupted runs and named environments intact.
pub fn retire_board_worktrees(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "DELETE FROM run_effect_claims
         WHERE namespace='worktree' AND state='held' AND run_token IN (
             SELECT r.token FROM runs r JOIN worker_info w ON w.run=r.token
             JOIN tickets t ON t.id=r.ticket_id
             WHERE r.role='worker' AND r.state='done' AND w.source='boardWorker'
               AND ((t.yielding_run=r.token AND t.state IN ('waiting_children','ready'))
                 OR EXISTS(SELECT 1 FROM session_parks p WHERE p.run=r.token AND p.ticket_id=t.id
                           AND p.status IN ('saved','queued') AND p.digest IS NOT NULL))
         );
         UPDATE tickets SET waiting=NULL,revision=revision+1
         WHERE waiting='等待工作树或测试环境可用'
           AND state IN ('queued','ready','verification_ready');",
    )
}

/// Call only with evidence that the listed effects have been reconciled.
/// Process exit by itself does not constitute such evidence.
pub fn release_confirmed(
    connection: &Connection,
    run: &str,
    resources: &[Resource],
) -> rusqlite::Result<usize> {
    connection.execute(
        "DELETE FROM run_effect_claims WHERE run_token=?1
         AND EXISTS(SELECT 1 FROM runs WHERE token=?1 AND state='done')
         AND EXISTS(
             SELECT 1 FROM json_each(?2) requested
             WHERE run_effect_claims.namespace=json_extract(requested.value,'$.namespace')
               AND run_effect_claims.resource_key=json_extract(requested.value,'$.key')
         )",
        params![run, encode(resources)],
    )
}

/// Release the implementation's claims after the independent verifier observed its exact version.
pub fn release_verified_work(
    connection: &Connection,
    ticket: &str,
    verifier_run: &str,
) -> rusqlite::Result<usize> {
    connection.execute(
        "DELETE FROM run_effect_claims WHERE run_token IN (
            SELECT v.implementation_run FROM ticket_verifications v
            JOIN runs w ON w.token=v.implementation_run AND w.state='done'
            WHERE v.ticket_id=?1 AND v.verifier_run=?2
            UNION
            SELECT c.run_token FROM ticket_children c
            JOIN tickets t ON t.id=c.ticket_id AND c.decision_revision=t.decision_revision
            JOIN runs w ON w.token=c.run_token AND w.state='done'
            WHERE c.ticket_id=?1 AND c.state='completed')",
        params![ticket, verifier_run],
    )
}

pub fn mark_unverified_work(
    connection: &Connection,
    ticket: &str,
    verifier_run: &str,
) -> rusqlite::Result<()> {
    connection.execute(
        "UPDATE run_effect_claims SET state='uncertain' WHERE run_token IN (
            SELECT implementation_run FROM ticket_verifications WHERE ticket_id=?1 AND verifier_run=?2
            UNION SELECT run_token FROM ticket_children WHERE ticket_id=?1 AND state='completed')",
        params![ticket, verifier_run],
    )?;
    Ok(())
}

#[derive(Serialize)]
pub struct ClaimView {
    namespace: String,
    key: String,
    uncertain: bool,
}

pub fn view(connection: &Connection, ticket: &str) -> rusqlite::Result<Vec<ClaimView>> {
    let mut query = connection.prepare(
        "SELECT c.namespace,c.resource_key,c.state='uncertain' FROM run_effect_claims c
         JOIN runs r ON r.token=c.run_token WHERE r.ticket_id=?1 ORDER BY c.namespace,c.resource_key",
    )?;
    query
        .query_map([ticket], |row| {
            Ok(ClaimView {
                namespace: row.get(0)?,
                key: row.get(1)?,
                uncertain: row.get(2)?,
            })
        })?
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn database() -> Connection {
        let mut db = Connection::open_in_memory().unwrap();
        db.pragma_update(None, "foreign_keys", true).unwrap();
        crate::migrations::apply_embedded(&mut db).unwrap();
        db.execute_batch(
            "INSERT INTO tickets(id,title,text,tags,state) VALUES
                ('a','a','a','[]','working'), ('b','b','b','[]','working');
             INSERT INTO runs(token,ticket_id,role,state) VALUES
                ('one','a','worker','active'), ('two','a','worker','active'),
                ('three','b','worker','active');",
        )
        .unwrap();
        db
    }

    #[test]
    fn aliases_share_worktrees_and_names_are_separate_effects() {
        let project = Path::new(env!("CARGO_MANIFEST_DIR"));
        let alias = project.join("src").join("..");
        assert_eq!(
            Resource::worktree(project).unwrap(),
            Resource::worktree(&alias).unwrap()
        );
        #[cfg(windows)]
        {
            let alternate_case = project.to_str().unwrap().to_lowercase();
            let alternate_case = Path::new(&alternate_case);
            if alternate_case.is_dir() {
                assert_eq!(
                    Resource::worktree(project).unwrap(),
                    Resource::worktree(alternate_case).unwrap()
                );
            }
        }
        assert!(Resource::worktree(Path::new("relative")).is_err());
        assert!(Resource::environment(" wallet/test").is_err());
        assert_ne!(
            Resource::integration("wallet/test").unwrap(),
            Resource::environment("wallet/test").unwrap(),
        );
    }

    #[test]
    fn upgrade_retires_only_saved_board_directory_claims() {
        let db = database();
        db.execute_batch(
            "UPDATE runs SET state='done';
             INSERT INTO worker_info(run,source,config_key,limited,approval)
             SELECT token,'boardWorker','config',0,'inherit' FROM runs WHERE token IN ('one','three');
             INSERT INTO sessions(ticket_id,id,cwd,instance,run,seen)
             SELECT ticket_id,token,'dir','instance',token,-1 FROM runs WHERE token IN ('one','three');
             INSERT INTO questions(id,ticket_id,origin,session_id,summary,kind)
             SELECT id,ticket_id,id,id,'pending','discussion' FROM sessions;
             INSERT INTO session_parks(id,ticket_id,run,session_id,instance,file,question,version,node,decision_revision,status,digest)
             SELECT id,ticket_id,run,id,instance,'journal',id,1,'node',0,
                CASE id WHEN 'one' THEN 'saved' ELSE 'queued' END,'digest' FROM sessions;
             INSERT INTO run_effect_claims VALUES
                ('worktree','old-dir','one','held'), ('worktree','old-repo','three','held'),
                ('worktree','check','one','uncertain'), ('integration','branch','one','held'),
                ('environment','lab','three','held'), ('worktree','external','two','held');
             INSERT INTO tickets(id,title,text,tags,state,waiting) VALUES
                ('next','next','next','[]','ready','等待工作树或测试环境可用');",
        )
        .unwrap();
        retire_board_worktrees(&db).unwrap();
        retire_board_worktrees(&db).unwrap();
        let remaining = db
            .prepare("SELECT resource_key FROM run_effect_claims ORDER BY resource_key")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(remaining, ["branch", "check", "external", "lab"]);
        let next: (i64, Option<String>) = db
            .query_row(
                "SELECT revision,waiting FROM tickets WHERE id='next'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(next, (2, None));
    }

    #[test]
    fn upgrade_retires_yielded_board_worktrees_only_after_exit() {
        let db = database();
        db.execute_batch(
            "INSERT INTO worker_info(run,source,config_key,limited,approval) VALUES
                ('one','boardWorker','config',0,'inherit'),
                ('two','developmentWorker','config',0,'inherit'),
                ('three','boardWorker','config',0,'inherit');
             UPDATE runs SET state='done' WHERE token<>'three';
             UPDATE tickets SET yielding_run='one',state='waiting_children' WHERE id='a';
             UPDATE tickets SET yielding_run='three',state='ready' WHERE id='b';
             INSERT INTO run_effect_claims VALUES
                ('worktree','agent','one','held'), ('integration','branch','one','held'),
                ('worktree','external','two','held'), ('worktree','active','three','held');",
        )
        .unwrap();
        retire_board_worktrees(&db).unwrap();
        assert_eq!(view(&db, "a").unwrap().len(), 2);
        assert_eq!(view(&db, "b").unwrap().len(), 1);
        db.execute_batch(
            "UPDATE tickets SET yielding_run='two' WHERE id='a';
             UPDATE runs SET state='done' WHERE token='three';",
        )
        .unwrap();
        retire_board_worktrees(&db).unwrap();
        assert_eq!(view(&db, "a").unwrap().len(), 2);
        assert!(view(&db, "b").unwrap().is_empty());
    }

    #[test]
    fn overlapping_claim_is_all_or_nothing_and_unrelated_work_proceeds() {
        let db = database();
        let worktree = Resource::worktree(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        let merge = Resource::integration("wallet/feature").unwrap();
        let deployment = Resource::environment("wallet/test").unwrap();
        assert!(try_claim(&db, "one", &[worktree.clone(), merge.clone()]).unwrap());
        assert!(try_claim(&db, "one", &[worktree.clone(), worktree.clone()]).unwrap());
        assert_eq!(
            wait_reason(&db, &[worktree.clone()], &[]).unwrap(),
            Some("等待工作目录空闲")
        );
        assert!(!try_claim(&db, "two", &[deployment.clone(), worktree]).unwrap());
        assert!(!blocked(&db, std::slice::from_ref(&deployment)).unwrap());
        assert!(try_claim(&db, "three", std::slice::from_ref(&deployment)).unwrap());
        assert_eq!(
            wait_reason(&db, &[deployment], &[]).unwrap(),
            Some("等待测试环境空闲")
        );
        assert!(!try_claim(&db, "absent", &[merge]).unwrap());
    }

    #[test]
    fn interrupted_effects_block_until_exact_owner_reconciliation_after_process_exit() {
        let db = database();
        let merge = Resource::integration("wallet/feature").unwrap();
        let deployment = Resource::environment("wallet/test").unwrap();
        assert!(try_claim(&db, "one", &[merge.clone(), deployment.clone()]).unwrap());
        assert_eq!(
            release_confirmed(&db, "one", std::slice::from_ref(&merge)).unwrap(),
            0
        );
        db.execute("UPDATE runs SET state='unknown' WHERE token='one'", [])
            .unwrap();
        mark_interrupted(&db).unwrap();
        let state: String = db
            .query_row(
                "SELECT state FROM run_effect_claims WHERE namespace='integration'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(state, "uncertain");
        assert_eq!(
            release_confirmed(&db, "one", std::slice::from_ref(&merge)).unwrap(),
            0
        );

        db.execute("UPDATE runs SET state='done' WHERE token='one'", [])
            .unwrap();
        assert!(!try_claim(&db, "two", std::slice::from_ref(&merge)).unwrap());
        assert_eq!(
            release_confirmed(&db, "one", std::slice::from_ref(&merge)).unwrap(),
            1
        );
        assert!(try_claim(&db, "two", std::slice::from_ref(&merge)).unwrap());
        assert_eq!(
            release_confirmed(&db, "one", std::slice::from_ref(&merge)).unwrap(),
            0
        );
        assert!(blocked(&db, std::slice::from_ref(&deployment)).unwrap());
        mark_uncertain(&db, "two").unwrap();
        assert!(!try_claim(&db, "two", &[merge]).unwrap());
    }
}
