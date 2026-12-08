//! 额度、余额与 API 用量查询。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tauri::{Emitter, Manager, State};

use crate::app::state::{
    api_usage_cache_outcome, balance_cache_outcome, cached_native_quota, cached_query,
    quota_cache_outcome, refresh_mode, with_database, with_reader, Cfg, Db, DbRead, QueryCache,
    Refresh, API_USAGE_CACHE, BALANCE_CACHE, QUOTA_CACHE,
};
use crate::{
    coding_plan, connections, creds, db, grok_quota, native_sources, notify, platforms,
    provider_browser_auth, qoder_desktop, qoder_quota, quota, quota_registry, service_balance,
    trae_quota, update_tray_icon, validation, workbuddy_quota, zcode_quota,
};

#[tauri::command]
pub(crate) async fn local_codex_quota(app: tauri::AppHandle, force: bool, max_age_ms: Option<u64>) -> Result<quota::QuotaState, String> {
    let force = refresh_mode(force, max_age_ms);
    let state = tauri::async_runtime::spawn_blocking(move || cached_query(
        &QUOTA_CACHE,
        "local-codex".into(),
        force,
        quota_cache_outcome,
        quota::local_codex_quota,
    ))
        .await.map_err(|e| e.to_string())?;
    let settings = app.state::<Cfg>().0.get();
    if settings.island_platform == "codex"
        && settings.island_kind == "auth"
        && settings.island_connection_id.is_none()
    {
        update_tray_icon(&app);
    }
    Ok(state)
}

/// 查本机 Grok 订阅额度（~/.grok/auth.json 的 OAuth 凭证）。
/// 灵动岛托盘图标逻辑目前只覆盖 claude/codex，Grok 额度仅在主面板展示。
#[tauri::command]
pub(crate) async fn local_grok_quota(force: bool, max_age_ms: Option<u64>) -> Result<quota::QuotaState, String> {
    let force = refresh_mode(force, max_age_ms);
    tauri::async_runtime::spawn_blocking(move || cached_query(
        &QUOTA_CACHE,
        "local-grok".into(),
        force,
        quota_cache_outcome,
        grok_quota::local_grok_quota,
    ))
        .await.map_err(|e| e.to_string())
}

/// 查询本机 ZCode BigModel Coding Plan API Key 的套餐额度。
///
/// 走 `cached_native_quota` 而不是裸 `cached_query`：本机 ZCode 登录可能在 5 分钟 TTL
/// 内换账号或换令牌，固定 key 会把上一个账号的额度继续显示给新账号。身份由
/// `zcode_quota::account_identity` 给出（家族 + 令牌种类 + 令牌的 SHA-256 摘要），
/// 身份变化时 `bind_native_identity` 会连同成功缓存与失败退避记录一起清掉。
/// 代价是每次查询多一次凭据读取与解密（毫秒级），缓存 key 里只有哈希，不含令牌或邮箱。
#[tauri::command]
pub(crate) async fn local_zcode_quota(force: bool, max_age_ms: Option<u64>) -> Result<quota::QuotaState, String> {
    let force = refresh_mode(force, max_age_ms);
    tauri::async_runtime::spawn_blocking(move || cached_native_quota(
        &QUOTA_CACHE,
        "local-zcode".into(),
        force,
        zcode_quota::account_identity,
        zcode_quota::local_zcode_quota,
    ))
        .await.map_err(|error| error.to_string())
}

/// `connection_quota` 里「普通 ZCode 本机登录连接」这一支的缓存键。
///
/// 稳定性：这是常量，不拼连接 id、也不拼账号标识。
/// - 这条路径查的是**这台机器的 ZCode 登录**本身，不是某一行连接记录：同一个登录可能被
///   登记成 `monitor:native:zcode:main` 之类的连接，重新保存 / 迁移后连接 id 会变，拼 id
///   会让同一份数据落进不同键、各自再打一次上游；
/// - 跨账号隔离不靠键里的 id，靠写入时绑定的身份（`zcode_quota::account_identity`）：
///   换账号 / 换令牌时 `bind_native_identity` 会连同成功缓存与失败退避一起清掉条目；
/// - 与 `local-zcode` 刻意分开：那是本机 BigModel 套餐命令（`local_zcode_quota`）的条目，
///   两支入参与错误语义不同，共用键会把两边结果串起来。
pub(crate) const ZCODE_CONNECTION_CACHE_KEY: &str = "zcode-connection:local-login";

