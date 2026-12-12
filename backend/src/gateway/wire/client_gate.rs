//! 命名客户端 Key 的请求闸门：给不经过 [`super::ingress::prepare`] 的入口（Gemini 原生 `/v1beta`）用。
//!
//! 深测 E1：Gemini 原生入口以前只把客户端 Key 记进流水，模型白名单、账号范围、Token 预算与并发上限
//! 全部不查——同一把 Key 走 Chat 入口 403，走 Gemini 入口 200。这里按 `ingress::prepare` 的同一顺序补齐：
//! 限额与白名单 → 并发槽 → Token 预扣；选定来源后再查账号范围；响应结束（或被丢弃）时经
//! [`super::egress`] 的融合流回冲预扣、释放并发槽。不带 Key 的本机请求一律放行，行为不变。

use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use axum::response::Response;

use crate::gateway::runtime_state::GatewaySnapshot;

/// 一次请求持有的 Key 资源：并发槽与 Token 预扣，跟着响应体一起释放 / 结算。
#[derive(Default)]
pub(crate) struct ClientKeyHold {
    slot: Option<tokio::sync::OwnedSemaphorePermit>,
    reservation: Option<crate::gateway::budget::Reservation>,
}

/// 入口检查：过期 / 只读 / 白名单 / 当日请求数，再取并发槽、做 Token 预扣。拒绝时返回现成的错误响应。
pub(crate) async fn admit(snap: &GatewaySnapshot, client_key: Option<&str>, model: &str, body: &[u8]) -> Result<ClientKeyHold, Response> {
    let Some(name) = client_key else { return Ok(ClientKeyHold::default()) };
    let now = chrono::Local::now();
    if let Some(refusal) = snap.check_client_key_limit_for(name, now, Some(model), true) {
        return Err(super::ingress::refusal_response(&refusal));
    }
    let slot = crate::gateway::key_slots::acquire(name, snap.client_key_concurrency(name)).await;
    let estimate = crate::gateway::budget::estimate_parsed(&super::body::ParsedBody::from_bytes(axum::body::Bytes::copy_from_slice(body)));
    let reservation = crate::gateway::budget::reserve_from_snapshot(snap, name, estimate, now, Default::default())
        .map_err(|refusal| super::ingress::refusal_response(&refusal))?;
    Ok(ClientKeyHold { slot, reservation })
}

/// 选定来源后：这把 Key 限定了账号范围时，来源必须在范围内（同 `select` 里的过滤与文案）。
pub(crate) fn account_allowed(snap: &GatewaySnapshot, client_key: Option<&str>, entry: &crate::gateway::route::PoolEntry) -> Result<(), Response> {
    let Some(allowed) = client_key.and_then(|name| snap.client_key_accounts(name)) else { return Ok(()) };
    if allowed.contains(&entry.connection_id) {
        return Ok(());
    }
    Err(super::error_response(
        StatusCode::FORBIDDEN,
        &format!("这把客户端 Key 只能使用指定的账号，本次要用的来源（{}）不在范围内", entry.slug),
    ))
}

/// 响应套上结算：读完时按实际用量回冲预扣，响应被丢弃时同样结算；并发槽随响应体一起释放。
pub(crate) fn hold(response: Response, hold: ClientKeyHold, db: Arc<Mutex<rusqlite::Connection>>) -> Response {
    super::egress::client_key_fused(response, hold.reservation.map(|reservation| (reservation, db)), hold.slot)
}
