//! 网关 HTTP 入口。四个协议端点 + 模型列表；调用方协议由路径判定，不嗅探请求头。

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;

use crate::proxy::ProxyDeps;

/// 与观测模式一致：长上下文请求可达数十 MB，取 512 MB 上限。
const BODY_LIMIT: usize = 512 * 1024 * 1024;

/// 网关路由：挂在 `proxy.rs::start` 的监听端口上（默认 127.0.0.1；
/// 局域网共享开启时绑定 0.0.0.0，凭据走严格校验）。
/// 观测模式的 `forward` 兜底不参与网关模式——两套数据路径严格分流。
pub(crate) fn router(deps: Arc<ProxyDeps>) -> Router {
    Router::new()
        .route("/v1/models", get(models))
        .route("/models", get(models))
        .route("/v1/messages", post(messages))
        .route("/messages", post(messages))
        .route("/v1/chat/completions", post(chat))
        .route("/chat/completions", post(chat))
        .route("/v1/responses", post(responses))
        .route("/responses", post(responses))
        // Codex 保留 OAuth 时把 openai_base_url 指向这个路径（对齐 ChatGPT 后端）
        .route("/backend-api/codex/responses", post(responses))
        .route("/backend-api/codex/models", get(models))
        // Gemini CLI 原生端点：模型 id 里带斜杠，用 catch-all 接
        .route("/v1beta/models", get(gemini_models))
        .route("/v1beta/models/{*call}", post(gemini_generate))
        .route("/__jolu/claude-mcp/{token}", post(claude_mcp))
        .route(
            "/mcp/jolu/hub/{target}",
            post(mcp_hub_post)
                .get(crate::gateway::mcp_hub::handle_get)
                .delete(crate::gateway::mcp_hub::handle_delete),
        )
        .layer(axum::middleware::from_fn_with_state(deps.clone(), local_only))
        .layer(axum::extract::DefaultBodyLimit::max(BODY_LIMIT))
        .with_state(deps.clone())
        .merge(crate::gateway::direct_bridge::router(deps))
}

/// 只接受本机工具的请求：拒绝浏览器跨站（Origin/Referer）与 DNS rebinding（Host 不是回环）。
/// 凭据校验分两档（`deps.gateway_auth_relaxed`）：回环中转且未开启局域网共享时为宽松——
/// 任意调用方令牌放行、令牌只用于识别 agent（wire 层按 `jolu-<agent>` 前缀与 User-Agent），
/// 手动 Key 刷新不再让已接线工具集体 401；否则按手动 Key / 命名客户端 Key / 接线记录严格比对，
/// 并对带请求数限额的命名 Key 做超限检查（429，见 `authorize_and_limit`）。
async fn local_only(State(deps): State<Arc<ProxyDeps>>, request: axum::extract::Request, next: axum::middleware::Next) -> Response {
    if request.headers().contains_key(axum::http::header::ORIGIN)
        || request.headers().contains_key(axum::http::header::REFERER)
    {
        return error_json(
            StatusCode::FORBIDDEN,
            "模型入口不接受浏览器跨站请求；请让本机 CLI 工具直接访问地址",
        );
    }
    // 来源地址白名单（P2-9）：局域网共享时先看对端地址，不在列表里就在看 Key 之前拒绝
    if deps.gateway_lan_shared {
        if let Some(axum::extract::ConnectInfo(peer)) = request.extensions().get::<axum::extract::ConnectInfo<std::net::SocketAddr>>() {
            if !crate::gateway::allow::allowed(peer.ip()) {
                return error_json(StatusCode::FORBIDDEN, &format!("来源地址 {} 不在网关的白名单里", peer.ip()));
            }
        }
    }
    let host_ok = request
        .headers()
        .get(axum::http::header::HOST)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| host_allowed(value, deps.gateway_lan_shared));
    if !host_ok {
        return error_json(StatusCode::FORBIDDEN, "Host 不是本机回环地址，已拒绝");
    }
    // Claude 订阅的工具桥（3.1）：调用者是网关自己起的 claude 进程，凭路径里的一次性令牌进来，
    // 不带也不该带网关 Key；令牌由处理函数按活着的进程核对，对不上一律 404。
    if request.uri().path().starts_with(CLAUDE_MCP) {
        return next.run(request).await;
    }
    let is_loopback_peer = request
        .extensions()
        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
        .map(|ci| ci.0.ip().is_loopback())
        .unwrap_or(true);
    if request.uri().path().starts_with(MCP_HUB_PREFIX) && is_loopback_peer {
        return next.run(request).await;
    }
    let token = request.headers().get("authorization").and_then(|h| h.to_str().ok())
        .and_then(|h| h.split_once(' ')).filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer")).map(|(_, token)| token)
        .or_else(|| request.headers().get("x-api-key").and_then(|h| h.to_str().ok()))
        .or_else(|| request.headers().get("x-goog-api-key").and_then(|h| h.to_str().ok()));
    match authorize_and_limit(&deps, token, request.method(), request.uri().path()) {
        Ok(client_key) => {
            // 命名 Key 名挂到请求扩展上，handler 取出后交给 wire 记路由流水
            let mut request = request;
            if let Some(name) = client_key {
                request.extensions_mut().insert(ClientKeyName(name));
            }
            next.run(request).await
        }
        Err(GateFailure::Unauthorized) => {
            error_json(StatusCode::UNAUTHORIZED, "API Key 无效或已刷新，请从 Jolu 复制最新的 API Key")
        }
        Err(GateFailure::Limit(refusal)) => limit_response(&refusal),
        Err(GateFailure::Store(message)) => error_json(StatusCode::SERVICE_UNAVAILABLE, message),
    }
}

/// 鉴权中间件命中的命名客户端 Key 名（局域网共享时）。挂在请求扩展上，
/// 由各协议 handler 取出并传给 wire / gemini 适配器，最终进路由流水。
#[derive(Clone)]
struct ClientKeyName(String);