/// 普通 ZCode auth 连接（`platform = zcode`、`kind = auth`，且不是
/// `monitor:native:zcode:account`）的额度查询：与 `local_zcode_quota` 命令、
/// `monitor:native:zcode:account` 分支统一到同一套缓存与退避口径。
///
/// 统一的原因：这条分支原来每次调用都直连上游——供应商页、灵动岛、自动化（模块 E）与托盘
/// 各自按自己的节奏问同一份本机登录，一次界面刷新就能打出好几发请求；上游 429 时用户连点
/// 「立即刷新」更是把它打爆。走缓存后同一身份在 TTL 内只打一次，限流按 `Retry-After` 挡住。
///
/// TTL 与退避沿用 `cached_query` 里唯一那张表，不新加时长：Success 5 分钟、
/// RateLimited clamp(1s, 30min)、Failed 15s×2ⁿ（上限 5 分钟）、StableFailure 60 秒。
/// `Refresh::Force` 只跳过成功缓存与失败退避，不跳过限流退避。
pub(crate) fn cached_zcode_connection_quota(
    cache: &QueryCache<quota::QuotaState>,
    refresh: Refresh,
    identity: impl Fn() -> Result<String, quota::QuotaState>,
    query: impl FnOnce() -> quota::QuotaState,
) -> quota::QuotaState {
    cached_native_quota(cache, ZCODE_CONNECTION_CACHE_KEY.to_string(), refresh, identity, query)
}

async fn croli_browser_quota(
    app: tauri::AppHandle,
    pool: Arc<Mutex<rusqlite::Connection>>,
    id: String,
    force: Refresh,
) -> Result<quota::QuotaState, String> {
    let _guard = crate::gateway::subscription::lock(&id).await;
    let lookup_fresh = id.clone();
    let Some(fresh) = with_database(pool.clone(), move |conn| {
        connections::query_creds(conn, &lookup_fresh)
    }).await? else {
        return Ok(quota::QuotaState::Failed { reason: "连接不存在".into() });
    };
    let mut expected = fresh.clone();
    let sealed_old = fresh.secret.clone().unwrap_or_default();
    let cache_id = id.clone();
    let (state, refreshed) = tauri::async_runtime::spawn_blocking(move || {
        match provider_browser_auth::load(&cache_id, &fresh.platform, &sealed_old) {
            Ok(provider_browser_auth::Credential::Croli { session }) => {
                let mut next_session = None;
                let state = cached_query(&QUOTA_CACHE, cache_id, force, quota_cache_outcome, || {
                    let (qs, updated) = crate::croli_quota::authorized_quota_with_refresh(&session);
                    next_session = updated;
                    qs
                });
                (state, next_session)
            }
            Ok(_) => (quota::QuotaState::Unauthorized { reason: "Croli 授权类型不匹配".into() }, None),
            Err(reason) => (quota::QuotaState::Unauthorized { reason }, None),
        }
    }).await.map_err(|_| "浏览器账号查询异常")?;
    if let Some(next_session) = refreshed {
        let save_id = id.clone();
        let old_secret = expected.secret.clone().unwrap_or_default();
        if let Ok(new_sealed) = with_database(pool.clone(), move |conn| {
            provider_browser_auth::refresh_bound_sealed(
                conn,
                &save_id,
                "croli",
                &old_secret,
                &provider_browser_auth::Credential::Croli { session: next_session },
            )
        }).await {
            expected.secret = Some(new_sealed);
        }
    }
    finish_quota_query(app, pool, id, expected, state).await
}

