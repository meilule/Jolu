//! `DirectBridge` 综合单测与集成测试（Axum + Mock HTTP 上游）。

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::to_bytes;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Router;
use serde_json::{json, Value};

use super::codec::{resolve_effective_model, supports_bridge, BridgeConversion, CallerProtocol};
use super::snapshot::{sha256_bytes, DirectBridgeTarget};
use crate::agents::wiring::store::TierModels;
use crate::gateway::mask::config::Action;
use crate::gateway::mask::{test_support::GATE as MASK_GATE, Policy};
use crate::proxy::ProxyDeps;

#[derive(Clone, Debug)]
struct CapturedReq {
    path: String,
    query: String,
    headers: HashMap<String, String>,
    body: String,
}

async fn spawn_mock_upstream<F, Fut>(handler: F) -> (String, Arc<Mutex<Vec<CapturedReq>>>)
where
    F: Fn(CapturedReq) -> Fut + Clone + Send + Sync + 'static,
    Fut: std::future::Future<Output = Response> + Send + 'static,
{
    let captured = Arc::new(Mutex::new(Vec::new()));
    let cap_clone = captured.clone();
    let app = Router::new().fallback(move |req: Request| {
        let cap = cap_clone.clone();
        let handler = handler.clone();
        async move {
            let path = req.uri().path().to_string();
            let query = req.uri().query().unwrap_or("").to_string();
            let mut headers = HashMap::new();
            for (k, v) in req.headers() {
                if let Ok(s) = v.to_str() {
                    headers.insert(k.as_str().to_ascii_lowercase(), s.to_string());
                }
            }
            let bytes = to_bytes(req.into_body(), 16 << 20).await.unwrap_or_default();
            let body = String::from_utf8_lossy(&bytes).to_string();
            let rec = CapturedReq { path, query, headers, body };
            cap.lock().unwrap().push(rec.clone());
            handler(rec).await
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), captured)
}

async fn spawn_router(app: Router) -> (String, SocketAddr) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    (format!("http://{addr}"), addr)
}

fn http_client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

fn refresh_test_snapshot(deps: &Arc<ProxyDeps>) {
    crate::gateway::route_log::flush();
    crate::gateway::runtime_state::invalidate_global();
    deps.runtime_state.warm(&deps.db);
}

fn seed_bridge(
    conn: &rusqlite::Connection,
    agent: &str,
    conn_id: &str,
    upstream_proto: &str,
    caller_proto: &str,
    base_url: &str,
    secret: &str,
    token: &str,
    default_model: Option<&str>,
    tiers: Option<TierModels>,
) {
    conn.execute(
        "INSERT OR REPLACE INTO connections(
            id, platform, kind, name, secret, masked, base_url, protocol,
            serve_enabled, created_ms, slug, status, models_json, unredacted, budget_action
        ) VALUES(?1, 'custom', 'api', ?2, ?3, '****', ?4, ?5, 0, 1, ?6, 'connected', ?7, 0, 'alert')",
        rusqlite::params![
            conn_id,
            format!("Conn-{conn_id}"),
            secret,
            base_url,
            upstream_proto,
            format!("slug-{conn_id}"),
            r#"["m-list-1","m-list-2"]"#,
        ],
    )
    .unwrap();

    let applied = json!({
        "mode": "direct_bridge",
        "connection_id": conn_id,
        "direct_upstream_protocol": upstream_proto,
        "direct_caller_protocol": caller_proto,
        "direct_base_url": base_url,
        "token": token,
        "model": default_model,
        "tiers": tiers,
    })
    .to_string();

    conn.execute("INSERT OR IGNORE INTO agents(id) VALUES(?1)", [agent])
        .unwrap();

    conn.execute(
        "INSERT OR REPLACE INTO agent_wiring(agent_id, instance_id, owner, state, original_json, applied_json, token, wired_ms)
         VALUES(?1, 'default', 'direct', 'wired', NULL, ?2, ?3, 1)",
        rusqlite::params![agent, applied, token],
    )
    .unwrap();
}

fn deps_with_hooks(
    lan_shared: bool,
    circuit_hits: Arc<AtomicUsize>,
    quota_stale_hits: Arc<Mutex<Vec<String>>>,
) -> Arc<ProxyDeps> {
    let base = crate::proxy::test_support::bare_deps();
    let (shutdown_tx, _) = tokio::sync::watch::channel(false);
    let runtime_state = Arc::new(crate::gateway::runtime_state::GatewayRuntimeState::from_db(&base.db));
    Arc::new(ProxyDeps {
        client: base.client.clone(),
        db: base.db.clone(),
        upstreams: HashMap::new(),
        pending: base.pending.clone(),
        consecutive_failures: Arc::new(std::sync::atomic::AtomicU32::new(0)),
        fallback_enabled: true,
        key_index: Mutex::new(Default::default()),
        shutdown: Arc::new(shutdown_tx),
        on_fallback: Arc::new(|_| {}),
        pool_index: Some(Mutex::new(crate::gateway::route::PoolIndex::new())),
        gateway_default_connection: None,
        affinity: None,
        cooldowns: None,
        claude_sessions: None,
        circuit_threshold: 1,
        live_circuit_threshold: None,
        on_circuit: Arc::new(move |_| {
            circuit_hits.fetch_add(1, Ordering::Relaxed);
        }),
        on_activity: Arc::new(|_, _| {}),
        on_quota_stale: Arc::new(move |cid| {
            quota_stale_hits.lock().unwrap().push(cid.to_string());
        }),
        gateway_auth_relaxed: true,
        gateway_lan_shared: lan_shared,
        request_uids: Default::default(),
        runtime_state,
    })
}

