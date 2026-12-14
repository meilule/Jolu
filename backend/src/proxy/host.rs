//! 本地代理与模型入口宿主生命周期：监听绑定、路由组装、自愈与回退。
//!
//! 后台异步补查额度的动作通过 [`register_quota_refresher`] 由应用层注入，避免反向依赖 `commands/*`。

use std::collections::HashMap;
use std::sync::atomic::AtomicU32;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::extract::DefaultBodyLimit;
use axum::Router;
use tauri::{Emitter, Manager};

use super::deps::{
    stop, ClaudeSessions, KeyIndex, ProxyDeps, ProxyRuntime, FALLBACK_REASON, LAST_ERROR, PENDING,
    PROXY, REQUEST_BODY_LIMIT,
};
use super::observe::forward;
use crate::proxy_config::{is_self_base, ProxyPlatform};

type QuotaRefresher = fn(&tauri::AppHandle, &str);

static QUOTA_REFRESHER: OnceLock<QuotaRefresher> = OnceLock::new();

/// 应用启动时注册「分组 pace 选路发现额度陈旧时的异步补查函数」。
pub(crate) fn register_quota_refresher(refresher: QuotaRefresher) {
    let _ = QUOTA_REFRESHER.set(refresher);
}

/// 端口修改结果（供命令层与前端提示使用）。
#[derive(Debug, Clone, serde::Serialize)]
pub struct GatewayPortOutcome {
    pub port: u16,
    pub restored: Vec<String>,
    pub skipped: Vec<String>,
    pub failed: Vec<String>,
    pub stopped: bool,
}

const PORT_CANDIDATES: [u16; 10] = [
    18731, 22731, 28731, 32731, 38731, 42731, 17310, 27310, 37310, 12731,
];

pub(crate) fn format_bind_error(bind_host: &str, port: u16, error: &std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::AddrInUse => format!(
            "端口 {port} 已被占用；模型入口必须使用固定端口，请先释放该端口或换一个端口再接入工具"
        ),
        std::io::ErrorKind::PermissionDenied => format!(
            "端口 {port} 被系统保留或禁止监听（Windows 上常见于 WSL / Hyper-V / Docker 动态保留端口区间），请更换一个端口后再开启模型路由"
        ),
        _ => format!("监听 {bind_host}:{port} 失败：{error}"),
    }
}

pub(crate) fn probe_port(bind_host: &str, port: u16) -> Result<(), String> {
    std::net::TcpListener::bind((bind_host, port))
        .map(|_| ())
        .map_err(|error| format_bind_error(bind_host, port, &error))
}

/// 推荐一个当前可绑定的空闲端口：优先跨段探测以避开 Windows 连续 100 端口的保留区间，
/// 全部不可用时向系统申请随机空闲端口。
pub fn suggest_port(bind_host: &str, current_port: u16) -> Result<u16, String> {
    for candidate in PORT_CANDIDATES {
        if candidate == current_port {
            continue;
        }
        if std::net::TcpListener::bind((bind_host, candidate)).is_ok() {
            return Ok(candidate);
        }
    }
    for _ in 0..8 {
        let listener = std::net::TcpListener::bind((bind_host, 0))
            .map_err(|error| format!("无法分配可用端口：{error}"))?;
        let actual = listener
            .local_addr()
            .map_err(|error| format!("读取分配端口失败：{error}"))?
            .port();
        if actual >= 1024 && actual != current_port {
            return Ok(actual);
        }
    }
    Err("未能找到可用端口，请手动输入 1024–65535 之间的端口".into())
}

pub fn set_gateway_port(
    app: &tauri::AppHandle,
    port: u16,
    restore_wired: bool,
) -> Result<GatewayPortOutcome, String> {
    if !(1024..=65535).contains(&port) {
        return Err("端口须在 1024–65535 之间".into());
    }
    crate::cli_switch::with_switch(|| set_gateway_port_locked(app, port, restore_wired))
}

