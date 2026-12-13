use rusqlite::{Connection, params};
use serde::Serialize;

use crate::store::{Failure, Result};

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct ExecutionLimit {
    pub limit: u32,
    pub occupied: u32,
    pub uncertain: u32,
    pub revision: i64,
}

pub fn initialize(connection: &Connection, default: u32) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT INTO execution_limit(singleton,maximum) VALUES(1,?1)
         ON CONFLICT(singleton) DO NOTHING",
        [default],
    )?;
    Ok(())
}

pub fn view(connection: &Connection) -> rusqlite::Result<ExecutionLimit> {
    connection.query_row(
        "SELECT maximum, revision, occupied, uncertain
         FROM execution_limit CROSS JOIN (
             SELECT count(*) AS occupied, count(*) FILTER (WHERE state='unknown') AS uncertain
             FROM runs WHERE state IN ('active','unknown')
         ) WHERE singleton=1",
        [],
        |row| {
            Ok(ExecutionLimit {
                limit: row.get(0)?,
                revision: row.get(1)?,
                occupied: row.get(2)?,
                uncertain: row.get(3)?,
            })
        },
    )
}

pub fn update(connection: &Connection, limit: u32, revision: i64) -> Result<ExecutionLimit> {
    if limit == 0 || revision < 1 {
        return Err(Failure::Invalid);
    }
    let updated = connection.execute(
        "UPDATE execution_limit SET maximum=?1, revision=revision+(maximum<>?1)
         WHERE singleton=1 AND revision=?2",
        params![limit, revision],
    )?;
    if updated == 0 {
        return Err(Failure::Conflict);
    }
    Ok(view(connection)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_limit_survives_initialization_and_unknown_runs_occupy_slots() {
        let mut connection = Connection::open_in_memory().unwrap();
        crate::migrations::apply_embedded(&mut connection).unwrap();
        initialize(&connection, 4).unwrap();
        connection
            .execute_batch(
                "INSERT INTO tickets(id,title,text,tags,state) VALUES ('t','A','A','[]','working');
                 INSERT INTO runs(token,ticket_id,role,state)
                 VALUES ('r1','t','worker','active'), ('r2','t','worker','unknown'),
                        ('r3','t','router','done');",
            )
            .unwrap();
        assert_eq!(
            view(&connection).unwrap(),
            ExecutionLimit {
                limit: 4,
                occupied: 2,
                uncertain: 1,
                revision: 1,
            }
        );
        assert!(matches!(update(&connection, 0, 1), Err(Failure::Invalid)));
        assert_eq!(update(&connection, 1, 1).unwrap().revision, 2);
        assert_eq!(update(&connection, 1, 2).unwrap().revision, 2);
        assert!(matches!(update(&connection, 2, 1), Err(Failure::Conflict)));
        initialize(&connection, 8).unwrap();
        assert_eq!(view(&connection).unwrap().limit, 1);
        assert_eq!(view(&connection).unwrap().occupied, 2);
    }
}