#[test]
fn matrix_4x4_frozen_rules_and_chinese_errors() {
    assert_eq!(supports_bridge(CallerProtocol::Anthropic, "anthropic"), Ok(BridgeConversion::PassThrough));
    assert_eq!(supports_bridge(CallerProtocol::Chat, "openai"), Ok(BridgeConversion::PassThrough));
    assert_eq!(supports_bridge(CallerProtocol::Responses, "openai_responses"), Ok(BridgeConversion::PassThrough));
    assert_eq!(supports_bridge(CallerProtocol::Gemini, "gemini"), Ok(BridgeConversion::PassThrough));

    assert_eq!(supports_bridge(CallerProtocol::Anthropic, "openai"), Ok(BridgeConversion::AnthropicToChat));
    assert_eq!(supports_bridge(CallerProtocol::Chat, "anthropic"), Ok(BridgeConversion::ChatToAnthropic));
    assert_eq!(supports_bridge(CallerProtocol::Responses, "openai"), Ok(BridgeConversion::ResponsesToChat));
    assert_eq!(supports_bridge(CallerProtocol::Responses, "anthropic"), Ok(BridgeConversion::ResponsesToAnthropic));
    assert_eq!(supports_bridge(CallerProtocol::Gemini, "openai"), Ok(BridgeConversion::GeminiToChat));

    assert_eq!(
        supports_bridge(CallerProtocol::Anthropic, "openai_responses").unwrap_err(),
        "暂不支持从 Anthropic 协议转换到 OpenAI Responses"
    );
    assert_eq!(
        supports_bridge(CallerProtocol::Anthropic, "gemini").unwrap_err(),
        "暂不支持从 Anthropic 协议转换到 Gemini"
    );
    assert_eq!(
        supports_bridge(CallerProtocol::Chat, "openai_responses").unwrap_err(),
        "暂不支持从 OpenAI Chat 协议转换到 OpenAI Responses"
    );
    assert_eq!(
        supports_bridge(CallerProtocol::Chat, "gemini").unwrap_err(),
        "暂不支持从 OpenAI Chat 协议转换到 Gemini"
    );
    assert_eq!(
        supports_bridge(CallerProtocol::Responses, "gemini").unwrap_err(),
        "暂不支持从 Responses 协议转换到 Gemini"
    );
    assert_eq!(
        supports_bridge(CallerProtocol::Gemini, "anthropic").unwrap_err(),
        "暂不支持从 Gemini 协议转换到 Anthropic"
    );
    assert_eq!(
        supports_bridge(CallerProtocol::Gemini, "openai_responses").unwrap_err(),
        "暂不支持从 Gemini 协议转换到 OpenAI Responses"
    );
}

#[test]
fn model_override_precedence_tier_then_default_then_bare_cli() {
    let mut target = DirectBridgeTarget {
        agent: "claude".into(),
        connection_id: "c1".into(),
        connection_name: "C1".into(),
        connection_slug: "c1".into(),
        platform: "custom".into(),
        kind: "api".into(),
        slug: Some("c1".into()),
        secret: "sk".into(),
        upstream_protocol: "openai".into(),
        caller_protocol: "anthropic".into(),
        upstream_base_url: "https://example.com".into(),
        default_model: Some("def-model[1m]:high".into()),
        tier_models: Some(TierModels {
            opus: Some("tier-opus:max".into()),
            sonnet: Some("tier-sonnet".into()),
            haiku: None,
            fable: None,
            auto_mode: None,
        }),
        unredacted: false,
        blocking_budget: false,
        bridge_token_sha256: sha256_bytes("tok"),
        paused: false,
        status: "connected".into(),
        connection_exists: true,
        models_json: Vec::new(),
    };

    assert_eq!(resolve_effective_model("claude-opus-4-6[1m]", &target), "tier-opus");
    assert_eq!(resolve_effective_model("tier-sonnet", &target), "tier-sonnet");
    assert_eq!(resolve_effective_model("claude-haiku-4-5", &target), "def-model");

    target.tier_models = None;
    assert_eq!(resolve_effective_model("gpt-4o", &target), "def-model");

    target.default_model = None;
    assert_eq!(resolve_effective_model("gpt-4o[1m]:low", &target), "gpt-4o");
}

