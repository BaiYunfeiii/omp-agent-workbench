use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use std::{env, net::SocketAddr, time::Duration};

const PROTOCOL: u64 = 2;
const DEFAULT_ORIGIN: &str = "http://127.0.0.1:41741";

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Snapshot {
    protocol: u64,
    pub tickets: Vec<Ticket>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Ticket {
    pub id: String,
    pub title: String,
    pub text: String,
    pub state: String,
    pub revision: u64,
    pub tags: Vec<String>,
    pub execution: Option<String>,
    pub waiting: Option<String>,
    pub sessions: Vec<Session>,
}

impl Ticket {
    pub fn questions(&self) -> impl Iterator<Item = &Question> {
        self.sessions.iter().flat_map(|session| &session.questions)
    }

    pub fn lane(&self) -> usize {
        if self.state == "stopped" {
            1
        } else if self.state == "clarify" || self.questions().next().is_some() {
            0
        } else if self.state == "delivered" {
            2
        } else {
            1
        }
    }

    pub fn matches(&self, tags: &[String]) -> bool {
        tags.iter().all(|tag| self.tags.contains(tag))
    }

    pub fn can_stop(&self) -> bool {
        !matches!(self.state.as_str(), "delivered" | "stopped")
    }

    pub fn execution(&self) -> &str {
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
                "delivered" => "已交付",
                "stopped" => "已记录停令",
                _ => "待核对",
            })
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Session {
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
    Open {
        ticket: String,
        session: String,
        question: String,
        version: u64,
    },
    Stop {
        ticket: String,
    },
}

impl Action {
    pub fn ticket(&self) -> &str {
        match self {
            Self::Open { ticket, .. } | Self::Stop { ticket } => ticket,
        }
    }

    pub fn available_for(&self, ticket: &Ticket) -> bool {
        if ticket.id != self.ticket() {
            return false;
        }
        match self {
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
            Self::Stop { .. } => ticket.can_stop(),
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
            Self::Offline => "Gateway 连接中断",
            Self::Permission => "Gateway 凭据无效",
            Self::Protocol => "Gateway 协议不兼容",
            Self::Stale => "待处理状态已变化，请核对当前详情",
            Self::Rejected => "Gateway 未完成请求",
        }
    }

    fn from_http(code: u16) -> Result<(), Self> {
        match code {
            200..=299 => Ok(()),
            401 | 403 => Err(Self::Permission),
            409 => Err(Self::Stale),
            426 => Err(Self::Protocol),
            _ => Err(Self::Rejected),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenResult {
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
    Attached,
    Unavailable {
        session: String,
        reason: Option<String>,
    },
    StopAccepted,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OpenRequest<'a> {
    session_id: &'a str,
    version: u64,
}

#[derive(Clone)]
pub struct Client {
    agent: ureq::Agent,
    origin: String,
    authorization: String,
}

impl Client {
    pub fn from_env() -> Result<Self, Problem> {
        let origin = env::var("OMP_WORKBENCH_URL").unwrap_or_else(|_| DEFAULT_ORIGIN.to_owned());
        let token = env::var("OMP_WORKBENCH_TOKEN").unwrap_or_default();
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
                "请通过 OMP_WORKBENCH_TOKEN 提供 Gateway 凭据",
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

    pub fn act(&self, action: &Action) -> Result<ActionResult, Problem> {
        match action {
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
                Problem::from_http(response.status().as_u16())?;
                let result = response
                    .body_mut()
                    .read_json::<OpenResult>()
                    .map_err(|_| Problem::Protocol)?;
                if result.session_id != *session {
                    return Err(Problem::Protocol);
                }
                match result.status {
                    OpenStatus::Attached => Ok(ActionResult::Attached),
                    OpenStatus::Unavailable => Ok(ActionResult::Unavailable {
                        session: result.session_id,
                        reason: result.reason,
                    }),
                }
            }
            Action::Stop { ticket } => {
                let ticket = utf8_percent_encode(ticket, NON_ALPHANUMERIC);
                let response = self
                    .agent
                    .post(format!("{}/v2/tickets/{ticket}/stop", self.origin))
                    .header("Authorization", &self.authorization)
                    .send_empty()
                    .map_err(|_| Problem::Offline)?;
                Problem::from_http(response.status().as_u16())?;
                Ok(ActionResult::StopAccepted)
            }
        }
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
            id: "t1".into(),
            title: "合成工单".into(),
            text: "描述".into(),
            state: "working".into(),
            revision: 1,
            tags: vec!["ID-0010".into()],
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
        assert_eq!(stopped.lane(), 1);
        assert_eq!(stopped.questions().count(), 2);
        assert!(!open("s1", "q1", 1).available_for(&stopped));
        let mut disconnected = ticket.clone();
        disconnected.sessions[0].active = false;
        assert_eq!(disconnected.questions().count(), 2);
        assert!(!open("s1", "q1", 1).available_for(&disconnected));
        assert!(
            Action::Stop {
                ticket: disconnected.id.clone()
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
}
