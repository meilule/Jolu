use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use super::format::{
    agent_label, build_hub_record, entry_hash_for_server, project_config_path,
};
use super::on_demand;
use super::runtime::McpRuntime;
use super::store;
use super::sync::{
    apply_file_and_record_ops, finalize_plan, hub_enabled_for_agent, plan_remove_entry,
    plan_upsert_entry, read_entry_hash, resolve_target_paths, PlannedAppliedOp, PlannedFileWrite,
};
use super::types::{
    McpAgentDiff, McpAgentOutcome, McpDiffPlan, McpHubAgentStatus, McpHubConfig, McpHubState,
    McpServerRecord, MCP_AGENTS, MCP_HUB_ENTRY_NAME,
};
use crate::gateway::wiring_diff::display_path;
use crate::library::install_note;

pub fn inspect_hub_state(
    conn: &Connection,
    path_of: &impl Fn(&str) -> Option<PathBuf>,
    hub_cfg: &McpHubConfig,
    servers: &[McpServerRecord],
    runtime: Option<&McpRuntime>,
) -> McpHubState {
    let mut agents = Vec::with_capacity(MCP_AGENTS.len());
    let mut connected_agents = 0usize;

    for agent in MCP_AGENTS {
        let enabled = hub_enabled_for_agent(hub_cfg, agent);
        let path_opt = path_of(agent);
        let shown_path = path_opt.as_deref().map(display_path).unwrap_or_default();

        let (state, detail) = if !hub_cfg.enabled {
            ("disabled".into(), Some("直连模式".into()))
        } else if !enabled {
            ("direct_only".into(), Some("已设为保持直连".into()))
        } else if let Some(path) = path_opt.as_deref() {
            let hub_rec = build_hub_record(agent, hub_cfg.gateway_port, None);
            let wanted = entry_hash_for_server(agent, &hub_rec).ok();
            let applied = store::get_applied(conn, agent, path, MCP_HUB_ENTRY_NAME);
            let disk = read_entry_hash(path, agent, MCP_HUB_ENTRY_NAME);
            match (applied, disk, wanted) {
                (_, Err(e), _) => ("error".into(), Some(e)),
                (None, Ok(Some(_)), _) => (
                    "foreign_conflict".into(),
                    Some("已有外部同名 jolu-hub 条目，自动留在直连".into()),
                ),
                (Some(_), Ok(Some(actual)), Some(want)) if actual == want => {
                    connected_agents += 1;
                    if !hub_cfg.gateway_running {
                        ("gateway_offline".into(), Some("网关未运行，暂不可用".into()))
                    } else if *agent == "workbuddy" {
                        ("needs_approval".into(), install_note(agent).map(str::to_string))
                    } else {
                        ("connected".into(), None)
                    }
                }
                _ => ("pending".into(), Some("尚未写入汇聚入口，请点击保存应用".into())),
            }
        } else {
            ("error".into(), Some("无法定位配置路径".into()))
        };

        let tool_count = global_tool_count(conn, agent, runtime);
        agents.push(McpHubAgentStatus {
            agent: (*agent).to_string(),
            label: agent_label(agent).to_string(),
            enabled,
            state,
            detail,
            path: shown_path,
            tool_count,
            discovery: on_demand::discovery_mode(agent, tool_count).to_string(),
        });
    }

    let processes = runtime.map(|rt| rt.snapshot(servers)).unwrap_or_default();
    let running_processes = processes.iter().filter(|p| p.running).count();

    McpHubState {
        enabled: hub_cfg.enabled,
        gateway_running: hub_cfg.gateway_running,
        gateway_port: hub_cfg.gateway_port,
        lan_shared: hub_cfg.lan_shared,
        hub_url_template: format!(
            "http://127.0.0.1:{}/mcp/jolu/hub/<agent>",
            hub_cfg.gateway_port
        ),
        connected_agents,
        running_processes,
        on_demand_threshold: on_demand::ON_DEMAND_OVER,
        agents,
        processes,
    }
}

/// 全局汇聚给这个 Agent 的工具数：只按已知的工具清单数，不为了界面去探测或拉起进程。
fn global_tool_count(conn: &Connection, agent: &str, runtime: Option<&McpRuntime>) -> usize {
    store::list_hub_servers_for(conn, agent, None)
        .unwrap_or_default()
        .iter()
        .map(|server| match runtime {
            Some(rt) => rt.known_tool_count(server),
            None => server
                .cached_tools
                .iter()
                .filter(|t| !server.disabled_tools.contains(&t.name))
                .count(),
        })
        .sum()
}

