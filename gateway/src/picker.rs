//! Only query OMP metadata through its local stdio protocol. Never replay a
//! transcript to the board. Do not run queries in a directory supplied by a caller.
use crate::{
    launch::Launch,
    store::{Failure, Result},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Candidate {
    pub session_id: String,
    pub title: Option<String>,
    pub cwd: String,
    pub updated_at: String,
    pub ticket_id: Option<String>,
    pub ticket_revision: Option<i64>,
    pub blocked: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    session_id: String,
    title: Option<String>,
    cwd: String,
    updated_at: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    sessions: Vec<Entry>,
    next_cursor: Option<String>,
}

#[derive(Deserialize)]
struct Leases {
    held: Vec<String>,
    unknown: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    pub sessions: Vec<Candidate>,
    pub next_cursor: Option<String>,
}

fn invalid<T>(_: T) -> Failure {
    Failure::Conflict
}

async fn reply<R: AsyncRead + Unpin>(input: &mut BufReader<R>, id: i32) -> Result<Value> {
    let mut bytes = vec![];
    for _ in 0..8 {
        bytes.clear();
        (&mut *input)
            .take(1024 * 1024)
            .read_until(b'\n', &mut bytes)
            .await
            .map_err(invalid)?;
        if bytes.last() != Some(&b'\n') {
            return Err(Failure::Conflict);
        }
        let value: Value = serde_json::from_slice(&bytes).map_err(invalid)?;
        if value["id"] == id && value["result"].is_object() {
            return Ok(value["result"].clone());
        }
        if value["id"] == id {
            return Err(Failure::Conflict);
        }
    }
    Err(Failure::Conflict)
}

impl Launch {
    fn picker_command(&self) -> Result<tokio::process::Command> {
        let cli = self.omp_cli().ok_or(Failure::Missing)?;
        let mut cmd = self.command(cli, None);
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        cmd.stderr(Stdio::null())
            .stdout(Stdio::piped())
            .kill_on_drop(true);
        Ok(cmd)
    }

    pub async fn listing(&self, cursor: Option<&str>, find: Option<&str>) -> Result<Listing> {
        tokio::time::timeout(Duration::from_secs(12), self.lookup(cursor, find))
            .await
            .map_err(invalid)?
    }

    async fn lookup(&self, cursor: Option<&str>, find: Option<&str>) -> Result<Listing> {
        let mut child = self
            .picker_command()?
            .args(["acp", "--offline", "--no-tools", "--no-session", "--no-lsp"])
            .stdin(Stdio::piped())
            .spawn()
            .map_err(invalid)?;
        let mut input = BufReader::new(child.stdout.take().ok_or(Failure::Conflict)?);
        let mut output = child.stdin.take().ok_or(Failure::Conflict)?;
        let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{}}});
        output
            .write_all(format!("{init}\n").as_bytes())
            .await
            .map_err(invalid)?;
        let caps = reply(&mut input, 1).await?;
        if !caps["agentCapabilities"]["sessionCapabilities"]["list"].is_object() {
            return Err(Failure::Missing);
        }
        let mut next = cursor.map(str::to_owned);
        let mut items = vec![];
        let mut seen = std::collections::HashSet::new();
        for id in 2..=101 {
            if !seen.insert(next.clone()) {
                return Err(Failure::Conflict);
            }
            let params = if let Some(c) = next.as_ref() {
                json!({"cursor":c})
            } else {
                json!({})
            };
            let query = json!({"jsonrpc":"2.0","id":id,"method":"session/list","params":params});
            output
                .write_all(format!("{query}\n").as_bytes())
                .await
                .map_err(invalid)?;
            let page: Page =
                serde_json::from_value(reply(&mut input, id).await?).map_err(invalid)?;
            next = page.next_cursor;
            for entry in page.sessions {
                if find.is_some_and(|s| s != entry.session_id)
                    || uuid::Uuid::parse_str(&entry.session_id).is_err()
                    || self.board_profile(Path::new(&entry.cwd)).is_err()
                {
                    continue;
                }
                items.push(Candidate {
                    session_id: entry.session_id,
                    title: entry
                        .title
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| s.chars().filter(|ch| !ch.is_control()).take(140).collect()),
                    updated_at: entry.updated_at,
                    cwd: entry.cwd,
                    ticket_id: None,
                    ticket_revision: None,
                    blocked: None,
                });
            }
            if next.is_none() || (find.is_none() && !items.is_empty()) {
                break;
            }
        }
        drop(output);
        drop(input);
        if !child.wait().await.map_err(invalid)?.success() {
            return Err(Failure::Conflict);
        }
        if find.is_some() && (items.len() != 1 || next.is_some()) {
            return Err(Failure::Conflict);
        }
        if !items.is_empty() {
            let mut probe = self
                .picker_command()?
                .args(["session", "lease", "--json", "--"])
                .args(items.iter().map(|s| &s.session_id))
                .stdin(Stdio::null())
                .spawn()
                .map_err(invalid)?;
            let mut bytes = vec![];
            probe
                .stdout
                .take()
                .ok_or(Failure::Conflict)?
                .take(64 * 1024)
                .read_to_end(&mut bytes)
                .await
                .map_err(invalid)?;
            if !probe.wait().await.map_err(invalid)?.success() {
                return Err(Failure::Conflict);
            }
            let lease: Leases = serde_json::from_slice(&bytes).map_err(invalid)?;
            for item in &mut items {
                if lease.held.contains(&item.session_id) {
                    item.blocked = Some("使用中".into())
                }
                if lease.unknown.contains(&item.session_id) {
                    item.blocked = Some("占用未确认".into())
                }
            }
        }
        Ok(Listing {
            sessions: items,
            next_cursor: next,
        })
    }
}