fn set_gateway_port_locked(
    app: &tauri::AppHandle,
    port: u16,
    restore_wired: bool,
) -> Result<GatewayPortOutcome, String> {
    let settings = app.state::<crate::Cfg>().0.get();
    let old_port = settings.proxy_port;
    if port == old_port {
        return Ok(GatewayPortOutcome {
            port,
            restored: Vec::new(),
            skipped: Vec::new(),
            failed: Vec::new(),
            stopped: false,
        });
    }

    let wired = crate::gateway::escape::wired_tool_names(app);
    if !wired.is_empty() && !restore_wired {
        return Err(format!(
            "当前有 {} 个工具已接入端口 {old_port}，修改端口前需要先停止中转并还原工具配置",
            wired.len()
        ));
    }

    let bind_host = if settings.gateway_shared_lan {
        "0.0.0.0"
    } else {
        "127.0.0.1"
    };
    // 先试绑新端口：失败时不触碰任何已接入工具配置，也不中断当前监听
    probe_port(bind_host, port)?;

    if !wired.is_empty() {
        let outcome = crate::gateway::escape::restore_all(app);
        stop();
        app.state::<crate::Cfg>().0.try_update(|cfg| {
            cfg.proxy_enabled = false;
            cfg.proxy_port = port;
        })?;
        super::bridge_host::sync_after_proxy_disabled(app, port);
        let actual_bridge_port = super::bridge_host::running_port().unwrap_or(port);
        let _ = crate::gateway::direct_ops::sync_direct_bridge_ports_locked(app, actual_bridge_port);
        crate::events::settings_changed(app);
        let _ = app.emit(crate::events::GATEWAY_WIRING_CHANGED, ());
        return Ok(GatewayPortOutcome {
            port,
            restored: outcome.restored,
            skipped: outcome.skipped,
            failed: outcome.failed,
            stopped: true,
        });
    }

    match plan_port_change_action(&settings) {
        PortChangeAction::RestartProxy(mode) => {
            stop();
            app.state::<crate::Cfg>()
                .0
                .try_update(|cfg| cfg.proxy_port = port)?;
            if let Err(error) = start(app) {
                app.state::<crate::Cfg>()
                    .0
                    .update(|cfg| cfg.proxy_port = old_port);
                let _ = start(app);
                crate::events::settings_changed(app);
                return Err(error);
            }
            let actual_port = super::deps::running_port().unwrap_or(port);
            if mode == crate::gateway::Mode::Observe {
                let proxy_base = format!("http://127.0.0.1:{actual_port}");
                if let Err(error) = crate::proxy_config::apply_takeover(app, &proxy_base) {
                    eprintln!("[代理] 修改端口后更新 CLI 接管配置失败：{error}");
                }
            }
            let _ = crate::gateway::direct_ops::sync_direct_bridge_ports_locked(app, actual_port);
            crate::events::settings_changed(app);
            return Ok(GatewayPortOutcome {
                port: actual_port,
                restored: Vec::new(),
                skipped: Vec::new(),
                failed: Vec::new(),
                stopped: false,
            });
        }
        PortChangeAction::SyncBridgeOnly => {
            app.state::<crate::Cfg>()
                .0
                .try_update(|cfg| cfg.proxy_port = port)?;
            super::bridge_host::sync_after_proxy_disabled(app, port);
            let actual_bridge_port = super::bridge_host::running_port().unwrap_or(port);
            let _ = crate::gateway::direct_ops::sync_direct_bridge_ports_locked(
                app,
                actual_bridge_port,
            );
            crate::events::settings_changed(app);
            Ok(GatewayPortOutcome {
                port,
                restored: Vec::new(),
                skipped: Vec::new(),
                failed: Vec::new(),
                stopped: false,
            })
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PortChangeAction {
    RestartProxy(crate::gateway::Mode),
    SyncBridgeOnly,
}

fn plan_port_change_action(settings: &crate::settings::Settings) -> PortChangeAction {
    let (mode, _) = crate::gateway::mode_from(settings);
    if settings.proxy_enabled {
        PortChangeAction::RestartProxy(mode)
    } else {
        PortChangeAction::SyncBridgeOnly
    }
}

pub(crate) async fn bind_listener(
    bind_host: &'static str,
    port: u16,
    mode: crate::gateway::Mode,
) -> Result<(tokio::net::TcpListener, u16), String> {
    match tokio::net::TcpListener::bind((bind_host, port)).await {
        Ok(listener) => Ok((listener, port)),
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::AddrInUse | std::io::ErrorKind::PermissionDenied
            ) && mode == crate::gateway::Mode::Observe =>
        {
            let listener = tokio::net::TcpListener::bind((bind_host, 0))
                .await
                .map_err(|fallback| format!("端口 {port} 不可用，且无法分配随机端口：{fallback}"))?;
            let actual = listener
                .local_addr()
                .map_err(|e| format!("读取监听端口失败：{e}"))?
                .port();
            eprintln!("[代理] 端口 {port} 不可用，改用 {actual}");
            Ok((listener, actual))
        }
        Err(error) => Err(format_bind_error(bind_host, port, &error)),
    }
}

pub fn set_proxy(
    app: &tauri::AppHandle,
    port: u16,
    enabled: bool,
    fallback_direct: bool,
) -> Result<crate::settings::Settings, String> {
    crate::cli_switch::with_switch(|| set_proxy_locked(app, port, enabled, fallback_direct))
}

fn set_proxy_locked(
    app: &tauri::AppHandle,
    port: u16,
    enabled: bool,
    fallback_direct: bool,
) -> Result<crate::settings::Settings, String> {
    if !(1024..=65535).contains(&port) {
        return Err("端口须在 1024–65535 之间".into());
    }
    if let Ok(mut slot) = FALLBACK_REASON.lock() {
        *slot = None;
    }

    let (current_mode, _) = crate::gateway::mode_from(&app.state::<crate::Cfg>().0.get());
    if current_mode == crate::gateway::Mode::Relay {
        if !enabled {
            let outcome = crate::gateway::escape::restore_all(app);
            stop();
            let next = app.state::<crate::Cfg>().0.try_update(|settings| {
                settings.proxy_enabled = false;
                settings.proxy_port = port;
                settings.proxy_fallback_direct = fallback_direct;
            })?;
            super::bridge_host::sync_after_proxy_disabled(app, port);
            crate::events::settings_changed(app);
            if !outcome.failed.is_empty() {
                eprintln!("[模型入口] 关闭时部分工具还原失败：{}", outcome.summary());
            }
            return Ok(next);
        }
        // 深测 F2：已接入的工具指向旧端口，直接换端口会让它们全部连不上。与「模型路由 › 改端口」
        // 同一条规矩：有工具接入时先拒绝，由用户在模型路由里改端口（那里会先还原再改）。
        let old_port = app.state::<crate::Cfg>().0.get().proxy_port;
        if port != old_port {
            let wired = crate::gateway::escape::wired_tool_names(app);
            if !wired.is_empty() {
                return Err(format!(
                    "当前有 {} 个工具已接入端口 {old_port}（{}），直接改端口会让它们连不上；请到「模型路由」里修改端口，那里会先还原工具配置",
                    wired.len(),
                    wired.join("、")
                ));
            }
        }
        stop();
        let next = app.state::<crate::Cfg>().0.try_update(|settings| {
            settings.proxy_enabled = true;
            settings.proxy_port = port;
            settings.proxy_fallback_direct = fallback_direct;
        })?;
        if let Err(error) = start(app) {
            app.state::<crate::Cfg>()
                .0
                .update(|settings| settings.proxy_enabled = false);
            super::bridge_host::sync_after_proxy_disabled(app, port);
            crate::events::settings_changed(app);
            return Err(error);
        }
        let _ = crate::gateway::direct_ops::sync_direct_bridge_ports_locked(app, port);
        crate::events::settings_changed(app);
        return Ok(next);
    }

    if !enabled {
        stop();
        if let Err(error) = crate::proxy_config::restore_all_saved(app) {
            eprintln!("[代理] 还原 CLI 配置出现问题：{error}");
        }
        let next = app.state::<crate::Cfg>().0.try_update(|settings| {
            settings.proxy_enabled = false;
            settings.proxy_port = port;
            settings.proxy_fallback_direct = fallback_direct;
        })?;
        super::bridge_host::sync_after_proxy_disabled(app, port);
        let actual_bridge_port = super::bridge_host::running_port().unwrap_or(port);
        let _ = crate::gateway::direct_ops::sync_direct_bridge_ports_locked(app, actual_bridge_port);
        crate::events::settings_changed(app);
        return Ok(next);
    }

    stop();
    if let Err(error) = crate::proxy_config::restore_all_saved(app) {
        eprintln!("[代理] 重新接管前还原旧配置出现问题：{error}");
    }

    let mut originals = HashMap::new();
    let mut skipped = Vec::new();
    let db = &*app.state::<crate::Db>().0;
    for platform in [ProxyPlatform::Claude, ProxyPlatform::Codex] {
        if is_direct_wired(Some(db), platform) {
            skipped.push(format!("{}：当前为直连单一供应商模式", platform.display_name()));
            continue;
        }
        match crate::proxy_config::probe_original(platform) {
            Ok(original) => {
                originals.insert(platform, original);
            }
            Err(reason) => skipped.push(format!("{}：{reason}", platform.display_name())),
        }
    }
    if originals.is_empty() {
        return Err(format!("没有可接管的平台（{}）", skipped.join("；")));
    }

    app.state::<crate::Cfg>()
        .0
        .try_update(|settings| {
            settings.proxy_enabled = true;
            settings.proxy_port = port;
            settings.proxy_fallback_direct = fallback_direct;
            settings.proxy_claude_upstream = originals.get(&ProxyPlatform::Claude).cloned();
            settings.proxy_codex_upstream = originals.get(&ProxyPlatform::Codex).cloned();
        })
        .map_err(|error| format!("保存代理设置失败：{error}"))?;

    if let Err(error) = start(app) {
        rollback(app);
        return Err(format!("代理监听启动失败：{error}"));
    }
    let actual_port = PROXY
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(|runtime| runtime.port))
        .unwrap_or(port);
    let proxy_base = format!("http://127.0.0.1:{actual_port}");
    if let Err(error) = crate::proxy_config::apply_takeover(app, &proxy_base) {
        rollback(app);
        return Err(error);
    }
    let _ = crate::gateway::direct_ops::sync_direct_bridge_ports_locked(app, actual_port);

    let next = app.state::<crate::Cfg>().0.get();
    crate::events::settings_changed(app);
    if actual_port != port {
        eprintln!(
            "[代理] 端口 {port} 已被占用，实际监听 127.0.0.1:{actual_port}，CLI 已按实际端口接管"
        );
    } else {
        println!("[代理] 已启动 127.0.0.1:{actual_port}");
    }
    Ok(next)
}

fn rollback(app: &tauri::AppHandle) {
    if let Err(error) = crate::proxy_config::restore_all_saved(app) {
        eprintln!("[代理] 回滚还原 CLI 配置失败：{error}");
    }
    let _ = app.state::<crate::Cfg>().0.try_update(|settings| {
        settings.proxy_enabled = false;
        settings.proxy_claude_upstream = None;
        settings.proxy_codex_upstream = None;
    });
    let port = app.state::<crate::Cfg>().0.get().proxy_port;
    super::bridge_host::sync_after_proxy_disabled(app, port);
    crate::events::settings_changed(app);
}

pub(super) fn build_proxy_deps(
    app: &tauri::AppHandle,
    settings: &crate::settings::Settings,
    mode: crate::gateway::Mode,
    lan_shared: bool,
    upstreams: HashMap<ProxyPlatform, String>,
    shutdown: Arc<tokio::sync::watch::Sender<bool>>,
) -> Result<Arc<ProxyDeps>, String> {
    let client = crate::net::async_builder()
        .connect_timeout(Duration::from_secs(15))
        .pool_idle_timeout(Duration::from_secs(90))
        .pool_max_idle_per_host(16)
        .tcp_nodelay(true)
        .build()
        .map_err(|error| format!("构建上游客户端失败：{error}"))?;

    let app_for_fallback = app.clone();
    let on_fallback: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(move |reason: &str| {
        eprintln!("[代理] 上游连续不可达，自动回退直连：{reason}");
        if let Ok(mut slot) = FALLBACK_REASON.lock() {
            *slot = Some(reason.to_string());
        }
        if let Err(error) = crate::proxy_config::restore_all_saved(&app_for_fallback) {
            eprintln!("[代理] 回退还原 CLI 配置失败：{error}");
        }
        app_for_fallback
            .state::<crate::Cfg>()
            .0
            .update(|settings| {
                settings.proxy_enabled = false;
            });
        crate::events::settings_changed(&app_for_fallback);
        if let Ok(mut guard) = PROXY.lock() {
            *guard = None;
        }
    });

    let db = app.state::<crate::Db>().0.clone();
    let runtime_state = Arc::new(crate::gateway::runtime_state::GatewayRuntimeState::from_db(&db));
    let deps = Arc::new(ProxyDeps {
        client,
        db,
        upstreams,
        pending: PENDING.clone(),
        consecutive_failures: Arc::new(AtomicU32::new(0)),
        fallback_enabled: settings.proxy_fallback_direct,
        key_index: Mutex::new(KeyIndex::default()),
        shutdown,
        on_fallback,
        pool_index: if mode == crate::gateway::Mode::Relay {
            Some(Mutex::new(crate::gateway::route::PoolIndex::new()))
        } else {
            None
        },
        gateway_default_connection: if mode == crate::gateway::Mode::Relay {
            let app = app.clone();
            Some(Arc::new(move || {
                app.state::<crate::Cfg>().0.get().gateway_default_connection
            }))
        } else {
            None
        },
        affinity: if mode == crate::gateway::Mode::Relay {
            Some(Mutex::new(crate::gateway::route::Affinity::new()))
        } else {
            None
        },
        cooldowns: if mode == crate::gateway::Mode::Relay {
            Some(Mutex::new(crate::gateway::route::Cooldowns::new()))
        } else {
            None
        },
        claude_sessions: if mode == crate::gateway::Mode::Relay {
            Some(Mutex::new(ClaudeSessions::new()))
        } else {
            None
        },
        circuit_threshold: settings.gateway_circuit_threshold.max(1),
        live_circuit_threshold: {
            let app = app.clone();
            Some(Arc::new(move || {
                app.state::<crate::Cfg>()
                    .0
                    .get()
                    .gateway_circuit_threshold
                    .max(1)
            }))
        },
        on_circuit: {
            let app = app.clone();
            Arc::new(move |reason: &str| {
                if !app.state::<crate::Cfg>().0.get().gateway_auto_escape {
                    eprintln!("[网关] 连续失败达阈值，但自动逃生已关闭：{reason}");
                    return;
                }
                crate::gateway::escape::circuit_break(&app, reason);
            })
        },
        on_activity: {
            let app = app.clone();
            Arc::new(move |name: &'static str, payload: serde_json::Value| {
                let _ = app.emit(name, payload);
            })
        },
        on_quota_stale: {
            let app = app.clone();
            Arc::new(move |connection_id: &str| {
                if let Some(refresher) = QUOTA_REFRESHER.get() {
                    refresher(&app, connection_id);
                }
            })
        },
        gateway_auth_relaxed: mode == crate::gateway::Mode::Relay && !lan_shared,
        gateway_lan_shared: lan_shared,
        request_uids: Default::default(),
        runtime_state,
    });
    if mode == crate::gateway::Mode::Relay {
        deps.request_uids.prefetch(&deps.db);
        deps.runtime_state.warm(&deps.db);
    }
    Ok(deps)
}