pub(crate) fn plan_hub_reconcile(
    conn: &Connection,
    path_of: &impl Fn(&str) -> Option<PathBuf>,
    next_cfg: &McpHubConfig,
) -> Result<(McpDiffPlan, Vec<PlannedFileWrite>, Vec<PlannedAppliedOp>, Vec<McpAgentOutcome>), String> {
    let mut work_files: BTreeMap<PathBuf, (Option<String>, Option<String>, String)> = BTreeMap::new();
    let mut ops: Vec<PlannedAppliedOp> = Vec::new();
    let mut skipped: Vec<McpAgentDiff> = Vec::new();
    let mut outcomes: Vec<McpAgentOutcome> = Vec::new();

    let servers = store::list_servers(conn)?;
    let mut keep_hub_paths: BTreeSet<(String, String)> = BTreeSet::new();

    // 1. 先处理每个 Agent 的汇聚入口（全局 + 项目级）
    for agent in MCP_AGENTS {
        if !hub_enabled_for_agent(next_cfg, agent) {
            continue;
        }
        if let Some(global_path) = path_of(agent) {
            let hub_rec = build_hub_record(agent, next_cfg.gateway_port, None);
            keep_hub_paths.insert(((*agent).to_string(), store::normalize_path_key(&global_path)));
            plan_upsert_entry(
                conn,
                &mut work_files,
                &mut ops,
                &mut skipped,
                &mut outcomes,
                agent,
                "global",
                &global_path,
                &hub_rec,
                false,
            );
        }
        for proj in store::list_hub_project_dirs_for_agent(conn, agent) {
            if let Some(proj_path) = project_config_path(agent, &proj) {
                let hub_rec = build_hub_record(agent, next_cfg.gateway_port, Some(&proj));
                keep_hub_paths.insert(((*agent).to_string(), store::normalize_path_key(&proj_path)));
                plan_upsert_entry(
                    conn,
                    &mut work_files,
                    &mut ops,
                    &mut skipped,
                    &mut outcomes,
                    agent,
                    "project",
                    &proj_path,
                    &hub_rec,
                    false,
                );
            }
        }
    }

    // 2. 清理不再需要的旧 jolu-hub 入口（例如关闭汇聚或某 Agent 切回直连）
    for row in store::list_applied_for_hub(conn) {
        let key = (row.agent.clone(), row.path.clone());
        if keep_hub_paths.contains(&key) {
            continue;
        }
        let path = PathBuf::from(&row.path);
        plan_remove_entry(
            conn,
            &mut work_files,
            &mut ops,
            &mut skipped,
            &mut outcomes,
            &row.agent,
            &row.scope,
            &path,
            MCP_HUB_ENTRY_NAME,
            false,
        );
    }

    // 3. 对每个 MCP server 协调直连条目：进入汇聚的移除旧直连项，退出汇聚的自动恢复直连项
    for server in &servers {
        let (scope, project_dirs, selected_agents) = store::list_server_scope_targets(conn, &server.name);
        let prev_applied = store::list_applied_for_server(conn, &server.name);
        let mut keep_direct: BTreeSet<(String, String)> = BTreeSet::new();

        if server.enabled {
            for agent in &selected_agents {
                let via_hub = server.hub_mode == "auto" && hub_enabled_for_agent(next_cfg, agent);
                if via_hub {
                    continue;
                }
                for (proj_opt, path) in resolve_target_paths(path_of, agent, &scope, &project_dirs) {
                    let sc = if proj_opt.is_some() { "project" } else { "global" };
                    keep_direct.insert((agent.clone(), store::normalize_path_key(&path)));
                    plan_upsert_entry(
                        conn,
                        &mut work_files,
                        &mut ops,
                        &mut skipped,
                        &mut outcomes,
                        agent,
                        sc,
                        &path,
                        server,
                        false,
                    );
                }
            }
        }

        for row in prev_applied {
            let key = (row.agent.clone(), row.path.clone());
            if keep_direct.contains(&key) {
                continue;
            }
            let path = PathBuf::from(&row.path);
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
                false,
            );
        }
    }

    Ok(finalize_plan(MCP_HUB_ENTRY_NAME, work_files, ops, skipped, outcomes))
}

pub fn apply_hub_reconcile(
    conn: &Connection,
    path_of: &impl Fn(&str) -> Option<PathBuf>,
    backup_dir: Option<&Path>,
    next_cfg: &McpHubConfig,
) -> Result<Vec<McpAgentOutcome>, String> {
    let (_, writes, ops, pre_outcomes) = plan_hub_reconcile(conn, path_of, next_cfg)?;
    apply_file_and_record_ops(conn, backup_dir, &writes, &ops, pre_outcomes)
}
