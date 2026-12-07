//! 订阅授权只能来自选中的连接。明文仅在后端短暂持有。
use rusqlite::Connection;
use serde_json::Value;

pub(crate) struct BoundAuth {
    pub secret: String,
    pub bundle: Value,
}

/// 只保存上游真实提供的数字；不保存 prompt、回答正文或凭据。
pub(crate) fn record_usage(deps: &std::sync::Arc<crate::proxy::ProxyDeps>, entry: &super::route::PoolEntry, response: &Value, elapsed_ms: i64) {
    record_usage_with_timing(deps, entry, response, elapsed_ms, None);
}

pub(crate) fn record_usage_with_timing(
    deps: &std::sync::Arc<crate::proxy::ProxyDeps>,
    entry: &super::route::PoolEntry,
    response: &Value,
    elapsed_ms: i64,
    first_token_ms: Option<i64>,
) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let now = chrono::Utc::now();
    let id = response.get("id").and_then(Value::as_str).map(str::to_owned)
        .unwrap_or_else(|| format!("{}-{}", now.timestamp_micros(), SEQUENCE.fetch_add(1, Ordering::Relaxed)));
    let usage = &response["usage"];
    let n = |key: &str| usage.get(key).and_then(Value::as_i64).filter(|v| *v >= 0);
    let cached = if matches!(entry.platform.as_str(), "codex" | "opencode") {
        usage.pointer("/input_tokens_details/cached_tokens").and_then(Value::as_i64).filter(|v| *v >= 0)
    } else { n("cache_read_input_tokens") };
    let total = n("total_tokens").or_else(|| {
        let base = n("input_tokens")?.checked_add(n("output_tokens")?)?;
        if matches!(entry.platform.as_str(), "codex" | "opencode") { Some(base) }
        else { base.checked_add(cached?)?.checked_add(n("cache_creation_input_tokens")?) }
    });
    let record = crate::db::RequestRecord {
        platform: entry.platform.clone(), source: "gateway-subscription".into(),
        dedup_key: format!("{}:{}:{id}",entry.connection_id.len(), entry.connection_id), session_id: None,
        // 归日用请求**开始**时间（now − 耗时），与原生记录（ZCode 等取开始时间）和路由概览按首次尝试归日一致；
        // 以前取结束时间，23:59 开始、00:01 结束的请求两边归到不同的日（P4 审计 D14）
        ts: now.timestamp_millis() - elapsed_ms.max(0), model: response.get("model").and_then(Value::as_str).map(str::to_owned),
        input_tokens: n("input_tokens"), output_tokens: n("output_tokens"), cache_read_tokens: cached,
        cache_write_tokens: n("cache_creation_input_tokens"), total_tokens: total, effort: None,
    };
    let saved = deps.db.lock().map_err(|_| ()).and_then(|mut conn| {
        crate::db::insert_gateway_record_with_timing(&mut conn, &record, &entry.connection_id, elapsed_ms, first_token_ms).map_err(|_| ())
    });
    if saved.is_err() { eprintln!("[网关] 订阅调用已完成，但本次用量记录保存失败"); }
}

/// 给不自己记账的订阅适配器（Grok、WorkBuddy、ZCode、Croli）套一层：响应流读完（或客户端断开）时
/// 从流里读出用量写进 `requests`。只认上游给出的数字（`budget::UsageMeter`），读不到就不记——
/// 不按字数估算，未知与零要分开。
///
/// 为什么不在各适配器里分别解析：几家回的格式各不相同（Chat 流、Responses、转回 Anthropic 后的流），
/// 计量器已经认这几种，套在响应外层一处就够。
pub(crate) fn record_usage_on_end(
    deps: std::sync::Arc<crate::proxy::ProxyDeps>,
    entry: super::route::PoolEntry,
    requested_model: String,
    upstream_model: Option<String>,
    started: std::time::Instant,
    response: axum::response::Response,
) -> axum::response::Response {
    if !response.status().is_success() {
        return response;
    }
    let (parts, body) = response.into_parts();
    let stream = UsageRecorder {
        inner: body.into_data_stream(),
        meter: Default::default(),
        first_token_ms: None,
        head: Vec::new(),
        pending: Some(Pending { deps, entry, requested_model, upstream_model, started }),
    };
    axum::response::Response::from_parts(parts, axum::body::Body::from_stream(stream))
}

struct Pending {
    deps: std::sync::Arc<crate::proxy::ProxyDeps>,
    entry: super::route::PoolEntry,
    requested_model: String,
    upstream_model: Option<String>,
    started: std::time::Instant,
}