pub fn start(app: &tauri::AppHandle) -> Result<(), String> {
    let settings = app.state::<crate::Cfg>().0.get();
    let port = settings.proxy_port;
    let (mode, mode_warn) = crate::gateway::mode_from(&settings);
    if let Some(warn) = mode_warn {
        eprintln!("[代理] {warn}");
    }
    let mut upstreams = HashMap::new();
    if mode == crate::gateway::Mode::Observe {
        if let Some(base) = settings
            .proxy_claude_upstream
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            upstreams.insert(
                ProxyPlatform::Claude,
                base.trim().trim_end_matches('/').to_string(),
            );
        }
        if let Some(base) = settings
            .proxy_codex_upstream
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            upstreams.insert(
                ProxyPlatform::Codex,
                base.trim().trim_end_matches('/').to_string(),
            );
        }
    }
    if mode == crate::gateway::Mode::Observe && upstreams.is_empty() {
        return Err("没有已接管的平台上游，无法启动".into());
    }

    let lan_shared = mode == crate::gateway::Mode::Relay && settings.gateway_shared_lan;
    let bind_host: &'static str = if lan_shared { "0.0.0.0" } else { "127.0.0.1" };

    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let shutdown = Arc::new(shutdown_tx);
    let deps = build_proxy_deps(app, &settings, mode, lan_shared, upstreams, shutdown.clone())?;
    let router = build_router(mode, deps.clone());
    match crate::gateway::allow::load(&settings.gateway_allow_ips) {
        Ok((count, source)) if count > 0 => {
            eprintln!("[网关] 来源地址白名单生效：{count} 条（来自{source}）")
        }
        Ok(_) => {}
        Err(error) => {
            eprintln!("[网关] 来源地址白名单无效，只放行本机：{error}");
            let _ = crate::gateway::allow::load(&["127.0.0.1/32".to_string()]);
        }
    }

    if lan_shared {
        eprintln!(
            "[网关] 局域网共享已开启：监听 0.0.0.0:{port}，凭据走严格校验（命名客户端 Key / 手动 Key）"
        );
    }

    super::bridge_host::stop();
    let (listener, port) = tauri::async_runtime::block_on(bind_listener(bind_host, port, mode))?;

    let signal = async move {
        let mut receiver = shutdown_rx;
        loop {
            if *receiver.borrow_and_update() {
                break;
            }
            if receiver.changed().await.is_err() {
                break;
            }
        }
    };
    tauri::async_runtime::spawn(async move {
        if let Err(error) = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .with_graceful_shutdown(signal)
        .await
        {
            eprintln!("[代理] 服务异常退出：{error}");
        }
    });

    *PROXY.lock().expect("代理状态锁") = Some(Arc::new(ProxyRuntime {
        port,
        mode,
        shutdown,
        deps,
    }));
    Ok(())
}

