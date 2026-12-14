//! 通用 MCP 配置管理 IPC 命令壳层（1 期 + 1.5 期项目级与单工具开关 + 2 期网关汇聚）。

use tauri::{Emitter, Manager};

use crate::app::state::{with_app_reader, Cfg, Db};
use crate::library::mcp;

fn current_hub_config(app: &tauri::AppHandle) -> mcp::McpHubConfig {
    let settings = app.state::<Cfg>().0.get();
    let running_deps = crate::proxy::running_deps();
    let gateway_running = running_deps.is_some() && settings.proxy_mode == "relay";
    let hub_agents = if settings.mcp_hub_agents.is_empty() {
        mcp::MCP_AGENTS.iter().map(|s| (*s).to_string()).collect()
    } else {
        settings.mcp_hub_agents.clone()
    };
    mcp::McpHubConfig {
        enabled: settings.mcp_hub_enabled,
        gateway_running,
        gateway_port: settings.proxy_port,
        lan_shared: settings.gateway_shared_lan,
        hub_agents,
    }
}

fn skills_project_dirs(app: &tauri::AppHandle) -> Vec<String> {
    let Ok(dir) = crate::skills::data_dir(app) else {
        return Vec::new();
    };
    crate::skills::load_config(&dir).projects
}

struct CachedMcpOverview {
    hub_key: (bool, bool, u16, bool, Vec<String>),
    cached_at: std::time::Instant,
    overview: mcp::McpOverview,
}

static MCP_OVERVIEW_CACHE: std::sync::LazyLock<std::sync::Mutex<Option<CachedMcpOverview>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(None));

fn invalidate_mcp_overview_cache() {
    if let Ok(mut guard) = MCP_OVERVIEW_CACHE.lock() {
        *guard = None;
    }
}

#[tauri::command]
pub(crate) async fn mcp_overview(app: tauri::AppHandle) -> Result<mcp::McpOverview, String> {
    let backup_dir = crate::commands::agents::custom_backup_dir(&app)?;
    let hub_cfg = current_hub_config(&app);
    let hub_key = (
        hub_cfg.enabled,
        hub_cfg.gateway_running,
        hub_cfg.gateway_port,
        hub_cfg.lan_shared,
        hub_cfg.hub_agents.clone(),
    );
    if let Ok(guard) = MCP_OVERVIEW_CACHE.lock() {
        if let Some(entry) = guard.as_ref() {
            if entry.hub_key == hub_key && entry.cached_at.elapsed() < std::time::Duration::from_secs(6) {
                return Ok(entry.overview.clone());
            }
        }
    }
    let app_for_projects = app.clone();
    let overview = with_app_reader(&app, move |conn| {
        let projects = skills_project_dirs(&app_for_projects);
        mcp::overview_with_hub(conn, &backup_dir, &hub_cfg, &projects)
    })
    .await?;
    if let Ok(mut guard) = MCP_OVERVIEW_CACHE.lock() {
        *guard = Some(CachedMcpOverview {
            hub_key,
            cached_at: std::time::Instant::now(),
            overview: overview.clone(),
        });
    }
    Ok(overview)
}

#[tauri::command]
pub(crate) async fn mcp_preview_diff(
    app: tauri::AppHandle,
    input: mcp::McpServerInput,
) -> Result<mcp::McpDiffPlan, String> {
    let hub_cfg = current_hub_config(&app);
    with_app_reader(&app, move |conn| mcp::preview_save(conn, &input, &hub_cfg)).await
}

#[tauri::command]
pub(crate) async fn mcp_save(
    app: tauri::AppHandle,
    input: mcp::McpServerInput,
) -> Result<mcp::McpSyncOutcome, String> {
    let backup_dir = crate::commands::agents::custom_backup_dir(&app)?;
    let hub_cfg = current_hub_config(&app);
    let name = input.name.trim().to_string();
    let app_work = app.clone();
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        crate::cli_switch::with_switch(|| {
            let db = app_work.state::<Db>();
            let conn = db.0.lock().map_err(|_| "数据库不可用".to_string())?;
            mcp::save_server(&conn, &backup_dir, &input, &hub_cfg)
        })
        .map_err(|error| format!("另一实例正在修改工具配置：{error}"))
    })
    .await
    .map_err(|e| e.to_string())??;
    if !outcome.server.server.enabled {
        mcp::runtime::global_runtime().restart_server(&name).await;
    }
    invalidate_mcp_overview_cache();
    let _ = app.emit(crate::events::LIBRARY_CHANGED, ());
    Ok(outcome)
}

