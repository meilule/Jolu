//! 独立的 `Bridge-Only` 环回监听器生命周期管理。
//!
//! 当模型路由未开启、但存在活跃 `DirectBridge` 接线时，仅监听 `127.0.0.1:{port}`，
//! 挂载 `/direct/{agent}/...` 与 512 MiB `DefaultBodyLimit`，绝不启用 `observe::forward`
//! 也不挂载 Relay `/v1/*`。

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::Duration;

use axum::extract::DefaultBodyLimit;
use axum::Router;
use tauri::Manager;

use super::deps::{ProxyDeps, REQUEST_BODY_LIMIT};

struct BridgeRuntime {
    #[allow(dead_code)]
    port: u16,
    shutdown: Arc<tokio::sync::watch::Sender<bool>>,
    abort: tokio::task::AbortHandle,
    done: Arc<(Mutex<bool>, Condvar)>,
    done_notify: Arc<tokio::sync::Notify>,
    #[allow(dead_code)]
    deps: Arc<ProxyDeps>,
}

struct DoneSignal {
    cvar: Arc<(Mutex<bool>, Condvar)>,
    notify: Arc<tokio::sync::Notify>,
}

impl Drop for DoneSignal {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.cvar;
        if let Ok(mut guard) = lock.lock() {
            *guard = true;
            cvar.notify_all();
        }
        self.notify.notify_waiters();
    }
}

static BRIDGE_HOST: LazyLock<Mutex<Option<BridgeRuntime>>> = LazyLock::new(|| Mutex::new(None));

pub(crate) fn build_bridge_router(deps: Arc<ProxyDeps>) -> Router {
    crate::gateway::direct_bridge::router(deps)
        .layer(DefaultBodyLimit::max(REQUEST_BODY_LIMIT))
}

#[allow(dead_code)]
pub(crate) fn running_port() -> Option<u16> {
    BRIDGE_HOST.lock().ok()?.as_ref().map(|rt| rt.port)
}

#[allow(dead_code)]
pub(crate) fn active_bridge_port() -> Option<u16> {
    if super::running_port().is_some() {
        super::running_port()
    } else {
        running_port()
    }
}

#[allow(dead_code)]
pub(crate) fn is_running() -> bool {
    running_port().is_some()
}

pub(crate) fn is_direct_bridge_applied_json(applied_json: Option<&str>) -> bool {
    let Some(raw) = applied_json.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
        return false;
    };
    val.get("wiring_mode").and_then(|v| v.as_str()) == Some("direct_bridge")
        || val.get("mode").and_then(|v| v.as_str()) == Some("direct_bridge")
}

pub(crate) fn active_bridge_agents(conn: &rusqlite::Connection) -> Vec<String> {
    let Ok(mut stmt) = conn.prepare(
        "SELECT agent_id, applied_json FROM agent_wiring WHERE state = 'wired' ORDER BY agent_id",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
    }) else {
        return Vec::new();
    };
    rows.flatten()
        .filter(|(_, json)| is_direct_bridge_applied_json(json.as_deref()))
        .map(|(agent, _)| agent)
        .collect()
}

pub(crate) fn has_active_bridges(conn: &rusqlite::Connection) -> bool {
    !active_bridge_agents(conn).is_empty()
}

pub(crate) fn stop() {
    let runtime = BRIDGE_HOST
        .lock()
        .ok()
        .and_then(|mut guard| guard.take());
    let Some(runtime) = runtime else {
        return;
    };
    let _ = runtime.shutdown.send(true);
    let done = runtime.done.clone();
    let (lock, cvar) = &*done;
    let mut finished = false;
    if let Ok(guard) = lock.lock() {
        if *guard {
            finished = true;
        } else if let Ok((after, _)) =
            cvar.wait_timeout_while(guard, Duration::from_millis(40), |done| !*done)
        {
            finished = *after;
        }
    }
    if !finished {
        runtime.abort.abort();
        if let Ok(guard) = lock.lock() {
            if !*guard {
                let _ = cvar.wait_timeout_while(guard, Duration::from_millis(200), |done| !*done);
            }
        }
    }
}

pub(crate) async fn stop_async() {
    let runtime = BRIDGE_HOST
        .lock()
        .ok()
        .and_then(|mut guard| guard.take());
    let Some(runtime) = runtime else {
        return;
    };
    let _ = runtime.shutdown.send(true);
    let is_done = || {
        runtime
            .done
            .0
            .lock()
            .map(|g| *g)
            .unwrap_or(true)
    };
    if !is_done() {
        let _ = tokio::time::timeout(
            Duration::from_millis(40),
            runtime.done_notify.notified(),
        )
        .await;
    }
    if !is_done() {
        runtime.abort.abort();
        let _ = tokio::time::timeout(
            Duration::from_millis(200),
            runtime.done_notify.notified(),
        )
        .await;
    }
}