async fn browser_auth_quota(
    app: tauri::AppHandle,
    pool: Arc<Mutex<rusqlite::Connection>>,
    id: String,
    c: connections::Creds,
    expected: connections::Creds,
    force: Refresh,
) -> Result<quota::QuotaState, String> {
    if validation::isolated() {
        return Ok(quota::QuotaState::Unauthorized { reason: "隔离验收不读取浏览器真实授权".into() });
    }
    if c.platform == "croli" {
        return croli_browser_quota(app, pool, id, force).await;
    }
    let _sub_guard = if c.platform == "codearts" {
        Some(crate::gateway::subscription::lock(&id).await)
    } else {
        None
    };
    let (c, expected) = if _sub_guard.is_some() {
        let lookup_fresh = id.clone();
        let Some(fresh) = with_database(pool.clone(), move |conn| {
            connections::query_creds(conn, &lookup_fresh)
        }).await? else {
            return Ok(quota::QuotaState::Failed { reason: "连接不存在".into() });
        };
        (fresh.clone(), fresh)
    } else {
        (c, expected)
    };
    let mut expected = expected;
    let cache_id = id.clone();
    let old_secret = c.secret.clone().unwrap_or_default();
    let platform_for_refresh = c.platform.clone();
    let (state, rotated_cred) = tauri::async_runtime::spawn_blocking(move || {
        let mut next_cred: Option<provider_browser_auth::Credential> = None;
        let state = match provider_browser_auth::load(&cache_id, &c.platform, &old_secret) {
            Ok(provider_browser_auth::Credential::Mimo { session }) => {
                cached_query(&QUOTA_CACHE, cache_id, force, quota_cache_outcome, || {
                    let (st, renewed) = crate::mimo_quota::authorized_quota_with_refresh(&session);
                    if let Some(s) = renewed {
                        next_cred = Some(provider_browser_auth::Credential::Mimo { session: s });
                    }
                    st
                })
            }
            Ok(provider_browser_auth::Credential::Minimax { edition, session }) => {
                cached_query(&QUOTA_CACHE, cache_id, force, quota_cache_outcome, || {
                    let (st, renewed) = crate::minimax_quota::authorized_quota_with_refresh(&edition, &session);
                    if let Some(s) = renewed {
                        next_cred = Some(provider_browser_auth::Credential::Minimax {
                            edition: edition.clone(),
                            session: s,
                        });
                    }
                    st
                })
            }
            Ok(provider_browser_auth::Credential::Codearts { edition, session }) => {
                cached_query(&QUOTA_CACHE, cache_id, force, quota_cache_outcome, || {
                    let (st, renewed) = crate::codearts_quota::authorized_quota_with_refresh(&edition, &session);
                    if let Some(s) = renewed {
                        next_cred = Some(provider_browser_auth::Credential::Codearts {
                            edition: edition.clone(),
                            session: s,
                        });
                    }
                    st
                })
            }
            Ok(credential) => cached_query(&QUOTA_CACHE, cache_id, force, quota_cache_outcome, || credential.query()),
            Err(reason) => quota::QuotaState::Unauthorized { reason },
        };
        (state, next_cred)
    }).await.map_err(|_| "浏览器账号查询异常")?;
    if let Some(next_cred) = rotated_cred {
        let save_id = id.clone();
        let old_s = expected.secret.clone().unwrap_or_default();
        if let Ok(new_sealed) = with_database(pool.clone(), move |conn| {
            provider_browser_auth::refresh_bound_sealed(conn, &save_id, &platform_for_refresh, &old_s, &next_cred)
        }).await {
            expected.secret = Some(new_sealed);
        }
    }
    finish_quota_query(app, pool, id, expected, state).await
}

#[allow(clippy::too_many_arguments)]
async fn native_or_local_quota(
    app: tauri::AppHandle,
    pool: Arc<Mutex<rusqlite::Connection>>,
    id: String,
    c: connections::Creds,
    expected: connections::Creds,
    route: quota_registry::QuotaRoute,
    force: Refresh,
    local_login_force: Refresh,
) -> Result<quota::QuotaState, String> {
    use quota_registry::QuotaRoute;
    if validation::isolated() {
        return Ok(quota::QuotaState::Unauthorized { reason: "隔离验收不读取原工具的真实登录".into() });
    }
    if matches!(route, QuotaRoute::NativeSource | QuotaRoute::QoderSource) {
        let cache_id = id.clone();
        let source_id = native_sources::monitor_id(&id).unwrap_or_default().to_string();
        let platform = c.platform.clone();
        let fetched = Arc::new(AtomicBool::new(false));
        let fetched_flag = fetched.clone();
        let state = tauri::async_runtime::spawn_blocking(move || {
            // CLI 的登录由原工具管理，无法可靠取得身份摘要时不复用跨请求结果。
            if platform == "qoder" {
                if source_id == "native:qoder:cn" {
                    return cached_native_quota(&QUOTA_CACHE, cache_id, force,
                        || qoder_desktop::source_identity(&source_id),
                        || {
                            fetched_flag.store(true, Ordering::Release);
                            qoder_quota::source_quota(&source_id)
                        });
                }
                return cached_query(
                    &QUOTA_CACHE,
                    cache_id,
                    local_login_force,
                    quota_cache_outcome,
                    || {
                        fetched_flag.store(true, Ordering::Release);
                        qoder_quota::source_quota(&source_id)
                    },
                );
            }
            cached_native_quota(&QUOTA_CACHE, cache_id, force,
                || match platform.as_str() {
                    "trae" => trae_quota::source_identity(&source_id),
                    "workbuddy" => workbuddy_quota::source_identity(&source_id),
                    _ => zcode_quota::account_identity(),
                },
                || {
                    fetched_flag.store(true, Ordering::Release);
                    match platform.as_str() {
                        "trae" => trae_quota::source_quota(&source_id),
                        "workbuddy" => workbuddy_quota::source_quota(&source_id),
                        _ => zcode_quota::local_zcode_account_quota(),
                    }
                })
        }).await.map_err(|e| e.to_string())?;
        return finish_quota_query_with(app, pool, id, expected, state, fetched.load(Ordering::Acquire)).await;
    }
    // ZCode 本机登录（`monitor:native:zcode:main` 等普通连接）：与 `local_zcode_quota`
    // 命令、上面 `monitor:native:zcode:account` 分支同一套缓存与退避，见
    // `cached_zcode_connection_quota`；`force` 原样透传，保持 `Refresh` 的语义
    // （Force 重查、MaxAge 按周期复用、限流退避对所有刷新都生效）。
    if route == QuotaRoute::ZcodeLocal {
        let fetched = Arc::new(AtomicBool::new(false));
        let fetched_flag = fetched.clone();
        let state = tauri::async_runtime::spawn_blocking(move || {
            cached_zcode_connection_quota(
                &QUOTA_CACHE,
                force,
                zcode_quota::account_identity,
                || {
                    fetched_flag.store(true, Ordering::Release);
                    zcode_quota::local_zcode_quota()
                },
            )
        }).await.map_err(|e| e.to_string())?;
        return finish_quota_query_with(app, pool, id, expected, state, fetched.load(Ordering::Acquire)).await;
    }
    // 本机登录的订阅账号：短窗口（≤60s）复用查询结果，避免打开首页或切换 Tab 时反复冷启动原工具 CLI；用户点击强制刷新时立即穿透。
    if let Some(local) = quota_registry::local_login(&c.platform).filter(|_| route == QuotaRoute::LocalLogin) {
        let cache_id = format!("local-login:{}:{id}", c.platform);
        let fetched = Arc::new(AtomicBool::new(false));
        let fetched_flag = fetched.clone();
        let state = tauri::async_runtime::spawn_blocking(move || {
            cached_query(
                &QUOTA_CACHE,
                cache_id,
                local_login_force,
                quota_cache_outcome,
                || {
                    fetched_flag.store(true, Ordering::Release);
                    local()
                },
            )
        }).await.map_err(|e| e.to_string())?;
        return finish_quota_query_with(app, pool, id, expected, state, fetched.load(Ordering::Acquire)).await;
    }
    Ok(quota::QuotaState::Unsupported {reason:platforms::limitation(&c.platform)})
}

