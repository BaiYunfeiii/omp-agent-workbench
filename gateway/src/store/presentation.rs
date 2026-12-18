//! Display metadata never becomes a Worker instruction or a matching key.
use super::*;
use serde_json::{Value, json};

fn intro(mut text: &str) -> &str {
    for prefix in [
        "你好",
        "麻烦你",
        "麻烦",
        "能不能",
        "能否",
        "可不可以",
        "可以",
        "请你",
        "请",
        "帮我",
        "帮忙",
        "我想",
        "希望你",
        "看一下",
        "看看",
    ] {
        if let Some(rest) = text.strip_prefix(prefix) {
            let next = rest.trim_start_matches([' ', '，', ',', '、', '：', ':']);
            if !next.is_empty() {
                text = next
            }
        }
    }
    text
}
fn code(input: &str) -> Option<&str> {
    input
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '#'))
        .find(|word| {
            let (prefix, num) = if let Some(id) = word.strip_prefix('#') {
                ("", id)
            } else if let Some((p, n)) = word.split_once('-') {
                if p.len() < 2 || !p.bytes().all(|b| b.is_ascii_uppercase()) {
                    return false;
                };
                (p, n)
            } else {
                return false;
            };
            !num.is_empty()
                && prefix.len() + num.len() <= 20
                && num.bytes().all(|b| b.is_ascii_digit())
        })
}
pub fn local_title(original: &str, text: &str) -> String {
    let original = original.trim();
    if !original.is_empty()
        && (!text.trim_start().starts_with(original)
            || original.chars().count() <= 16 && intro(original) == original)
    {
        return original.to_owned();
    }
    let body = intro(text.trim()).trim_start_matches(['#', ' ']);
    let clauses = body
        .split(['\n', '。', '，', ',', '；', '？', '！', ';', '?', '!'])
        .map(|s| intro(s.trim()))
        .filter(|s| s.chars().count() >= 3)
        .take(6)
        .collect::<Vec<_>>();
    let first = clauses
        .first()
        .copied()
        .unwrap_or(if body.is_empty() { original } else { body });
    let topic = if first.chars().count() > 20
        || matches!(
            first,
            "有个问题"
                | "有个需求"
                | "帮个忙"
                | "我需要"
                | "单独开个会话"
                | "另开会话"
                | "新开会话"
        )
        || first.ends_with("项目")
        || first.ends_with("后台")
    {
        clauses
            .iter()
            .find(|s| {
                [
                    "添加",
                    "增加",
                    "修复",
                    "核对",
                    "实现",
                    "调整",
                    "调研",
                    "排查",
                    "编写",
                    "整理",
                    "优化",
                    "分析",
                    "补测",
                    "查一下",
                    "导出",
                    "导入",
                ]
                .iter()
                .any(|v| s.contains(v))
            })
            .copied()
            .unwrap_or(first)
    } else {
        first
    };
    with_code(topic, text)
}
fn with_code(topic: &str, text: &str) -> String {
    let mut title = topic
        .trim()
        .trim_end_matches(['。', '，', '!', '？'])
        .to_owned();
    if let Some(key) = code(text)
        && !title.starts_with(key)
    {
        title = format!("{key} {}", title.replacen(key, "", 1).trim())
    }
    let mut chars = title.chars();
    let mut s: String = chars.by_ref().take(22).collect();
    if chars.next().is_some() {
        s.push('…')
    }
    if s.is_empty() {
        return "新任务".into();
    }
    s
}

// The title is an untrusted, non-authoritative suggestion. Discard it
// independently from the router decision on bad shape, scope or formatting.
pub fn suggestion(input: &Value, request: &str) -> Option<Value> {
    let valid = |s: &str, max: usize| {
        let lower = s.to_lowercase();
        !s.is_empty()
            && s.chars().count() <= max
            && !s.chars().any(|c| {
                c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
            && ![
                "http:",
                "https:",
                "www.",
                "\\",
                "/",
                "`",
                "<",
                ">",
                "token",
                "password",
                "secret",
                "api_key",
                "bearer ",
                "密钥",
                "凭据",
                "密码",
                "sk-",
                "ghp_",
                "已完成",
                "已通过",
                "已发布",
                "已确认",
                "已修复",
                "已交付",
                "请点击",
            ]
            .iter()
            .any(|k| lower.contains(k))
            && !s.split_whitespace().any(|v| v.len() >= 24 && v.is_ascii())
            && s.chars()
                .filter(|c| c.is_alphanumeric() && request.contains(*c))
                .take(2)
                .count()
                >= 2
    };
    if restricted(request) {
        return None;
    }
    let title = input.get("title")?.as_str()?.trim();
    if !valid(title, 20) {
        return None;
    }
    let goal = input
        .get("goal")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| valid(s, 58) && s != &title);
    Some(json!({"title":with_code(title,request),"goal":goal}))
}

pub fn restricted(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "只调研",
        "仅调研",
        "只读",
        "仅分析",
        "不改",
        "不要改",
        "不修改",
        "先确认",
        "不要提交",
        "不提交",
        "不发布",
        "不要发布",
        "不执行",
        "禁止",
        "只查",
        "read only",
        "read-only",
        "do not ",
        "don't ",
    ]
    .iter()
    .any(|s| lower.contains(s))
}

impl Store {
    pub fn wants_display(&self, run: &Run) -> bool {
        run.scope == Scope::Agent
            && run.text.chars().count() > 16
            && !restricted(&run.text)
            && self
                .db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM tickets t JOIN route_rounds x ON x.ticket=t.id
             WHERE t.id=?1 AND x.run=?2 AND t.text=?3 AND substr(t.text,1,length(t.title))=t.title
             AND x.id=(SELECT min(id) FROM route_rounds WHERE ticket=t.id))",
                    params![run.ticket_id, run.token, run.text],
                    |r| r.get(0),
                )
                .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_labels_preserve_ids_and_never_infer_delivery() {
        let raw = "帮我检查导出结果，工单 OPS-42 的失败原因。";
        assert_eq!(local_title(raw, raw), "OPS-42 检查导出结果");
        assert_eq!(local_title("自定名称", raw), "自定名称");
        assert_eq!(local_title("导出订单", "导出订单"), "导出订单");
        let hint = json!({"title":"导出失败排查","goal":"检查导出结果。"});
        assert_eq!(
            suggestion(&hint, raw).unwrap()["title"],
            "OPS-42 导出失败排查"
        );
        for malformed in [
            json!(43),
            json!({"title":["wrong"]}),
            json!({"title":"token=导出结果"}),
            json!({"title":"已修复导出结果"}),
        ] {
            assert!(suggestion(&malformed, raw).is_none());
        }
        assert!(suggestion(&hint, "只调研导出失败，不改代码").is_none());
    }
}