/// 一次订阅调用从响应流里读到的用量。输入含缓存读写（计量器按上游额度口径合并）。
pub(crate) struct MeteredUsage {
    pub input: Option<i64>,
    pub output: Option<i64>,
    pub cache_read: Option<i64>,
    pub cache_write: Option<i64>,
    pub elapsed_ms: i64,
    pub first_token_ms: Option<i64>,
    /// 调用方看到的消息 / 响应 ID（Claude Code 的 `msg_…`、Codex 的 `resp_…`），本机日志按它去重
    pub caller_key: Option<String>,
    pub served_model: Option<String>,
}

struct UsageRecorder {
    inner: axum::body::BodyDataStream,
    meter: super::budget::UsageMeter,
    first_token_ms: Option<i64>,
    head: Vec<u8>,
    pending: Option<Pending>,
}

impl UsageRecorder {
    fn settle(&mut self) {
        let Some(pending) = self.pending.take() else { return };
        self.meter.finish();
        let (input, output) = self.meter.parts();
        if input.is_none() && output.is_none() {
            return;
        }
        let usage = MeteredUsage {
            input,
            output,
            cache_read: self.meter.cache_read(),
            cache_write: self.meter.cache_write(),
            elapsed_ms: pending.started.elapsed().as_millis() as i64,
            first_token_ms: self.first_token_ms,
            caller_key: crate::proxy::extract_dedup_key(crate::proxy_config::ProxyPlatform::Claude, &self.head),
            served_model: crate::proxy::extract_served_model(&self.head),
        };
        record_metered_usage(&pending.deps, &pending.entry, &pending.requested_model, pending.upstream_model.as_deref(), &usage);
    }
}

/// 订阅调用的用量入库。
///
/// 调用方是 Claude Code / Codex 这类本机有日志的工具时，同一次调用会被采集器再记一行；
/// 那一行已存在就只把它归到所选账号，不另记。还没入库时先记网关行，等本机日志入库后
/// 由 [`flush_superseded`] 把网关行换成带账号归属的本机行，避免同一请求算两次。
pub(crate) fn record_metered_usage(
    deps: &std::sync::Arc<crate::proxy::ProxyDeps>,
    entry: &super::route::PoolEntry,
    requested_model: &str,
    upstream_model: Option<&str>,
    usage: &MeteredUsage,
) {
    let upstream = upstream_model
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_string)
        .or_else(|| super::route::split_model_id(requested_model).map(|(_, model)| model.to_string()));
    let served = usage.served_model.as_deref();
    let Ok(mut conn) = deps.db.lock() else {
        eprintln!("[网关] 订阅调用已完成，但数据库不可用，本次用量未保存");
        return;
    };
    if let Some(key) = usage.caller_key.as_deref() {
        let applied = crate::db::apply_proxy_timing_with_models(
            &conn,
            key,
            usage.first_token_ms,
            usage.elapsed_ms,
            200,
            Some(&entry.connection_id),
            upstream.as_deref(),
            served,
        )
        .unwrap_or(0);
        if applied > 0 {
            return;
        }
    }
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let now = chrono::Utc::now();
    let id = usage
        .caller_key
        .clone()
        .unwrap_or_else(|| format!("{}-{}", now.timestamp_micros(), SEQUENCE.fetch_add(1, Ordering::Relaxed)));
    let dedup_key = format!("{}:{}:{id}", entry.connection_id.len(), entry.connection_id);
    // 计量器的输入已含缓存读写；上游报了缓存命中才能拆出新增输入，没报时整段输入按新增计（上界），缓存保持未知
    let semantics = if usage.cache_read.is_some() { "includes_cache" } else { "excludes_cache" };
    let total = usage.input.zip(usage.output).map(|(input, output)| input + output);
    let record = crate::db::RequestRecord {
        platform: entry.platform.clone(),
        source: GATEWAY_SOURCE.into(),
        dedup_key: dedup_key.clone(),
        session_id: None,
        ts: now.timestamp_millis() - usage.elapsed_ms.max(0),
        model: Some(requested_model.to_string()).filter(|m| !m.trim().is_empty()),
        input_tokens: usage.input,
        output_tokens: usage.output,
        cache_read_tokens: usage.cache_read,
        cache_write_tokens: usage.cache_write,
        total_tokens: total,
        effort: None,
    };
    let saved = crate::db::insert_gateway_usage(
        &mut conn,
        &record,
        &crate::db::GatewayUsageExtra {
            connection_id: &entry.connection_id,
            duration_ms: usage.elapsed_ms,
            first_token_ms: usage.first_token_ms,
            input_semantics: semantics,
            upstream_model: upstream.as_deref(),
            served_model: served,
        },
    );
    if saved.is_err() {
        eprintln!("[网关] 订阅调用已完成，但本次用量记录保存失败");
        return;
    }
    drop(conn);
    if let Some(key) = usage.caller_key.as_deref() {
        crate::proxy::queue_pending_timing_with_models(
            key,
            usage.first_token_ms.unwrap_or(-1),
            usage.elapsed_ms,
            200,
            Some(&entry.connection_id),
            upstream.as_deref(),
            served,
        );
        if let Ok(mut queue) = SUPERSEDED.lock() {
            queue.push((key.to_string(), dedup_key, chrono::Utc::now().timestamp_millis()));
        }
    }
}