/// 查某个连接的额度。
///
/// 路由规则：填了 `base_url` 时先按域名识别编程套餐供应商（智谱/Kimi/MiniMax/
/// ZenMux/OpenCode Go/火山，详见 `coding_plan`），未命中再视为 sub2api 自建网关；
/// 否则按平台走官方端点。**官方 OAuth 用量端点只认 OAuth token**，因此 API Key
/// 连接返回「不支持」而非「凭证失效」——后者会让用户白跑一趟重新授权。
#[tauri::command]
pub(crate) async fn connection_quota(app: tauri::AppHandle, db: State<'_, Db>, id: String, force: bool, max_age_ms: Option<u64>) -> Result<quota::QuotaState, String> {
    let local_login_force = refresh_mode(force, Some(max_age_ms.unwrap_or(60_000).min(60_000)));
    let force = refresh_mode(force, max_age_ms);
    let pool = db.0.clone();
    let lookup_id = id.clone();
    let Some(c) = (if let Some(reader) = app.try_state::<DbRead>() {
        with_reader(reader.0.clone(), move |conn| {
            connections::query_creds(conn, &lookup_id)
        }).await?
    } else {
        with_database(pool.clone(), move |conn| {
            connections::query_creds(conn, &lookup_id)
        }).await?
    }) else {
        return Ok(quota::QuotaState::Failed { reason: "连接不存在".into() });
    };
    let expected = c.clone();
    if c.kind == "auth" && provider_browser_auth::is_browser(c.secret.as_deref()) {
        return browser_auth_quota(app, pool, id, c, expected, force).await;
    }
    // 查询路线集中在 quota_registry：只有原工具登录走本机来源；自定义及各平台 API 连接按其实际地址查询。
    let has_base_url = c.base_url.as_deref().is_some_and(|base| !base.is_empty());
    let route = quota_registry::route(&c.platform, &c.kind, &id, has_base_url);
    use quota_registry::QuotaRoute;
    if matches!(route, QuotaRoute::NativeSource | QuotaRoute::QoderSource | QuotaRoute::ZcodeLocal | QuotaRoute::LocalLogin | QuotaRoute::NativeUnsupported) {
        return native_or_local_quota(app, pool, id, c, expected, route, force, local_login_force).await;
    }
    let Some(secret) = c.secret.filter(|s| !s.trim().is_empty()) else {
        return Ok(quota::QuotaState::Unauthorized {
            reason: "该连接尚未保存凭证，请在 CC Switch 中配置后重新读取".into(),
        });
    };
    // 套餐查询辅助凭证（团队版组织/项目 ID、火山 AK/SK）在闭包外取出，闭包只借引用
    let local_account = if c.platform == "codex" && c.kind == "auth" {
        creds::local_codex_auth().and_then(|(local_token, account)| (local_token == secret).then_some(account).flatten())
    } else {
        None
    };
    let cache_id = id.clone();
    let conn_id_for_extras = id.clone();
    let pool_for_rotate = pool.clone();
    let quota_extras_raw = c.quota_extras.clone();
    let fetched = Arc::new(AtomicBool::new(false));
    let fetched_flag = fetched.clone();
    let state = tauri::async_runtime::spawn_blocking(move || cached_query(
        &QUOTA_CACHE,
        cache_id,
        force,
        quota_cache_outcome,
        || {
            fetched_flag.store(true, Ordering::Release);
            match route {
            QuotaRoute::ApiBaseUrl => {
                let base = c.base_url.as_deref().unwrap_or_default();
                if c.platform == "ollama" {
                    crate::ollama_quota::api_quota(base, &secret)
                } else if c.platform == "croli" {
                    quota::QuotaState::Unsupported {
                        reason: "Croli 纯 API Key 模式不读取积分额度，模型调用不受影响；如需查看积分请使用「订阅」方式导入本机登录态".into(),
                    }
                } else if let Some((extra_state, rotated)) = quota::plan_extras::query_with_extras(
                    &conn_id_for_extras,
                    base,
                    quota_extras_raw.as_deref(),
                ) {
                    if let Some(next_extras) = rotated {
                        if let Ok(sealed) = quota::plan_extras::seal(&conn_id_for_extras, &next_extras) {
                            if let Ok(conn) = pool_for_rotate.lock() {
                                let _ = connections::set_quota_extras(&conn, &conn_id_for_extras, Some(&sealed));
                            }
                        }
                    }
                    extra_state
                } else if coding_plan::detect_provider(base).is_some() {
                    // 套餐供应商优先于 sub2api 网关：按 base_url 域名识别（智谱/Kimi/MiniMax 等）
                    coding_plan::coding_plan_quota(base, &secret)
                } else {
                    // 未知网关只向用户配置的服务查询，不将它的密钥发送给其他供应商试探。
                    quota::sub2api_quota(base, &secret)
                }
            }
            QuotaRoute::ClaudeOauth => quota::claude_oauth_quota(&secret),
            QuotaRoute::CodexOauth => quota::codex_oauth_quota(&secret, local_account.as_deref()),
            QuotaRoute::BrowserOnly => quota::QuotaState::Unauthorized {
                reason: "该账号需通过浏览器授权保存凭证，请在供应商页重新授权".into(),
            },
            QuotaRoute::ApiKeyNoPlan => quota::QuotaState::Unsupported {
                reason: "API Key 不提供订阅额度；将显示官方组织用量（需 Admin Key）或本机会话统计".into(),
            },
            _ => quota::QuotaState::Unsupported {
                reason: format!("{} 暂未接入官方额度查询", c.platform),
            },
        }
        },
    )).await.map_err(|e| e.to_string())?;

    finish_quota_query_with(app, pool, id, expected, state, fetched.load(Ordering::Acquire)).await
}

