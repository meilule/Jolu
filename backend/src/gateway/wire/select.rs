//! 路由选路与分组展开：模型池快照、单模型亲和、`group/<slug>` 展开与候选去重过滤。

use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use axum::response::Response;

use super::egress::record_route;
use super::ingress::PreparedRequest;
use super::{error_response, error_response_with_retry};
use crate::gateway::activity::RouteMeta;
use crate::gateway::route::{self, RouteDecision};
use crate::proxy::ProxyDeps;

pub(super) struct CandidatePlan {
    pub candidates: Vec<(route::PoolEntry, String)>,
    pub meta: RouteMeta,
}

/// 网关运行态（亲和 + 冷却）的借用引用，避免在 async 里长期持锁。
struct GatewayState<'a> {
    affinity: &'a Mutex<route::Affinity>,
    cooldowns: &'a Mutex<route::Cooldowns>,
}

/// 带来源前缀的请求被「额度用尽 / 登录失效」拒绝时的替补：找到那个来源，取它的同平台替补。
fn fallback_for_rejected(
    snap: &crate::gateway::runtime_state::GatewaySnapshot,
    pool: &[route::PoolEntry],
    pool_slugs: &std::collections::HashMap<String, String>,
    model: &str,
) -> Option<Vec<(route::PoolEntry, String)>> {
    let (slug, name) = route::split_model_id(model)?;
    let primary = pool.iter().find(|entry| {
        entry.slug == slug || pool_slugs.get(&entry.connection_id).is_some_and(|ps| ps == slug)
    })?;
    let alternates = alternates_for(snap, pool, primary, name);
    (!alternates.is_empty()).then(|| alternates.into_iter().map(|alt| (alt, name.to_string())).collect())
}

/// 普通来源失败时的替补候选（最多 2 个，加主选共 3 个；见 `route::same_model_alternates`）。
fn alternates_for(
    snap: &crate::gateway::runtime_state::GatewaySnapshot,
    pool: &[route::PoolEntry],
    primary: &route::PoolEntry,
    model_name: &str,
) -> Vec<route::PoolEntry> {
    let serves = |slug: &str| snap.model_serves_slug(pool, slug, model_name);
    route::same_model_alternates(pool, primary, &serves, 2)
}