pub(crate) fn build_router(mode: crate::gateway::Mode, deps: Arc<ProxyDeps>) -> Router {
    match mode {
        crate::gateway::Mode::Observe => {
            let observe = Router::new()
                .fallback(forward)
                .layer(DefaultBodyLimit::max(REQUEST_BODY_LIMIT))
                .with_state(deps.clone());
            crate::gateway::direct_bridge::router(deps).merge(observe)
        }
        crate::gateway::Mode::Relay => crate::gateway::server::router(deps),
    }
}

pub fn startup(app: &tauri::AppHandle) {
    crate::gateway::escape::startup(app);
    let settings = app.state::<crate::Cfg>().0.get();
    if settings.proxy_enabled {
        if let Err(error) = set_proxy(
            app,
            settings.proxy_port,
            true,
            settings.proxy_fallback_direct,
        ) {
            eprintln!("[代理] 启动恢复失败，保持直连：{error}");
        } else {
            println!("[代理] 已按上次设置恢复接管（端口 {}）", settings.proxy_port);
        }
    }
    heal_orphans(app);
    super::bridge_host::sync_on_startup(app);
}

pub(crate) fn heal_orphans(app: &tauri::AppHandle) {
    let _ = crate::cli_switch::with_switch(|| {
        heal_orphans_locked(app);
        Ok::<(), String>(())
    });
}