/// 没有官方额度时（不支持 / 查询失败），用网关转发时读到的限流头观测兜底（4.3）。
/// 官方结果、授权失效、权限不足、限流都原样返回：那些结论比一次旧观测更重要。
pub(crate) fn with_observation(id: &str, state: quota::QuotaState) -> quota::QuotaState {
    let reason = match &state {
        quota::QuotaState::Unsupported { reason } | quota::QuotaState::Failed { reason } => reason.clone(),
        _ => return state,
    };
    match crate::gateway::ratelimit::latest(id, chrono::Utc::now().timestamp_millis()) {
        Some(snapshot) => quota::QuotaState::Observed {
            windows: crate::gateway::ratelimit::windows(&snapshot),
            observed_at_ms: snapshot.observed_at_ms,
            reason,
        },
        None => state,
    }
}

/// 原生平台与保存凭证的查询共用收尾，在同一数据库锁中核对查询归属并记录状态。
pub(crate) async fn finish_quota_query(
    app: tauri::AppHandle, pool: Arc<Mutex<rusqlite::Connection>>, id: String,
    expected: connections::Creds, state: quota::QuotaState,
) -> Result<quota::QuotaState, String> {
    finish_quota_query_with(app, pool, id, expected, state, true).await
}

async fn finish_quota_query_with(
    app: tauri::AppHandle, pool: Arc<Mutex<rusqlite::Connection>>, id: String,
    expected: connections::Creds, state: quota::QuotaState, persist_result: bool,
) -> Result<quota::QuotaState, String> {
    let state = with_observation(&id, state);
    if persist_result {
        let update_id = id.clone();
        let expected_for_write = expected.clone();
        let success = matches!(state, quota::QuotaState::Ok { .. });
        let unauthorized = matches!(state, quota::QuotaState::Unauthorized { .. });
        let outcome = (success || unauthorized).then_some(success);
        let changed = with_database(pool, move |conn| connections::record_query_result(conn, &update_id, &expected_for_write, outcome)).await?;
        if changed { let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ()); }
    }
    // 额度快照（路由分组 smart / pace / cap hold 的数据源）：按查询结果处置。
    //
    // 以前只在「能解析出重置时间」时写，于是两个坑：
    // ① 只给剩余量不给重置时间的来源，数据被整个丢掉；
    // ② 查询变成结构性失败（授权失效 / 平台不支持）时旧快照继续生效，
    //    已失效的账号还按「已用满 + 旧重置时间」参与选路。
    // 现在按 `SnapshotAction` 的映射处理：有事实就写、结构性结论就清、临时失败保留
    // （新鲜度会兜住），`Observed`（网关限流头推断）不动快照。
    {
        use crate::gateway::quota_snapshot::SnapshotAction;
        let action = match &state {
            quota::QuotaState::Ok { windows, .. } => {
                crate::gateway::quota_snapshot::action_for_ok(
                    windows,
                    chrono::Utc::now().timestamp_millis(),
                )
            }
            // 结构性结论：这个连接不再有额度可查，旧快照不再代表现实
            quota::QuotaState::Unauthorized { .. }
            | quota::QuotaState::Unsupported { .. }
            | quota::QuotaState::Forbidden { .. } => SnapshotAction::Clear,
            // 临时失败与网关限流头推断：不动快照，交给新鲜度判断
            quota::QuotaState::Failed { .. }
            | quota::QuotaState::RateLimited { .. }
            | quota::QuotaState::Observed { .. } => SnapshotAction::Keep,
        };
        match action {
            SnapshotAction::Write { resets_at_ms, remaining_percent, exhausted } => {
                crate::gateway::quota_snapshot::record(&id, resets_at_ms, remaining_percent, exhausted);
            }
            SnapshotAction::Clear => crate::gateway::quota_snapshot::clear(&id),
            SnapshotAction::Keep => {}
        }
    }
    if app.state::<Cfg>().0.get().island_connection_id.as_deref() == Some(id.as_str()) {
        update_tray_icon(&app);
    }
    // 额度主动提醒（P2-2）：将尽 / 登录失效 / 连续失败；暂停查询的账号不会走到这里
    notify::check_quota(&app, &id, &expected.name, &expected.platform, &state);
    Ok(state)
}

