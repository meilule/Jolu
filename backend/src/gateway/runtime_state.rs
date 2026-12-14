//! 网关运行期无锁快照缓存（Phase 2 Zero-Lock Gateway）。
//!
//! 将热路径配置（`client_keys`、`middlewares`、`pool`、`catalog`、`routing_groups`、
//! `model_overrides`、`profiles`、`mcp_hub` 等）缓存在 `RwLock<Arc<GatewaySnapshot>>` 中：
//! - 文件库通过独立只读连接 `open_reader` 的 `PRAGMA data_version` 检测跨连接/跨进程提交，
//!   热路径完全不碰 `deps.db.lock()`；
//! - `:memory:` 测试库在持锁检查 `total_changes`（仅 `try_lock()`）无阻塞，一旦持锁竞争则直接返回
//!   已预热快照，杜绝 `try_lock()` 失败导致备用候选或配置静默丢失。

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use rusqlite::Connection;
use sha2::{Digest, Sha256};

use crate::gateway::access::{
    day_window, equal, load_client_keys_readonly, load_manual_key_readonly, AuthOutcome,
    RequestLimitRefusal, CLIENT_KEY_PREFIX,
};
use crate::gateway::budget::{KeyBudget, Window};
use crate::gateway::catalog::{connection_models, CatalogModel};
use crate::gateway::groups::source_order;
use crate::gateway::middleware::Middleware;
use crate::gateway::model_name::{model_match_key, resolve_in_catalog};
use crate::gateway::model_overrides::{lookup as lookup_model_override, ModelOverride};
use crate::gateway::pools::{load_configs, PoolModelConfig};
use crate::gateway::profiles::{active_readonly, list_readonly, Profile};
use crate::gateway::route::{load_pool, load_pool_slugs, PoolEntry};
use crate::gateway::routing_groups::{list as list_routing_groups, RoutingGroup};
use crate::library::mcp::store::{list_servers as list_mcp_servers, TargetRow};
use crate::library::mcp::McpServerRecord;

static GLOBAL_INVALIDATION_GEN: AtomicU64 = AtomicU64::new(1);

pub(crate) fn current_generation() -> u64 {
    GLOBAL_INVALIDATION_GEN.load(Ordering::Acquire)
}

/// 配置写操作后显式推进全局版本，配合 `PRAGMA data_version` 触发快照刷新。
pub(crate) fn invalidate_global() {
    GLOBAL_INVALIDATION_GEN.fetch_add(1, Ordering::Release);
}

