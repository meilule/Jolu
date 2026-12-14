//! 候选失败转移、替身联网工具循环与单次尝试分发。

use std::sync::Arc;

use axum::body::Bytes;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use serde_json::Value;

use super::body::ParsedBody;
use super::codec::{self, Conversion};
use super::egress::{
    begin_route, linked, pending_caller_timing, pending_watch, record_route, PendingCallerTiming, PendingWatch,
};
use super::ingress::PreparedRequest;
use super::select::CandidatePlan;
use super::{error_response, note_outcome, now_ms, CallerProtocol};
use crate::gateway::activity::RouteMeta;
use crate::gateway::adapter::registry::{self, with_thinking_repair};
use crate::gateway::route;
use crate::proxy::ProxyDeps;

pub(super) struct DispatchOutcome {
    pub response: Response,
    pub watch: Option<PendingWatch>,
    pub api_usage: Option<crate::gateway::subscription::ApiUsagePending>,
    pub caller_timing: Option<PendingCallerTiming>,
}

impl DispatchOutcome {
    fn plain(response: Response) -> Self {
        Self { response, watch: None, api_usage: None, caller_timing: None }
    }
}

/// 一轮回复最多读这么多（非流式的完整消息，含长文本与工具调用）。
const ROUND_BODY_LIMIT: usize = 32 * 1024 * 1024;

/// 可转移的上游错误：账号级失败（401/402/403）、限流（429/408）与服务端错误（5xx）。
fn is_retryable_status(status: StatusCode) -> bool {
    status.is_server_error() || matches!(status.as_u16(), 401 | 402 | 403 | 408 | 429)
}

fn bind_session_affinity(deps: &Arc<ProxyDeps>, session: &str, entry: &route::PoolEntry) {
    if let Some(affinity) = deps.affinity.as_ref() {
        if let Ok(mut guard) = affinity.lock() {
            guard.bind(session, &entry.connection_id, now_ms());
        }
    }
}

fn current_session_affinity(deps: &Arc<ProxyDeps>, session: &str) -> Option<String> {
    deps.affinity
        .as_ref()?
        .lock()
        .ok()?
        .get(session)
        .map(str::to_string)
}