#[tokio::test]
async fn passthrough_all_four_protocols_and_header_hygiene() {
    let (mock_url, captured) = spawn_mock_upstream(|req: CapturedReq| async move {
        if req.path.contains(":streamGenerateContent") {
            (
                StatusCode::OK,
                [("content-type", "text/event-stream")],
                "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"gem-ok\"}]}}]}\n\n",
            )
                .into_response()
        } else {
            (
                StatusCode::OK,
                [("content-type", "application/json")],
                json!({"ok": true, "path": req.path, "query": req.query}).to_string(),
            )
                .into_response()
        }
    })
    .await;

    let deps = crate::proxy::test_support::bare_deps();
    {
        let conn = deps.db.lock().unwrap();
        seed_bridge(&conn, "claude", "c-ant", "anthropic", "anthropic", &mock_url, "sk-real-ant", "jolu-bridge-claude-1", None, None);
        seed_bridge(&conn, "opencode", "c-chat", "openai", "openai", &mock_url, "sk-real-chat", "jolu-bridge-opencode-1", None, None);
        seed_bridge(&conn, "codex", "c-resp", "openai_responses", "openai_responses", &mock_url, "sk-real-resp", "jolu-bridge-codex-1", None, None);
        seed_bridge(&conn, "gemini", "c-gem", "gemini", "gemini", &mock_url, "sk-real-gem", "jolu-bridge-gemini-1", None, None);
    }
    refresh_test_snapshot(&deps);

    let (base, _) = spawn_router(super::router(deps)).await;
    let client = http_client();

    // 1. Anthropic passthrough + header hygiene
    let r = client
        .post(format!("{base}/direct/claude/v1/messages?beta=true"))
        .header("content-type", "application/json")
        .header("x-api-key", "jolu-bridge-claude-1")
        .header("x-jolu-session", "leak-me")
        .header("authorization", "Bearer wrong-caller-auth")
        .body(r#"{"model":"claude-sonnet-4-6","max_tokens":8,"messages":[{"role":"user","content":"hi"}]}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::OK);

    // 2. Chat passthrough
    let r = client
        .post(format!("{base}/direct/opencode/v1/chat/completions"))
        .header("content-type", "application/json")
        .header("authorization", "Bearer jolu-bridge-opencode-1")
        .body(r#"{"model":"gpt-4o","messages":[{"role":"user","content":"hi"}]}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::OK);

    // 3. Responses passthrough
    let r = client
        .post(format!("{base}/direct/codex/backend-api/codex/responses"))
        .header("content-type", "application/json")
        .header("authorization", "Bearer jolu-bridge-codex-1")
        .body(r#"{"model":"gpt-5","input":"hi"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::OK);

    // 4. Gemini passthrough (stream + x-goog-api-key + ?alt=sse) + countTokens
    let r = client
        .post(format!("{base}/direct/gemini/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse"))
        .header("content-type", "application/json")
        .header("x-goog-api-key", "jolu-bridge-gemini-1")
        .body(r#"{"contents":[{"role":"user","parts":[{"text":"hi"}]}]}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::OK);
    let gem_body = r.text().await.unwrap();
    assert!(gem_body.contains("gem-ok"));

    let count_r = client
        .post(format!("{base}/direct/gemini/v1beta/models/gemini-2.5-flash:countTokens"))
        .header("content-type", "application/json")
        .header("x-goog-api-key", "jolu-bridge-gemini-1")
        .body(r#"{"contents":[{"parts":[{"text":"12345678"}]}]}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(count_r.status(), reqwest::StatusCode::OK);

    let reqs = captured.lock().unwrap();
    assert_eq!(reqs.len(), 4);
    assert_eq!(reqs[0].path, "/v1/messages");
    assert_eq!(reqs[0].query, "beta=true");
    assert_eq!(reqs[0].headers.get("x-api-key").map(String::as_str), Some("sk-real-ant"));
    assert!(!reqs[0].headers.contains_key("x-jolu-session"));
    assert!(!reqs[0].headers.contains_key("authorization"));

    assert_eq!(reqs[1].path, "/v1/chat/completions");
    assert_eq!(reqs[1].headers.get("authorization").map(String::as_str), Some("Bearer sk-real-chat"));

    assert_eq!(reqs[2].path, "/v1/responses");
    assert_eq!(reqs[2].headers.get("authorization").map(String::as_str), Some("Bearer sk-real-resp"));

    assert_eq!(reqs[3].path, "/v1beta/models/gemini-2.5-flash:streamGenerateContent");
    assert_eq!(reqs[3].query, "alt=sse");
    assert_eq!(reqs[3].headers.get("x-goog-api-key").map(String::as_str), Some("sk-real-gem"));
    assert!(!reqs[3].headers.contains_key("authorization"));
}

#[tokio::test]
async fn cross_protocol_conversions_stream_non_stream_and_tool_calls() {
    let (mock_url, captured) = spawn_mock_upstream(|req: CapturedReq| async move {
        let body_json: Value = serde_json::from_str(&req.body).unwrap_or(Value::Null);
        let is_stream = body_json.get("stream").and_then(Value::as_bool).unwrap_or(false);
        if req.path == "/v1/chat/completions" {
            if is_stream {
                let sse = concat!(
                    "data: {\"id\":\"chatcmpl-1\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"hello \"},\"finish_reason\":null}]}\n\n",
                    "data: {\"id\":\"chatcmpl-1\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"type\":\"function\",\"function\":{\"name\":\"get_weather\",\"arguments\":\"{\\\"city\\\":\\\"BJ\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":4,\"total_tokens\":14}}\n\n",
                    "data: [DONE]\n\n"
                );
                return (StatusCode::OK, [("content-type", "text/event-stream")], sse).into_response();
            }
            return (
                StatusCode::OK,
                [("content-type", "application/json")],
                json!({
                    "id": "chatcmpl-1",
                    "model": "gpt-4o",
                    "choices": [{
                        "index": 0,
                        "message": {
                            "role": "assistant",
                            "content": "ok",
                            "tool_calls": [{
                                "id": "call_1",
                                "type": "function",
                                "function": {"name": "get_weather", "arguments": "{\"city\":\"SH\"}"}
                            }]
                        },
                        "finish_reason": "tool_calls"
                    }],
                    "usage": {"prompt_tokens": 11, "completion_tokens": 6, "total_tokens": 17}
                })
                .to_string(),
            )
                .into_response();
        }
        if req.path == "/v1/messages" {
            if is_stream {
                let sse = concat!(
                    "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",\"model\":\"claude-sonnet-4-6\",\"usage\":{\"input_tokens\":8}}}\n\n",
                    "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
                    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"hi\"}}\n\n",
                    "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
                    "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":2}}\n\n",
                    "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
                );
                return (StatusCode::OK, [("content-type", "text/event-stream")], sse).into_response();
            }
            return (
                StatusCode::OK,
                [("content-type", "application/json")],
                json!({
                    "id": "msg_1",
                    "type": "message",
                    "role": "assistant",
                    "model": "claude-sonnet-4-6",
                    "content": [
                        {"type": "text", "text": "ant-ok"},
                        {"type": "tool_use", "id": "tu_1", "name": "ping", "input": {"x": 1}}
                    ],
                    "stop_reason": "tool_use",
                    "usage": {"input_tokens": 5, "output_tokens": 3}
                })
                .to_string(),
            )
                .into_response();
        }
        (StatusCode::NOT_FOUND, "not found").into_response()
    })
    .await;

    let deps = crate::proxy::test_support::bare_deps();
    {
        let conn = deps.db.lock().unwrap();
        seed_bridge(&conn, "claude", "c-oai", "openai", "anthropic", &mock_url, "sk-oai", "tok-claude", Some("gpt-4o"), None);
        seed_bridge(&conn, "qwen", "c-ant", "anthropic", "openai", &mock_url, "sk-ant", "tok-qwen", Some("claude-sonnet-4-6"), None);
        seed_bridge(&conn, "codex", "c-oai2", "openai", "openai_responses", &mock_url, "sk-oai", "tok-codex-chat", None, None);
        seed_bridge(&conn, "gemini", "c-oai3", "openai", "gemini", &mock_url, "sk-oai", "tok-gem-chat", None, None);
    }
    refresh_test_snapshot(&deps);
    let (base, _) = spawn_router(super::router(deps.clone())).await;
    let client = http_client();

    // 1. Anthropic -> Chat (non-stream + tool_calls + stream)
    let r = client.post(format!("{base}/direct/claude/v1/messages"))
        .header("x-api-key", "tok-claude")
        .body(r#"{"model":"claude-sonnet-4-6","max_tokens":16,"messages":[{"role":"user","content":"weather?"}]}"#)
        .send().await.unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::OK);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["type"], "message");
    assert_eq!(v["content"][1]["type"], "tool_use");
    assert_eq!(v["content"][1]["name"], "get_weather");

    let r = client.post(format!("{base}/direct/claude/v1/messages"))
        .header("x-api-key", "tok-claude")
        .body(r#"{"model":"claude-sonnet-4-6","stream":true,"max_tokens":16,"messages":[{"role":"user","content":"weather?"}]}"#)
        .send().await.unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::OK);
    let sse_text = r.text().await.unwrap();
    assert!(sse_text.contains("message_start") && sse_text.contains("content_block_delta"), "{sse_text}");

    // 2. Chat -> Anthropic (non-stream + tool_calls + stream)
    let r = client.post(format!("{base}/direct/qwen/v1/chat/completions"))
        .header("authorization", "Bearer tok-qwen")
        .body(r#"{"model":"qwen-max","messages":[{"role":"user","content":"ping"}]}"#)
        .send().await.unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::OK);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["choices"][0]["message"]["tool_calls"][0]["function"]["name"], "ping");

    let r = client.post(format!("{base}/direct/qwen/v1/chat/completions"))
        .header("authorization", "Bearer tok-qwen")
        .body(r#"{"model":"qwen-max","stream":true,"messages":[{"role":"user","content":"ping"}]}"#)
        .send().await.unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::OK);
    let sse_text = r.text().await.unwrap();
    assert!(sse_text.contains("chat.completion.chunk"), "{sse_text}");

    // 3. Responses -> Chat (non-stream + stream + tool_calls)
    let r = client.post(format!("{base}/direct/codex/v1/responses"))
        .header("authorization", "Bearer tok-codex-chat")
        .body(r#"{"model":"gpt-5","input":"hi"}"#)
        .send().await.unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::OK);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["object"], "response");
    assert_eq!(v["output"][1]["type"], "function_call");

    let r = client.post(format!("{base}/direct/codex/v1/responses"))
        .header("authorization", "Bearer tok-codex-chat")
        .body(r#"{"model":"gpt-5","stream":true,"input":"hi"}"#)
        .send().await.unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::OK);
    let sse_text = r.text().await.unwrap();
    assert!(sse_text.contains("response.completed"), "{sse_text}");

    // 4. Gemini -> Chat (non-stream + stream + tool_calls)
    let r = client.post(format!("{base}/direct/gemini/v1beta/models/gpt-4o:generateContent"))
        .header("x-goog-api-key", "tok-gem-chat")
        .body(r#"{"contents":[{"role":"user","parts":[{"text":"hi"}]}]}"#)
        .send().await.unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::OK);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["candidates"][0]["content"]["parts"][1]["functionCall"]["name"], "get_weather");

    let r = client.post(format!("{base}/direct/gemini/v1beta/models/gpt-4o:streamGenerateContent?alt=sse"))
        .header("x-goog-api-key", "tok-gem-chat")
        .body(r#"{"contents":[{"role":"user","parts":[{"text":"hi"}]}]}"#)
        .send().await.unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::OK);
    let sse_text = r.text().await.unwrap();
    assert!(sse_text.contains("\"functionCall\""), "{sse_text}");

    // 5. Responses -> Anthropic (non-stream + stream)
    crate::gateway::route_log::flush();
    {
        let conn = deps.db.lock().unwrap();
        seed_bridge(&conn, "codex", "c-ant2", "anthropic", "openai_responses", &mock_url, "sk-ant", "tok-codex-ant", None, None);
    }
    refresh_test_snapshot(&deps);

    let r = client.post(format!("{base}/direct/codex/v1/responses"))
        .header("authorization", "Bearer tok-codex-ant")
        .body(r#"{"model":"claude-sonnet-4-6","input":"hi"}"#)
        .send().await.unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::OK);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["object"], "response");

    let r = client.post(format!("{base}/direct/codex/v1/responses"))
        .header("authorization", "Bearer tok-codex-ant")
        .body(r#"{"model":"claude-sonnet-4-6","stream":true,"input":"hi"}"#)
        .send().await.unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::OK);
    let sse_text = r.text().await.unwrap();
    assert!(sse_text.contains("response.completed"), "{sse_text}");
    assert!(!captured.lock().unwrap().is_empty());
}

