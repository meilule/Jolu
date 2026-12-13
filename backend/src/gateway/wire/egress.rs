//! 出口收尾：路由流水写入、流中断改判、转换后调用方计时回填、上下文与预算计量及并发槽释放。

use std::sync::Arc;

use axum::response::Response;

use super::ingress::PreparedRequest;
use super::CallerProtocol;
use crate::gateway::activity::RouteMeta;
use crate::gateway::route;
use crate::proxy::ProxyDeps;

/// 写一条路由流水并发结束事件。事件先于写库发出：数据库忙、这一条没写进库时界面仍能收到。
#[allow(clippy::too_many_arguments)]
pub(crate) fn record_route(
    deps: &Arc<ProxyDeps>,
    request_id: u64,
    meta: &RouteMeta,
    source: Option<&str>,
    upstream: Option<&str>,
    status: Option<u16>,
    result: &str,
    started: std::time::Instant,
) -> crate::gateway::route_log::RowSlot {
    use crate::gateway::activity::{emit_end, RouteEnd};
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
            client_key: meta.client_key.as_deref(),
            requested_model: &meta.requested_model,
            source,
            upstream_model: upstream,
            status_code: status,
            result,
            duration_ms,
            connection_id: meta.connection_id.as_deref(),
            session_platform: meta.session_platform(),
            session_id: meta.session_id(),
        },
    );
    crate::gateway::route_log::queue_record(
        &deps.db,
        ts,
        owned_entry(meta, request_id, source, upstream, status, result, duration_ms),
    )
}

/// 选路成功、交给上游之前：发开始事件；返回的 guard 保证请求中途被取消时也有结束事件。
pub(crate) fn begin_route(
    deps: &Arc<ProxyDeps>,
    request_id: u64,
    meta: &RouteMeta,
    entry: &route::PoolEntry,
    started: std::time::Instant,
) -> crate::gateway::activity::EndGuard {
    crate::gateway::activity::emit_start(
        &deps.on_activity,
        &crate::gateway::activity::RouteStart {
            request_id,
            ts: chrono::Local::now().timestamp_millis(),
            agent: meta.agent.as_deref(),
            identified_by: meta.identified_by,
            unidentified_ua: meta.unidentified_ua.as_deref(),
            client_key: meta.client_key.as_deref(),
            requested_model: &meta.requested_model,
            source: &entry.slug,
            connection_id: meta.connection_id.as_deref(),
            session_platform: meta.session_platform(),
            session_id: meta.session_id(),
        },
    );
    let (db, meta_for_row, source) = (deps.db.clone(), meta.clone(), entry.slug.clone());
    crate::gateway::activity::EndGuard::new(deps.on_activity.clone(), request_id, meta, &entry.slug, started).on_drop(
        move |duration_ms| {
            crate::gateway::route_log::queue_record(
                &db,
                chrono::Local::now().timestamp_millis(),
                owned_entry(&meta_for_row, request_id, Some(&source), None, None, "cancelled", duration_ms),
            );
        },
    )
}

fn owned_entry(
    meta: &RouteMeta,
    request_id: u64,
    source: Option<&str>,
    upstream: Option<&str>,
    status: Option<u16>,
    result: &str,
    duration_ms: i64,
) -> crate::gateway::route_log::OwnedEntry {
    crate::gateway::route_log::OwnedEntry {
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
        client_key: meta.client_key.clone(),
        request_id: Some(request_id as i64),
        request_uid: meta.request_uid,
        resolved_from: (!meta.requested_model.contains('/')).then_some("bare"),
        profile: crate::gateway::profiles::active(),
        decision: meta.decision.clone(),
        masked_count: i64::from(meta.masked_count),
        warned_count: i64::from(meta.warned_count),
        mask_record_id: meta.mask_record_id.map(|id| id as i64),
    }
}

/// 流结束时要提交的未完成流水改判上下文（供 [`FusedEgressStream`] 合并）。
pub(super) struct PendingWatch {
    pub db: Arc<std::sync::Mutex<rusqlite::Connection>>,
    pub row: crate::gateway::route_log::RowSlot,
    pub on_activity: crate::gateway::activity::Emit,
    pub request_id: u64,
    pub meta: RouteMeta,
    pub source: String,
    pub status: u16,
    pub started: std::time::Instant,
}

impl PendingWatch {
    fn settle(self, end: crate::gateway::route_log::StreamEnd) {
        let Self { db, row, on_activity, request_id, meta, source, status, started } = self;
        crate::gateway::route_log::queue_unfinished_mark(&db, row, end, move |actual_end| {
            crate::gateway::activity::emit_end(
                &on_activity,
                &crate::gateway::activity::RouteEnd {
                    request_id,
                    ts: chrono::Local::now().timestamp_millis(),
                    agent: meta.agent.as_deref(),
                    identified_by: meta.identified_by,
                    unidentified_ua: meta.unidentified_ua.as_deref(),
                    client_key: meta.client_key.as_deref(),
                    requested_model: &meta.requested_model,
                    source: Some(&source),
                    upstream_model: None,
                    status_code: Some(status),
                    result: actual_end.result(),
                    duration_ms: started.elapsed().as_millis() as i64,
                    connection_id: meta.connection_id.as_deref(),
                    session_platform: meta.session_platform(),
                    session_id: meta.session_id(),
                },
            );
        });
    }
}

