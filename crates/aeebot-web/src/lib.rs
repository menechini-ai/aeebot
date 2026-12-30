//! Aeebot web UI — a small browser front end served by the `aeebot` binary.
//!
//! Inspired by nanobot's WebUI: a topic list, a chat thread with live tool
//! activity, and a status panel. The front end is three embedded static files
//! (no Node build step), so it ships inside the single static binary.
//!
//! # Security
//!
//! * Binds to loopback by default.
//! * Every `/api/*` request needs `Authorization: Bearer <token>`. The token is
//!   random per start and handed to the browser in the URL fragment, which is
//!   never sent over the network.
//! * Strict CSP, no inline script/style, `nosniff`, no framing.
//! * Chat session ids are validated (`[a-f0-9-]{1,40}`), so they can never
//!   escape the `web:` session namespace.

use std::convert::Infallible;
use std::sync::Arc;

use aeebot_agent::{AgentEvent, AgentLoop};
use aeebot_core::bus::types::InboundMessage;
use aeebot_core::types::Message;
use anyhow::Context;
use axum::{
    extract::{Path, Request, State},
    http::{header, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{delete, get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::{mpsc, Mutex};
use tokio_stream::{wrappers::UnboundedReceiverStream, StreamExt};
use tracing::{info, warn};

/// Channel name used for web sessions (`web:<id>`).
const CHANNEL: &str = "web";
/// Largest accepted chat message, in characters.
const MAX_MESSAGE_CHARS: usize = 20_000;
/// Tool output sent to the browser is cut to this many characters.
const MAX_TOOL_RESULT_CHARS: usize = 4_000;

const INDEX_HTML: &str = include_str!("../assets/index.html");
const APP_JS: &str = include_str!("../assets/app.js");
const STYLE_CSS: &str = include_str!("../assets/style.css");

/// Shared server state.
#[derive(Clone)]
pub struct AppState {
    agent: Arc<AgentLoop>,
    token: Arc<String>,
    /// The agent's tool context (message/spawn) is per-agent, so chats run
    /// one at a time.
    chat_lock: Arc<Mutex<()>>,
}

/// Generate a random 256-bit access token (hex).
pub fn generate_token() -> anyhow::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("random token: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Build the router (exposed for tests and embedding).
pub fn router(agent: Arc<AgentLoop>, token: String) -> Router {
    let state = AppState {
        agent,
        token: Arc::new(token),
        chat_lock: Arc::new(Mutex::new(())),
    };

    let api = Router::new()
        .route("/status", get(status))
        .route("/sessions", get(list_sessions))
        .route("/sessions/{id}/messages", get(session_messages))
        .route("/sessions/{id}", delete(delete_session))
        .route("/chat", post(chat))
        .route_layer(middleware::from_fn_with_state(state.clone(), require_token));

    Router::new()
        .route(
            "/",
            get(|| async { asset("text/html; charset=utf-8", INDEX_HTML) }),
        )
        .route(
            "/app.js",
            get(|| async { asset("text/javascript; charset=utf-8", APP_JS) }),
        )
        .route(
            "/style.css",
            get(|| async { asset("text/css; charset=utf-8", STYLE_CSS) }),
        )
        .nest("/api", api)
        .layer(middleware::from_fn(security_headers))
        .with_state(state)
}

/// Serve the web UI until the process stops.
pub async fn serve(
    agent: Arc<AgentLoop>,
    host: &str,
    port: u16,
    token: String,
) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind((host, port))
        .await
        .with_context(|| format!("cannot bind {host}:{port}"))?;
    let addr = listener.local_addr()?;
    info!(%addr, "web UI listening");
    axum::serve(listener, router(agent, token))
        .await
        .context("web server failed")
}

// ─────────────────────────────────────────────
// Middleware
// ─────────────────────────────────────────────

fn asset(content_type: &'static str, body: &'static str) -> Response {
    ([(header::CONTENT_TYPE, content_type)], body).into_response()
}

async fn security_headers(req: Request, next: Next) -> Response {
    let mut resp = next.run(req).await;
    let h = resp.headers_mut();
    for (name, value) in [
        (
            "content-security-policy",
            "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; \
             connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
        ),
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "no-referrer"),
        ("cache-control", "no-store"),
    ] {
        h.insert(
            header::HeaderName::from_static(name),
            HeaderValue::from_static(value),
        );
    }
    resp
}

/// Constant-time equality, so token checks do not leak length-prefix timing.
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn require_token(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let ok = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|t| ct_eq(t.as_bytes(), state.token.as_bytes()));
    if ok {
        next.run(req).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error": "unauthorized"})),
        )
            .into_response()
    }
}

// ─────────────────────────────────────────────
// Helpers
// ─────────────────────────────────────────────

type ApiError = (StatusCode, Json<Value>);

fn api_error(status: StatusCode, msg: &str) -> ApiError {
    (status, Json(json!({"error": msg})))
}

/// Session ids are lowercase hex and dashes only, at most 40 chars.
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 40
        && id
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f' | b'-'))
}

fn new_id() -> String {
    let mut bytes = [0u8; 8];
    // Falls back to the clock if the OS RNG is unavailable.
    if getrandom::fill(&mut bytes).is_err() {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        bytes.copy_from_slice(&(n as u64).to_le_bytes());
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max).collect();
    out.push('…');
    out
}

