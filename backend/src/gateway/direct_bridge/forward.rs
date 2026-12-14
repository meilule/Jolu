//! `DirectBridge` 单连接 HTTP 转发管道与 `/direct/{agent}/v1/models` 单连接模型清单。
//!
//! 严格纪律：
//! - 只按 `agent` 对应的唯一 `DirectBridgeTarget` 转发，绕过模型池/`routing_groups`/failover，不检查 `serve_enabled`；
//! - **绝不调用 `gateway::wire::note_outcome` 或 `(deps.on_circuit)`**（熔断严格隔离）；
//! - 错误响应与日志严格脱敏，绝不泄漏 `target.secret`；
//! - `Origin` / `Referer` / 非回环 `Host` 一律 403，不受局域网共享开关豁免。

use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Instant;

use axum::body::{Body, BodyDataStream, Bytes};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use futures_util::{Stream, StreamExt};
use serde_json::Value;

use super::codec::{
    build_upstream_headers, copy_upstream_headers_to_axum, decode_response, encode_request,
    error_for_caller, resolve_effective_model, supports_bridge, upstream_url, CallerProtocol,
};
use super::snapshot::{sha256_equal, DirectBridgeTarget};
use crate::gateway::activity::{emit_end, emit_start, next_request_id, EndGuard, RouteEnd, RouteMeta, RouteStart};
use crate::gateway::budget::UsageMeter;
use crate::gateway::context::capture::Capture;
use crate::gateway::mask::{needs_response_restore, prepare_outcome_parsed, remember, restore_response_with_record};
use crate::gateway::route::PoolEntry;
use crate::gateway::route_log::{queue_record, OwnedEntry};
use crate::gateway::subscription::{settle_api_usage_from_meter, ApiUsagePending};
use crate::gateway::wire::body::ParsedBody;
use crate::gateway::wire::{agent_from_headers, error_response, routed_session_identity};
use crate::proxy::ProxyDeps;

const UPSTREAM_ERROR_CAP: usize = 1 << 20;

/* ─────────────────────────── 安全边界：仅本机回环 ─────────────────────────── */

pub(crate) async fn direct_local_only(
    State(_deps): State<Arc<ProxyDeps>>,
    req: Request,
    next: Next,
) -> Response {
    let headers = req.headers();
    if headers.contains_key("origin") || headers.contains_key("referer") {
        return error_response(
            StatusCode::FORBIDDEN,
            "禁止浏览器跨站访问本地单连接桥接",
        );
    }
    if !headers
        .get("host")
        .and_then(|v| v.to_str().ok())
        .is_some_and(host_is_loopback)
    {
        return error_response(StatusCode::FORBIDDEN, "仅限本机回环 Host 访问");
    }
    if let Some(ConnectInfo(addr)) = req.extensions().get::<ConnectInfo<SocketAddr>>() {
        if !addr.ip().is_loopback() {
            return error_response(StatusCode::FORBIDDEN, "仅限本机回环来源访问");
        }
    }
    next.run(req).await
}

fn host_is_loopback(raw_host: &str) -> bool {
    let trimmed = raw_host.trim();
    if trimmed.is_empty() {
        return false;
    }
    let host_only = if trimmed.starts_with('[') {
        trimmed
            .split(']')
            .next()
            .map(|h| h.trim_start_matches('['))
            .unwrap_or("")
    } else if let Some((h, port)) = trimmed.rsplit_once(':') {
        if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) {
            h
        } else {
            trimmed
        }
    } else {
        trimmed
    };
    let lower = host_only.trim().to_ascii_lowercase();
    if lower == "localhost" {
        return true;
    }
    lower.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/* ─────────────────────────── 认证与目标校验 ─────────────────────────── */