const GATEWAY_SOURCE: &str = "gateway-subscription";

/// 待替换的网关行：(调用方消息 ID, 网关行去重键, 入队时刻)。本机日志 10 分钟内没出现就保留网关行。
static SUPERSEDED: std::sync::LazyLock<std::sync::Mutex<Vec<(String, String, i64)>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(Vec::new()));

/// 采集扫描之后调用：本机日志已记下同一调用时删掉网关临时行，只留带账号归属的本机行。
pub(crate) fn flush_superseded(conn: &Connection) {
    let Ok(mut queue) = SUPERSEDED.lock() else { return };
    if queue.is_empty() {
        return;
    }
    let cutoff = chrono::Utc::now().timestamp_millis() - crate::proxy::PENDING_TTL_MS;
    queue.retain(|(caller_key, gateway_key, created)| {
        match crate::db::supersede_gateway_row(conn, GATEWAY_SOURCE, caller_key, gateway_key) {
            Ok(true) => false,
            Ok(false) => *created >= cutoff,
            Err(_) => *created >= cutoff,
        }
    });
}

impl futures_util::Stream for UsageRecorder {
    type Item = Result<axum::body::Bytes, axum::Error>;
    fn poll_next(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Option<Self::Item>> {
        let polled = std::pin::Pin::new(&mut self.inner).poll_next(cx);
        match &polled {
            std::task::Poll::Ready(Some(Ok(chunk))) => {
                if !chunk.is_empty() && self.first_token_ms.is_none() {
                    if let Some(pending) = self.pending.as_ref() {
                        self.first_token_ms = Some(pending.started.elapsed().as_millis() as i64);
                    }
                }
                if self.head.len() < crate::proxy::HEAD_CAP {
                    let room = crate::proxy::HEAD_CAP - self.head.len();
                    self.head.extend_from_slice(&chunk[..chunk.len().min(room)]);
                }
                let chunk = chunk.clone();
                self.meter.feed(&chunk);
            }
            std::task::Poll::Ready(None) => self.settle(),
            _ => {}
        }
        polled
    }
}

impl Drop for UsageRecorder {
    fn drop(&mut self) {
        self.settle();
    }
}

#[derive(serde::Serialize)]
pub(crate) struct Capability {
    pub connection_id: String,
    pub can_serve: bool,
    pub state: &'static str,
    pub reason: String,
}

pub(crate) fn capability(conn: &Connection, id: &str) -> Capability {
    let mut result = Capability {
        connection_id: id.into(),
        can_serve: false,
        state: "unsupported",
        reason: "暂未支持模型转发".into(),
    };
    let row: Result<(String, String), _> = conn.query_row(
        "SELECT platform,kind FROM connections WHERE id=?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    );
    let Ok((platform, kind)) = row else {
        result.reason = "账号不存在，请刷新".into();
        return result;
    };
    if kind == "api" {
        result.can_serve = true;
        result.state = "ready";
        result.reason = "可通过 API 接入".into();
        return result;
    }
    if matches!(platform.as_str(), "grok" | "gemini" | "workbuddy" | "zcode" | "qoder" | "trae" | "croli" | "mimo" | "minimax" | "codearts" | "antigravity") {
        let bound = match platform.as_str() {
            "grok" => super::adapter::grok::bound(conn,id).map(|_|()),
            "workbuddy" => super::adapter::workbuddy::bound(conn,id).map(|_|()),
            // zcode 的判定与转发走同一套凭据顺序：本机 Coding Plan 凭据优先，
            // 只看浏览器授权会把本机来源镜像误报成「需要重新登录」（登录与额度都正常）
            "zcode" => super::adapter::zcode::serve_capability(conn,id).map(|_|()),
            "qoder" => super::adapter::qoder::bound(conn,id).map(|_|()),
            "trae" => super::adapter::trae::bound(conn,id).map(|_|()),
            "croli" => super::adapter::croli::bound(conn,id).map(|_|()),
            "mimo" => super::adapter::mimo::bound(conn,id).map(|_|()),
            "minimax" => super::adapter::minimax::bound(conn,id).map(|_|()),
            "codearts" => super::adapter::codearts::bound(conn,id).map(|_|()),
            "antigravity" => super::adapter::antigravity::bound(conn,id).map(|_|()),
            _ => super::adapter::gemini_subscription::bound(conn,id).map(|_|()),
        };
        match bound {
            Ok(_) => { result.can_serve = true; result.state = "ready"; result.reason = match platform.as_str() {
                "grok" => "支持 API 调用 · Chat / Responses，真实账号待验收",
                "workbuddy" => "支持 API 调用 · Chat，真实账号待验收",
                "zcode" => "支持 API 调用 · 个人 Coding Plan / Messages，真实账号待验收",
                "qoder" => "已接入隔离 CLI · Chat 非流式文本 / auto，真实账号待验收",
                "trae" => "已接入账号目录 · Chat / Messages 流式与工具转换；真实账号待验收",
                "croli" => "支持 API 调用 · 独立网关 Key 与 P-256 设备签名直连",
                "mimo" => "支持 API 调用 · 小米 MiMo 账号 Cookie 转发（含 Token Plan 自动回退），真实账号待验收",
                "minimax" => "支持 API 调用 · MiniMax Code 原生 Anthropic Messages 转发，真实账号待验收",
                "codearts" => "支持 API 调用 · 华为云码道 SDK-HMAC-SHA256 流式转发与免费权益支持",
                "antigravity" => "支持 API 调用 · 经本机 agy 的 ACP 常驻桥转发；每轮约 19k 输入 token 计入 Antigravity 额度，工具调用一律拒绝",
                _ => "支持 API 调用 · Gemini 非流式 generateContent，真实账号待验收",
            }.into(); }
            Err(reason) => { result.state = "needs_auth"; result.reason = reason; }
        }
        return result;
    }
    if !matches!(platform.as_str(), "claude" | "codex" | "opencode") {
        result.reason = "暂未支持订阅转发；已保存登录不代表可以调用模型".into();
        return result;
    }
    match load(conn, id, &platform) {
        Ok(_) => {
            result.can_serve = true;
            result.state = "ready";
            result.reason = if platform == "claude" {
                "支持 API 调用 · Messages 非流式文本"
            } else {
                "支持 API 调用 · Chat / Responses"
            }
            .into();
        }
        Err(reason) => {
            result.state = "needs_auth";
            result.reason = reason;
        }
    }
    result
}

pub(crate) fn capabilities(conn: &Connection) -> Result<Vec<Capability>, String> {
    let mut statement = conn
        .prepare("SELECT id FROM connections ORDER BY created_ms")
        .map_err(|_| "无法读取来源能力")?;
    let ids = statement
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|_| "无法读取来源能力")?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "无法读取来源能力")?;
    Ok(ids.iter().map(|id| capability(conn, id)).collect())
}