fn heal_orphans_locked(app: &tauri::AppHandle) {
    const MIN_HEAL_INTERVAL: Duration = Duration::from_secs(10);
    static LAST_HEAL: LazyLock<Mutex<Option<Instant>>> = LazyLock::new(|| Mutex::new(None));
    if let Ok(mut last) = LAST_HEAL.lock() {
        if last.is_some_and(|t| t.elapsed() < MIN_HEAL_INTERVAL) {
            return;
        }
        *last = Some(Instant::now());
    }

    let settings = app.state::<crate::Cfg>().0.get();
    let runtime = PROXY.lock().ok().and_then(|guard| guard.clone());
    heal_observed_orphans(&settings, runtime.as_deref());
}

pub(crate) fn heal_observed_orphans(
    settings: &crate::settings::Settings,
    runtime: Option<&ProxyRuntime>,
) {
    let mode = runtime
        .map(|rt| rt.mode)
        .unwrap_or_else(|| crate::gateway::mode_from(settings).0);
    if mode == crate::gateway::Mode::Relay {
        return;
    }
    let port = settings.proxy_port;
    for (platform, saved) in [
        (ProxyPlatform::Claude, settings.proxy_claude_upstream.clone()),
        (ProxyPlatform::Codex, settings.proxy_codex_upstream.clone()),
    ] {
        if runtime.is_some_and(|rt| rt.deps.upstreams.contains_key(&platform)) {
            continue;
        }
        let Ok(Some(current)) = crate::proxy_config::read_current_base(platform) else {
            continue;
        };
        if !is_self_base(&current, port) {
            continue;
        }
        match saved.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(original) => {
                if let Err(error) =
                    crate::proxy_config::restore_platform(platform, Some(original), port)
                {
                    eprintln!("[代理] 清理 {} 残留失败：{error}", platform.display_name());
                } else {
                    println!(
                        "[代理] 检测到 {} 配置指向已停止的代理（疑似外部工具回写），已自动还原直连",
                        platform.display_name()
                    );
                }
            }
            None => {
                eprintln!(
                    "[代理] {} 配置指向本机代理但无已保存上游，无法自动还原；请手动改回网关地址或重启 CC Switch",
                    platform.display_name()
                );
            }
        }
    }
}