/// Text of a user/assistant message, if it has any.
fn visible_text(msg: &Message) -> Option<(&'static str, String)> {
    let v = serde_json::to_value(msg).ok()?;
    let role = match v.get("role")?.as_str()? {
        "user" => "user",
        "assistant" => "assistant",
        _ => return None,
    };
    let text = match v.get("content")? {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => return None,
    };
    (!text.trim().is_empty()).then_some((role, text))
}

// ─────────────────────────────────────────────
// Handlers
// ─────────────────────────────────────────────

async fn status(State(state): State<AppState>) -> Json<Value> {
    let tools: Vec<Value> = state
        .agent
        .tools()
        .get_definitions()
        .iter()
        .map(|d| json!({"name": d.function.name, "description": d.function.description}))
        .collect();
    Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "model": state.agent.model(),
        "tools": tools,
    }))
}

async fn list_sessions(State(state): State<AppState>) -> Json<Value> {
    let prefix = format!("{CHANNEL}:");
    let sessions = state.agent.sessions();
    let mut out = Vec::new();
    for s in sessions.list_sessions() {
        let Some(id) = s.key.strip_prefix(&prefix) else {
            continue;
        };
        if !valid_id(id) {
            continue;
        }
        let title = sessions
            .get_history(&s.key, 1000)
            .iter()
            .find_map(|m| visible_text(m).filter(|(role, _)| *role == "user"))
            .map(|(_, text)| truncate_chars(text.lines().next().unwrap_or(""), 60))
            .unwrap_or_else(|| "New topic".into());
        out.push(json!({
            "id": id,
            "title": title,
            "created_at": s.created_at,
            "updated_at": s.updated_at,
        }));
    }
    Json(json!({"sessions": out}))
}

async fn session_messages(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    if !valid_id(&id) {
        return Err(api_error(StatusCode::BAD_REQUEST, "invalid session id"));
    }
    let messages: Vec<Value> = state
        .agent
        .sessions()
        .get_history(&format!("{CHANNEL}:{id}"), 1000)
        .iter()
        .filter_map(visible_text)
        .map(|(role, content)| json!({"role": role, "content": content}))
        .collect();
    Ok(Json(json!({"messages": messages})))
}

async fn delete_session(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    if !valid_id(&id) {
        return Err(api_error(StatusCode::BAD_REQUEST, "invalid session id"));
    }
    let deleted = state.agent.sessions().delete(&format!("{CHANNEL}:{id}"));
    Ok(Json(json!({"deleted": deleted})))
}

#[derive(Deserialize)]
struct ChatRequest {
    /// Existing session id; omit to start a new topic.
    session: Option<String>,
    message: String,
}

/// Run one agent turn and stream its progress as server-sent events:
/// `session`, `tool_call`, `tool_result`, then `message` or `error`.
async fn chat(
    State(state): State<AppState>,
    Json(req): Json<ChatRequest>,
) -> Result<Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let message = req.message.trim().to_string();
    if message.is_empty() {
        return Err(api_error(StatusCode::BAD_REQUEST, "message is empty"));
    }
    if message.chars().count() > MAX_MESSAGE_CHARS {
        return Err(api_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "message is too long",
        ));
    }
    let id = match req.session {
        Some(id) if valid_id(&id) => id,
        Some(_) => return Err(api_error(StatusCode::BAD_REQUEST, "invalid session id")),
        None => new_id(),
    };

    let (out_tx, out_rx) = mpsc::unbounded_channel::<Event>();
    let send = move |tx: &mpsc::UnboundedSender<Event>, name: &str, data: Value| {
        let _ = tx.send(Event::default().event(name).data(data.to_string()));
    };
    send(&out_tx, "session", json!({"id": id}));

    tokio::spawn(async move {
        // One turn at a time: tool context is shared by the whole agent.
        let _turn = state.chat_lock.lock().await;

        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<AgentEvent>();
        let agent = Arc::clone(&state.agent);
        let inbound = InboundMessage::new(CHANNEL, "web-user", &id, &message);
        let worker = tokio::spawn(async move {
            agent
                .process_message_with_events(&inbound, Some(&ev_tx))
                .await
        });

        while let Some(event) = ev_rx.recv().await {
            match event {
                AgentEvent::ToolCall {
                    id,
                    name,
                    arguments,
                } => send(
                    &out_tx,
                    "tool_call",
                    json!({"id": id, "name": name, "arguments": arguments}),
                ),
                AgentEvent::ToolResult {
                    id,
                    name,
                    ok,
                    result,
                } => send(
                    &out_tx,
                    "tool_result",
                    json!({
                        "id": id,
                        "name": name,
                        "ok": ok,
                        "result": truncate_chars(&result, MAX_TOOL_RESULT_CHARS),
                    }),
                ),
            }
        }

        match worker.await {
            Ok(Ok(reply)) => send(&out_tx, "message", json!({"content": reply.content})),
            Ok(Err(e)) => {
                warn!(error = %e, "web chat failed");
                send(&out_tx, "error", json!({"message": e.to_string()}))
            }
            Err(e) => send(
                &out_tx,
                "error",
                json!({"message": format!("agent crashed: {e}")}),
            ),
        }
    });

    let stream = UnboundedReceiverStream::new(out_rx).map(Ok::<_, Infallible>);
    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}

#[cfg(test)]
mod tests;
