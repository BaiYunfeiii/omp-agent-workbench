//! A manual resume can follow an append, but never a replacement or a
//! different active branch. No checkpoint is changed by this inspection.
use crate::diagnostics::open::{Issue, Outcome};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    io::{BufRead, BufReader, Read, Seek},
};

fn changed() -> Issue {
    Issue::journal(
        "journal_changed",
        "无法确认原对话记录完整",
        "会话文件可能被替换或改写。请保留原文件，核对后再继续。",
    )
    .fact("sha256Match=false".into())
}

fn invalid() -> Issue {
    Issue::journal(
        "journal_json",
        "会话里有无法读取的记录",
        "请先保留原文件，检查日志是否写完或已截断。",
    )
}

fn pending() -> Issue {
    Issue::journal(
        "pending_tools",
        "有工具调用未确认结束",
        "请先检查原会话里的工具结果，避免重复执行。",
    )
}

fn branch_changed() -> Issue {
    Issue::journal(
        "journal_branch",
        "当前分支没有接在原对话后面",
        "请在 OMP 中核对分支，避免把回复记到另一段对话。",
    )
}

// Missing means the new entry becomes active. Explicit null clears the leaf.
fn explicit_leaf<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(d).map(Some)
}

// Skip potentially large message bodies in the trusted prefix. Only parse
// content in the new records, and never include it in diagnostic fields.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    #[serde(rename = "type")]
    kind: String,
    id: Option<String>,
    parent_id: Option<String>,
    #[serde(default, deserialize_with = "explicit_leaf")]
    active_leaf_id: Option<Option<String>>,
    custom_type: Option<String>,
}

fn check_activity(
    entry: &Entry,
    line: &[u8],
    saved_question: bool,
    tools: &mut HashSet<String>,
) -> Outcome<()> {
    if saved_question
        && (entry.kind == "custom_message"
            || matches!(
                entry.custom_type.as_deref(),
                Some("omp-workbench-answer" | "omp-workbench-question" | "omp-workbench-saved")
            ))
    {
        return Err(Issue::journal(
            "question_changed",
            "保存问题后会话里已有新消息",
            "请核对原问题是否已经回复，避免重复发送。",
        ));
    }
    let custom = entry.custom_type.as_deref();
    if entry.kind == "custom" && custom.is_none_or(str::is_empty) {
        return Err(invalid());
    }
    if entry.kind != "message" && !matches!(custom, Some("tool_execution_start" | "session_exit")) {
        return Ok(());
    }
    let record: Value = serde_json::from_slice(line).map_err(|_| invalid())?;
    if entry.kind == "message" {
        let msg = &record["message"];
        match msg["role"].as_str().ok_or_else(invalid)? {
            "assistant" => {
                if let Some(parts) = msg["content"].as_array() {
                    for part in parts.iter().filter(|p| p["type"] == "toolCall") {
                        tools.insert(
                            part["id"]
                                .as_str()
                                .filter(|id| !id.is_empty())
                                .ok_or_else(pending)?
                                .to_owned(),
                        );
                    }
                }
            }
            "toolResult" => {
                if let Some(id) = msg["toolCallId"].as_str() {
                    tools.remove(id);
                }
            }
            _ => {}
        }
    } else if entry.kind != "custom" {
        return Err(invalid());
    } else if custom == Some("tool_execution_start") {
        let id = record["data"]["toolCallId"]
            .as_str()
            .filter(|v| !v.is_empty())
            .ok_or_else(pending)?;
        tools.insert(id.to_owned());
    } else if let Some(calls) = record["data"].get("pendingToolCalls")
        && !calls.as_array().is_some_and(Vec::is_empty)
    {
        return Err(pending());
    }
    Ok(())
}

