use std::{
    collections::HashMap,
    path::Path as FsPath,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use subtle::ConstantTimeEq;
use tokio::sync::OnceCell;

use crate::diagnostics::open::{Issue, Outcome};
use crate::store::{board, conversation, handoff, review, visibility};
use crate::{
    deployment_events::{DeploymentEvent, DeploymentReceipt},
    launch::Launch,
    limits::ExecutionLimit,
    store::{
        Binding, ChildInput, ChildResult, ContinuationInput, DecisionInput, Failure, Handoff,
        Inbox, Ingress, QuestionRef, Receipt, Report, SessionContext, SessionRef, Snapshot, Store,
        YieldInput,
    },
};

type Shared = Arc<App>;
type Result<T> = std::result::Result<T, Failure>;
type OpenKey = (String, String, i64);
type OpenAttempt =
    Arc<OnceCell<std::result::Result<OpenReply, (StatusCode, Option<serde_json::Value>)>>>;

pub struct App {
    store: Mutex<Store>,
    control: String,
    source: String,
    pub launch: Option<Launch>,
    url: String,
    opens: Mutex<HashMap<OpenKey, OpenAttempt>>,
    question_action: tokio::sync::Mutex<()>,
}

impl App {
    pub fn new(
        store: Store,
        control: String,
        source: String,
        launch: Option<Launch>,
        url: String,
    ) -> Self {
        Self {
            store: Mutex::new(store),
            control,
            source,
            launch,
            opens: Mutex::default(),
            question_action: tokio::sync::Mutex::default(),
            url,
        }
    }

    pub fn db(&self) -> MutexGuard<'_, Store> {
        self.store.lock().expect("store lock")
    }

    fn control(&self, headers: &HeaderMap) -> Result<()> {
        let token = bearer(headers)?;
        if matches_token(token, &self.control) {
            Ok(())
        } else if matches_token(token, &self.source) {
            Err(Failure::Forbidden)
        } else {
            Err(Failure::Unauthorized)
        }
    }

    fn source(&self, headers: &HeaderMap) -> Result<()> {
        let token = bearer(headers)?;
        if matches_token(token, &self.source) {
            Ok(())
        } else if matches_token(token, &self.control) {
            Err(Failure::Forbidden)
        } else {
            Err(Failure::Unauthorized)
        }
    }

    fn worker<'a>(&self, headers: &'a HeaderMap) -> Result<Option<&'a str>> {
        let token = bearer(headers)?;
        if matches_token(token, &self.control) {
            Ok(None)
        } else if matches_token(token, &self.source) {
            Err(Failure::Forbidden)
        } else {
            Ok(Some(token))
        }
    }
}

fn bearer(headers: &HeaderMap) -> Result<&str> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .filter(|value| !value.is_empty())
        .ok_or(Failure::Unauthorized)
}

fn matches_token(candidate: &str, expected: &str) -> bool {
    bool::from(candidate.as_bytes().ct_eq(expected.as_bytes()))
}

impl Failure {
    fn status(&self) -> StatusCode {
        match self {
            Self::Invalid => StatusCode::UNPROCESSABLE_ENTITY,
            Self::Images => StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Self::ExternalImages => StatusCode::NOT_ACCEPTABLE,
            Self::Unauthorized => StatusCode::UNAUTHORIZED,
            Self::Forbidden => StatusCode::FORBIDDEN,
            Self::Missing => StatusCode::NOT_FOUND,
            Self::Conflict => StatusCode::CONFLICT,
            Self::Database(_) => StatusCode::SERVICE_UNAVAILABLE,
        }
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        if let Self::Database(error) = &self {
            eprintln!("Gateway database: {error}");
        }
        status_response(self.status())
    }
}

fn status_response(status: StatusCode) -> Response {
    (status, Json(json!({"error": status.canonical_reason()}))).into_response()
}

pub fn routes(app: Shared) -> Router {
    Router::new()
        .route("/v2/inbox", post(inbox))
        .route("/v2/receipts/{id}", get(receipt))
        .route("/v2/context", post(deployment))
        .route("/v2/context-receipts/{id}", get(deployment_receipt))
        .route("/v2/owner/inbox", post(owner_inbox))
        .route("/v2/owner/receipts/{id}", get(owner_receipt))
        .route("/v2/snapshot", get(snapshot))
        .route("/v2/board/queue", post(queue_change))
        .route("/v2/board/history", post(history))
        .route("/v2/board/review", post(review_action))
        .route("/v2/tickets/{id}/inspection", get(inspect_task))
        .route("/v2/session/capabilities", post(sample_tools))
        .route("/v2/board/terminal", post(terminal))
        .route("/v2/board/reopen", post(reopen))
        .route("/v2/session/turn-target", post(turn_target))
        .route("/v2/session/turn", post(turn))
        .route("/v2/board/save-session", post(save_session))
        .route("/v2/board/reply", post(reply_saved))
        .route("/v2/tickets/{id}/visibility", post(move_card))
        .route("/v2/tickets/{id}/diagnostics", get(diagnostics))
        .route(
            "/v2/board/settings",
            get(board_settings).post(save_board_settings),
        )
        .route("/v2/board/sessions", post(board_sessions))
        .route("/v2/board/submit", post(board_submit))
        .route("/v2/board/claim", post(board_claim))
        .route(
            "/v2/execution-limit",
            get(execution_limit).post(set_execution_limit),
        )
        .route("/v2/session/bind", post(bind))
        .route("/v2/session/answer-delivered", post(answer_delivered))
        .route("/v2/session/report", post(report))
        .route("/v2/session/questions", post(assigned))
        .route("/v2/session/context", post(context))
        .route("/v2/session/decisions", post(owner_decision))
        .route("/v2/session/continue", post(owner_continuation))
        .route("/v2/session/verification", post(verification_handoff))
        .route("/v2/session/children", post(launch_child))
        .route("/v2/session/child-result", post(child_result))
        .route("/v2/session/yield", post(yield_children))
        .route("/v2/questions/{id}/open", post(open))
        .route("/v2/questions/{id}/transfer", post(transfer))
        .route("/v2/tickets/{id}/stop", post(stop))
        .route("/v2/tickets/{id}/execution-gate", post(set_gate))
        .route("/v2/tickets/{id}/tags", post(set_tags))
        .route(
            "/v2/tickets/{id}/reconcile-effects",
            post(reconcile_effects),
        )
        .layer(DefaultBodyLimit::max(64 * 1024))
        .with_state(app)
}

