use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use super::format::{
    build_hub_record, check_agent_compatibility, entry_hash_for_server, entry_hash_from_value,
    normalize_project_dir, project_config_path, project_unsupported_reason, render_file_remove,
    render_file_upsert, server_uses_env_refs, supports_env_refs, supports_sse,
};
use super::runtime::McpRuntime;
use super::store::{self, AppliedRow};
use super::types::{
    McpAgentDiff, McpAgentOutcome, McpDiffPlan, McpHubConfig, McpServerRecord, McpServerView,
    McpTargetView, McpTransport, MCP_AGENTS, MCP_HUB_ENTRY_NAME,
};
use crate::gateway::wiring_diff::{diff_file, display_path};
use crate::library::{agent_key, agents};

#[derive(Debug, Clone)]
pub(crate) struct PlannedAppliedOp {
    pub agent: String,
    pub scope: String,
    pub path: PathBuf,
    pub entry_name: String,
    pub new_hash: Option<String>,
    pub action: String,
}

pub(crate) struct PlannedFileWrite {
    pub path: PathBuf,
    pub after_text: String,
}

pub fn hub_enabled_for_agent(cfg: &McpHubConfig, agent: &str) -> bool {
    if !cfg.enabled {
        return false;
    }
    if cfg.hub_agents.is_empty() {
        return MCP_AGENTS.contains(&agent);
    }
    cfg.hub_agents.iter().any(|a| a == agent)
}

pub fn server_uses_hub_for_agent(cfg: &McpHubConfig, server: &McpServerRecord, agent: &str) -> bool {
    server.hub_mode == "auto" && hub_enabled_for_agent(cfg, agent)
}

pub fn inspect_server_view(
    conn: &Connection,
    path_of: &impl Fn(&str) -> Option<PathBuf>,
    server: &McpServerRecord,
) -> McpServerView {
    inspect_server_view_with_hub(conn, path_of, server, &McpHubConfig::default(), None)
}

pub fn inspect_server_view_with_hub(
    conn: &Connection,
    path_of: &impl Fn(&str) -> Option<PathBuf>,
    server: &McpServerRecord,
    hub_cfg: &McpHubConfig,
    runtime: Option<&McpRuntime>,
) -> McpServerView {
    let (scope, project_dirs, selected_set) = store::list_server_scope_targets(conn, &server.name);
    let uses_env = server_uses_env_refs(server);
    let mut targets = Vec::with_capacity(MCP_AGENTS.len());
    let mut synced_count = 0usize;
    let mut attention_count = 0usize;
    let mut any_via_hub = false;

    for agent in MCP_AGENTS {
        let selected = selected_set.contains(*agent);
        let via_hub = server_uses_hub_for_agent(hub_cfg, server, agent);
        if selected && via_hub {
            any_via_hub = true;
        }
        let view = inspect_single_target(
            conn,
            path_of,
            server,
            agent,
            &scope,
            &project_dirs,
            selected,
            uses_env,
            via_hub,
            hub_cfg,
        );
        if view.status == "synced" {
            synced_count += 1;
        } else if matches!(
            view.status.as_str(),
            "user_modified" | "foreign_conflict" | "error" | "hub_offline"
        ) {
            attention_count += 1;
        }
        targets.push(view);
    }

    let effective_mode = if hub_cfg.enabled && server.hub_mode == "auto" && (any_via_hub || selected_set.is_empty()) {
        "hub".to_string()
    } else {
        "direct".to_string()
    };

    let (runtime_running, runtime_calls_today, runtime_error) = runtime
        .and_then(|rt| rt.server_stats(&server.name))
        .unwrap_or((false, 0, None));

    McpServerView {
        builtin: server.source == "builtin",
        uses_env_refs: uses_env,
        scope,
        project_dirs,
        effective_mode,
        server: server.clone(),
        targets,
        synced_count,
        attention_count,
        runtime_running,
        runtime_calls_today,
        runtime_error,
    }
}