pub(crate) fn load(conn: &Connection, id: &str, platform: &str) -> Result<BoundAuth, String> {
    let secret: Option<String> = conn
        .query_row(
            "SELECT secret FROM connections WHERE id=?1 AND platform=?2 AND kind='auth'",
            [id, platform],
            |r| r.get(0),
        )
        .map_err(|_| "所选订阅账号不存在，请刷新来源列表")?;
    let secret = secret
        .filter(|v| !v.is_empty())
        .ok_or("所选账号缺少授权，请重新登录并保存")?;
    let (bundle, token) = if crate::provider_browser_auth::is_browser(Some(&secret)) {
        match crate::provider_browser_auth::load(id, platform, &secret)? {
            crate::provider_browser_auth::Credential::Cli { session } => {
                let pointer = if platform == "claude" { "/claudeAiOauth/accessToken" } else { "/tokens/access_token" };
                let token = session.credentials.pointer(pointer).and_then(Value::as_str).ok_or("所选账号缺少模型调用凭据")?.to_owned();
                (session.credentials, token)
            }
            _ => return Err("该订阅需要对应平台的模型适配器".into()),
        }
    } else {
        (crate::auth_snapshot::load(conn, id, &secret)?
            .ok_or("所选账号缺少完整授权，请在账号管理中重新登录并保存；不会使用其他账号代替")?, secret.clone())
    };
    let valid = match platform {
        "codex" | "opencode" => crate::auth_snapshot::same_codex_identity(&bundle, &bundle, &token),
        "claude" => crate::claude_auth::complete(&bundle, &token).is_some(),
        _ => false,
    };
    if !valid {
        return Err("所选账号的授权身份无法确认，请重新登录并保存".into());
    }
    Ok(BoundAuth { secret, bundle })
}

