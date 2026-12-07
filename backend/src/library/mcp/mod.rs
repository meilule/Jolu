pub mod client;
pub mod format;
pub mod hub_sync;
pub mod import;
pub mod on_demand;
pub mod runtime;
pub mod store;
pub mod sync;
pub mod types;

#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use rusqlite::Connection;

pub use types::{
    McpAgentDiff, McpAgentMeta, McpAgentOutcome, McpDiffPlan, McpHubAgentStatus, McpHubConfig,
    McpHubOutcome, McpHubState, McpImportCandidate, McpImportChoice, McpImportOutcome,
    McpImportPreview, McpImportSource, McpOverview, McpProbeOutcome, McpProcessStatus,
    McpProjectEntry, McpServerInput, McpServerRecord, McpServerView, McpSyncOutcome,
    McpTargetView, McpToolInfo, McpTransport, MCP_AGENTS, MCP_HUB_ENTRY_NAME,
};

fn builtin_search_cmd() -> Option<(String, Vec<String>)> {
    crate::library::search_entry_command().ok()
}

pub fn ensure_ready(conn: &Connection) -> Result<(), String> {
    store::ensure_builtin_and_migrate(conn, &format::default_config_path, builtin_search_cmd())
}

pub fn overview(conn: &Connection, backup_dir: &Path) -> Result<McpOverview, String> {
    overview_with_hub(conn, backup_dir, &McpHubConfig::default(), &[])
}

pub fn overview_with_hub(
    conn: &Connection,
    backup_dir: &Path,
    hub_cfg: &McpHubConfig,
    skills_projects: &[String],
) -> Result<McpOverview, String> {
    let rt = runtime::global_runtime();
    overview_at_full(
        conn,
        &format::default_config_path,
        backup_dir,
        builtin_search_cmd(),
        hub_cfg,
        skills_projects,
        Some(&rt),
    )
}