#[allow(clippy::too_many_arguments)]
fn inspect_single_target(
    conn: &Connection,
    path_of: &impl Fn(&str) -> Option<PathBuf>,
    server: &McpServerRecord,
    agent: &str,
    scope: &str,
    project_dirs: &[String],
    selected: bool,
    uses_env: bool,
    via_hub: bool,
    hub_cfg: &McpHubConfig,
) -> McpTargetView {
    let env_ref_blocked = !via_hub && uses_env && !supports_env_refs(agent);
    let transport_blocked = !via_hub && server.transport == McpTransport::Sse && !supports_sse(agent);
    let target_paths = resolve_target_paths(path_of, agent, scope, project_dirs);

    let shown_path = target_paths
        .first()
        .map(|(_, p)| display_path(p))
        .or_else(|| path_of(agent).map(|p| display_path(&p)))
        .unwrap_or_default();

    if scope == "project" {
        if let Some(reason) = project_unsupported_reason(agent) {
            return McpTargetView {
                agent: agent.to_string(),
                selected,
                status: if selected { "incompatible".into() } else { "unselected".into() },
                detail: selected.then(|| reason.to_string()),
                path: shown_path,
                env_ref_blocked,
                transport_blocked,
                via_hub,
            };
        }
    }

    if via_hub {
        let (status, detail) = inspect_hub_target_state(
            conn,
            agent,
            selected,
            server.enabled,
            &target_paths,
            hub_cfg,
        );
        return McpTargetView {
            agent: agent.to_string(),
            selected,
            status,
            detail,
            path: shown_path,
            env_ref_blocked: false,
            transport_blocked: false,
            via_hub: true,
        };
    }

    if target_paths.is_empty() {
        let msg = if scope == "project" {
            "请至少选择一个项目目录"
        } else {
            "无法定位用户配置目录"
        };
        return McpTargetView {
            agent: agent.to_string(),
            selected,
            status: if selected { "pending".into() } else { "unselected".into() },
            detail: selected.then(|| msg.to_string()),
            path: shown_path,
            env_ref_blocked,
            transport_blocked,
            via_hub: false,
        };
    }

    let mut worst_status = "unselected".to_string();
    let mut worst_detail: Option<String> = None;
    let mut all_synced = selected && server.enabled;

    for (_, path) in &target_paths {
        let applied = store::get_applied(conn, agent, path, &server.name);
        let disk_hash = read_entry_hash(path, agent, &server.name);
        let (st, det) = match disk_hash {
            Err(reason) => ("error".to_string(), Some(reason)),
            Ok(on_disk) => classify_target_state(server, agent, selected, applied.as_ref(), on_disk.as_deref()),
        };
        if st != "synced" {
            all_synced = false;
        }
        if status_priority(&st) > status_priority(&worst_status) {
            worst_status = st;
            worst_detail = det;
        }
    }

    if all_synced {
        worst_status = "synced".into();
        worst_detail = None;
    }

    McpTargetView {
        agent: agent.to_string(),
        selected,
        status: worst_status,
        detail: worst_detail,
        path: shown_path,
        env_ref_blocked,
        transport_blocked,
        via_hub: false,
    }
}

fn inspect_hub_target_state(
    conn: &Connection,
    agent: &str,
    selected: bool,
    enabled: bool,
    target_paths: &[(Option<String>, PathBuf)],
    hub_cfg: &McpHubConfig,
) -> (String, Option<String>) {
    if !selected {
        return ("unselected".into(), None);
    }
    if !enabled {
        return ("disabled_preserved".into(), Some("已停用，重新启用后立即通过汇聚生效".into()));
    }
    if target_paths.is_empty() {
        return ("pending".into(), Some("请至少选择一个项目目录".into()));
    }
    if !hub_cfg.gateway_running {
        return ("hub_offline".into(), Some("模型路由网关未运行，汇聚工具暂不可用".into()));
    }
    for (proj_opt, path) in target_paths {
        let hub_rec = build_hub_record(agent, hub_cfg.gateway_port, proj_opt.as_deref());
        let wanted_hash = match entry_hash_for_server(agent, &hub_rec) {
            Ok(h) => h,
            Err(e) => return ("error".into(), Some(e)),
        };
        let applied = store::get_applied(conn, agent, path, MCP_HUB_ENTRY_NAME);
        let disk = read_entry_hash(path, agent, MCP_HUB_ENTRY_NAME);
        match (applied, disk) {
            (_, Err(e)) => return ("error".into(), Some(e)),
            (None, Ok(Some(_))) => {
                return (
                    "foreign_conflict".into(),
                    Some("配置中已存在同名 jolu-hub 条目，未自动覆盖".into()),
                );
            }
            (Some(_), Ok(Some(actual))) if actual == wanted_hash => {}
            _ => return ("pending".into(), Some("汇聚入口尚未写入或端口变更，待同步".into())),
        }
    }
    ("synced".into(), None)
}