#[derive(Clone, Debug)]
pub(crate) struct WiredAuthEntry {
    pub token_sha256: Option<[u8; 32]>,
    pub is_codex_oauth: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct CachedClientKey {
    pub name: String,
    pub key_sha256: [u8; 32],
    pub requests_per_day: Option<i64>,
    pub expires_ms: Option<i64>,
    pub models: Option<Vec<String>>,
    pub read_only: bool,
    pub max_concurrency: Option<u32>,
    pub accounts: Option<Vec<String>>,
    pub budget: KeyBudget,
    pub today_requests: i64,
    pub day_start_ms: i64,
    pub spend_day: (i64, i64),
    pub spend_week: (i64, i64),
    pub spend_month: (i64, i64),
}

#[derive(Default)]
pub(crate) struct GatewaySnapshot {
    pub initialized: bool,
    pub data_version: u64,
    pub total_changes: u64,
    pub global_gen: u64,
    pub local_gen: u64,
    pub today_str: String,
    pub manual_key_sha256: Option<[u8; 32]>,
    pub manual_key_error: bool,
    pub wired_tokens: Vec<WiredAuthEntry>,
    pub client_keys: HashMap<String, CachedClientKey>,
    pub client_key_list: Vec<CachedClientKey>,
    pub client_keys_error: bool,
    pub middlewares: Vec<Middleware>,
    pub pool: Vec<PoolEntry>,
    pub pool_slugs: HashMap<String, String>,
    pub disabled_slugs: HashSet<String>,
    pub aligned_models: HashMap<String, Vec<String>>,
    pub models_json_by_conn: HashMap<String, Vec<String>>,
    pub pool_configs: HashMap<String, PoolModelConfig>,
    pub source_order: HashMap<String, (i64, i64)>,
    pub blocking_budget_conns: HashSet<String>,
    pub catalog: Vec<CatalogModel>,
    pub routing_groups: HashMap<String, RoutingGroup>,
    pub routing_groups_list: Vec<RoutingGroup>,
    pub model_overrides: HashMap<(String, String), ModelOverride>,
    pub member_usage: HashMap<String, i64>,
    pub slug_history: HashMap<String, String>,
    pub active_profile: Option<String>,
    pub profiles: Vec<Profile>,
    pub mcp_servers: Vec<McpServerRecord>,
    pub mcp_targets: HashMap<String, Vec<TargetRow>>,
    pub direct_bridges: HashMap<String, crate::gateway::direct_bridge::snapshot::DirectBridgeTarget>,
}

fn sha256_bytes(s: &str) -> [u8; 32] {
    let digest = Sha256::digest(s.as_bytes());
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

fn sha256_equal(expected: &[u8; 32], supplied: &str) -> bool {
    let actual = Sha256::digest(supplied.as_bytes());
    expected
        .iter()
        .zip(actual.iter())
        .fold(0u8, |diff, (a, b)| diff | (a ^ b))
        == 0
}

impl GatewaySnapshot {
    pub(crate) fn authorize_detail(
        &self,
        token: Option<&str>,
        path: &str,
        relaxed: bool,
    ) -> Result<AuthOutcome, String> {
        self.authorize_with_detail(token, path, relaxed, || {
            crate::creds::local_codex_auth().map(|(tok, _)| tok)
        })
    }

    fn authorize_with_detail(
        &self,
        token: Option<&str>,
        path: &str,
        relaxed: bool,
        oauth: impl Fn() -> Option<String>,
    ) -> Result<AuthOutcome, String> {
        if relaxed {
            return Ok(AuthOutcome { allowed: true, client_key: None });
        }
        if let Some(supplied) = token.filter(|t| t.starts_with(CLIENT_KEY_PREFIX)) {
            if self.client_keys_error {
                return Err("无法读取网关客户端密钥".to_string());
            }
            for entry in &self.client_key_list {
                if sha256_equal(&entry.key_sha256, supplied) {
                    return Ok(AuthOutcome {
                        allowed: true,
                        client_key: Some(entry.name.clone()),
                    });
                }
            }
            return Ok(AuthOutcome { allowed: false, client_key: None });
        }
        if self.manual_key_error {
            return Err("无法读取网关密钥".to_string());
        }
        if token.is_some_and(|t| t.starts_with("jolu-manual-")) {
            let ok = self
                .manual_key_sha256
                .as_ref()
                .zip(token)
                .is_some_and(|(expected, supplied)| sha256_equal(expected, supplied));
            return Ok(AuthOutcome { allowed: ok, client_key: None });
        }
        let Some(expected) = self.manual_key_sha256.as_ref() else {
            return Ok(AuthOutcome { allowed: true, client_key: None });
        };
        if token.is_some_and(|supplied| sha256_equal(expected, supplied)) {
            return Ok(AuthOutcome { allowed: true, client_key: None });
        }
        let wired = self.wired_tokens.iter().any(|entry| {
            entry
                .token_sha256
                .as_ref()
                .zip(token)
                .is_some_and(|(tok_hash, supplied)| sha256_equal(tok_hash, supplied))
                || (entry.is_codex_oauth
                    && matches!(
                        path,
                        "/backend-api/codex/models" | "/backend-api/codex/responses"
                    )
                    && token
                        .zip(oauth())
                        .is_some_and(|(supplied, current)| equal(supplied, &current)))
        });
        Ok(AuthOutcome { allowed: wired, client_key: None })
    }

    pub(crate) fn check_client_key_limit_for(
        &self,
        name: &str,
        now: chrono::DateTime<chrono::Local>,
        model: Option<&str>,
        is_write: bool,
    ) -> Option<RequestLimitRefusal> {
        let key = self.client_keys.get(name)?;
        if key.expires_ms.is_some_and(|ms| ms <= now.timestamp_millis()) {
            return Some(RequestLimitRefusal {
                message: format!("客户端 Key「{name}」已过期，请重新签发"),
                status: 401,
                retry_after_seconds: 0,
            });
        }
        if key.read_only && is_write {
            return Some(RequestLimitRefusal {
                message: format!("客户端 Key「{name}」是只读 Key：只允许查询类请求"),
                status: 403,
                retry_after_seconds: 0,
            });
        }
        if let (Some(model), Some(list)) = (model, key.models.as_ref()) {
            if !list.iter().any(|m| m == model) {
                return Some(RequestLimitRefusal {
                    message: format!(
                        "客户端 Key「{name}」不允许使用模型「{model}」；可用模型：{}",
                        list.join("、")
                    ),
                    status: 403,
                    retry_after_seconds: 0,
                });
            }
        }
        let limit = key.requests_per_day.filter(|_| is_write)?;
        let (start_ms, reset_ms) = day_window(now);
        let pending = crate::gateway::route_log::pending_ok_for_client_key(name, start_ms);
        let used = if key.day_start_ms == start_ms {
            key.today_requests + pending
        } else {
            pending
        };
        if used < limit {
            return None;
        }
        let reset = chrono::DateTime::from_timestamp_millis(reset_ms)
            .unwrap_or(now.with_timezone(&chrono::Utc))
            .with_timezone(&chrono::Local);
        Some(RequestLimitRefusal {
            message: format!(
                "客户端 Key「{name}」今日请求数已达上限（{limit} 条），将于 {} 重置",
                reset.format("%Y-%m-%d %H:%M")
            ),
            status: 429,
            retry_after_seconds: ((reset_ms - now.timestamp_millis()) / 1000).max(1),
        })
    }

    pub(crate) fn client_key_concurrency(&self, name: &str) -> Option<u32> {
        self.client_keys.get(name).and_then(|k| k.max_concurrency)
    }

    pub(crate) fn client_key_accounts(&self, name: &str) -> Option<Vec<String>> {
        self.client_keys.get(name).and_then(|k| k.accounts.clone())
    }

    pub(crate) fn align_for_entry(&self, entry: &PoolEntry, requested: &str) -> String {
        let req = requested.trim();
        if req.is_empty() {
            return String::new();
        }
        if let Some(models) = self.aligned_models.get(&entry.connection_id) {
            return resolve_in_catalog(req, models).unwrap_or_else(|| req.to_string());
        }
        req.to_string()
    }

    pub(crate) fn source_is_current(&self, entry: &PoolEntry) -> bool {
        let Some(live) = self.pool.iter().find(|e| e.connection_id == entry.connection_id) else {
            return false;
        };
        live.platform == entry.platform
            && live.kind == entry.kind
            && live.slug == entry.slug
            && live.status == entry.status
            && live.account_fp == entry.account_fp
            && (live.kind != "api"
                || (live.secret == entry.secret
                    && live.base_url == entry.base_url
                    && live.protocol == entry.protocol))
    }

    pub(crate) fn lookup_bare_in_catalog(&self, name: &str, agent: Option<&str>) -> Option<String> {
        crate::gateway::route::pick_bare(
            self.catalog.iter().map(|entry| {
                (
                    entry.slug.as_str(),
                    entry.platform.as_deref(),
                    entry.kind.as_str(),
                    entry.model.as_str(),
                )
            }),
            name,
            agent,
        )
    }

    pub(crate) fn model_serves_slug(
        &self,
        pool: &[PoolEntry],
        slug: &str,
        model_name: &str,
    ) -> bool {
        let eff = pool
            .iter()
            .find(|e| e.slug == slug)
            .and_then(|e| self.pool_slugs.get(&e.connection_id).map(String::as_str))
            .unwrap_or(slug);
        let target_key = model_match_key(model_name);
        self.catalog.iter().any(|entry| {
            (entry.slug == slug || entry.slug == eff)
                && (entry.model == model_name || model_match_key(&entry.model) == target_key)
        })
    }

    pub(crate) fn hub_servers_for(
        &self,
        agent: &str,
        project_key_opt: Option<&str>,
    ) -> Vec<McpServerRecord> {
        let mut out = Vec::new();
        for server in &self.mcp_servers {
            let Some(rows) = self.mcp_targets.get(&server.name) else {
                continue;
            };
            let matched = rows.iter().any(|t| {
                if t.agent != agent {
                    return false;
                }
                if t.scope == "global" {
                    return true;
                }
                if let Some(want_key) = project_key_opt {
                    return t.scope == "project"
                        && !t.project_dir.is_empty()
                        && crate::library::mcp::format::project_key(&t.project_dir) == want_key;
                }
                false
            });
            if matched {
                out.push(server.clone());
            }
        }
        out
    }

    pub(crate) fn committed_spent_in(&self, name: &str, window: Window) -> (i64, f64) {
        let Some(k) = self.client_keys.get(name) else {
            return (0, 0.0);
        };
        let (base_tokens, base_micros) = match window {
            Window::Day => k.spend_day,
            Window::Week => k.spend_week,
            Window::Month => k.spend_month,
        };
        (base_tokens, base_micros as f64 / 1_000_000.0)
    }


}

pub(crate) struct GatewayRuntimeState {
    snapshot: RwLock<Arc<GatewaySnapshot>>,
    reader: Option<Mutex<Connection>>,
    refresh_lock: Mutex<()>,
    local_gen: AtomicU64,
}

impl GatewayRuntimeState {
    pub(crate) fn from_db(db: &Arc<Mutex<Connection>>) -> Self {
        let db_path = db
            .lock()
            .ok()
            .and_then(|conn| conn.path().map(str::to_string))
            .filter(|p| !p.is_empty() && p != ":memory:");
        let reader = db_path.and_then(|path| {
            crate::db::open_reader(Path::new(&path))
                .ok()
                .map(Mutex::new)
        });
        Self {
            snapshot: RwLock::new(Arc::new(GatewaySnapshot::default())),
            reader,
            refresh_lock: Mutex::new(()),
            local_gen: AtomicU64::new(1),
        }
    }

    #[allow(dead_code)]
    pub(crate) fn empty_for_test() -> Self {
        Self {
            snapshot: RwLock::new(Arc::new(GatewaySnapshot::default())),
            reader: None,
            refresh_lock: Mutex::new(()),
            local_gen: AtomicU64::new(1),
        }
    }

    pub(crate) fn warm(&self, db: &Arc<Mutex<Connection>>) {
        let _ = self.snapshot(db);
    }

    /// 返回当前一致快照：
    /// - 文件库使用独立只读 `reader` 检查 `PRAGMA data_version`，彻底无 `deps.db.lock()`；
    /// - `:memory:` 库使用 `try_lock()` 探测 `total_changes`，遇到锁竞争直接返回现有快照不阻塞。
    pub(crate) fn snapshot(&self, db: &Arc<Mutex<Connection>>) -> Arc<GatewaySnapshot> {
        let global_gen = GLOBAL_INVALIDATION_GEN.load(Ordering::Acquire);
        let local_gen = self.local_gen.load(Ordering::Acquire);
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();

        let current = self
            .snapshot
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone();

        if let Some(reader_lock) = self.reader.as_ref() {
            let Ok(reader) = reader_lock.lock() else {
                return current;
            };
            let dv = query_data_version(&reader);
            let stale = !current.initialized
                || current.data_version != dv
                || current.global_gen != global_gen
                || current.local_gen != local_gen
                || current.today_str != today;
            if !stale {
                return current;
            }
            drop(reader);
            let Ok(_refresh_guard) = self.refresh_lock.lock() else {
                return current;
            };
            let recheck = self
                .snapshot
                .read()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            let Ok(reader) = reader_lock.lock() else {
                return recheck;
            };
            let dv2 = query_data_version(&reader);
            let global2 = GLOBAL_INVALIDATION_GEN.load(Ordering::Acquire);
            let local2 = self.local_gen.load(Ordering::Acquire);
            if recheck.initialized
                && recheck.data_version == dv2
                && recheck.global_gen == global2
                && recheck.local_gen == local2
                && recheck.today_str == today
            {
                return recheck;
            }
            let (next, needs_recovery) =
                load_snapshot(&reader, dv2, 0, global2, local2, today);
            drop(reader);
            if needs_recovery {
                let db_clone = db.clone();
                crate::gateway::route_log::submit(move || {
                    if let Ok(conn) = db_clone.lock() {
                        let t = chrono::Local::now().format("%Y-%m-%d").to_string();
                        crate::gateway::route::recover_exhausted(&conn, &t);
                    }
                });
            }
            let arc = Arc::new(next);
            if let Ok(mut w) = self.snapshot.write() {
                *w = arc.clone();
            }
            return arc;
        }

        // `:memory:` 测试库路径：仅 try_lock() 绝不阻塞在外部锁上；
        // 用 `refresh_lock` 串行化并发刷新，防止多个并发请求在首个请求 load_snapshot 期间
        // 因 `try_lock()` 自撞而退回空快照。
        let Ok(_refresh_guard) = self.refresh_lock.lock() else {
            return current;
        };
        let recheck = self
            .snapshot
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let global2 = GLOBAL_INVALIDATION_GEN.load(Ordering::Acquire);
        let local2 = self.local_gen.load(Ordering::Acquire);
        let Ok(conn) = db.try_lock() else {
            return recheck;
        };
        let dv = query_data_version(&conn);
        let tc = conn.total_changes() as u64;
        let stale = !recheck.initialized
            || recheck.total_changes != tc
            || recheck.data_version != dv
            || recheck.global_gen != global2
            || recheck.local_gen != local2
            || recheck.today_str != today;
        if !stale {
            return recheck;
        }
        let (next, needs_recovery) = load_snapshot(&conn, dv, tc, global2, local2, today);
        if needs_recovery {
            let today_now = next.today_str.clone();
            crate::gateway::route::recover_exhausted(&conn, &today_now);
        }
        let tc_after = conn.total_changes() as u64;
        drop(conn);
        let mut next = next;
        next.total_changes = tc_after;
        let arc = Arc::new(next);
        if let Ok(mut w) = self.snapshot.write() {
            *w = arc.clone();
        }
        arc
    }

    pub(crate) fn read_with<T>(
        &self,
        db: &Arc<Mutex<Connection>>,
        f: impl FnOnce(&Connection) -> T,
    ) -> Option<T> {
        if let Some(reader_lock) = self.reader.as_ref() {
            let conn = reader_lock.lock().ok()?;
            return Some(f(&conn));
        }
        let conn = db.try_lock().ok()?;
        Some(f(&conn))
    }

    #[cfg(test)]
    pub(crate) fn is_file_backed(&self) -> bool {
        self.reader.is_some()
    }
}

fn query_data_version(conn: &Connection) -> u64 {
    conn.query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))
        .unwrap_or(0) as u64
}