/// 自动化（模块 E）复用的额度查询：与供应商页同一口径与缓存，强制刷新时重新查询
pub(crate) async fn query_connection_quota(app: tauri::AppHandle, id: String, force: bool) -> Result<quota::QuotaState, String> {
    let handle = app.clone();
    connection_quota(app, handle.state::<Db>(), id, force, None).await
}

pub(crate) fn validate_query_range(custom: Option<db::CustomRange>, query_end_ms: i64) -> Result<(), String> {
    if query_end_ms <= 0 {
        return Err("查询结束时间无效".into());
    }
    if let Some(range) = custom {
        let end = range.end.unwrap_or(query_end_ms);
        if range.start < 0 || end > 253_402_300_799_999 {
            return Err("查询时间须在 1970 至 9999 年之间".into());
        }
        if range.start >= end {
            return Err("开始时间必须早于结束时间".into());
        }
    }
    Ok(())
}

/// 查直连 API Key 的官方组织用量与费用。普通调用 Key 返回权限不足，前端继续使用
/// 本机会话记录和估算费用；Admin Key 则优先显示官方聚合结果。
#[tauri::command]
pub(crate) async fn connection_api_usage(app: tauri::AppHandle, db: State<'_, Db>, id: String, force: bool, max_age_ms: Option<u64>) -> Result<quota::ApiUsageState, String> {
    let force = refresh_mode(force, max_age_ms);
    let pool = db.0.clone();
    let lookup_id = id.clone();
    let Some(c) = with_database(pool.clone(), move |conn| {
        connections::query_creds(conn, &lookup_id)
    }).await? else {
        return Ok(quota::ApiUsageState::Failed { reason: "连接不存在".into() });
    };
    let expected = c.clone();
    if c.kind != "api" {
        return Ok(quota::ApiUsageState::Unsupported {
            reason: "Auth 连接使用订阅额度与本机会话统计，不查询组织 API 用量".into(),
        });
    }
    if c.platform == "custom" {
        return Ok(quota::ApiUsageState::Unsupported { reason: platforms::limitation(&c.platform) });
    }
    if c.base_url.as_deref().is_some_and(|base| !base.is_empty()) {
        return Ok(quota::ApiUsageState::Unsupported {
            reason: "自建网关继续使用网关额度与余额接口".into(),
        });
    }
    if platforms::native(&c.platform) {
        return Ok(quota::ApiUsageState::Unsupported {reason:platforms::limitation(&c.platform)});
    }
    let Some(secret) = c.secret.filter(|s| !s.trim().is_empty()) else {
        return Ok(quota::ApiUsageState::Unauthorized {
            reason: "该连接尚未保存 API Key".into(),
        });
    };
    let cache_id = id.clone();
    let state = tauri::async_runtime::spawn_blocking(move || cached_query(
        &API_USAGE_CACHE,
        cache_id,
        force,
        api_usage_cache_outcome,
        || match c.platform.as_str() {
            "claude" | "codex" => quota::official_api_usage(&c.platform, &secret),
            platform => quota::ApiUsageState::Unsupported {
                reason: format!("{platform} 暂未接入官方组织用量查询"),
            },
        },
    )).await.map_err(|e| e.to_string())?;
    let valid = matches!(state, quota::ApiUsageState::Ok { .. });
    let unauthorized = matches!(state, quota::ApiUsageState::Unauthorized { .. });
    let official_cost = match &state {
        quota::ApiUsageState::Ok { cost_usd: Some(cost), source, .. } => Some((*cost, source.clone())),
        _ => None,
    };
    let outcome = (valid || unauthorized).then_some(valid);
    let changed = with_database(pool, move |conn| {
        if let Some((cost, source)) = official_cost {
            let _ = crate::pricing::budget::record_official_cost(
                conn,
                &id,
                cost,
                &source,
                chrono::Utc::now().timestamp_millis(),
            );
        }
        connections::record_query_result(conn, &id, &expected, outcome)
    }).await?;
    if changed { let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ()); }
    Ok(state)
}

