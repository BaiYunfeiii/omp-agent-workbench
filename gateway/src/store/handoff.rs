//! An owner can set aside one idle, persistent, text-only discussion.
//! A request to exit is not proof of exit. Only finish() can publish a save.
use super::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
mod reopen;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SessionAction {
    pub ticket_id: String,
    pub session_id: String,
    pub instance_id: String,
    pub revision: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Answer {
    pub ticket_id: String,
    pub checkpoint: String,
    pub revision: i64,
    pub event_id: String,
    pub answer: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Controls {
    pub instance: String,
    pub viewing: bool,
    pub can_save: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    pub id: String,
    pub status: String,
    pub session_id: String,
    pub saved_at: Option<i64>,
}

pub fn saved(db: &Connection, ticket: &str) -> Result<Option<Saved>> {
    Ok(db
        .query_row(
            "SELECT id,status,session_id,saved_at FROM session_parks
        WHERE ticket_id=?1 AND status IN ('saving','saved','queued','opening','delivering')",
            [ticket],
            |r| {
                Ok(Saved {
                    id: r.get(0)?,
                    status: r.get(1)?,
                    session_id: r.get(2)?,
                    saved_at: r.get(3)?,
                })
            },
        )
        .optional()?)
}

pub struct Endpoint {
    pub run: String,
    pub activation: String,
    pub identity: Value,
}

fn eligible(db: &Connection, run: &str) -> rusqlite::Result<bool> {
    db.query_row("SELECT EXISTS(SELECT 1 FROM sessions s
        JOIN runs r ON r.token=s.run AND r.ticket_id=s.ticket_id
        JOIN tickets t ON t.id=s.ticket_id JOIN board_targets b ON b.ticket_id=t.id
        JOIN questions q ON q.ticket_id=t.id AND q.session_id=s.id
        WHERE s.run=?1 AND r.role='worker' AND r.state='active' AND t.state='working'
          AND t.visibility='board' AND NOT t.paused AND NOT b.verification_required
          AND t.finished_at IS NULL AND EXISTS(SELECT 1 FROM worker_info WHERE run=?1 AND (request IS NULL OR request='ask:'||q.id))
          AND NOT EXISTS(SELECT 1 FROM ticket_routes x WHERE x.ticket=t.id AND x.state='queued')
          AND s.seen>=?2 AND s.file IS NOT NULL AND q.pending AND q.kind='discussion' AND q.node IS NOT NULL
          AND NOT EXISTS(SELECT 1 FROM questions WHERE ticket_id=t.id AND pending AND id<>q.id)
          AND NOT EXISTS(SELECT 1 FROM ticket_children WHERE ticket_id=t.id AND state NOT IN ('completed','stopped'))
          AND NOT EXISTS(SELECT 1 FROM runs WHERE ticket_id=t.id AND token<>r.token AND state<>'done')
          AND NOT EXISTS(SELECT 1 FROM sessions WHERE ticket_id=t.id AND id<>s.id AND seen>=?2)
          AND NOT EXISTS(SELECT 1 FROM session_parks WHERE ticket_id=t.id AND status IN ('saving','saved','queued','opening','delivering')))",
        params![run,now()-LEASE_SECONDS],|r|r.get(0))
}

pub fn controls(
    db: &Connection,
    run: Option<&str>,
    instance: String,
    active: bool,
) -> Result<Option<Controls>> {
    #[cfg(windows)]
    if active
        && let Some(run) = run
        && let Some(host) = crate::terminal::find(run)
    {
        let viewing = host.viewing();
        return Ok(Some(Controls {
            instance,
            viewing,
            can_save: !viewing && eligible(db, run)?,
        }));
    }
    Ok(None)
}

impl Store {
    pub fn endpoint(&self, req: &SessionAction) -> Result<Endpoint> {
        self.db.query_row("SELECT s.run,s.activation,s.cwd,s.file FROM sessions s
            JOIN runs r ON r.token=s.run AND r.ticket_id=s.ticket_id JOIN tickets t ON t.id=r.ticket_id
            WHERE s.ticket_id=?1 AND s.id=?2 AND s.instance=?3 AND t.revision=?4
            AND s.seen>=?5 AND s.activation IS NOT NULL AND r.state='active'
            AND t.visibility='board' AND (t.state<>'stopped' OR EXISTS(
                SELECT 1 FROM conversation_opens o WHERE o.run=s.run AND o.session_id=s.id AND o.attached
                  AND o.ending=(SELECT max(seq) FROM ticket_endings WHERE ticket=t.id)))",
            params![req.ticket_id,req.session_id,req.instance_id,req.revision,now()-LEASE_SECONDS],
            |r|Ok(Endpoint{run:r.get(0)?,activation:r.get(1)?,identity:json!({
                "ticketId":req.ticket_id,"sessionId":req.session_id,"instanceId":req.instance_id,
                "cwd":r.get::<_,String>(2)?,"sessionFile":r.get::<_,Option<String>>(3)?
            })})).optional()?.ok_or(Failure::Conflict)
    }