// OMP can rewrite only its fixed-size, padded title line on an otherwise
// append-only journal. Reconstruct earlier slots from the session header and
// recent rename records. Each candidate must prove the FULL old digest.
#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Title {
    #[serde(rename = "type")]
    kind: String,
    v: u8,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    updated_at: String,
    pad: String,
}
impl Title {
    fn encode(mut self) -> Option<Vec<u8>> {
        self.pad.clear();
        self.title = self.title.chars().take(256).collect();
        loop {
            let mut slot = serde_json::to_vec(&self).ok()?;
            slot.push(b'\n');
            if slot.len() <= 256 {
                let n = slot.len();
                slot.splice(n - 3..n - 3, std::iter::repeat_n(b' ', 256 - n));
                return Some(slot);
            }
            self.title.pop()?;
        }
    }
}

fn old_titles(mut f: impl Read) -> Outcome<Vec<Sha256>> {
    let mut first = [0; 256];
    if let Err(e) = f.read_exact(&mut first) {
        return if e.kind() == std::io::ErrorKind::UnexpectedEof {
            Ok(vec![])
        } else {
            Err(Issue::io(e))
        };
    }
    let Ok(slot) = serde_json::from_slice::<Title>(&first) else {
        return Ok(vec![]);
    };
    if slot.kind != "title" || slot.v != 1 || slot.encode().as_deref() != Some(&first[..]) {
        return Ok(vec![]);
    }
    #[derive(Deserialize)]
    struct Meta {
        #[serde(rename = "type")]
        kind: String,
        timestamp: Option<String>,
        title: Option<String>,
        source: Option<String>,
        #[serde(rename = "titleSource")]
        title_source: Option<String>,
    }
    let mut lines = BufReader::new(f);
    let mut line = Vec::new();
    let mut hashes = Vec::new();
    while lines.read_until(b'\n', &mut line).map_err(Issue::io)? != 0 {
        if let Ok(m) = serde_json::from_slice::<Meta>(&line)
            && matches!(m.kind.as_str(), "title_change" | "session")
            && let Some(stamp) = m.timestamp.filter(|s| s.len() <= 60)
        {
            let t = Title {
                kind: "title".into(),
                v: 1,
                title: m.title.unwrap_or_default(),
                source: if m.kind == "session" {
                    m.title_source
                } else {
                    m.source
                },
                updated_at: stamp,
                pad: String::new(),
            };
            if let Some(bytes) = t.encode()
                && bytes != first
            {
                if hashes.len() == 4 {
                    hashes.remove(1);
                }
                hashes.push(Sha256::new_with_prefix(bytes));
            }
        }
        line.clear();
    }
    Ok(hashes)
}