fn load_snapshot(
    conn: &Connection,
    data_version: u64,
    total_changes: u64,
    global_gen: u64,
    local_gen: u64,
    today_str: String,
) -> (GatewaySnapshot, bool) {
    let mut snap = GatewaySnapshot {
        initialized: true,
        data_version,
        total_changes,
        global_gen,
        local_gen,
        today_str,
        ..Default::default()
    };
    load_snapshot_auth_and_keys(conn, &mut snap);
    let needs_recovery = load_snapshot_pool_and_catalog(conn, &mut snap);
    load_snapshot_routing_and_profiles(conn, &mut snap);
    load_snapshot_mcp_hub(conn, &mut snap);
    snap.direct_bridges = crate::gateway::direct_bridge::snapshot::load_targets(conn);
    (snap, needs_recovery)
}

fn load_snapshot_auth_and_keys(conn: &Connection, snap: &mut GatewaySnapshot) {
    // 1) 手动密钥 & 接线令牌 & 命名客户端 Key（只读，不触碰 DDL）
    match load_manual_key_readonly(conn) {
        Ok(Some(key)) => snap.manual_key_sha256 = Some(sha256_bytes(&key)),
        Ok(None) => {}
        Err(_) => snap.manual_key_error = true,
    }
    snap.wired_tokens = crate::gateway::wiring_store::all(conn)
        .into_iter()
        .filter(|r| r.owner == "relay" && matches!(r.state.as_str(), "wired" | "pending"))
        .map(|r| WiredAuthEntry {
            token_sha256: r.token.as_deref().map(sha256_bytes),
            is_codex_oauth: r.agent == "codex"
                && r.applied().is_some_and(|a| a.mode.as_deref() == Some("oauth")),
        })
        .collect();

    let now_local = chrono::Local::now();
    let (day_start_ms, _) = day_window(now_local);
    let week_start = Window::Week.bounds(now_local).0;
    let month_start = Window::Month.bounds(now_local).0;
    let min_day = week_start.as_str().min(month_start.as_str()).to_string();

    let mut req_counts: HashMap<String, i64> = HashMap::new();
    if let Ok(mut stmt) = conn.prepare(
        // 深测 E9：网关代搜的多轮共用 request_uid，按它去重；旧行没有 uid 时按行计
        "SELECT client_key, COUNT(DISTINCT request_uid) + SUM(CASE WHEN request_uid IS NULL THEN 1 ELSE 0 END) FROM gateway_route_log WHERE client_key IS NOT NULL AND result = 'ok' AND ts >= ?1 GROUP BY client_key",
    ) {
        if let Ok(rows) = stmt.query_map([day_start_ms], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))) {
            for (k, c) in rows.flatten() {
                req_counts.insert(k, c);
            }
        }
    }

    let mut spend_map: HashMap<String, ((i64, i64), (i64, i64), (i64, i64))> = HashMap::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT name, day, spent, COALESCE(cost_micros, 0) FROM gateway_key_tokens WHERE day >= ?1 AND day <= ?2",
    ) {
        if let Ok(rows) = stmt.query_map([min_day.as_str(), snap.today_str.as_str()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
            ))
        }) {
            for (name, day, spent, micros) in rows.flatten() {
                let entry = spend_map.entry(name).or_default();
                if day == snap.today_str {
                    entry.0 .0 += spent;
                    entry.0 .1 += micros;
                }
                if day >= week_start {
                    entry.1 .0 += spent;
                    entry.1 .1 += micros;
                }
                if day >= month_start {
                    entry.2 .0 += spent;
                    entry.2 .1 += micros;
                }
            }
        }
    }

    match load_client_keys_readonly(conn) {
        Ok(rows) => {
            for row in rows {
                let today_requests = req_counts.get(&row.name).copied().unwrap_or(0);
                let (spend_day, spend_week, spend_month) =
                    spend_map.get(&row.name).copied().unwrap_or_default();
                let cached = CachedClientKey {
                    key_sha256: sha256_bytes(&row.plaintext),
                    requests_per_day: row.requests_per_day,
                    expires_ms: row.expires_ms,
                    models: row.models,
                    read_only: row.read_only,
                    max_concurrency: row.max_concurrency,
                    accounts: row.accounts,
                    budget: row.budget,
                    today_requests,
                    day_start_ms,
                    spend_day,
                    spend_week,
                    spend_month,
                    name: row.name.clone(),
                };
                snap.client_key_list.push(cached.clone());
                snap.client_keys.insert(row.name, cached);
            }
        }
        Err(_) => snap.client_keys_error = true,
    }
}

