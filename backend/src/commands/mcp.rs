//! 通用 MCP 配置管理 IPC 命令壳层（1 期 + 1.5 期项目级与单工具开关 + 2 期网关汇聚）。

use tauri::{Emitter, Manager};

use crate::app::state::{Cfg, Db};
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

#[tauri::command]
pub(crate) fn mcp_overview(app: tauri::AppHandle) -> Result<mcp::McpOverview, String> {
    let backup_dir = crate::commands::agents::custom_backup_dir(&app)?;
    let hub_cfg = current_hub_config(&app);
    let projects = skills_project_dirs(&app);
    let db = app.state::<Db>();
    let conn = db.0.lock().map_err(|_| "数据库不可用".to_string())?;
    mcp::overview_with_hub(&conn, &backup_dir, &hub_cfg, &projects)
}

#[tauri::command]
pub(crate) fn mcp_preview_diff(
    app: tauri::AppHandle,
    input: mcp::McpServerInput,
) -> Result<mcp::McpDiffPlan, String> {
    let hub_cfg = current_hub_config(&app);
    let db = app.state::<Db>();
    let conn = db.0.lock().map_err(|_| "数据库不可用".to_string())?;
    mcp::preview_save(&conn, &input, &hub_cfg)
}

#[tauri::command]
pub(crate) async fn mcp_save(
    app: tauri::AppHandle,
    input: mcp::McpServerInput,
) -> Result<mcp::McpSyncOutcome, String> {
    let backup_dir = crate::commands::agents::custom_backup_dir(&app)?;
    let hub_cfg = current_hub_config(&app);
    let name = input.name.trim().to_string();
    let outcome = crate::cli_switch::with_switch(|| {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|_| "数据库不可用".to_string())?;
        mcp::save_server(&conn, &backup_dir, &input, &hub_cfg)
    })
    .map_err(|error| format!("另一实例正在修改工具配置：{error}"))?;
    if !outcome.server.server.enabled {
        mcp::runtime::global_runtime().restart_server(&name).await;
    }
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
    let outcome = crate::cli_switch::with_switch(|| {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|_| "数据库不可用".to_string())?;
        mcp::set_enabled(&conn, &backup_dir, &name, enabled, &hub_cfg)
    })
    .map_err(|error| format!("另一实例正在修改工具配置：{error}"))?;
    if !enabled {
        mcp::runtime::global_runtime().restart_server(&name).await;
    }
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
    let outcomes = crate::cli_switch::with_switch(|| {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|_| "数据库不可用".to_string())?;
        mcp::delete_server(&conn, &backup_dir, &name, &hub_cfg)
    })
    .map_err(|error| format!("另一实例正在修改工具配置：{error}"))?;
    mcp::runtime::global_runtime().restart_server(&name).await;
    let _ = app.emit(crate::events::LIBRARY_CHANGED, ());
    Ok(outcomes)
}

#[tauri::command]
pub(crate) fn mcp_resolve_target(
    app: tauri::AppHandle,
    name: String,
    agent: String,
    action: String,
) -> Result<mcp::McpSyncOutcome, String> {
    let backup_dir = crate::commands::agents::custom_backup_dir(&app)?;
    let hub_cfg = current_hub_config(&app);
    let outcome = crate::cli_switch::with_switch(|| {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|_| "数据库不可用".to_string())?;
        mcp::resolve_target(&conn, &backup_dir, &name, &agent, &action, &hub_cfg)
    })
    .map_err(|error| format!("另一实例正在修改工具配置：{error}"))?;
    let _ = app.emit(crate::events::LIBRARY_CHANGED, ());
    Ok(outcome)
}

#[tauri::command]
pub(crate) fn mcp_import_scan(app: tauri::AppHandle) -> Result<mcp::McpImportPreview, String> {
    let db = app.state::<Db>();
    let conn = db.0.lock().map_err(|_| "数据库不可用".to_string())?;
    let projects: Vec<String> = mcp::store::collect_projects(&conn, &skills_project_dirs(&app))
        .into_iter()
        .map(|p| p.path)
        .collect();
    mcp::import_scan(&conn, &projects)
}

#[tauri::command]
pub(crate) fn mcp_import_apply(
    app: tauri::AppHandle,
    choices: Vec<mcp::McpImportChoice>,
) -> Result<mcp::McpImportOutcome, String> {
    let db = app.state::<Db>();
    let conn = db.0.lock().map_err(|_| "数据库不可用".to_string())?;
    let projects: Vec<String> = mcp::store::collect_projects(&conn, &skills_project_dirs(&app))
        .into_iter()
        .map(|p| p.path)
        .collect();
    let outcome = mcp::import_apply(&conn, &projects, &choices)?;
    let _ = app.emit(crate::events::LIBRARY_CHANGED, ());
    Ok(outcome)
}

#[tauri::command]
pub(crate) fn mcp_hub_preview(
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
    let db = app.state::<Db>();
    let conn = db.0.lock().map_err(|_| "数据库不可用".to_string())?;
    mcp::preview_hub(&conn, &cfg)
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
    let outcome = crate::cli_switch::with_switch(|| {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|_| "数据库不可用".to_string())?;
        mcp::apply_hub(&conn, &backup_dir, &next_cfg)
    })
    .map_err(|error| format!("另一实例正在修改工具配置：{error}"))?;

    let saved_agents = next_cfg.hub_agents.clone();
    let _ = app.state::<Cfg>().0.try_update(|settings| {
        settings.mcp_hub_enabled = enabled;
        settings.mcp_hub_agents = saved_agents.clone();
    });
    if !enabled {
        mcp::runtime::global_runtime().stop_all().await;
    }
    crate::events::settings_changed(&app);
    let _ = app.emit(crate::events::LIBRARY_CHANGED, ());
    Ok(outcome)
}

#[tauri::command]
pub(crate) async fn mcp_probe_tools(
    app: tauri::AppHandle,
    name: String,
) -> Result<mcp::McpProbeOutcome, String> {
    let server = {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|_| "数据库不可用".to_string())?;
        mcp::ensure_ready(&conn)?;
        mcp::store::get_server(&conn, &name)?
            .ok_or_else(|| format!("未找到 MCP 条目「{name}」"))?
    };
    let tools = mcp::runtime::global_runtime().probe_server(&server).await?;
    let probed_ms = chrono::Utc::now().timestamp_millis();
    {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|_| "数据库不可用".to_string())?;
        mcp::store::update_cached_tools(&conn, &name, &tools, probed_ms)?;
    }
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
    let _ = app.emit(crate::events::LIBRARY_CHANGED, ());
    Ok(())
}

#[tauri::command]
pub(crate) fn mcp_save_projects(
    app: tauri::AppHandle,
    projects: Vec<String>,
) -> Result<Vec<mcp::McpProjectEntry>, String> {
    let dir = crate::skills::data_dir(&app)?;
    // 与 Skills 页共用 skills.json：在同一把锁里重新读取后再改（深测 D3）
    let cfg = crate::skills::with_config(&dir, crate::skills::Config::default(), |cfg| {
        crate::skills::set_projects_with(cfg, projects)?;
        crate::skills::save_config(&dir, cfg)?;
        Ok(cfg.clone())
    })?;
    let db = app.state::<Db>();
    let conn = db.0.lock().map_err(|_| "数据库不可用".to_string())?;
    let list = mcp::store::collect_projects(&conn, &cfg.projects);
    let _ = app.emit(crate::events::LIBRARY_CHANGED, ());
    Ok(list)
}