pub(super) fn validate_append(
    mut reader: impl Read + Seek,
    len: u64,
    prior: &str,
    current: &str,
    session: &str,
    saved_question: bool,
) -> Outcome<bool> {
    let mut titles = old_titles((&mut reader).take(len))?;
    reader.rewind().map_err(Issue::io)?;
    let mut first = true;
    let mut chat = false;
    let mut reader = BufReader::new(reader.take(len + 1));
    let mut line = Vec::new();
    let mut hash = Sha256::new();
    let mut found = false;
    let mut header = false;
    let mut leaf = None;
    let mut seen = HashSet::new();
    let mut tools = HashSet::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line).map_err(Issue::io)? == 0 {
            break;
        }
        let appended = found;
        // Existing V21 databases have the old digest, but not the old
        // length. Test record boundaries, including a missing final LF.
        let body = line.strip_suffix(b"\n").unwrap_or(&line);
        for bytes in [body, &line[body.len()..]] {
            if bytes.is_empty() {
                continue;
            }
            hash.update(bytes);
            if !found {
                found = format!("{:x}", hash.clone().finalize()) == prior;
                if !first {
                    for h in &mut titles {
                        h.update(bytes);
                        found |= format!("{:x}", h.clone().finalize()) == prior;
                    }
                }
            }
        }
        first = false;
        if body.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let entry: Entry = serde_json::from_slice(body).map_err(|_| invalid())?;
        if entry.kind == "session" {
            if appended || header || entry.id.as_deref() != Some(session) {
                return Err(Issue::journal(
                    "journal_identity",
                    "会话文件对应的 ID 不一致",
                    "请核对原始会话文件，避免接入另一段对话。",
                ));
            }
            header = true;
            continue;
        }
        if !header && !appended && entry.kind == "title" {
            continue;
        }
        let id = entry
            .id
            .as_ref()
            .filter(|id| !id.is_empty())
            .ok_or_else(changed)?;
        if entry.kind.is_empty() || !seen.insert(id.clone()) {
            return Err(invalid());
        }
        if appended {
            if !header || leaf.is_none() {
                return Err(changed());
            }
            // OMP may append delayed usage to an older node while explicitly
            // keeping the current branch. Never follow an arbitrary redirect.
            if entry.kind == "model_usage" && entry.active_leaf_id.as_ref() == Some(&leaf) {
                continue;
            }
            if entry.parent_id != leaf
                || entry
                    .active_leaf_id
                    .as_ref()
                    .is_some_and(|v| v != &entry.id)
            {
                return Err(branch_changed());
            }
            if entry.kind == "reset_boundary" {
                return Err(Issue::journal(
                    "journal_reset",
                    "原会话已重置上下文",
                    "请核对会话内容，避免在缺少原任务的对话里继续。",
                ));
            }
            check_activity(&entry, body, saved_question, &mut tools)?;
            chat |= entry.kind == "message";
        }
        leaf = entry.active_leaf_id.unwrap_or(entry.id);
        if leaf.as_ref().is_some_and(|id| !seen.contains(id)) {
            return Err(branch_changed());
        }
    }
    if format!("{:x}", hash.finalize()) != current {
        return Err(Issue::journal(
            "journal_writing",
            "校验期间会话文件仍在变化",
            "请等原会话保存完毕，再打开。",
        ));
    }
    if !found || !header || leaf.is_none() {
        return Err(changed());
    }
    if !tools.is_empty() {
        return Err(pending());
    }
    Ok(chat)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ORIGINAL: &str = concat!(
        "{\"type\":\"title\",\"title\":\"Test\"}\n",
        "{\"type\":\"session\",\"id\":\"sid\"}\n",
        "{\"type\":\"message\",\"id\":\"a\",\"parentId\":null,\"message\":{\"role\":\"assistant\"}}\n",
        "{\"type\":\"custom\",\"id\":\"b\",\"parentId\":\"a\",\"customType\":\"session_exit\",\"data\":{\"kind\":\"normal\"}}\n"
    );

    fn digest(data: &str) -> String {
        format!("{:x}", Sha256::digest(data.as_bytes()))
    }
    fn allowed(suffix: &str, question: bool) -> bool {
        let data = format!("{ORIGINAL}{suffix}");
        validate_append(
            std::io::Cursor::new(data.as_bytes()),
            data.len() as u64,
            &digest(ORIGINAL),
            &digest(&data),
            "sid",
            question,
        )
        .is_ok()
    }
    fn event(id: &str, parent: &str, kind: &str, data: Value) -> String {
        format!(
            "{}\n",
            json!({"type":"custom","id":id,"parentId":parent,"customType":kind,"data":data})
        )
    }
    #[test]
    fn same_length_same_id_but_different_branch() {
        let suffix = event("c", "b", "ui-test", json!("x"))
            + &event("d", "c", "session_exit", json!({"kind":"normal"}));
        let other = suffix.replace("\"parentId\":\"b\"", "\"parentId\":\"a\"");
        assert_eq!(suffix.len(), other.len());
        assert!(allowed(&suffix, false));
        assert!(allowed(&suffix, true));
        assert!(!allowed(&other, false));
        assert!(!allowed(
            &event("a", "b", "ui-test", json!("duplicate")),
            false
        ));
        assert!(!allowed(&event("c", "missing", "ui-test", json!(1)), false));
        assert!(allowed("\n", false));
    }
    #[test]
    fn active_leaf_must_not_redirect_to_a_different_branch() {
        for target in [json!(null), json!("a"), json!("unknown")] {
            let redirect = json!({"type":"custom","id":"c","parentId":"b","customType":"ui-test","activeLeafId":target});
            assert!(!allowed(&format!("{redirect}\n"), false));
        }
        let usage = json!({"type":"model_usage","id":"c","parentId":"a","activeLeafId":"b"});
        let exit = event("d", "b", "session_exit", json!({"kind":"normal"}));
        assert!(allowed(&format!("{usage}\n{exit}"), false));
        let reset = json!({"type":"reset_boundary","id":"c","parentId":"b"});
        assert!(!allowed(&format!("{reset}\n"), false));
    }

    #[test]
    fn new_turn_is_not_an_answer_to_an_old_question() {
        let user = json!({"type":"message","id":"c","parentId":"b","message":{"role":"user","content":"other reply"}});
        let suffix = format!(
            "{user}\n{}",
            event("d", "c", "session_exit", json!({"kind":"normal"}))
        );
        assert!(allowed(&suffix, true));
        assert!(!allowed(
            &event("c", "b", "omp-workbench-answer", json!({})),
            true
        ));
        assert!(allowed(&suffix, false));
    }

    #[test]
    fn title_refresh_requires_the_complete_original_body() {
        let title = |text: &str| {
            String::from_utf8(
                Title {
                    kind: "title".into(),
                    v: 1,
                    title: text.into(),
                    source: None,
                    updated_at: "now".into(),
                    pad: String::new(),
                }
                .encode()
                .unwrap(),
            )
            .unwrap()
        };
        let body = ORIGINAL.split_once('\n').unwrap().1.replace(
            r#""type":"session""#,
            r#""type":"session","timestamp":"now""#,
        );
        let prior = digest(&(title("") + &body));
        let data = title("外部标题") + &body;
        let check = |s: &str| {
            validate_append(
                std::io::Cursor::new(s.as_bytes()),
                s.len() as u64,
                &prior,
                &digest(s),
                "sid",
                true,
            )
        };
        assert_eq!(check(&data).ok(), Some(false));
        assert!(check(&data.replace("assistant", "user")).is_err());
        assert!(check(&data.replacen("   ", "  x", 1)).is_err());
        let msg = json!({"type":"message","id":"c","parentId":"b","message":{"role":"user"}});
        assert_eq!(check(&format!("{data}{msg}\n")).ok(), Some(true));
    }

    #[test]
    fn unfinished_tools_are_not_hidden_by_a_normal_exit() {
        let start = event(
            "c",
            "b",
            "tool_execution_start",
            json!({"toolCallId":"one","toolName":"read"}),
        );
        let exit = event("d", "c", "session_exit", json!({"kind":"normal"}));
        assert!(!allowed(&start, false));
        assert!(!allowed(&(start.clone() + &exit), false));
        let result = json!({"type":"message","id":"d","parentId":"c","message":{"role":"toolResult","toolCallId":"one"}});
        assert!(allowed(
            &format!(
                "{start}{result}\n{}",
                event("e", "d", "session_exit", json!({"kind":"normal"}))
            ),
            false
        ));
        assert!(!allowed(
            &event(
                "c",
                "b",
                "session_exit",
                json!({"kind":"normal","pendingToolCalls":[{}]})
            ),
            false
        ));
    }

    #[test]
    fn missing_prefix_wrong_identity_and_mid_read_change_are_rejected() {
        let data = format!("{ORIGINAL}\n");
        for (before, now, session) in [
            (digest("unrelated"), digest(&data), "sid"),
            (digest(ORIGINAL), digest(&data), "other"),
            (digest(ORIGINAL), digest("different"), "sid"),
        ] {
            assert!(
                validate_append(
                    std::io::Cursor::new(data.as_bytes()),
                    data.len() as u64,
                    &before,
                    &now,
                    session,
                    false
                )
                .is_err()
            );
        }
        let far = event("c", "b", "ui-test", json!("x".repeat(270 * 1024)));
        assert!(!allowed(&format!("{{\"type\":\n{far}"), false));
    }
}