async fn expand_routing_group(
    deps: &Arc<ProxyDeps>,
    prepared: &PreparedRequest,
    pool: &[route::PoolEntry],
    pool_slugs: &std::collections::HashMap<String, String>,
    state: &GatewayState<'_>,
    group_slug: &str,
    meta: &mut RouteMeta,
) -> Result<(Vec<(route::PoolEntry, String)>, Option<String>), Response> {
    let snap = &prepared.snap;
    let group = snap.routing_groups.get(group_slug).cloned();
    let Some(group) = group else {
        record_route(deps, prepared.request_id, meta, None, None, Some(404), "rejected", prepared.started);
        return Err(error_response(StatusCode::NOT_FOUND, &format!("没有名为「{group_slug}」的路由分组")));
    };
    let intent_verdict = if group.strategy == "intent" {
        let verdict = crate::gateway::intent::decide(
            deps.clone(),
            &group.slug,
            group.intent.as_ref(),
            prepared.protocol,
            prepared.parsed.bytes(),
            &prepared.session,
        )
        .await;
        eprintln!("[路由分组] {}：{}", group.slug, verdict.note);
        Some(verdict)
    } else {
        None
    };
    let matches_member = |entry: &route::PoolEntry, slug: &str| -> bool {
        entry.slug == slug || pool_slugs.get(&entry.connection_id).is_some_and(|ps| ps == slug)
    };
    let bound_conn_id = state.affinity.lock().ok().and_then(|affinity| affinity.get(&prepared.session).map(str::to_string));
    let bound = bound_conn_id.as_deref().and_then(|connection_id| {
        let entry = pool.iter().find(|e| e.connection_id == connection_id)?;
        pool_slugs.get(&entry.connection_id).cloned().or_else(|| Some(entry.slug.clone()))
    });
    let usage_of = |slug: &str| -> i64 {
        pool.iter()
            .filter(|e| matches_member(e, slug))
            .filter_map(|e| snap.member_usage.get(&e.slug).copied())
            .sum()
    };
    let (mut ordered, note) = {
        let resets_of = |slug: &str| -> Option<i64> {
            pool.iter()
                .filter(|e| matches_member(e, slug))
                .filter_map(|e| crate::gateway::quota_snapshot::resets_of(&e.connection_id))
                .min()
        };
        let remaining_of = |slug: &str| -> Option<f64> {
            pool.iter()
                .filter(|e| matches_member(e, slug))
                .filter_map(|e| crate::gateway::quota_snapshot::remaining_percent(&e.connection_id))
                .max_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
        };
        let mut rotate = crate::gateway::routing_groups::rotate_state();
        let now_ms = chrono::Utc::now().timestamp_millis();
        let exhausted_of = |slug: &str| -> bool {
            let mut matched = pool.iter().filter(|e| matches_member(e, slug)).peekable();
            matched.peek().is_some()
                && matched.all(|e| crate::gateway::quota_snapshot::is_exhausted(&e.connection_id, now_ms))
        };
        let ordered = crate::gateway::routing_groups::ordered_members(
            &group,
            &mut rotate,
            &usage_of,
            &resets_of,
            &remaining_of,
            &exhausted_of,
            now_ms,
            bound.as_deref(),
        );
        if group.strategy == "pace" {
            let candidates: Vec<(&str, bool, Option<f64>)> = group
                .members
                .iter()
                .flat_map(|member| {
                    pool.iter().filter(move |e| matches_member(e, &member.slug)).map(|entry| {
                        let supports = crate::platforms::supports(&entry.platform, "subscription_quota");
                        (
                            entry.connection_id.as_str(),
                            supports,
                            crate::gateway::quota_snapshot::remaining_percent(&entry.connection_id),
                        )
                    })
                })
                .collect();
            let stale = crate::gateway::quota_snapshot::connections_needing_refresh(
                candidates,
                &crate::gateway::quota_snapshot::stale_trigger_state(),
                now_ms,
            );
            for connection_id in stale {
                crate::gateway::quota_snapshot::note_stale_trigger(&connection_id, now_ms);
                (deps.on_quota_stale)(&connection_id);
            }
        }
        ordered
    };
    if let Some(verdict) = &intent_verdict {
        crate::gateway::routing_groups::prefer_tier(&mut ordered, verdict.tier == crate::gateway::intent::Tier::Light);
    }
    let group_note = match (note, intent_verdict.map(|verdict| verdict.note)) {
        (Some(note), Some(intent)) => Some(format!("{intent}；{note}")),
        (note, intent) => note.or(intent),
    };
    meta.decision = Some(match group_note.as_deref() {
        Some(note) => format!("分组 {} · 策略 {} · {note}", group.slug, group.strategy),
        None => format!("分组 {} · 策略 {}", group.slug, group.strategy),
    });
    let (expanded, skipped) = crate::gateway::routing_groups::expand(&ordered, 0, &|slug| {
        snap.routing_groups.get(slug).map(|group| group.members.clone())
    });
    for reason in &skipped {
        eprintln!("[路由分组] 跳过成员：{reason}");
    }
    let now_for_group = chrono::Utc::now().timestamp_millis();
    // 兜底：成员既无可用也无冷却中的候选时，仍按原样交给后面去试（失败会如实报错、触发换候选），
    // 但用户主动暂停的来源不再发（深测 E2）。invalid / expired 等其余状态保持原行为。
    let fallback_of = |slug: &str| -> Vec<route::PoolEntry> {
        pool.iter().filter(|e| matches_member(e, slug) && e.status != "paused").cloned().collect()
    };
    let list = expanded
        .into_iter()
        .flat_map(|member| {
            let model_name = member.model;
            let entries: Vec<route::PoolEntry> = if let Ok(cooldowns) = state.cooldowns.lock() {
                let (ready, cooling) = route::select_pool_candidates(
                    pool,
                    &pool_slugs,
                    &member.slug,
                    bound_conn_id.as_deref(),
                    &cooldowns,
                    now_for_group,
                );
                if !ready.is_empty() {
                    ready.into_iter().cloned().collect()
                } else if !cooling.is_empty() {
                    cooling.into_iter().map(|(e, _)| e.clone()).collect()
                } else {
                    fallback_of(&member.slug)
                }
            } else {
                fallback_of(&member.slug)
            };
            entries.into_iter().map(move |entry| (entry, model_name.clone())).collect::<Vec<_>>()
        })
        .collect();
    Ok((list, group_note))
}

