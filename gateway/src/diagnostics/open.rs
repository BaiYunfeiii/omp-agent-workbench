//! Known facts about one owner-initiated open. No raw error, path, prompt,
//! capability, session ID or command line is copied to the diagnostic stream.
use super::*;

pub type Outcome<T> = std::result::Result<T, Issue>;

pub struct Issue {
    pub failure: Failure,
    code: &'static str,
    stage: &'static str,
    reason: &'static str,
    next: &'static str,
    fact: Option<String>,
    os: Option<i32>,
    attempt: Option<String>,
    pub local_file: Option<String>,
}

impl Issue {
    pub fn new(
        code: &'static str,
        stage: &'static str,
        reason: &'static str,
        next: &'static str,
    ) -> Self {
        Self {
            failure: Failure::Conflict,
            code,
            stage,
            reason,
            next,
            fact: None,
            os: None,
            attempt: None,
            local_file: None,
        }
    }
    pub fn fact(mut self, fact: String) -> Self {
        self.fact = Some(fact);
        self
    }
    pub fn cause(mut self, failure: Failure) -> Self {
        self.failure = failure;
        self
    }
    pub fn launch(mut self, id: &str) -> Self {
        self.attempt = Some(id.into());
        self
    }
    pub fn stale() -> Self {
        Self::new(
            "ticket_changed",
            "核对工单",
            "这张卡在操作期间更新了",
            "请刷新后重新打开对应的会话。",
        )
    }
    pub fn config() -> Self {
        Self::new(
            "config_changed",
            "检查启动配置",
            "当前配置与原会话不匹配",
            "在设置中选回原启动配置，再打开这张卡。",
        )
    }
    pub fn folder() -> Self {
        Self::new(
            "directory_changed",
            "检查工作目录",
            "原工作目录不可用或指向了其他位置",
            "请核对详情里的工作目录是否还存在且能访问。",
        )
    }
    pub fn viewer() -> Self {
        Self::new(
            "viewer_unavailable",
            "连接终端",
            "未能接入对应的终端",
            "请刷新后重试。若仍失败，请检查原终端是否能响应。",
        )
    }
    pub fn timeout() -> Self {
        Self::new(
            "viewer_timeout",
            "等待会话就绪",
            "等待会话响应超时",
            "先在「查看占用」中核对当前任务，避免重复启动。",
        )
    }
    pub fn early_exit() -> Self {
        Self::new(
            "launch_incomplete",
            "启动会话",
            "会话在连接完成前就已退出",
            "请检查原会话和对应版本的工作台扩展。",
        )
    }
    pub fn journal(code: &'static str, reason: &'static str, next: &'static str) -> Self {
        Self::new(code, "校验会话文件", reason, next)
    }
    pub fn io(err: io::Error) -> Self {
        let mut issue = match err.kind() {
            io::ErrorKind::NotFound => Self::journal(
                "journal_missing",
                "找不到原会话文件",
                "检查原日志是否被移动或删除。找回原文件后再打开。",
            ),
            io::ErrorKind::PermissionDenied => Self::journal(
                "journal_denied",
                "没有权限读取原会话文件",
                "请检查当前账户对原日志的读取权限。",
            ),
            _ => Self::journal(
                "journal_io",
                "读取会话文件失败",
                "请检查文件占用和磁盘状态。",
            ),
        };
        issue.os = err.raw_os_error();
        issue
    }
}
impl From<Failure> for Issue {
    fn from(f: Failure) -> Self {
        match f {
            Failure::Database(_) => Self::new(
                "database",
                "读取工作台记录",
                "工作台数据库读写失败",
                "请检查数据库可用性和本机日志。",
            ),
            Failure::Missing => Self::new(
                "record_missing",
                "读取工作台记录",
                "找不到原会话记录",
                "请刷新后核对工单和会话。",
            ),
            _ => Self::new(
                "session_changed",
                "核对会话",
                "这次打开的条件已变化",
                "请刷新后核对当前任务和待答，再打开会话。",
            ),
        }
        .cause(f)
    }
}
impl From<rusqlite::Error> for Issue {
    fn from(e: rusqlite::Error) -> Self {
        Failure::Database(e).into()
    }
}

// The diagnostic is returned directly even when SQLite cannot retain history.
// Never associate an arbitrary client-provided id with a real ticket.
pub fn record_open_error(
    db: &Connection,
    ticket: &str,
    session: Option<&str>,
    endpoint: &'static str,
    issue: &Issue,
    status: u16,
    start: Instant,
) -> Option<serde_json::Value> {
    let verified:String=db.query_row("SELECT t.id FROM tickets t WHERE t.id=?1 AND t.visibility='board'
            AND (?2 IS NULL OR EXISTS(SELECT 1 FROM sessions s WHERE s.ticket_id=t.id AND s.id=?2))",
            params![ticket,session],|r|r.get(0)).ok()?;
    if let Some(id) = &issue.attempt
        && let Ok(row) = db.query_row(
            "SELECT report FROM run_diagnostics WHERE ticket_id=?1 AND diagnostic_id=?2",
            params![verified, id],
            |r| r.get::<_, String>(0),
        )
        && let Ok(mut report) = serde_json::from_str::<Report>(&row)
    {
        report.open = Some(OpenFacts {
            endpoint: endpoint.into(),
            http_status: status,
            code: issue.code.into(),
            fact: issue.fact.clone(),
            launch_id: None,
        });
        return Some(json!(report));
    }
    let time = now_ms();
    let facts = OpenFacts {
        endpoint: endpoint.into(),
        http_status: status,
        code: issue.code.into(),
        fact: issue.fact.clone(),
        launch_id: issue.attempt.clone(),
    };
    let message = if let Some(os) = issue.os {
        format!("{} · OS error {os}", issue.stage)
    } else {
        format!("{} · {}", issue.stage, issue.code)
    };
    let report = Report {
        diagnostic_id: uuid::Uuid::new_v4().simple().to_string(),
        time_ms: time,
        component: "session_open".into(),
        stage: issue.stage.into(),
        summary: issue.reason.into(),
        reason: issue.reason.into(),
        next: issue.next.into(),
        code: Some(Code::Resume),
        elapsed_ms: start.elapsed().as_millis() as u64,
        exit_code: None,
        os_error: issue.os,
        line: None,
        column: None,
        bytes: None,
        hint: None,
        open: Some(facts),
        events: vec![Event {
            time_ms: time,
            level: "ERROR".into(),
            message,
        }],
    };
    let json = json!(report);
    let saved = db
        .execute(
            "INSERT INTO run_diagnostics(ticket_id,ticket_revision,diagnostic_id,summary,report)
          SELECT id,revision,?2,?3,?4 FROM tickets WHERE id=?1",
            params![
                verified,
                report.diagnostic_id,
                report.summary,
                json.to_string()
            ],
        )
        .is_ok();
    emit(
        json!({"timeMs":time,"level":"ERROR","event":"open_failed","component":"session_open",
            "ticketId":verified,"diagnosticId":report.diagnostic_id,"message":report.reason,"stage":report.stage,
            "code":issue.code,"httpStatus":status,"endpoint":endpoint,"elapsedMs":report.elapsed_ms,
            "osError":issue.os,"fact":issue.fact,"launchId":issue.attempt,"saved":saved}),
    );
    Some(json)
}