pub(super) fn pending_watch(
    deps: &Arc<ProxyDeps>,
    response: &Response,
    row: crate::gateway::route_log::RowSlot,
    request_id: u64,
    meta: &RouteMeta,
    source: &str,
    started: std::time::Instant,
) -> PendingWatch {
    PendingWatch {
        db: deps.db.clone(),
        row,
        on_activity: deps.on_activity.clone(),
        request_id,
        meta: meta.clone(),
        source: source.to_string(),
        status: response.status().as_u16(),
        started,
    }
}

/// 协议转换后要结算的调用方视角耗时状态（未并入流即被丢弃时自动结算）。
pub(super) struct PendingCallerTiming {
    deps: Arc<ProxyDeps>,
    connection_id: String,
    platform: &'static str,
    upstream_model: String,
    started: std::time::Instant,
    status: i64,
    armed: bool,
}

impl PendingCallerTiming {
    fn settle_with(&mut self, head: &[u8], first_byte_ms: Option<i64>) {
        if !self.armed {
            return;
        }
        self.armed = false;
        crate::gateway::adapter::settle_gateway_timing_with_model(
            &self.deps,
            &self.connection_id,
            self.platform,
            Some(&self.upstream_model),
            head,
            first_byte_ms,
            self.started.elapsed().as_millis() as i64,
            self.status,
        );
    }
}

impl Drop for PendingCallerTiming {
    fn drop(&mut self) {
        self.settle_with(&[], None);
    }
}

pub(super) fn pending_caller_timing(
    deps: Arc<ProxyDeps>,
    entry: &route::PoolEntry,
    upstream_model: &str,
    protocol: CallerProtocol,
    started: std::time::Instant,
    status: u16,
) -> PendingCallerTiming {
    let platform = match protocol {
        CallerProtocol::Anthropic => "claude",
        CallerProtocol::Responses | CallerProtocol::Chat => "codex",
    };
    PendingCallerTiming {
        deps,
        connection_id: entry.connection_id.clone(),
        platform,
        upstream_model: upstream_model.to_string(),
        started,
        status: i64::from(status),
        armed: true,
    }
}

/// 选中连接后的元数据（连接 id 只在命中来源时才有）。
pub(crate) fn linked(meta: &RouteMeta, entry: &route::PoolEntry) -> RouteMeta {
    RouteMeta { connection_id: Some(entry.connection_id.clone()), ..meta.clone() }
}

/// 单层融合出口流：把流中断改判、调用方计时、API 用量提取、上下文校准、预算回冲与并发槽持有
/// 合并到同一个 `Body::from_stream` 中，`UsageMeter` 与头部分片每块最多扫描一次。
struct FusedEgressStream {
    inner: axum::body::BodyDataStream,
    usage: Option<crate::gateway::budget::UsageMeter>,
    need_head: bool,
    started_for_head: std::time::Instant,
    first_byte_ms: Option<i64>,
    head: Vec<u8>,
    caller_timing: Option<PendingCallerTiming>,
    api_usage: Option<crate::gateway::subscription::ApiUsagePending>,
    watch: Option<PendingWatch>,
    capture: Option<crate::gateway::context::capture::Capture>,
    budget: Option<(crate::gateway::budget::Reservation, Arc<std::sync::Mutex<rusqlite::Connection>>)>,
    _slot: Option<tokio::sync::OwnedSemaphorePermit>,
    success: bool,
}

impl FusedEgressStream {
    fn settle_watch(&mut self, end: crate::gateway::route_log::StreamEnd) {
        if let Some(watch) = self.watch.take() {
            watch.settle(end);
        }
    }

    fn settle_all(&mut self) {
        if let Some(meter) = self.usage.as_mut() {
            meter.finish();
        }
        if let Some(mut ct) = self.caller_timing.take() {
            ct.settle_with(&self.head, self.first_byte_ms);
        }
        if let Some(au) = self.api_usage.take() {
            if let Some(meter) = self.usage.as_mut() {
                crate::gateway::subscription::settle_api_usage_from_meter(
                    au,
                    meter,
                    self.first_byte_ms,
                    &self.head,
                );
            }
        }
        if let Some(capture) = self.capture.take() {
            if let Some(meter) = self.usage.as_ref() {
                capture.finish_from_meter(meter, self.success);
            } else {
                capture.finish_from_meter(&crate::gateway::budget::UsageMeter::default(), false);
            }
        }
        if let Some((reservation, db)) = self.budget.take() {
            if let Some(meter) = self.usage.as_mut() {
                crate::gateway::budget::settle_from_meter(reservation, db, meter, self.success);
            }
        }
    }
}