/// 同一账号刷新串行化；固定数量的锁避免请求驱动的无界注册表。
pub(crate) async fn lock(id: &str) -> tokio::sync::MutexGuard<'static, ()> {
    use std::hash::{Hash, Hasher};
    static LOCKS: std::sync::LazyLock<Vec<tokio::sync::Mutex<()>>> =
        std::sync::LazyLock::new(|| (0..64).map(|_| tokio::sync::Mutex::new(())).collect());
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    id.hash(&mut hash);
    LOCKS[hash.finish() as usize % LOCKS.len()].lock().await
}

/// 校验身份 + 比较旧凭据 + 原子更新；并发重新登录不会被迟到的刷新覆盖。
pub(crate) fn save_refresh(
    conn: &Connection,
    id: &str,
    platform: &str,
    old: &BoundAuth,
    next: &Value,
) -> Result<(), String> {
    let token = match platform {
        "codex" | "opencode" => next.pointer("/tokens/access_token"),
        "claude" => next.pointer("/claudeAiOauth/accessToken"),
        _ => None,
    }
    .and_then(Value::as_str)
    .ok_or("刷新后的授权不完整")?;
    let same = match platform {
        "codex" | "opencode" => crate::auth_snapshot::same_codex_identity(&old.bundle, next, token),
        "claude" => {
            crate::claude_auth::complete(next, token).is_some()
                && crate::claude_auth::identity(next) == crate::claude_auth::identity(&old.bundle)
        }
        _ => false,
    };
    if !same {
        return Err("刷新后的账号身份发生变化，已停止转发，请重新登录".into());
    }
    conn.execute_batch("SAVEPOINT jolu_gateway_auth")
        .map_err(|_| "无法保存订阅授权")?;
    let result = (|| {
        if crate::provider_browser_auth::is_browser(Some(&old.secret)) {
            let mut credential = crate::provider_browser_auth::load(id, platform, &old.secret)?;
            let crate::provider_browser_auth::Credential::Cli { session } = &mut credential else { return Err("授权类型不匹配".into()); };
            session.credentials = next.clone();
            crate::provider_browser_auth::refresh_bound(conn, id, platform, &old.secret, &credential)?;
            crate::connections::refresh_account_fp(conn, id).map_err(|_| "无法更新账号标识")?;
            return Ok(());
        }
        let changed = conn.execute("UPDATE connections SET secret=?3,masked=?4 WHERE id=?1 AND platform=?2 AND kind='auth' AND secret=?5", rusqlite::params![id,platform,token,crate::connections::mask(token),old.secret])
            .map_err(|_| "无法更新订阅授权")?;
        if changed != 1 {
            return Err("账号授权已被更新，请重试；旧请求不会覆盖新登录".to_string());
        }
        crate::auth_snapshot::save(conn, id, next)?;
        crate::connections::refresh_account_fp(conn, id).map_err(|_| "无法更新账号标识")?;
        Ok(())
    })();
    if result.is_err() {
        conn.execute_batch("ROLLBACK TO jolu_gateway_auth; RELEASE jolu_gateway_auth")
            .map_err(|_| "订阅授权保存失败且无法回滚")?;
    } else {
        conn.execute_batch("RELEASE jolu_gateway_auth")
            .map_err(|_| "无法完成订阅授权保存")?;
    }
    result
}


/// 订阅适配器共用的连接密文与模型目录缓存访问仓库，收口散落在各订阅平台里的重复 SQL。
pub(crate) struct ConnectionSecretStore;

impl ConnectionSecretStore {
    pub(crate) fn auth_secret(
        conn: &Connection,
        id: &str,
        platform: &str,
        missing_err: &str,
    ) -> Result<String, String> {
        conn.query_row(
            "SELECT secret FROM connections WHERE id=?1 AND platform=?2 AND kind='auth'",
            [id, platform],
            |r| r.get::<_, String>(0),
        )
        .map_err(|_| missing_err.to_string())
    }

    pub(crate) fn secret_and_models_json(
        conn: &Connection,
        id: &str,
        platform: &str,
    ) -> Option<(String, String)> {
        conn.query_row(
            "SELECT secret, models_json FROM connections WHERE id=?1 AND platform=?2 AND kind='auth'",
            [id, platform],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok()
    }

    pub(crate) fn save_models_json_if_secret(
        conn: &Connection,
        id: &str,
        platform: &str,
        sealed: &str,
        models_json: &str,
        write_err: &str,
        stale_err: &str,
    ) -> Result<(), String> {
        let changed = conn
            .execute(
                "UPDATE connections SET models_json=?4 WHERE id=?1 AND platform=?2 AND kind='auth' AND secret=?3",
                rusqlite::params![id, platform, sealed, models_json],
            )
            .map_err(|_| write_err.to_string())?;
        if changed != 1 {
            return Err(stale_err.to_string());
        }
        Ok(())
    }
}

#[cfg(all(test, windows))]
pub(crate) mod tests {
    use super::*;

