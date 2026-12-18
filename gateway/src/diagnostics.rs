//! Only allowlisted facts cross the process boundary. Never persist a command,
//! a Worker credential, raw child output, a serde error string or a terminal screen.
pub mod open;
use crate::{
    reminders::now_ms,
    store::{Failure, Role, Run},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        mpsc::{self, SyncSender},
    },
    time::{Duration, Instant},
};

const MAX_BYTES: u64 = 5 * 1024 * 1024;
const KEEP: usize = 4;
const MAX_ATTEMPTS: usize = 20;

enum LogMessage {
    Row(String),
    Flush(SyncSender<()>),
}
static CHANNEL: OnceLock<SyncSender<LogMessage>> = OnceLock::new();
pub struct LogGuard;
impl Drop for LogGuard {
    fn drop(&mut self) {
        let (tx, rx) = mpsc::sync_channel(1);
        if let Some(channel) = CHANNEL.get()
            && channel.try_send(LogMessage::Flush(tx)).is_ok()
        {
            let _ = rx.recv_timeout(Duration::from_millis(300));
        }
    }
}

struct LogFile {
    root: PathBuf,
    base: String,
    limit: u64,
}
impl LogFile {
    fn path(&self, i: usize) -> PathBuf {
        let suffix = if i == 0 {
            String::new()
        } else {
            format!(".{i}")
        };
        self.root.join(format!("{}{suffix}.jsonl", self.base))
    }
    fn append(&self, row: &str) -> io::Result<()> {
        fs::create_dir_all(&self.root)?;
        if fs::symlink_metadata(&self.root)?.file_type().is_symlink() {
            return Err(io::Error::other("invalid log directory"));
        }
        let path = self.path(0);
        if let Ok(m) = fs::symlink_metadata(&path) {
            if !m.is_file() {
                return Err(io::Error::other("invalid log file"));
            }
            if m.len() + row.len() as u64 + 1 > self.limit {
                for n in (1..KEEP).rev() {
                    match fs::rename(self.path(n - 1), self.path(n)) {
                        Ok(()) => (),
                        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                        Err(e) => return Err(e),
                    }
                }
            }
        }
        let mut out = OpenOptions::new().create(true).append(true).open(path)?;
        writeln!(out, "{row}")
    }
}