impl futures_util::Stream for FusedEgressStream {
    type Item = Result<axum::body::Bytes, axum::Error>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        let this = &mut *self;
        let polled = std::pin::Pin::new(&mut this.inner).poll_next(cx);
        match &polled {
            std::task::Poll::Ready(Some(Ok(bytes))) => {
                if let Some(meter) = this.usage.as_mut() {
                    meter.feed(bytes);
                }
                if this.need_head {
                    if !bytes.is_empty() && this.first_byte_ms.is_none() {
                        this.first_byte_ms = Some(this.started_for_head.elapsed().as_millis() as i64);
                    }
                    if this.head.len() < crate::proxy::HEAD_CAP {
                        let room = crate::proxy::HEAD_CAP - this.head.len();
                        this.head.extend_from_slice(&bytes[..bytes.len().min(room)]);
                    }
                }
            }
            std::task::Poll::Ready(None) => {
                // 自然读完：流没有未完成，清掉 watch 避免 Drop 改判为 cancelled。
                this.watch = None;
                this.settle_all();
            }
            std::task::Poll::Ready(Some(Err(_))) => {
                this.settle_watch(crate::gateway::route_log::StreamEnd::Failed);
                this.settle_all();
            }
            std::task::Poll::Pending => {}
        }
        polled
    }
}

impl Drop for FusedEgressStream {
    fn drop(&mut self) {
        self.settle_watch(crate::gateway::route_log::StreamEnd::Cancelled);
        self.settle_all();
    }
}

fn wrap_fused(
    response: Response,
    watch: Option<PendingWatch>,
    api_usage: Option<crate::gateway::subscription::ApiUsagePending>,
    caller_timing: Option<PendingCallerTiming>,
    capture: Option<crate::gateway::context::capture::Capture>,
    budget: Option<(crate::gateway::budget::Reservation, Arc<std::sync::Mutex<rusqlite::Connection>>)>,
    slot: Option<tokio::sync::OwnedSemaphorePermit>,
) -> Response {
    if watch.is_none()
        && api_usage.is_none()
        && caller_timing.is_none()
        && capture.is_none()
        && budget.is_none()
        && slot.is_none()
    {
        return response;
    }
    let success = response.status().is_success();
    let need_usage = api_usage.is_some() || capture.is_some() || budget.is_some();
    let need_head = api_usage.is_some() || caller_timing.is_some();
    let started_for_head = api_usage
        .as_ref()
        .map(|a| a.started)
        .or_else(|| caller_timing.as_ref().map(|c| c.started))
        .unwrap_or_else(std::time::Instant::now);
    let (parts, body) = response.into_parts();
    let stream = FusedEgressStream {
        inner: body.into_data_stream(),
        usage: need_usage.then(crate::gateway::budget::UsageMeter::default),
        need_head,
        started_for_head,
        first_byte_ms: None,
        head: Vec::new(),
        caller_timing,
        api_usage,
        watch,
        capture,
        budget,
        _slot: slot,
        success,
    };
    Response::from_parts(parts, axum::body::Body::from_stream(stream))
}

/// 只结算命名 Key 的 Token 预扣与并发槽（不经 `prepare` 的入口用，见 [`super::client_gate`]）。
pub(super) fn client_key_fused(
    response: Response,
    budget: Option<(crate::gateway::budget::Reservation, Arc<std::sync::Mutex<rusqlite::Connection>>)>,
    slot: Option<tokio::sync::OwnedSemaphorePermit>,
) -> Response {
    wrap_fused(response, None, None, None, None, budget, slot)
}

/// 需要在响应侧恢复脱敏占位符时，先在恢复流内侧合并 watch / api_usage / caller_timing。
pub(super) fn pre_restore_fused(
    response: Response,
    watch: Option<PendingWatch>,
    api_usage: Option<crate::gateway::subscription::ApiUsagePending>,
    caller_timing: Option<PendingCallerTiming>,
) -> Response {
    wrap_fused(response, watch, api_usage, caller_timing, None, None, None)
}

/// 最终单层融合收尾；无脱敏回填时把上游后全部流观察层合为唯一一层 `FusedEgressStream`。
pub(super) fn finalize_fused(
    response: Response,
    prepared: PreparedRequest,
    watch: Option<PendingWatch>,
    api_usage: Option<crate::gateway::subscription::ApiUsagePending>,
    caller_timing: Option<PendingCallerTiming>,
) -> Response {
    let budget = prepared.reservation.map(|r| (r, prepared.budget_db));
    wrap_fused(response, watch, api_usage, caller_timing, prepared.capture, budget, prepared.slot)
}

#[cfg(test)]
#[path = "egress_tests.rs"]
mod tests;
