use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use std::{env, net::SocketAddr, time::Duration};

const PROTOCOL: u64 = 2;
const DEFAULT_ORIGIN: &str = "http://127.0.0.1:41741";

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Snapshot {
    #[serde(rename = "boardInstance")]
    pub instance: Option<String>,
    #[serde(default, rename = "orderRevision")]
    pub order_revision: i64,
    #[serde(rename = "occupiedHint")]
    pub occupied_hint: Option<i64>,
    pub views: Option<Views>,
    protocol: u64,
    pub tickets: Vec<Ticket>,
    #[serde(rename = "executionLimit")]
    pub execution_limit: Option<ExecutionLimit>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct ExecutionLimit {
    pub limit: u32,
    pub occupied: u32,
    pub uncertain: u32,
    pub revision: i64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Views {
    pub board: usize,
    pub archived: usize,
    pub trash: usize,
    pub dispatch: bool,
    pub next: Option<i64>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    pub location: String,
    pub moved_at: Option<i64>,
    pub trash_origin: Option<String>,
    pub running: u32,
    pub unknown: u32,
    pub can_reconcile: bool,
    pub can_cancel: bool,
    #[serde(default)]
    pub first_start: bool,
    pub blocked: Option<String>,
    pub resume_blocked: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    pub id: String,
    pub session_id: String,
    pub status: String,
    pub saved_at: Option<i64>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Terminal {
    pub instance: String,
    pub viewing: bool,
    pub can_save: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Delivery {
    #[serde(default)]
    pub kind: String,
    pub id: i64,
    pub submitted: Option<i64>,
    pub summary: Option<String>,
    pub decision: Option<String>,
    pub feedback: Option<String>,
    pub needs_check: bool,
    pub blocked: Option<String>,
    pub verified: bool,
    pub basis: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct ToolSample {
    pub role: String,
    pub running: bool,
    pub source: String,
    pub limited: bool,
    pub approval: String,
    pub tools: Option<Vec<String>>,
    pub sampled: Option<i64>,
    pub activity: Option<String>,
    pub request: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct QueuePosition {
    #[serde(default, rename = "heldHead")]
    pub held_head: Option<i64>,
    pub pos: i64,
    pub mode: String,
    pub finished: Option<i64>,
    pub next: bool,
    #[serde(default)]
    pub inspecting: bool,
    #[serde(default, rename = "upNext")]
    pub up_next: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Ticket {
    #[serde(default, rename = "displayTitle")]
    pub display_title: Option<String>,
    #[serde(default, rename = "displayGoal")]
    pub display_goal: Option<String>,
    pub queue: Option<QueuePosition>,
    pub clarification: Option<String>,
    #[serde(default, rename = "queuedSessions")]
    pub queued_sessions: usize,
    pub reopen: Option<String>,
    pub delivery: Option<Delivery>,
    #[serde(rename = "errorSummary")]
    pub error_summary: Option<String>,
    #[serde(default, rename = "currentError")]
    pub current_error: bool,
    pub saved: Option<Saved>,
    pub card: Option<Card>,
    #[serde(rename = "workingDirectory")]
    pub working_directory: Option<String>,
    pub instruction: Option<String>,
    pub id: String,
    pub title: String,
    pub text: String,
    pub state: String,
    pub revision: u64,
    pub tags: Vec<String>,
    #[serde(rename = "tagsRevision")]
    pub tags_revision: Option<i64>,
    pub paused: Option<bool>,
    pub scope: Option<String>,
    pub execution: Option<String>,
    pub waiting: Option<String>,
    pub sessions: Vec<Session>,
    pub verification: Option<Verification>,
    #[serde(rename = "decisionRevision")]
    pub decision_revision: Option<u64>,
    #[serde(default)]
    pub decisions: Vec<Decision>,
    #[serde(default)]
    pub children: Vec<ChildWork>,
    #[serde(rename = "projectId")]
    pub project_id: Option<String>,
    #[serde(default, rename = "resourceClaims")]
    pub resource_claims: Vec<ResourceClaim>,
    #[serde(rename = "deploymentReview")]
    pub deployment_review: Option<DeploymentReview>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeploymentReview {
    pub deadline_ms: i64,
    pub reviewed_at_ms: Option<i64>,
    pub state: String,
}

impl DeploymentReview {
    pub fn label(&self) -> Option<String> {
        let (caption, time) = match self.state.as_str() {
            "pending" => ("计划复查", self.deadline_ms),
            "still_waiting" => ("复查时仍在等待部署", self.reviewed_at_ms?),
            "satisfied" => ("复查已核对部署证据", self.reviewed_at_ms?),
            "retired" => return Some("旧复查点已失效".into()),
            _ => return None,
        };
        let time = chrono::DateTime::from_timestamp_millis(time)?.with_timezone(&chrono::Local);
        Some(format!("{caption} · {}", time.format("%m-%d %H:%M")))
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChildWork {
    pub id: String,
    pub request_id: String,
    pub objective: String,
    pub scope: String,
    pub decision_revision: u64,
    pub project_id: Option<String>,
    pub state: ChildWorkState,
    pub result: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ChildWorkState {
    Queued,
    Running,
    Reported,
    Completed,
    Stopped,
    #[serde(other)]
    Unknown,
}

impl ChildWorkState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Queued => "排队中",
            Self::Running => "执行中",
            Self::Reported => "已报告，等待退出",
            Self::Completed => "已完成",
            Self::Stopped => "已停止",
            Self::Unknown => "待核对",
        }
    }

    fn settled(self) -> bool {
        matches!(self, Self::Completed | Self::Stopped)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct ResourceClaim {
    pub namespace: String,
    pub key: String,
    pub uncertain: bool,
}

pub fn scope_label(scope: &str) -> Option<&'static str> {
    match scope {
        "manual" => Some("手动创建"),
        "agent" => Some("看板创建"),
        "research" => Some("仅调研"),
        "implement" => Some("实现并测试"),
        _ => None,
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Decision {
    pub subject: String,
    pub quote: String,
    pub session_id: String,
    pub node_id: String,
    pub revision: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Verification {
    pub basis: VerificationBasis,
    pub assigned: bool,
    pub assessment: Option<VerificationAssessment>,
    #[serde(default)]
    pub failed_cases: Vec<FailedCase>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VerificationBasis {
    pub integration: String,
    pub environment: String,
    pub deployment: String,
    pub assets: String,
    pub suite: String,
    pub decision_revision: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct FailedCase {
    pub id: String,
    pub details: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct VerificationAssessment {
    pub status: VerificationStatus,
    pub reason: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum VerificationStatus {
    Verified,
    ActionableFailure,
    Stale,
    Incomplete,
    Rejected,
    #[serde(other)]
    Unknown,
}

impl VerificationStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Verified => "独立测试通过",
            Self::ActionableFailure => "已确认缺陷",
            Self::Stale => "测试证据已失效",
            Self::Incomplete => "测试证据不足",
            Self::Rejected => "报告未获采纳",
            Self::Unknown => "待核对测试报告",
        }
    }
}

impl Ticket {
    pub fn name(&self) -> &str {
        self.display_title
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.title)
    }
    pub fn card_text(&self) -> String {
        let concise = |raw: &str| {
            let text = raw
                .lines()
                .map(|l| {
                    l.trim()
                        .trim_start_matches(['#', '*', '-', '>', ' '])
                        .trim_end_matches('*')
                })
                .filter(|s| {
                    !s.is_empty()
                        && !s.starts_with("```")
                        && !matches!(*s, "总结" | "进展" | "结果" | "已完成" | "完成")
                })
                .take(3)
                .collect::<Vec<_>>()
                .join(" ");
            text.chars().take(240).collect::<String>()
        };
        let q = self.questions().min_by_key(|q| match q.kind.as_str() {
            "approval" => 0,
            "ask" => 1,
            _ => 2,
        });
        if !self.ended() {
            if let Some(q) = q {
                return q.summary.clone();
            }
            if self.current_error
                && let Some(err) = &self.error_summary
            {
                return err.clone();
            }
            if self.state == "clarify"
                && let Some(text) = &self.execution
            {
                return text.clone();
            }
        }
        if self.state == "delivered" {
            return self
                .delivery
                .as_ref()
                .and_then(|d| d.summary.as_deref())
                .map(concise)
                .unwrap_or_default();
        }
        if self.ended() {
            return String::new();
        }
        if self.state == "working" || self.state == "active" {
            if let Some(progress) = self
                .sessions
                .iter()
                .filter(|s| s.active)
                .filter_map(|s| s.waiting.as_deref().or(s.execution.as_deref()))
                .find(|v| !matches!(*v, "正在执行" | "OMP Worker 已关联" | ""))
            {
                return concise(progress);
            }
            if self
                .sessions
                .iter()
                .any(|s| s.active && s.execution.as_deref() == Some("正在执行"))
            {
                return String::new();
            }
        }
        if !matches!(
            self.state.as_str(),
            "queued" | "ready" | "routing" | "working" | "active"
        ) {
            return String::new();
        }
        if let Some(goal) = &self.display_goal {
            return goal.clone();
        }
        let raw = self.instruction.as_deref().unwrap_or(&self.text).trim();
        if raw == self.name() {
            return String::new();
        }
        // Preserve explicit limits even if the first two display lines would hide them.
        let limits: Vec<_> = raw
            .split(['。', '，', ',', ';', '；', '\n'])
            .map(str::trim)
            .filter(|line| {
                [
                    "只调研",
                    "不改",
                    "不要改",
                    "不要修改",
                    "不修改",
                    "不要提交",
                    "不提交",
                    "不发布",
                    "不要发布",
                    "不执行",
                    "禁止",
                    "只查",
                    "只读",
                    "先确认",
                ]
                .iter()
                .any(|word| line.contains(word))
            })
            .take(2)
            .collect();
        if !limits.is_empty() {
            let scope = limits.join("，");
            if !self.name().contains(&scope) {
                return concise(&scope);
            }
        }
        if raw.contains(self.name()) {
            let tail = raw
                .split_once(self.name())
                .unwrap()
                .1
                .trim_start_matches(['。', '，', ',', ' ', '.', '：', ':', '？', '?']);
            if !tail.is_empty() && !raw[..raw.find(self.name()).unwrap()].contains('不') {
                return concise(tail);
            }
        }
        concise(raw)
    }

    pub fn ended(&self) -> bool {
        self.queue.as_ref().is_some_and(|q| q.finished.is_some())
            || self.state == "stopped"
            || self.accepted()
    }
    pub fn deferred(&self) -> bool {
        self.queue.as_ref().is_some_and(|q| q.mode == "waiting")
    }
    pub fn accepted(&self) -> bool {
        self.state == "delivered"
            && self
                .delivery
                .as_ref()
                .is_some_and(|d| d.decision.as_deref() == Some("accept"))
    }
    pub fn can_add_session(&self) -> bool {
        !self.ended()
            && self.on_board()
            && self.scope.as_deref() == Some("agent")
            && self.working_directory.is_some()
            && self.paused != Some(true)
            && self.saved.is_none()
            && self
                .card
                .as_ref()
                .is_some_and(|c| c.unknown == 0 && !c.can_reconcile)
            && matches!(
                self.state.as_str(),
                "working"
                    | "delivered"
                    | "ready"
                    | "routing"
                    | "queued"
                    | "waiting_children"
                    | "waiting_deployment"
                    | "verifying"
                    | "verification_ready"
            )
    }

    /// Resolve only this row. A sibling's terminal, question or saved journal
    /// must never be substituted for a session picked by the owner.
    pub fn open_for(&self, s: &Session) -> Option<Action> {
        if !self.on_board()
            || self.queue.as_ref().is_some_and(|q| q.next)
            || (self.ended()
                && self
                    .card
                    .as_ref()
                    .is_some_and(|c| c.unknown > 0 || c.can_reconcile))
        {
            return None;
        }
        let action = if self.reopen.as_deref() == Some(&s.id) && (!s.active || !s.managed) {
            Action::Reopen {
                ticket: self.id.clone(),
                session: s.id.clone(),
                instance: s.instance.clone(),
                revision: self.revision,
                confirmed_digest: None,
                capacity: String::new(),
            }
        } else if s.active && self.can_stop() && self.saved.is_none() && s.questions.len() == 1 {
            let q = &s.questions[0];
            Action::Open {
                ticket: self.id.clone(),
                session: s.id.clone(),
                question: q.id.clone(),
                version: q.version,
            }
        } else if s.active
            && s.terminal.is_some()
            && (!self.ended()
                || self.accepted()
                || self.queue.as_ref().is_some_and(|q| q.inspecting))
            && self.saved.as_ref().is_none_or(|p| {
                p.session_id != s.id || matches!(p.status.as_str(), "saved" | "delivering")
            })
        {
            Action::Terminal {
                ticket: self.id.clone(),
                session: s.id.clone(),
                instance: s.instance.clone(),
                revision: self.revision,
                save: false,
            }
        } else {
            return None;
        };
        action.available_for(self).then_some(action)
    }

    pub fn conversation(&self) -> Option<Action> {
        if !self.on_board()
            || (self.state == "stopped" && self.reopen.is_none() && self.queue.is_none())
        {
            return None;
        }
        if let Some(ref id) = self.reopen {
            return self.open_for(self.sessions.iter().find(|s| &s.id == id)?);
        }
        let mut attached = self.sessions.iter().filter(|s| {
            s.terminal.is_some()
                && s.active
                && s.tools
                    .as_ref()
                    .is_some_and(|w| w.role == "worker" && w.running)
        });
        let session = attached.next()?;
        if attached.next().is_some() {
            return None;
        }
        self.open_for(session)
    }
    pub fn questions(&self) -> impl Iterator<Item = &Question> {
        self.sessions.iter().flat_map(|session| &session.questions)
    }

    pub fn held_head(&self) -> Option<i64> {
        self.queue.as_ref().and_then(|q| q.held_head)
    }
    pub fn has_reply(&self) -> bool {
        !self.ended()
            && self.state == "delivered"
            && self.delivery.as_ref().is_some_and(|d| d.decision.is_none())
    }
    pub fn reply_session(&self) -> Option<&Session> {
        if !self.has_reply()
            || !self
                .card
                .as_ref()
                .is_some_and(|c| c.running == 1 && c.unknown == 0)
        {
            return None;
        }
        let mut candidates = self.sessions.iter().filter(|s| {
            s.managed
                && s.tools
                    .as_ref()
                    .is_some_and(|t| t.role == "worker" && t.running)
        });
        let item = candidates.next()?;
        candidates.next().is_none().then_some(item)
    }
    pub fn lane(&self) -> usize {
        if let Some(pos) = &self.queue {
            if self.ended() {
                return 2;
            }
            if pos.mode != "normal" || matches!(self.state.as_str(), "queued" | "ready") {
                return 3;
            }
        }
        if self.queued_sessions > 0
            && self.held_head().is_none()
            && self.state == "delivered"
            && self.questions().next().is_none()
            && self
                .card
                .as_ref()
                .is_some_and(|c| !c.can_reconcile && c.unknown == 0)
            && self.paused != Some(true)
        {
            return 1;
        }
        if self.has_reply() {
            return 0;
        }
        if self.saved.as_ref().is_some_and(|p| {
            matches!(
                p.status.as_str(),
                "queued" | "opening" | "delivering" | "saving"
            )
        }) && !matches!(
            self.state.as_str(),
            "review" | "failed" | "unknown" | "stopped"
        ) {
            return 1;
        }
        if self
            .card
            .as_ref()
            .is_some_and(|c| c.can_reconcile || c.unknown > 0)
            || matches!(self.state.as_str(), "failed" | "review" | "unknown")
            || self.card.as_ref().is_some_and(|c| {
                c.first_start
                    || (self.paused == Some(true)
                        && c.resume_blocked.is_some()
                        && c.running == 0
                        && self.state == "queued")
            })
        {
            0
        } else if self.state == "stopped" {
            if self.card.as_ref().is_some_and(|c| c.running > 0) {
                1
            } else if !self.resource_claims.is_empty() || self.has_unsettled_children() {
                0
            } else {
                2
            }
        } else if self.state == "clarify" || self.questions().next().is_some() {
            0
        } else if self.accepted() {
            2
        } else if self.has_result() {
            if self.card.as_ref().is_some_and(|c| c.running > 0) {
                1
            } else {
                2
            }
        } else {
            1
        }
    }

    pub fn matches(&self, tags: &[String]) -> bool {
        tags.iter().all(|tag| self.tags.contains(tag))
    }

    pub fn on_board(&self) -> bool {
        self.card.as_ref().is_none_or(|c| c.location == "board")
    }
    pub fn can_stop(&self) -> bool {
        self.on_board() && !self.ended() && self.state != "delivered"
    }

    pub fn has_result(&self) -> bool {
        if self.state != "delivered" || self.has_unsettled_children() {
            return false;
        }
        match self.verification {
            Some(_) => self.verification_status() == Some(VerificationStatus::Verified),
            None => self.scope.as_deref() != Some("implement") || self.decision_revision.is_none(),
        }
    }

    fn has_unsettled_children(&self) -> bool {
        self.children.iter().any(|child| !child.state.settled())
    }

    fn verification_basis_changed(&self, verification: &Verification) -> bool {
        self.decision_revision
            .is_some_and(|revision| revision != verification.basis.decision_revision)
    }

    pub fn verification_status(&self) -> Option<VerificationStatus> {
        let verification = self.verification.as_ref()?;
        if self.verification_basis_changed(verification) {
            Some(VerificationStatus::Stale)
        } else {
            let status = verification.assessment.as_ref()?.status;
            if !verification.assigned
                && matches!(
                    status,
                    VerificationStatus::Verified | VerificationStatus::ActionableFailure
                )
            {
                Some(VerificationStatus::Unknown)
            } else {
                Some(status)
            }
        }
    }

    pub fn verification_reason<'a>(&self, verification: &'a Verification) -> Option<&'a str> {
        if self.verification_basis_changed(verification) {
            return Some("要求已更新，请重新测试");
        }
        if !verification.assigned
            && verification.assessment.as_ref().is_some_and(|assessment| {
                matches!(
                    assessment.status,
                    VerificationStatus::Verified | VerificationStatus::ActionableFailure
                )
            })
        {
            return Some("未确认报告来自已分派的独立测试会话");
        }
        let reason = verification.assessment.as_ref()?.reason.as_deref()?;
        Some(match reason {
            "basisChanged" => "验证依据已更新，请按新依据复测",
            "targetMismatch" => "实际测试版本与指定版本不一致",
            "missingVersion" => "缺少实际测试版本",
            "missingObservation" => "缺少测试前或测试后的版本观察",
            "noCases" => "报告未包含已执行的用例",
            "invalidCaseId" => "用例标识缺失或重复",
            "ownerFinished" => "本轮已结束，验证未完成",
            "inconclusiveCase" => "至少一个用例没有得到明确结果",
            "unassignedReporter" => "报告来自未经分派的执行会话",
            "noIndependentVerifier" => "缺少独立测试会话",
            other => other,
        })
    }

    pub fn can_discuss(&self) -> bool {
        self.on_board()
            && self.state == "clarify"
            && self.scope.as_deref() == Some("agent")
            && self.clarification.as_deref() == Some("question")
            && self.paused == Some(false)
            && self.questions().next().is_none()
            && self.saved.is_none()
            && self
                .card
                .as_ref()
                .is_some_and(|c| c.running == 0 && c.unknown == 0 && !c.can_reconcile)
    }
    pub fn execution_gate(&self) -> Option<bool> {
        if self.state == "delivered" && self.on_board() && self.paused == Some(true) {
            return Some(true);
        }
        if self.can_stop()
            && matches!(
                self.scope.as_deref(),
                Some("research" | "implement" | "agent")
            )
        {
            self.paused
        } else {
            None
        }
    }

    pub fn scope_label(&self) -> Option<&'static str> {
        self.scope.as_deref().and_then(scope_label)
    }

    pub fn has_failure(&self) -> bool {
        self.state == "failed" || self.current_error
    }

    fn resource_wait(&self) -> Option<&str> {
        self.waiting.as_deref().filter(|reason| {
            matches!(
                *reason,
                "等待集成环境空闲" | "等待测试环境空闲" | "等待工作目录空闲"
            )
        })
    }

    /// The persisted waiting text can outlive the configuration that produced it.
    /// Use live state for the card and keep explanations in the detail pane.
    pub fn headline(&self, dispatch: bool) -> &str {
        if let Some(pos) = &self.queue {
            if pos.next {
                if self
                    .card
                    .as_ref()
                    .is_some_and(|c| c.can_reconcile || c.unknown > 0)
                {
                    return "新要求待处理 · 请检查占用";
                }
                return "新要求已排队";
            }
            if self.ended() {
                if self
                    .card
                    .as_ref()
                    .is_some_and(|c| c.unknown > 0 || c.can_reconcile)
                {
                    return "已结束 · 请检查占用";
                }
                if pos.inspecting {
                    return "已完成";
                }
                if self.card.as_ref().is_some_and(|c| c.running > 0) {
                    return "已结束 · 收尾中";
                }
                return "已完成";
            }
            if self.deferred() {
                if self
                    .card
                    .as_ref()
                    .is_some_and(|c| c.can_reconcile || c.unknown > 0)
                {
                    return "待我处理 · 请检查占用";
                }
                if self.has_failure() {
                    return "待我处理 · 查看错误";
                }
                return "待我处理 · 不自动执行";
            }
            if self.lane() == 3 {
                if self.needs_config(dispatch) {
                    return "请配置 OMP";
                }
                if self.paused == Some(true) {
                    return "暂不执行";
                }
                if self.card.as_ref().is_some_and(|c| c.running > 0) {
                    return if pos.mode == "manual" {
                        "收尾中 · 暂不执行"
                    } else {
                        "收尾中 · 自动排队"
                    };
                }
                if pos.mode == "manual" {
                    return "暂不执行";
                }
                if pos.up_next {
                    return "下一项";
                }
                return self.resource_wait().unwrap_or("自动排队");
            }
            if self.saved.as_ref().is_some_and(|s| s.status == "saved") {
                return "等你回复";
            }
        }
        if self.queued_sessions > 0
            && self.held_head().is_none()
            && self.state == "delivered"
            && self
                .card
                .as_ref()
                .is_some_and(|c| !c.can_reconcile && c.unknown == 0)
        {
            if self.paused == Some(true) {
                return "新会话已暂缓";
            }
            return if self.card.as_ref().is_some_and(|c| c.running > 0) {
                "等本轮退出后继续"
            } else {
                "新会话排队中"
            };
        }
        if self.has_reply() {
            if self
                .card
                .as_ref()
                .is_some_and(|c| c.unknown > 0 || c.can_reconcile)
            {
                return "上次操作待核对";
            }
            if self
                .delivery
                .as_ref()
                .is_some_and(|d| d.submitted.is_none())
            {
                return "已有结果";
            }
            if self.held_head().is_some() {
                return "有新回复 · 下一项未启动";
            }
            if self
                .delivery
                .as_ref()
                .is_some_and(|a| a.kind == "external_chat")
            {
                return "会话已在外部更新";
            }
            return "等你查看";
        }
        if self.state == "delivered"
            && self
                .delivery
                .as_ref()
                .is_some_and(|d| d.decision.as_deref() == Some("accept"))
        {
            return "已完成";
        }
        if self.current_error
            && self.state != "unknown"
            && let Some(summary) = self.error_summary.as_deref()
        {
            return summary;
        }
        let running = self.card.as_ref().is_some_and(|c| c.running > 0);
        if let Some(c) = &self.card {
            if c.unknown > 0 {
                return "进程是否退出尚不确定";
            }
            if c.can_reconcile {
                return if self
                    .resource_claims
                    .iter()
                    .all(|r| r.namespace == "worktree")
                {
                    "请检查文件改动"
                } else {
                    "请检查资源占用"
                };
            }
        }
        if self.state == "stopped" {
            if running {
                return "正在停止";
            }
            if self.has_unsettled_children() {
                return "子任务结果待确认";
            }
            if !self.resource_claims.is_empty() {
                return "资源尚未释放";
            }
            return "已叫停";
        }
        if self.has_result() {
            return "已回复";
        }
        if let Some(saved) = &self.saved {
            return match saved.status.as_str() {
                "saving" => "正在保存会话",
                "saved" if running => "等你在原会话回复",
                "saved" => "等你回复 · 已释放名额",
                "delivering" => "正在确认回复是否送达",
                _ => "正在恢复会话",
            };
        }
        if self.questions().next().is_some() {
            if !self
                .sessions
                .iter()
                .any(|s| s.active && !s.questions.is_empty())
            {
                return "有未答问题，会话已断开";
            }
            return if self.questions().any(|q| q.kind == "approval") {
                "等你审批"
            } else {
                "等你回复"
            };
        }
        if matches!(self.state.as_str(), "unknown" | "failed" | "review") {
            return match self.state.as_str() {
                "failed" => "执行失败",
                "unknown" => "会话已退出，请检查结果",
                _ if self.verification.is_some() => self.execution(),
                _ => "请检查任务",
            };
        }
        if self.execution_gate() == Some(true) {
            if running {
                return "本轮仍在运行，后续已暂停";
            }
            if !dispatch {
                return "未启动，需配置 OMP";
            }
            if self
                .card
                .as_ref()
                .is_some_and(|c| c.resume_blocked.is_some())
            {
                return "配置已变，请检查";
            }
            if self.card.as_ref().is_some_and(|c| c.first_start) {
                return "等待你开始";
            }
            return "已暂停";
        }
        match self.state.as_str() {
            "clarify" => match self.clarification.as_deref() {
                Some("question") => "等你回复",
                Some("configuration") => "请检查启动配置",
                Some("extension") => "请检查 OMP 扩展",
                _ => "请核对分派记录",
            },
            "queued" | "ready" if !dispatch => "自动执行未开启",
            "queued" | "ready" => self.resource_wait().unwrap_or("排队中"),
            "routing" => "正在安排任务",
            "working" => "运行中",
            "active" => "跟进中",
            "waiting_children" => "等待子任务完成",
            "waiting_deployment" => "等待部署",
            "verification_ready" => self.resource_wait().unwrap_or("等待测试"),
            "verifying" => "测试中",
            _ => self.execution(),
        }
    }

    pub fn needs_config(&self, dispatch: bool) -> bool {
        self.on_board()
            && matches!(self.state.as_str(), "queued" | "ready")
            && (!dispatch
                || self
                    .card
                    .as_ref()
                    .is_some_and(|c| c.resume_blocked.is_some()))
    }
    pub fn waiting_reason(&self) -> Option<&str> {
        self.waiting
            .as_deref()
            .filter(|text| !text.is_empty())
            .or(match self.state.as_str() {
                "waiting_children" => Some("子任务汇合"),
                "waiting_deployment" => Some("约定版本部署"),
                _ => None,
            })
    }

    pub fn execution(&self) -> &str {
        if self.state == "review" && self.verification.is_none() {
            return "需要核对";
        }
        if let Some(c) = &self.card {
            if c.unknown > 0 {
                return "执行未确认退出，名额保留";
            }
            if self.state == "stopped" && c.running > 0 {
                return "正在停止";
            }
            if c.can_reconcile {
                return "工作占用待核对";
            }
            if self.state == "stopped" {
                return if self.has_unsettled_children() {
                    "子工作待核对"
                } else {
                    "已叫停"
                };
            }
            if self.state == "delivered" && c.running > 0 {
                return "已回复";
            }
        }
        match self.state.as_str() {
            "waiting_children" => return "子任务协作",
            "waiting_deployment" => return "集成待验证",
            "verification_ready" => return "等待独立测试",
            "verifying" => return "独立测试中",
            "review" => {
                return self
                    .verification_status()
                    .map_or("测试结果待核对", VerificationStatus::label);
            }
            "delivered" if self.has_unsettled_children() => {
                return "子任务尚待核对";
            }
            "delivered" if self.verification.is_some() || !self.has_result() => {
                return self
                    .verification_status()
                    .map_or("等待独立验证", VerificationStatus::label);
            }
            _ => {}
        }
        self.execution
            .as_deref()
            .filter(|text| !text.is_empty())
            .unwrap_or(match self.state.as_str() {
                "queued" => "待分派",
                "routing" => "分派中",
                "ready" => "待执行",
                "working" => "执行中",
                "active" => "跟进中",
                "clarify" => "待明确委托",
                "failed" => "执行失败，待核对",
                "delivered" => "已回复",
                "stopped" => "已记录停令",
                _ => "待核对",
            })
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Session {
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub instance: String,
    pub tools: Option<ToolSample>,
    pub terminal: Option<Terminal>,
    #[serde(rename = "waitingSince")]
    pub waiting_since: Option<i64>,
    pub id: String,
    pub active: bool,
    pub cwd: String,
    pub managed: bool,
    pub execution: Option<String>,
    pub waiting: Option<String>,
    pub questions: Vec<Question>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Question {
    pub id: String,
    pub version: u64,
    pub summary: String,
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Queue {
        ticket: String,
        revision: u64,
        op: &'static str,
        body: serde_json::Value,
    },
    Review {
        ticket: String,
        revision: u64,
        operation: &'static str,
        body: serde_json::Value,
    },
    Reopen {
        confirmed_digest: Option<String>,
        capacity: String,
        ticket: String,
        session: String,
        instance: String,
        revision: u64,
    },
    Terminal {
        ticket: String,
        session: String,
        instance: String,
        revision: u64,
        save: bool,
    },
    Open {
        ticket: String,
        session: String,
        question: String,
        version: u64,
    },
    Move {
        ticket: String,
        revision: u64,
        event: String,
        action: &'static str,
    },
    Reconcile {
        ticket: String,
        revision: u64,
        evidence: String,
    },
    Resume {
        ticket: String,
        revision: u64,
    },
    SetTags {
        ticket: String,
        tags: Vec<String>,
        revision: i64,
    },
    SetExecutionLimit {
        limit: u32,
        revision: i64,
    },
}

impl Action {
    pub fn ticket(&self) -> Option<&str> {
        match self {
            Self::Queue { ticket, .. }
            | Self::Review { ticket, .. }
            | Self::Reopen { ticket, .. }
            | Self::Terminal { ticket, .. }
            | Self::Open { ticket, .. }
            | Self::Move { ticket, .. }
            | Self::Reconcile { ticket, .. }
            | Self::Resume { ticket, .. }
            | Self::SetTags { ticket, .. } => Some(ticket),
            Self::SetExecutionLimit { .. } => None,
        }
    }

    pub fn available(&self, snapshot: &Snapshot) -> bool {
        match self {
            Self::SetExecutionLimit { limit, revision } => {
                snapshot.execution_limit.as_ref().is_some_and(|current| {
                    *limit > 0 && *limit != current.limit && *revision == current.revision
                })
            }
            _ => snapshot
                .tickets
                .iter()
                .any(|ticket| self.available_for(ticket)),
        }
    }

    pub fn available_for(&self, ticket: &Ticket) -> bool {
        if self.ticket() != Some(ticket.id.as_str()) {
            return false;
        }
        match self {
            Self::Queue { revision, .. } => ticket.on_board() && ticket.revision == *revision,
            Self::Review {
                revision,
                operation,
                ..
            } => {
                ticket.on_board()
                    && ticket.revision == *revision
                    && (if *operation == "discuss" {
                        ticket.can_discuss()
                    } else if *operation == "withdraw" {
                        ticket.queued_sessions > 0
                    } else if *operation == "recheck" {
                        ticket.card.as_ref().is_some_and(|c| c.unknown > 0)
                    } else if *operation == "retry" {
                        matches!(
                            ticket.state.as_str(),
                            "review" | "failed" | "clarify" | "queued"
                        )
                    } else {
                        ticket.has_reply()
                    })
            }
            Self::Reopen {
                session,
                instance,
                revision,
                ..
            } => {
                *revision == ticket.revision
                    && ticket.on_board()
                    && ticket.reopen.as_ref() == Some(session)
                    && ticket.sessions.iter().any(|s| {
                        s.id == *session && s.instance == *instance && (!s.active || !s.managed)
                    })
            }
            Self::Terminal {
                session,
                instance,
                revision,
                save,
                ..
            } => {
                ticket.revision == *revision
                    && ticket.on_board()
                    && ticket.sessions.iter().any(|s| {
                        s.active
                            && s.id == *session
                            && s.terminal
                                .as_ref()
                                .is_some_and(|t| t.instance == *instance && (!save || t.can_save))
                    })
            }
            Self::Open {
                session,
                question,
                version,
                ..
            } => {
                ticket.can_stop()
                    && ticket.sessions.iter().any(|entry| {
                        entry.active
                            && entry.id == *session
                            && entry.questions.iter().any(|candidate| {
                                candidate.id == *question && candidate.version == *version
                            })
                    })
            }
            Self::Move {
                revision, action, ..
            } => {
                ticket.revision == *revision
                    && ticket.card.as_ref().is_some_and(|c| match *action {
                        "restore" => c.location != "board",
                        "archive" => c.location == "board" && c.blocked.is_none(),
                        "trash" => c.location != "trash" && c.blocked.is_none(),
                        "cancel" => c.can_cancel,
                        _ => false,
                    })
            }
            Self::Reconcile {
                revision, evidence, ..
            } => {
                ticket.revision == *revision
                    && !evidence.trim().is_empty()
                    && ticket.card.as_ref().is_some_and(|c| c.can_reconcile)
            }
            Self::Resume { revision, .. } => {
                ticket.execution_gate() == Some(true) && ticket.revision == *revision
            }
            Self::SetTags { tags, revision, .. } => {
                ticket.on_board() && ticket.tags_revision == Some(*revision) && ticket.tags != *tags
            }
            Self::SetExecutionLimit { .. } => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    Configuration(&'static str),
    Offline,
    Permission,
    Protocol,
    Stale,
    Rejected,
}

impl Problem {
    pub fn message(self) -> &'static str {
        match self {
            Self::Configuration(message) => message,
            Self::Offline => "后台已断开",
            Self::Permission => "无法验证后台连接",
            Self::Protocol => "请检查工作台版本",
            Self::Stale => "任务已更新，请重试",
            Self::Rejected => "操作失败，请重试",
        }
    }

    fn from_http(code: u16) -> Result<(), Self> {
        match code {
            200..=299 => Ok(()),
            401 | 403 => Err(Self::Permission),
            409 => Err(Self::Stale),
            415 => Err(Self::Configuration(
                "图片无法读取。请移除后重新添加，或检查工作台账户。",
            )),
            406 => Err(Self::Configuration(
                "外部委托不支持附图，请从「新建任务」单独提交。",
            )),
            426 => Err(Self::Protocol),
            _ => Err(Self::Rejected),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenResult {
    diagnostic: Option<Box<crate::diagnostics::Report>>,
    status: OpenStatus,
    session_id: String,
    reason: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum OpenStatus {
    Attached,
    Unavailable,
}

#[derive(Debug)]
pub enum ActionResult {
    OpenError(Box<crate::diagnostics::Report>),
    Capacity(String, u64, u64),
    Unconfirmed,
    Terminal(bool),
    Restored,
    ConfirmHistory(String, String),
    Saving,
    Moved {
        location: String,
        revision: u64,
    },
    Attached,
    Unavailable {
        session: String,
        reason: Option<String>,
    },
    SettingsApplied,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OpenRequest<'a> {
    session_id: &'a str,
    version: u64,
}

#[derive(Serialize)]
struct ExecutionGateRequest {
    paused: bool,
    revision: u64,
}

#[derive(Serialize)]
struct TagsRequest<'a> {
    tags: &'a [String],
    revision: i64,
}

#[derive(Serialize)]
struct ExecutionLimitRequest {
    limit: u32,
    revision: i64,
}

#[derive(Clone)]
pub struct Client {
    agent: ureq::Agent,
    origin: String,
    authorization: String,
}

#[derive(Clone, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    #[serde(default)]
    pub config_stamp: String,
    #[serde(default)]
    pub idle_minutes: u32,
    #[serde(skip)]
    pub remembered: bool,
    pub launch_file: Option<String>,
    pub worker: Option<(String, bool, String)>,
    pub instance: String,
    pub revision: i64,
    pub config: Option<String>,
    pub dispatch: bool,
    pub sessions: bool,
    pub cwd: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase")]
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
pub struct Listing {
    pub sessions: Vec<Candidate>,
    pub next_cursor: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Submission {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<String>,
    #[serde(default)]
    pub manual: bool,
    pub instance: String,
    pub event_id: String,
    pub revision: i64,
    pub config: Option<String>,
    pub text: String,
    pub cwd: String,
    pub one_time: bool,
    pub session: Option<Candidate>,
    pub clarify: Option<Clarification>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub route: Option<Routing>,
    // Only persisted in the local pending file. Never send the cached preview.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<Recommendation>,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Routing {
    pub ticket_id: Option<String>,
    pub choice: Option<RouteChoice>,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteChoice {
    pub offer_id: String,
    pub join: bool,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recommendation {
    pub offer_id: String,
    pub ticket_id: String,
    pub title: String,
    pub reason: String,
    pub sessions: usize,
    pub completed: bool,
}
#[derive(Deserialize)]
#[serde(untagged)]
pub enum SubmitResult {
    Accepted(Received),
    Choose { recommendation: Recommendation },
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Clarification {
    pub ticket_id: String,
    pub ticket_revision: u64,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Received {
    pub ticket_id: String,
    pub state: String,
}

impl Client {
    pub fn settings(&self) -> Result<Settings, Problem> {
        let mut r = self
            .agent
            .get(format!("{}/v2/board/settings", self.origin))
            .header("Authorization", &self.authorization)
            .call()
            .map_err(|_| Problem::Offline)?;
        if r.status().as_u16() == 404 {
            return Err(Problem::Protocol);
        }
        Problem::from_http(r.status().as_u16())?;
        let mut current: Settings = r.body_mut().read_json().map_err(|_| Problem::Protocol)?;
        #[cfg(windows)]
        if let (Some(name), Some(file)) = (
            &current.launch_file,
            env::var_os(crate::updates::SELECTION_ENV),
        ) && let Ok(bytes) = crate::updates::limited(std::path::Path::new(&file), 65536)
            && let Ok(state) = serde_json::from_slice::<serde_json::Value>(&bytes)
        {
            current.remembered = state["selected"]["path"].as_str() == Some(name.as_str())
                && current
                    .config
                    .as_ref()
                    .is_none_or(|key| state["selected"]["hash"].as_str() == Some(key.as_str()));
        }
        Ok(current)
    }

    fn board_response(
        &self,
        path: &str,
        data: impl Serialize,
    ) -> Result<ureq::http::Response<ureq::Body>, Problem> {
        self.agent
            .post(format!("{}/v2/board/{path}", self.origin))
            .header("Authorization", &self.authorization)
            .config()
            .timeout_global(Some(Duration::from_secs(18)))
            .build()
            .send_json(data)
            .map_err(|_| Problem::Offline)
    }
    fn action_reply(&self, path: &str, data: impl Serialize) -> Result<serde_json::Value, Problem> {
        let mut response = self.board_response(path, data)?;
        let status = response.status().as_u16();
        let json = response.body_mut().read_json::<serde_json::Value>();
        if let Err(problem) = Problem::from_http(status) {
            if !matches!(status, 401 | 403)
                && let Ok(ref body) = json
                && body["diagnostic"]["open"]["httpStatus"] == status
            {
                return Ok(body.clone());
            }
            return Err(if status >= 500 {
                Problem::Offline
            } else {
                problem
            });
        }
        json.map_err(|_| Problem::Protocol)
    }
    fn post_board<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        data: impl Serialize,
    ) -> Result<T, Problem> {
        let mut r = self.board_response(path, data)?;
        if r.status().as_u16() >= 500 {
            return Err(Problem::Offline);
        }
        Problem::from_http(r.status().as_u16())?;
        r.body_mut().read_json().map_err(|_| Problem::Protocol)
    }
    pub fn save_settings(
        &self,
        settings: &Settings,
        cwd: Option<&str>,
        minutes: Option<u32>,
    ) -> Result<Settings, Problem> {
        let mut payload = serde_json::json!({"instance":settings.instance,"revision":settings.revision,"expectedConfig":settings.config_stamp});
        if let Some(path) = cwd {
            payload["cwd"] = serde_json::json!(path)
        }
        if let Some(value) = minutes {
            payload["idleMinutes"] = serde_json::json!(value)
        }
        self.post_board("settings", payload)
    }
    pub fn sessions(&self, cursor: Option<String>, id: Option<String>) -> Result<Listing, Problem> {
        self.post_board("sessions", serde_json::json!({"cursor":cursor,"id":id}))
    }
    pub fn submit(&self, request: &Submission) -> Result<SubmitResult, Problem> {
        let mut wire = request.clone();
        wire.preview = None;
        self.post_board("submit", &wire)
    }
    pub fn from_env() -> Result<Self, Problem> {
        let origin = env::var("OMP_WORKBENCH_URL").unwrap_or_else(|_| DEFAULT_ORIGIN.to_owned());
        let token = match env::var("OMP_WORKBENCH_TOKEN") {
            Ok(token) => token,
            #[cfg(windows)]
            Err(env::VarError::NotPresent)
                if origin.trim_end_matches('/') == DEFAULT_ORIGIN
                    && env::var_os("OMP_WORKBENCH_RUN").is_none() =>
            {
                // An already open terminal may predate the Gateway's first launch.
                winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
                    .open_subkey("Environment")
                    .and_then(|key| key.get_value("OMP_WORKBENCH_TOKEN"))
                    .unwrap_or_default()
            }
            _ => String::new(),
        };
        Self::new(&origin, &token)
    }

    fn new(origin: &str, token: &str) -> Result<Self, Problem> {
        // Credentials are only sent to a numeric loopback origin, without forwarding or redirects.
        let socket = origin
            .strip_prefix("http://")
            .and_then(|address| address.trim_end_matches('/').parse::<SocketAddr>().ok())
            .filter(|address| address.ip().is_loopback() && address.port() != 0)
            .ok_or(Problem::Configuration("Gateway 地址应为本机回环 HTTP 地址"))?;
        if token.is_empty() || !token.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err(Problem::Configuration(
                "请先启动 Gateway，再重开看板，或设置 OMP_WORKBENCH_TOKEN",
            ));
        }
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .proxy(None)
            .timeout_global(Some(Duration::from_secs(3)))
            .build();
        Ok(Self {
            agent: ureq::Agent::new_with_config(config),
            origin: format!("http://{socket}"),
            authorization: format!("Bearer {token}"),
        })
    }

    pub fn history(
        &self,
        view: &str,
        search: &str,
        before: Option<i64>,
        ticket: Option<&str>,
    ) -> Result<Snapshot, Problem> {
        let snapshot: Snapshot = self.post_board(
            "history",
            serde_json::json!({"view":view,"search":search,"before":before,"ticketId":ticket}),
        )?;
        if snapshot.protocol != PROTOCOL || snapshot.views.is_none() {
            return Err(Problem::Protocol);
        }
        Ok(snapshot)
    }
    pub fn diagnostics(&self, id: &str) -> Result<crate::diagnostics::History, Problem> {
        let ticket = utf8_percent_encode(id, NON_ALPHANUMERIC);
        let mut response = self
            .agent
            .get(format!("{}/v2/tickets/{ticket}/diagnostics", self.origin))
            .header("Authorization", &self.authorization)
            .call()
            .map_err(|_| Problem::Offline)?;
        Problem::from_http(response.status().as_u16())?;
        response
            .body_mut()
            .read_json()
            .map_err(|_| Problem::Protocol)
    }
    pub fn snapshot(&self) -> Result<Snapshot, Problem> {
        let mut response = self
            .agent
            .get(format!("{}/v2/snapshot", self.origin))
            .header("Authorization", &self.authorization)
            .call()
            .map_err(|_| Problem::Offline)?;
        if response.status().as_u16() == 404 {
            return Err(Problem::Protocol);
        }
        Problem::from_http(response.status().as_u16())?;
        let snapshot = response
            .body_mut()
            .read_json::<Snapshot>()
            .map_err(|_| Problem::Protocol)?;
        if snapshot.protocol != PROTOCOL {
            return Err(Problem::Protocol);
        }
        Ok(snapshot)
    }

    pub fn inspect(&self, id: &str) -> Result<serde_json::Value, Problem> {
        let ticket = utf8_percent_encode(id, NON_ALPHANUMERIC);
        let mut response = self
            .agent
            .get(format!("{}/v2/tickets/{ticket}/inspection", self.origin))
            .header("Authorization", &self.authorization)
            .call()
            .map_err(|_| Problem::Offline)?;
        Problem::from_http(response.status().as_u16())?;
        response
            .body_mut()
            .read_json()
            .map_err(|_| Problem::Protocol)
    }
    pub fn act(&self, action: &Action) -> Result<ActionResult, Problem> {
        match action {
            Action::Queue { body, .. } => {
                let _: serde_json::Value = self.post_board("queue", body)?;
                Ok(ActionResult::SettingsApplied)
            }
            Action::Review {
                body, operation, ..
            } => {
                let mut body = body.clone();
                if *operation == "discuss" && body["capacity"].is_null() {
                    body["capacity"] = serde_json::json!("");
                }
                let reply: serde_json::Value = self.action_reply("review", body)?;
                if let Some(r) = open_error(&reply) {
                    return Ok(r);
                }
                if let Some(request) = capacity(&reply) {
                    return Ok(request);
                }
                if let Some(opened) = reply["opened"].as_bool() {
                    return Ok(ActionResult::Terminal(opened));
                }
                if reply["cleared"] == false {
                    return Ok(ActionResult::Unconfirmed);
                }
                Ok(ActionResult::SettingsApplied)
            }
            Action::Reopen {
                capacity: nonce,
                confirmed_digest,
                ticket,
                session,
                instance,
                revision,
            } => {
                let reply:serde_json::Value=self.action_reply("reopen",serde_json::json!({"ticketId":ticket,"sessionId":session,"instanceId":instance,"revision":revision,"confirmedDigest":confirmed_digest,"capacity":nonce}))?;
                if let Some(r) = open_error(&reply) {
                    return Ok(r);
                }
                if let Some(request) = capacity(&reply) {
                    return Ok(request);
                }
                if let (Some(digest), Some(path)) =
                    (reply["confirmDigest"].as_str(), reply["file"].as_str())
                {
                    return Ok(ActionResult::ConfirmHistory(digest.into(), path.into()));
                }
                if reply["manual"] == true && reply["opened"] == false {
                    return Ok(ActionResult::Unavailable {
                        session: session.clone(),
                        reason: Some("请手动切回原终端".into()),
                    });
                }
                if reply["opened"].is_boolean() {
                    Ok(ActionResult::Restored)
                } else {
                    Err(Problem::Protocol)
                }
            }
            Action::Terminal {
                ticket,
                session,
                instance,
                revision,
                save,
            } => {
                let result:serde_json::Value=self.action_reply(if *save{"save-session"}else{"terminal"},serde_json::json!({
                    "ticketId":ticket,"sessionId":session,"instanceId":instance,"revision":revision
                }))?;
                if let Some(r) = open_error(&result) {
                    return Ok(r);
                }
                if *save && result["saving"] == true {
                    Ok(ActionResult::Saving)
                } else if let Some(opened) = result["opened"].as_bool() {
                    Ok(ActionResult::Terminal(opened))
                } else {
                    Err(Problem::Protocol)
                }
            }
            Action::Open {
                session,
                question,
                version,
                ..
            } => {
                let question = utf8_percent_encode(question, NON_ALPHANUMERIC);
                let mut response = self
                    .agent
                    .post(format!("{}/v2/questions/{question}/open", self.origin))
                    .header("Authorization", &self.authorization)
                    .send_json(OpenRequest {
                        session_id: session,
                        version: *version,
                    })
                    .map_err(|_| Problem::Offline)?;
                let status = response.status().as_u16();
                if let Err(problem) = Problem::from_http(status) {
                    if !matches!(status, 401 | 403)
                        && let Ok(body) = response.body_mut().read_json::<serde_json::Value>()
                        && body["diagnostic"]["open"]["httpStatus"] == status
                        && let Some(r) = open_error(&body)
                    {
                        return Ok(r);
                    }
                    return Err(problem);
                }
                let result = response
                    .body_mut()
                    .read_json::<OpenResult>()
                    .map_err(|_| Problem::Protocol)?;
                if result.session_id != *session {
                    return Err(Problem::Protocol);
                }
                if let Some(report) = result.diagnostic {
                    return Ok(ActionResult::OpenError(report));
                }
                match result.status {
                    OpenStatus::Attached => Ok(ActionResult::Attached),
                    OpenStatus::Unavailable => Ok(ActionResult::Unavailable {
                        session: result.session_id,
                        reason: result.reason,
                    }),
                }
            }
            Action::Move {
                ticket,
                revision,
                event,
                action,
            } => {
                #[derive(Deserialize)]
                struct Moved {
                    location: String,
                    revision: u64,
                }
                let ticket = utf8_percent_encode(ticket, NON_ALPHANUMERIC);
                let mut r = self
                    .agent
                    .post(format!("{}/v2/tickets/{ticket}/visibility", self.origin))
                    .header("Authorization", &self.authorization)
                    .send_json(
                        serde_json::json!({"revision":revision,"eventId":event,"action":action}),
                    )
                    .map_err(|_| Problem::Offline)?;
                Problem::from_http(r.status().as_u16())?;
                let m: Moved = r.body_mut().read_json().map_err(|_| Problem::Protocol)?;
                Ok(ActionResult::Moved {
                    location: m.location,
                    revision: m.revision,
                })
            }
            Action::Reconcile {
                ticket,
                revision,
                evidence,
            } => {
                let ticket = utf8_percent_encode(ticket, NON_ALPHANUMERIC);
                self.set(
                    &format!("/v2/tickets/{ticket}/reconcile-effects"),
                    serde_json::json!({"revision":revision,"evidence":evidence}),
                )
            }
            Action::Resume { ticket, revision } => {
                let ticket = utf8_percent_encode(ticket, NON_ALPHANUMERIC);
                self.set(
                    &format!("/v2/tickets/{ticket}/execution-gate"),
                    ExecutionGateRequest {
                        paused: false,
                        revision: *revision,
                    },
                )
            }
            Action::SetTags {
                ticket,
                tags,
                revision,
            } => {
                let ticket = utf8_percent_encode(ticket, NON_ALPHANUMERIC);
                self.set(
                    &format!("/v2/tickets/{ticket}/tags"),
                    TagsRequest {
                        tags,
                        revision: *revision,
                    },
                )
            }
            Action::SetExecutionLimit { limit, revision } => self.set(
                "/v2/execution-limit",
                ExecutionLimitRequest {
                    limit: *limit,
                    revision: *revision,
                },
            ),
        }
    }

    fn set(&self, path: &str, request: impl Serialize) -> Result<ActionResult, Problem> {
        let response = self
            .agent
            .post(format!("{}{path}", self.origin))
            .header("Authorization", &self.authorization)
            .send_json(request)
            .map_err(|_| Problem::Offline)?;
        Problem::from_http(response.status().as_u16())?;
        Ok(ActionResult::SettingsApplied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gateway_credentials_are_restricted_to_loopback() {
        for origin in ["http://127.0.0.1:41741", "http://[::1]:41741"] {
            assert!(Client::new(origin, "synthetic").is_ok());
        }
        for origin in [
            "http://localhost:41741",
            "http://0.0.0.0:41741",
            "http://127.0.0.1:41741@example.com",
            "http://127.0.0.1:41741/path",
            "https://127.0.0.1:41741",
        ] {
            assert!(Client::new(origin, "synthetic").is_err());
        }
        assert!(Client::new(DEFAULT_ORIGIN, "").is_err());
    }

    #[test]
    fn one_card_can_hold_independent_pending_questions() {
        let question = Question {
            id: "q1".into(),
            version: 1,
            summary: "保留期".into(),
            kind: "ask".into(),
        };
        let session = Session {
            subject: None,
            instance: String::new(),
            tools: None,
            terminal: None,
            waiting_since: None,
            id: "s1".into(),
            active: true,
            cwd: "same directory".into(),
            managed: true,
            execution: None,
            waiting: None,
            questions: vec![
                question.clone(),
                Question {
                    id: "q2".into(),
                    ..question
                },
            ],
        };
        let ticket = Ticket {
            clarification: None,
            queued_sessions: 0,
            display_title: None,
            display_goal: None,
            queue: None,
            reopen: None,
            saved: None,
            card: None,
            delivery: None,
            error_summary: None,
            current_error: false,
            instruction: None,
            working_directory: None,
            id: "t1".into(),
            title: "合成工单".into(),
            text: "描述".into(),
            state: "working".into(),
            revision: 1,
            tags: vec!["ID-0010".into()],
            tags_revision: None,
            paused: None,
            scope: None,
            execution: None,
            waiting: Some("等 CI".into()),
            sessions: vec![
                session.clone(),
                Session {
                    id: "s2".into(),
                    questions: vec![],
                    ..session
                },
            ],
            verification: None,
            decision_revision: None,
            decisions: vec![],
            children: vec![],
            project_id: None,
            resource_claims: vec![],
            deployment_review: None,
        };
        let open = |session: &str, question: &str, version| Action::Open {
            ticket: ticket.id.clone(),
            session: session.into(),
            question: question.into(),
            version,
        };
        assert_eq!(ticket.lane(), 0);
        assert_eq!(ticket.questions().count(), 2);
        assert!(open("s1", "q1", 1).available_for(&ticket));
        assert!(open("s1", "q2", 1).available_for(&ticket));
        assert!(!open("s2", "q1", 1).available_for(&ticket));
        assert!(!open("s1", "q1", 2).available_for(&ticket));
        assert!(!ticket.matches(&["ID-001".into()]));
        let stopped = Ticket {
            state: "stopped".into(),
            ..ticket.clone()
        };
        assert_eq!(stopped.lane(), 2);
        assert_eq!(stopped.questions().count(), 2);
        assert!(!open("s1", "q1", 1).available_for(&stopped));
        let mut exact = ticket.clone();
        exact.sessions[0].questions.truncate(1);
        assert!(
            matches!(exact.open_for(&exact.sessions[0]),Some(Action::Open{ref session,ref question,..}) if session=="s1" && question=="q1")
        );
        assert!(exact.open_for(&exact.sessions[1]).is_none());
        exact.reopen = Some("s2".into());
        exact.sessions[1].active = false;
        exact.sessions[1].instance = "target-instance".into();
        assert!(
            matches!(exact.open_for(&exact.sessions[1]),Some(Action::Reopen{ref session,ref instance,..}) if session=="s2" && instance=="target-instance")
        );
        assert!(matches!(
            exact.open_for(&exact.sessions[0]),
            Some(Action::Open { .. })
        ));
        assert!(ticket.open_for(&ticket.sessions[0]).is_none());
        let mut disconnected = ticket.clone();
        disconnected.sessions[0].active = false;
        assert_eq!(disconnected.questions().count(), 2);
        assert!(!open("s1", "q1", 1).available_for(&disconnected));
        assert!(
            Action::Queue {
                ticket: disconnected.id.clone(),
                revision: disconnected.revision,
                op: "finish",
                body: serde_json::json!({})
            }
            .available_for(&disconnected)
        );
        disconnected.sessions[0].active = true;
        assert!(open("s1", "q1", 1).available_for(&disconnected));
        let clarify = Ticket {
            state: "clarify".into(),
            sessions: vec![],
            ..ticket
        };
        assert_eq!(clarify.lane(), 0);
    }

    #[test]
    fn clarification_needs_a_current_board_question_and_never_auto_resumes() {
        let mut t:Ticket=serde_json::from_value(serde_json::json!({
            "id":"t", "revision":1, "title":"test", "text":"test","tags":[], "state":"clarify",
            "scope":"agent","paused":false,"sessions":[],"clarification":"question",
            "card":{"location":"board","running":0,"unknown":0,"canCancel":false,"canReconcile":false}
        })).unwrap();
        assert!(t.can_discuss());
        assert_eq!(t.headline(true), "等你回复");
        t.paused = Some(true);
        assert!(!t.can_discuss());
        t.paused = Some(false);
        for reason in ["configuration", "extension", "recheck", "external"] {
            t.clarification = Some(reason.into());
            assert!(!t.can_discuss());
        }
        t.clarification = Some("question".into());
        t.scope = Some("research".into());
        assert!(!t.can_discuss());
    }

    #[test]
    fn backlog_shows_only_the_specific_resource_wait() {
        let mut ticket: Ticket = serde_json::from_value(serde_json::json!({
            "id":"demo", "revision":1, "tags":[], "text":"task", "title":"demo",
            "state":"ready","scope":"agent","sessions":[],
            "queue":{"pos":1,"mode":"normal","next":false},
            "waiting":"等待工作树或测试环境可用"
        }))
        .unwrap();
        assert_eq!(ticket.headline(true), "自动排队");
        ticket.waiting = Some("等待集成环境空闲".into());
        assert_eq!(ticket.headline(true), "等待集成环境空闲");
        ticket.queue.as_mut().unwrap().up_next = true;
        assert_eq!(ticket.headline(true), "下一项");
        ticket.state = "verification_ready".into();
        ticket.waiting = Some("等待测试环境空闲".into());
        assert_eq!(ticket.headline(true), "等待测试环境空闲");
    }

    #[test]
    fn the_card_uses_one_live_status_instead_of_saved_waiting_text() {
        let mut task: Ticket = serde_json::from_value(serde_json::json!({
            "id":"n", "revision":1, "tags":[], "text":"原话", "title":"检查目录",
            "state":"queued","paused":true,"scope":"agent","sessions":[],
            "waiting":"未开启自动派工，已暂缓","execution":"待分派",
            "card":{"location":"board","running":0,"unknown":0,"canCancel":true,
                "firstStart":true, "canReconcile":false}
        }))
        .unwrap();
        assert_eq!(task.lane(), 0);
        assert_eq!(task.headline(false), "未启动，需配置 OMP");
        assert!(task.needs_config(false));
        assert_eq!(task.headline(true), "等待你开始");
        task.card.as_mut().unwrap().first_start = false;
        assert_eq!(task.headline(true), "已暂停");
        task.state = "working".into();
        task.card.as_mut().unwrap().running = 1;
        assert_eq!(task.headline(true), "本轮仍在运行，后续已暂停");
        task.state = "stopped".into();
        assert_eq!(task.headline(true), "正在停止");
        assert_eq!(task.lane(), 1);
        let card = task.card.as_mut().unwrap();
        card.running = 0;
        card.can_reconcile = true;
        assert_eq!(task.lane(), 0);
        task.card.as_mut().unwrap().can_reconcile = false;
        assert_eq!(task.lane(), 2);
        assert_eq!(task.headline(true), "已叫停");
    }

    #[test]
    fn owner_controls_use_their_own_current_versions() {
        let ticket = Ticket {
            clarification: None,
            queued_sessions: 0,
            display_title: None,
            display_goal: None,
            queue: None,
            reopen: None,
            saved: None,
            card: None,
            delivery: None,
            error_summary: None,
            current_error: false,
            instruction: None,
            working_directory: None,
            id: "ticket".into(),
            title: "提案".into(),
            text: "先调研".into(),
            state: "active".into(),
            revision: 5,
            tags: vec!["ID-001".into()],
            tags_revision: Some(2),
            paused: Some(false),
            scope: Some("research".into()),
            execution: None,
            waiting: None,
            sessions: vec![],
            verification: None,
            decision_revision: None,
            decisions: vec![],
            children: vec![],
            project_id: None,
            resource_claims: vec![],
            deployment_review: None,
        };
        let resume = Action::Resume {
            ticket: "ticket".into(),
            revision: 5,
        };
        assert!(!resume.available_for(&ticket));
        let mut latest = ticket;
        latest.paused = Some(true);
        assert!(resume.available_for(&latest));
        latest.revision = 6;
        assert!(!resume.available_for(&latest));
        let labels = Action::SetTags {
            ticket: "ticket".into(),
            tags: vec!["ID-0010".into()],
            revision: 2,
        };
        assert!(labels.available_for(&latest));
        latest.tags_revision = Some(3);
        assert!(!labels.available_for(&latest));

        let lower = Action::SetExecutionLimit {
            limit: 1,
            revision: 2,
        };
        let mut snapshot = Snapshot {
            instance: None,
            order_revision: 1,
            occupied_hint: None,
            views: None,
            protocol: 2,
            tickets: vec![latest],
            execution_limit: None,
        };
        assert!(!lower.available(&snapshot));
        snapshot.execution_limit = Some(ExecutionLimit {
            limit: 4,
            occupied: 3,
            uncertain: 1,
            revision: 2,
        });
        assert!(lower.available(&snapshot));
    }

    #[test]
    fn verification_evidence_cannot_present_a_stale_delivery() {
        let mut ticket = Ticket {
            clarification: None,
            queued_sessions: 0,
            display_title: None,
            display_goal: None,
            queue: None,
            reopen: None,
            saved: None,
            card: None,
            delivery: None,
            error_summary: None,
            current_error: false,
            instruction: None,
            working_directory: None,
            id: "wallet".into(),
            title: "钱包复测".into(),
            text: "测试合成数据".into(),
            state: "delivered".into(),
            revision: 1,
            tags: vec![],
            tags_revision: None,
            paused: None,
            scope: Some("implement".into()),
            execution: Some("已回复".into()),
            waiting: None,
            sessions: vec![],
            decision_revision: Some(3),
            decisions: vec![],
            children: vec![],
            project_id: None,
            resource_claims: vec![],
            deployment_review: None,
            verification: Some(Verification {
                basis: VerificationBasis {
                    integration: "feature-0123".into(),
                    environment: "local".into(),
                    deployment: "service-2".into(),
                    assets: "app-4".into(),
                    suite: "AC-06".into(),
                    decision_revision: 3,
                },
                assigned: true,
                assessment: Some(VerificationAssessment {
                    status: VerificationStatus::Verified,
                    reason: None,
                }),
                failed_cases: vec![],
            }),
        };
        assert_eq!(ticket.lane(), 2);
        assert_eq!(ticket.execution(), "独立测试通过");
        ticket.verification.as_mut().unwrap().assigned = false;
        assert_eq!(ticket.lane(), 1);
        assert_eq!(
            ticket.verification_status(),
            Some(VerificationStatus::Unknown)
        );
        ticket.verification.as_mut().unwrap().assigned = true;
        ticket.decision_revision = Some(4);
        assert_eq!(ticket.lane(), 1);
        assert_eq!(ticket.execution(), "测试证据已失效");
        ticket.state = "review".into();
        assert_eq!(ticket.execution(), "测试证据已失效");
        ticket.state = "delivered".into();
        assert_eq!(
            ticket.verification_reason(ticket.verification.as_ref().unwrap()),
            Some("要求已更新，请重新测试")
        );
        ticket.decision_revision = Some(3);
        for status in [
            VerificationStatus::Stale,
            VerificationStatus::Incomplete,
            VerificationStatus::Rejected,
            VerificationStatus::Unknown,
            VerificationStatus::ActionableFailure,
        ] {
            ticket
                .verification
                .as_mut()
                .unwrap()
                .assessment
                .as_mut()
                .unwrap()
                .status = status;
            assert_eq!(ticket.lane(), 1);
            assert_eq!(ticket.execution(), status.label());
        }
        ticket.verification.as_mut().unwrap().assessment = None;
        assert_eq!(ticket.lane(), 1);
        ticket.verification = None;
        assert_eq!(ticket.lane(), 1);
        ticket.decision_revision = None;
        assert_eq!(ticket.lane(), 2);
    }

    #[test]
    fn child_wait_and_resource_ownership_do_not_become_owner_actions() {
        let mut ticket = Ticket {
            clarification: None,
            queued_sessions: 0,
            display_title: None,
            display_goal: None,
            queue: None,
            reopen: None,
            saved: None,
            card: None,
            delivery: None,
            error_summary: None,
            current_error: false,
            instruction: None,
            working_directory: None,
            id: "parent".into(),
            title: "并行调研".into(),
            text: "复核合成证据".into(),
            state: "waiting_children".into(),
            revision: 5,
            tags: vec![],
            tags_revision: None,
            paused: Some(false),
            scope: Some("research".into()),
            execution: None,
            waiting: None,
            sessions: vec![],
            decision_revision: Some(2),
            decisions: vec![],
            verification: None,
            project_id: Some("wallet".into()),
            children: vec![ChildWork {
                id: "child".into(),
                request_id: "ac-06-scan".into(),
                objective: "核对合成规则".into(),
                scope: "research".into(),
                decision_revision: 2,
                project_id: Some("wallet".into()),
                state: ChildWorkState::Reported,
                result: Some("子任务的报告".into()),
            }],
            deployment_review: None,
            resource_claims: vec![ResourceClaim {
                namespace: "worktree".into(),
                key: "fixture".into(),
                uncertain: true,
            }],
        };
        assert_eq!(ticket.waiting_reason(), Some("子任务汇合"));
        assert_eq!(ticket.lane(), 1);
        ticket.state = "delivered".into();
        assert_eq!(ticket.lane(), 1);
        ticket.children[0].state = ChildWorkState::Completed;
        assert_eq!(ticket.lane(), 2);
        ticket.state = "waiting_deployment".into();
        assert_eq!(ticket.waiting_reason(), Some("约定版本部署"));
        assert_eq!(ticket.lane(), 1);
        ticket.waiting = Some("等待本工单依赖的测试环境".into());
        assert_eq!(ticket.waiting_reason(), Some("等待本工单依赖的测试环境"));
    }
}

fn open_error(reply: &serde_json::Value) -> Option<ActionResult> {
    let mut report: Box<crate::diagnostics::Report> =
        serde_json::from_value(reply.get("diagnostic")?.clone()).ok()?;
    report.local_file = reply["localFile"].as_str().map(str::to_owned);
    Some(ActionResult::OpenError(report))
}

fn capacity(reply: &serde_json::Value) -> Option<ActionResult> {
    Some(ActionResult::Capacity(
        reply["capacity"].as_str()?.into(),
        reply["occupied"].as_u64()?,
        reply["limit"].as_u64()?,
    ))
}