/// The service never blocks a run or SQLite transaction on a file write.
pub fn start(database: &Path) -> LogGuard {
    use sha2::{Digest, Sha256};
    let name = database.file_name().unwrap_or_default();
    let base = if name == "workbench.sqlite" {
        "workbench".to_string()
    } else {
        format!(
            "workbench-{}",
            &format!("{:x}", Sha256::digest(name.as_encoded_bytes()))[..12]
        )
    };
    let file = LogFile {
        root: database.parent().unwrap_or(Path::new(".")).join("logs"),
        base,
        limit: MAX_BYTES,
    };
    let (tx, rx) = mpsc::sync_channel(512);
    if std::thread::Builder::new()
        .name("workbench-logs".into())
        .spawn(move || {
            for msg in rx {
                match msg {
                    LogMessage::Row(s) => {
                        let _ = file.append(&s);
                    }
                    LogMessage::Flush(ack) => {
                        let _ = ack.send(());
                    }
                }
            }
        })
        .is_ok()
    {
        let _ = CHANNEL.set(tx);
    }
    LogGuard
}
fn emit(row: serde_json::Value) {
    if let Some(tx) = CHANNEL.get() {
        let _ = tx.try_send(LogMessage::Row(row.to_string()));
    }
}
pub fn service(event: &'static str, error: bool, os_error: Option<i32>) {
    emit(
        json!({"timeMs":now_ms(),"component":"gateway","event":event,
        "level":if error{"ERROR"}else{"INFO"},"osError":os_error}),
    );
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    Directory,
    SessionConfig,
    Start,
    NotFound,
    AccessDenied,
    Input,
    Output,
    TooLarge,
    Timeout,
    Exit,
    NoOutput,
    InvalidJson,
    InvalidResult,
    MissingAction,
    MissingReason,
    BadReason,
    Disallowed,
    Unconfirmed,
    NoDelivery,
    NoClaim,
    ImageInput,
    ImageFile,
    Resume,
    Reply,
    Save,
    ChildNoResult,
    Verification,
    Database,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Hint {
    Unauthorized,
    Forbidden,
    RateLimited,
    ConnectionRefused,
    Dns,
    MissingModule,
    NoModel,
}
impl Hint {
    pub fn classify(sample: &[u8]) -> Option<Self> {
        let text = String::from_utf8_lossy(sample).to_ascii_lowercase();
        [
            (
                Self::Unauthorized,
                &[
                    "401 unauthorized",
                    "http 401",
                    "invalid_api_key",
                    "invalid api key",
                    "authentication failed",
                ][..],
            ),
            (Self::Forbidden, &["403 forbidden", "http 403"]),
            (
                Self::RateLimited,
                &["429 too many requests", "http 429", "rate_limit_exceeded"],
            ),
            (
                Self::ConnectionRefused,
                &["econnrefused", "connection refused"],
            ),
            (Self::Dns, &["enotfound", "getaddrinfo failed"]),
            (
                Self::MissingModule,
                &[
                    "cannot find module",
                    "module_not_found",
                    "cannot find package",
                ],
            ),
            (
                Self::NoModel,
                &[
                    "no models available",
                    "no model configured",
                    "model_not_found",
                ],
            ),
        ]
        .into_iter()
        .find(|(_, patterns)| patterns.iter().any(|p| text.contains(p)))
        .map(|x| x.0)
    }
    fn clue(self) -> &'static str {
        match self {
            Self::Unauthorized => "认证失败",
            Self::Forbidden => "请求被拒绝",
            Self::RateLimited => "请求受到限流",
            Self::ConnectionRefused => "连接被拒绝",
            Self::Dns => "域名解析失败",
            Self::MissingModule => "未找到依赖模块",
            Self::NoModel => "找不到可用模型",
        }
    }
    fn next(self) -> &'static str {
        match self {
            Self::Unauthorized => "请在 OMP 中检查登录状态和模型凭据。",
            Self::Forbidden => "请检查模型和服务的访问权限。",
            Self::RateLimited => "请查看服务的用量限制，稍后再试。",
            Self::ConnectionRefused | Self::Dns => "请检查模型服务地址和网络连接。",
            Self::MissingModule => "请检查 OMP 安装和启动配置里的扩展路径。",
            Self::NoModel => "请在 OMP 中选择可用的模型。",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    time_ms: i64,
    level: String,
    message: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenFacts {
    endpoint: String,
    http_status: u16,
    code: String,
    fact: Option<String>,
    launch_id: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    open: Option<OpenFacts>,
    diagnostic_id: String,
    time_ms: i64,
    component: String,
    stage: String,
    summary: String,
    reason: String,
    next: String,
    code: Option<Code>,
    elapsed_ms: u64,
    exit_code: Option<i64>,
    os_error: Option<i32>,
    line: Option<usize>,
    column: Option<usize>,
    bytes: Option<usize>,
    hint: Option<Hint>,
    events: Vec<Event>,
}

pub struct Attempt {
    // Kept separate from the allowlisted failure report and log channel.
    pub display: Option<serde_json::Value>,
    pub proposal: Option<(&'static str, String)>,
    ticket: String,
    start: Instant,
    report: Report,
    stopped: bool,
    outcome: Option<Code>,
    unconfirmed: bool,
    launched: bool,
    native: bool,
}

impl Attempt {
    pub fn begin(run: &Run, native: bool) -> Self {
        let (component, stage) = match run.role {
            Role::Router => ("router", "分派"),
            Role::Verifier => ("verifier", "验证"),
            Role::Child => ("child", "子任务"),
            Role::Worker if run.board.as_ref().is_some_and(|b| b.resume_id.is_some()) => {
                ("resume", "恢复会话")
            }
            Role::Worker => ("worker", "执行"),
        };
        let mut a = Self {
            display: None,
            proposal: None,
            ticket: run.ticket_id.clone(),
            start: Instant::now(),
            stopped: false,
            outcome: None,
            unconfirmed: false,
            launched: false,
            native,
            report: Report {
                open: None,
                diagnostic_id: uuid::Uuid::new_v4().simple().to_string(),
                time_ms: now_ms(),
                component: component.into(),
                stage: stage.into(),
                summary: String::new(),
                reason: String::new(),
                next: String::new(),
                code: None,
                elapsed_ms: 0,
                exit_code: None,
                os_error: None,
                line: None,
                column: None,
                bytes: None,
                hint: None,
                events: Vec::new(),
            },
        };
        a.info(match run.role {
            Role::Router => "开始分派任务",
            Role::Verifier => "开始验证结果",
            Role::Child => "准备启动子任务",
            _ if component == "resume" => "准备恢复原会话",
            _ => "准备执行任务",
        });
        a
    }
    pub fn was_stopped(&self) -> bool {
        self.stopped
    }
    pub fn attempt_id(&self) -> &str {
        &self.report.diagnostic_id
    }
    pub fn diagnostic_id(&self) -> Option<&str> {
        self.report.code.map(|_| self.report.diagnostic_id.as_str())
    }
    pub fn started(&mut self) {
        self.launched = true;
        self.info(if self.native {
            "OMP 已启动"
        } else {
            "进程已启动"
        });
    }
    pub fn stop(&mut self) {
        self.stopped = true;
    }
    pub fn exit_code(&mut self, code: Option<i64>) {
        self.report.exit_code = code;
    }
    pub fn response(&mut self, bytes: usize) {
        self.report.bytes = Some(bytes);
        self.info(if bytes > 0 {
            "已收到返回内容，进程退出码 0"
        } else {
            "进程退出码 0"
        });
    }
    pub fn hint(&mut self, hint: Option<Hint>) {
        self.report.hint = hint;
    }
    pub fn io(&mut self, code: Code, e: &io::Error) {
        if self.report.code.is_none() {
            self.report.os_error = e.raw_os_error();
            self.fail(if code == Code::Start {
                match e.kind() {
                    io::ErrorKind::NotFound => Code::NotFound,
                    io::ErrorKind::PermissionDenied => Code::AccessDenied,
                    _ => code,
                }
            } else {
                code
            });
        }
    }
    pub fn invalid_json(&mut self, err: &serde_json::Error, bytes: &[u8]) {
        // serde_json::Error may quote arbitrary values or keys. It is never logged.
        self.report.line = Some(err.line());
        self.report.column = Some(err.column());
        let code = if !err.is_data() {
            Code::InvalidJson
        } else if self.report.component == "router" {
            match serde_json::from_slice::<serde_json::Value>(bytes) {
                Ok(serde_json::Value::Object(o)) if !o.contains_key("action") => {
                    Code::MissingAction
                }
                Ok(serde_json::Value::Object(o)) if !o.contains_key("reason") => {
                    Code::MissingReason
                }
                _ => Code::InvalidResult,
            }
        } else {
            Code::InvalidResult
        };
        self.fail(code);
    }
    fn event(&mut self, level: &str, name: &str, message: String) {
        let r = &mut self.report;
        let (time, elapsed) = if name == "failed" {
            (r.time_ms, r.elapsed_ms)
        } else {
            (now_ms(), self.start.elapsed().as_millis() as u64)
        };
        emit(json!({
          "timeMs":time,"ticketId":self.ticket,"diagnosticId":r.diagnostic_id,"component":r.component,"stage":r.stage,
          "event":name,"level":level,"message":message,"code":r.code,"elapsedMs":elapsed,
          "exitCode":r.exit_code,"osError":r.os_error,"line":r.line,"column":r.column,"bytes":r.bytes,"hint":r.hint,
        }));
        if r.events.len() < 5 {
            r.events.push(Event {
                time_ms: time,
                level: level.into(),
                message,
            });
        }
    }
    pub fn info(&mut self, message: &'static str) {
        self.event("INFO", "progress", message.into())
    }
    pub fn fail(&mut self, code: Code) {
        if self.report.code.is_some() || self.stopped {
            return;
        }
        self.report.code = Some(code);
        self.report.elapsed_ms = self.start.elapsed().as_millis() as u64;
        self.report.time_ms = now_ms();
    }
    // The first process error and the handoff outcome can both matter.
    pub fn outcome(&mut self, code: Code) {
        // If the extension exits after a rejected image handoff, keep its
        // numeric exit code but report the actionable cause of the rejection.
        if matches!(code, Code::ImageInput | Code::ImageFile)
            && self.report.code == Some(Code::Exit)
        {
            self.report.code = None;
        }
        self.outcome = Some(code);
        self.fail(code);
    }
    pub fn summary(&self) -> &str {
        match self.report.code {
            Some(Code::NotFound) if self.native => "没找到 OMP",
            Some(Code::NotFound) => "没找到启动程序",
            Some(Code::Start | Code::AccessDenied) => "程序启动失败",
            Some(Code::Directory) => "工作目录不可用",
            Some(Code::SessionConfig) => "会话配置不可用",
            Some(Code::Timeout) if self.report.component == "router" => "分派超时",
            Some(Code::Timeout) => "验证超时",
            Some(Code::Unconfirmed) => "无法确认进程是否退出",
            Some(Code::NoClaim) => "会话未连接",
            Some(Code::ImageInput) => "OMP 未能接收图片",
            Some(Code::ImageFile) => "任务图片无法读取",
            Some(Code::Reply) => "回复未确认送达",
            Some(Code::Save) => "会话未能保存",
            _ => match self.report.component.as_str() {
                "router" => "分派失败",
                "verifier" => "验证失败",
                "resume" => "恢复会话失败",
                "child" => "子任务失败",
                _ => "执行中断",
            },
        }
    }

    /// Build display text once. The same safe projection is used for the
    /// on-disk event, the authenticated details request and clipboard output.
    fn describe(&self, code: Code) -> (String, String, String) {
        use Code::*;
        let r = &self.report;
        let name = if self.native { " OMP" } else { "程序" };
        let stage = &r.stage;
        let result: &str = if r.component == "router" {
            "分派结果"
        } else {
            "验证结果"
        };
        let (reason, next, detail) = match code {
            Directory => (
                "工作目录已变更或无法访问".into(),
                "请检查任务目录是否仍然存在。",
                "working directory unavailable".into(),
            ),
            SessionConfig => (
                "无法加载 independent.yml".into(),
                "请检查扩展旁的配置文件是否完整，必要时重新解压工作台。",
                if r.os_error.is_some() {
                    "cannot read independent.yml"
                } else {
                    "invalid independent.yml"
                }
                .into(),
            ),
            Start | NotFound | AccessDenied => {
                let why = match code {
                    NotFound if self.native => "找不到 OMP 启动文件".to_owned(),
                    NotFound => "找不到启动程序".to_owned(),
                    AccessDenied => format!("没有权限启动{name}"),
                    _ => format!("无法启动{name}"),
                };
                (
                    why,
                    "检查启动配置中的程序路径及访问权限。",
                    r.os_error
                        .map(|v| format!("process start failed (os error {v})"))
                        .unwrap_or_else(|| "进程未能启动".into()),
                )
            }
            Timeout => (
                format!("{stage}超时"),
                "检查模型或服务连接，确认是否正常响应。",
                "timed out after 90s".into(),
            ),
            Input | Output => (
                format!("{stage}时通信中断"),
                "检查程序是否提前退出。",
                if code == Input {
                    "写入请求失败"
                } else {
                    "读取结果失败"
                }
                .into(),
            ),
            TooLarge => (
                format!("{result}过长"),
                "请让程序只返回约定格式的结果。",
                "response exceeded size limit".into(),
            ),
            Exit => {
                let what = if self.native {
                    format!("OMP 在{stage}时退出")
                } else {
                    format!("{stage}进程退出")
                };
                let reason = match r.exit_code {
                    Some(n) => format!("{what}，退出码 {n}"),
                    None => format!("{what}，未取得退出码"),
                };
                let detail = r
                    .exit_code
                    .map(|v| format!("process exited with code {v}"))
                    .unwrap_or_else(|| "process exited without an exit code".into());
                (reason, "请检查该程序的运行配置。", detail)
            }
            NoOutput => (
                format!("没有收到{result}"),
                "程序已退出，但没有返回内容。请检查输出设置。",
                "empty response".into(),
            ),
            InvalidJson | InvalidResult | MissingAction | MissingReason => {
                let (reason, msg) = match code {
                    MissingAction => (
                        format!("{result}缺少 action 字段"),
                        "missing field `action`",
                    ),
                    MissingReason => (
                        format!("{result}缺少 reason 字段"),
                        "missing field `reason`",
                    ),
                    InvalidJson => (format!("{result}不是有效的 JSON"), "invalid JSON"),
                    _ => (format!("{result}格式不符"), "unexpected response schema"),
                };
                let detail = match (r.line, r.column) {
                    (Some(l), Some(c)) => format!("{msg} at line {l} column {c}"),
                    _ => msg.into(),
                };
                (reason, "请检查返回的 JSON 是否符合约定。", detail)
            }
            BadReason => (
                "分派说明为空或过长".into(),
                "请检查分派结果里的 reason 字段。",
                "invalid `reason` length".into(),
            ),
            Disallowed => (
                "分派请求超出任务范围".into(),
                "请核对任务允许执行的操作。",
                "action is outside the allowed scope".into(),
            ),
            Unconfirmed => (
                "无法确认进程是否退出".into(),
                "请检查进程状态，暂时不要重复启动任务。",
                "process exit not confirmed".into(),
            ),
            NoDelivery => (
                "会话退出前没有报告结果".into(),
                "请先检查已完成的工作。",
                "session ended without delivery".into(),
            ),
            ImageInput => (
                "当前 OMP 扩展或模型不支持图片".into(),
                "请使用同版本的 workbench.ts 和支持看图的模型，再提交图文任务。",
                "board worker did not confirm image input".into(),
            ),
            ImageFile => (
                "本机任务图片缺失或解密失败".into(),
                "请核对当前 Windows 账户及图片文件，或重新粘贴图片。",
                "encrypted task image unavailable".into(),
            ),
            NoClaim => (
                "会话没有接到任务".into(),
                "请检查 OMP 启动配置和会话状态。",
                "worker did not claim task".into(),
            ),
            Resume => (
                "原会话未能恢复".into(),
                "请核对原会话、目录和启动配置。",
                "session handoff not confirmed".into(),
            ),
            Reply => (
                "无法确认回复是否送达".into(),
                "请先检查原会话，避免重复发送。",
                "reply delivery not confirmed".into(),
            ),
            Save => (
                "会话未能保存".into(),
                "请先检查原会话和项目目录。",
                "checkpoint not confirmed".into(),
            ),
            ChildNoResult => (
                "子任务退出前没有返回结果".into(),
                "请检查子任务的执行情况。",
                "child result missing".into(),
            ),
            Verification => (
                "验证报告未通过检查".into(),
                "请核对任务详情中的验证依据和测试结果。",
                "verification report rejected".into(),
            ),
            Database => (
                "无法保存运行结果".into(),
                "请检查本机磁盘空间和数据库状态。",
                "database write failed".into(),
            ),
        };
        let mut tip = next.to_owned();
        if let Some(hint) = r.hint
            && matches!(code, Exit | NoOutput | Input | Output | InvalidJson)
        {
            tip = format!("检测到{}提示。{}", hint.clue(), hint.next());
        }
        if r.component == "router" {
            tip = format!("本次尚未开始执行。{tip}");
        } else if self.unconfirmed {
            tip = "无法确认进程是否退出。请先检查进程状态，避免重复启动。".to_owned();
        } else if !self.launched {
            tip = format!("本次未启动进程。{tip}");
        } else if let Some(outcome) = self.outcome {
            tip = match outcome {
                NoClaim => format!("会话没有接到任务。{tip}"),
                ImageInput => "请使用同版本的工作台扩展和支持看图的模型。".into(),
                ImageFile => "任务图片无法解密，请核对原 Windows 账户和文件。".into(),
                Resume => "未确认原会话接到任务。请检查会话和工作目录。".to_owned(),
                Reply => "未确认回复是否送达。请先查看原会话，避免重复发送。".to_owned(),
                Save => "会话未能保存。请检查原会话和项目目录。".to_owned(),
                _ => tip,
            };
        } else if self.launched
            && r.component != "verifier"
            && matches!(code, Exit | NoDelivery | Input | Output)
        {
            tip = "程序可能已经修改文件。请先检查结果，再决定是否重试。".to_string();
        }
        (reason, tip, detail)
    }

    pub fn settle(&mut self, db: &Connection) -> super::store::Result<()> {
        if self.stopped {
            self.event("INFO", "stopped", "已按要求停止".into());
            return Ok(());
        }
        let Some(code) = self.report.code else {
            self.event("INFO", "finished", "本次进程已结束".into());
            return Ok(());
        };
        self.report.summary = self.summary().into();
        let (reason, next, detail) = self.describe(code);
        self.report.reason = reason;
        self.report.next = next;
        self.event("ERROR", "failed", detail);
        if let Some(h) = self.report.hint {
            self.info(h.clue());
        }
        if !self.launched {
            self.info("未创建子进程");
        } else if matches!(
            code,
            Code::Timeout | Code::TooLarge | Code::Input | Code::Output
        ) {
            self.info(if self.unconfirmed {
                "进程是否已退出尚不确定"
            } else {
                "进程已退出"
            });
        }
        let r = &self.report;
        // The diagnostic ID is unrelated to the credential in runs.token.
        db.execute(
            "INSERT INTO run_diagnostics(ticket_id,ticket_revision,diagnostic_id,summary,report)
            SELECT id,revision,?2,?3,?4 FROM tickets WHERE id=?1",
            params![
                self.ticket,
                r.diagnostic_id,
                r.summary,
                serde_json::to_string(r).expect("safe report")
            ],
        )?;
        Ok(())
    }
    pub fn store_error(&mut self) {
        if let Some(code) = self.report.code
            && !self.stopped
            && self.report.reason.is_empty()
        {
            let (_, _, detail) = self.describe(code);
            self.event("ERROR", "failed", detail);
        } else if self.report.code.is_none() {
            self.fail(Code::Database)
        }
        self.event("ERROR", "persistence_failed", "运行记录写入失败".into());
    }
    pub fn unconfirmed(&mut self) {
        self.unconfirmed = true;
        self.fail(Code::Unconfirmed)
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct History {
    attempts: Vec<Report>,
    legacy_stage: Option<&'static str>,
}

pub fn history(db: &Connection, ticket: &str) -> super::store::Result<History> {
    let state: String = db
        .query_row("SELECT state FROM tickets WHERE id=?1", [ticket], |r| {
            r.get(0)
        })
        .optional()?
        .ok_or(Failure::Missing)?;
    let mut query = db.prepare(
        "SELECT report FROM run_diagnostics WHERE ticket_id=?1 ORDER BY seq DESC LIMIT ?2",
    )?;
    let mut attempts = Vec::new();
    for row in query.query_map(params![ticket, MAX_ATTEMPTS as i64], |r| {
        r.get::<_, String>(0)
    })? {
        let report = serde_json::from_str(&row?).map_err(|_| Failure::Invalid)?;
        attempts.push(report);
    }
    let mut legacy_stage = None;
    if attempts.is_empty() && matches!(state.as_str(), "failed" | "unknown" | "review") {
        let role: Option<String> = db
            .query_row(
                "SELECT role FROM runs WHERE ticket_id=?1 ORDER BY rowid DESC LIMIT 1",
                [ticket],
                |r| r.get(0),
            )
            .optional()?;
        legacy_stage = match role.as_deref() {
            Some("router") => Some("分派"),
            Some("worker") => Some("执行"),
            Some("child") => Some("子任务"),
            Some("verifier") => Some("验证"),
            _ => None,
        };
    }
    Ok(History {
        attempts,
        legacy_stage,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_fixed_hints_survive() {
        assert_eq!(
            Hint::classify(b"token secret 401 unauthorized"),
            Some(Hint::Unauthorized)
        );
        assert_eq!(Hint::classify(b"raw prompt secret"), None);
    }
    #[test]
    fn rotation_keeps_four_bounded_files() {
        let folder = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let sink = LogFile {
            root: folder.clone(),
            base: "test".into(),
            limit: 10,
        };
        for n in 0..7 {
            sink.append(&format!("event-{n}")).unwrap()
        }
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 4);
        for i in 0..4 {
            assert_eq!(
                fs::read_to_string(sink.path(i)).unwrap().trim(),
                format!("event-{}", 6 - i)
            )
        }
        fs::remove_dir_all(folder).unwrap();
    }
}
