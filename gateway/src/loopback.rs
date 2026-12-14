//! Independent event listener and session activation client.
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, HeaderValue, Request, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use http_body_util::{BodyExt, Full, Limited};
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use std::{env, error::Error, time::Duration};
use subtle::ConstantTimeEq;
use tokio::{
    net::{TcpListener, TcpStream},
    time::timeout,
};

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

fn origin_port(origin: &str) -> Option<u16> {
    origin
        .strip_suffix('/')
        .unwrap_or(origin)
        .strip_prefix("http://127.0.0.1:")
        .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse().ok())
        .filter(|p| *p != 0)
}

// Direct numeric connection. Never use a proxy or redirect credentials.
async fn send(
    port: u16,
    path: &'static str,
    token: &str,
    content_type: HeaderValue,
    body: Bytes,
) -> Result<(StatusCode, HeaderValue, Bytes)> {
    let stream = TcpStream::connect(("127.0.0.1", port)).await?;
    let (mut sender, connection) = http1::handshake(TokioIo::new(stream)).await?;
    let request = Request::post(path)
        .header(header::HOST, format!("127.0.0.1:{port}"))
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONNECTION, "close")
        .body(Full::new(body))?;
    // Drive a single exchange. The caller's timeout drops the socket too.
    let exchange = async {
        let response = sender.send_request(request).await?;
        if response.status().is_redirection() {
            return Err("redirect refused".into());
        }
        let (parts, body) = response.into_parts();
        let content_type = parts
            .headers
            .get(header::CONTENT_TYPE)
            .cloned()
            .unwrap_or(HeaderValue::from_static("application/json"));
        let bytes = Limited::new(body, 128 * 1024).collect().await?.to_bytes();
        Ok((parts.status, content_type, bytes))
    };
    tokio::pin!(exchange);
    tokio::select! {
        result = &mut exchange => result,
        result = connection => { result?; exchange.await }
    }
}

#[derive(Clone)]
struct Listener {
    gateway: u16,
    source: String,
    bearer: String,
}

pub async fn listen() -> std::result::Result<(), Box<dyn Error>> {
    let origin = env::var("OMP_WORKBENCH_URL").unwrap_or_else(|_| "http://127.0.0.1:41741".into());
    let gateway = origin_port(&origin).ok_or("expected http://127.0.0.1:<port>")?;
    let source = super::local::required("OMP_WORKBENCH_SOURCE_TOKEN")?;
    let token = super::local::required("OMP_WORKBENCH_LISTENER_TOKEN")?;
    super::check_tokens(&source, &token)?;
    let port = env::var("OMP_WORKBENCH_LISTENER_PORT")
        .unwrap_or_else(|_| "0".into())
        .parse::<u16>()?;
    let socket = TcpListener::bind(("127.0.0.1", port)).await?;
    let app = Router::new()
        .route("/events", post(event))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .with_state(Listener {
            gateway,
            source,
            bearer: format!("Bearer {token}"),
        });
    println!("OMP_WORKBENCH_LISTENER_URL=http://{}", socket.local_addr()?);
    axum::serve(socket, app)
        .with_graceful_shutdown(super::shutdown())
        .await?;
    Ok(())
}

async fn event(State(listener): State<Listener>, headers: HeaderMap, body: Bytes) -> Response {
    let mut auth = headers.get_all(header::AUTHORIZATION).iter();
    if !auth
        .next()
        .is_some_and(|v| bool::from(v.as_bytes().ct_eq(listener.bearer.as_bytes())))
        || auth.next().is_some()
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Ok(value) = serde_json::from_slice::<Value>(&body) else {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"error":"Expected a JSON event"})),
        )
            .into_response();
    };
    let path = match value["kind"].as_str() {
        Some("request") => "/v2/inbox",
        Some("deployment") => "/v2/context",
        _ => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({"error":"Unsupported event kind"})),
            )
                .into_response();
        }
    };
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .cloned()
        .unwrap_or(HeaderValue::from_static("application/json"));
    match timeout(
        Duration::from_millis(3500),
        send(listener.gateway, path, &listener.source, content_type, body),
    )
    .await
    {
        Ok(Ok((status, mime, data))) => {
            (status, [(header::CONTENT_TYPE, mime)], data).into_response()
        }
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"error":"Gateway response unavailable. Retry with the same event ID."})),
        )
            .into_response(),
    }
}

pub async fn contact(mut target: Value) -> Result<Value> {
    let activation = target
        .as_object_mut()
        .and_then(|o| o.remove("activation"))
        .ok_or("missing endpoint")?;
    let (port, key) = activation
        .as_str()
        .and_then(|s| s.split_once(':'))
        .ok_or("invalid endpoint")?;
    if key.len() != 36 || uuid::Uuid::parse_str(key).is_err() {
        return Err("invalid capability".into());
    }
    let (status, _, body) = send(
        port.parse()?,
        "/open",
        key,
        HeaderValue::from_static("application/json"),
        serde_json::to_vec(&target)?.into(),
    )
    .await?;
    if !status.is_success() {
        return Err("session unavailable".into());
    }
    Ok(serde_json::from_slice(&body)?)
}

async fn open(target: Value) -> Result<Value> {
    let outcome: super::launch::ActivationOutcome = serde_json::from_value(contact(target).await?)?;
    Ok(serde_json::to_value(outcome)?)
}

pub async fn activate() {
    use std::io::Read;
    let input = serde_json::from_reader(std::io::stdin().take(64 * 1024));
    let result = match input {
        Ok(target) => timeout(Duration::from_millis(1200), open(target))
            .await
            .ok()
            .and_then(|r| r.ok()),
        Err(_) => None,
    };
    println!(
        "{}",
        result.unwrap_or_else(
            || json!({"status":"unavailable","reason":"原生会话未能确认入口，请从原窗口继续"})
        )
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strict_loopback() {
        assert_eq!(origin_port("http://127.0.0.1:41741/"), Some(41741));
        for bad in [
            "https://127.0.0.1:80",
            "http://localhost:80",
            "http://127.0.0.1:0",
            "http://127.0.0.1:1@host",
            "http://127.0.0.1:1/else",
            "http://127.0.0.1:1?",
        ] {
            assert!(origin_port(bad).is_none());
        }
    }
}