/// 中间件拒绝的种类，各自映射成响应。
enum GateFailure {
    /// API Key 无效或已刷新
    Unauthorized,
    /// 密钥存储读不出来（损坏 / 状态锁不可用）：明确报 503，不静默放行
    Store(&'static str),
    /// 命名 Key 当日请求数超限（进 provider 之前的 429，对齐 magpie keyLimited）
    Limit(super::access::RequestLimitRefusal),
}

/// Claude 订阅工具桥的路径前缀（见 `adapter::claude_bridge`）。
const CLAUDE_MCP: &str = "/__jolu/claude-mcp/";
/// 通用 MCP 汇聚路由路径前缀（见 `gateway::mcp_hub`）。
const MCP_HUB_PREFIX: &str = "/mcp/jolu/hub/";

/// 计费口径（对齐 magpie keyLimited 的豁免规则）：POST 请求计入命名 Key 的
/// 当日请求数；读取类（GET 模型清单）与 Gemini countTokens 不计。
fn is_billable(method: &axum::http::Method, path: &str) -> bool {
    method == axum::http::Method::POST && !path.ends_with(":countTokens")
}

/// 鉴权 + 命名 Key 限额，共用一把 DB 锁；返回放行请求携带的命名 Key 名。
/// 限额在进入任何上游适配器之前完成：超限的请求到不了 provider。
fn authorize_and_limit(
    deps: &ProxyDeps,
    token: Option<&str>,
    method: &axum::http::Method,
    path: &str,
) -> Result<Option<String>, GateFailure> {
    let snap = deps.runtime_state.snapshot(&deps.db);
    let outcome = snap
        .authorize_detail(token, path, deps.gateway_auth_relaxed)
        .map_err(|_| GateFailure::Store("无法读取网关密钥，请在 Jolu 中重试"))?;
    if !outcome.allowed {
        return Err(GateFailure::Unauthorized);
    }
    if let Some(name) = outcome.client_key.as_deref() {
        // 每个请求都查（过期的 Key 读模型清单也要拒）；读取类请求不受只读与
        // 当日请求数限制。模型白名单要等 wire 层读到模型名再查。
        if let Some(refusal) = snap.check_client_key_limit_for(
            name,
            chrono::Local::now(),
            None,
            is_billable(method, path),
        ) {
            return Err(GateFailure::Limit(refusal));
        }
    }
    Ok(outcome.client_key)
}

/// 命名 Key 的拒绝：JSON 错误体，状态按拒绝种类（过期 401 / 只读与白名单 403 /
/// 限额 429）；只有限额带 Retry-After（距重置的秒数），与 wire.rs 的限流响应同形状。
fn limit_response(refusal: &super::access::RequestLimitRefusal) -> Response {
    let status = StatusCode::from_u16(refusal.status).unwrap_or(StatusCode::TOO_MANY_REQUESTS);
    let mut response = json_response(
        status,
        serde_json::json!({"error": {"type": "jolu_gateway_key_limit", "message": refusal.message}}).to_string(),
    );
    if let Some(seconds) = refusal.retry_after() {
        if let Ok(value) = axum::http::HeaderValue::from_str(&seconds.to_string()) {
            response.headers_mut().insert(axum::http::header::RETRY_AFTER, value);
        }
    }
    response
}

/// Host 头校验（P2.2 的 DNS rebinding 防御）：
/// - 共享关闭（回环监听）：只接受 127.0.0.1 / localhost / [::1]（可带端口）；
/// - 共享开启（`proxy.rs::start` 绑定 0.0.0.0）：额外接受任何 IP 字面量——局域网
///   客户端连接的就是 IP 地址；域名 Host 仍然拒绝，rebound 域名照旧进不来，
///   浏览器跨站则由上面的 Origin/Referer 检查拦住。
fn host_allowed(value: &str, allow_lan_ip: bool) -> bool {
    let host = if let Some(rest) = value.strip_prefix('[') {
        rest.split(']').next().map(|inner| format!("[{inner}]"))
    } else {
        value.split(':').next().map(str::to_string)
    };
    if matches!(host.as_deref(), Some("127.0.0.1" | "localhost" | "[::1]")) {
        return true;
    }
    if !allow_lan_ip {
        return false;
    }
    host.is_some_and(|h| {
        h.trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .is_ok()
    })
}

/// Claude 订阅工具桥的 MCP 端点（3.1，Streamable HTTP 的 POST）。
async fn claude_mcp(axum::extract::Path(token): axum::extract::Path<String>, body: axum::body::Bytes) -> Response {
    crate::gateway::adapter::claude_mcp(&token, &body).await
}

/// 通用 MCP 网关汇聚端点（第二期，Streamable HTTP POST）。
async fn mcp_hub_post(
    State(deps): State<Arc<ProxyDeps>>,
    axum::extract::Path(target): axum::extract::Path<String>,
    request: Request,
) -> Response {
    let remote_caller = request
        .extensions()
        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
        .map(|ci| !ci.0.ip().is_loopback())
        .unwrap_or(false);
    let body = match axum::body::to_bytes(request.into_body(), crate::gateway::mcp_hub::HUB_BODY_LIMIT + 1).await {
        Ok(b) => b,
        Err(_) => {
            return error_json(
                StatusCode::PAYLOAD_TOO_LARGE,
                "MCP 汇聚请求体超过 4 MiB 上限",
            );
        }
    };
    crate::gateway::mcp_hub::handle_post(deps, target, remote_caller, body).await
}

/// JSON 响应。不启用 axum 的 json feature，手工拼装保持依赖面不变。
fn json_response(status: StatusCode, body: impl Into<String>) -> Response {
    (
        status,
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        body.into(),
    )
        .into_response()
}

fn error_json(status: StatusCode, message: &str) -> Response {
    json_response(
        status,
        serde_json::json!({"error": {"type": "jolu_gateway", "message": message}}).to_string(),
    )
}

/// 订阅连接的内置模型清单（适配器第 5/7 步接入前的兜底）。
/// 名称取自设计稿（Jolu.pen 模块 J 连接池卡片），不得凭空增删。
pub(crate) fn builtin_subscription_models(platform: &str) -> &'static [&'static str] {
    match platform {
        "claude" => &["claude-sonnet-5-5", "claude-opus-5-5", "claude-haiku-5-5"],
        "codex" | "opencode" => &["gpt-6.3-astra", "gpt-6.2-sol", "gpt-5.3-codex"],
        _ => &[],
    }
}

/// 模型清单缓存：connection_id → (刷新时间, 模型列表)。TTL 内不重复打上游。
static MODEL_CACHE: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, (i64, Vec<String>)>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

const MODEL_CACHE_TTL_MS: i64 = 5 * 60_000;

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// `GET /v1/models`：池内连接的模型清单，供各工具的模型选择器消费。
/// API 连接调 `fetch_models`（带 TTL 缓存）；订阅连接用内置清单；
/// 拉取失败的连接不出现在列表里，其 slug 记入 `unavailable` 供诊断。
async fn models(State(deps): State<Arc<ProxyDeps>>, uri: axum::http::Uri) -> Response {
    if deps.pool_index().is_err() {
        return error_json(StatusCode::SERVICE_UNAVAILABLE, "网关状态暂不可用");
    }
    let snap = deps.runtime_state.snapshot(&deps.db);
    let mut pool = snap.pool.clone();
    // 分组顺序决定菜单顺序；未分组排在最后。分组只改顺序，不增删条目。
    pool.sort_by_key(|entry| snap.source_order.get(&entry.connection_id).copied().unwrap_or((i64::MAX, i64::MAX)));
    let now = now_ms();
    let mut data: Vec<serde_json::Value> = Vec::new();
    let mut unavailable: Vec<String> = Vec::new();
    let mut unavailable_reasons = std::collections::BTreeMap::<String, String>::new();
    // 来源名重复时在 display_name 里补 slug，避免模型选择器里出现两个一模一样的名字
    let mut name_counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for entry in &pool {
        *name_counts.entry(entry.name.as_str()).or_default() += 1;
    }
    for entry in &pool {
        let models = fetch_entry_models(&deps, &snap, entry, now, &mut unavailable_reasons).await;
        if models.is_empty() {
            unavailable.push(entry.slug.clone());
            continue;
        }
        let duplicate_name = name_counts.get(entry.name.as_str()).copied().unwrap_or(0) > 1;
        for model in models {
            let mut display = if duplicate_name {
                format!("{} ({}) · {model}", entry.name, entry.slug)
            } else {
                format!("{} · {model}", entry.name)
            };
            if let Some(label) = status_label(&entry.status) {
                display.push_str(&format!("（{label}）"));
            }
            data.push(serde_json::json!({
                "id": format!("{}/{}", entry.slug, model),
                "object": "model",
                "owned_by": entry.slug,
                "status": entry.status,
                "display_name": display,
                "_conn_id": entry.connection_id,
                "_model": model,
                "_platform": entry.platform,
            }));
        }
    }
    finalize_models_data(&snap, &mut data);
    if crate::gateway::antigravity_models::is_antigravity_format(uri.query()) {
        let body = crate::gateway::antigravity_models::build_relay_catalog(&data);
        return json_response(StatusCode::OK, body.to_string());
    }
    if data.is_empty() {
        if let Some(reason) = unavailable_reasons.values().next() {
            return error_json(StatusCode::BAD_GATEWAY, reason);
        }
    }
    let body = serde_json::json!({"object": "list", "data": data, "unavailable": unavailable, "unavailable_reasons": unavailable_reasons});
    json_response(StatusCode::OK, body.to_string())
}

fn finalize_models_data(
    snap: &crate::gateway::runtime_state::GatewaySnapshot,
    data: &mut Vec<serde_json::Value>,
) {
    let pool_slugs = &snap.pool_slugs;
    let pool_configs = &snap.pool_configs;
    let groups = &snap.routing_groups_list;
    let mut hidden: std::collections::HashSet<String> = std::collections::HashSet::new();
    for group in groups {
        if !group.hide_members {
            continue;
        }
        for member in &group.members {
            if member.slug != "group" && !member.slug.starts_with("group/") {
                let (base_model, _) = crate::gateway::member_effort::split(&member.model);
                hidden.insert(format!("{}/{base_model}", member.slug));
            }
        }
    }

    let mut pool_counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for ps in pool_slugs.values() {
        *pool_counts.entry(ps.clone()).or_insert(0) += 1;
    }

    let mut deduped: Vec<serde_json::Value> = Vec::new();
    let mut seen_ids: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut seen_pools: Vec<(String, String)> = Vec::new();

    for mut item in data.drain(..) {
        let conn_id = item.get("_conn_id").and_then(|v| v.as_str()).unwrap_or_default().to_string();
        let model = item.get("_model").and_then(|v| v.as_str()).unwrap_or_default().to_string();
        let platform = item.get("_platform").and_then(|v| v.as_str()).unwrap_or_default().to_string();
        let orig_slug = item.get("owned_by").and_then(|v| v.as_str()).unwrap_or_default().to_string();
        let status = item.get("status").and_then(|v| v.as_str()).unwrap_or("connected").to_string();
        let pslug = pool_slugs.get(&conn_id).cloned().unwrap_or(orig_slug.clone());
        if !seen_pools.iter().any(|(p, _)| p == &pslug) {
            seen_pools.push((pslug.clone(), platform.clone()));
        }
        if pool_configs.get(&pslug).is_some_and(|cfg| cfg.disabled_models.contains(&model)) {
            continue;
        }
        let full_id = format!("{pslug}/{model}");
        if hidden.contains(&full_id) {
            continue;
        }
        if let Some(&idx) = seen_ids.get(&full_id) {
            if deduped[idx].get("status").and_then(|v| v.as_str()) != Some("connected") && status == "connected" {
                deduped[idx]["status"] = serde_json::Value::String("connected".into());
            }
            continue;
        }
        if let Some(obj) = item.as_object_mut() {
            obj.remove("_conn_id");
            obj.remove("_model");
            obj.remove("_platform");
            obj.insert("id".into(), serde_json::Value::String(full_id.clone()));
            obj.insert("owned_by".into(), serde_json::Value::String(pslug.clone()));
            if pslug != orig_slug || pool_counts.get(&pslug).copied().unwrap_or(1) > 1 {
                let vendor = crate::gateway::pools::vendor_display_name(&pslug, &platform, &pslug);
                obj.insert("display_name".into(), serde_json::Value::String(format!("{vendor} · {model}")));
            }
        }
        seen_ids.insert(full_id, deduped.len());
        deduped.push(item);
    }

    for (pslug, platform) in seen_pools {
        let Some(cfg) = pool_configs.get(&pslug) else { continue };
        let vendor = crate::gateway::pools::vendor_display_name(&pslug, &platform, &pslug);
        for manual in &cfg.manual_models {
            if cfg.disabled_models.contains(manual) {
                continue;
            }
            let full_id = format!("{pslug}/{manual}");
            if hidden.contains(&full_id) || seen_ids.contains_key(&full_id) {
                continue;
            }
            seen_ids.insert(full_id.clone(), deduped.len());
            deduped.push(serde_json::json!({
                "id": full_id,
                "object": "model",
                "owned_by": pslug,
                "status": "connected",
                "display_name": format!("{vendor} · {manual}"),
            }));
        }
    }

    for group in groups {
        deduped.push(serde_json::json!({
            "id": format!("group/{}", group.slug),
            "object": "model",
            "owned_by": "group",
            "status": "connected",
            "display_name": format!("组合 · {}（{} 个模型）", if group.name.trim().is_empty() { &group.slug } else { &group.name }, group.members.len()),
        }));
    }
    *data = deduped;
}