#[tokio::test]
async fn single_connection_models_endpoint_returns_bare_ids() {
    let (mock_url, _) = spawn_mock_upstream(|req: CapturedReq| async move {
        if req.path == "/v1/models" {
            return (
                StatusCode::OK,
                [("content-type", "application/json")],
                json!({"object": "list", "data": [{"id": "gpt-4o"}, {"id": "gpt-4o-mini"}]}).to_string(),
            )
                .into_response();
        }
        (StatusCode::NOT_FOUND, "").into_response()
    })
    .await;

    let deps = crate::proxy::test_support::bare_deps();
    {
        let conn = deps.db.lock().unwrap();
        seed_bridge(&conn, "opencode", "c-m", "openai", "openai", &mock_url, "sk-m", "tok-m", None, None);
    }
    refresh_test_snapshot(&deps);
    let (base, _) = spawn_router(super::router(deps)).await;
    let client = http_client();

    let r = client.get(format!("{base}/direct/opencode/v1/models"))
        .header("authorization", "Bearer tok-m")
        .send().await.unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::OK);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["data"][0]["id"], "gpt-4o");

    let rg = client.get(format!("{base}/direct/opencode/v1beta/models"))
        .header("x-goog-api-key", "tok-m")
        .send().await.unwrap();
    assert_eq!(rg.status(), reqwest::StatusCode::OK);
    let vg: Value = rg.json().await.unwrap();
    assert_eq!(vg["models"][0]["name"], "models/gpt-4o");
}