fn status_priority(st: &str) -> u8 {
    match st {
        "error" => 7,
        "user_modified" => 6,
        "foreign_conflict" => 5,
        "hub_offline" => 5,
        "incompatible" => 4,
        "pending" => 3,
        "pending_remove" => 3,
        "disabled_preserved" => 2,
        "synced" => 1,
        _ => 0,
    }
}

pub(crate) fn resolve_target_paths(
    path_of: &impl Fn(&str) -> Option<PathBuf>,
    agent: &str,
    scope: &str,
    project_dirs: &[String],
) -> Vec<(Option<String>, PathBuf)> {
    if scope == "project" {
        project_dirs
            .iter()
            .filter_map(|raw| {
                let norm = normalize_project_dir(raw);
                let path = project_config_path(agent, &norm)?;
                Some((Some(norm), path))
            })
            .collect()
    } else {
        path_of(agent)
            .map(|p| vec![(None, p)])
            .unwrap_or_default()
    }
}

fn classify_target_state(
    server: &McpServerRecord,
    agent: &str,
    selected: bool,
    applied: Option<&AppliedRow>,
    on_disk_hash: Option<&str>,
) -> (String, Option<String>) {
    if let Some(app) = applied {
        if let Some(actual) = on_disk_hash {
            if actual != app.entry_hash {
                return (
                    "user_modified".into(),
                    Some("本机配置中的该条目已被手动修改，自动同步会跳过以防覆盖".into()),
                );
            }
        }
    }

    if !selected {
        if applied.is_some() && on_disk_hash.is_some() {
            return ("pending_remove".into(), Some("取消勾选后将从该工具移除".into()));
        }
        return ("unselected".into(), None);
    }

    if let Err(reason) = check_agent_compatibility(agent, server) {
        return ("incompatible".into(), Some(reason));
    }

    if !server.enabled {
        return ("disabled_preserved".into(), Some("已停用，重新启用后自动恢复同步".into()));
    }

    let desired_hash = match entry_hash_for_server(agent, server) {
        Ok(h) => h,
        Err(reason) => return ("incompatible".into(), Some(reason)),
    };

    match (applied, on_disk_hash) {
        (Some(_), Some(actual)) if actual == desired_hash => ("synced".into(), None),
        (Some(_), Some(_)) => ("pending".into(), Some("配置已更新，保存后同步".into())),
        (Some(_), None) => ("pending".into(), Some("配置文件中已不存在，同步时将重新写入".into())),
        (None, Some(_)) => (
            "foreign_conflict".into(),
            Some("配置中已存在同名外部条目，未由 Jolu 接管".into()),
        ),
        (None, None) => ("pending".into(), Some("尚未写入配置".into())),
    }
}