fn lookup_bare_in_catalog(
    snap: &crate::gateway::runtime_state::GatewaySnapshot,
    name: &str,
    agent: Option<&str>,
) -> Option<String> {
    snap.lookup_bare_in_catalog(name, agent)
}

#[allow(clippy::too_many_arguments)]
fn resolve_pool_target(
    deps: &Arc<ProxyDeps>,
    prepared: &PreparedRequest,
    pool: &[route::PoolEntry],
    pool_slugs: &std::collections::HashMap<String, String>,
    state: &GatewayState<'_>,
    meta: &RouteMeta,
    target_slug: &str,
    bare_model: &str,
) -> Result<Option<Vec<(route::PoolEntry, String)>>, Response> {
    let matching: Vec<&route::PoolEntry> = pool
        .iter()
        .filter(|e| e.slug == target_slug || pool_slugs.get(&e.connection_id).is_some_and(|ps| ps == target_slug))
        .collect();
    if matching.is_empty() {
        return Ok(None);
    }
    let now = chrono::Utc::now().timestamp_millis();
    let bound_id = state.affinity.lock().ok().and_then(|a| a.get(&prepared.session).map(str::to_string));
    let cooldowns = state
        .cooldowns
        .lock()
        .map_err(|_| error_response(StatusCode::SERVICE_UNAVAILABLE, "网关状态暂不可用，请稍后重试"))?;
    let (ready, cooling) = route::select_pool_candidates(
        pool,
        pool_slugs,
        target_slug,
        bound_id.as_deref(),
        &cooldowns,
        now,
    );
    drop(cooldowns);

    if !ready.is_empty() {
        let primary = ready[0];
        let mut out: Vec<(route::PoolEntry, String)> = ready
            .into_iter()
            .map(|entry| (entry.clone(), bare_model.to_string()))
            .collect();
        for alt in alternates_for(&prepared.snap, pool, primary, bare_model) {
            if !out.iter().any(|(e, _)| e.connection_id == alt.connection_id) {
                out.push((alt, bare_model.to_string()));
            }
        }
        return Ok(Some(out));
    }

    if !cooling.is_empty() {
        let min_rem = cooling.iter().map(|(_, rem)| *rem).min().unwrap_or(1_000);
        let seconds = (min_rem as u64) / 1000 + 1;
        let bound = bound_id
            .as_deref()
            .is_some_and(|bid| cooling.iter().any(|(e, _)| e.connection_id == bid));
        let message = if bound {
            format!(
                "会话固定的来源「{target_slug}」已被限流，约 {seconds} 秒后恢复；为保留提示词缓存本会话不自动切换来源"
            )
        } else {
            format!("来源「{target_slug}」正在限流，约 {seconds} 秒后恢复")
        };
        record_route(deps, prepared.request_id, meta, None, None, Some(429), "rejected", prepared.started);
        return Err(error_response_with_retry(StatusCode::TOO_MANY_REQUESTS, &message, seconds));
    }

    let first = matching[0];
    if matches!(first.status.as_str(), "exhausted" | "invalid" | "expired") {
        let prefixed = format!("{target_slug}/{bare_model}");
        if let Some(alts) = fallback_for_rejected(&prepared.snap, pool, pool_slugs, &prefixed) {
            return Ok(Some(alts));
        }
    }
    let (status, message) = match first.status.as_str() {
        "paused" => (
            StatusCode::SERVICE_UNAVAILABLE,
            format!("来源「{target_slug}」已暂停，请在供应商页恢复后再试"),
        ),
        "invalid" | "expired" => (
            StatusCode::UNAUTHORIZED,
            format!("来源「{target_slug}」的登录已失效或过期，请在供应商页重新登录"),
        ),
        "exhausted" => (
            StatusCode::PAYMENT_REQUIRED,
            format!("来源「{target_slug}」的额度已用尽，请切换其他来源或等待恢复"),
        ),
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            format!("来源「{target_slug}」缺少上游地址或凭证，无法直通"),
        ),
    };
    record_route(deps, prepared.request_id, meta, None, None, Some(status.as_u16()), "rejected", prepared.started);
    Err(error_response(status, &message))
}