pub fn on_config_changed(app: &tauri::AppHandle) {
    let _ = crate::cli_switch::with_switch(|| {
        on_config_changed_locked(app);
        Ok::<(), String>(())
    });
}

fn on_config_changed_locked(app: &tauri::AppHandle) {
    heal_orphans_locked(app);
    let Some(runtime) = PROXY.lock().expect("代理状态锁").clone() else {
        return;
    };
    if follow_external_configs_checked(
        &app.state::<crate::Cfg>().0,
        &runtime,
        Some(&*app.state::<crate::Db>().0),
    ) {
        crate::events::settings_changed(app);
    }
}

#[cfg(test)]
pub(crate) fn follow_external_configs(
    store: &crate::settings::Store,
    runtime: &ProxyRuntime,
) -> bool {
    follow_external_configs_checked(store, runtime, None)
}

fn is_direct_wired(db: Option<&Mutex<rusqlite::Connection>>, platform: ProxyPlatform) -> bool {
    let Some(db) = db else { return false };
    let agent = match platform {
        ProxyPlatform::Claude => "claude-code",
        ProxyPlatform::Codex => "codex",
    };
    let Ok(conn) = db.lock() else { return false };
    crate::gateway::wiring_store::load(&conn, agent)
        .is_some_and(|record| record.state != "idle" && record.is_direct())
}

pub(crate) fn follow_external_configs_checked(
    store: &crate::settings::Store,
    runtime: &ProxyRuntime,
    db: Option<&Mutex<rusqlite::Connection>>,
) -> bool {
    if runtime.mode == crate::gateway::Mode::Relay {
        return false;
    }
    let proxy_base = format!("http://127.0.0.1:{}", runtime.port);
    let mut changed = false;
    for platform in [ProxyPlatform::Claude, ProxyPlatform::Codex] {
        if is_direct_wired(db, platform) {
            continue;
        }
        if !runtime.deps.upstreams.contains_key(&platform) {
            continue;
        }
        let Ok(current) = crate::proxy_config::read_current_base(platform) else {
            continue;
        };
        match current.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(value) if is_self_base(value, runtime.port) => {}
            Some(external) => {
                let normalized = external.trim().trim_end_matches('/').to_string();
                if let Err(error) = crate::proxy_config::write_proxy_base(platform, &proxy_base) {
                    eprintln!(
                        "[代理] 跟随外部切换失败（{}）：{error}",
                        platform.display_name()
                    );
                    continue;
                }
                if store
                    .try_update(|settings| set_upstream(settings, platform, Some(normalized)))
                    .is_ok()
                {
                    changed = true;
                    println!(
                        "[代理] {} 上游已跟随外部配置更新并保持接管",
                        platform.display_name()
                    );
                }
            }
            None => {
                if let Err(error) =
                    crate::proxy_config::restore_platform(platform, None, runtime.port)
                {
                    eprintln!(
                        "[代理] 放弃 {} 接管时清理失败：{error}",
                        platform.display_name()
                    );
                    continue;
                }
                if store
                    .try_update(|settings| set_upstream(settings, platform, None))
                    .is_ok()
                {
                    changed = true;
                    println!("[代理] {} 已切回官方直连，放弃接管", platform.display_name());
                }
            }
        }
    }
    changed
}