pub(crate) fn read_entry_hash(path: &Path, agent: &str, name: &str) -> Result<Option<String>, String> {
    let Some(key) = agent_key(agent) else {
        return Err(format!("{agent} 不受支持"));
    };
    let entries = agents::read_entries(path, agent, key)?;
    Ok(entries
        .into_iter()
        .find(|(entry_name, _)| entry_name == name)
        .map(|(_, val)| entry_hash_from_value(&val)))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_sync_plan_scoped(
    conn: &Connection,
    path_of: &impl Fn(&str) -> Option<PathBuf>,
    server: &McpServerRecord,
    scope: &str,
    project_dirs: &[String],
    selected_agents: &BTreeSet<String>,
    force_agents: &BTreeSet<String>,
    hub_cfg: &McpHubConfig,
) -> (McpDiffPlan, Vec<PlannedFileWrite>, Vec<PlannedAppliedOp>, Vec<McpAgentOutcome>) {
    let mut work_files: BTreeMap<PathBuf, (Option<String>, Option<String>, String)> = BTreeMap::new();
    let mut ops: Vec<PlannedAppliedOp> = Vec::new();
    let mut skipped: Vec<McpAgentDiff> = Vec::new();
    let mut outcomes: Vec<McpAgentOutcome> = Vec::new();

    // 1. 收集所有此前登记过该 server 的路径（便于切换作用域/删项目/切汇聚时清理旧直连项）
    let prev_applied = store::list_applied_for_server(conn, &server.name);
    let mut keep_direct_paths: BTreeSet<(String, String)> = BTreeSet::new();

    for agent in MCP_AGENTS {
        let selected = selected_agents.contains(*agent);
        let force = force_agents.contains(*agent);
        let via_hub = server_uses_hub_for_agent(hub_cfg, server, agent);
        let target_paths = resolve_target_paths(path_of, agent, scope, project_dirs);

        if selected && server.enabled && scope == "project" {
            if let Some(reason) = project_unsupported_reason(agent) {
                push_skip(&mut skipped, &mut outcomes, agent, "incompatible", reason);
                continue;
            }
        }

        if selected && server.enabled && via_hub {
            // 汇聚模式：确保 jolu-hub 入口已写入（全局或项目级），且不写单条直连项
            for (proj_opt, path) in &target_paths {
                let hub_rec = build_hub_record(agent, hub_cfg.gateway_port, proj_opt.as_deref());
                let sc = if proj_opt.is_some() { "project" } else { "global" };
                plan_upsert_entry(
                    conn,
                    &mut work_files,
                    &mut ops,
                    &mut skipped,
                    &mut outcomes,
                    agent,
                    sc,
                    path,
                    &hub_rec,
                    force,
                );
            }
            continue;
        }

        if selected && server.enabled {
            if target_paths.is_empty() {
                let reason = if scope == "project" {
                    "尚未选择项目目录"
                } else {
                    "无法定位用户配置目录"
                };
                push_skip(&mut skipped, &mut outcomes, agent, "error", reason);
                continue;
            }
            for (proj_opt, path) in &target_paths {
                let sc = if proj_opt.is_some() { "project" } else { "global" };
                keep_direct_paths.insert(((*agent).to_string(), store::normalize_path_key(path)));
                plan_upsert_entry(
                    conn,
                    &mut work_files,
                    &mut ops,
                    &mut skipped,
                    &mut outcomes,
                    agent,
                    sc,
                    path,
                    server,
                    force,
                );
            }
        }
    }

    // 2. 清理不再需要的旧直连登记（停用 / 取消勾选 / 切到项目作用域 / 切进汇聚）
    for row in prev_applied {
        let key = (row.agent.clone(), row.path.clone());
        if keep_direct_paths.contains(&key) {
            continue;
        }
        let path = PathBuf::from(&row.path);
        let force = force_agents.contains(&row.agent);
        plan_remove_entry(
            conn,
            &mut work_files,
            &mut ops,
            &mut skipped,
            &mut outcomes,
            &row.agent,
            &row.scope,
            &path,
            &row.name,
            force,
        );
    }

    finalize_plan(&server.name, work_files, ops, skipped, outcomes)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn plan_upsert_entry(
    conn: &Connection,
    work_files: &mut BTreeMap<PathBuf, (Option<String>, Option<String>, String)>,
    ops: &mut Vec<PlannedAppliedOp>,
    skipped: &mut Vec<McpAgentDiff>,
    outcomes: &mut Vec<McpAgentOutcome>,
    agent: &str,
    scope: &str,
    path: &Path,
    record: &McpServerRecord,
    force: bool,
) {
    if let Err(reason) = check_agent_compatibility(agent, record) {
        push_skip(skipped, outcomes, agent, "incompatible", &reason);
        return;
    }
    let desired_hash = match entry_hash_for_server(agent, record) {
        Ok(h) => h,
        Err(reason) => {
            push_skip(skipped, outcomes, agent, "incompatible", &reason);
            return;
        }
    };
    let applied = store::get_applied(conn, agent, path, &record.name);
    let current_text = match load_work_text(work_files, path, agent) {
        Ok(t) => t,
        Err(reason) => {
            push_skip(skipped, outcomes, agent, "error", &reason);
            return;
        }
    };
    let on_disk_hash = match entry_hash_in_text(current_text.as_deref(), path, agent, &record.name) {
        Ok(h) => h,
        Err(reason) => {
            push_skip(skipped, outcomes, agent, "error", &reason);
            return;
        }
    };

    if let (Some(app), Some(actual)) = (applied.as_ref(), on_disk_hash.as_deref()) {
        if actual != app.entry_hash && !force {
            push_skip(skipped, outcomes, agent, "user_modified", "该条目已被外部手动修改，跳过以防覆盖");
            return;
        }
    }
    if applied.is_none() && on_disk_hash.is_some() && !force {
        push_skip(skipped, outcomes, agent, "foreign_conflict", "配置中已存在同名外部条目，未自动覆盖");
        return;
    }

    if on_disk_hash.as_deref() == Some(desired_hash.as_str()) {
        if applied.is_none() {
            ops.push(PlannedAppliedOp {
                agent: agent.to_string(),
                scope: scope.to_string(),
                path: path.to_path_buf(),
                entry_name: record.name.clone(),
                new_hash: Some(desired_hash),
                action: "adopt".into(),
            });
        }
        skipped.push(McpAgentDiff {
            agent: agent.to_string(),
            action: "unchanged".into(),
            reason: Some("内容无变化，无需写入".into()),
            diff: None,
        });
        outcomes.push(McpAgentOutcome {
            agent: agent.to_string(),
            status: "unchanged".into(),
            message: None,
        });
        return;
    }

    match render_file_upsert(path, current_text.as_deref(), agent, record) {
        Ok(after_text) => {
            let action = if on_disk_hash.is_some() { "update" } else { "add" };
            update_work_text(work_files, path, after_text);
            ops.push(PlannedAppliedOp {
                agent: agent.to_string(),
                scope: scope.to_string(),
                path: path.to_path_buf(),
                entry_name: record.name.clone(),
                new_hash: Some(desired_hash),
                action: action.into(),
            });
        }
        Err(reason) => push_skip(skipped, outcomes, agent, "error", &reason),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn plan_remove_entry(
    conn: &Connection,
    work_files: &mut BTreeMap<PathBuf, (Option<String>, Option<String>, String)>,
    ops: &mut Vec<PlannedAppliedOp>,
    skipped: &mut Vec<McpAgentDiff>,
    outcomes: &mut Vec<McpAgentOutcome>,
    agent: &str,
    scope: &str,
    path: &Path,
    entry_name: &str,
    force: bool,
) {
    let applied = store::get_applied(conn, agent, path, entry_name);
    let current_text = match load_work_text(work_files, path, agent) {
        Ok(t) => t,
        Err(reason) => {
            push_skip(skipped, outcomes, agent, "error", &reason);
            return;
        }
    };
    let on_disk_hash = match entry_hash_in_text(current_text.as_deref(), path, agent, entry_name) {
        Ok(h) => h,
        Err(reason) => {
            push_skip(skipped, outcomes, agent, "error", &reason);
            return;
        }
    };

    if let (Some(app), Some(actual)) = (applied.as_ref(), on_disk_hash.as_deref()) {
        if actual != app.entry_hash && !force {
            push_skip(skipped, outcomes, agent, "user_modified", "该条目已被外部手动修改，跳过移除以防丢失");
            return;
        }
    }

    if on_disk_hash.is_none() {
        ops.push(PlannedAppliedOp {
            agent: agent.to_string(),
            scope: scope.to_string(),
            path: path.to_path_buf(),
            entry_name: entry_name.to_string(),
            new_hash: None,
            action: "cleanup_record".into(),
        });
        return;
    }

    match render_file_remove(path, current_text.as_deref(), agent, entry_name) {
        Ok(Some(after_text)) => {
            update_work_text(work_files, path, after_text);
            ops.push(PlannedAppliedOp {
                agent: agent.to_string(),
                scope: scope.to_string(),
                path: path.to_path_buf(),
                entry_name: entry_name.to_string(),
                new_hash: None,
                action: "remove".into(),
            });
        }
        Ok(None) => {
            ops.push(PlannedAppliedOp {
                agent: agent.to_string(),
                scope: scope.to_string(),
                path: path.to_path_buf(),
                entry_name: entry_name.to_string(),
                new_hash: None,
                action: "cleanup_record".into(),
            });
        }
        Err(reason) => push_skip(skipped, outcomes, agent, "error", &reason),
    }
}

pub(crate) fn finalize_plan(
    server_name: &str,
    work_files: BTreeMap<PathBuf, (Option<String>, Option<String>, String)>,
    ops: Vec<PlannedAppliedOp>,
    skipped: Vec<McpAgentDiff>,
    outcomes: Vec<McpAgentOutcome>,
) -> (McpDiffPlan, Vec<PlannedFileWrite>, Vec<PlannedAppliedOp>, Vec<McpAgentOutcome>) {
    let mut changes = Vec::new();
    let mut writes = Vec::new();

    for (path, (orig, latest, agent)) in work_files {
        let Some(after_text) = latest else { continue };
        if orig.as_deref() == Some(after_text.as_str()) {
            continue;
        }
        let action = if orig.is_none() {
            "add"
        } else if ops.iter().any(|o| o.path == path && o.action == "remove")
            && !ops.iter().any(|o| o.path == path && matches!(o.action.as_str(), "add" | "update"))
        {
            "remove"
        } else {
            "update"
        };
        let diff = diff_file(&path, orig.as_deref(), &after_text);
        changes.push(McpAgentDiff {
            agent,
            action: action.into(),
            reason: None,
            diff: Some(diff),
        });
        writes.push(PlannedFileWrite { path, after_text });
    }

    let write_count = changes.len();
    let plan = McpDiffPlan {
        server_name: server_name.to_string(),
        changes,
        skipped,
        write_count,
    };
    (plan, writes, ops, outcomes)
}

fn load_work_text(
    work_files: &mut BTreeMap<PathBuf, (Option<String>, Option<String>, String)>,
    path: &Path,
    agent: &str,
) -> Result<Option<String>, String> {
    if let Some((orig, latest, _)) = work_files.get(path) {
        return Ok(latest.clone().or_else(|| orig.clone()));
    }
    let disk = read_optional_file(path)?;
    work_files.insert(path.to_path_buf(), (disk.clone(), None, agent.to_string()));
    Ok(disk)
}

fn update_work_text(
    work_files: &mut BTreeMap<PathBuf, (Option<String>, Option<String>, String)>,
    path: &Path,
    after: String,
) {
    if let Some(entry) = work_files.get_mut(path) {
        entry.1 = Some(after);
    }
}

fn entry_hash_in_text(
    text: Option<&str>,
    path: &Path,
    agent: &str,
    name: &str,
) -> Result<Option<String>, String> {
    let Some(raw) = text else { return Ok(None) };
    if raw.trim().is_empty() {
        return Ok(None);
    }
    let Some(key) = agent_key(agent) else {
        return Err(format!("{agent} 不受支持"));
    };
    let entries = if agent == "codex" {
        let doc = raw
            .parse::<toml::Table>()
            .map_err(|e| format!("{} 格式无效：{e}", path.display()))?;
        doc.get(key)
            .and_then(toml::Value::as_table)
            .map(|table| {
                table
                    .iter()
                    .map(|(k, v)| (k.clone(), serde_json::to_value(v).unwrap_or(serde_json::Value::Null)))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    } else {
        let val = agents::parse_lenient_json(raw, path)?;
        agents::object_at(&val, key)
            .map(|obj| obj.iter().map(|(k, v)| (k.clone(), v.clone())).collect::<Vec<_>>())
            .unwrap_or_default()
    };
    Ok(entries
        .into_iter()
        .find(|(entry_name, _)| entry_name == name)
        .map(|(_, val)| entry_hash_from_value(&val)))
}

fn push_skip(
    skipped: &mut Vec<McpAgentDiff>,
    outcomes: &mut Vec<McpAgentOutcome>,
    agent: &str,
    status: &str,
    reason: &str,
) {
    skipped.push(McpAgentDiff {
        agent: agent.to_string(),
        action: status.to_string(),
        reason: Some(reason.to_string()),
        diff: None,
    });
    outcomes.push(McpAgentOutcome {
        agent: agent.to_string(),
        status: status.to_string(),
        message: Some(reason.to_string()),
    });
}

pub(crate) fn read_optional_file(path: &Path) -> Result<Option<String>, String> {
    if !crate::steady::exists(path) {
        return Ok(None);
    }
    crate::steady::read_to_string(path)
        .map(Some)
        .map_err(|e| format!("读取 {} 失败：{e}", path.display()))
}

pub(crate) fn apply_file_and_record_ops(
    conn: &Connection,
    backup_dir: Option<&Path>,
    writes: &[PlannedFileWrite],
    ops: &[PlannedAppliedOp],
    mut outcomes: Vec<McpAgentOutcome>,
) -> Result<Vec<McpAgentOutcome>, String> {
    let mut file_payloads: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    for w in writes {
        if let Some(dir) = backup_dir {
            crate::gateway::wiring::backup(&w.path, dir)?;
        }
        if let Some(parent) = w.path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("创建 {} 失败：{e}", parent.display()))?;
        }
        file_payloads.push((w.path.clone(), w.after_text.as_bytes().to_vec()));
    }

    if !file_payloads.is_empty() {
        crate::gateway::wiring::write_all_with_rollback(&file_payloads)?;
    }

    for op in ops {
        match &op.new_hash {
            Some(hash) => {
                store::upsert_applied_scoped(conn, &op.agent, &op.scope, &op.path, &op.entry_name, hash)?;
                outcomes.push(McpAgentOutcome {
                    agent: op.agent.clone(),
                    status: op.action.clone(),
                    message: None,
                });
            }
            None => {
                store::delete_applied(conn, &op.agent, &op.path, &op.entry_name)?;
                if op.action == "remove" {
                    outcomes.push(McpAgentOutcome {
                        agent: op.agent.clone(),
                        status: "removed".into(),
                        message: None,
                    });
                }
            }
        }
    }
    Ok(outcomes)
}

pub fn restore_all_mcp_at(path_of: &impl Fn(&str) -> Option<PathBuf>, conn: &Connection) -> Vec<String> {
    let mut lines = Vec::new();
    for row in store::list_all_applied(conn) {
        let path = if row.scope == "project" || !row.path.is_empty() {
            PathBuf::from(&row.path)
        } else {
            let Some(p) = path_of(&row.agent) else {
                lines.push(format!("失败 {} 的「{}」：配置路径不可定位", row.agent, row.name));
                continue;
            };
            p
        };
        let on_disk = match read_entry_hash(&path, &row.agent, &row.name) {
            Ok(h) => h,
            Err(reason) => {
                lines.push(format!("失败 {} 的「{}」：{reason}", row.agent, row.name));
                continue;
            }
        };
        match on_disk {
            None => {
                let _ = store::delete_applied(conn, &row.agent, &path, &row.name);
                lines.push(format!("跳过 {} 的「{}」（配置里已不在）", row.agent, row.name));
            }
            Some(actual) if actual != row.entry_hash => {
                let _ = store::delete_applied(conn, &row.agent, &path, &row.name);
                lines.push(format!("保留 {} 的「{}」（已被手动修改，不删除）", row.agent, row.name));
            }
            Some(_) => {
                let text = read_optional_file(&path).ok().flatten();
                match render_file_remove(&path, text.as_deref(), &row.agent, &row.name) {
                    Ok(Some(after)) => {
                        if let Err(err) = crate::gateway::wiring::write_json_atomic_public(&path, after.into_bytes()) {
                            lines.push(format!("失败 {} 的「{}」：{err}", row.agent, row.name));
                        } else {
                            let _ = store::delete_applied(conn, &row.agent, &path, &row.name);
                            lines.push(format!("已移除 {} 的「{}」", row.agent, row.name));
                        }
                    }
                    Ok(None) => {
                        let _ = store::delete_applied(conn, &row.agent, &path, &row.name);
                    }
                    Err(err) => lines.push(format!("失败 {} 的「{}」：{err}", row.agent, row.name)),
                }
            }
        }
    }
    lines
}
