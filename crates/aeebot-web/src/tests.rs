use super::*;
use aeebot_core::bus::queue::MessageBus;
use aeebot_core::session::manager::SessionManager;
use aeebot_core::types::{LlmResponse, ToolCall, ToolDefinition};
use aeebot_providers::traits::{LlmProvider, LlmRequestConfig};
use async_trait::async_trait;
use axum::body::Body;
use axum::http::Request as HttpRequest;
use tower::ServiceExt;

const TOKEN: &str = "test-token";

struct ScriptedProvider(std::sync::Mutex<Vec<LlmResponse>>);

#[async_trait]
impl LlmProvider for ScriptedProvider {
    async fn chat(
        &self,
        _m: &[Message],
        _t: Option<&[ToolDefinition]>,
        _model: &str,
        _c: &LlmRequestConfig,
    ) -> LlmResponse {
        let mut q = self.0.lock().unwrap();
        if q.is_empty() {
            LlmResponse::error("(no more responses)")
        } else {
            q.remove(0)
        }
    }
    fn default_model(&self) -> &str {
        "mock-model"
    }
    fn display_name(&self) -> &str {
        "Mock"
    }
}

fn app(responses: Vec<LlmResponse>) -> (Router, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("ws");
    std::fs::create_dir_all(&workspace).unwrap();
    let sessions = SessionManager::new(Some(dir.path().join("sessions"))).unwrap();
    let agent = AgentLoop::new(
        Arc::new(MessageBus::new(10)),
        Arc::new(ScriptedProvider(std::sync::Mutex::new(responses))),
        workspace,
        None,
        Some(5),
        None,
        None,
        false,
        Some(sessions),
        None,
    );
    (router(Arc::new(agent), TOKEN.into()), dir)
}

fn req(method: &str, uri: &str, auth: bool, body: Option<Value>) -> HttpRequest<Body> {
    let mut b = HttpRequest::builder().method(method).uri(uri);
    if auth {
        b = b.header("authorization", format!("Bearer {TOKEN}"));
    }
    match body {
        Some(v) => b
            .header("content-type", "application/json")
            .body(Body::from(v.to_string()))
            .unwrap(),
        None => b.body(Body::empty()).unwrap(),
    }
}

async fn body_string(resp: Response) -> String {
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20)
        .await
        .unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

fn text(s: &str) -> LlmResponse {
    LlmResponse {
        content: Some(s.into()),
        ..Default::default()
    }
}

#[tokio::test]
async fn static_assets_are_public_with_security_headers() {
    let (app, _d) = app(vec![]);
    for (path, ct) in [
        ("/", "text/html"),
        ("/app.js", "text/javascript"),
        ("/style.css", "text/css"),
    ] {
        let resp = app
            .clone()
            .oneshot(req("GET", path, false, None))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{path}");
        assert!(resp.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with(ct));
        assert!(resp.headers()["content-security-policy"]
            .to_str()
            .unwrap()
            .contains("script-src 'self'"));
        assert_eq!(resp.headers()["x-content-type-options"], "nosniff");
    }
}

#[tokio::test]
async fn api_requires_token() {
    let (app, _d) = app(vec![]);
    for (m, p) in [
        ("GET", "/api/status"),
        ("GET", "/api/sessions"),
        ("DELETE", "/api/sessions/abc"),
        ("POST", "/api/chat"),
    ] {
        let resp = app.clone().oneshot(req(m, p, false, None)).await.unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "{m} {p}");
    }
    let mut bad = req("GET", "/api/status", false, None);
    bad.headers_mut()
        .insert("authorization", "Bearer nope".parse().unwrap());
    assert_eq!(
        app.oneshot(bad).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn status_lists_model_and_tools() {
    let (app, _d) = app(vec![]);
    let resp = app
        .oneshot(req("GET", "/api/status", true, None))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let v: Value = serde_json::from_str(&body_string(resp).await).unwrap();
    assert_eq!(v["model"], "mock-model");
    let names: Vec<&str> = v["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(names.contains(&"read_file") && names.contains(&"web_search"));
}

#[tokio::test]
async fn chat_streams_events_and_persists_the_topic() {
    let tool_turn = LlmResponse {
        content: None,
        tool_calls: vec![ToolCall::new("call-1", "list_dir", r#"{"path":"."}"#)],
        ..Default::default()
    };
    let (app, _d) = app(vec![tool_turn, text("Done: **listed**")]);

    let resp = app
        .clone()
        .oneshot(req(
            "POST",
            "/api/chat",
            true,
            Some(json!({"message": "list files"})),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let stream = body_string(resp).await;
    let order: Vec<&str> = [
        "event: session",
        "event: tool_call",
        "event: tool_result",
        "event: message",
    ]
    .iter()
    .map(|needle| {
        assert!(stream.contains(needle), "missing {needle} in:\n{stream}");
        *needle
    })
    .collect();
    let pos: Vec<usize> = order.iter().map(|n| stream.find(n).unwrap()).collect();
    assert!(
        pos.windows(2).all(|w| w[0] < w[1]),
        "events out of order:\n{stream}"
    );
    assert!(stream.contains("Done: **listed**"));

    // The topic is listed, titled by its first message, and its history is readable.
    let list = app
        .clone()
        .oneshot(req("GET", "/api/sessions", true, None))
        .await
        .unwrap();
    let v: Value = serde_json::from_str(&body_string(list).await).unwrap();
    let s = &v["sessions"][0];
    assert_eq!(s["title"], "list files");
    let id = s["id"].as_str().unwrap().to_string();

    let msgs = app
        .clone()
        .oneshot(req(
            "GET",
            &format!("/api/sessions/{id}/messages"),
            true,
            None,
        ))
        .await
        .unwrap();
    let v: Value = serde_json::from_str(&body_string(msgs).await).unwrap();
    assert_eq!(
        v["messages"][0],
        json!({"role": "user", "content": "list files"})
    );
    assert_eq!(v["messages"][1]["role"], "assistant");

    // Deleting removes it.
    let del = app
        .clone()
        .oneshot(req("DELETE", &format!("/api/sessions/{id}"), true, None))
        .await
        .unwrap();
    assert_eq!(del.status(), StatusCode::OK);
    let list = app
        .oneshot(req("GET", "/api/sessions", true, None))
        .await
        .unwrap();
    let v: Value = serde_json::from_str(&body_string(list).await).unwrap();
    assert!(v["sessions"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn chat_validates_input() {
    let (app, _d) = app(vec![]);
    for body in [
        json!({"message": "   "}),
        json!({"message": "hi", "session": "../../etc/passwd"}),
        json!({"message": "hi", "session": "ABC"}),
    ] {
        let resp = app
            .clone()
            .oneshot(req("POST", "/api/chat", true, Some(body.clone())))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{body}");
    }
    let huge = "x".repeat(MAX_MESSAGE_CHARS + 1);
    let resp = app
        .oneshot(req(
            "POST",
            "/api/chat",
            true,
            Some(json!({"message": huge})),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[test]
fn id_and_token_helpers() {
    assert!(valid_id("a1b2-c3") && valid_id(&"a".repeat(40)));
    for bad in ["", "A", "../x", "a b", &"a".repeat(41)] {
        assert!(!valid_id(bad), "{bad:?}");
    }
    assert!(valid_id(&new_id()));
    let (a, b) = (generate_token().unwrap(), generate_token().unwrap());
    assert_eq!(a.len(), 64);
    assert_ne!(a, b);
    assert!(ct_eq(b"abc", b"abc") && !ct_eq(b"abc", b"abd") && !ct_eq(b"abc", b"ab"));
}