pub(crate) async fn bind_bridge_listener(
    preferred_port: u16,
) -> Result<(tokio::net::TcpListener, u16), String> {
    let mut last_err = None;
    for attempt in 0..10 {
        let addr = format!("127.0.0.1:{preferred_port}");
        match tokio::net::TcpListener::bind(&addr).await {
            Ok(listener) => {
                let bound = listener
                    .local_addr()
                    .map(|a| a.port())
                    .unwrap_or(preferred_port);
                return Ok((listener, bound));
            }
            Err(err)
                if err.kind() == std::io::ErrorKind::AddrInUse && attempt < 9 =>
            {
                last_err = Some(err);
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            Err(err) => {
                last_err = Some(err);
                break;
            }
        }
    }
    if let Some(err) = last_err {
        eprintln!(
            "[单连接桥接] 首选端口 127.0.0.1:{preferred_port} 不可用（{err}），改用系统分配回环端口"
        );
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("单连接桥接监听器绑定失败：{e}"))?;
    let bound = listener
        .local_addr()
        .map(|a| a.port())
        .map_err(|e| format!("读取单连接桥接端口失败：{e}"))?;
    Ok((listener, bound))
}

pub(crate) async fn start_with_deps(
    deps: Arc<ProxyDeps>,
    shutdown: Arc<tokio::sync::watch::Sender<bool>>,
    shutdown_rx: tokio::sync::watch::Receiver<bool>,
    preferred_port: u16,
) -> Result<u16, String> {
    stop_async().await;
    let (listener, port) = bind_bridge_listener(preferred_port).await?;
    let router = build_bridge_router(deps.clone());
    let done = Arc::new((Mutex::new(false), Condvar::new()));
    let done_notify = Arc::new(tokio::sync::Notify::new());
    let done_for_task = done.clone();
    let notify_for_task = done_notify.clone();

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

    let handle = tokio::spawn(async move {
        let _signal_on_drop = DoneSignal {
            cvar: done_for_task,
            notify: notify_for_task,
        };
        if let Err(error) = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(signal)
        .await
        {
            eprintln!("[单连接桥接] 服务异常退出：{error}");
        }
    });
    let abort = handle.abort_handle();

    if let Ok(mut guard) = BRIDGE_HOST.lock() {
        *guard = Some(BridgeRuntime {
            port,
            shutdown,
            abort,
            done,
            done_notify,
            deps,
        });
    }
    Ok(port)
}

pub(crate) fn start(app: &tauri::AppHandle, preferred_port: u16) -> Result<u16, String> {
    let settings = app.state::<crate::Cfg>().0.get();
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let shutdown = Arc::new(shutdown_tx);
    let deps = super::host::build_proxy_deps(
        app,
        &settings,
        crate::gateway::Mode::Relay,
        false,
        HashMap::new(),
        shutdown.clone(),
    )?;
    deps.request_uids.prefetch(&deps.db);
    deps.runtime_state.warm(&deps.db);
    tauri::async_runtime::block_on(start_with_deps(
        deps,
        shutdown,
        shutdown_rx,
        preferred_port,
    ))
}

pub(crate) fn sync_after_proxy_disabled(app: &tauri::AppHandle, port: u16) {
    let active = {
        let db = &*app.state::<crate::Db>().0;
        db.lock()
            .map(|conn| has_active_bridges(&conn))
            .unwrap_or(false)
    };
    if active {
        match start(app, port) {
            Ok(actual_port) => {
                for warn in
                    crate::gateway::direct_ops::sync_direct_bridge_ports_locked(app, actual_port)
                {
                    eprintln!("[单连接桥接] {warn}");
                }
            }
            Err(err) => eprintln!("[单连接桥接] 切回 Bridge-Only 监听失败：{err}"),
        }
    } else {
        stop();
    }
}

pub(crate) fn sync_on_startup(app: &tauri::AppHandle) {
    if let Some(port) = super::running_port() {
        stop();
        let _ = crate::cli_switch::with_switch(|| {
            for warn in crate::gateway::direct_ops::sync_direct_bridge_ports_locked(app, port) {
                eprintln!("[单连接桥接] 启动校准 Bridge 端口：{warn}");
            }
            Ok::<(), String>(())
        });
        return;
    }
    let settings = app.state::<crate::Cfg>().0.get();
    let _ = crate::cli_switch::with_switch(|| {
        sync_after_proxy_disabled(app, settings.proxy_port);
        Ok::<(), String>(())
    });
}