fn resolve_single_model(
    deps: &Arc<ProxyDeps>,
    prepared: &PreparedRequest,
    pool: &[route::PoolEntry],
    pool_slugs: &std::collections::HashMap<String, String>,
    state: &GatewayState<'_>,
    meta: &RouteMeta,
) -> Result<Vec<(route::PoolEntry, String)>, Response> {
    let settings_default = deps.gateway_default_connection();
    let canonical = route::canonical_model(&prepared.model);

    let default_pool_slug = || -> Option<String> {
        let def_id = settings_default.as_deref()?;
        let entry = pool.iter().find(|e| e.connection_id == def_id)?;
        Some(pool_slugs.get(&entry.connection_id).cloned().unwrap_or_else(|| entry.slug.clone()))
    };

    let snap = &prepared.snap;
    if !canonical.contains('/') {
        let target_slug = lookup_bare_in_catalog(snap, canonical, meta.agent.as_deref())
            .or_else(default_pool_slug);
        if let Some(slug) = target_slug {
            if let Some(out) = resolve_pool_target(deps, prepared, pool, pool_slugs, state, meta, &slug, canonical.trim())? {
                return Ok(out);
            }
        }
    } else if let Some((slug, model_name)) = route::split_model_id(canonical) {
        if let Some(out) = resolve_pool_target(deps, prepared, pool, pool_slugs, state, meta, slug, model_name)? {
            return Ok(out);
        }
        if snap.disabled_slugs.contains(slug) && !snap.slug_history.contains_key(slug) {
            record_route(deps, prepared.request_id, meta, None, None, Some(503), "rejected", prepared.started);
            return Err(error_response(
                StatusCode::SERVICE_UNAVAILABLE,
                "来源已关闭或配置已变化，请刷新后重试",
            ));
        }
        // 首段不是已知来源且不在历史改名表里时，支持 `deepseek-ai/DeepSeek-V3` 这类原生命名空间裸名
        let is_retired_slug = snap.slug_history.contains_key(slug);
        if !is_retired_slug {
            let owner = lookup_bare_in_catalog(snap, canonical, meta.agent.as_deref())
                .or_else(default_pool_slug);
            if let Some(owner_slug) = owner {
                if let Some(out) = resolve_pool_target(deps, prepared, pool, pool_slugs, state, meta, &owner_slug, canonical.trim())? {
                    return Ok(out);
                }
            }
        }
    }

    let decision = {
        let history = |slug: &str| -> Option<String> {
            snap.slug_history.get(slug).cloned()
        };
        let bare = |name: &str| -> Option<String> {
            lookup_bare_in_catalog(snap, name, meta.agent.as_deref())
        };
        let mut affinity = match state.affinity.lock() {
            Ok(g) => g,
            Err(_) => return Err(error_response(StatusCode::SERVICE_UNAVAILABLE, "网关状态暂不可用，请稍后重试")),
        };
        let cooldowns = match state.cooldowns.lock() {
            Ok(g) => g,
            Err(_) => return Err(error_response(StatusCode::SERVICE_UNAVAILABLE, "网关状态暂不可用，请稍后重试")),
        };
        route::decide_with_affinity(
            pool,
            &prepared.model,
            settings_default.as_deref(),
            Some(&prepared.session),
            &mut affinity,
            &cooldowns,
            &history,
            &bare,
        )
    };

    match decision {
        RouteDecision::Direct(entry, upstream_model) => {
            let bare = upstream_model.clone();
            let mut list = vec![(entry.clone(), upstream_model)];
            list.extend(alternates_for(&prepared.snap, pool, entry, &bare).into_iter().map(|alt| (alt, bare.clone())));
            Ok(list)
        }
        RouteDecision::Subscription(entry) => {
            let bare = route::split_model_id(&prepared.model)
                .map(|(_, name)| name.to_string())
                .unwrap_or_else(|| prepared.model.clone());
            let mut list = vec![(entry.clone(), bare.clone())];
            list.extend(alternates_for(&prepared.snap, pool, entry, &bare).into_iter().map(|alt| (alt, bare.clone())));
            Ok(list)
        }
        RouteDecision::Reject {
            kind: route::RejectKind::PaymentRequired | route::RejectKind::Unauthorized,
            ..
        } if fallback_for_rejected(&prepared.snap, pool, pool_slugs, &prepared.model).is_some() => {
            Ok(fallback_for_rejected(&prepared.snap, pool, pool_slugs, &prepared.model).unwrap_or_default())
        }
        RouteDecision::Reject { kind, message, retry_after } => {
            let status = match kind {
                route::RejectKind::BadRequest => StatusCode::BAD_REQUEST,
                route::RejectKind::NotFound => StatusCode::NOT_FOUND,
                route::RejectKind::Unauthorized => StatusCode::UNAUTHORIZED,
                route::RejectKind::PaymentRequired => StatusCode::PAYMENT_REQUIRED,
                route::RejectKind::TooManyRequests => StatusCode::TOO_MANY_REQUESTS,
                route::RejectKind::ServiceUnavailable => StatusCode::SERVICE_UNAVAILABLE,
            };
            record_route(deps, prepared.request_id, meta, None, None, Some(status.as_u16()), "rejected", prepared.started);
            Err(match retry_after {
                Some(seconds) => error_response_with_retry(status, &message, seconds),
                None => error_response(status, &message),
            })
        }
    }
}