    fn workbuddy_entry() -> crate::gateway::route::PoolEntry {
        crate::gateway::route::PoolEntry {
            connection_id: "c-wb".into(), slug: "wb".into(), name: "WorkBuddy".into(), platform: "workbuddy".into(),
            kind: "auth".into(), protocol: "openai".into(), base_url: None, secret: None, account_fp: None, model: None,
            status: "connected".into(), unredacted: false,
        }
    }

    #[tokio::test]
    async fn streamed_usage_is_recorded_once_the_body_is_read_and_unknown_usage_is_not_invented() {
        let deps = crate::proxy::test_support::bare_deps();
        let chat_stream = "data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}

data: {\"choices\":[],\"usage\":{\"prompt_tokens\":120,\"completion_tokens\":30}}

data: [DONE]

";
        let response = axum::response::Response::new(axum::body::Body::from(chat_stream));
        let wrapped = super::record_usage_on_end(deps.clone(), workbuddy_entry(), "wb/deepseek-v4.1-flash".into(), None, std::time::Instant::now(), response);
        let text = axum::body::to_bytes(wrapped.into_body(), 1 << 20).await.unwrap();
        assert!(text.ends_with(b"[DONE]

"), "正文原样透传");
        let rows: Vec<(String, Option<i64>, Option<i64>, Option<i64>, Option<String>, Option<String>, String)> = {
            let conn = deps.db.lock().unwrap();
            let mut stmt = conn.prepare("SELECT platform, input_tokens, output_tokens, total_tokens, model, upstream_model, input_semantics FROM requests").unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))).unwrap().map(Result::unwrap).collect()
        };
        assert_eq!(rows, vec![(
            "workbuddy".to_string(), Some(120), Some(30), Some(150),
            Some("wb/deepseek-v4.1-flash".to_string()), Some("deepseek-v4.1-flash".to_string()),
            "excludes_cache".to_string(),
        )], "上游没报缓存命中：输入口径写明，不留 unknown；实际模型去掉来源前缀");
        // 流里没有用量：不记，不编
        let silent = axum::response::Response::new(axum::body::Body::from("data: {\"choices\":[]}

"));
        let wrapped = super::record_usage_on_end(deps.clone(), workbuddy_entry(), "wb/x".into(), None, std::time::Instant::now(), silent);
        let _ = axum::body::to_bytes(wrapped.into_body(), 1 << 20).await.unwrap();
        let count: i64 = deps.db.lock().unwrap().query_row("SELECT COUNT(*) FROM requests", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 1);
    }

    /// Claude Code 经网关走订阅：本机日志随后也记同一调用，网关临时行要被替换，账号归到本机行上。
    #[tokio::test]
    async fn caller_logged_requests_are_not_counted_twice() {
        let deps = crate::proxy::test_support::bare_deps();
        let anthropic_stream = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_dup_1\",\"model\":\"claude-opus-5.5\",\"usage\":{\"input_tokens\":100,\"cache_read_input_tokens\":900,\"output_tokens\":1}}}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":40}}\n\n";
        let response = axum::response::Response::new(axum::body::Body::from(anthropic_stream));
        let wrapped = super::record_usage_on_end(deps.clone(), workbuddy_entry(), "wb/claude-opus-5.5".into(), None, std::time::Instant::now(), response);
        let _ = axum::body::to_bytes(wrapped.into_body(), 1 << 20).await.unwrap();
        {
            let conn = deps.db.lock().unwrap();
            let (semantics, input, cache): (String, i64, i64) = conn
                .query_row("SELECT input_semantics, input_tokens, cache_read_tokens FROM requests WHERE source='gateway-subscription'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap();
            assert_eq!((semantics.as_str(), input, cache), ("includes_cache", 1000, 900));
            conn.execute(
                "INSERT INTO requests(platform, source, dedup_key, ts, model, input_tokens, output_tokens, total_tokens, input_known, output_known, total_known)
                 VALUES('claude', 'local-session', 'msg_dup_1', 1, 'wb/claude-opus-5.5', 100, 40, 1040, 1, 1, 1)",
                [],
            )
            .unwrap();
            crate::proxy::flush_pending(&conn);
            super::flush_superseded(&conn);
            let rows: Vec<(String, Option<String>)> = conn
                .prepare("SELECT source, connection_id FROM requests ORDER BY id")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            assert_eq!(rows, vec![("local-session".to_string(), Some("c-wb".to_string()))], "只留本机行并归到所选账号");
        }
        // 本机行先到：直接归账，不另记网关行
        let second = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_dup_2\",\"usage\":{\"input_tokens\":5,\"output_tokens\":1}}}\n\n";
        deps.db.lock().unwrap().execute(
            "INSERT INTO requests(platform, source, dedup_key, ts, input_tokens, output_tokens, total_tokens, input_known, output_known, total_known)
             VALUES('claude', 'local-session', 'msg_dup_2', 2, 5, 1, 6, 1, 1, 1)",
            [],
        ).unwrap();
        let wrapped = super::record_usage_on_end(deps.clone(), workbuddy_entry(), "wb/m".into(), None, std::time::Instant::now(), axum::response::Response::new(axum::body::Body::from(second)));
        let _ = axum::body::to_bytes(wrapped.into_body(), 1 << 20).await.unwrap();
        let conn = deps.db.lock().unwrap();
        let gateway: i64 = conn.query_row("SELECT COUNT(*) FROM requests WHERE source='gateway-subscription'", [], |r| r.get(0)).unwrap();
        let attributed: Option<String> = conn.query_row("SELECT connection_id FROM requests WHERE dedup_key='msg_dup_2'", [], |r| r.get(0)).unwrap();
        assert_eq!((gateway, attributed.as_deref()), (0, Some("c-wb")));
    }
    use base64::Engine;

    pub(crate) fn codex_bundle(token: &str, account: &str) -> Value {
        let claims = serde_json::json!({"https://api.openai.com/auth":{"chatgpt_account_id":account,"chatgpt_user_id":format!("user-{account}")}});
        let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims.to_string());
        serde_json::json!({"tokens":{"access_token":token,"refresh_token":format!("refresh-{account}"),"account_id":account,"id_token":format!("h.{encoded}.s")},"last_refresh":chrono::Utc::now().to_rfc3339()})
    }