fn load_snapshot_pool_and_catalog(conn: &Connection, snap: &mut GatewaySnapshot) -> bool {
    // 2) 中间件、模型池、来源配置与路由目录
    snap.middlewares = crate::gateway::middleware::list(conn).unwrap_or_default();
    snap.pool_configs = load_configs(conn);
    snap.source_order = source_order(conn);

    let mut pool = load_pool(conn).unwrap_or_default();
    let mut needs_recovery = false;
    // 检查过期 exhausted 连接并在内存立即视图恢复，真实落库异步完成
    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, exhausted_day FROM connections WHERE status = 'exhausted' AND exhausted_day IS NOT NULL",
    ) {
        let stale_ids: HashSet<String> = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .filter(|(_, day)| day.as_str() < snap.today_str.as_str())
            .map(|(id, _)| id)
            .collect();
        if !stale_ids.is_empty() {
            needs_recovery = true;
            for entry in &mut pool {
                if stale_ids.contains(&entry.connection_id) {
                    entry.status = "connected".into();
                }
            }
        }
    }
    snap.pool = pool;
    snap.pool_slugs = load_pool_slugs(conn);

    if let Ok(mut stmt) =
        conn.prepare("SELECT slug, pool_slug FROM connections WHERE serve_enabled = 0")
    {
        if let Ok(rows) = stmt.query_map([], |r| {
            Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?))
        }) {
            for (slug, pslug) in rows.flatten() {
                if let Some(s) = slug.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    snap.disabled_slugs.insert(s.to_string());
                }
                if let Some(p) = pslug.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    snap.disabled_slugs.insert(p.to_string());
                }
            }
        }
    }

    // 连接目录对齐与预算拦截集合（一次扫描 connections）
    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, slug, pool_slug, platform, kind, model, models_json, COALESCE(billing_mode, 'auto'), budget_daily_usd, budget_monthly_usd, COALESCE(budget_action, 'alert')
         FROM connections WHERE serve_enabled = 1",
    ) {
        if let Ok(rows) = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, Option<f64>>(8)?,
                r.get::<_, Option<f64>>(9)?,
                r.get::<_, String>(10)?,
            ))
        }) {
            for (id, slug, pool_slug, platform, kind, default_model, models_json, billing_mode, daily_usd, monthly_usd, action) in rows.flatten() {
                if let Some(parsed) = models_json.as_deref().and_then(|t| serde_json::from_str::<Vec<String>>(t).ok()) {
                    snap.models_json_by_conn.insert(id.clone(), parsed);
                }
                let mut models = connection_models(
                    conn,
                    &id,
                    &platform,
                    &kind,
                    default_model,
                    models_json.as_deref(),
                );
                let eff_pool = pool_slug
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| slug.as_deref().map(str::trim).filter(|s| !s.is_empty()))
                    .unwrap_or("");
                if let Some(cfg) = snap.pool_configs.get(eff_pool) {
                    models.retain(|m| !cfg.disabled_models.contains(m));
                    for manual in &cfg.manual_models {
                        if !cfg.disabled_models.contains(manual) && !models.contains(manual) {
                            models.push(manual.clone());
                        }
                    }
                }
                for m in &models {
                    if let Some(over) = lookup_model_override(&platform, m) {
                        snap.model_overrides
                            .insert((platform.clone(), m.to_ascii_lowercase()), over);
                    }
                }
                snap.aligned_models.insert(id.clone(), models);

                if action == "block"
                    && (daily_usd.is_some() || monthly_usd.is_some())
                    && crate::pricing::BillingMode::resolve(&billing_mode, &kind)
                        != crate::pricing::BillingMode::Free
                {
                    snap.blocking_budget_conns.insert(id);
                }
            }
        }
    }

    snap.catalog = crate::gateway::catalog::list(conn).unwrap_or_default();
    if needs_recovery {
        for item in &mut snap.catalog {
            if item.status == "exhausted" {
                item.status = "connected".into();
            }
        }
    }
    for item in &snap.catalog {
        if let Some(platform) = item.platform.as_deref() {
            if let Some(over) = lookup_model_override(platform, &item.model) {
                snap.model_overrides
                    .insert((platform.to_string(), item.model.to_ascii_lowercase()), over);
            }
        }
    }
    needs_recovery
}