pub fn overview_at(
    conn: &Connection,
    path_of: &impl Fn(&str) -> Option<PathBuf>,
    backup_dir: &Path,
    builtin_cmd: Option<(String, Vec<String>)>,
) -> Result<McpOverview, String> {
    overview_at_full(
        conn,
        path_of,
        backup_dir,
        builtin_cmd,
        &McpHubConfig::default(),
        &[],
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn overview_at_full(
    conn: &Connection,
    path_of: &impl Fn(&str) -> Option<PathBuf>,
    backup_dir: &Path,
    builtin_cmd: Option<(String, Vec<String>)>,
    hub_cfg: &McpHubConfig,
    skills_projects: &[String],
    rt: Option<&runtime::McpRuntime>,
) -> Result<McpOverview, String> {
    store::ensure_builtin_and_migrate(conn, path_of, builtin_cmd)?;
    let records = store::list_servers(conn)?;
    let servers = records
        .iter()
        .map(|rec| sync::inspect_server_view_with_hub(conn, path_of, rec, hub_cfg, rt))
        .collect();
    let agents = format::agent_meta_list(path_of);
    let projects = store::collect_projects(conn, skills_projects);
    let hub = hub_sync::inspect_hub_state(conn, path_of, hub_cfg, &records, rt);
    Ok(McpOverview {
        servers,
        agents,
        projects,
        hub,
        backup_dir: crate::gateway::wiring_diff::display_path(backup_dir),
    })
}

pub fn preview_save(
    conn: &Connection,
    input: &McpServerInput,
    hub_cfg: &McpHubConfig,
) -> Result<McpDiffPlan, String> {
    preview_save_at_full(conn, &format::default_config_path, input, builtin_search_cmd(), hub_cfg)
}

pub fn preview_save_at(
    conn: &Connection,
    path_of: &impl Fn(&str) -> Option<PathBuf>,
    input: &McpServerInput,
    builtin_cmd: Option<(String, Vec<String>)>,
) -> Result<McpDiffPlan, String> {
    preview_save_at_full(conn, path_of, input, builtin_cmd, &McpHubConfig::default())
}

pub fn preview_save_at_full(
    conn: &Connection,
    path_of: &impl Fn(&str) -> Option<PathBuf>,
    input: &McpServerInput,
    builtin_cmd: Option<(String, Vec<String>)>,
    hub_cfg: &McpHubConfig,
) -> Result<McpDiffPlan, String> {
    store::ensure_builtin_and_migrate(conn, path_of, builtin_cmd)?;
    let record = resolve_draft_record(conn, input)?;
    let scope = normalize_scope(&input.scope);
    let project_dirs = normalize_projects(&input.project_dirs);
    let selected = selected_agents_set(&input.targets);
    let force: BTreeSet<String> = input.force_agents.iter().cloned().collect();
    let (plan, _, _, _) = sync::build_sync_plan_scoped(
        conn,
        path_of,
        &record,
        &scope,
        &project_dirs,
        &selected,
        &force,
        hub_cfg,
    );
    Ok(plan)
}

pub fn save_server(
    conn: &Connection,
    backup_dir: &Path,
    input: &McpServerInput,
    hub_cfg: &McpHubConfig,
) -> Result<McpSyncOutcome, String> {
    let rt = runtime::global_runtime();
    save_server_at_full(
        conn,
        &format::default_config_path,
        Some(backup_dir),
        input,
        builtin_search_cmd(),
        hub_cfg,
        Some(&rt),
    )
}

pub fn save_server_at(
    conn: &Connection,
    path_of: &impl Fn(&str) -> Option<PathBuf>,
    backup_dir: Option<&Path>,
    input: &McpServerInput,
    builtin_cmd: Option<(String, Vec<String>)>,
) -> Result<McpSyncOutcome, String> {
    save_server_at_full(
        conn,
        path_of,
        backup_dir,
        input,
        builtin_cmd,
        &McpHubConfig::default(),
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn save_server_at_full(
    conn: &Connection,
    path_of: &impl Fn(&str) -> Option<PathBuf>,
    backup_dir: Option<&Path>,
    input: &McpServerInput,
    builtin_cmd: Option<(String, Vec<String>)>,
    hub_cfg: &McpHubConfig,
    rt: Option<&runtime::McpRuntime>,
) -> Result<McpSyncOutcome, String> {
    store::ensure_builtin_and_migrate(conn, path_of, builtin_cmd)?;
    let record = resolve_draft_record(conn, input)?;
    let scope = normalize_scope(&input.scope);
    let project_dirs = normalize_projects(&input.project_dirs);
    let selected = selected_agents_set(&input.targets);
    let force: BTreeSet<String> = input.force_agents.iter().cloned().collect();

    store::upsert_server(conn, &record)?;
    let target_vec: Vec<String> = selected.iter().cloned().collect();
    store::replace_server_targets(conn, &record.name, &scope, &project_dirs, &target_vec)?;

    let (_, writes, ops, pre_outcomes) = sync::build_sync_plan_scoped(
        conn,
        path_of,
        &record,
        &scope,
        &project_dirs,
        &selected,
        &force,
        hub_cfg,
    );
    let outcomes = sync::apply_file_and_record_ops(conn, backup_dir, &writes, &ops, pre_outcomes)?;
    let server = sync::inspect_server_view_with_hub(conn, path_of, &record, hub_cfg, rt);
    Ok(McpSyncOutcome { server, outcomes })
}

fn resolve_draft_record(conn: &Connection, input: &McpServerInput) -> Result<McpServerRecord, String> {
    let existing = store::get_server(conn, input.name.trim())?;
    if let Some(prev) = existing.as_ref().filter(|r| r.source == "builtin") {
        let mut record = prev.clone();
        record.enabled = input.enabled;
        if !input.note.trim().is_empty() {
            record.note = input.note.trim().to_string();
        }
        record.hub_mode = if input.hub_mode.trim().eq_ignore_ascii_case("direct") {
            "direct".into()
        } else {
            "auto".into()
        };
        let mut disabled: Vec<String> = input
            .disabled_tools
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        disabled.sort();
        disabled.dedup();
        record.disabled_tools = disabled;
        record.updated_ms = chrono::Utc::now().timestamp_millis();
        return Ok(record);
    }
    let mut record = format::validate_server_input(input)?;
    if let Some(prev) = existing {
        record.source = prev.source;
        record.cached_tools = prev.cached_tools;
        record.tools_probed_ms = prev.tools_probed_ms;
    }
    Ok(record)
}

pub fn set_enabled(
    conn: &Connection,
    backup_dir: &Path,
    name: &str,
    enabled: bool,
    hub_cfg: &McpHubConfig,
) -> Result<McpSyncOutcome, String> {
    let rt = runtime::global_runtime();
    set_enabled_at_full(
        conn,
        &format::default_config_path,
        Some(backup_dir),
        name,
        enabled,
        builtin_search_cmd(),
        hub_cfg,
        Some(&rt),
    )
}

pub fn set_enabled_at(
    conn: &Connection,
    path_of: &impl Fn(&str) -> Option<PathBuf>,
    backup_dir: Option<&Path>,
    name: &str,
    enabled: bool,
    builtin_cmd: Option<(String, Vec<String>)>,
) -> Result<McpSyncOutcome, String> {
    set_enabled_at_full(
        conn,
        path_of,
        backup_dir,
        name,
        enabled,
        builtin_cmd,
        &McpHubConfig::default(),
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn set_enabled_at_full(
    conn: &Connection,
    path_of: &impl Fn(&str) -> Option<PathBuf>,
    backup_dir: Option<&Path>,
    name: &str,
    enabled: bool,
    builtin_cmd: Option<(String, Vec<String>)>,
    hub_cfg: &McpHubConfig,
    rt: Option<&runtime::McpRuntime>,
) -> Result<McpSyncOutcome, String> {
    store::ensure_builtin_and_migrate(conn, path_of, builtin_cmd)?;
    let mut record = store::get_server(conn, name)?
        .ok_or_else(|| format!("未找到 MCP 条目「{name}」"))?;
    record.enabled = enabled;
    record.updated_ms = chrono::Utc::now().timestamp_millis();
    store::set_server_enabled(conn, name, enabled)?;

    let (scope, project_dirs, selected) = store::list_server_scope_targets(conn, name);
    let force = BTreeSet::new();
    let (_, writes, ops, pre_outcomes) = sync::build_sync_plan_scoped(
        conn,
        path_of,
        &record,
        &scope,
        &project_dirs,
        &selected,
        &force,
        hub_cfg,
    );
    let outcomes = sync::apply_file_and_record_ops(conn, backup_dir, &writes, &ops, pre_outcomes)?;
    let server = sync::inspect_server_view_with_hub(conn, path_of, &record, hub_cfg, rt);
    Ok(McpSyncOutcome { server, outcomes })
}

pub fn delete_server(
    conn: &Connection,
    backup_dir: &Path,
    name: &str,
    hub_cfg: &McpHubConfig,
) -> Result<Vec<McpAgentOutcome>, String> {
    delete_server_at_full(conn, &format::default_config_path, Some(backup_dir), name, builtin_search_cmd(), hub_cfg)
}

pub fn delete_server_at(
    conn: &Connection,
    path_of: &impl Fn(&str) -> Option<PathBuf>,
    backup_dir: Option<&Path>,
    name: &str,
    builtin_cmd: Option<(String, Vec<String>)>,
) -> Result<Vec<McpAgentOutcome>, String> {
    delete_server_at_full(conn, path_of, backup_dir, name, builtin_cmd, &McpHubConfig::default())
}

pub fn delete_server_at_full(
    conn: &Connection,
    path_of: &impl Fn(&str) -> Option<PathBuf>,
    backup_dir: Option<&Path>,
    name: &str,
    builtin_cmd: Option<(String, Vec<String>)>,
    hub_cfg: &McpHubConfig,
) -> Result<Vec<McpAgentOutcome>, String> {
    store::ensure_builtin_and_migrate(conn, path_of, builtin_cmd)?;
    let mut record = store::get_server(conn, name)?
        .ok_or_else(|| format!("未找到 MCP 条目「{name}」"))?;
    if record.source == "builtin" {
        return Err("内置条目 jolu-search 不可删除，可通过总开关停用".into());
    }
    record.enabled = false;
    let empty = BTreeSet::new();
    let (_, writes, ops, pre_outcomes) = sync::build_sync_plan_scoped(
        conn,
        path_of,
        &record,
        "global",
        &[],
        &empty,
        &empty,
        hub_cfg,
    );
    let outcomes = sync::apply_file_and_record_ops(conn, backup_dir, &writes, &ops, pre_outcomes)?;
    for row in store::list_applied_for_server(conn, name) {
        let _ = store::delete_applied(conn, &row.agent, &PathBuf::from(&row.path), name);
    }
    store::delete_server_row(conn, name)?;
    Ok(outcomes)
}

pub fn resolve_target(
    conn: &Connection,
    backup_dir: &Path,
    name: &str,
    agent: &str,
    action: &str,
    hub_cfg: &McpHubConfig,
) -> Result<McpSyncOutcome, String> {
    let rt = runtime::global_runtime();
    resolve_target_at_full(
        conn,
        &format::default_config_path,
        Some(backup_dir),
        name,
        agent,
        action,
        builtin_search_cmd(),
        hub_cfg,
        Some(&rt),
    )
}

pub fn resolve_target_at(
    conn: &Connection,
    path_of: &impl Fn(&str) -> Option<PathBuf>,
    backup_dir: Option<&Path>,
    name: &str,
    agent: &str,
    action: &str,
    builtin_cmd: Option<(String, Vec<String>)>,
) -> Result<McpSyncOutcome, String> {
    resolve_target_at_full(
        conn,
        path_of,
        backup_dir,
        name,
        agent,
        action,
        builtin_cmd,
        &McpHubConfig::default(),
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn resolve_target_at_full(
    conn: &Connection,
    path_of: &impl Fn(&str) -> Option<PathBuf>,
    backup_dir: Option<&Path>,
    name: &str,
    agent: &str,
    action: &str,
    builtin_cmd: Option<(String, Vec<String>)>,
    hub_cfg: &McpHubConfig,
    rt: Option<&runtime::McpRuntime>,
) -> Result<McpSyncOutcome, String> {
    store::ensure_builtin_and_migrate(conn, path_of, builtin_cmd)?;
    let record = store::get_server(conn, name)?
        .ok_or_else(|| format!("未找到 MCP 条目「{name}」"))?;
    if !format::is_supported_agent(agent) {
        return Err(format!("不支持的 Agent：{agent}"));
    }
    let (scope, project_dirs, mut selected) = store::list_server_scope_targets(conn, name);
    match action {
        "overwrite" => {
            selected.insert(agent.to_string());
            let targets: Vec<String> = selected.iter().cloned().collect();
            store::replace_server_targets(conn, name, &scope, &project_dirs, &targets)?;
            let mut force = BTreeSet::new();
            force.insert(agent.to_string());
            let (_, writes, ops, pre_outcomes) = sync::build_sync_plan_scoped(
                conn,
                path_of,
                &record,
                &scope,
                &project_dirs,
                &selected,
                &force,
                hub_cfg,
            );
            let outcomes = sync::apply_file_and_record_ops(conn, backup_dir, &writes, &ops, pre_outcomes)?;
            let server = sync::inspect_server_view_with_hub(conn, path_of, &record, hub_cfg, rt);
            Ok(McpSyncOutcome { server, outcomes })
        }
        "release" => {
            store::remove_target(conn, name, agent)?;
            for row in store::list_applied_for_server(conn, name) {
                if row.agent == agent {
                    let _ = store::delete_applied(conn, agent, &PathBuf::from(&row.path), name);
                }
            }
            let server = sync::inspect_server_view_with_hub(conn, path_of, &record, hub_cfg, rt);
            Ok(McpSyncOutcome {
                server,
                outcomes: vec![McpAgentOutcome {
                    agent: agent.to_string(),
                    status: "released".into(),
                    message: Some("已交还给用户管理，原配置文件保持不变".into()),
                }],
            })
        }
        other => Err(format!("不支持的冲突处理动作：{other}")),
    }
}

pub fn preview_hub(conn: &Connection, next_cfg: &McpHubConfig) -> Result<McpDiffPlan, String> {
    ensure_ready(conn)?;
    let (plan, _, _, _) = hub_sync::plan_hub_reconcile(conn, &format::default_config_path, next_cfg)?;
    Ok(plan)
}

pub fn apply_hub(
    conn: &Connection,
    backup_dir: &Path,
    next_cfg: &McpHubConfig,
) -> Result<McpHubOutcome, String> {
    ensure_ready(conn)?;
    let outcomes = hub_sync::apply_hub_reconcile(conn, &format::default_config_path, Some(backup_dir), next_cfg)?;
    let records = store::list_servers(conn)?;
    let rt = runtime::global_runtime();
    let hub = hub_sync::inspect_hub_state(conn, &format::default_config_path, next_cfg, &records, Some(&rt));
    Ok(McpHubOutcome { hub, outcomes })
}

pub fn import_scan(conn: &Connection, project_dirs: &[String]) -> Result<McpImportPreview, String> {
    ensure_ready(conn)?;
    Ok(import::import_scan_with_projects(&format::default_config_path, conn, project_dirs))
}

pub fn import_apply(
    conn: &Connection,
    project_dirs: &[String],
    choices: &[McpImportChoice],
) -> Result<McpImportOutcome, String> {
    ensure_ready(conn)?;
    import::import_apply_with_projects(&format::default_config_path, conn, project_dirs, choices)
}

pub fn restore_all_mcp(conn: &Connection) -> Vec<String> {
    sync::restore_all_mcp_at(&format::default_config_path, conn)
}

fn normalize_scope(raw: &str) -> String {
    if raw.trim().eq_ignore_ascii_case("project") {
        "project".into()
    } else {
        "global".into()
    }
}

fn normalize_projects(dirs: &[String]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    for d in dirs {
        let norm = format::normalize_project_dir(d);
        if !norm.is_empty() {
            seen.insert(norm);
        }
    }
    seen.into_iter().collect()
}

fn selected_agents_set(targets: &[String]) -> BTreeSet<String> {
    targets
        .iter()
        .filter(|a| format::is_supported_agent(a))
        .cloned()
        .collect()
}