    pub(crate) fn claude_bundle(token: &str, account: &str) -> Value {
        serde_json::json!({"type":"claude_oauth_v1","claudeAiOauth":{"accessToken":token,"refreshToken":"fixture-refresh","expiresAt":4102444800000i64,"scopes":["user:profile"]},"oauthAccount":{"accountUuid":account,"organizationUuid":"org"},"verifiedIdentity":{"accountUuid":account,"organizationUuid":"org"}})
    }

    pub(crate) fn insert(conn: &Connection, id: &str, platform: &str, token: &str, bundle: &Value) {
        conn.execute("INSERT INTO connections(id,platform,kind,name,secret,created_ms,slug) VALUES(?1,?2,'auth',?1,?3,1,?1)", rusqlite::params![id,platform,token]).unwrap();
        crate::auth_snapshot::save(conn, id, bundle).unwrap();
    }

    #[test]
    fn sealed_cli_accounts_refresh_without_changing_storage_or_neighbours() {
        let deps = crate::proxy::test_support::bare_deps();
        let conn = deps.db.lock().unwrap();
        for platform in ["codex", "opencode", "claude"] {
            let make = if platform == "claude" { claude_bundle } else { codex_bundle };
            let mut originals = Vec::new();
            for suffix in ["a", "b"] {
                let id = format!("{platform}-{suffix}");
                let credential = crate::provider_browser_auth::Credential::Cli { session: crate::cli_browser_auth::Session {
                    platform: platform.into(), credentials: make(suffix, suffix), account: Some(format!("{suffix}@example.invalid")),
                }};
                let sealed = crate::provider_browser_auth::seal(&id, &credential).unwrap();
                conn.execute("INSERT INTO connections(id,platform,kind,name,secret,created_ms,slug) VALUES(?1,?2,'auth',?1,?3,1,?1)", rusqlite::params![id,platform,sealed]).unwrap();
                originals.push((id,sealed));
            }
            let (a, _) = &originals[0];
            let (b, b_secret) = &originals[1];
            let old = load(&conn, a, platform).unwrap();
            assert!(save_refresh(&conn, a, platform, &old, &make("wrong", "b")).is_err());
            let next = make("new", "a");
            save_refresh(&conn, a, platform, &old, &next).unwrap();
            let updated = load(&conn, a, platform).unwrap();
            assert!(crate::provider_browser_auth::is_browser(Some(&updated.secret)));
            assert_eq!(updated.bundle, next);
            assert_eq!(load(&conn, b, platform).unwrap().secret, *b_secret);
            assert!(save_refresh(&conn, a, platform, &old, &make("late", "a")).is_err());
            assert!(crate::provider_browser_auth::load(b, platform, &updated.secret).is_err());
        }
    }