pub(super) async fn resolve_candidates(
    deps: &Arc<ProxyDeps>,
    prepared: &PreparedRequest,
) -> Result<CandidatePlan, Response> {
    let mut meta = prepared.meta.clone();
    let (pool, pool_slugs) = (&prepared.snap.pool, &prepared.snap.pool_slugs);
    if deps.pool_index.is_none() {
        return Err(error_response(StatusCode::SERVICE_UNAVAILABLE, "网关状态暂不可用，请稍后重试"));
    }
    let state = match (deps.affinity.as_ref(), deps.cooldowns.as_ref()) {
        (Some(a), Some(c)) => GatewayState { affinity: a, cooldowns: c },
        _ => return Err(error_response(StatusCode::SERVICE_UNAVAILABLE, "网关状态暂不可用，请稍后重试")),
    };

    let (candidates, group_note) = if let Some(group_slug) = prepared.model.strip_prefix("group/") {
        expand_routing_group(deps, prepared, pool, pool_slugs, &state, group_slug, &mut meta).await?
    } else {
        (resolve_single_model(deps, prepared, pool, pool_slugs, &state, &meta)?, None)
    };

    if candidates.is_empty() {
        record_route(deps, prepared.request_id, &meta, None, None, Some(503), "rejected", prepared.started);
        return Err(error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            group_note.as_deref().unwrap_or("路由分组的成员都不在模型池中：请检查分组配置"),
        ));
    }

    let mut tried_accounts: Vec<String> = Vec::new();
    let candidates: Vec<(route::PoolEntry, String)> = candidates
        .into_iter()
        .filter(|(entry, _)| match entry.account_fp.as_deref() {
            Some(fp) if tried_accounts.iter().any(|seen| seen == fp) => {
                eprintln!("[路由] 成员「{}」与前面的候选是同一账号，本次不再重复尝试", entry.slug);
                false
            }
            Some(fp) => {
                tried_accounts.push(fp.to_string());
                true
            }
            None => true,
        })
        .collect();

    let candidates = match prepared.allowed_accounts.as_ref() {
        Some(allowed) => {
            let before: Vec<String> = candidates.iter().map(|(entry, _)| entry.slug.clone()).collect();
            let kept: Vec<_> = candidates
                .into_iter()
                .filter(|(entry, _)| allowed.contains(&entry.connection_id))
                .collect();
            if kept.is_empty() {
                record_route(deps, prepared.request_id, &meta, None, None, Some(403), "rejected", prepared.started);
                return Err(error_response(
                    StatusCode::FORBIDDEN,
                    &format!("这把客户端 Key 只能使用指定的账号，本次要用的来源（{}）不在范围内", before.join("、")),
                ));
            }
            kept
        }
        None => candidates,
    };

    Ok(CandidatePlan { candidates, meta })
}