fn restore_session_affinity(deps: &Arc<ProxyDeps>, session: &str, connection_id: &str) {
    if let Some(affinity) = deps.affinity.as_ref() {
        if let Ok(mut guard) = affinity.lock() {
            guard.bind(session, connection_id, now_ms());
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn forward_api_parsed(
    deps: &Arc<ProxyDeps>,
    entry: &route::PoolEntry,
    protocol: CallerProtocol,
    upstream_model: &str,
    parsed: &ParsedBody,
    path_and_query: &str,
    headers: &HeaderMap,
    session: &str,
    request_id: u64,
    meta: &RouteMeta,
    started: std::time::Instant,
    requested_model: &str,
    request_effort: Option<&str>,
) -> DispatchOutcome {
    let conversion = match codec::decide_api_conversion(protocol, entry) {
        Ok(conv) => conv,
        Err(err_resp) => return DispatchOutcome::plain(err_resp),
    };
    let target_proto = codec::target_upstream_protocol(protocol, conversion, entry);
    let effective_base = entry.protocol_url(target_proto);
    let (wire_parsed, path) = match codec::encode_api_request_parsed(conversion, protocol, parsed, path_and_query) {
        Ok(pair) => pair,
        Err(err_resp) => return DispatchOutcome::plain(err_resp),
    };
    let guard = begin_route(deps, request_id, meta, entry, started);
    let upstream_for_log = upstream_model.to_string();
    let path_ref = path.as_str();
    let orig_ptr = wire_parsed.as_bytes().as_ptr() as usize;
    let orig_len = wire_parsed.len();
    let response = with_thinking_repair(
        &entry.connection_id,
        effective_base.as_deref(),
        upstream_model,
        wire_parsed.bytes(),
        |b| {
            let send_parsed = if (b.as_ptr() as usize) == orig_ptr && b.len() == orig_len {
                wire_parsed.clone()
            } else {
                ParsedBody::from_bytes(b)
            };
            crate::gateway::adapter::direct::forward_parsed_for_protocol(
                deps.clone(),
                entry,
                upstream_model.to_string(),
                axum::http::Method::POST,
                path_ref,
                headers,
                target_proto,
                send_parsed,
            )
        },
    )
    .await;
    let is_reverse_anthropic = matches!(conversion, Conversion::ChatToAnthropic | Conversion::ResponsesToAnthropic);
    let response = if is_reverse_anthropic {
        crate::gateway::subscription::record_api_usage_on_end(
            deps.clone(),
            entry.clone(),
            CallerProtocol::Anthropic,
            requested_model.to_string(),
            Some(upstream_for_log.clone()),
            request_effort.map(str::to_string),
            started,
            response,
        )
    } else {
        response
    };
    let response = codec::decode_api_response_parsed(conversion, protocol, response, requested_model, parsed).await;
    let caller_timing = (conversion != Conversion::None).then(|| {
        pending_caller_timing(
            deps.clone(),
            entry,
            &upstream_for_log,
            protocol,
            started,
            response.status().as_u16(),
        )
    });
    let api_usage = (!is_reverse_anthropic && response.status().is_success()).then(|| {
        crate::gateway::subscription::ApiUsagePending {
            deps: deps.clone(),
            entry: entry.clone(),
            protocol: Some(protocol),
            requested_model: requested_model.to_string(),
            upstream_model: Some(upstream_for_log.clone()),
            effort: request_effort.map(str::to_string),
            started,
        }
    });
    guard.finish();
    let result = if response.status().is_success() { "ok" } else { "failed" };
    let row_id = record_route(
        deps,
        request_id,
        meta,
        Some(&entry.slug),
        Some(&upstream_for_log),
        Some(response.status().as_u16()),
        result,
        started,
    );
    note_outcome(deps, !response.status().is_success(), &format!("连接「{}」返回 {}", entry.slug, response.status()));
    if response.status().is_success() {
        bind_session_affinity(deps, session, entry);
    }
    let watch = pending_watch(deps, &response, row_id, request_id, meta, &entry.slug, started);
    DispatchOutcome { response, watch: Some(watch), api_usage, caller_timing }
}

#[allow(clippy::too_many_arguments)]
async fn forward_subscription_attempt_parsed(
    deps: &Arc<ProxyDeps>,
    entry: &route::PoolEntry,
    protocol: CallerProtocol,
    upstream_model: &str,
    parsed: &ParsedBody,
    session: &str,
    request_id: u64,
    meta: &RouteMeta,
    started: std::time::Instant,
    requested_model: &str,
    request_effort: Option<&str>,
) -> DispatchOutcome {
    let response = match registry::check_protocol_support(&entry.platform, protocol) {
        Err(unsupported) => unsupported,
        Ok(()) => {
            let guard = begin_route(deps, request_id, meta, entry, started);
            let resp = registry::forward_subscription(
                deps,
                entry,
                protocol,
                upstream_model,
                requested_model,
                parsed.bytes(),
                session,
                request_effort,
                started,
            )
            .await;
            guard.finish();
            resp
        }
    };
    let result = if response.status().is_success() { "ok" } else { "failed" };
    let upstream_for_log = (!upstream_model.is_empty()).then_some(upstream_model);
    let row_id = record_route(
        deps,
        request_id,
        meta,
        Some(&entry.slug),
        upstream_for_log,
        Some(response.status().as_u16()),
        result,
        started,
    );
    if response.status().is_success() {
        bind_session_affinity(deps, session, entry);
    }
    let watch = pending_watch(deps, &response, row_id, request_id, meta, &entry.slug, started);
    DispatchOutcome { response, watch: Some(watch), api_usage: None, caller_timing: None }
}

#[allow(clippy::too_many_arguments)]
async fn forward_one_parsed(
    deps: &Arc<ProxyDeps>,
    entry: &route::PoolEntry,
    protocol: CallerProtocol,
    upstream_model: &str,
    parsed: &ParsedBody,
    path_and_query: &str,
    headers: &HeaderMap,
    session: &str,
    request_id: u64,
    mut meta: RouteMeta,
    started: std::time::Instant,
    requested_model: &str,
    request_effort: Option<&str>,
) -> DispatchOutcome {
    if let Some(note) = codec::dropped_tools_note_parsed(protocol, entry, parsed) {
        meta.decision = Some(match meta.decision.take() {
            Some(decision) => format!("{decision} · {note}"),
            None => note,
        });
    }
    if entry.kind == "api" {
        forward_api_parsed(
            deps,
            entry,
            protocol,
            upstream_model,
            parsed,
            path_and_query,
            headers,
            session,
            request_id,
            &meta,
            started,
            requested_model,
            request_effort,
        )
        .await
    } else {
        forward_subscription_attempt_parsed(
            deps,
            entry,
            protocol,
            upstream_model,
            parsed,
            session,
            request_id,
            &meta,
            started,
            requested_model,
            request_effort,
        )
        .await
    }
}

pub(super) async fn execute_with_failover_fused(
    deps: &Arc<ProxyDeps>,
    prepared: &PreparedRequest,
    plan: CandidatePlan,
    path_and_query: &str,
) -> DispatchOutcome {
    let prior_bound = current_session_affinity(deps, &prepared.session);
    let mut keep_transient_bound: Option<String> = None;
    let total = plan.candidates.len();
    for (index, (entry, upstream_model)) in plan.candidates.into_iter().enumerate() {
        let last = index + 1 == total;
        let (upstream_model, member_effort) = crate::gateway::member_effort::split(&upstream_model);
        let upstream_model = crate::gateway::model_name::align_for_entry_cached(&prepared.snap, &entry, &upstream_model);
        if let Ok(mut cell) = prepared.routed.lock() {
            let priced_model = if upstream_model.is_empty() {
                route::split_model_id(&prepared.model)
                    .map(|(_, m)| m.to_string())
                    .unwrap_or_else(|| prepared.model.clone())
            } else {
                upstream_model.clone()
            };
            if let Some(capture) = prepared.capture.as_ref() {
                capture.set_route(&entry.connection_id, &entry.platform, &priced_model);
            }
            *cell = Some(crate::gateway::budget::RoutedTarget {
                connection_id: entry.connection_id.clone(),
                platform: entry.platform.clone(),
                model: priced_model,
            });
        }
        if !route::source_is_current(deps, &entry) {
            if last {
                record_route(deps, prepared.request_id, &plan.meta, None, None, Some(503), "rejected", prepared.started);
                return DispatchOutcome::plain(error_response(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "来源已关闭或配置已变化，请刷新后重试",
                ));
            }
            eprintln!("[路由] 成员「{}」配置已变化，跳过换下一个候选", entry.slug);
            continue;
        }
        if let Some(reason) = blocking_budget_reason(deps, prepared, &entry.connection_id) {
            if last {
                record_route(
                    deps,
                    prepared.request_id,
                    &plan.meta,
                    Some(&entry.slug),
                    None,
                    Some(429),
                    "rejected",
                    prepared.started,
                );
                return DispatchOutcome::plain(error_response(StatusCode::TOO_MANY_REQUESTS, &reason));
            }
            eprintln!("[路由] 成员「{}」{reason}，尝试下一个候选", entry.slug);
            continue;
        }
        let target_model = if upstream_model.is_empty() {
            prepared.model.as_str()
        } else {
            upstream_model.as_str()
        };
        let outcome = dispatch_candidate_attempt(
            deps,
            prepared,
            &plan.meta,
            &entry,
            &upstream_model,
            member_effort.as_deref(),
            target_model,
            path_and_query,
        )
        .await;
        if !is_retryable_status(outcome.response.status()) || last {
            if let Some(rec_id) = plan.meta.mask_record_id {
                crate::gateway::mask::settle_route(rec_id, Some(&entry.slug), Some(target_model));
            }
            if outcome.response.status().is_success() {
                if let Some(orig) = keep_transient_bound.as_deref() {
                    restore_session_affinity(deps, &prepared.session, orig);
                }
            }
            return outcome;
        }
        record_candidate_retry_failure(
            deps,
            prepared,
            &entry,
            &upstream_model,
            member_effort.as_deref(),
            outcome.response.status(),
            prior_bound.as_deref(),
            &mut keep_transient_bound,
        );
    }
    DispatchOutcome::plain(error_response(StatusCode::SERVICE_UNAVAILABLE, "没有可用的候选成员"))
}

fn blocking_budget_reason(
    deps: &Arc<ProxyDeps>,
    prepared: &PreparedRequest,
    connection_id: &str,
) -> Option<String> {
    if !prepared.snap.blocking_budget_conns.contains(connection_id) {
        return None;
    }
    deps.runtime_state
        .read_with(&deps.db, |conn| {
            crate::pricing::budget::check_gateway_connection_budget(
                conn,
                connection_id,
                chrono::Utc::now().timestamp_millis(),
            )
        })
        .flatten()
}

/// 一次候选转发的全部上下文（自有所有权），供 Responses 代搜在后台任务里续发后续轮次。
struct RoundCtx {
    deps: Arc<ProxyDeps>,
    entry: route::PoolEntry,
    protocol: CallerProtocol,
    upstream_model: String,
    path_and_query: String,
    headers: HeaderMap,
    session: String,
    request_id: u64,
    meta: RouteMeta,
    started: std::time::Instant,
    model: String,
    effort: Option<String>,
}

impl RoundCtx {
    async fn forward(&self, parsed: ParsedBody) -> DispatchOutcome {
        forward_one_parsed(
            &self.deps,
            &self.entry,
            self.protocol,
            &self.upstream_model,
            &parsed,
            &self.path_and_query,
            &self.headers,
            &self.session,
            self.request_id,
            self.meta.clone(),
            self.started,
            &self.model,
            self.effort.as_deref(),
        )
        .await
    }
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_candidate_attempt(
    deps: &Arc<ProxyDeps>,
    prepared: &PreparedRequest,
    plan_meta: &RouteMeta,
    entry: &route::PoolEntry,
    upstream_model: &str,
    member_effort: Option<&str>,
    target_model: &str,
    path_and_query: &str,
) -> DispatchOutcome {
    let meta = linked(plan_meta, entry);
    let try_parsed = if upstream_model.is_empty() {
        prepared.parsed.clone()
    } else {
        prepared
            .parsed
            .with_rewritten_model(upstream_model)
            .unwrap_or_else(|_| prepared.parsed.clone())
    };
    let try_parsed = match (member_effort, prepared.inline_effort.as_deref()) {
        (Some(effort), _) => {
            ParsedBody::from_bytes(crate::gateway::member_effort::apply(prepared.protocol, try_parsed.bytes(), effort))
        }
        (None, Some(effort)) => {
            ParsedBody::from_bytes(crate::gateway::model_name::apply_inline_effort(prepared.protocol, try_parsed.bytes(), effort))
        }
        (None, None) => try_parsed,
    };
    let request_effort = member_effort
        .map(str::to_string)
        .or_else(|| prepared.inline_effort.clone())
        .or_else(|| crate::gateway::member_effort::extract_request_effort(try_parsed.as_bytes()));
    let anthropic_base = entry.protocol_url("anthropic");
    let native_tools = entry.platform == "claude"
        || crate::gateway::thinking_guard::serves_claude(anthropic_base.as_deref(), target_model);
    let anthropic_loop = prepared.protocol == CallerProtocol::Anthropic && !native_tools;
    // Codex 的 web_search 只有 OpenAI / ChatGPT / xAI 自己会执行；其余来源由网关代搜
    let responses_loop = prepared.protocol == CallerProtocol::Responses
        && !crate::gateway::responses_search::upstream_runs_web_search(entry);
    if responses_loop {
        // 流式时后续轮次在后台任务里发，所以每轮转发要自带全部上下文（拷贝一份，不借用本函数的参数）
        let ctx = Arc::new(RoundCtx {
            deps: deps.clone(),
            entry: entry.clone(),
            protocol: prepared.protocol,
            upstream_model: upstream_model.to_string(),
            path_and_query: path_and_query.to_string(),
            headers: prepared.headers.clone(),
            session: prepared.session.clone(),
            request_id: prepared.request_id,
            meta,
            started: prepared.started,
            model: prepared.model.clone(),
            effort: request_effort,
        });
        return super::search_stream::run(&try_parsed, crate::gateway::tool_loop::LOOP_BUDGET, prepared.capture.clone(), move |round: ParsedBody| -> super::search_stream::RoundFuture {
            let ctx = ctx.clone();
            Box::pin(async move { ctx.forward(round).await })
        })
        .await;
    }
    if anthropic_loop {
        let (headers_ref, session_ref, model_ref, meta_ref) = (
            &prepared.headers,
            &prepared.session,
            &prepared.model,
            &meta,
        );
        let (request_id, started, protocol, effort_ref) = (
            prepared.request_id,
            prepared.started,
            prepared.protocol,
            request_effort.as_deref(),
        );
        let round = |round_parsed: ParsedBody| {
            let meta = meta_ref.clone();
            async move {
                forward_one_parsed(
                    deps,
                    entry,
                    protocol,
                    upstream_model,
                    &round_parsed,
                    path_and_query,
                    headers_ref,
                    session_ref,
                    request_id,
                    meta,
                    started,
                    model_ref,
                    effort_ref,
                )
                .await
            }
        };
        with_tool_loop_within_parsed(&try_parsed, crate::gateway::tool_loop::LOOP_BUDGET, prepared.capture.clone(), round).await
    } else {
        forward_one_parsed(
            deps,
            entry,
            prepared.protocol,
            upstream_model,
            &try_parsed,
            path_and_query,
            &prepared.headers,
            &prepared.session,
            prepared.request_id,
            meta,
            prepared.started,
            &prepared.model,
            request_effort.as_deref(),
        )
        .await
    }
}

#[allow(clippy::too_many_arguments)]
fn record_candidate_retry_failure(
    deps: &Arc<ProxyDeps>,
    prepared: &PreparedRequest,
    entry: &route::PoolEntry,
    upstream_model: &str,
    member_effort: Option<&str>,
    status: StatusCode,
    prior_bound: Option<&str>,
    keep_transient_bound: &mut Option<String>,
) {
    if prior_bound == Some(entry.connection_id.as_str()) {
        if status.is_server_error() || status == StatusCode::REQUEST_TIMEOUT {
            *keep_transient_bound = prior_bound.map(str::to_string);
        } else {
            *keep_transient_bound = None;
        }
    }
    if status == StatusCode::TOO_MANY_REQUESTS {
        if let Some(cooldowns) = deps.cooldowns.as_ref() {
            if let Ok(mut guard) = cooldowns.lock() {
                let now = now_ms();
                if guard.remaining_ms(&entry.cred_key(), now) == 0 {
                    guard.cool(&entry.cred_key(), now + 30_000);
                }
            }
        }
    }
    if let Some(group_slug) = prepared.model.strip_prefix("group/") {
        let member_model = match member_effort {
            Some(effort) => format!("{upstream_model}:{effort}"),
            None => upstream_model.to_string(),
        };
        crate::gateway::routing_groups::rest_member(
            group_slug,
            &entry.slug,
            &member_model,
            chrono::Utc::now().timestamp_millis(),
        );
    }
    eprintln!("[路由] 成员「{}」返回 {}，转移下一个候选", entry.slug, status);
}

/// 替身工具循环：请求声明了联网服务端工具时，网关执行模型的调用并续问。
#[cfg(test)]
pub(super) async fn with_tool_loop<F, Fut>(body: &Bytes, send: F) -> Response
where
    F: Fn(Bytes) -> Fut,
    Fut: std::future::Future<Output = Response>,
{
    with_tool_loop_within(body, crate::gateway::tool_loop::LOOP_BUDGET, send).await
}

/// 同 [`with_tool_loop`]，整体时限可注入（测试用短时限）。
#[cfg(test)]
pub(super) async fn with_tool_loop_within<F, Fut>(
    body: &Bytes,
    budget: std::time::Duration,
    send: F,
) -> Response
where
    F: Fn(Bytes) -> Fut,
    Fut: std::future::Future<Output = Response>,
{
    let parsed = ParsedBody::from_bytes(body.clone());
    with_tool_loop_within_parsed(&parsed, budget, None, |p| {
        let fut = send(p.clone_bytes());
        async move { DispatchOutcome::plain(fut.await) }
    })
    .await
    .response
}

async fn with_tool_loop_within_parsed<F, Fut>(
    parsed: &ParsedBody,
    budget: std::time::Duration,
    capture: Option<crate::gateway::context::capture::Capture>,
    send: F,
) -> DispatchOutcome
where
    F: Fn(ParsedBody) -> Fut,
    Fut: std::future::Future<Output = DispatchOutcome>,
{
    use crate::gateway::tool_loop;
    if !parsed.has_tools() {
        return send(parsed.clone()).await;
    }
    let Some(shared_val) = parsed.dom() else {
        return send(parsed.clone()).await;
    };
    let managed = tool_loop::managed_tools(shared_val);
    if managed.is_empty() {
        return send(parsed.clone()).await;
    }
    let mut value = (**shared_val).clone();
    let streaming = tool_loop::rewrite_request(&mut value, &managed);
    let mut usage = tool_loop::Usage::default();
    let mut notes: Vec<String> = Vec::new();
    let loop_started = std::time::Instant::now();
    for round in 0..tool_loop::MAX_ROUNDS {
        let request = serde_json::to_vec(&value)
            .map(|v| ParsedBody::from_value(Bytes::from(v), value.clone()))
            .unwrap_or_else(|_| parsed.clone());
        let outcome = send(request).await;
        if !outcome.response.status().is_success() {
            return outcome;
        }
        // 每轮都是一次真实的上游调用：先套上它自己的出口结算（API 用量、路由流水结束状态、调用方计时）
        // 再读。以前直接读、把这些挂账丢掉，API 来源代搜的各轮用量都没记进统计。
        let response = super::egress::pre_restore_fused(outcome.response, outcome.watch, outcome.api_usage, outcome.caller_timing);
        let (parts, response_body) = response.into_parts();
        let Ok(bytes) = axum::body::to_bytes(response_body, ROUND_BODY_LIMIT).await else {
            return DispatchOutcome::plain(error_response(StatusCode::BAD_GATEWAY, "上游回复读取失败"));
        };
        let Ok(mut message) = serde_json::from_slice::<Value>(&bytes) else {
            return DispatchOutcome::plain(Response::from_parts(parts, axum::body::Body::from(bytes)));
        };
        tool_loop::add_usage(&mut usage, &message);
        if round == 0 {
            // 深测 E10：上下文按首轮实测输入校准，合并回复里的各轮之和只用于计费
            if let Some(capture) = capture.as_ref() {
                let field = |name: &str| message.pointer(&format!("/usage/{name}")).and_then(Value::as_i64);
                let input = field("input_tokens").map(|n| n + field("cache_read_input_tokens").unwrap_or(0) + field("cache_creation_input_tokens").unwrap_or(0));
                capture.pin_first_round_input(input, field("cache_read_input_tokens"));
            }
        }
        let (calls, foreign) = tool_loop::calls_in(&message, &managed);
        if calls.is_empty() {
            return DispatchOutcome::plain(deliver_message(
                tool_loop::finish(message, &notes, usage, &managed, None),
                streaming,
            ));
        }
        if foreign {
            tool_loop::strip_managed(&mut message, &managed);
            notes.push("模型同时调用了工具自己的功能，联网调用本轮未执行".into());
            return DispatchOutcome::plain(deliver_message(
                tool_loop::finish(message, &notes, usage, &managed, None),
                streaming,
            ));
        }
        if round + 1 == tool_loop::MAX_ROUNDS {
            return DispatchOutcome::plain(deliver_message(
                tool_loop::finish(message, &notes, usage, &managed, Some(tool_loop::rounds_exhausted_note())),
                streaming,
            ));
        }
        if loop_started.elapsed() >= budget {
            let stop = tool_loop::budget_exhausted_note(budget);
            return DispatchOutcome::plain(deliver_message(
                tool_loop::finish(message, &notes, usage, &managed, Some(stop)),
                streaming,
            ));
        }
        let mut results = Vec::new();
        for call in &calls {
            let (text, is_error, note) = tool_loop::execute(call).await;
            eprintln!("[替身工具] {note}");
            notes.push(note);
            results.push((call.id.clone(), text, is_error));
        }
        tool_loop::append_round(&mut value, &message, &results);
    }
    DispatchOutcome::plain(error_response(StatusCode::BAD_GATEWAY, "联网工具循环异常结束"))
}

/// 测试入口：Bytes 进、Response 出（同 [`with_tool_loop_within`]），走真实的 Responses 代搜驱动。
#[cfg(test)]
pub(super) async fn with_responses_search<F, Fut>(body: &Bytes, budget: std::time::Duration, send: F) -> Response
where
    F: Fn(Bytes) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = Response> + Send + 'static,
{
    let parsed = ParsedBody::from_bytes(body.clone());
    super::search_stream::run(&parsed, budget, None, move |p: ParsedBody| -> super::search_stream::RoundFuture {
        let fut = send(p.clone_bytes());
        Box::pin(async move { DispatchOutcome::plain(fut.await) })
    })
    .await
    .response
}

fn deliver_message(message: Value, streaming: bool) -> Response {
    let (content_type, body) = if streaming {
        ("text/event-stream", crate::gateway::tool_loop::message_to_sse(&message))
    } else {
        ("application/json", message.to_string())
    };
    Response::builder()
        .status(StatusCode::OK)
        .header("content-type", content_type)
        .body(axum::body::Body::from(body))
        .unwrap_or_else(|_| error_response(StatusCode::BAD_GATEWAY, "构造回复失败"))
}