fn load_snapshot_routing_and_profiles(conn: &Connection, snap: &mut GatewaySnapshot) {
    // 3) 路由分组、用量计数、历史 slug、Profile
    snap.routing_groups_list = list_routing_groups(conn).unwrap_or_default();
    for g in &snap.routing_groups_list {
        snap.routing_groups.insert(g.slug.clone(), g.clone());
    }

    if let Ok(mut stmt) = conn.prepare(
        "SELECT source, COUNT(*) FROM gateway_route_log WHERE source IS NOT NULL AND result = 'ok' GROUP BY source",
    ) {
        if let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))) {
            for (source, count) in rows.flatten() {
                snap.member_usage.insert(source, count);
            }
        }
    }

    if let Ok(mut stmt) = conn.prepare(
        "SELECT h.slug, c.slug, c.name FROM slug_history h LEFT JOIN connections c ON c.id = h.connection_id ORDER BY h.retired_ms DESC",
    ) {
        if let Ok(rows) = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        }) {
            for (old_slug, current_slug, conn_name) in rows.flatten() {
                snap.slug_history.entry(old_slug.clone()).or_insert_with(|| {
                    match (current_slug, conn_name) {
                        (Some(current), Some(name)) => format!(
                            "没有名为「{old_slug}」的来源；它现在叫「{current}」（{name}），请改用「{current}/…」"
                        ),
                        _ => format!("来源「{old_slug}」已删除，请重新添加或在模型入口选择其他来源"),
                    }
                });
            }
        }
    }

    snap.active_profile = active_readonly(conn);
    snap.profiles = list_readonly(conn).unwrap_or_default();
}