fn extract_bridge_token(headers: &HeaderMap, query: Option<&str>) -> Option<String> {
    if let Some(val) = headers
        .get("x-api-key")
        .or_else(|| headers.get("x-goog-api-key"))
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(val.to_string());
    }
    if let Some(auth) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
        let trimmed = auth.trim();
        let bearer = trimmed
            .strip_prefix("Bearer ")
            .or_else(|| trimmed.strip_prefix("bearer "))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(tok) = bearer {
            return Some(tok.to_string());
        }
    }
    if let Some(q) = query {
        for pair in q.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                if k == "key" && !v.trim().is_empty() {
                    return Some(v.trim().to_string());
                }
            }
        }
    }
    None
}

pub(super) fn authenticate_and_check_health(
    deps: &Arc<ProxyDeps>,
    agent: &str,
    headers: &HeaderMap,
    query: Option<&str>,
    caller: CallerProtocol,
) -> Result<DirectBridgeTarget, Response> {
    let snap = deps.runtime_state.snapshot(&deps.db);
    let Some(target) = snap.direct_bridges.get(agent).cloned() else {
        return Err(error_for_caller(
            caller,
            StatusCode::UNAUTHORIZED,
            "该工具未启用单连接路由或桥接配置不存在",
        ));
    };
    let Some(token) = extract_bridge_token(headers, query) else {
        return Err(error_for_caller(
            caller,
            StatusCode::UNAUTHORIZED,
            "缺少本地桥接访问令牌",
        ));
    };
    if !sha256_equal(&target.bridge_token_sha256, &token) {
        return Err(error_for_caller(
            caller,
            StatusCode::UNAUTHORIZED,
            "本地桥接访问令牌无效",
        ));
    }

    if !target.connection_exists {
        return Err(error_for_caller(
            caller,
            StatusCode::SERVICE_UNAVAILABLE,
            "所选连接不存在或已被删除",
        ));
    }
    if target.paused {
        return Err(error_for_caller(
            caller,
            StatusCode::SERVICE_UNAVAILABLE,
            "所选连接已暂停，恢复连接后可继续使用",
        ));
    }
    if matches!(target.status.as_str(), "invalid" | "expired" | "disabled") {
        return Err(error_for_caller(
            caller,
            StatusCode::SERVICE_UNAVAILABLE,
            "所选连接当前不可用，请检查连接状态",
        ));
    }
    if target.secret.trim().is_empty() || target.upstream_base_url.trim().is_empty() {
        return Err(error_for_caller(
            caller,
            StatusCode::SERVICE_UNAVAILABLE,
            "所选连接缺少上游地址或 API Key",
        ));
    }
    Ok(target)
}

pub(crate) fn redact_secret(text: &str, secret: &str) -> String {
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        text.to_string()
    } else {
        text.replace(trimmed, "****")
    }
}