/// 查余额。目前只有 sub2api 网关提供钱包余额；
/// 官方订阅没有「余额」概念，如实返回不支持。
#[tauri::command]
pub(crate) async fn connection_balance(app: tauri::AppHandle, db: State<'_, Db>, id: String, force: bool, max_age_ms: Option<u64>) -> Result<quota::BalanceState, String> {
    let force = refresh_mode(force, max_age_ms);
    let pool = db.0.clone();
    let lookup_id = id.clone();
    let Some(c) = with_database(pool.clone(), move |conn| {
        connections::query_creds(conn, &lookup_id)
    }).await? else {
        return Ok(quota::BalanceState::Failed { reason: "连接不存在".into() });
    };
    let expected = c.clone();
    if c.platform == "ollama" && c.kind == "api" {
        return Ok(quota::BalanceState::Unsupported {
            reason: "Ollama Cloud 的套餐与已购额度在额度窗口中展示，不走通用钱包余额。".into(),
        });
    }
    if c.platform == "croli" && c.kind == "api" {
        return Ok(quota::BalanceState::Unsupported {
            reason: "Croli 纯 API Key 模式不提供余额查询；如需查看积分请使用「订阅」方式导入本机登录态。".into(),
        });
    }
    // 自定义供应商复用同源余额适配器；本机订阅平台没有通用钱包余额。
    if platforms::uses_native_quota(&c.platform,&c.kind) {
        return Ok(quota::BalanceState::Unsupported {reason:platforms::limitation(&c.platform)});
    }
    let Some(secret) = c.secret.filter(|s| !s.trim().is_empty()) else {
        return Ok(quota::BalanceState::Unauthorized {
            reason: "该连接尚未保存凭证，请在 CC Switch 中配置后重新读取".into(),
        });
    };
    let Some(base) = c.base_url.filter(|base| !base.is_empty()) else {
        return Ok(quota::BalanceState::Unsupported {
            reason: "官方订阅与直连 API Key 不提供钱包余额；填写 sub2api 部署地址后可查询".into(),
        });
    };
    // 编程套餐供应商（Kimi/MiniMax/Ollama 等）走订阅额度窗口；
    // 智谱（bigmodel.cn / api.z.ai）同域名兼有 Coding Plan 与普通按量付费，仅在无 Coding Plan 时回落余额查询。
    let detected_plan = coding_plan::detect_provider(&base);
    if matches!(detected_plan, Some(coding_plan::PlanProvider::ZhipuCn | coding_plan::PlanProvider::ZhipuEn)) {
        let quota_id = id.clone();
        let quota_base = base.clone();
        let quota_secret = secret.clone();
        let quota_state = tauri::async_runtime::spawn_blocking(move || {
            cached_query(&QUOTA_CACHE, quota_id, force, quota_cache_outcome, || {
                coding_plan::coding_plan_quota(&quota_base, &quota_secret)
            })
        })
        .await
        .map_err(|e| e.to_string())?;
        if !matches!(quota_state, quota::QuotaState::Unsupported { .. }) {
            return Ok(match quota_state {
                quota::QuotaState::Unauthorized { reason } => quota::BalanceState::Unauthorized { reason },
                _ => quota::BalanceState::Unsupported {
                    reason: "当前账号为智谱 Coding Plan 订阅，额度请看套餐窗口".into(),
                },
            });
        }
        let cache_id = id.clone();
        let state = tauri::async_runtime::spawn_blocking(move || {
            cached_query(&BALANCE_CACHE, cache_id, force, balance_cache_outcome, || {
                service_balance::query_zhipu_balance(&base, &secret)
            })
        })
        .await
        .map_err(|e| e.to_string())?;
        let success = matches!(state, quota::BalanceState::Ok { .. });
        let unauthorized = matches!(state, quota::BalanceState::Unauthorized { .. });
        let outcome = (success || unauthorized).then_some(success);
        let update_id = id.clone();
        let changed = with_database(pool, move |conn| connections::record_query_result(conn, &update_id, &expected, outcome)).await?;
        if changed { let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ()); }
        if let quota::BalanceState::Ok { balance, currency, .. } = &state { notify::check_balance(&app, &id, &c.name, &c.platform, *balance, currency); }
        return Ok(state);
    }
    if detected_plan.is_some() && !matches!(detected_plan, Some(coding_plan::PlanProvider::StepFunPlan)) {
        return Ok(quota::BalanceState::Unsupported {
            reason: "该编程套餐供应商未提供钱包余额接口，请看订阅额度窗口".into(),
        });
    }
    let cache_id = id.clone();
    let state = tauri::async_runtime::spawn_blocking(move || {
        cached_query(
            &BALANCE_CACHE,
            cache_id,
            force,
            balance_cache_outcome,
            || service_balance::query(&base, &secret),
        )
    })
        .await.map_err(|e| e.to_string())?;
    let success = matches!(state, quota::BalanceState::Ok { .. });
    let unauthorized = matches!(state, quota::BalanceState::Unauthorized { .. });
    let outcome = (success || unauthorized).then_some(success);
    let update_id = id.clone();
    let changed = with_database(pool, move |conn| connections::record_query_result(conn, &update_id, &expected, outcome)).await?;
    if changed { let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ()); }
    // 仅仍属于当前凭证的余额可以触发提醒。
    if let quota::BalanceState::Ok { balance, currency, .. } = &state { notify::check_balance(&app, &id, &c.name, &c.platform, *balance, currency); }
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::with_observation;
    use crate::quota::QuotaState;

    #[test]
    fn only_missing_official_quota_falls_back_to_the_last_observation() {
        let mut headers = axum::http::HeaderMap::new();
        headers.insert("x-ratelimit-limit-requests", "10".parse().unwrap());
        headers.insert("x-ratelimit-remaining-requests", "4".parse().unwrap());
        crate::gateway::ratelimit::observe(
            "obs-conn",
            &headers,
            chrono::Utc::now().timestamp_millis(),
        );
        let unsupported = with_observation(
            "obs-conn",
            QuotaState::Unsupported {
                reason: "API Key 不提供订阅额度".into(),
            },
        );
        match unsupported {
            QuotaState::Observed {
                windows, reason, ..
            } => {
                assert_eq!(reason, "API Key 不提供订阅额度");
                assert_eq!(windows[0].used_percent, Some(60.0));
            }
            other => panic!("应该用观测兜底：{other:?}"),
        }
        assert!(matches!(
            with_observation("obs-conn", QuotaState::Failed { reason: "x".into() }),
            QuotaState::Observed { .. }
        ));
        assert!(matches!(
            with_observation("obs-conn", QuotaState::Unauthorized { reason: "x".into() }),
            QuotaState::Unauthorized { .. }
        ));
        assert!(matches!(
            with_observation(
                "obs-conn",
                QuotaState::Ok {
                    windows: vec![],
                    plan: None,
                    account: None
                }
            ),
            QuotaState::Ok { .. }
        ));
        assert!(matches!(
            with_observation(
                "no-observation",
                QuotaState::Unsupported { reason: "x".into() }
            ),
            QuotaState::Unsupported { .. }
        ));
    }
}