fn set_upstream(
    settings: &mut crate::settings::Settings,
    platform: ProxyPlatform,
    value: Option<String>,
) {
    match platform {
        ProxyPlatform::Claude => settings.proxy_claude_upstream = value,
        ProxyPlatform::Codex => settings.proxy_codex_upstream = value,
    }
}

pub fn shutdown_and_restore(app: &tauri::AppHandle) {
    let Some(store) = app.try_state::<crate::Cfg>() else {
        stop();
        super::bridge_host::stop();
        return;
    };
    let settings = store.0.get();
    let mode = PROXY
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(|rt| rt.mode))
        .unwrap_or_else(|| crate::gateway::mode_from(&settings).0);
    if mode == crate::gateway::Mode::Relay {
        let result = crate::cli_switch::with_switch(|| {
            let outcome = crate::gateway::escape::restore_all(app);
            if outcome.failed.is_empty() {
                Ok(())
            } else {
                Err(outcome.summary())
            }
        });
        if let Err(error) = result {
            eprintln!("[模型入口] 退出还原失败：{error}");
        }
        stop();
        super::bridge_host::stop();
        return;
    }
    stop();
    super::bridge_host::stop();
    if settings.proxy_claude_upstream.is_some() || settings.proxy_codex_upstream.is_some() {
        if let Err(error) = crate::proxy_config::restore_all_saved(app) {
            eprintln!("[代理] 退出还原失败：{error}");
        }
    }
}

#[derive(serde::Serialize)]
pub struct ProxyStatus {
    pub running: bool,
    pub port: u16,
    pub fallback_reason: Option<String>,
    pub last_error: Option<String>,
    pub claude_upstream: Option<String>,
    pub codex_upstream: Option<String>,
    pub claude_taken_over: bool,
    pub codex_taken_over: bool,
}