fn status_label(status: &str) -> Option<&'static str> {
    match status {
        "paused" => Some("已暂停"),
        "invalid" => Some("登录已失效"),
        "exhausted" => Some("额度已用尽"),
        "expired" => Some("登录已过期"),
        _ => None,
    }
}

/// 上次成功拉到的模型清单落库：来源失效或重启后，菜单 id 仍然在。
pub(crate) fn update_model_cache(id: &str, models: &[String]) {
    if let Ok(mut cache) = MODEL_CACHE.lock() {
        cache.insert(id.to_string(), (now_ms(), models.to_vec()));
    }
}

async fn fetch_entry_models(
    deps: &Arc<ProxyDeps>,
    snap: &crate::gateway::runtime_state::GatewaySnapshot,
    entry: &crate::gateway::route::PoolEntry,
    now: i64,
    unavailable_reasons: &mut std::collections::BTreeMap<String, String>,
) -> Vec<String> {
    let connected = |status: &str| status == "connected";
    if entry.kind == "api" {
        let fresh_cache = MODEL_CACHE.lock().ok().and_then(|cache| {
            cache
                .get(&entry.connection_id)
                .filter(|(at, _)| now - *at < MODEL_CACHE_TTL_MS)
                .map(|(_, list)| list.clone())
        });
        let fallback = || {
            snap.models_json_by_conn
                .get(&entry.connection_id)
                .filter(|l| !l.is_empty())
                .cloned()
                .or_else(|| entry.model.clone().map(|model| vec![model]))
                .unwrap_or_default()
        };
        match fresh_cache {
            Some(list) => list,
            None if !connected(&entry.status) => fallback(),
            None => {
                let platform = entry.platform.clone();
                let protocols: Vec<String> = if entry.supported_protocols.is_empty() {
                    vec![entry.protocol.clone()]
                } else {
                    entry.supported_protocols.clone()
                };
                let targets: Vec<(Option<&'static str>, String)> = protocols
                    .iter()
                    .filter_map(|proto| {
                        let base = entry
                            .protocol_url(proto)
                            .or_else(|| entry.base_url.clone())
                            .unwrap_or_default();
                        if base.trim().is_empty() {
                            return None;
                        }
                        let mapped = match proto.as_str() {
                            "anthropic" => Some("anthropic"),
                            "gemini" => Some("gemini"),
                            _ => Some("openai"),
                        };
                        Some((mapped, base))
                    })
                    .collect();
                let secret = entry.secret.clone().unwrap_or_default();
                let connection_id = entry.connection_id.clone();
                let fetched = tokio::task::spawn_blocking(move || {
                    let mut merged: Vec<String> = Vec::new();
                    let mut seen = std::collections::HashSet::new();
                    let mut any_ok = false;
                    for (proto_opt, base) in targets {
                        if let Ok(list) =
                            crate::connections::fetch_models(&platform, proto_opt, &base, &secret)
                        {
                            any_ok = true;
                            for m in list {
                                if seen.insert(m.clone()) {
                                    merged.push(m);
                                }
                            }
                        }
                    }
                    if any_ok {
                        Ok(merged)
                    } else {
                        Err("模型列表拉取失败".to_string())
                    }
                })
                .await;
                match fetched {
                    Ok(Ok(list)) if !list.is_empty() => {
                        if let Ok(mut cache) = MODEL_CACHE.lock() {
                            cache.insert(connection_id.clone(), (now, list.clone()));
                        }
                        save_models_json(&deps.db, &connection_id, &list);
                        list
                    }
                    Ok(Ok(_)) | Ok(Err(_)) | Err(_) => fallback(),
                }
            }
        }
    } else if entry.platform == "qoder" {
        match crate::gateway::adapter::qoder::models(deps, entry).await {
            Ok(list) => list,
            Err(reason) => {
                unavailable_reasons.insert(entry.slug.clone(), reason);
                Vec::new()
            }
        }
    } else if entry.platform == "trae" {
        match crate::gateway::adapter::trae_models::models(deps, entry).await {
            Ok(list) => list,
            Err(reason) => {
                unavailable_reasons.insert(entry.slug.clone(), reason);
                Vec::new()
            }
        }
    } else if entry.platform == "workbuddy" {
        if connected(&entry.status) && super::route::source_is_current(deps, entry) {
            match crate::gateway::adapter::workbuddy::models(deps, &entry.connection_id).await {
                Ok(list) if list.is_empty() => {
                    unavailable_reasons.insert(
                        entry.slug.clone(),
                        "WorkBuddy 未返回可通过此账号直接调用的具体模型".into(),
                    );
                    list
                }
                Ok(list) => list,
                Err(reason) => {
                    unavailable_reasons.insert(entry.slug.clone(), reason);
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        }
    } else if matches!(
        entry.platform.as_str(),
        "codex" | "grok" | "gemini" | "zcode" | "croli" | "mimo" | "minimax" | "codearts" | "antigravity"
    ) && connected(&entry.status)
    {
        fetch_cached_subscription_models(deps, entry, now).await
    } else if entry.platform == "codex" {
        snap.models_json_by_conn
            .get(&entry.connection_id)
            .filter(|l| !l.is_empty())
            .cloned()
            .unwrap_or_else(|| {
                builtin_subscription_models(&entry.platform)
                    .iter()
                    .map(|m| m.to_string())
                    .collect()
            })
    } else {
        builtin_subscription_models(&entry.platform)
            .iter()
            .map(|m| m.to_string())
            .collect()
    }
}

async fn fetch_cached_subscription_models(
    deps: &Arc<ProxyDeps>,
    entry: &crate::gateway::route::PoolEntry,
    now: i64,
) -> Vec<String> {
    let cached = MODEL_CACHE.lock().ok().and_then(|cache| {
        cache
            .get(&entry.connection_id)
            .filter(|(at, _)| now - *at < MODEL_CACHE_TTL_MS)
            .map(|(_, list)| list.clone())
    });
    if let Some(list) = cached {
        return list;
    }
    let fetched = match entry.platform.as_str() {
        "codex" => crate::gateway::adapter::codex::models(deps, &entry.connection_id).await,
        "grok" => crate::gateway::adapter::grok::models(deps, &entry.connection_id).await,
        "zcode" => crate::gateway::adapter::zcode::models(deps, &entry.connection_id).await,
        "croli" => crate::gateway::adapter::croli::models(deps, &entry.connection_id).await,
        "mimo" => crate::gateway::adapter::mimo::models(deps, &entry.connection_id).await,
        "minimax" => crate::gateway::adapter::minimax::models(deps, &entry.connection_id).await,
        "codearts" => crate::gateway::adapter::codearts::models(deps, &entry.connection_id).await,
        "antigravity" => crate::gateway::adapter::antigravity::models(deps, &entry.connection_id).await,
        _ => crate::gateway::adapter::gemini_subscription::models(deps, &entry.connection_id).await,
    };
    match fetched {
        Ok(list) if !list.is_empty() => {
            if let Ok(mut cache) = MODEL_CACHE.lock() {
                cache.insert(entry.connection_id.clone(), (now, list.clone()));
            }
            save_models_json(&deps.db, &entry.connection_id, &list);
            list
        }
        _ => load_models_json(&deps.db, &entry.connection_id).unwrap_or_else(|| {
            if entry.platform == "codex" {
                builtin_subscription_models(&entry.platform)
                    .iter()
                    .map(|m| m.to_string())
                    .collect()
            } else {
                Vec::new()
            }
        }),
    }
}

fn load_models_json(db: &std::sync::Arc<std::sync::Mutex<rusqlite::Connection>>, id: &str) -> Option<Vec<String>> {
    let conn = db.try_lock().ok()?;
    let text: Option<String> = conn
        .query_row("SELECT models_json FROM connections WHERE id = ?1", [id], |r| r.get(0))
        .ok()?;
    serde_json::from_str::<Vec<String>>(text?.as_str()).ok().filter(|list| !list.is_empty())
}

fn save_models_json(
    db: &std::sync::Arc<std::sync::Mutex<rusqlite::Connection>>,
    id: &str,
    models: &[String],
) {
    let Ok(json) = serde_json::to_string(models) else { return };
    if let Ok(conn) = db.try_lock() {
        let _ = conn.execute("UPDATE connections SET models_json = ?2 WHERE id = ?1", rusqlite::params![id, json]);
        crate::gateway::runtime_state::invalidate_global();
    }
}
async fn split(request: Request) -> Result<(String, HeaderMap, axum::body::Bytes), Response> {
    let (parts, body) = request.into_parts();
    let path = parts
        .uri
        .path_and_query()
        .map(|p| p.as_str().to_string())
        .unwrap_or_default();
    let bytes = axum::body::to_bytes(body, BODY_LIMIT)
        .await
        .map_err(|error| error_json(StatusCode::BAD_REQUEST, &format!("读取请求体失败：{error}")))?;
    Ok((path, parts.headers, bytes))
}

/// `POST /v1/messages`（Anthropic Messages 协议入口）。
async fn messages(State(deps): State<Arc<ProxyDeps>>, request: Request) -> Response {
    serve(deps, crate::gateway::wire::CallerProtocol::Anthropic, request).await
}

/// `POST /v1/chat/completions`（OpenAI Chat 协议入口）。
async fn chat(State(deps): State<Arc<ProxyDeps>>, request: Request) -> Response {
    serve(deps, crate::gateway::wire::CallerProtocol::Chat, request).await
}

/// `POST /v1/responses`（OpenAI Responses 协议入口）。
async fn responses(State(deps): State<Arc<ProxyDeps>>, request: Request) -> Response {
    serve(deps, crate::gateway::wire::CallerProtocol::Responses, request).await
}

/// 三类协议入口的共同流程：JS 钩子 onRequest（3.8）→ 隐私脱敏（P5）→ 选路转发 →
/// 回填占位符 → 响应侧中间件（think-tags，流式走 onEvent）→ JS 钩子 onResponse（留副本，发完即走）。
async fn serve(deps: Arc<ProxyDeps>, protocol: crate::gateway::wire::CallerProtocol, request: Request) -> Response {
    use crate::gateway::wire::CallerProtocol;
    let client_key = request.extensions().get::<ClientKeyName>().map(|k| k.0.clone());
    let loopback = request
        .extensions()
        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
        .is_none_or(|peer| peer.0.ip().is_loopback());
    let (path, headers, body) = match split(request).await {
        Ok(parts) => parts,
        Err(response) => return response,
    };
    let middlewares = deps.runtime_state.snapshot(&deps.db).middlewares.clone();
    let hook_protocol = match protocol {
        CallerProtocol::Anthropic => "anthropic",
        CallerProtocol::Chat => "chat",
        CallerProtocol::Responses => "responses",
    };
    let hooks = crate::gateway::js_hooks::hooks_of(&middlewares);
    let (body, accepted) = if hooks.is_empty() {
        (body, None)
    } else {
        let agent = crate::gateway::wire::agent_from_headers(&headers).agent;
        let ctx = crate::gateway::js_hooks::RequestCtx {
            protocol: hook_protocol,
            path: path.clone(),
            session: crate::gateway::wire::routed_session_identity(agent.as_deref(), &headers, &body).map(|s| s.session_id),
            agent,
            subagent: headers.contains_key("x-claude-code-agent-id")
                || headers.get("x-openai-subagent").and_then(|v| v.to_str().ok()) == Some("collab_spawn"),
            origin: if client_key.is_some() { "gateway-key" } else if loopback { "local" } else { "remote" },
        };
        crate::gateway::js_hooks::on_request(&hooks, body, ctx).await
    };
    let response = crate::gateway::wire::handle(protocol, deps.clone(), headers, body, &path, client_key).await;
    let response = crate::gateway::mask::restore_middleware(response, &middlewares).await;
    crate::gateway::js_hooks::on_response(accepted, response)
}

/// `POST /v1beta/models/{model}:generateContent`（Gemini CLI 原生入口）。
/// 模型 id 允许带斜杠（`<slug>/<model>`），所以用 catch-all 路径参数。
async fn gemini_generate(
    State(deps): State<Arc<ProxyDeps>>,
    axum::extract::Path(call): axum::extract::Path<String>,
    request: Request,
) -> Response {
    let Some((model, method)) = call.rsplit_once(':') else {
        return crate::gateway::adapter::gemini::error_response(
            StatusCode::NOT_FOUND,
            "路径应为 /v1beta/models/{model}:generateContent",
        );
    };
    let method = match method {
        "generateContent" => crate::gateway::adapter::gemini::GeminiMethod::Generate,
        "streamGenerateContent" => crate::gateway::adapter::gemini::GeminiMethod::Stream,
        "countTokens" => crate::gateway::adapter::gemini::GeminiMethod::Count,
        other => {
            return crate::gateway::adapter::gemini::error_response(
                StatusCode::NOT_FOUND,
                &format!("不支持的方法：{other}"),
            );
        }
    };
    // 先留一份请求头：Agent 识别与流水记录要用，请求体读取会消费 request
    let client_key = request.extensions().get::<ClientKeyName>().map(|k| k.0.clone());
    let mut headers = request.headers().clone();
    if !headers.contains_key("x-goog-api-key") {
        if let Some(key) = request.uri().query().and_then(|q| {
            url::form_urlencoded::parse(q.as_bytes())
                .find(|(k, _)| k == "key")
                .map(|(_, v)| v.into_owned())
        }) {
            if let Ok(val) = axum::http::HeaderValue::from_str(&key) {
                headers.insert("x-goog-api-key", val);
            }
        }
    }
    let body = match axum::body::to_bytes(request.into_body(), BODY_LIMIT).await {
        Ok(bytes) => bytes,
        Err(error) => {
            return crate::gateway::adapter::gemini::error_response(
                StatusCode::BAD_REQUEST,
                &format!("读取请求体失败：{error}"),
            );
        }
    };
    // Gemini 的 inlineData 常是 URL 安全 base64（google-genai SDK），先统一成标准写法
    let body = crate::gateway::base64_input::standardize_body(body);
    crate::gateway::adapter::gemini::handle(deps, model, method, body, &headers, client_key).await
}

/// `GET /v1beta/models`：Gemini 格式的模型清单（只读缓存，不在这里打上游）。
async fn gemini_models(State(deps): State<Arc<ProxyDeps>>) -> Response {
    if deps.pool_index().is_err() {
        return error_json(StatusCode::SERVICE_UNAVAILABLE, "网关状态暂不可用");
    }
    let snap = deps.runtime_state.snapshot(&deps.db);
    let mut pool = snap.pool.clone();
    pool.sort_by_key(|entry| snap.source_order.get(&entry.connection_id).copied().unwrap_or((i64::MAX, i64::MAX)));
    let now = now_ms();
    let mut models: Vec<serde_json::Value> = Vec::new();
    for entry in &pool {
        // 与 POST /v1beta/models/*（adapter/gemini.rs）保持一致：仅暴露 API Key 与 Gemini 订阅来源
        if entry.kind != "api" && entry.platform != "gemini" {
            continue;
        }
        let pslug = snap
            .pool_slugs
            .get(&entry.connection_id)
            .cloned()
            .unwrap_or_else(|| entry.slug.clone());
        let disabled = snap.pool_configs.get(&pslug).map(|cfg| &cfg.disabled_models);
        let list: Vec<String> = if entry.kind == "api" {
            MODEL_CACHE
                .lock()
                .ok()
                .and_then(|cache| {
                    cache
                        .get(&entry.connection_id)
                        .filter(|(at, _)| now - *at < MODEL_CACHE_TTL_MS)
                        .map(|(_, list)| list.clone())
                })
                .or_else(|| snap.models_json_by_conn.get(&entry.connection_id).filter(|l| !l.is_empty()).cloned())
                .or_else(|| entry.model.clone().map(|model| vec![model]))
                .unwrap_or_default()
        } else {
            load_models_json(&deps.db, &entry.connection_id).unwrap_or_else(|| {
                builtin_subscription_models(&entry.platform)
                    .iter()
                    .map(|m| m.to_string())
                    .collect()
            })
        };
        for model in list {
            if disabled.is_some_and(|set| set.contains(&model)) {
                continue;
            }
            models.push(serde_json::json!({
                "name": format!("models/{}/{}", entry.slug, model),
                "displayName": format!("{} · {model}", entry.name),
                "supportedGenerationMethods": ["generateContent", "streamGenerateContent"],
            }));
        }
    }
    json_response(StatusCode::OK, serde_json::json!({"models": models}).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 与 proxy.rs 测试同款手法：真实监听随机端口 + reqwest 调用，不引入 tower 依赖。
    async fn spawn_router(deps: Arc<ProxyDeps>) -> String {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = router(deps);
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn models_endpoint_answers_empty_list_when_pool_empty() {
        let base = spawn_router(crate::proxy::test_support::bare_deps()).await;
        let body = reqwest::Client::builder().no_proxy().build().unwrap()
            .get(format!("{base}/v1/models"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        let value: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(value["object"], "list");
        assert_eq!(value["data"].as_array().map(Vec::len), Some(0));
    }

    /// Host 校验（P2.2 DNS rebinding 防御）在局域网共享（P8.3）下的放宽边界：
    /// 只放宽到 IP 字面量（局域网客户端连的就是 IP），域名照旧拒绝。
    #[test]
    fn host_check_allows_ip_literals_only_when_lan_shared() {
        for value in ["127.0.0.1:12731", "localhost:12731", "[::1]:12731", "127.0.0.1", "localhost"] {
            assert!(host_allowed(value, false), "回环 Host 任何模式下都放行：{value}");
        }
        assert!(!host_allowed("evil.example:12731", false));
        assert!(!host_allowed("192.168.1.5:12731", false), "共享关闭时局域网 IP 也拒绝");
        for value in ["192.168.1.5:12731", "10.0.0.2", "[fe80::1]:12731"] {
            assert!(host_allowed(value, true), "共享时 IP Host 放行：{value}");
        }
        for value in ["evil.example:12731", "jolu.local", "sub.evil.example"] {
            assert!(!host_allowed(value, true), "共享时域名 Host 仍拒绝（rebound 域名进不来）：{value}");
        }
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn workbuddy_menu_does_not_fabricate_default_for_an_unavailable_source() {
        let deps = crate::proxy::test_support::bare_deps();
        let sealed = crate::provider_browser_auth::seal("wb-menu", &crate::provider_browser_auth::Credential::Workbuddy {
            edition: "cn".into(), session: crate::workbuddy_browser_auth::Session {
                token: "fixture-token".into(), domain: "www.workbuddy.cn".into(), user_id: "fixture-user".into(),
                enterprise_id: None, email: None, expires_at: None,
            },
        }).unwrap();
        deps.db.lock().unwrap().execute("INSERT INTO connections(id,platform,kind,name,secret,status,serve_enabled,created_ms,slug,models_json) VALUES('wb-menu','workbuddy','auth','WorkBuddy',?1,'invalid',1,1,'wb-menu','[\"default\"]')", [sealed]).unwrap();
        let response = models(State(deps), axum::http::Uri::from_static("/v1/models")).await;
        let body = axum::body::to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(value["data"].as_array().unwrap().is_empty(), "默认别名不能当作已查询的账号模型");
        assert_eq!(value["unavailable"][0], "wb-menu");
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn trae_menu_uses_bound_catalog_and_reports_invalid_auth_instead_of_handwritten_model() {
        use sha2::{Digest, Sha256};
        let deps = crate::proxy::test_support::bare_deps();
        let secret = crate::provider_browser_auth::seal("trae-menu", &crate::provider_browser_auth::Credential::Trae {
            edition: "cn".into(), session: crate::trae_browser_auth::Session {
                token: "fixture-menu".into(), host: "https://api.trae.cn".into(),
                expires_at: "2099-01-01T00:00:00Z".into(), account: None, user_id: "menu-user".into(),
            },
        }).unwrap();
        let cached = serde_json::json!({"credential_hash":format!("{:x}", Sha256::digest(secret.as_bytes())),"edition":"cn",
            "fetched_ms":chrono::Utc::now().timestamp_millis(),"models":["live-model"]}).to_string();
        deps.db.lock().unwrap().execute("INSERT INTO connections(id,platform,kind,name,secret,status,serve_enabled,created_ms,slug,model,models_json) VALUES('trae-menu','trae','auth','Trae',?1,'connected',1,1,'trae-menu','handwritten',?2)", rusqlite::params![secret,cached]).unwrap();
        let response = models(State(deps.clone()), axum::http::Uri::from_static("/v1/models")).await;
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 4096).await.unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["data"][0]["id"], "trae-menu/live-model");
        deps.db.lock().unwrap().execute("UPDATE connections SET secret='invalid-fixture' WHERE id='trae-menu'", []).unwrap();
        let response = models(State(deps), axum::http::Uri::from_static("/v1/models")).await;
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        let bytes = axum::body::to_bytes(response.into_body(), 4096).await.unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("fixture-menu"));
    }

    #[tokio::test]
    async fn models_endpoint_reports_workbuddy_authorization_error() {
        let deps = crate::proxy::test_support::bare_deps();
        deps.db.lock().unwrap().execute(
            "INSERT INTO connections(id,platform,kind,name,secret,status,serve_enabled,created_ms,slug)
             VALUES('wb-auth','workbuddy','auth','WorkBuddy','invalid-fixture','connected',1,1,'wb-auth')",
            [],
        ).unwrap();
        let response = models(State(deps), axum::http::Uri::from_static("/v1/models")).await;
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        let body = axum::body::to_bytes(response.into_body(), 4096).await.unwrap();
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["error"]["message"], "浏览器授权无法解锁，请使用原系统用户重新授权");
    }

    /// models 端点真实清单：API 连接调上游 /v1/models（mock），订阅连接用内置清单。
    #[tokio::test]
    async fn models_endpoint_lists_pool_with_prefix_and_reports_unavailable() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let upstream_addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut raw = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let n = socket.read(&mut chunk).await.unwrap();
                if n == 0 { break; }
                raw.extend_from_slice(&chunk[..n]);
                if String::from_utf8_lossy(&raw).contains("\r\n\r\n") { break; }
            }
            let body = "{\"data\":[{\"id\":\"kimi-k2\"},{\"id\":\"kimi-k2-turbo\"}]}";
            let head = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            socket.write_all(head.as_bytes()).await.unwrap();
            socket.write_all(body.as_bytes()).await.unwrap();
            socket.flush().await.unwrap();
        });

        let deps = crate::proxy::test_support::bare_deps();
        {
            let conn = deps.db.lock().unwrap();
            conn.execute(
                "INSERT INTO connections(id,platform,kind,name,secret,masked,base_url,protocol,serve_enabled,created_ms,slug)
                 VALUES('c-kimi','custom','api','Kimi','sk-test','****',?1,'anthropic',1,1,'kimi')",
                [format!("http://{upstream_addr}")],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO connections(id,platform,kind,name,secret,masked,serve_enabled,created_ms,slug)
                 VALUES('c-claude','claude','auth','Claude 订阅','auth-x','****',1,2,'claude')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO connections(id,platform,kind,name,secret,masked,base_url,protocol,serve_enabled,created_ms,slug)
                 VALUES('c-dead','custom','api','Dead','sk-dead','****','http://127.0.0.1:1','openai',1,3,'dead')",
                [],
            )
            .unwrap();
        }
        // 清缓存保证走真实拉取
        MODEL_CACHE.lock().unwrap().clear();

        let base = spawn_router(deps).await;
        let body = reqwest::Client::builder().no_proxy().build().unwrap()
            .get(format!("{base}/v1/models"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        let value: serde_json::Value = serde_json::from_str(&body).unwrap();
        let ids: Vec<&str> = value["data"].as_array().unwrap()
            .iter().map(|m| m["id"].as_str().unwrap()).collect();
        assert!(ids.contains(&"kimi/kimi-k2"), "{ids:?}");
        assert!(ids.contains(&"kimi/kimi-k2-turbo"), "{ids:?}");
        assert!(ids.contains(&"claude/claude-sonnet-5-5"), "订阅连接用内置清单：{ids:?}");
        let unavailable = value["unavailable"].as_array().unwrap();
        assert_eq!(unavailable.len(), 1, "拉取失败的连接要单独标出：{body}");
        assert_eq!(unavailable[0], "dead");
    }

    /// 暂停的来源仍在菜单里，带上状态，并用上次成功的模型清单——已存的 id 不能消失。
    #[tokio::test]
    async fn paused_source_stays_in_menu_with_status_and_last_models() {
        let deps = crate::proxy::test_support::bare_deps();
        {
            let conn = deps.db.lock().unwrap();
            conn.execute(
                "INSERT INTO connections(id,platform,kind,name,secret,masked,base_url,protocol,serve_enabled,status,created_ms,slug,models_json)
                 VALUES('c-paused-menu','custom','api','Kimi','sk-test','****','http://127.0.0.1:1','anthropic',1,'paused',1,'kimi','[\"kimi-k2\"]')",
                [],
            )
            .unwrap();
        }
        let base = spawn_router(deps).await;
        let body = reqwest::Client::builder().no_proxy().build().unwrap()
            .get(format!("{base}/v1/models"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        let value: serde_json::Value = serde_json::from_str(&body).unwrap();
        let ids: Vec<&str> = value["data"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["kimi/kimi-k2"], "{body}");
        let item = &value["data"][0];
        assert_eq!(item["status"], "paused");
        assert!(item["display_name"].as_str().unwrap().contains("已暂停"), "{body}");
    }

    /// 浏览器跨站请求（带 Origin）在进入任何 handler 之前就被拒绝。
    #[tokio::test]
    async fn cross_site_browser_requests_are_rejected() {
        let base = spawn_router(crate::proxy::test_support::bare_deps()).await;
        let res = reqwest::Client::builder().no_proxy().build().unwrap()
            .get(format!("{base}/v1/models"))
            .header("origin", "https://evil.example")
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), reqwest::StatusCode::FORBIDDEN);
        let res = reqwest::Client::builder().no_proxy().build().unwrap()
            .get(format!("{base}/v1/models"))
            .header("host", "evil.example:12731")
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), reqwest::StatusCode::FORBIDDEN, "非回环 Host 必须拒绝");
    }

    #[test]
    fn loopback_host_accepts_only_local_names() {
        for ok in ["127.0.0.1:12731", "localhost:12731", "[::1]:12731", "127.0.0.1"] {
            assert!(host_allowed(ok, false), "{ok}");
        }
        for bad in ["evil.example:12731", "10.0.0.2:12731", "127.0.0.1.evil.example", ""] {
            assert!(!host_allowed(bad, false), "{bad}");
        }
    }

    /// Codex 保留 OAuth 时走 `/backend-api/codex/responses`，必须与 `/v1/responses` 同一处理链。
    #[tokio::test]
    async fn codex_backend_path_reaches_the_gateway() {
        let base = spawn_router(crate::proxy::test_support::bare_deps()).await;
        let res = reqwest::Client::builder().no_proxy().build().unwrap()
            .post(format!("{base}/backend-api/codex/responses"))
            .header("content-type", "application/json")
            .body(r#"{"model":"kimi/kimi-k2","input":[]}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), reqwest::StatusCode::BAD_REQUEST);
        let body = res.text().await.unwrap();
        assert!(body.contains("模型池为空"), "{body}");
    }

    /// Gemini CLI 原生端点：请求翻成 OpenAI Chat，响应再翻回 Gemini 形状。
    #[tokio::test]
    async fn gemini_generate_translates_to_openai_chat_end_to_end() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let upstream_addr = listener.local_addr().unwrap();
        let upstream = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut raw = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let n = socket.read(&mut chunk).await.unwrap();
                if n == 0 { break; }
                raw.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&raw);
                let Some(split) = text.find("\r\n\r\n") else { continue };
                let length = text[..split]
                    .lines()
                    .find_map(|l| l.split_once(':'))
                    .filter(|(k, _)| k.trim().eq_ignore_ascii_case("content-length"))
                    .and_then(|(_, v)| v.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if raw.len() >= split + 4 + length { break; }
            }
            let request = String::from_utf8_lossy(&raw).to_string();
            let body = r#"{"choices":[{"message":{"content":"hi from openai"},"finish_reason":"stop"}],"usage":{"prompt_tokens":7,"completion_tokens":3,"total_tokens":10}}"#;
            let head = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            socket.write_all(head.as_bytes()).await.unwrap();
            socket.write_all(body.as_bytes()).await.unwrap();
            socket.flush().await.unwrap();
            request.to_lowercase()
        });

        let deps = crate::proxy::test_support::bare_deps();
        {
            let conn = deps.db.lock().unwrap();
            conn.execute(
                "INSERT INTO connections(id,platform,kind,name,secret,masked,base_url,protocol,serve_enabled,created_ms,slug)
                 VALUES('c-gem','custom','api','Gem','sk-gem','****',?1,'openai',1,1,'gem')",
                [format!("http://{upstream_addr}")],
            )
            .unwrap();
        }
        let base = spawn_router(deps.clone()).await;
        let response = reqwest::Client::builder().no_proxy().build().unwrap()
            .post(format!("{base}/v1beta/models/gem/gemini-2.5-pro:generateContent"))
            .header("content-type", "application/json")
            .header("user-agent", "CloudCodeVSCode/0.65.0 (aidev_client; os_type=Windows; proxy_client=geminicli)")
            .body(r#"{"contents":[{"role":"user","parts":[{"text":"hello"}]}],"generationConfig":{"temperature":0.1}}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        let body: serde_json::Value = serde_json::from_str(&response.text().await.unwrap()).unwrap();
        assert_eq!(body["candidates"][0]["content"]["parts"][0]["text"], "hi from openai");
        assert_eq!(body["candidates"][0]["finishReason"], "STOP");
        assert_eq!(body["usageMetadata"]["totalTokenCount"], 10);

        let request = upstream.await.unwrap();
        assert!(request.starts_with("post /v1/chat/completions "), "{request}");
        assert!(request.contains("authorization: bearer sk-gem"), "{request}");
        assert!(request.contains("\"model\":\"gemini-2.5-pro\""), "slug 必须被去掉：{request}");
        assert!(request.contains("\"stream\":false"), "{request}");
        assert!(request.contains("\"role\":\"user\""), "{request}");

        // 统一网关：Gemini 入口同样写路由流水，识别新版 UA；不带会话头时按首轮对话指纹归入 gw: 会话
        crate::gateway::route_log::flush();
        let rows = crate::gateway::route_log::recent(&deps.db.lock().unwrap(), 5).unwrap();
        let row = rows.iter().find(|r| r.requested_model == "gem/gemini-2.5-pro").expect("Gemini 请求应写入路由流水");
        assert_eq!((row.agent.as_deref(), row.result.as_str(), row.connection_id.as_deref()), (Some("gemini"), "ok", Some("c-gem")));
        assert!(
            row.session_id.as_deref().is_some_and(|id| id.starts_with("gw:") && id.len() == 15),
            "Gemini 入口无会话头时应按首轮对话指纹归入 gw: 会话：{:?}",
            row.session_id
        );
    }

    #[tokio::test]
    async fn messages_endpoint_rejects_when_pool_is_empty() {
        let base = spawn_router(crate::proxy::test_support::bare_deps()).await;
        let res = reqwest::Client::builder().no_proxy().build().unwrap()
            .post(format!("{base}/v1/messages"))
            .header("content-type", "application/json")
            .body(r#"{"model":"kimi/kimi-k2"}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), reqwest::StatusCode::BAD_REQUEST);
        let body = res.text().await.unwrap();
        assert!(body.contains("模型池为空"), "空池要给用户下一步指引：{body}");
    }

    /// 端到端主路径：serve_enabled 的 API 连接 → slug 命中 → 模型改写 + 凭证替换 → 上游响应回传。
    #[tokio::test]
    async fn codex_responses_reach_a_chat_only_source_through_translation() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let upstream_addr = listener.local_addr().unwrap();
        let upstream = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut raw = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let n = socket.read(&mut chunk).await.unwrap();
                if n == 0 { break; }
                raw.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&raw);
                let Some(split) = text.find("\r\n\r\n") else { continue };
                let length = text[..split]
                    .lines()
                    .find_map(|l| l.split_once(':'))
                    .filter(|(k, _)| k.trim().eq_ignore_ascii_case("content-length"))
                    .and_then(|(_, v)| v.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if raw.len() >= split + 4 + length { break; }
            }
            let request = String::from_utf8_lossy(&raw).to_string();
            let body = r#"{"id":"x","model":"deepseek-chat","choices":[{"message":{"content":"你好"}}],"usage":{"prompt_tokens":3,"completion_tokens":2}}"#;
            let head = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            socket.write_all(head.as_bytes()).await.unwrap();
            socket.write_all(body.as_bytes()).await.unwrap();
            socket.flush().await.unwrap();
            request
        });
        let deps = crate::proxy::test_support::bare_deps();
        {
            let conn = deps.db.lock().unwrap();
            conn.execute(
                "INSERT INTO connections(id,platform,kind,name,secret,masked,base_url,protocol,serve_enabled,created_ms,slug)
                 VALUES('c-ds','custom','api','DeepSeek','sk-ds','****',?1,'openai',1,1,'ds')",
                [format!("http://{upstream_addr}")],
            )
            .unwrap();
        }
        let base = spawn_router(deps.clone()).await;
        let res = reqwest::Client::builder().no_proxy().build().unwrap()
            .post(format!("{base}/v1/responses"))
            .header("content-type", "application/json")
            .header("authorization", "Bearer jolu-codex")
            .body(r#"{"model":"ds/deepseek-chat","instructions":"简短回答","input":[{"type":"message","role":"user","content":[{"type":"input_text","text":"hi"}]}]}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), reqwest::StatusCode::OK);
        let value: serde_json::Value = res.json().await.unwrap();
        assert_eq!(value["object"], "response");
        assert_eq!(value["output"][0]["content"][0]["text"], "你好");
        assert_eq!(value["usage"]["total_tokens"], 5);
        let request = upstream.await.unwrap();
        assert!(request.starts_with("POST /v1/chat/completions"), "上游收到的是 Chat 路径：{request}");
        assert!(request.contains(r#""role":"system""#) && request.contains("简短回答"), "{request}");
    }

    #[tokio::test]
    async fn full_relay_path_serves_enabled_connection_end_to_end() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let upstream_addr = listener.local_addr().unwrap();
        let upstream = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut raw = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let n = socket.read(&mut chunk).await.unwrap();
                if n == 0 { break; }
                raw.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&raw);
                let Some(split) = text.find("\r\n\r\n") else { continue };
                let length = text[..split]
                    .lines()
                    .find_map(|l| l.split_once(':'))
                    .filter(|(k, _)| k.trim().eq_ignore_ascii_case("content-length"))
                    .and_then(|(_, v)| v.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if raw.len() >= split + 4 + length { break; }
            }
            let request = String::from_utf8_lossy(&raw).to_lowercase();
            let body = "{\"content\":[{\"text\":\"hi\"}]}";
            let head = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            socket.write_all(head.as_bytes()).await.unwrap();
            socket.write_all(body.as_bytes()).await.unwrap();
            socket.flush().await.unwrap();
            request
        });

        // 构造网关 deps：库里有且仅有一条 serve_enabled 的 anthropic 连接
        let deps = crate::proxy::test_support::bare_deps();
        {
            let conn = deps.db.lock().unwrap();
            conn.execute(
                "INSERT INTO connections(id,platform,kind,name,secret,masked,base_url,protocol,serve_enabled,created_ms,slug)
                 VALUES('c-kimi','custom','api','Kimi','sk-upstream-key','****','anthropic-upstream-placeholder','anthropic',1,1,'kimi')",
                [],
            )
            .unwrap();
            conn.execute("UPDATE connections SET base_url = ?1 WHERE id='c-kimi'", [format!("http://{upstream_addr}")])
                .unwrap();
        }

        let base = spawn_router(deps.clone()).await;
        let res = reqwest::Client::builder().no_proxy().build().unwrap()
            .post(format!("{base}/v1/messages"))
            .header("content-type", "application/json")
            .header("x-api-key", "jolu-claude-code")
            .body(r#"{"model":"kimi/kimi-k2","max_tokens":64,"messages":[]}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), reqwest::StatusCode::OK);
        assert_eq!(res.headers().get("x-jolu-gateway").unwrap(), "kimi");
        let body = res.text().await.unwrap();
        assert!(body.contains("hi"), "{body}");

        let request = upstream.await.unwrap();
        assert!(request.contains("x-api-key: sk-upstream-key"), "{request}");
        assert!(!request.contains("jolu-claude-code"), "调用方令牌不能漏给上游：{request}");
        assert!(request.contains("\"model\":\"kimi-k2\""), "模型名必须已改写：{request}");
    }

    /// V10 上下文观察端到端：带会话标识的 Claude Code 请求经网关转发后，快照按上游用量校准，
    /// 解析的是调用方发来的请求体（挂点见执行文档 §6）；没有会话标识的请求不建快照。
    #[tokio::test]
    async fn context_snapshot_is_captured_and_calibrated_end_to_end() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let upstream_addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else { return };
                let mut raw = Vec::new();
                let mut chunk = [0u8; 65536];
                loop {
                    let n = socket.read(&mut chunk).await.unwrap();
                    if n == 0 { break; }
                    raw.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&raw);
                    let Some(split) = text.find("\r\n\r\n") else { continue };
                    let length = text[..split]
                        .lines()
                        .find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case("content-length")))
                        .and_then(|(_, v)| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    if raw.len() >= split + 4 + length { break; }
                }
                let body = r#"{"id":"msg_1","type":"message","role":"assistant","content":[{"type":"text","text":"ok"}],"usage":{"input_tokens":100,"cache_read_input_tokens":40000,"cache_creation_input_tokens":0,"output_tokens":5}}"#;
                let head = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                socket.write_all(head.as_bytes()).await.unwrap();
                socket.write_all(body.as_bytes()).await.unwrap();
                socket.flush().await.unwrap();
            }
        });
        let deps = crate::proxy::test_support::bare_deps();
        {
            let conn = deps.db.lock().unwrap();
            conn.execute(
                "INSERT INTO connections(id,platform,kind,name,secret,masked,base_url,protocol,serve_enabled,created_ms,slug)
                 VALUES('c-kimi','custom','api','Kimi','sk-upstream-key','****',?1,'anthropic',1,1,'kimi')",
                [format!("http://{upstream_addr}")],
            )
            .unwrap();
        }
        let mut body: serde_json::Value =
            serde_json::from_str(include_str!("context/testdata/claude-code-2.1.326-3.anthropic.json")).unwrap();
        body["model"] = "kimi/kimi-k2".into();
        body["stream"] = false.into();
        // 不带会话的那次要去掉 metadata：Claude Code 的 metadata.user_id 里也带 session_id，网关会从请求体认出会话
        let mut anonymous = body.clone();
        anonymous.as_object_mut().unwrap().remove("metadata");
        let (body, anonymous) = (body.to_string(), anonymous.to_string());
        let base = spawn_router(deps.clone()).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let send = |session: Option<&'static str>| {
            let mut request = client
                .post(format!("{base}/v1/messages"))
                .header("content-type", "application/json")
                .header("x-api-key", "jolu-claude-code")
                .body(if session.is_some() { body.clone() } else { anonymous.clone() });
            if let Some(session) = session {
                request = request.header("x-claude-code-session-id", session);
            }
            request.send()
        };
        let res = send(Some("3f2a6c1e-0b5d-4a8e-9c71-2d4e6f8a0b1c")).await.unwrap();
        assert_eq!(res.status(), reqwest::StatusCode::OK);
        let _ = res.text().await.unwrap();
        // 解析在后台线程：最多等 5 秒到已校准
        let mut row = None;
        for _ in 0..100 {
            let found = {
                let conn = deps.db.lock().unwrap();
                let id: Option<i64> = conn
                    .query_row("SELECT id FROM gateway_context_snapshot ORDER BY id DESC LIMIT 1", [], |r| r.get(0))
                    .ok();
                id.and_then(|id| crate::gateway::context::store::get(&conn, id).unwrap())
            };
            if found.as_ref().is_some_and(|r| r.counted && r.state == "ready") {
                row = found;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let row = row.expect("快照应在 5 秒内写成已校准的 ready");
        assert_eq!((row.session_platform.as_str(), row.session_id.as_str()), ("claude", "3f2a6c1e-0b5d-4a8e-9c71-2d4e6f8a0b1c"));
        assert_eq!((row.input_tokens, row.output_tokens, row.cache_read), (Some(40_100), Some(5), Some(40_000)));
        assert_eq!(row.connection_id.as_deref(), Some("c-kimi"));
        assert_eq!(row.parts.as_ref().unwrap().iter().map(|p| p.tokens).sum::<i64>(), 40_100);
        assert!(row.estimated.is_some_and(|e| e > 10_000 && e != 40_100), "估算值保留：{:?}", row.estimated);
        crate::gateway::route_log::flush();
        let request_id: i64 = {
            let conn = deps.db.lock().unwrap();
            conn.query_row("SELECT request_id FROM gateway_route_log ORDER BY id DESC LIMIT 1", [], |r| r.get(0)).unwrap()
        };
        assert_eq!(row.request_id, Some(request_id), "与路由流水同一个 request_id");

        // 没有显式会话标识（不带会话头、请求体也没有 metadata）：照常转发，并按首轮对话指纹归入独立的 gw: 路由会话，不污染显式会话
        let res = send(None).await.unwrap();
        assert_eq!(res.status(), reqwest::StatusCode::OK);
        let _ = res.text().await.unwrap();
        let mut fallback_sid = None;
        for _ in 0..100 {
            let found: Option<String> = deps
                .db
                .lock()
                .unwrap()
                .query_row(
                    "SELECT session_id FROM gateway_context_snapshot WHERE session_id != ?1 ORDER BY id DESC LIMIT 1",
                    ["3f2a6c1e-0b5d-4a8e-9c71-2d4e6f8a0b1c"],
                    |r| r.get(0),
                )
                .ok();
            if found.is_some() {
                fallback_sid = found;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(
            fallback_sid.as_deref().is_some_and(|id| id.starts_with("gw:") && id.len() == 15),
            "无显式会话头时应落入独立的 gw: 路由会话：{fallback_sid:?}"
        );
        let explicit_count: i64 = deps
            .db
            .lock()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM gateway_context_snapshot WHERE session_id = ?1",
                ["3f2a6c1e-0b5d-4a8e-9c71-2d4e6f8a0b1c"],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(explicit_count, 1);
    }

    /// 隐私脱敏（P5）端到端：开启后上游只见占位符，调用方从回复里拿回真值。
    #[tokio::test]
    async fn privacy_masking_masks_upstream_body_and_restores_response() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let _gate = crate::gateway::mask::test_support::GATE.lock().unwrap();
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let upstream_addr = listener.local_addr().unwrap();
        let upstream = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut raw = Vec::new();
            let mut chunk = [0u8; 8192];
            loop {
                let n = socket.read(&mut chunk).await.unwrap();
                if n == 0 { break; }
                raw.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&raw);
                let Some(split) = text.find("\r\n\r\n") else { continue };
                let length = text[..split]
                    .lines()
                    .find_map(|l| l.split_once(':'))
                    .filter(|(k, _)| k.trim().eq_ignore_ascii_case("content-length"))
                    .and_then(|(_, v)| v.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if raw.len() >= split + 4 + length { break; }
            }
            let request = String::from_utf8_lossy(&raw).to_string();
            assert!(!request.contains("abcdefgh12345"), "原文不能出机：{request}");
            // 上游把收到的占位符原样回显（模型复述用户给的密钥的场景）
            let at = request.find("{{TOKEN_").expect("上游应收到占位符");
            let end = request[at..].find("}}").unwrap() + at + 2;
            let body = format!(r#"{{"content":[{{"text":"echo {}"}}]}}"#, &request[at..end]);
            let head = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            socket.write_all(head.as_bytes()).await.unwrap();
            socket.write_all(body.as_bytes()).await.unwrap();
            socket.flush().await.unwrap();
        });

        let deps = crate::proxy::test_support::bare_deps();
        {
            let conn = deps.db.lock().unwrap();
            conn.execute(
                "INSERT INTO connections(id,platform,kind,name,secret,masked,base_url,protocol,serve_enabled,created_ms,slug)
                 VALUES('c-mask','custom','api','Mask','sk-upstream-key','****',?1,'anthropic',1,1,'mask')",
                [format!("http://{upstream_addr}")],
            )
            .unwrap();
        }
        crate::gateway::mask::set_enabled(true);
        let base = spawn_router(deps).await;
        let res = reqwest::Client::builder().no_proxy().build().unwrap()
            .post(format!("{base}/v1/messages"))
            .header("content-type", "application/json")
            .header("x-api-key", "jolu-claude-code")
            .body(r#"{"model":"mask/m1","max_tokens":8,"messages":[{"role":"user","content":"密钥 token=abcdefgh12345 保存好"}]}"#)
            .send()
            .await
            .unwrap();
        crate::gateway::mask::set_enabled(false);
        assert_eq!(res.status(), reqwest::StatusCode::OK);
        let body = res.text().await.unwrap();
        // 上游只回显了占位符本体；换回后调用方看到的是原值
        assert!(body.contains("abcdefgh12345"), "调用方要拿回真值：{body}");
        assert!(!body.contains("TOKEN_"), "占位符不能露给调用方：{body}");
        upstream.await.unwrap();
    }

    /// 用收集器替换事件回调，返回 deps 与事件列表。
    fn deps_with_events() -> (Arc<ProxyDeps>, Arc<std::sync::Mutex<Vec<(&'static str, serde_json::Value)>>>) {
        let (emit, events) = crate::gateway::activity::test_support::collector();
        let mut deps = Arc::try_unwrap(crate::proxy::test_support::bare_deps()).ok().expect("新建的 deps 只有一个引用");
        deps.on_activity = emit;
        (Arc::new(deps), events)
    }

    /// 被拒：只有结束事件，source 为空，没有开始事件。
    #[tokio::test]
    async fn rejected_request_emits_only_end_event() {
        let (deps, events) = deps_with_events();
        let base = spawn_router(deps).await;
        let res = reqwest::Client::builder().no_proxy().build().unwrap()
            .post(format!("{base}/v1/messages"))
            .header("content-type", "application/json")
            .header("x-api-key", "jolu-claude-code")
            .body(r#"{"model":"kimi/kimi-k2"}"#)
            .send().await.unwrap();
        assert_eq!(res.status(), reqwest::StatusCode::BAD_REQUEST);
        let events = events.lock().unwrap();
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0].0, "gateway-route");
        assert_eq!(events[0].1["result"], "rejected");
        assert!(events[0].1["source"].is_null());
        assert_eq!(events[0].1["agent"], "claude-code");
    }

    /// 成功：先开始后结束，同一个 request_id；上游不可达也有结束事件（failed）。
    #[tokio::test]
    async fn served_request_emits_start_then_end_with_same_id() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let upstream_addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            for _ in 0..2 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut chunk = [0u8; 8192];
                let _ = socket.read(&mut chunk).await;
                let body = "{\"content\":[]}";
                let head = format!("HTTP/1.1 200 OK
Content-Type: application/json
Content-Length: {}
Connection: close

", body.len());
                let _ = socket.write_all(head.as_bytes()).await;
                let _ = socket.write_all(body.as_bytes()).await;
            }
        });
        let (deps, events) = deps_with_events();
        {
            let conn = deps.db.lock().unwrap();
            conn.execute(
                "INSERT INTO connections(id,platform,kind,name,secret,masked,base_url,protocol,serve_enabled,created_ms,slug)
                 VALUES('c-kimi','custom','api','Kimi','sk-upstream-key','****',?1,'anthropic',1,1,'kimi')",
                [format!("http://{upstream_addr}")],
            ).unwrap();
            // 第二个来源指向一个没人监听的端口：上游不可达
            conn.execute(
                "INSERT INTO connections(id,platform,kind,name,secret,masked,base_url,protocol,serve_enabled,created_ms,slug)
                 VALUES('c-dead','custom','api','Dead','sk-dead','****','http://127.0.0.1:9','anthropic',1,2,'dead')",
                [],
            ).unwrap();
        }
        let base = spawn_router(deps).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        for model in ["kimi/kimi-k2", "dead/m"] {
            let _ = client.post(format!("{base}/v1/messages"))
                .header("content-type", "application/json")
                .header("x-api-key", "jolu-codex")
                .body(format!(r#"{{"model":"{model}","max_tokens":8,"messages":[]}}"#))
                .send().await.unwrap();
        }
        let events = events.lock().unwrap();
        let names: Vec<_> = events.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, ["gateway-route-start", "gateway-route", "gateway-route-start", "gateway-route"], "{events:?}");
        let (ok_start, ok_end, dead_start, dead_end) = (&events[0].1, &events[1].1, &events[2].1, &events[3].1);
        assert_eq!(ok_start["request_id"], ok_end["request_id"]);
        assert_eq!(dead_start["request_id"], dead_end["request_id"]);
        assert_ne!(ok_start["request_id"], dead_start["request_id"], "并发配对靠 id，不能重复");
        assert_eq!(ok_start["source"], "kimi");
        assert_eq!(ok_start["agent"], "codex");
        assert_eq!(ok_end["result"], "ok");
        assert_eq!(ok_end["upstream_model"], "kimi-k2");
        assert_eq!(dead_end["result"], "failed");
        let text = format!("{events:?}");
        assert!(!text.contains("sk-upstream-key") && !text.contains("sk-dead") && !text.contains("messages"), "事件不能带凭证或请求体：{text}");
    }

    /// R5.6：多协议连接按 `protocol_urls` 分别拉取 `openai` 与 `gemini` 模型并合并进目录。
    #[tokio::test]
    async fn models_endpoint_fetches_gemini_and_multi_protocol_urls() {
        use axum::routing::get;
        let app = axum::Router::new()
            .route("/oai/v1/models", get(|| async {
                (
                    [(axum::http::header::CONTENT_TYPE, "application/json")],
                    r#"{"data":[{"id":"gpt-5"}]}"#,
                )
            }))
            .route("/gem/v1beta/models", get(|| async {
                (
                    [(axum::http::header::CONTENT_TYPE, "application/json")],
                    r#"{"models":[{"name":"models/gemini-2.5-pro"},{"name":"models/gemini-2.5-flash"}]}"#,
                )
            }));
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let base_mock = format!("http://{addr}");

        let deps = crate::proxy::test_support::bare_deps();
        {
            let conn = deps.db.lock().unwrap();
            let urls = serde_json::json!({
                "openai": format!("{base_mock}/oai"),
                "gemini": format!("{base_mock}/gem"),
            })
            .to_string();
            conn.execute(
                "INSERT INTO connections(id,platform,kind,name,secret,masked,base_url,protocol,supported_protocols_json,protocol_urls_json,serve_enabled,created_ms,slug)
                 VALUES('c-multi-gem','custom','api','MultiGem','sk-multi','****',?1,'openai','[\"openai\",\"gemini\"]',?2,1,1,'multi')",
                rusqlite::params![format!("{base_mock}/oai"), urls],
            )
            .unwrap();
        }
        MODEL_CACHE.lock().unwrap().clear();

        let base = spawn_router(deps).await;
        let body = reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .get(format!("{base}/v1/models"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        let value: serde_json::Value = serde_json::from_str(&body).unwrap();
        let ids: Vec<&str> = value["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].as_str().unwrap())
            .collect();
        assert!(ids.contains(&"multi/gpt-5"), "{ids:?}");
        assert!(ids.contains(&"multi/gemini-2.5-pro"), "{ids:?}");
        assert!(ids.contains(&"multi/gemini-2.5-flash"), "{ids:?}");
    }
}