#[tokio::test]
async fn security_errors_secret_redaction_and_circuit_isolation() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let circuit_hits = Arc::new(AtomicUsize::new(0));
    let quota_hits = Arc::new(Mutex::new(Vec::new()));
    let deps = deps_with_hooks(true, circuit_hits.clone(), quota_hits.clone());

    let mode = Arc::new(Mutex::new("500"));
    let mode_clone = mode.clone();
    let (mock_url, _) = spawn_mock_upstream(move |_req: CapturedReq| {
        let m = *mode_clone.lock().unwrap();
        async move {
            match m {
                "429" => (
                    StatusCode::TOO_MANY_REQUESTS,
                    [("retry-after", "12"), ("x-ratelimit-remaining-requests", "0")],
                    "rate limited for secret sk-ultra-secret-xyz",
                )
                    .into_response(),
                _ => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "upstream failed with sk-ultra-secret-xyz",
                )
                    .into_response(),
            }
        }
    })
    .await;

    {
        let conn = deps.db.lock().unwrap();
        seed_bridge(&conn, "claude", "c-sec", "openai", "anthropic", &mock_url, "sk-ultra-secret-xyz", "tok-sec", None, None);
        seed_bridge(&conn, "gemini", "c-bad", "anthropic", "gemini", &mock_url, "sk-bad", "tok-bad", None, None);
        seed_bridge(&conn, "qwen", "c-paused", "openai", "openai", &mock_url, "sk-p", "tok-paused", None, None);
        conn.execute("UPDATE connections SET status = 'paused' WHERE id = 'c-paused'", []).unwrap();
    }
    refresh_test_snapshot(&deps);
    let (base, addr) = spawn_router(super::router(deps.clone())).await;
    let client = http_client();

    // 403 Origin / Referer
    let r = client.post(format!("{base}/direct/claude/v1/messages"))
        .header("origin", "https://evil.test")
        .header("x-api-key", "tok-sec")
        .body("{}")
        .send().await.unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::FORBIDDEN);

    let r = client.post(format!("{base}/direct/claude/v1/messages"))
        .header("referer", "https://evil.test")
        .header("x-api-key", "tok-sec")
        .body("{}")
        .send().await.unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::FORBIDDEN);

    // 403 non-loopback Host (raw TCP, even when gateway_lan_shared = true)
    let mut sock = tokio::net::TcpStream::connect(addr).await.unwrap();
    sock.write_all(b"POST /direct/claude/v1/messages HTTP/1.1\r\nHost: 192.168.1.50:8765\r\nx-api-key: tok-sec\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}").await.unwrap();
    let mut raw_resp = Vec::new();
    sock.read_to_end(&mut raw_resp).await.unwrap();
    let raw_head = String::from_utf8_lossy(&raw_resp);
    assert!(raw_head.starts_with("HTTP/1.1 403"), "{raw_head}");

    // 401 bad token / missing token
    let r = client.post(format!("{base}/direct/claude/v1/messages"))
        .header("x-api-key", "wrong-token")
        .body("{}")
        .send().await.unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::UNAUTHORIZED);

    // 503 paused connection (valid token)
    let r = client.post(format!("{base}/direct/qwen/v1/chat/completions"))
        .header("authorization", "Bearer tok-paused")
        .body(r#"{"model":"qwen","messages":[]}"#)
        .send().await.unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);

    // 400 invalid JSON
    let r = client.post(format!("{base}/direct/claude/v1/messages"))
        .header("x-api-key", "tok-sec")
        .body("{not-json")
        .send().await.unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::BAD_REQUEST);

    // 400 unsupported protocol conversion (Gemini -> Anthropic)
    let r = client.post(format!("{base}/direct/gemini/v1beta/models/g:generateContent"))
        .header("x-goog-api-key", "tok-bad")
        .body(r#"{"contents":[]}"#)
        .send().await.unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::BAD_REQUEST);
    let err_txt = r.text().await.unwrap();
    assert!(err_txt.contains("暂不支持从 Gemini 协议转换到 Anthropic"), "{err_txt}");

    // 500 upstream secret redaction + circuit isolation
    for _ in 0..3 {
        let r = client.post(format!("{base}/direct/claude/v1/messages"))
            .header("x-api-key", "tok-sec")
            .body(r#"{"model":"m","max_tokens":8,"messages":[{"role":"user","content":"hi"}]}"#)
            .send().await.unwrap();
        assert_eq!(r.status(), reqwest::StatusCode::INTERNAL_SERVER_ERROR);
        let txt = r.text().await.unwrap();
        assert!(!txt.contains("sk-ultra-secret-xyz"), "secret leaked: {txt}");
        assert!(txt.contains("****"), "{txt}");
    }
    assert_eq!(circuit_hits.load(Ordering::Relaxed), 0);
    assert_eq!(deps.consecutive_failures.load(Ordering::Relaxed), 0);

    // 429 triggers on_quota_stale & redacts secret
    *mode.lock().unwrap() = "429";
    let r = client.post(format!("{base}/direct/claude/v1/messages"))
        .header("x-api-key", "tok-sec")
        .body(r#"{"model":"m","max_tokens":8,"messages":[{"role":"user","content":"hi"}]}"#)
        .send().await.unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(r.headers().get("retry-after").and_then(|v| v.to_str().ok()), Some("12"));
    let txt = r.text().await.unwrap();
    assert!(!txt.contains("sk-ultra-secret-xyz"));
    assert_eq!(quota_hits.lock().unwrap().as_slice(), ["c-sec"]);
    assert_eq!(circuit_hits.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn privacy_masking_blocks_and_restores_in_direct_bridge() {
    let _gate = MASK_GATE.lock().unwrap();
    let (mock_url, captured) = spawn_mock_upstream(|req: CapturedReq| async move {
        let at = req.body.find("{{TOKEN_").expect("upstream must receive placeholder");
        let end = req.body[at..].find("}}").unwrap() + at + 2;
        let placeholder = &req.body[at..end];
        (
            StatusCode::OK,
            [("content-type", "application/json")],
            json!({
                "id": "msg_m",
                "type": "message",
                "role": "assistant",
                "content": [{"type": "text", "text": format!("echo {placeholder}")}]
            })
            .to_string(),
        )
            .into_response()
    })
    .await;

    let deps = crate::proxy::test_support::bare_deps();
    {
        let conn = deps.db.lock().unwrap();
        seed_bridge(&conn, "claude", "c-priv", "anthropic", "anthropic", &mock_url, "sk-p", "tok-priv", None, None);
    }
    refresh_test_snapshot(&deps);

    crate::gateway::mask::set_enabled(true);
    let (base, _) = spawn_router(super::router(deps.clone())).await;
    let client = http_client();

    let r = client.post(format!("{base}/direct/claude/v1/messages"))
        .header("x-api-key", "tok-priv")
        .body(r#"{"model":"claude-sonnet-4-6","max_tokens":8,"messages":[{"role":"user","content":"token=abcdefgh12345"}]}"#)
        .send().await.unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::OK);
    let out = r.text().await.unwrap();
    assert!(out.contains("abcdefgh12345"), "{out}");
    assert!(!out.contains("TOKEN_"), "{out}");
    assert!(!captured.lock().unwrap()[0].body.contains("abcdefgh12345"));

    // Block policy -> 400
    let mut actions = HashMap::new();
    actions.insert("TOKEN".to_string(), Action::Block);
    crate::gateway::mask::set_policy(Policy { actions, allow: HashSet::new() });
    let r_block = client.post(format!("{base}/direct/claude/v1/messages"))
        .header("x-api-key", "tok-priv")
        .body(r#"{"model":"claude-sonnet-4-6","max_tokens":8,"messages":[{"role":"user","content":"token=secret9876543"}]}"#)
        .send().await.unwrap();
    crate::gateway::mask::set_policy(Policy::default());
    crate::gateway::mask::set_enabled(false);
    assert_eq!(r_block.status(), reqwest::StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn mounts_on_relay_observe_and_bridge_only_with_512mib_limit() {
    let (mock_url, _) = spawn_mock_upstream(|_req: CapturedReq| async move {
        (
            StatusCode::OK,
            [("content-type", "application/json")],
            json!({"id": "msg_big", "type": "message", "role": "assistant", "content": [{"type": "text", "text": "big-ok"}]}).to_string(),
        )
            .into_response()
    })
    .await;

    let deps = crate::proxy::test_support::bare_deps();
    {
        let conn = deps.db.lock().unwrap();
        seed_bridge(&conn, "claude", "c-mount", "anthropic", "anthropic", &mock_url, "sk-m", "tok-mount", None, None);
    }
    refresh_test_snapshot(&deps);
    let client = http_client();

    // 1. Mounted on Relay router
    let (relay_base, _) = spawn_router(crate::gateway::server::router(deps.clone())).await;
    let rr = client.post(format!("{relay_base}/direct/claude/v1/messages"))
        .header("x-api-key", "tok-mount")
        .body(r#"{"model":"claude-sonnet-4-6","max_tokens":8,"messages":[{"role":"user","content":"hi"}]}"#)
        .send().await.unwrap();
    assert_eq!(rr.status(), reqwest::StatusCode::OK);

    // 2. Mounted on Observe router before fallback
    let (observe_base, _) = spawn_router(crate::proxy::host::build_router(crate::gateway::Mode::Observe, deps.clone())).await;
    let ro = client.post(format!("{observe_base}/direct/claude/v1/messages"))
        .header("x-api-key", "tok-mount")
        .body(r#"{"model":"claude-sonnet-4-6","max_tokens":8,"messages":[{"role":"user","content":"hi"}]}"#)
        .send().await.unwrap();
    assert_eq!(ro.status(), reqwest::StatusCode::OK);

    // 3. Bridge-Only listener with > 2 MiB payload + clean port release on stop()
    let (tx, rx) = tokio::sync::watch::channel(false);
    let port = crate::proxy::bridge_host::start_with_deps(deps, Arc::new(tx), rx, 0)
        .await
        .unwrap();
    assert_eq!(crate::proxy::active_bridge_port(), Some(port));

    let big_text = "a".repeat(2_500_000);
    let big_body = json!({"model": "claude-sonnet-4-6", "max_tokens": 8, "messages": [{"role": "user", "content": big_text}]}).to_string();
    let resp = client
        .post(format!("http://127.0.0.1:{port}/direct/claude/v1/messages"))
        .header("x-api-key", "tok-mount")
        .header("content-type", "application/json")
        .body(big_body)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::OK);

    crate::proxy::bridge_host::stop_async().await;
    let rebind = tokio::net::TcpListener::bind(format!("127.0.0.1:{port}")).await;
    assert!(rebind.is_ok(), "bridge_host::stop_async must release port cleanly");
}

#[test]
fn protocol_urls_trailing_slash_and_v1_suffix_normalized_without_duplication() {
    let make_target = |proto: &str, base: &str| DirectBridgeTarget {
        agent: "claude".into(),
        connection_id: "c1".into(),
        connection_name: "C1".into(),
        connection_slug: "c1".into(),
        platform: "custom".into(),
        kind: "api".into(),
        slug: Some("c1".into()),
        secret: "sk".into(),
        upstream_protocol: proto.into(),
        caller_protocol: "anthropic".into(),
        upstream_base_url: base.into(),
        default_model: None,
        tier_models: None,
        unredacted: false,
        blocking_budget: false,
        bridge_token_sha256: sha256_bytes("tok"),
        paused: false,
        status: "connected".into(),
        connection_exists: true,
        models_json: Vec::new(),
    };

    for (proto, base, conv, pq, expected) in [
        ("anthropic", "https://relay.test/", BridgeConversion::PassThrough, "/direct/claude/v1/messages?beta=true", "https://relay.test/v1/messages?beta=true"),
        ("anthropic", "https://relay.test/v1/", BridgeConversion::PassThrough, "/direct/claude/v1/messages", "https://relay.test/v1/messages"),
        ("anthropic", "https://relay.test/v1", BridgeConversion::ChatToAnthropic, "/direct/qwen/v1/chat/completions", "https://relay.test/v1/messages"),
        ("openai", "https://relay.test/", BridgeConversion::AnthropicToChat, "/direct/claude/v1/messages", "https://relay.test/v1/chat/completions"),
        ("openai", "https://relay.test/v1/", BridgeConversion::AnthropicToChat, "/direct/claude/v1/messages", "https://relay.test/v1/chat/completions"),
        ("openai_responses", "https://relay.test/", BridgeConversion::PassThrough, "/direct/codex/v1/responses", "https://relay.test/v1/responses"),
        ("openai_responses", "https://relay.test/v1/", BridgeConversion::PassThrough, "/direct/codex/v1/responses", "https://relay.test/v1/responses"),
        ("openai_responses", "https://chatgpt.com/backend-api/codex/", BridgeConversion::PassThrough, "/direct/codex/backend-api/codex/responses", "https://chatgpt.com/backend-api/codex/responses"),
        ("gemini", "https://generativelanguage.googleapis.com/", BridgeConversion::PassThrough, "/direct/gemini/v1beta/models/gemini-2.5-pro:generateContent", "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-pro:generateContent"),
        ("gemini", "https://generativelanguage.googleapis.com/v1beta/", BridgeConversion::PassThrough, "/direct/gemini/v1beta/models/gemini-2.5-pro:generateContent", "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-pro:generateContent"),
    ] {
        let t = make_target(proto, base);
        let url = super::codec::upstream_url(&t, conv, pq, "gemini-2.5-pro", false).unwrap();
        assert_eq!(url, expected, "proto={proto} base={base}");
    }
}

#[tokio::test]
async fn file_backed_runtime_state_hotswap_picks_up_new_target_immediately() {
    let dir = std::env::temp_dir().join(format!(
        "jolu-bridge-hotswap-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("usage.db");
    let conn = crate::db::open(&db_path).unwrap();
    let db = Arc::new(Mutex::new(conn));

    let (up1_url, up1_cap) = spawn_mock_upstream(|_req: CapturedReq| async move {
        (StatusCode::OK, [("content-type", "application/json")], json!({
            "id": "chatcmpl-1", "object": "chat.completion",
            "choices": [{"index": 0, "message": {"role": "assistant", "content": "from-up1"}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
        }).to_string()).into_response()
    }).await;
    let (up2_url, up2_cap) = spawn_mock_upstream(|_req: CapturedReq| async move {
        (StatusCode::OK, [("content-type", "application/json")], json!({
            "id": "chatcmpl-2", "object": "chat.completion",
            "choices": [{"index": 0, "message": {"role": "assistant", "content": "from-up2"}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
        }).to_string()).into_response()
    }).await;

    let base_deps = crate::proxy::test_support::bare_deps();
    let (shutdown_tx, _) = tokio::sync::watch::channel(false);
    let runtime_state = Arc::new(crate::gateway::runtime_state::GatewayRuntimeState::from_db(&db));
    assert!(runtime_state.is_file_backed());
    let deps = Arc::new(ProxyDeps {
        client: base_deps.client.clone(),
        db: db.clone(),
        upstreams: HashMap::new(),
        pending: base_deps.pending.clone(),
        consecutive_failures: Arc::new(std::sync::atomic::AtomicU32::new(0)),
        fallback_enabled: true,
        key_index: Mutex::new(Default::default()),
        shutdown: Arc::new(shutdown_tx),
        on_fallback: Arc::new(|_| {}),
        pool_index: Some(Mutex::new(crate::gateway::route::PoolIndex::new())),
        gateway_default_connection: None,
        affinity: None,
        cooldowns: None,
        claude_sessions: None,
        circuit_threshold: 5,
        live_circuit_threshold: None,
        on_circuit: Arc::new(|_| {}),
        on_activity: Arc::new(|_, _| {}),
        on_quota_stale: Arc::new(|_| {}),
        gateway_auth_relaxed: true,
        gateway_lan_shared: false,
        request_uids: Default::default(),
        runtime_state,
    });

    {
        let c = deps.db.lock().unwrap();
        seed_bridge(&c, "claude", "c-up1", "openai", "anthropic", &up1_url, "sk-up1", "jolu-bridge-claude-fixed", Some("model-a"), None);
        c.execute(
            "INSERT INTO connections(id, platform, kind, name, secret, masked, base_url, protocol, serve_enabled, created_ms, slug, status)
             VALUES('c-up2', 'custom', 'api', 'Up2', 'sk-up2', '****', ?1, 'openai', 0, 2, 'slug-up2', 'connected')",
            [&up2_url],
        ).unwrap();
    }
    deps.runtime_state.warm(&deps.db);
    let (base, _) = spawn_router(super::router(deps.clone())).await;
    let client = http_client();

    let r1 = client.post(format!("{base}/direct/claude/v1/messages"))
        .header("x-api-key", "jolu-bridge-claude-fixed")
        .body(r#"{"model":"claude-sonnet-4-6","max_tokens":8,"messages":[{"role":"user","content":"hi"}]}"#)
        .send().await.unwrap();
    assert_eq!(r1.status(), reqwest::StatusCode::OK);
    assert_eq!(up1_cap.lock().unwrap().len(), 1);
    assert_eq!(up1_cap.lock().unwrap()[0].headers.get("authorization").map(String::as_str), Some("Bearer sk-up1"));

    // Hot-swap applied_json in DB keeping same local token & port, then invalidate_global()
    {
        let c = deps.db.lock().unwrap();
        let new_applied = json!({
            "wiring_mode": "direct_bridge",
            "connection_id": "c-up2",
            "direct_upstream_protocol": "openai",
            "direct_caller_protocol": "anthropic",
            "direct_base_url": up2_url,
            "token": "jolu-bridge-claude-fixed",
            "model": "model-b",
            "tiers": { "opus": "model-opus-b" },
        }).to_string();
        c.execute("UPDATE agent_wiring SET applied_json = ?1 WHERE agent_id = 'claude'", [&new_applied]).unwrap();
    }
    crate::gateway::runtime_state::invalidate_global();

    let r2 = client.post(format!("{base}/direct/claude/v1/messages"))
        .header("x-api-key", "jolu-bridge-claude-fixed")
        .body(r#"{"model":"claude-opus-4-6","max_tokens":8,"messages":[{"role":"user","content":"hi"}]}"#)
        .send().await.unwrap();
    assert_eq!(r2.status(), reqwest::StatusCode::OK);
    let reqs2 = up2_cap.lock().unwrap();
    assert_eq!(reqs2.len(), 1, "hot-swap must route to new connection immediately without restart");
    assert_eq!(reqs2[0].headers.get("authorization").map(String::as_str), Some("Bearer sk-up2"));
    let body2: Value = serde_json::from_str(&reqs2[0].body).unwrap();
    assert_eq!(body2["model"], "model-opus-b");
    drop(reqs2);
    drop(deps);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn direct_bridge_snapshot_prefers_live_connection_base_url_over_stale_applied_hint() {
    let conn = crate::db::open(std::path::Path::new(":memory:")).unwrap();
    seed_bridge(
        &conn,
        "claude",
        "c-live",
        "openai",
        "anthropic",
        "https://old.example.test/v1",
        "sk-live",
        "jolu-bridge-claude-live",
        None,
        None,
    );
    conn.execute(
        "UPDATE connections SET base_url = 'https://new.example.test/v1', protocol_urls_json = '{\"openai\":\"https://new-override.example.test/v1\"}' WHERE id = 'c-live'",
        [],
    ).unwrap();

    let targets = super::snapshot::load_targets(&conn);
    let target = targets.get("claude").unwrap();
    assert_eq!(
        target.upstream_base_url,
        "https://new-override.example.test/v1",
        "DirectBridgeTarget must follow live connection protocol_urls/base_url rather than stale applied.direct_base_url"
    );
}

#[tokio::test]
async fn direct_local_only_rejects_missing_host_header_with_403() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let deps = crate::proxy::test_support::bare_deps();
    {
        let conn = deps.db.lock().unwrap();
        seed_bridge(&conn, "claude", "c-h", "anthropic", "anthropic", "https://example.test", "sk-h", "tok-h", None, None);
    }
    refresh_test_snapshot(&deps);
    let (_base, addr) = spawn_router(super::router(deps)).await;

    let mut sock = tokio::net::TcpStream::connect(addr).await.unwrap();
    sock.write_all(b"POST /direct/claude/v1/messages HTTP/1.0\r\nx-api-key: tok-h\r\nContent-Length: 2\r\n\r\n{}").await.unwrap();
    let mut raw_resp = Vec::new();
    sock.read_to_end(&mut raw_resp).await.unwrap();
    let raw_head = String::from_utf8_lossy(&raw_resp);
    assert!(
        raw_head.starts_with("HTTP/1.1 403") || raw_head.starts_with("HTTP/1.0 403"),
        "missing Host header must be rejected with 403 Forbidden (consistent with server::local_only), got: {raw_head}"
    );
}