pub fn status(app: &tauri::AppHandle) -> ProxyStatus {
    let settings = app.state::<crate::Cfg>().0.get();
    let runtime = PROXY.lock().ok().and_then(|guard| guard.clone());
    let observing = runtime
        .as_ref()
        .is_some_and(|rt| rt.mode == crate::gateway::Mode::Observe);
    ProxyStatus {
        running: runtime.is_some(),
        port: settings.proxy_port,
        fallback_reason: FALLBACK_REASON.lock().ok().and_then(|slot| slot.clone()),
        last_error: LAST_ERROR.lock().ok().and_then(|slot| slot.clone()),
        claude_upstream: settings.proxy_claude_upstream.clone(),
        codex_upstream: settings.proxy_codex_upstream.clone(),
        claude_taken_over: observing && settings.proxy_claude_upstream.is_some(),
        codex_taken_over: observing && settings.proxy_codex_upstream.is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_direct_wired_reads_agent_id_column_and_skips_observe_takeover() {
        const ROOT: &str = "JOLU_HOST_DIRECT_TEST_ROOT";
        let dir = match std::env::var_os(ROOT) {
            Some(v) => std::path::PathBuf::from(v),
            None => {
                let dir = std::env::temp_dir().join(format!(
                    "jolu-host-direct-{}-{}",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_nanos()
                ));
                std::fs::create_dir_all(dir.join("claude")).unwrap();
                std::fs::create_dir_all(dir.join("codex")).unwrap();
                let test_name = format!(
                    "{}::is_direct_wired_reads_agent_id_column_and_skips_observe_takeover",
                    module_path!().trim_start_matches("jolu_lib::")
                );
                let output = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", &test_name, "--nocapture"])
                    .env(ROOT, &dir)
                    .env("CLAUDE_CONFIG_DIR", dir.join("claude"))
                    .env("CODEX_HOME", dir.join("codex"))
                    .output()
                    .unwrap();
                let _ = std::fs::remove_dir_all(&dir);
                assert!(
                    output.status.success(),
                    "{}\n{}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                );
                return;
            }
        };

        let conn = crate::db::open(&dir.join("jolu.db")).unwrap();
        conn.execute(
            "INSERT INTO agent_wiring(agent_id, instance_id, owner, state, original_json, applied_json, token, wired_ms)
             VALUES('claude-code', 'inst-1', 'direct', 'wired', NULL, NULL, NULL, 100)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO agent_wiring(agent_id, instance_id, owner, state, original_json, applied_json, token, wired_ms)
             VALUES('codex', 'inst-1', 'none', 'wired', NULL, '{\"base\":\"https://direct-codex.example/v1\",\"wiring_mode\":\"direct\"}', NULL, 100)",
            [],
        )
        .unwrap();

        let db = Arc::new(Mutex::new(conn));
        assert!(!is_direct_wired(None, ProxyPlatform::Claude));
        assert!(is_direct_wired(Some(&db), ProxyPlatform::Claude));
        assert!(is_direct_wired(Some(&db), ProxyPlatform::Codex));

        std::fs::write(
            dir.join("claude/settings.json"),
            serde_json::json!({
                "env": {
                    "ANTHROPIC_BASE_URL": "https://direct-claude.example",
                    "ANTHROPIC_AUTH_TOKEN": "sk-direct-claude"
                }
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            dir.join("codex/config.toml"),
            "model_provider = \"jolu\"\n[model_providers.jolu]\nbase_url = \"https://direct-codex.example/v1\"\n",
        )
        .unwrap();

        let store = crate::settings::Store::load(&dir.join("settings"));
        store
            .try_update(|s| {
                s.proxy_mode = "observe".into();
                s.proxy_port = 12731;
                s.proxy_claude_upstream = Some("https://old-claude.example".into());
                s.proxy_codex_upstream = Some("https://old-codex.example/v1".into());
            })
            .unwrap();

        let mut deps = Arc::try_unwrap(super::super::deps::detached_deps(db.clone()))
            .ok()
            .expect("detached_deps has single ref");
        deps.upstreams = HashMap::from([
            (ProxyPlatform::Claude, "https://old-claude.example".into()),
            (ProxyPlatform::Codex, "https://old-codex.example/v1".into()),
        ]);
        let runtime = ProxyRuntime {
            port: 12731,
            mode: crate::gateway::Mode::Observe,
            shutdown: deps.shutdown.clone(),
            deps: Arc::new(deps),
        };

        let changed = follow_external_configs_checked(&store, &runtime, Some(&db));
        assert!(!changed, "直连中的 Claude Code 与 Codex 必须跳过观测模式接管");
        assert_eq!(
            crate::proxy_config::read_current_base(ProxyPlatform::Claude)
                .unwrap()
                .as_deref(),
            Some("https://direct-claude.example")
        );
        assert_eq!(
            crate::proxy_config::read_current_base(ProxyPlatform::Codex)
                .unwrap()
                .as_deref(),
            Some("https://direct-codex.example/v1")
        );
        assert_eq!(
            store.get().proxy_claude_upstream.as_deref(),
            Some("https://old-claude.example")
        );
        assert_eq!(
            store.get().proxy_codex_upstream.as_deref(),
            Some("https://old-codex.example/v1")
        );

        {
            let conn = db.lock().unwrap();
            crate::gateway::wiring_store::mark_idle(&conn, "claude-code").unwrap();
            let relay_applied = crate::gateway::wiring_store::Applied {
                base: "http://127.0.0.1:12731".into(),
                wiring_mode: Some(crate::gateway::wiring_store::WiringMode::Relay),
                ..Default::default()
            };
            crate::gateway::wiring_store::mark_pending(
                &conn,
                "codex",
                "inst-1",
                "relay",
                None,
                &relay_applied,
                Some("jolu-codex.inst-1"),
            )
            .unwrap();
            crate::gateway::wiring_store::mark_wired(&conn, "codex", 200).unwrap();
        }
        assert!(!is_direct_wired(Some(&db), ProxyPlatform::Claude));
        assert!(!is_direct_wired(Some(&db), ProxyPlatform::Codex));

        let changed = follow_external_configs_checked(&store, &runtime, Some(&db));
        assert!(changed, "idle 与 relay 记录不再跳过观测模式接管");
        assert_eq!(
            crate::proxy_config::read_current_base(ProxyPlatform::Claude)
                .unwrap()
                .as_deref(),
            Some("http://127.0.0.1:12731")
        );
        assert_eq!(
            crate::proxy_config::read_current_base(ProxyPlatform::Codex)
                .unwrap()
                .as_deref(),
            Some("http://127.0.0.1:12731")
        );
        assert_eq!(
            store.get().proxy_claude_upstream.as_deref(),
            Some("https://direct-claude.example")
        );
        assert_eq!(
            store.get().proxy_codex_upstream.as_deref(),
            Some("https://direct-codex.example/v1")
        );
    }

    #[test]
    fn port_change_action_restarts_both_relay_and_observe_when_proxy_enabled() {
        let mut settings = crate::settings::Settings::default();
        settings.proxy_enabled = false;
        settings.proxy_mode = "observe".into();
        assert_eq!(plan_port_change_action(&settings), PortChangeAction::SyncBridgeOnly);

        settings.proxy_enabled = true;
        settings.proxy_mode = "observe".into();
        assert_eq!(
            plan_port_change_action(&settings),
            PortChangeAction::RestartProxy(crate::gateway::Mode::Observe)
        );

        settings.proxy_mode = "relay".into();
        assert_eq!(
            plan_port_change_action(&settings),
            PortChangeAction::RestartProxy(crate::gateway::Mode::Relay)
        );
    }
}