fn load_snapshot_mcp_hub(conn: &Connection, snap: &mut GatewaySnapshot) {
    // 4) MCP Hub 汇聚目标
    if let Ok(servers) = list_mcp_servers(conn) {
        snap.mcp_servers = servers
            .into_iter()
            .filter(|s| s.enabled && s.hub_mode == "auto")
            .collect();
    }
    if let Ok(mut stmt) = conn.prepare(
        "SELECT server, agent, scope, project_dir FROM mcp_targets ORDER BY server, agent, scope, project_dir",
    ) {
        if let Ok(rows) = stmt.query_map([], |r| {
            Ok(TargetRow {
                server: r.get(0)?,
                agent: r.get(1)?,
                scope: r.get::<_, Option<String>>(2)?.unwrap_or_else(|| "global".into()),
                project_dir: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
            })
        }) {
            for row in rows.flatten() {
                snap.mcp_targets
                    .entry(row.server.clone())
                    .or_default()
                    .push(row);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_backed_runtime_state_reads_without_db_lock_and_tracks_data_version() {
        let dir = std::env::temp_dir().join(format!(
            "jolu-rt-state-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("jolu.db");
        let conn = crate::db::open(&path).unwrap();
        conn.execute(
            "INSERT INTO connections(id,platform,kind,name,secret,base_url,protocol,status,serve_enabled,created_ms,slug,models_json)
             VALUES('c1','custom','api','One','tok','https://one.test','openai','connected',1,1,'one','[\"m1\"]')",
            [],
        )
        .unwrap();
        let db = Arc::new(Mutex::new(conn));
        let rt = GatewayRuntimeState::from_db(&db);
        assert!(rt.is_file_backed());

        let snap1 = rt.snapshot(&db);
        assert_eq!(snap1.pool.len(), 1);
        assert_eq!(snap1.catalog.len(), 1);

        // 持锁修改：即使主连接锁一直被占着，reader 也能在无锁路径读到新版本（提交后）
        {
            let guard = db.lock().unwrap();
            guard
                .execute(
                    "INSERT INTO connections(id,platform,kind,name,secret,base_url,protocol,status,serve_enabled,created_ms,slug,models_json)
                     VALUES('c2','custom','api','Two','tok2','https://two.test','openai','connected',1,2,'two','[\"m2\"]')",
                    [],
                )
                .unwrap();
        }
        let held = db.lock().unwrap();
        let snap2 = rt.snapshot(&db);
        assert_eq!(snap2.pool.len(), 2, "提交后 PRAGMA data_version 推进，持主锁也能无锁读取新快照");
        assert_eq!(snap2.catalog.len(), 2);
        drop(held);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