#[tauri::command]
pub(crate) async fn mcp_set_enabled(
    app: tauri::AppHandle,
    name: String,
    enabled: bool,
) -> Result<mcp::McpSyncOutcome, String> {
    let backup_dir = crate::commands::agents::custom_backup_dir(&app)?;
    let hub_cfg = current_hub_config(&app);
    let app_work = app.clone();
    let name_work = name.clone();
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        crate::cli_switch::with_switch(|| {
            let db = app_work.state::<Db>();
            let conn = db.0.lock().map_err(|_| "数据库不可用".to_string())?;
            mcp::set_enabled(&conn, &backup_dir, &name_work, enabled, &hub_cfg)
        })
        .map_err(|error| format!("另一实例正在修改工具配置：{error}"))
    })
    .await
    .map_err(|e| e.to_string())??;
    if !enabled {
        mcp::runtime::global_runtime().restart_server(&name).await;
    }
    invalidate_mcp_overview_cache();
    let _ = app.emit(crate::events::LIBRARY_CHANGED, ());
    Ok(outcome)
}

#[tauri::command]
pub(crate) async fn mcp_delete(
    app: tauri::AppHandle,
    name: String,
) -> Result<Vec<mcp::McpAgentOutcome>, String> {
    let backup_dir = crate::commands::agents::custom_backup_dir(&app)?;
    let hub_cfg = current_hub_config(&app);
    let app_work = app.clone();
    let name_work = name.clone();
    let outcomes = tauri::async_runtime::spawn_blocking(move || {
        crate::cli_switch::with_switch(|| {
            let db = app_work.state::<Db>();
            let conn = db.0.lock().map_err(|_| "数据库不可用".to_string())?;
            mcp::delete_server(&conn, &backup_dir, &name_work, &hub_cfg)
        })
        .map_err(|error| format!("另一实例正在修改工具配置：{error}"))
    })
    .await
    .map_err(|e| e.to_string())??;
    mcp::runtime::global_runtime().restart_server(&name).await;
    invalidate_mcp_overview_cache();
    let _ = app.emit(crate::events::LIBRARY_CHANGED, ());
    Ok(outcomes)
}

#[tauri::command]
pub(crate) async fn mcp_resolve_target(
    app: tauri::AppHandle,
    name: String,
    agent: String,
    action: String,
) -> Result<mcp::McpSyncOutcome, String> {
    let backup_dir = crate::commands::agents::custom_backup_dir(&app)?;
    let hub_cfg = current_hub_config(&app);
    let app_work = app.clone();
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        crate::cli_switch::with_switch(|| {
            let db = app_work.state::<Db>();
            let conn = db.0.lock().map_err(|_| "数据库不可用".to_string())?;
            mcp::resolve_target(&conn, &backup_dir, &name, &agent, &action, &hub_cfg)
        })
        .map_err(|error| format!("另一实例正在修改工具配置：{error}"))
    })
    .await
    .map_err(|e| e.to_string())??;
    invalidate_mcp_overview_cache();
    let _ = app.emit(crate::events::LIBRARY_CHANGED, ());
    Ok(outcome)
}

#[tauri::command]
pub(crate) async fn mcp_import_scan(app: tauri::AppHandle) -> Result<mcp::McpImportPreview, String> {
    let app_for_projects = app.clone();
    with_app_reader(&app, move |conn| {
        let projects: Vec<String> = mcp::store::collect_projects(conn, &skills_project_dirs(&app_for_projects))
            .into_iter()
            .map(|p| p.path)
            .collect();
        mcp::import_scan(conn, &projects)
    })
    .await
}

#[tauri::command]
pub(crate) async fn mcp_import_apply(
    app: tauri::AppHandle,
    choices: Vec<mcp::McpImportChoice>,
) -> Result<mcp::McpImportOutcome, String> {
    let app_work = app.clone();
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        let db = app_work.state::<Db>();
        let conn = db.0.lock().map_err(|_| "数据库不可用".to_string())?;
        let projects: Vec<String> = mcp::store::collect_projects(&conn, &skills_project_dirs(&app_work))
            .into_iter()
            .map(|p| p.path)
            .collect();
        mcp::import_apply(&conn, &projects, &choices)
    })
    .await
    .map_err(|e| e.to_string())??;
    invalidate_mcp_overview_cache();
    let _ = app.emit(crate::events::LIBRARY_CHANGED, ());
    Ok(outcome)
}