    pub fn begin_save(&mut self, req: &SessionAction, endpoint: &Endpoint) -> Result<Value> {
        if self.endpoint(req)?.run != endpoint.run
            || !eligible(&self.db, &endpoint.run)?
            || self.draining
        {
            return Err(Failure::Conflict);
        }
        let tx = self.db.transaction()?;
        let marker = id();
        let (question, version, node): (String, i64, String) = tx.query_row(
            "SELECT id,version,node FROM questions WHERE ticket_id=?1 AND pending",
            [&req.ticket_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let n=tx.execute("INSERT INTO session_parks(id,ticket_id,run,session_id,instance,file,question,version,node,decision_revision,status)
            SELECT ?1,t.id,s.run,s.id,s.instance,s.file,?2,?3,?4,t.decision_revision,'saving'
            FROM tickets t JOIN sessions s ON t.id=s.ticket_id WHERE s.run=?5",
            params![marker,question,version,node,endpoint.run])?;
        if n != 1 {
            return Err(Failure::Conflict);
        }
        tx.execute(
            "UPDATE tickets SET revision=revision+1 WHERE id=?1",
            [&req.ticket_id],
        )?;
        tx.commit()?;
        Ok(json!({"id":marker,"questionId":question,"version":version,"nodeId":node}))
    }

    pub fn is_saved(&self, run: &str) -> Result<bool> {
        Ok(self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM session_parks WHERE run=?1 AND status='saved')",
            [run],
            |r| r.get(0),
        )?)
    }

    pub fn cancel_save(&mut self, run: &str) -> Result<()> {
        self.db.execute(
            "UPDATE session_parks SET status='cancelled' WHERE run=?1 AND status='saving'",
            [run],
        )?;
        Ok(())
    }