fn redact_upstream_error(status: StatusCode, raw: &str, secret: &str, caller: CallerProtocol) -> Response {
    let sanitized = redact_secret(raw, secret);
    let trimmed = sanitized.trim();
    if trimmed.is_empty() {
        return error_for_caller(
            caller,
            status,
            &format!("上游返回 HTTP {}", status.as_u16()),
        );
    }
    if serde_json::from_str::<Value>(trimmed).is_ok() {
        return (
            status,
            [(axum::http::header::CONTENT_TYPE, "application/json")],
            trimmed.to_string(),
        )
            .into_response();
    }
    error_for_caller(caller, status, trimmed)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/* ─────────────────────────── 主请求处理入口 ─────────────────────────── */

struct PreparedBridgeCall {
    target: DirectBridgeTarget,
    caller: CallerProtocol,
    conversion: super::codec::BridgeConversion,
    requested_model: String,
    effective_model: String,
    parsed_plain: ParsedBody,
    outbound_body: Bytes,
    custom_tools: Vec<String>,
    target_url: String,
    skip_mask: bool,
    rec_id: Option<u64>,
    meta: RouteMeta,
    request_id: u64,
    started: Instant,
}

pub(crate) async fn handle_post(
    State(deps): State<Arc<ProxyDeps>>,
    caller: CallerProtocol,
    agent: String,
    gemini_call: Option<String>,
    inbound_path_and_query: String,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let query = inbound_path_and_query.split_once('?').map(|(_, q)| q);
    let target = match authenticate_and_check_health(&deps, &agent, &headers, query, caller) {
        Ok(t) => t,
        Err(resp) => return resp,
    };
    let (gemini_model_from_path, gemini_stream) = if caller == CallerProtocol::Gemini {
        let raw_call = gemini_call.as_deref().unwrap_or_default();
        let Some((model_part, action)) = raw_call.rsplit_once(':') else {
            return error_for_caller(caller, StatusCode::BAD_REQUEST, "Gemini 请求路径缺少动作后缀");
        };
        match action {
            "countTokens" => {
                return crate::gateway::adapter::gemini::count_tokens_response(&body);
            }
            "generateContent" => (Some(model_part.to_string()), false),
            "streamGenerateContent" => (Some(model_part.to_string()), true),
            other => {
                return error_for_caller(
                    caller,
                    StatusCode::BAD_REQUEST,
                    &format!("不支持的 Gemini 接口动作：{other}"),
                );
            }
        }
    } else {
        (None, false)
    };

    let prep = match prepare_bridge_call(
        &deps,
        target,
        caller,
        gemini_model_from_path,
        gemini_stream,
        &inbound_path_and_query,
        &headers,
        body,
    ) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    send_and_decode_bridge(deps, headers, prep).await
}

#[allow(clippy::too_many_arguments)]
fn prepare_bridge_call(
    deps: &Arc<ProxyDeps>,
    target: DirectBridgeTarget,
    caller: CallerProtocol,
    gemini_model_from_path: Option<String>,
    gemini_stream: bool,
    inbound_path_and_query: &str,
    headers: &HeaderMap,
    body: Bytes,
) -> Result<PreparedBridgeCall, Response> {
    let json_val: Value = match serde_json::from_slice::<Value>(&body) {
        Ok(v) if v.is_object() => v,
        _ => {
            return Err(error_for_caller(
                caller,
                StatusCode::BAD_REQUEST,
                "请求体必须是有效的 JSON 对象",
            ));
        }
    };
    let conversion = supports_bridge(caller, &target.upstream_protocol)
        .map_err(|reason| error_for_caller(caller, StatusCode::BAD_REQUEST, &reason))?;

    let requested_model = gemini_model_from_path.unwrap_or_else(|| {
        json_val
            .get("model")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string()
    });
    let effective_model = resolve_effective_model(&requested_model, &target);
    let parsed_plain = ParsedBody::from_value(body, json_val);

    let started = Instant::now();
    let request_id = next_request_id();
    let request_uid = deps.request_uids.take(&deps.db);
    let identity = agent_from_headers(headers);
    let identified_agent = Some(target.agent.clone());
    let session = routed_session_identity(
        identified_agent.as_deref().or(identity.agent.as_deref()),
        headers,
        parsed_plain.as_bytes(),
    );

    let mut meta = RouteMeta {
        request_uid,
        agent: identified_agent,
        identified_by: identity.identified_by.or(Some("token")),
        unidentified_ua: identity.unidentified_ua,
        requested_model: requested_model.clone(),
        connection_id: Some(target.connection_id.clone()),
        session,
        client_key: None,
        decision: Some("direct_bridge".to_string()),
        masked_count: 0,
        warned_count: 0,
        mask_record_id: None,
    };

    if target.blocking_budget {
        let conn_id = target.connection_id.clone();
        let now = now_ms();
        let exceeded = deps
            .runtime_state
            .read_with(&deps.db, |conn| {
                crate::pricing::budget::check_gateway_connection_budget(conn, &conn_id, now)
            })
            .flatten();
        if let Some(reason) = exceeded {
            emit_and_log_end(
                deps,
                request_id,
                &meta,
                &target.connection_slug,
                Some(&effective_model),
                StatusCode::TOO_MANY_REQUESTS.as_u16(),
                "rejected",
                started,
            );
            return Err(error_for_caller(caller, StatusCode::TOO_MANY_REQUESTS, &reason));
        }
    }

    let skip_mask = target.skips_redaction();
    let (body_for_codec, rec_id) = match apply_bridge_mask(
        deps,
        &target,
        caller,
        &parsed_plain,
        &effective_model,
        &mut meta,
        request_id,
        started,
        skip_mask,
    ) {
        Ok(res) => res,
        Err(refused) => return Err(refused),
    };

    let (outbound_body, custom_tools) =
        match encode_request(caller, conversion, &body_for_codec, &effective_model, gemini_stream) {
            Ok(res) => res,
            Err(bad) => {
                emit_and_log_end(
                    deps,
                    request_id,
                    &meta,
                    &target.connection_slug,
                    Some(&effective_model),
                    bad.status().as_u16(),
                    "failed",
                    started,
                );
                return Err(bad);
            }
        };

    let target_url = match upstream_url(
        &target,
        conversion,
        inbound_path_and_query,
        &effective_model,
        gemini_stream,
    ) {
        Ok(u) => u,
        Err(reason) => {
            emit_and_log_end(
                deps,
                request_id,
                &meta,
                &target.connection_slug,
                Some(&effective_model),
                StatusCode::BAD_GATEWAY.as_u16(),
                "failed",
                started,
            );
            let safe = redact_secret(&reason, &target.secret);
            return Err(error_for_caller(caller, StatusCode::BAD_GATEWAY, &safe));
        }
    };

    Ok(PreparedBridgeCall {
        target,
        caller,
        conversion,
        requested_model,
        effective_model,
        parsed_plain,
        outbound_body,
        custom_tools,
        target_url,
        skip_mask,
        rec_id,
        meta,
        request_id,
        started,
    })
}

#[allow(clippy::too_many_arguments)]
fn apply_bridge_mask(
    deps: &Arc<ProxyDeps>,
    target: &DirectBridgeTarget,
    caller: CallerProtocol,
    parsed_plain: &ParsedBody,
    effective_model: &str,
    meta: &mut RouteMeta,
    request_id: u64,
    started: Instant,
    skip_mask: bool,
) -> Result<(ParsedBody, Option<u64>), Response> {
    if skip_mask {
        return Ok((parsed_plain.clone(), None));
    }
    let outcome = match prepare_outcome_parsed(
        parsed_plain.clone(),
        caller.as_str(),
        meta.agent.as_deref(),
        Some(effective_model),
    ) {
        Ok(out) => out,
        Err(refused) => {
            emit_and_log_end(
                deps,
                request_id,
                meta,
                &target.connection_slug,
                Some(effective_model),
                refused.status().as_u16(),
                "rejected",
                started,
            );
            return Err(refused);
        }
    };
    let rec = remember(
        caller.as_str(),
        meta.agent.clone(),
        Some(target.connection_slug.clone()),
        Some(effective_model.to_string()),
        &outcome.report,
    );
    meta.masked_count = outcome.report.masked as u32;
    meta.warned_count = outcome.report.warned as u32;
    meta.mask_record_id = rec;
    Ok((outcome.masked, rec))
}

async fn send_and_decode_bridge(
    deps: Arc<ProxyDeps>,
    headers: HeaderMap,
    prep: PreparedBridgeCall,
) -> Response {
    let PreparedBridgeCall {
        target,
        caller,
        conversion,
        requested_model,
        effective_model,
        parsed_plain,
        outbound_body,
        custom_tools,
        target_url,
        skip_mask,
        rec_id,
        meta,
        request_id,
        started,
    } = prep;

    let capture = meta.session.as_ref().map(|s| {
        let cap = Capture::start_parsed(
            deps.db.clone(),
            caller.context_protocol(),
            parsed_plain,
            &s.platform,
            &s.session_id,
            request_id,
            meta.request_uid,
        );
        cap.set_route(&target.connection_id, &target.platform, &effective_model);
        cap
    });

    emit_start(
        &deps.on_activity,
        &RouteStart {
            request_id,
            ts: chrono::Local::now().timestamp_millis(),
            agent: meta.agent.as_deref(),
            identified_by: meta.identified_by,
            unidentified_ua: meta.unidentified_ua.as_deref(),
            client_key: None,
            requested_model: &meta.requested_model,
            source: &target.connection_slug,
            connection_id: meta.connection_id.as_deref(),
            session_platform: meta.session_platform(),
            session_id: meta.session_id(),
        },
    );

    let cancel_db = deps.db.clone();
    let cancel_meta = meta.clone();
    let cancel_source = target.connection_slug.clone();
    let guard = EndGuard::new(
        deps.on_activity.clone(),
        request_id,
        &meta,
        &target.connection_slug,
        started,
    )
    .on_drop(move |duration_ms| {
        queue_record(
            &cancel_db,
            chrono::Local::now().timestamp_millis(),
            build_owned_entry(
                &cancel_meta,
                request_id,
                Some(&cancel_source),
                None,
                None,
                "cancelled",
                duration_ms,
            ),
        );
    });

    let upstream_headers = build_upstream_headers(&headers, &target);
    let upstream_resp = match deps
        .client
        .post(&target_url)
        .headers(upstream_headers)
        .body(outbound_body)
        .send()
        .await
    {
        Ok(resp) => resp,
        Err(err) => {
            guard.finish();
            if let Some(cap) = capture {
                cap.finish_from_meter(&UsageMeter::default(), false);
            }
            emit_and_log_end(
                &deps,
                request_id,
                &meta,
                &target.connection_slug,
                Some(&effective_model),
                StatusCode::BAD_GATEWAY.as_u16(),
                "failed",
                started,
            );
            let msg = redact_secret(&format!("上游连接失败：{}", err.without_url()), &target.secret);
            return error_for_caller(caller, StatusCode::BAD_GATEWAY, &msg);
        }
    };

    guard.finish();
    let status = upstream_resp.status();
    let resp_headers = upstream_resp.headers().clone();
    crate::gateway::ratelimit::observe(&target.connection_id, &resp_headers, now_ms());
    if status == StatusCode::TOO_MANY_REQUESTS {
        (deps.on_quota_stale)(&target.connection_id);
    }

    if !status.is_success() {
        let retry_after = resp_headers.get(axum::http::header::RETRY_AFTER).cloned();
        let bytes = upstream_resp.bytes().await.unwrap_or_default();
        let truncated = if bytes.len() > UPSTREAM_ERROR_CAP {
            &bytes[..UPSTREAM_ERROR_CAP]
        } else {
            &bytes[..]
        };
        let raw_text = String::from_utf8_lossy(truncated);
        if let Some(cap) = capture {
            cap.finish_from_meter(&UsageMeter::default(), false);
        }
        emit_and_log_end(
            &deps,
            request_id,
            &meta,
            &target.connection_slug,
            Some(&effective_model),
            status.as_u16(),
            "failed",
            started,
        );
        let mut err_resp = redact_upstream_error(status, &raw_text, &target.secret, caller);
        if let Some(ra) = retry_after {
            err_resp
                .headers_mut()
                .insert(axum::http::header::RETRY_AFTER, ra);
        }
        return err_resp;
    }

    let prep_tail = DecodeTail {
        target,
        caller,
        conversion,
        requested_model,
        effective_model,
        custom_tools,
        skip_mask,
        rec_id,
        meta,
        request_id,
        started,
    };
    decode_and_meter_response(deps, prep_tail, upstream_resp, capture).await
}

struct DecodeTail {
    target: DirectBridgeTarget,
    caller: CallerProtocol,
    conversion: super::codec::BridgeConversion,
    requested_model: String,
    effective_model: String,
    custom_tools: Vec<String>,
    skip_mask: bool,
    rec_id: Option<u64>,
    meta: RouteMeta,
    request_id: u64,
    started: Instant,
}

async fn decode_and_meter_response(
    deps: Arc<ProxyDeps>,
    tail: DecodeTail,
    upstream_resp: reqwest::Response,
    capture: Option<Capture>,
) -> Response {
    let DecodeTail {
        target,
        caller,
        conversion,
        requested_model,
        effective_model,
        custom_tools,
        skip_mask,
        rec_id,
        meta,
        request_id,
        started,
    } = tail;
    let status = upstream_resp.status();
    let resp_headers = upstream_resp.headers().clone();
    let axum_headers = copy_upstream_headers_to_axum(&resp_headers);
    let mut builder = Response::builder().status(status);
    if let Some(h) = builder.headers_mut() {
        *h = axum_headers;
        h.insert(
            "x-jolu-gateway",
            axum::http::HeaderValue::from_str(&target.connection_slug)
                .unwrap_or_else(|_| axum::http::HeaderValue::from_static("jolu")),
        );
    }
    let upstream_axum = builder
        .body(Body::from_stream(upstream_resp.bytes_stream()))
        .unwrap_or_else(|e| {
            error_for_caller(
                caller,
                StatusCode::BAD_GATEWAY,
                &redact_secret(&format!("响应构造失败：{e}"), &target.secret),
            )
        });

    let decoded = decode_response(
        conversion,
        upstream_axum,
        &requested_model,
        &effective_model,
        custom_tools,
    )
    .await;

    let restored = if !skip_mask && needs_response_restore() {
        restore_response_with_record(decoded, rec_id).await
    } else {
        decoded
    };

    let final_status = restored.status().as_u16();
    let final_ok = restored.status().is_success();
    let result_label = if final_ok { "ok" } else { "failed" };
    emit_and_log_end(
        &deps,
        request_id,
        &meta,
        &target.connection_slug,
        Some(&effective_model),
        final_status,
        result_label,
        started,
    );

    let wire_proto = match caller {
        CallerProtocol::Anthropic => Some(crate::gateway::wire::CallerProtocol::Anthropic),
        CallerProtocol::Chat => Some(crate::gateway::wire::CallerProtocol::Chat),
        CallerProtocol::Responses => Some(crate::gateway::wire::CallerProtocol::Responses),
        CallerProtocol::Gemini => None,
    };
    let entry: PoolEntry = target.as_pool_entry();
    let api_usage = (entry.kind == "api" && final_ok).then(|| ApiUsagePending {
        deps: deps.clone(),
        entry,
        protocol: wire_proto,
        requested_model,
        upstream_model: Some(effective_model),
        effort: None,
        started,
    });

    wrap_metered_response(restored, api_usage, capture, started, final_ok)
}

/* ─────────────────────────── 可观测性与单层计量流 ─────────────────────────── */

#[allow(clippy::too_many_arguments)]
fn emit_and_log_end(
    deps: &Arc<ProxyDeps>,
    request_id: u64,
    meta: &RouteMeta,
    source: &str,
    upstream_model: Option<&str>,
    status: u16,
    result: &str,
    started: Instant,
) {
    let duration_ms = started.elapsed().as_millis() as i64;
    let ts = chrono::Local::now().timestamp_millis();
    emit_end(
        &deps.on_activity,
        &RouteEnd {
            request_id,
            ts,
            agent: meta.agent.as_deref(),
            identified_by: meta.identified_by,
            unidentified_ua: meta.unidentified_ua.as_deref(),
            client_key: None,
            requested_model: &meta.requested_model,
            source: Some(source),
            upstream_model,
            status_code: Some(status),
            result,
            duration_ms,
            connection_id: meta.connection_id.as_deref(),
            session_platform: meta.session_platform(),
            session_id: meta.session_id(),
        },
    );
    queue_record(
        &deps.db,
        ts,
        build_owned_entry(
            meta,
            request_id,
            Some(source),
            upstream_model,
            Some(status),
            result,
            duration_ms,
        ),
    );
}

fn build_owned_entry(
    meta: &RouteMeta,
    request_id: u64,
    source: Option<&str>,
    upstream: Option<&str>,
    status: Option<u16>,
    result: &str,
    duration_ms: i64,
) -> OwnedEntry {
    OwnedEntry {
        agent: meta.agent.clone(),
        requested_model: meta.requested_model.clone(),
        source: source.map(str::to_string),
        upstream_model: upstream.map(str::to_string),
        status_code: status.map(i64::from),
        result: result.to_string(),
        duration_ms: Some(duration_ms),
        connection_id: meta.connection_id.clone(),
        session_platform: meta.session_platform().map(str::to_string),
        session_id: meta.session_id().map(str::to_string),
        client_key: None,
        request_id: Some(request_id as i64),
        request_uid: meta.request_uid,
        resolved_from: Some("direct_bridge"),
        profile: None,
        decision: meta.decision.clone(),
        masked_count: i64::from(meta.masked_count),
        warned_count: i64::from(meta.warned_count),
        mask_record_id: meta.mask_record_id.map(|id| id as i64),
    }
}

fn wrap_metered_response(
    response: Response,
    api_usage: Option<ApiUsagePending>,
    capture: Option<Capture>,
    started: Instant,
    success: bool,
) -> Response {
    if api_usage.is_none() && capture.is_none() {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    parts.headers.remove(axum::http::header::CONTENT_LENGTH);
    let stream = DirectMeterStream {
        inner: body.into_data_stream(),
        meter: UsageMeter::default(),
        api_usage,
        capture,
        started,
        first_byte_ms: None,
        head: Vec::new(),
        success,
        settled: false,
    };
    Response::from_parts(parts, Body::from_stream(stream))
}

struct DirectMeterStream {
    inner: BodyDataStream,
    meter: UsageMeter,
    api_usage: Option<ApiUsagePending>,
    capture: Option<Capture>,
    started: Instant,
    first_byte_ms: Option<i64>,
    head: Vec<u8>,
    success: bool,
    settled: bool,
}

impl DirectMeterStream {
    fn settle(&mut self) {
        if self.settled {
            return;
        }
        self.settled = true;
        self.meter.finish();
        if let Some(au) = self.api_usage.take() {
            settle_api_usage_from_meter(au, &mut self.meter, self.first_byte_ms, &self.head);
        }
        if let Some(cap) = self.capture.take() {
            cap.finish_from_meter(&self.meter, self.success);
        }
    }
}

impl Stream for DirectMeterStream {
    type Item = Result<Bytes, axum::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = &mut *self;
        let polled = this.inner.poll_next_unpin(cx);
        match &polled {
            Poll::Ready(Some(Ok(bytes))) => {
                this.meter.feed(bytes);
                if !bytes.is_empty() && this.first_byte_ms.is_none() {
                    this.first_byte_ms = Some(this.started.elapsed().as_millis() as i64);
                }
                if this.head.len() < crate::proxy::HEAD_CAP {
                    let room = crate::proxy::HEAD_CAP - this.head.len();
                    this.head.extend_from_slice(&bytes[..bytes.len().min(room)]);
                }
            }
            Poll::Ready(None) | Poll::Ready(Some(Err(_))) => {
                this.settle();
            }
            Poll::Pending => {}
        }
        polled
    }
}

impl Drop for DirectMeterStream {
    fn drop(&mut self) {
        self.settle();
    }
}