fn acceptable(text: &str, bound: usize) -> bool {
    !text.trim().is_empty() && text.len() <= bound && !text.contains('\0')
}

fn key(text: &str) -> bool {
    acceptable(text, 256)
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b))
}

fn valid_tags(tags: &[String]) -> bool {
    tags.len() <= 20 && tags.iter().all(|tag| acceptable(tag, 160))
}

async fn inbox(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(event): Json<Inbox>,
) -> Result<Response> {
    app.source(&headers)?;
    accept(&app, Ingress::Listener, event)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListPage {
    cursor: Option<String>,
    id: Option<String>,
}

async fn board_settings(
    State(app): State<Shared>,
    headers: HeaderMap,
) -> Result<Json<board::Settings>> {
    app.control(&headers)?;
    Ok(Json(app.db().settings(app.launch.as_ref())?))
}
async fn save_board_settings(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(change): Json<board::SettingUpdate>,
) -> Result<Json<board::Settings>> {
    app.control(&headers)?;
    Ok(Json(app.db().update_settings(change, app.launch.as_ref())?))
}

async fn board_sessions(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(page): Json<ListPage>,
) -> Result<Json<crate::picker::Listing>> {
    app.control(&headers)?;
    if page
        .cursor
        .as_deref()
        .is_some_and(|v| v.len() > 10 || v.parse::<u32>().is_err())
    {
        return Err(Failure::Invalid);
    }
    let launch = app
        .launch
        .as_ref()
        .filter(|l| l.board_enabled())
        .ok_or(Failure::Missing)?;
    if page
        .id
        .as_ref()
        .is_some_and(|id| page.cursor.is_some() || uuid::Uuid::parse_str(id).is_err())
    {
        return Err(Failure::Invalid);
    }
    let mut listing = launch
        .listing(page.cursor.as_deref(), page.id.as_deref())
        .await?;
    let db = app.db();
    for item in &mut listing.sessions {
        db.annotate(item, Some(launch))?;
    }
    Ok(Json(listing))
}
async fn board_submit(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(req): Json<board::Submission>,
) -> Result<Response> {
    app.control(&headers)?;
    if (req.session.is_some() && req.clarify.is_some())
        || !key(&req.event_id)
        || !acceptable(&req.text, 30000)
        || !acceptable(&req.cwd, 4096)
    {
        return Err(Failure::Invalid);
    }
    if let Some(receipt) = app.db().replay(&req)? {
        return Ok(Json(receipt).into_response());
    }
    if let Some(candidate) = &req.session {
        if uuid::Uuid::parse_str(&candidate.session_id).is_err() {
            return Err(Failure::Invalid);
        }
        let launch = app
            .launch
            .as_ref()
            .filter(|l| l.board_enabled())
            .ok_or(Failure::Conflict)?;
        let mut actual = launch
            .listing(None, Some(&candidate.session_id))
            .await?
            .sessions
            .pop()
            .ok_or(Failure::Conflict)?;
        app.db().annotate(&mut actual, Some(launch))?;
        if &actual != candidate || actual.blocked.is_some() {
            if let Some(receipt) = app.db().replay(&req)? {
                return Ok(Json(receipt).into_response());
            }
            return Err(Failure::Conflict);
        }
    }
    let (receipt, dup) = app.db().submit_board(req, app.launch.as_ref())?;
    Ok((
        if dup {
            StatusCode::OK
        } else {
            StatusCode::ACCEPTED
        },
        Json(receipt),
    )
        .into_response())
}
async fn turn_target(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(req): Json<SessionRef>,
) -> Result<Json<serde_json::Value>> {
    let worker = app.worker(&headers)?;
    Ok(Json(app.db().turn_target(&req, worker)?))
}
async fn turn(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(req): Json<conversation::Turn>,
) -> Result<StatusCode> {
    let worker = app.worker(&headers)?;
    if !key(&req.node) || !key(&req.ticket_id) || !key(&req.session_id) || !key(&req.instance_id) {
        return Err(Failure::Invalid);
    }
    let expected = if let Some(token) = worker {
        let challenge = app.db().confirm_turn(&req, token)?;
        let reply = tokio::time::timeout(
            Duration::from_millis(1050),
            crate::loopback::contact(challenge.clone()),
        )
        .await
        .map_err(|_| Failure::Conflict)?
        .map_err(|_| Failure::Conflict)?;
        if reply["confirmed"] != true {
            return Err(Failure::Forbidden);
        }
        Some(challenge)
    } else {
        None
    };
    let _guard = app.question_action.lock().await;
    let mut db = app.db();
    if let (Some(token), Some(challenge)) = (worker, expected)
        && db.confirm_turn(&req, token)? != challenge
    {
        return Err(Failure::Conflict);
    }
    db.interactive_turn(req, worker)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Reopen {
    ticket_id: String,
    session_id: String,
    instance_id: String,
    revision: i64,
    confirmed_digest: Option<String>,
    capacity: Option<String>,
}
type OpenReplyBody = Json<serde_json::Value>;
fn open_reply(
    app: &App,
    ticket: &str,
    session: Option<&str>,
    endpoint: &'static str,
    start: std::time::Instant,
    result: Outcome<OpenReplyBody>,
) -> Response {
    match result {
        Ok(body) => body.into_response(),
        Err(issue) => {
            let status = issue.failure.status();
            if !matches!(issue.failure, Failure::Forbidden | Failure::Unauthorized)
                && let Some(diagnostic) =
                    app.db()
                        .open_error(ticket, session, endpoint, &issue, status.as_u16(), start)
            {
                // Only this authorized live response can contain the local path.
                // It never enters the stored, logged or copied report.
                return (status,Json(json!({"error":status.canonical_reason(),"diagnostic":diagnostic,"localFile":issue.local_file}))).into_response();
            }
            issue.failure.into_response()
        }
    }
}

async fn reopen(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(input): Json<Reopen>,
) -> Result<Response> {
    app.control(&headers)?;
    #[cfg(not(windows))]
    return Err(Failure::Conflict);
    #[cfg(windows)]
    {
        let start = std::time::Instant::now();
        let (ticket, session) = (input.ticket_id.clone(), input.session_id.clone());
        let result = tokio::spawn(reopen_inner(app.clone(), input))
            .await
            .unwrap_or_else(|_| Err(Issue::viewer()));
        Ok(open_reply(
            &app,
            &ticket,
            Some(&session),
            "reopen",
            start,
            result,
        ))
    }
}

#[cfg(windows)]
async fn reopen_inner(app: Shared, input: Reopen) -> Outcome<OpenReplyBody> {
    let req = handoff::SessionAction {
        ticket_id: input.ticket_id,
        session_id: input.session_id,
        instance_id: input.instance_id,
        revision: input.revision,
    };
    let manual = app.db().manual_focus(&req)?;
    if let Some(endpoint) = manual {
        let result = tokio::time::timeout(
            Duration::from_secs(2),
            crate::loopback::contact(endpoint.clone()),
        )
        .await
        .map_err(|_| Issue::timeout().fact("waitMs=2000".into()))?
        .map_err(|_| Issue::viewer())?;
        if app.db().manual_focus(&req)?.as_ref() != Some(&endpoint) {
            return Err(Issue::stale());
        }
        return Ok(Json(
            json!({"manual":true,"opened":result["status"]=="attached"}),
        ));
    }
    let l = app.launch.as_ref().ok_or_else(Issue::config)?;
    let source = app.db().original(l, &req)?;
    let session_id = req.session_id.clone();
    let (source, (digest, external_chat)) = tokio::task::spawn_blocking(move || {
        let digest = source.verify(&session_id).map_err(|mut issue| {
            issue.local_file = Some(source.file.clone());
            issue
        })?;
        Ok::<_, Issue>((source, digest))
    })
    .await
    .map_err(|_| {
        Issue::new(
            "journal_task",
            "读取会话文件",
            "核对会话文件时意外中断",
            "请重试并查看工作台日志。",
        )
    })??;
    if source.digest.is_none() && input.confirmed_digest.as_ref() != Some(&digest) {
        return Ok(Json(json!({"confirmDigest":digest,"file":source.file})));
    }
    let (token, attempt) = {
        let mut db = app.db();
        if let Some(prompt) = db.manual_capacity(
            &req.ticket_id,
            req.revision,
            &format!("{}:{}:{}", req.session_id, req.instance_id, digest),
            input.capacity.as_deref(),
        )? {
            return Ok(Json(prompt));
        }
        let run = db.reserve_view(l, &req, &source, &digest, external_chat)?;
        let token = run.token.clone();
        let attempt = crate::launch::launch_view(app.clone(), l, &db, run, &app.url);
        (token, attempt)
    };
    let result: Outcome<_> = async {
        for _ in 0..120 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            if app.db().viewer_ready(&token)? {
                let host = crate::terminal::find(&token).ok_or_else(Issue::viewer)?;
                let opened = tokio::task::spawn_blocking(move || host.show(&req.session_id))
                    .await
                    .map_err(|_| Issue::viewer())?
                    .map_err(|f| Issue::viewer().cause(f))?;
                return Ok(Json(json!({"opened":opened})));
            }
            if !app.db().opening(&token)? {
                return Err(Issue::early_exit());
            }
        }
        Err(Issue::timeout().fact("waitMs=12000".into()))
    }
    .await;
    app.db().viewed(&token, result.is_ok())?;
    result.map_err(|issue| issue.launch(&attempt))
}

async fn terminal(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(req): Json<handoff::SessionAction>,
) -> Result<Response> {
    app.control(&headers)?;
    #[cfg(not(windows))]
    return Err(Failure::Conflict);
    #[cfg(windows)]
    {
        let start = std::time::Instant::now();
        let (ticket, session) = (req.ticket_id.clone(), req.session_id.clone());
        let result = terminal_inner(&app, req).await;
        Ok(open_reply(
            &app,
            &ticket,
            Some(&session),
            "terminal",
            start,
            result,
        ))
    }
}
#[cfg(windows)]
async fn terminal_inner(app: &App, req: handoff::SessionAction) -> Outcome<OpenReplyBody> {
    let _action = app.question_action.lock().await;
    let endpoint = app
        .db()
        .endpoint(&req)
        .map_err(|e| Issue::stale().cause(e))?;
    let host = crate::terminal::find(&endpoint.run).ok_or_else(Issue::viewer)?;
    let mut target = endpoint.identity;
    target["operation"] = json!("terminal");
    target["activation"] = json!(endpoint.activation);
    let reply = tokio::time::timeout(Duration::from_secs(2), crate::loopback::contact(target))
        .await
        .map_err(|_| Issue::timeout().fact("waitMs=2000".into()))?
        .map_err(|_| Issue::viewer())?;
    if reply["verified"] != true
        || app
            .db()
            .endpoint(&req)
            .map_err(|e| Issue::stale().cause(e))?
            .run
            != endpoint.run
    {
        return Err(Issue::stale());
    }
    let opened = tokio::task::spawn_blocking(move || host.show(&req.session_id))
        .await
        .map_err(|_| Issue::viewer())?
        .map_err(|e| Issue::viewer().cause(e))?;
    return Ok(Json(json!({"opened":opened})));
}

async fn answer_delivered(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(session): Json<SessionRef>,
) -> Result<StatusCode> {
    let token = app.worker(&headers)?.ok_or(Failure::Forbidden)?;
    app.db().delivered_answer(&session, token)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn save_session(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(req): Json<handoff::SessionAction>,
) -> Result<Json<serde_json::Value>> {
    app.control(&headers)?;
    #[cfg(windows)]
    {
        // A lost UI connection must not cancel cleanup after we've frozen input.
        return tokio::spawn(save_until_ack(app, req, None))
            .await
            .map_err(|_| Failure::Conflict)?;
    }
    #[cfg(not(windows))]
    Err(Failure::Conflict)
}

#[cfg(windows)]
async fn save_until_ack(
    app: Shared,
    req: handoff::SessionAction,
    auto: Option<i64>,
) -> Result<Json<serde_json::Value>> {
    let _action = app.question_action.lock().await;
    let endpoint = app.db().endpoint(&req)?;
    let host = crate::terminal::find(&endpoint.run).ok_or(Failure::Conflict)?;
    host.set_saving(true)?;
    let pending = {
        let mut db = app.db();
        auto.map_or(Ok(()), |settings| db.claim_sleep(&endpoint.run, settings))
            .and_then(|_| db.begin_save(&req, &endpoint))
    };
    let marker = match pending {
        Ok(m) => m,
        Err(e) => {
            let _ = host.set_saving(false);
            return Err(e);
        }
    };
    let mut target = endpoint.identity;
    target["activation"] = json!(endpoint.activation);
    target["operation"] = json!("save");
    target["checkpoint"] = marker.clone();
    drop(_action);
    let response =
        tokio::time::timeout(Duration::from_secs(6), crate::loopback::contact(target)).await;
    if let Ok(Ok(ref reply)) = response
        && reply["saved"] == false
    {
        app.db().cancel_save(&endpoint.run)?;
        let _ = host.set_saving(false);
        return Err(Failure::Conflict);
    }
    // Do not assume submission or exit on a lost response. Let the journal
    // and the Worker/job supervisor decide. Keep the notifier bounded.
    let acknowledged = matches!(response,Ok(Ok(ref reply)) if reply["saved"]==marker["id"]);
    let run = endpoint.run;
    let check = async move {
        for _ in 0..60 {
            tokio::time::sleep(Duration::from_millis(200)).await;
            if app.db().checkpoint(&run)?.is_none() {
                return Ok(app.db().is_saved(&run)?);
            }
        }
        let _ = host.set_saving(false);
        app.db().cancel_save(&run)?;
        Ok::<bool, Failure>(false)
    };
    if acknowledged {
        tokio::spawn(check);
        Ok(Json(json!({"saving":true})))
    } else if check.await? {
        Ok(Json(json!({"saving":true})))
    } else {
        Err(Failure::Conflict)
    }
}

async fn reply_saved(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(a): Json<handoff::Answer>,
) -> Result<Json<serde_json::Value>> {
    app.control(&headers)?;
    if !key(&a.ticket_id)
        || !key(&a.checkpoint)
        || !key(&a.event_id)
        || !acceptable(&a.answer, 30000)
    {
        return Err(Failure::Invalid);
    }
    let launch = app.launch.as_ref().ok_or(Failure::Conflict)?;
    // Do not start even a recovery process for a changed file. The extension
    // rechecks the exact same content once the writer lease is acquired.
    let prior = app.db().saved_file(&a)?;
    if let Some((file, hash)) = prior {
        let marker = a.checkpoint.clone();
        let actual = tokio::task::spawn_blocking(move || handoff::proof((marker, file)))
            .await
            .map_err(|_| Failure::Conflict)?;
        if actual.is_none_or(|(_, digest)| digest != hash) {
            return Err(Failure::Conflict);
        }
    }
    app.db().queue_answer(&a, launch)?;
    Ok(Json(json!({"queued":true})))
}

async fn board_claim(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(binding): Json<Binding>,
) -> Result<Response> {
    let claim = app.worker(&headers)?.ok_or(Failure::Forbidden)?;
    if !key(&binding.session_id)
        || !key(&binding.instance_id)
        || !acceptable(&binding.cwd, 4096)
        || !binding
            .session_file
            .as_ref()
            .is_some_and(|p| acceptable(p, 4096) && FsPath::new(p).is_absolute())
        || binding
            .activation
            .as_ref()
            .is_some_and(|s| !acceptable(s, 2048))
    {
        return Err(Failure::Invalid);
    }
    let _action = app.question_action.lock().await;
    if !app.launch.as_ref().is_some_and(Launch::board_enabled) {
        return Err(Failure::Conflict);
    }
    Ok(Json(app.db().claim_board(claim, binding)?).into_response())
}

async fn owner_inbox(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(event): Json<Inbox>,
) -> Result<Response> {
    app.control(&headers)?;
    accept(&app, Ingress::Owner, event)
}

fn accept(app: &App, actor: Ingress, event: Inbox) -> Result<Response> {
    if event.kind != "request"
        || !key(&event.event_id)
        || !acceptable(&event.text, 30_000)
        || event.title.as_ref().is_some_and(|s| !acceptable(s, 600))
        || event.references.len() > 20
        || event.references.iter().any(|s| !acceptable(s, 1024))
        || !valid_tags(&event.tags)
        || event.project_id.as_ref().is_some_and(|id| !key(id))
        || event
            .cwd
            .as_ref()
            .is_some_and(|path| !acceptable(path, 4096) || !FsPath::new(path).is_absolute())
    {
        return Err(Failure::Invalid);
    }
    let selection = match actor {
        Ingress::Listener => Ok(None),
        Ingress::Owner => match &app.launch {
            Some(launch) => {
                launch.choose_profile(event.project_id.as_deref(), event.cwd.as_deref())
            }
            None if event.project_id.is_none() && event.cwd.is_none() => Ok(None),
            None => Err(Failure::Invalid),
        },
    };
    let (receipt, duplicate) = app
        .db()
        .accept(actor, event, selection, app.launch.as_ref())?;
    let status = if duplicate {
        StatusCode::OK
    } else {
        StatusCode::ACCEPTED
    };
    Ok((status, Json(receipt)).into_response())
}

async fn deployment(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(event): Json<DeploymentEvent>,
) -> Result<Response> {
    app.source(&headers)?;
    if !key(&event.event_id) || !key(&event.ticket_id) {
        return Err(Failure::Invalid);
    }
    let (receipt, duplicate) = app.db().record_deployment(&event)?;
    let status = if duplicate {
        StatusCode::OK
    } else {
        StatusCode::ACCEPTED
    };
    Ok((status, Json(receipt)).into_response())
}

async fn deployment_receipt(
    State(app): State<Shared>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<DeploymentReceipt>> {
    app.source(&headers)?;
    Ok(Json(app.db().deployment_receipt(&id)?))
}

async fn receipt(
    State(app): State<Shared>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Receipt>> {
    app.source(&headers)?;
    Ok(Json(app.db().receipt(Ingress::Listener, &id)?))
}

async fn owner_receipt(
    State(app): State<Shared>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Receipt>> {
    app.control(&headers)?;
    Ok(Json(app.db().receipt(Ingress::Owner, &id)?))
}

async fn snapshot(State(app): State<Shared>, headers: HeaderMap) -> Result<Json<Snapshot>> {
    app.control(&headers)?;
    Ok(Json(app.db().snapshot(
        visibility::Page::default(),
        app.launch.as_ref(),
    )?))
}

async fn history(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(page): Json<visibility::Page>,
) -> Result<Json<Snapshot>> {
    app.control(&headers)?;
    Ok(Json(app.db().snapshot(page, app.launch.as_ref())?))
}

async fn inspect_task(
    State(app): State<Shared>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    app.control(&headers)?;
    if !key(&id) {
        return Err(Failure::Invalid);
    }
    Ok(Json(app.db().inspect_task(&id, app.launch.as_ref())?))
}

async fn queue_change(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(req): Json<crate::store::queue::Change>,
) -> Result<Json<serde_json::Value>> {
    app.control(&headers)?;
    app.db().change_queue(req, app.launch.as_ref())?;
    Ok(Json(json!({"ok":true})))
}

async fn sample_tools(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(sample): Json<review::Sample>,
) -> Result<Json<serde_json::Value>> {
    let worker = app.worker(&headers)?.ok_or(Failure::Forbidden)?;
    let mut db = app.db();
    let result = db.sample(&sample, worker)?;
    #[cfg(windows)]
    if let Ok(Some((req, settings))) = db.sleep_candidate(&sample, worker) {
        let owner = app.clone();
        tokio::spawn(async move {
            if let Err(Failure::Database(e)) = save_until_ack(owner, req, Some(settings)).await {
                eprintln!("Gateway idle session save: {e}");
            }
        });
    }
    Ok(Json(result))
}

async fn review_action(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(req): Json<review::Request>,
) -> Result<Response> {
    app.control(&headers)?;
    if !key(&req.ticket_id)
        || !key(&req.event_id)
        || req.text.as_deref().is_some_and(|s| !acceptable(s, 4000))
        || req.instance.as_deref().is_some_and(|s| !key(s))
        || req.config.as_deref().is_some_and(|s| !key(s))
    {
        return Err(Failure::Invalid);
    }
    if req.action == "discuss" {
        #[cfg(not(windows))]
        return Err(Failure::Conflict);
        #[cfg(windows)]
        {
            let start = std::time::Instant::now();
            let ticket = req.ticket_id.clone();
            let result = tokio::spawn(discuss_inner(app.clone(), req))
                .await
                .unwrap_or_else(|_| Err(Issue::viewer()));
            return Ok(open_reply(&app, &ticket, None, "review", start, result));
        }
    }
    if req.action == "recheck" {
        let confirmed = app.db().recheck(&req.ticket_id)?;
        return Ok(Json(json!({"cleared":confirmed})).into_response());
    }
    let wait = app.db().review(&req, app.launch.as_ref(), false)?;
    if wait {
        // Only this live HTTP request can finalize a combined decision.
        // A duplicate or late process exit must not revive authorization.
        for _ in 0..45 {
            tokio::time::sleep(Duration::from_millis(150)).await;
            if app.db().settled_for_review(&req)? {
                app.db().review(&req, app.launch.as_ref(), true)?;
                return Ok(Json(json!({"ok":true})).into_response());
            }
        }
        return Err(Failure::Conflict);
    }
    Ok(Json(json!({"ok":true})).into_response())
}

#[cfg(windows)]
async fn discuss_inner(app: Shared, req: review::Request) -> Outcome<OpenReplyBody> {
    let launch = app.launch.as_ref().ok_or_else(Issue::config)?;
    let (token, hosted, attempt) = {
        let mut db = app.db();
        if let Some(prompt) = db.manual_capacity(
            &req.ticket_id,
            req.revision,
            "first",
            req.capacity.as_deref(),
        )? {
            return Ok(Json(prompt));
        }
        let run = db
            .discuss(launch, &req.ticket_id, req.revision)
            .map_err(|e| {
                Issue::new(
                    "question_changed",
                    "打开分派问题",
                    "无法启动这次分派的会话",
                    "请核对原问题是否仍需回答，工作目录是否可用。",
                )
                .cause(e)
            })?;
        let token = run.token.clone();
        let hosted = launch.hosted_worker(run.scope, run.project.as_ref());
        let attempt = crate::launch::launch_view(app.clone(), launch, &db, run, &app.url);
        (token, hosted, attempt)
    };
    // Wait for the exact process and question marker. A failed display
    // leaves a claimed session reachable through the usual Open action.
    for _ in 0..120 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let session = app
            .db()
            .discussion_session(&token)
            .map_err(|e| Issue::early_exit().launch(&attempt).cause(e))?;
        if let Some(s) = session {
            if !hosted {
                return Ok(Json(json!({"opened":true})));
            }
            let host = crate::terminal::find(&token).ok_or_else(Issue::viewer)?;
            let opened = tokio::task::spawn_blocking(move || host.show(&s))
                .await
                .map_err(|_| Issue::viewer())?
                .map_err(|e| Issue::viewer().cause(e))?;
            return Ok(Json(json!({"opened":opened})));
        }
    }
    app.db().expire_discussion(&token)?;
    Err(Issue::timeout()
        .fact("waitMs=12000".into())
        .launch(&attempt))
}

async fn diagnostics(
    State(app): State<Shared>,
    headers: HeaderMap,
    Path(ticket): Path<String>,
) -> Result<Json<crate::diagnostics::History>> {
    app.control(&headers)?;
    if !key(&ticket) {
        return Err(Failure::Invalid);
    }
    Ok(Json(app.db().diagnostics(&ticket)?))
}

async fn move_card(
    State(app): State<Shared>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(change): Json<visibility::Move>,
) -> Result<Json<visibility::Moved>> {
    app.control(&headers)?;
    if !key(&change.event_id) {
        return Err(Failure::Invalid);
    }
    Ok(Json(app.db().move_card(&id, change)?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LimitUpdate {
    limit: u32,
    revision: i64,
}

async fn execution_limit(
    State(app): State<Shared>,
    headers: HeaderMap,
) -> Result<Json<ExecutionLimit>> {
    app.control(&headers)?;
    Ok(Json(app.db().execution_limit()?))
}

async fn set_execution_limit(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(change): Json<LimitUpdate>,
) -> Result<Json<ExecutionLimit>> {
    app.control(&headers)?;
    Ok(Json(
        app.db()
            .set_execution_limit(change.limit, change.revision)?,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GateUpdate {
    paused: bool,
    revision: i64,
}

async fn set_gate(
    State(app): State<Shared>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(change): Json<GateUpdate>,
) -> Result<StatusCode> {
    app.control(&headers)?;
    app.db()
        .board_gate(&id, change.paused, change.revision, app.launch.as_ref())?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TagUpdate {
    tags: Vec<String>,
    revision: i64,
}

async fn set_tags(
    State(app): State<Shared>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(change): Json<TagUpdate>,
) -> Result<StatusCode> {
    app.control(&headers)?;
    if !valid_tags(&change.tags)
        || change
            .tags
            .iter()
            .enumerate()
            .any(|(index, tag)| change.tags[..index].contains(tag))
    {
        return Err(Failure::Invalid);
    }
    app.db().set_tags(&id, &change.tags, change.revision)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reconciliation {
    revision: i64,
    evidence: String,
}

async fn reconcile_effects(
    State(app): State<Shared>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(change): Json<Reconciliation>,
) -> Result<StatusCode> {
    app.control(&headers)?;
    if !acceptable(&change.evidence, 8192) {
        return Err(Failure::Invalid);
    }
    app.db()
        .reconcile_effects(&id, change.revision, &change.evidence)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn bind(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(binding): Json<Binding>,
) -> Result<Response> {
    let worker = app.worker(&headers)?;
    if !key(&binding.session_id)
        || !key(&binding.instance_id)
        || !acceptable(&binding.cwd, 4096)
        || !FsPath::new(&binding.cwd).is_absolute()
        || binding
            .session_file
            .as_ref()
            .is_some_and(|s| !acceptable(s, 4096) || !FsPath::new(s).is_absolute())
        || binding
            .activation
            .as_ref()
            .is_some_and(|s| !acceptable(s, 2048))
        || binding.title.as_ref().is_some_and(|s| !acceptable(s, 600))
        || binding
            .text
            .as_ref()
            .is_some_and(|s| !acceptable(s, 30_000))
        || binding.ticket_id.as_ref().is_some_and(|s| !key(s))
    {
        return Err(Failure::Invalid);
    }
    let session = binding.session_id.clone();
    let _action = app.question_action.lock().await;
    let ticket = app.db().bind(binding, worker)?;
    Ok(Json(json!({ "ticketId": ticket, "sessionId": session })).into_response())
}

async fn report(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(report): Json<Report>,
) -> Result<StatusCode> {
    let worker = app.worker(&headers)?;
    if !key(&report.ticket_id)
        || !key(&report.session_id)
        || !key(&report.instance_id)
        || report.question_id.as_ref().is_some_and(|s| !key(s))
        || report
            .summary
            .as_ref()
            .is_some_and(|s| !acceptable(s, 8192))
        || report.node_id.as_ref().is_some_and(|s| !key(s))
        || report.field_count.is_some_and(|n| !(0..=1024).contains(&n))
    {
        return Err(Failure::Invalid);
    }
    // The exact receiving session may anchor a transferred question while
    // its activation mailbox is handling the open request.
    let _action = if report.operation == "accept" {
        None
    } else {
        Some(app.question_action.lock().await)
    };
    app.db().report(&report, worker)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn assigned(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(session): Json<SessionRef>,
) -> Result<Response> {
    let worker = app.worker(&headers)?;
    let questions = app.db().assigned(&session, worker)?;
    Ok(Json(json!({"questions":questions})).into_response())
}

async fn context(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(session): Json<SessionRef>,
) -> Result<Json<SessionContext>> {
    let worker = app.worker(&headers)?;
    Ok(Json(app.db().context(&session, worker)?))
}

async fn launch_child(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(input): Json<ChildInput>,
) -> Result<Response> {
    let worker = app.worker(&headers)?;
    if input.project_id.as_deref().is_some_and(|id| !key(id)) {
        return Err(Failure::Invalid);
    }
    let launch = app.launch.as_ref().ok_or(Failure::Conflict)?;
    let (receipt, replayed) = app.db().enqueue_child(&input, worker, launch)?;
    Ok((
        if replayed {
            StatusCode::OK
        } else {
            StatusCode::ACCEPTED
        },
        Json(receipt),
    )
        .into_response())
}

async fn child_result(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(result): Json<ChildResult>,
) -> Result<StatusCode> {
    let worker = app.worker(&headers)?.ok_or(Failure::Forbidden)?;
    app.db().child_result(&result, worker)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn yield_children(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(input): Json<YieldInput>,
) -> Result<StatusCode> {
    let worker = app.worker(&headers)?.ok_or(Failure::Forbidden)?;
    let launch = app.launch.as_ref().ok_or(Failure::Conflict)?;
    app.db().yield_to_children(&input, worker, launch)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn owner_continuation(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(input): Json<ContinuationInput>,
) -> Result<StatusCode> {
    app.control(&headers)?;
    if !key(&input.event_id)
        || !key(&input.ticket_id)
        || !key(&input.session_id)
        || !key(&input.instance_id)
        || !acceptable(&input.text, 8192)
    {
        return Err(Failure::Invalid);
    }
    app.db().owner_continuation(&input)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn owner_decision(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(decision): Json<DecisionInput>,
) -> Result<StatusCode> {
    app.control(&headers)?;
    if !key(&decision.ticket_id)
        || !key(&decision.session_id)
        || !key(&decision.instance_id)
        || !key(&decision.subject)
        || !key(&decision.node_id)
        || !acceptable(&decision.quote, 30_000)
    {
        return Err(Failure::Invalid);
    }
    app.db().owner_decision(&decision)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn verification_handoff(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(request): Json<Handoff>,
) -> Result<StatusCode> {
    let worker = app.worker(&headers)?.ok_or(Failure::Forbidden)?;
    let launch = app.launch.as_ref().ok_or(Failure::Conflict)?;
    app.db()
        .handoff_for_verification(&request, worker, launch)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Transfer {
    #[serde(flatten)]
    current: QuestionRef,
    to_session_id: String,
}

async fn transfer(
    State(app): State<Shared>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(target): Json<Transfer>,
) -> Result<Response> {
    app.control(&headers)?;
    let _action = app.question_action.lock().await;
    let version = app
        .db()
        .transfer(&id, &target.current, &target.to_session_id)?;
    Ok(Json(json!({"sessionId":target.to_session_id,"version":version})).into_response())
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct OpenReply {
    status: &'static str,
    session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    diagnostic: Option<serde_json::Value>,
}

async fn open(
    State(app): State<Shared>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(target): Json<QuestionRef>,
) -> Response {
    if let Err(error) = app.control(&headers) {
        return error.into_response();
    }
    let key = (id.clone(), target.session_id.clone(), target.version);
    let attempt = {
        let mut active = app.opens.lock().expect("activation lock");
        active.entry(key.clone()).or_default().clone()
    };
    let result = attempt
        .get_or_init(|| async {
            let _action = app.question_action.lock().await;
            let current = app
                .db()
                .target(&id, &target)
                .map_err(|err| (err.status(), None))?;
            let started = std::time::Instant::now();
            let diagnostic = |status: u16, issue: Issue| {
                app.db().open_error(
                    &current.ticket_id,
                    Some(&current.session_id),
                    "question",
                    &issue,
                    status,
                    started,
                )
            };
            let rejected = |issue: Issue| {
                let status = issue.failure.status();
                let report = if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
                    None
                } else {
                    diagnostic(status.as_u16(), issue)
                };
                (status, report)
            };
            let mut reply = OpenReply {
                status: "unavailable",
                session_id: current.session_id.clone(),
                diagnostic: None,
                reason: None,
            };
            let reason = if !current.active {
                "该原生会话当前未确认在线"
            } else if current.activation.is_none() {
                "该原生窗口未提供安全的唤起入口"
            } else if let Some(launch) = &app.launch {
                if let Some(outcome) = launch.activate(&current).await {
                    if outcome.attached() {
                        reply.status = "attached";
                    }
                    reply.reason = outcome.reason;
                    // Drop the database lock before recording a failed second check.
                    let rechecked = app.db().target(&id, &target);
                    let checked = rechecked.map_err(|err| rejected(Issue::stale().cause(err)))?;
                    if checked.instance_id != current.instance_id
                        || checked.run != current.run
                        || !checked.active
                    {
                        return Err(rejected(Issue::stale()));
                    }
                    #[cfg(windows)]
                    if reply.status == "attached"
                        && let Some(token) = checked.run.as_deref()
                        && let Some(host) = crate::terminal::find(token)
                    {
                        tokio::task::spawn_blocking(move || host.show(&checked.session_id))
                            .await
                            .map_err(|_| rejected(Issue::viewer()))?
                            .map_err(|e| rejected(Issue::viewer().cause(e)))?;
                    }
                    if reply.status == "unavailable" {
                        reply.diagnostic = diagnostic(
                            200,
                            Issue::new(
                                "focus_unconfirmed",
                                "定位问题",
                                "未能定位到对应问题",
                                "请核对原会话中的待答是否已变化。",
                            ),
                        );
                    }
                    return Ok(reply);
                }
                "终端未确认已切到原生会话"
            } else {
                "尚未配置原生窗口唤起"
            };
            reply.reason = Some(reason.into());
            reply.diagnostic = diagnostic(
                200,
                Issue::new(
                    "question_unavailable",
                    "打开问题",
                    reason,
                    "打开原会话确认问题是否仍在等待回复。",
                ),
            );
            Ok(reply)
        })
        .await;
    let mut active = app.opens.lock().expect("activation lock");
    if active
        .get(&key)
        .is_some_and(|entry| Arc::ptr_eq(entry, &attempt))
    {
        active.remove(&key);
    }
    match result {
        Ok(reply) => Json(reply.clone()).into_response(),
        Err((status, Some(report))) => (
            *status,
            Json(json!({"error":status.canonical_reason(),"diagnostic":report})),
        )
            .into_response(),
        Err((status, None)) => status_response(*status),
    }
}

async fn stop(
    State(app): State<Shared>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<StatusCode> {
    app.control(&headers)?;
    let revision = headers
        .get("x-ticket-revision")
        .map(|h| {
            h.to_str()
                .ok()
                .and_then(|v| v.parse::<i64>().ok())
                .filter(|v| *v > 0)
                .ok_or(Failure::Invalid)
        })
        .transpose()?;
    app.db().stop(&id, revision)?;
    Ok(StatusCode::OK)
}