    pub fn checkpoint(&self, run: &str) -> Result<Option<(String, String)>> {
        Ok(self
            .db
            .query_row(
                "SELECT id,file FROM session_parks WHERE run=?1 AND status='saving'",
                [run],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    pub fn saved_file(&self, a: &Answer) -> Result<Option<(String, String)>> {
        Ok(self
            .db
            .query_row(
                "SELECT file,digest FROM session_parks
            WHERE ticket_id=?1 AND id=?2 AND status='saved' AND question<>id",
                params![a.ticket_id, a.checkpoint],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    pub fn queue_answer(&mut self, a: &Answer, launch: &Launch) -> Result<()> {
        if self.draining {
            return Err(Failure::Conflict);
        }
        let tx = self.db.transaction()?;
        let prior: Option<(String, String, String)> = tx
            .query_row(
                "SELECT id,ticket_id,answer FROM session_parks WHERE reply_id=?1",
                [&a.event_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        if let Some((id, ticket, answer)) = prior {
            return if (id, ticket, answer)
                == (a.checkpoint.clone(), a.ticket_id.clone(), a.answer.clone())
            {
                Ok(())
            } else {
                Err(Failure::Conflict)
            };
        }
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM runs WHERE ticket_id=?1 AND state<>'done')",
            [&a.ticket_id],
            |r| r.get::<_, bool>(0),
        )? {
            return Err(Failure::Conflict);
        }
        let target = board::target(&tx, &a.ticket_id, launch)?.ok_or(Failure::Conflict)?;
        if !launch.hosted_worker(Scope::Agent, None) || target.resume_id.is_some() {
            return Err(Failure::Conflict);
        }
        let (sid,digest):(String,String)=tx.query_row(
            "SELECT p.session_id,p.digest FROM session_parks p JOIN tickets t ON p.ticket_id=t.id
             JOIN questions q ON q.id=p.question JOIN sessions s ON s.run=p.run AND s.ticket_id=t.id
             JOIN runs r ON r.token=p.run
             WHERE p.id=?1 AND p.question<>p.id AND t.id=?2 AND t.revision=?3 AND p.status='saved' AND r.state='done'
             AND t.visibility='board' AND t.state='parked' AND t.paused=0 AND p.decision_revision=t.decision_revision
             AND t.queue_mode='normal' AND t.finished_at IS NULL
             AND NOT EXISTS(SELECT 1 FROM worker_info WHERE run=p.run AND request GLOB 'ask:*')
             AND q.pending AND q.version=p.version AND q.session_id=p.session_id AND q.node=p.node
             AND s.file=p.file AND s.instance=p.instance AND s.seen<0
             AND NOT EXISTS(SELECT 1 FROM runs WHERE ticket_id=t.id AND state<>'done')
             AND NOT EXISTS(SELECT 1 FROM run_effect_claims WHERE run_token=p.run AND state<>'held')",
             params![a.checkpoint,a.ticket_id,a.revision],|r|Ok((r.get(0)?,r.get(1)?))).optional()?.ok_or(Failure::Conflict)?;
        if tx.execute("UPDATE board_targets SET resume_id=?1,stamp=?2 WHERE ticket_id=?3 AND resume_id IS NULL
             AND NOT EXISTS(SELECT 1 FROM board_targets WHERE resume_id=?1)",
             params![sid,format!("sha256:{digest}"),a.ticket_id])?!=1{return Err(Failure::Conflict)}
        tx.execute(
            "UPDATE session_parks SET status='queued',reply_id=?1,answer=?2 WHERE id=?3",
            params![a.event_id, a.answer, a.checkpoint],
        )?;
        tx.execute("UPDATE tickets SET state='ready',waiting='等待恢复会话',revision=revision+1 WHERE id=?1",[&a.ticket_id])?;
        tx.commit()?;
        Ok(())
    }
}

/// Check the actual file left by OMP, not just the extension's acknowledgement.
/// Stream the digest off the database thread and retain only the journal tail.
pub fn proof(args: (String, String)) -> Option<(String, String)> {
    checked_proof(args, None)
        .ok()
        .map(|(marker, digest, _)| (marker, digest))
}

// Only an explicit open can tolerate an extension of the saved journal.
// Automatic delivery and checkpoint creation still use the exact file.
pub(super) fn checked_proof(
    (marker, file): (String, String),
    saved: Option<(&str, &str)>,
) -> crate::diagnostics::open::Outcome<(String, String, bool)> {
    use crate::diagnostics::open::Issue;
    let invalid = || {
        Issue::journal(
            "journal_invalid",
            "原会话文件格式不正确",
            "需要原来的 OMP JSONL 文件，请检查文件类型。",
        )
    };
    let incomplete = || {
        Issue::journal(
            "exit_unverified",
            "无法确认上次会话正常退出",
            "请先检查原终端和未完成的操作。需要新对话时，可在原卡另开会话。",
        )
    };
    use std::io::{Read, Seek};
    let path = Path::new(&file);
    if !path.is_absolute()
        || path
            .extension()
            .is_none_or(|s| !s.eq_ignore_ascii_case("jsonl"))
        || !path
            .symlink_metadata()
            .map_err(Issue::io)?
            .file_type()
            .is_file()
    {
        return Err(invalid());
    }
    let mut journal = File::open(path).map_err(Issue::io)?;
    let meta = journal.metadata().map_err(Issue::io)?;
    if !meta.is_file() {
        return Err(invalid());
    }
    if meta.len() > 512 * 1024 * 1024 {
        return Err(Issue::journal(
            "journal_too_large",
            "原会话文件超过 512 MiB",
            "请保留原文件，在原工单另开会话。",
        )
        .fact(format!("bytes={} limitBytes=536870912", meta.len())));
    }
    let mut hash = Sha256::new();
    let mut buf = [0; 65536];
    loop {
        let n = journal.read(&mut buf).map_err(Issue::io)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    let digest = format!("{:x}", hash.finalize());
    let mut chat = false;
    if let Some((prior, session)) = saved
        && prior != digest
    {
        journal.rewind().map_err(Issue::io)?;
        chat = reopen::validate_append(
            &mut journal,
            meta.len(),
            prior,
            &digest,
            session,
            marker != "@delivery",
        )?;
    }
    let marker = if chat { "@delivery".to_owned() } else { marker };
    let mut end = meta.len();
    let mut exit = false;
    let mut fresh_question = false;
    let mut view_claim = false;
    loop {
        let last = end == meta.len();
        let tail = previous_records(&mut journal, &mut end, saved.is_some()).map_err(Issue::io)?;
        let after = journal.metadata().map_err(Issue::io)?;
        if meta.len() != after.len()
            || meta.modified().map_err(Issue::io)? != after.modified().map_err(Issue::io)?
        {
            return Err(Issue::journal(
                "journal_writing",
                "校验期间会话文件仍在变化",
                "请等原会话保存完毕，再打开。",
            ));
        }
        // A manual open appends a claim to the JSONL. Never join it directly
        // onto an unterminated record, even when that record parses as JSON.
        if saved.is_some() && last && !tail.ends_with(b"\n") {
            return Err(Issue::journal(
                "journal_incomplete",
                "会话最后一行还没有写完",
                "请等原会话保存完毕再打开。若持续出现，请先备份并检查文件末尾。",
            ));
        }
        // OMP 19.2.1 intentionally omits session_exit before the first assistant
        // turn. Only a fully inspected, message-free journal created for this
        // specific discussion can use the clean, owned process exit instead.
        for line in tail
            .rsplit(|b| *b == b'\n')
            .filter(|l| !l.iter().all(u8::is_ascii_whitespace))
        {
            let entry: Value = serde_json::from_slice(line).map_err(|e| {
                Issue::journal(
                    "journal_json",
                    "会话日志末尾无法解析",
                    "请检查日志是否写完或已截断。",
                )
                .fact(format!("column={} bytes={}", e.column(), meta.len()))
            })?;
            match entry["customType"].as_str() {
                Some("session_exit") if !exit => {
                    if entry["data"]["kind"] != "normal" {
                        return Err(incomplete());
                    }
                    if let Some(pending) = entry["data"]["pendingToolCalls"]
                        .as_array()
                        .filter(|p| !p.is_empty())
                    {
                        return Err(Issue::journal(
                            "pending_tools",
                            "上次退出时仍有工具调用未结束",
                            "请先检查原会话的工具执行结果。",
                        )
                        .fact(format!("pendingTools={}", pending.len())));
                    }
                    if marker == "@delivery" {
                        return Ok((marker, digest, chat));
                    }
                    exit = true;
                }
                Some("omp-workbench-claim") if !exit && marker == "@view" => {
                    view_claim = true;
                }
                Some("omp-workbench-saved")
                    if !exit
                        && entry["data"]["firstQuestion"] == true
                        && (entry["data"]["id"] == marker || view_claim) =>
                {
                    fresh_question = true;
                }
                Some("omp-workbench-claim") if exit && marker == "@view" => {
                    return Ok((marker, digest, chat));
                }
                Some("omp-workbench-saved") if exit && entry["data"]["id"] == marker => {
                    return Ok((marker, digest, chat));
                }
                _ if entry["type"] == "message" => return Err(incomplete()),
                _ => {}
            }
        }
        if end == 0 || saved.is_none() {
            break;
        }
    }
    if fresh_question && !exit && end == 0 && marker != "@delivery" {
        return Ok((marker, digest, chat));
    }
    if exit {
        Err(Issue::journal(
            "checkpoint_missing",
            "原会话里找不到对应的保存点",
            "请核对是否切换过会话分支或还原过日志。",
        ))
    } else {
        Err(incomplete())
    }
}

// A large metadata append can push the original checkpoint out of the final
// 256 KiB. Only an owner reopen can walk back through earlier complete rows.
fn previous_records(file: &mut File, end: &mut u64, manual: bool) -> std::io::Result<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut span = 256 * 1024;
    loop {
        let start = end.saturating_sub(span);
        let mut bytes = vec![0; (*end - start) as usize];
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut bytes)?;
        if start == 0 || !manual {
            *end = start;
            return Ok(bytes);
        }
        // Exclude a terminal LF from the search so each step makes progress.
        if let Some(i) = bytes[..bytes.len() - 1].iter().position(|&b| b == b'\n') {
            *end = start + i as u64 + 1;
            bytes.drain(..=i);
            return Ok(bytes);
        }
        span *= 2;
    }
}

pub fn settle_save(db: &Connection, run: &Run, proof: Option<&(String, String)>) -> Result<bool> {
    if let Some((nonce, digest)) = proof {
        let saved=db.execute("UPDATE session_parks SET status='saved',digest=?1,saved_at=unixepoch()
            WHERE run=?2 AND id=?3 AND status='saving'
            AND EXISTS(SELECT 1 FROM tickets t JOIN questions q ON q.ticket_id=t.id
                WHERE t.id=session_parks.ticket_id AND t.state='working' AND t.visibility='board'
                AND t.decision_revision=session_parks.decision_revision AND q.id=session_parks.question
                AND q.pending AND q.node=session_parks.node AND q.version=session_parks.version)
            AND NOT EXISTS(SELECT 1 FROM questions WHERE ticket_id=session_parks.ticket_id AND pending AND id<>session_parks.question)
            AND NOT EXISTS(SELECT 1 FROM ticket_children WHERE ticket_id=session_parks.ticket_id AND state NOT IN ('completed','stopped'))",
            params![digest,run.token,nonce])?;
        if saved == 1 {
            db.execute("UPDATE tickets SET state='parked',waiting='已保存，等你回复',revision=revision+1 WHERE id=?1",[&run.ticket_id])?;
            return Ok(true);
        }
    }
    db.execute(
        "UPDATE session_parks SET status='failed' WHERE run=?1 AND status='saving'",
        [&run.token],
    )?;
    Ok(false)
}

pub fn stop(db: &Connection, ticket: &str) -> Result<()> {
    db.execute("UPDATE run_effect_claims SET state='uncertain' WHERE run_token IN
        (SELECT run FROM session_parks WHERE ticket_id=?1 AND status IN ('saved','queued','failed'))",[ticket])?;
    db.execute("UPDATE session_parks SET status='cancelled' WHERE ticket_id=?1 AND status IN ('saving','saved','queued','opening','delivering')",[ticket])?;
    Ok(())
}

/// Only a freshly reserved Worker, replacing the exact saved run, can take over.
/// A bind alone does not prove that the answer reached the OMP message stream.
pub fn consume(db: &Connection, ticket: &str, old: &str, token: &str, b: &Binding) -> Result<bool> {
    let valid:bool=db.query_row(
        "SELECT EXISTS(SELECT 1 FROM session_parks p JOIN runs r ON r.token=p.run
        JOIN sessions s ON s.ticket_id=p.ticket_id AND s.id=p.session_id
        JOIN tickets t ON t.id=p.ticket_id
        WHERE p.ticket_id=?1 AND p.run=?2 AND r.state='done' AND s.run=p.run AND s.instance=p.instance AND s.seen<0
        AND p.resume_run=?3 AND p.status='opening' AND p.file=?4 AND p.session_id=?5
        AND p.decision_revision=t.decision_revision AND t.state='working' AND t.visibility='board')",
        params![ticket,old,token,b.session_file,b.session_id],|r|r.get(0))?;
    if !valid {
        return Ok(false);
    }
    db.execute(
        "UPDATE session_parks SET status='delivering' WHERE resume_run=?1",
        [token],
    )?;
    Ok(true)
}

impl Store {
    pub fn delivered_answer(&mut self, session: &SessionRef, token: &str) -> Result<()> {
        self.validate_worker(&session.ticket_id, token)?;
        let tx = self.db.transaction()?;
        let status: String = tx
            .query_row(
                "SELECT p.status FROM session_parks p JOIN sessions s
            ON p.ticket_id=s.ticket_id AND s.id=p.session_id AND s.run=p.resume_run
            JOIN tickets t ON t.id=p.ticket_id WHERE p.resume_run=?1 AND p.ticket_id=?2
            AND s.id=?3 AND s.instance=?4 AND t.state='working' AND t.visibility='board'",
                params![
                    token,
                    session.ticket_id,
                    session.session_id,
                    session.instance_id
                ],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(Failure::Conflict)?;
        if status == "resumed" {
            return Ok(());
        }
        if status != "delivering" {
            return Err(Failure::Conflict);
        }
        let n=tx.execute("UPDATE questions SET pending=0,version=version+1,outcome='answered'
            WHERE ticket_id=?1 AND pending AND EXISTS(SELECT 1 FROM session_parks p WHERE p.resume_run=?2
            AND p.question=questions.id AND p.version=questions.version AND p.node=questions.node AND p.session_id=questions.session_id)",
            params![session.ticket_id,token])?;
        if n != 1 {
            return Err(Failure::Conflict);
        }
        tx.execute(
            "UPDATE session_parks SET status='resumed' WHERE resume_run=?1",
            [token],
        )?;
        tx.execute(
            "UPDATE tickets SET revision=revision+1 WHERE id=?1",
            [&session.ticket_id],
        )?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_open_reaches_a_saved_question_before_a_large_metadata_record() {
        let file = std::env::temp_dir().join(format!("omp-checkpoint-{}.jsonl", id()));
        let key = ("park".to_owned(), file.to_str().unwrap().to_owned());
        let mut data = String::new();
        for entry in [
            json!({"type":"session","id":"sid"}),
            json!({"type":"custom","id":"a","parentId":null,"customType":"omp-workbench-saved","data":{"id":"park"}}),
            json!({"type":"custom","id":"b","parentId":"a","customType":"session_exit","data":{"kind":"normal"}}),
        ] {
            data.push_str(&format!("{entry}\n"));
        }
        std::fs::write(&file, &data).unwrap();
        let (_, prior) = proof(key.clone()).unwrap();
        for entry in [
            json!({"type":"custom","id":"c","parentId":"b","customType":"metadata","data":"x".repeat(270*1024)}),
            json!({"type":"custom","id":"d","parentId":"c","customType":"session_exit","data":{"kind":"normal"}}),
        ] {
            data.push_str(&format!("{entry}\n"));
        }
        std::fs::write(&file, &data).unwrap();
        let (_, now, _) = checked_proof(key.clone(), Some((&prior, "sid")))
            .ok()
            .unwrap();
        assert_ne!(now, prior);
        assert!(checked_proof(key.clone(), Some((&now, "sid"))).is_ok());
        assert!(checked_proof(key.clone(), Some((&prior, "another-session"))).is_err());
        std::fs::write(&file, data.trim_end()).unwrap();
        assert!(checked_proof(key, Some((&prior, "sid"))).is_err());
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn missing_exit_is_only_for_a_pristine_first_question() {
        let file = std::env::temp_dir().join(format!("omp-question-{}.jsonl", id()));
        let filename = file.to_str().unwrap().to_owned();
        let marker = json!({"type":"custom","customType":"omp-workbench-saved","data":{"id":"first","firstQuestion":true}});
        let claim = json!({"type":"custom","customType":"omp-workbench-claim"});
        let message = json!({"type":"message","message":{"role":"user"}});
        let fatal = json!({"type":"custom","customType":"session_exit","data":{"kind":"fatal"}});
        let check = |key: &str, rows: &[&Value]| {
            let data = rows
                .iter()
                .map(|v| v.to_string())
                .collect::<Vec<_>>()
                .join("\n");
            std::fs::write(&file, data).unwrap();
            proof((key.into(), filename.clone())).is_some()
        };
        assert!(check("first", &[&marker]));
        assert!(!check("wrong", &[&marker]));
        assert!(!check("@delivery", &[&marker]));
        assert!(!check("@view", &[&marker]));
        assert!(check("@view", &[&marker, &claim]));
        assert!(!check("first", &[&message, &marker]));
        assert!(!check("first", &[&marker, &message]));
        assert!(!check("first", &[&marker, &fatal]));
        std::fs::remove_file(file).unwrap();
    }
}

use std::time::Instant;

pub(super) struct Idle {
    key: (String, String, i64, u64, i64),
    since: Instant,
    last: Instant,
}

impl Idle {
    fn observe(
        &mut self,
        key: (String, String, i64, u64, i64),
        now: Instant,
        delay: Duration,
    ) -> bool {
        // A stale sample is not evidence that the session stayed idle.
        if key != self.key || now.duration_since(self.last) > Duration::from_secs(12) {
            self.key = key;
            self.since = now;
        }
        self.last = now;
        !delay.is_zero() && now.duration_since(self.since) >= delay
    }
}

#[cfg(windows)]
impl Store {
    pub fn sleep_candidate(
        &mut self,
        sample: &review::Sample,
        run: &str,
    ) -> Result<Option<(SessionAction, i64)>> {
        let detached = crate::terminal::find(run).and_then(|host| host.detached_generation());
        if self.draining
            || sample.activity != "idle"
            || detached.is_none()
            || !eligible(&self.db, run)?
        {
            self.idle.remove(run);
            return Ok(None);
        }
        let (q,version,revision,minutes,settings):(String,i64,i64,u64,i64)=self.db.query_row(
            "SELECT q.id,q.version,t.revision,b.idle_minutes,b.revision FROM tickets t JOIN questions q ON q.ticket_id=t.id
             CROSS JOIN board_settings b WHERE t.id=?1 AND q.pending AND b.singleton=1",
            [&sample.ticket_id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?)))?;
        let key = (
            sample.instance_id.clone(),
            q,
            version,
            detached.unwrap(),
            settings,
        );
        let now = Instant::now();
        let entry = self.idle.entry(run.into()).or_insert_with(|| Idle {
            key: key.clone(),
            since: now,
            last: now,
        });
        if !entry.observe(key, now, Duration::from_secs(minutes * 60)) {
            return Ok(None);
        }
        Ok(Some((
            SessionAction {
                ticket_id: sample.ticket_id.clone(),
                session_id: sample.session_id.clone(),
                instance_id: sample.instance_id.clone(),
                revision,
            },
            settings,
        )))
    }
    pub fn claim_sleep(&mut self, run: &str, settings: i64) -> Result<()> {
        let entry = self.idle.remove(run).ok_or(Failure::Conflict)?;
        if entry.key.4!=settings || entry.last.elapsed()>Duration::from_secs(12) ||
            crate::terminal::find(run).and_then(|h|h.detached_generation())!=Some(entry.key.3)
            || !self.db.query_row("SELECT EXISTS(SELECT 1 FROM board_settings b,worker_info w WHERE b.revision=?1 AND b.idle_minutes>0 AND w.run=?2 AND w.activity='idle' AND w.instance=?3)",params![settings,run,entry.key.0],|r|r.get::<_,bool>(0))?{
            return Err(Failure::Conflict)
        }
        Ok(())
    }
}

#[cfg(test)]
mod idle_tests {
    use super::*;
    #[test]
    fn continuous_idle_quota_is_specific_to_the_question_and_viewer() {
        let t = Instant::now();
        let key = ("a".into(), "q".into(), 1, 0, 1);
        let mut idle = Idle {
            key: key.clone(),
            since: t,
            last: t,
        };
        let delay = Duration::from_secs(600);
        for i in 1..120 {
            assert!(!idle.observe(key.clone(), t + Duration::from_secs(i * 5), delay));
        }
        assert!(idle.observe(key.clone(), t + delay, delay));
        assert!(!idle.observe(key.clone(), t + delay, Duration::ZERO));
        let mut changed = key.clone();
        changed.3 += 1;
        assert!(!idle.observe(changed.clone(), t + delay, delay));
        assert!(!idle.observe(changed, t + delay + delay, delay));
    }
}
