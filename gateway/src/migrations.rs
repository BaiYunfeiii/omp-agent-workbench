use std::{collections::HashSet, error::Error};

use refinery::{Migration, Runner, Target};
use refinery_core::traits::sync::{Migrate, Query, Transaction};
use rusqlite::{Connection, TransactionBehavior, types::Type};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

mod embedded {
    refinery::embed_migrations!("migrations");
}

const HISTORY_TABLE: &str = "refinery_schema_history";
const LEGACY_VERSION: i32 = 1;

pub fn apply_embedded(connection: &mut Connection) -> Result<(), Box<dyn Error>> {
    apply(connection, embedded::migrations::runner())
}

fn apply(connection: &mut Connection, runner: Runner) -> Result<(), Box<dyn Error>> {
    let mut versions = HashSet::new();
    for migration in runner.get_migrations() {
        if !versions.insert(migration.version()) {
            return Err(format!(
                "duplicate workbench migration version {}",
                migration.version()
            )
            .into());
        }
    }
    let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let has_history: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE name=?1 AND type='table')",
        [HISTORY_TABLE],
        |row| row.get(0),
    )?;
    let mut adapter = SqliteMigrationTransaction(&tx);
    let mut adopted = false;
    if has_history {
        // This program commits schema and history together. An existing empty
        // ledger therefore cannot be a database initialized by this runner.
        let history_has_rows: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM refinery_schema_history)",
            [],
            |row| row.get(0),
        )?;
        if !history_has_rows {
            return Err("empty workbench migration history".into());
        }
    } else {
        let actual = schema(&tx)?;
        let user_version: i32 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
        let application_id: i32 =
            tx.pragma_query_value(None, "application_id", |row| row.get(0))?;
        if user_version != 0 || application_id != 0 {
            return Err("unrecognized unversioned workbench database".into());
        }
        if !actual.is_empty() {
            let baseline = runner
                .get_migrations()
                .iter()
                .find(|migration| migration.version() == LEGACY_VERSION)
                .ok_or("missing workbench baseline migration")?;
            let reference = Connection::open_in_memory()?;
            reference.execute_batch(baseline.sql().ok_or("missing workbench baseline SQL")?)?;
            if actual != schema(&reference)? {
                return Err("unrecognized unversioned workbench database".into());
            }
            // Register the exact legacy baseline without replaying CREATE statements on live tables.
            Runner::new(std::slice::from_ref(baseline))
                .set_target(Target::FakeVersion(LEGACY_VERSION))
                .run(&mut adapter)?;
            adopted = true;
        }
    }

    let report = runner.set_grouped(true).run(&mut adapter)?;
    if adopted || !report.applied_migrations().is_empty() {
        let mut check = tx.prepare("PRAGMA foreign_key_check")?;
        if check.query([])?.next()?.is_some() {
            return Err("workbench database failed foreign key check after migration".into());
        }
    }
    tx.commit()?;
    Ok(())
}

type SchemaObject = (String, String, String, Option<String>);

fn schema(connection: &Connection) -> rusqlite::Result<Vec<SchemaObject>> {
    let mut statement = connection
        .prepare("SELECT type, name, tbl_name, sql FROM sqlite_schema ORDER BY type, name")?;
    statement
        .query_map([], |row| {
            let sql: Option<String> = row.get(3)?;
            // Git checkouts of the legacy schema could have used CRLF.
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                sql.map(|s| s.replace("\r\n", "\n")),
            ))
        })?
        .collect()
}

// Refinery's built-in driver does not yet accept rusqlite 0.44. This adapter
// keeps its history checks and all SQL inside the same SQLite transaction.
struct SqliteMigrationTransaction<'a, 'connection>(&'a rusqlite::Transaction<'connection>);

impl Transaction for SqliteMigrationTransaction<'_, '_> {
    type Error = rusqlite::Error;

    fn execute<'a, T: Iterator<Item = &'a str>>(&mut self, queries: T) -> rusqlite::Result<usize> {
        let mut executed = 0;
        for sql in queries {
            self.0.execute_batch(sql)?;
            executed += 1;
        }
        Ok(executed)
    }
}

impl Query<Vec<Migration>> for SqliteMigrationTransaction<'_, '_> {
    fn query(&mut self, sql: &str) -> rusqlite::Result<Vec<Migration>> {
        let mut statement = self.0.prepare(sql)?;
        statement
            .query_map([], |row| {
                let applied_on: String = row.get(2)?;
                let applied_on = OffsetDateTime::parse(&applied_on, &Rfc3339).map_err(|err| {
                    rusqlite::Error::FromSqlConversionFailure(2, Type::Text, Box::new(err))
                })?;
                let checksum: String = row.get(3)?;
                let checksum = checksum.parse::<u64>().map_err(|err| {
                    rusqlite::Error::FromSqlConversionFailure(3, Type::Text, Box::new(err))
                })?;
                Ok(Migration::applied(
                    row.get(0)?,
                    row.get(1)?,
                    applied_on,
                    checksum,
                ))
            })?
            .collect()
    }
}

impl Migrate for SqliteMigrationTransaction<'_, '_> {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_upgrade_rolls_back_both_baseline_registration_and_schema_changes() {
        let mut database = Connection::open_in_memory().unwrap();
        let embedded = embedded::migrations::runner();
        let mut migrations = embedded.get_migrations().clone();
        let baseline = migrations
            .iter()
            .find(|migration| migration.version() == LEGACY_VERSION)
            .unwrap();
        database.execute_batch(baseline.sql().unwrap()).unwrap();
        database.execute_batch(
            "INSERT INTO tickets(id,title,text,tags,state) VALUES ('t','legacy','request','[]','queued')",
        ).unwrap();
        let before = schema(&database).unwrap();
        let next = migrations.iter().map(Migration::version).max().unwrap() + 1;
        migrations.push(
            Migration::unapplied(
                &format!("V{next}__broken.sql"),
                "ALTER TABLE tickets ADD COLUMN imported TEXT;
                 INSERT INTO missing_table VALUES (1);",
            )
            .unwrap(),
        );
        assert!(apply(&mut database, Runner::new(&migrations)).is_err());
        assert_eq!(schema(&database).unwrap(), before);
        let title: String = database
            .query_row("SELECT title FROM tickets WHERE id='t'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(title, "legacy");
    }
}