    #[test]
    fn selected_account_has_its_own_complete_auth_and_never_falls_back() {
        let deps = crate::proxy::test_support::bare_deps();
        let conn = deps.db.lock().unwrap();
        insert(
            &conn,
            "a",
            "codex",
            "token-a",
            &codex_bundle("token-a", "account-a"),
        );
        insert(
            &conn,
            "b",
            "codex",
            "token-b",
            &codex_bundle("token-b", "account-b"),
        );
        let auth = load(&conn, "a", "codex").unwrap();
        assert_eq!(auth.secret, "token-a");
        assert_eq!(auth.bundle["tokens"]["account_id"], "account-a");
        assert!(load(&conn, "a", "claude").is_err());
        conn.execute("DELETE FROM auth_snapshots WHERE connection_id='a'", [])
            .unwrap();
        assert!(load(&conn, "a", "codex").is_err());
        assert_eq!(load(&conn, "b", "codex").unwrap().secret, "token-b");
        assert!(load(&conn, "missing", "codex").is_err());
    }

    #[test]
    fn refresh_is_scoped_atomic_and_rejects_identity_or_concurrent_changes() {
        let deps = crate::proxy::test_support::bare_deps();
        let conn = deps.db.lock().unwrap();
        for platform in ["claude", "codex"] {
            let make = if platform == "claude" {
                claude_bundle
            } else {
                codex_bundle
            };
            let a = format!("{platform}-a");
            let b = format!("{platform}-b");
            insert(&conn, &a, platform, "a-old", &make("a-old", "account-a"));
            insert(&conn, &b, platform, "b-old", &make("b-old", "account-b"));
            let old = load(&conn, &a, platform).unwrap();
            assert!(save_refresh(&conn, &a, platform, &old, &make("wrong", "account-b")).is_err());
            assert_eq!(load(&conn, &a, platform).unwrap().secret, "a-old");
            save_refresh(&conn, &a, platform, &old, &make("a-new", "account-a")).unwrap();
            assert_eq!(load(&conn, &b, platform).unwrap().secret, "b-old");
            assert!(save_refresh(&conn, &a, platform, &old, &make("late", "account-a")).is_err());
            assert_eq!(load(&conn, &a, platform).unwrap().secret, "a-new");
            assert!(capability(&conn, &a).can_serve);
        }
        assert!(!capability(&conn, "missing").can_serve);
    }

    #[test]
    fn qoder_and_trae_require_bound_authorization_instead_of_native_fallback() {
        let deps = crate::proxy::test_support::bare_deps();
        let conn = deps.db.lock().unwrap();
        for platform in ["qoder", "trae"] {
            insert(
                &conn,
                platform,
                platform,
                "synthetic-secret",
                &claude_bundle("synthetic-secret", "account"),
            );
            let state = capability(&conn, platform);
            assert!(!state.can_serve);
            assert_eq!(state.state, "needs_auth", "{platform} 应走自己的授权检查，不再是未接入适配器");
            assert!(!serde_json::to_string(&state)
                .unwrap()
                .contains("synthetic-secret"));
        }
    }
}

#[cfg(test)]
mod start_time_tests {
    /// P4 审计 D14：订阅用量记录按请求开始时间归日，不是结束时间。
    #[test]
    fn subscription_usage_is_stamped_with_the_request_start() {
        let deps = crate::proxy::test_support::bare_deps();
        let entry = super::super::route::PoolEntry {
            connection_id: "c-start".into(),
            slug: "s".into(),
            name: "订阅".into(),
            platform: "claude".into(),
            kind: "auth".into(),
            protocol: "anthropic".into(),
            base_url: None,
            secret: None,
            account_fp: None,
            model: None,
            status: "connected".into(),
            unredacted: false,
        };
        let before = chrono::Utc::now().timestamp_millis();
        let response = serde_json::json!({"id": "msg_start", "model": "m", "usage": {"input_tokens": 1, "output_tokens": 1}});
        super::record_usage(&deps, &entry, &response, 120_000);
        let ts: i64 = deps.db.lock().unwrap().query_row("SELECT ts FROM requests WHERE source = 'gateway-subscription'", [], |r| r.get(0)).unwrap();
        assert!(ts <= before - 119_000, "两分钟的请求应记在开始时刻：ts={ts} before={before}");
    }
}