#[tauri::command]
pub(crate) async fn mcp_hub_preview(
    app: tauri::AppHandle,
    enabled: bool,
    agents: Option<Vec<String>>,
) -> Result<mcp::McpDiffPlan, String> {
    let mut cfg = current_hub_config(&app);
    cfg.enabled = enabled;
    if let Some(list) = agents {
        cfg.hub_agents = list
            .into_iter()
            .filter(|a| mcp::format::is_supported_agent(a))
            .collect();
    }
    with_app_reader(&app, move |conn| mcp::preview_hub(conn, &cfg)).await
}

#[tauri::command]
pub(crate) async fn mcp_hub_set(
    app: tauri::AppHandle,
    enabled: bool,
    agents: Option<Vec<String>>,
) -> Result<mcp::McpHubOutcome, String> {
    let backup_dir = crate::commands::agents::custom_backup_dir(&app)?;
    let mut next_cfg = current_hub_config(&app);
    next_cfg.enabled = enabled;
    if let Some(list) = agents {
        next_cfg.hub_agents = list
            .into_iter()
            .filter(|a| mcp::format::is_supported_agent(a))
            .collect();
    }
    let saved_agents = next_cfg.hub_agents.clone();
    let app_work = app.clone();
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        crate::cli_switch::with_switch(|| {
            let db = app_work.state::<Db>();
            let conn = db.0.lock().map_err(|_| "数据库不可用".to_string())?;
            mcp::apply_hub(&conn, &backup_dir, &next_cfg)
        })
        .map_err(|error| format!("另一实例正在修改工具配置：{error}"))
    })
    .await
    .map_err(|e| e.to_string())??;

    let _ = app.state::<Cfg>().0.try_update(|settings| {
        settings.mcp_hub_enabled = enabled;
        settings.mcp_hub_agents = saved_agents.clone();
    });
    if !enabled {
        mcp::runtime::global_runtime().stop_all().await;
    }
    crate::events::settings_changed(&app);
    invalidate_mcp_overview_cache();
    let _ = app.emit(crate::events::LIBRARY_CHANGED, ());
    Ok(outcome)
}

#[tauri::command]
pub(crate) async fn mcp_probe_tools(
    app: tauri::AppHandle,
    name: String,
) -> Result<mcp::McpProbeOutcome, String> {
    let name_read = name.clone();
    let server = with_app_reader(&app, move |conn| {
        mcp::store::get_server(conn, &name_read)?
            .ok_or_else(|| format!("未找到 MCP 条目「{name_read}」"))
    })
    .await?;
    let tools = mcp::runtime::global_runtime().probe_server(&server).await?;
    let probed_ms = chrono::Utc::now().timestamp_millis();
    let tools_write = tools.clone();
    let name_write = name.clone();
    crate::app::state::with_app_database(&app, move |conn| {
        mcp::ensure_ready(conn)?;
        mcp::store::update_cached_tools(conn, &name_write, &tools_write, probed_ms)
    })
    .await?;
    invalidate_mcp_overview_cache();
    let _ = app.emit(crate::events::LIBRARY_CHANGED, ());
    Ok(mcp::McpProbeOutcome {
        server: name,
        tools,
        probed_ms,
    })
}

#[tauri::command]
pub(crate) async fn mcp_restart_process(
    app: tauri::AppHandle,
    name: String,
) -> Result<(), String> {
    mcp::runtime::global_runtime().restart_server(&name).await;
    invalidate_mcp_overview_cache();
    let _ = app.emit(crate::events::LIBRARY_CHANGED, ());
    Ok(())
}

#[tauri::command]
pub(crate) async fn mcp_save_projects(
    app: tauri::AppHandle,
    projects: Vec<String>,
) -> Result<Vec<mcp::McpProjectEntry>, String> {
    let app_work = app.clone();
    let list = tauri::async_runtime::spawn_blocking(move || {
        let dir = crate::skills::data_dir(&app_work)?;
        // 与 Skills 页共用 skills.json：在同一把锁里重新读取后再改（深测 D3）
        let cfg = crate::skills::with_config(&dir, crate::skills::Config::default(), |cfg| {
            crate::skills::set_projects_with(cfg, projects)?;
            crate::skills::save_config(&dir, cfg)?;
            Ok(cfg.clone())
        })?;
        let db = app_work.state::<Db>();
        let conn = db.0.lock().map_err(|_| "数据库不可用".to_string())?;
        Ok::<_, String>(mcp::store::collect_projects(&conn, &cfg.projects))
    })
    .await
    .map_err(|e| e.to_string())??;
    invalidate_mcp_overview_cache();
    let _ = app.emit(crate::events::LIBRARY_CHANGED, ());
    Ok(list)
}
