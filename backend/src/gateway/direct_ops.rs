//! 接线总编排层：统一协调 Direct（直连）、DirectBridge（单连接路由）与 Relay（中转）三态无损切换、
//! 同态热切、加密备份、原子写入、端口同步与连接联动同步。

use std::path::PathBuf;

use tauri::{Emitter, Manager};

use crate::agents::wiring::direct::{self, UnwireFileAction};
use crate::agents::wiring::direct_bridge;
use crate::agents::wiring::files::{
    backup_encrypted, config_path, decrypt_snapshot_value, encrypt_snapshot_value, write_atomic,
    write_group_expected,
};
use crate::agents::wiring::store::{self, TierModels, WiringRecord};
use crate::agents::wiring::{self, diff, status_with};

/// 展示用工具名称（供同步 Toast 与状态文案使用）。
pub(crate) fn agent_display_label(agent: &str) -> &str {
    match agent {
        "claude-code" => "Claude Code",
        "codex" => "Codex",
        "gemini" => "Gemini CLI",
        "opencode" => "OpenCode",
        "openclaw" => "OpenClaw",
        "kimi" => "Kimi Code",
        "pi" => "Pi",
        "dsh" => "DeepSeek Harness",
        "qwen" => "Qwen Code",
        other => other,
    }
}

fn backup_dir_for(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_data_dir()
        .map(|d| d.join("cli-backups"))
        .map_err(|e| format!("无法定位应用数据目录：{e}"))
}

fn active_bridge_or_proxy_port(settings: &crate::settings::Settings) -> u16 {
    crate::proxy::active_bridge_port().unwrap_or(settings.proxy_port)
}

/// 确保本地 `DirectBridge` 路由可用：优先复用运行中的 Relay/Observe 端口，否则拉起独立 `Bridge-Only` 监听。
pub(crate) fn ensure_bridge_listener(app: &tauri::AppHandle, preferred_port: u16) -> Result<u16, String> {
    if let Some(port) = crate::proxy::active_bridge_port() {
        return Ok(port);
    }
    crate::proxy::bridge_host::start(app, preferred_port)
}

/// 若当前处于 `Bridge-Only`（无 Relay/Observe 监听）且数据库中已无活跃 `DirectBridge` 接线，则停止空闲监听。
pub(crate) fn stop_idle_bridge_listener(app: &tauri::AppHandle) {
    if crate::proxy::running_port().is_some() {
        return;
    }
    let has_active = app
        .state::<crate::Db>()
        .0
        .lock()
        .map(|conn| crate::proxy::bridge_host::has_active_bridges(&conn))
        .unwrap_or(false);
    if !has_active {
        crate::proxy::bridge_host::stop();
    }
}

fn apply_unwire_actions(actions: &[UnwireFileAction]) -> Result<(), String> {
    let originals: Vec<Option<Vec<u8>>> = actions
        .iter()
        .map(|a| crate::steady::read(&a.path).ok())
        .collect();
    for (idx, action) in actions.iter().enumerate() {
        let step = match &action.next {
            Some(bytes) => write_atomic(&action.path, bytes.clone()),
            None => match std::fs::remove_file(&action.path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(format!("删除 {} 失败：{e}", action.path.display())),
            },
        };
        if let Err(err) = step {
            for (done, prev_action) in actions[..idx].iter().enumerate() {
                match &originals[done] {
                    Some(prev) => {
                        let _ = write_atomic(&prev_action.path, prev.clone());
                    }
                    None => {
                        let _ = std::fs::remove_file(&prev_action.path);
                    }
                }
            }
            return Err(err);
        }
    }
    Ok(())
}

pub(crate) fn should_restore_disk_on_switch(
    prior_record: Option<&WiringRecord>,
    is_bridge_target: bool,
    target_is_auth: bool,
) -> bool {
    let prior_is_auth = prior_record.is_some_and(|r| {
        r.is_direct()
            && r.applied()
                .and_then(|a| a.direct_kind)
                .as_deref()
                == Some("auth")
    });
    prior_record.is_some_and(|r| {
        r.state != "idle"
            && (!r.is_direct()
                || (r.is_direct_bridge() != is_bridge_target)
                || (prior_is_auth != target_is_auth))
    })
}

/// 仅把磁盘配置还原为 `original_json` 形态（供跨模式切换前清理旧写法，不删除 DB 快照）。
fn restore_disk_only_for_switch(
    app: &tauri::AppHandle,
    agent: &str,
    port: u16,
    record: &WiringRecord,
) -> Result<(), String> {
    if record.is_direct() {
        let kind = record
            .applied()
            .and_then(|a| a.direct_kind)
            .unwrap_or_else(|| "api".into());
        if kind == "auth" {
            return Ok(());
        }
        let path = config_path(agent).ok_or("未找到用户目录")?;
        if !crate::steady::exists(&path) {
            return Ok(());
        }
        let original = crate::steady::read_to_string(&path).map_err(|e| format!("读取 {} 失败：{e}", path.display()))?;
        let saved = match record.original_json.as_deref() {
            Some(raw) => serde_json::from_str::<serde_json::Value>(raw)
                .ok()
                .map(|v| decrypt_snapshot_value(&v))
                .transpose()?,
            None => None,
        };
        if let Some(actions) = direct::plan_unwire_direct_actions(agent, &path, &original, saved, record)? {
            if !actions.is_empty() {
                let backup_dir = backup_dir_for(app)?;
                for item in &actions {
                    backup_encrypted(&item.path, &backup_dir)?;
                }
                apply_unwire_actions(&actions)?;
            }
        }
        return Ok(());
    }
    let _ = wiring::unwire(agent, port, Some(record))?;
    Ok(())
}

/// 持有 `cli_switch` 锁的前提下断开单个 Agent（兼容 Direct、DirectBridge 与 Relay）。
pub(crate) fn unwire_locked(app: &tauri::AppHandle, agent: &str) -> Result<String, String> {
    let settings = app.state::<crate::Cfg>().0.get();
    let port = active_bridge_or_proxy_port(&settings);
    let record: Option<WiringRecord> = {
        let state = app.state::<crate::Db>();
        let conn = state.0.lock().map_err(|_| "数据库不可用".to_string())?;
        store::load(&conn, agent)
    };
    if let Some(rec) = record.as_ref().filter(|r| r.is_direct()) {
        let is_bridge = rec.is_direct_bridge();
        let kind = rec.applied().and_then(|a| a.direct_kind).unwrap_or_else(|| "api".into());
        if kind == "auth" {
            let state = app.state::<crate::Db>();
            let conn = state.0.lock().map_err(|_| "数据库不可用".to_string())?;
            store::mark_idle(&conn, agent).map_err(|e| e.to_string())?;
            crate::gateway::runtime_state::invalidate_global();
            return Ok(format!("已解除 {} 的直连托管（当前登录保持不变）", agent_display_label(agent)));
        }
        let path = config_path(agent).ok_or("未找到用户目录")?;
        if !crate::steady::exists(&path) {
            if let Ok(conn) = app.state::<crate::Db>().0.lock() {
                let _ = store::mark_idle(&conn, agent);
            }
            stop_idle_bridge_listener(app);
            crate::gateway::runtime_state::invalidate_global();
            return Ok(format!(
                "已断开 {} 的{}（配置文件已不存在）",
                agent_display_label(agent),
                if is_bridge { "单连接路由" } else { "直连" }
            ));
        }
        let original = crate::steady::read_to_string(&path).map_err(|e| format!("读取 {} 失败：{e}", path.display()))?;
        let saved = match rec.original_json.as_deref() {
            Some(raw) => serde_json::from_str::<serde_json::Value>(raw)
                .ok()
                .map(|v| decrypt_snapshot_value(&v))
                .transpose()?,
            None => None,
        };
        let Some(actions) = direct::plan_unwire_direct_actions(agent, &path, &original, saved, rec)? else {
            return Ok(format!(
                "{} 的{}配置已被外部修改，未覆盖",
                agent_display_label(agent),
                if is_bridge { "单连接路由" } else { "直连" }
            ));
        };
        if !actions.is_empty() {
            let backup_dir = backup_dir_for(app)?;
            for item in &actions {
                backup_encrypted(&item.path, &backup_dir)?;
            }
            apply_unwire_actions(&actions)?;
        }
        {
            let state = app.state::<crate::Db>();
            let conn = state.0.lock().map_err(|_| "数据库不可用".to_string())?;
            store::mark_idle(&conn, agent).map_err(|e| e.to_string())?;
        }
        stop_idle_bridge_listener(app);
        crate::gateway::runtime_state::invalidate_global();
        return Ok(format!(
            "已断开 {} 的{}并还原配置",
            agent_display_label(agent),
            if is_bridge { "单连接路由" } else { "直连" }
        ));
    }

    let restored = wiring::unwire(agent, port, record.as_ref())?;
    if restored {
        if let Ok(conn) = app.state::<crate::Db>().0.lock() {
            let _ = store::mark_idle(&conn, agent);
        }
        let _ = app.state::<crate::Cfg>().0.try_update(|cfg| {
            cfg.gateway_wiring.remove(agent);
        });
        crate::gateway::runtime_state::invalidate_global();
        Ok(format!("已断开 {agent}"))
    } else {
        Ok(format!("{agent} 的配置已被外部修改，未覆盖"))
    }
}

/// 断开指定 Agent 接线（自动按 Relay / Direct / DirectBridge 还原）并推送状态更新事件。
pub fn unwire_agent(app: &tauri::AppHandle, agent: &str) -> Result<String, String> {
    let msg = crate::cli_switch::with_switch(|| unwire_locked(app, agent))?;
    let _ = app.emit(crate::events::GATEWAY_WIRING_CHANGED, ());
    Ok(msg)
}

#[allow(clippy::too_many_arguments)]
fn try_hotswap_direct_bridge(
    app: &tauri::AppHandle,
    agent: &str,
    connection_id: &str,
    model: Option<&str>,
    subagent_model: Option<&str>,
    tiers: Option<&TierModels>,
    long_context: &str,
    effort_level: Option<String>,
    reusable: Option<&str>,
    prior_record: &WiringRecord,
    bridge_port: u16,
    backup_dir: &std::path::Path,
    model_meta: &dyn Fn(&str) -> Option<(Option<i64>, Option<i64>)>,
) -> Result<Option<String>, String> {
    if !prior_record.is_direct_bridge() || prior_record.state != "wired" {
        return Ok(None);
    }
    let st = status_with(agent, bridge_port, Some(prior_record));
    let prev_applied = prior_record.applied();
    let same_port = prev_applied
        .as_ref()
        .is_some_and(|a| a.base == direct_bridge::bridge_base_for_agent(agent, bridge_port));
    if !st.is_direct_wired || !same_port {
        return Ok(None);
    }
    let kept_token = prev_applied.as_ref().and_then(|a| a.token.clone());
    let mut plan = {
        let state = app.state::<crate::Db>();
        let conn = state.0.lock().map_err(|_| "数据库不可用".to_string())?;
        direct::plan_wire_direct_with_context(
            &conn,
            agent,
            connection_id,
            model,
            subagent_model,
            tiers,
            long_context,
            effort_level.clone(),
            reusable,
            Some(prior_record),
            model_meta,
            true,
            bridge_port,
            kept_token.as_deref(),
        )?
    };
    let dropping_model = prev_applied.as_ref().and_then(|a| a.model.as_deref()).is_some()
        && plan.applied.model.is_none();
    if dropping_model {
        restore_disk_only_for_switch(app, agent, bridge_port, prior_record)?;
        let state = app.state::<crate::Db>();
        let conn = state.0.lock().map_err(|_| "数据库不可用".to_string())?;
        plan = direct::plan_wire_direct_with_context(
            &conn,
            agent,
            connection_id,
            model,
            subagent_model,
            tiers,
            long_context,
            effort_level,
            reusable,
            Some(prior_record),
            model_meta,
            true,
            bridge_port,
            kept_token.as_deref(),
        )?;
    }
    let disk_unchanged = !dropping_model
        && plan
            .files
            .iter()
            .all(|f| f.expected_before.as_deref() == Some(f.next.as_slice()));
    let conn_name = plan.applied.connection_name.clone().unwrap_or_default();
    let state = app.state::<crate::Db>();
    let conn = state.0.lock().map_err(|_| "数据库不可用".to_string())?;
    if disk_unchanged {
        store::update_applied(&conn, agent, &plan.applied)
            .map_err(|e| format!("更新桥接目标失败：{e}"))?;
        crate::gateway::profiles::set_active(&conn, None);
        crate::gateway::runtime_state::invalidate_global();
        return Ok(Some(format!(
            "已将 {} 单连接路由热切换到「{}」（终端免重启）",
            agent_display_label(agent),
            conn_name
        )));
    }
    for item in &plan.files {
        backup_encrypted(&item.path, backup_dir)?;
    }
    write_group_expected(&plan.files)?;
    store::update_applied(&conn, agent, &plan.applied)
        .map_err(|e| format!("更新桥接配置失败：{e}"))?;
    crate::gateway::profiles::set_active(&conn, None);
    crate::gateway::runtime_state::invalidate_global();
    Ok(Some(format!(
        "已将 {} 单连接路由切换到「{}」",
        agent_display_label(agent),
        conn_name
    )))
}

#[allow(clippy::too_many_arguments)]
fn wire_direct_locked(
    app: &tauri::AppHandle,
    agent: &str,
    connection_id: &str,
    model: Option<&str>,
    subagent_model: Option<&str>,
    tiers: Option<&TierModels>,
) -> Result<String, String> {
    let settings = app.state::<crate::Cfg>().0.get();
    let backup_dir = backup_dir_for(app)?;
    let prior_record: Option<WiringRecord> = {
        let state = app.state::<crate::Db>();
        let conn = state.0.lock().map_err(|_| "数据库不可用".to_string())?;
        store::load(&conn, agent)
    };
    let active_port = active_bridge_or_proxy_port(&settings);
    let reusable = wiring::reusable_snapshot(agent, active_port, prior_record.as_ref()).map(str::to_string);

    // 预校验目标连接兼容性，避免切换前破坏旧模式
    let (is_bridge_target, target_is_auth) = {
        let state = app.state::<crate::Db>();
        let conn = state.0.lock().map_err(|_| "数据库不可用".to_string())?;
        let candidates = direct::direct_candidates(&conn, agent);
        let cand = candidates
            .into_iter()
            .find(|c| c.connection_id == connection_id)
            .ok_or_else(|| "所选连接不存在或不适用于当前工具".to_string())?;
        if !cand.compatible {
            return Err(cand.reason.unwrap_or_else(|| "当前连接不可用于直连".into()));
        }
        (cand.transport == "bridge", cand.kind == "auth")
    };

    let catalog = crate::gateway::models_dev::cached(app);
    let model_meta = |m: &str| {
        let (bare, _) = store::split_tier_value(m);
        let bare = bare.trim().trim_end_matches("[1m]").trim_end_matches("[1M]").trim();
        let tail = bare.rsplit('/').next().unwrap_or(bare);
        catalog
            .as_ref()
            .and_then(|c| crate::gateway::models_dev::lookup_meta(c, tail).or_else(|| crate::gateway::models_dev::lookup_meta(c, bare)))
            .map(|meta| (Some(meta.context_window), Some(meta.max_output)))
    };
    let effort_level = (!settings.claude_effort_level.trim().is_empty())
        .then(|| settings.claude_effort_level.clone());

    let bridge_port = if is_bridge_target {
        ensure_bridge_listener(app, settings.proxy_port)?
    } else {
        active_port
    };

    // DirectBridge -> DirectBridge 同态原地热切：端口与本地令牌 jolu-bridge-<agent>-<rand> 不变，终端免重启
    if is_bridge_target {
        if let Some(rec) = prior_record.as_ref() {
            if let Some(msg) = try_hotswap_direct_bridge(
                app,
                agent,
                connection_id,
                model,
                subagent_model,
                tiers,
                &settings.claude_long_context,
                effort_level.clone(),
                reusable.as_deref(),
                rec,
                bridge_port,
                &backup_dir,
                &model_meta,
            )? {
                return Ok(msg);
            }
        }
    }

    // 跨模式切换（Relay <-> Direct | DirectBridge、Direct <-> DirectBridge 或 API -> Auth）：
    // 即使最初无 original_json 也须清理旧模式写法，防止遗留 BASE_URL / AUTH_TOKEN / jolu-gateway。
    let switching_across_modes =
        should_restore_disk_on_switch(prior_record.as_ref(), is_bridge_target, target_is_auth);
    if switching_across_modes {
        if let Some(rec) = prior_record.as_ref() {
            restore_disk_only_for_switch(app, agent, active_port, rec)?;
        }
    }

    let result = (|| -> Result<(String, bool), String> {
        let state = app.state::<crate::Db>();
        let conn = state.0.lock().map_err(|_| "数据库不可用".to_string())?;
        if let Ok(Some(creds)) = crate::connections::creds_of(&conn, connection_id) {
            if matches!(agent, "claude-code" | "codex") {
                let plat = if agent == "claude-code" { "claude" } else { "codex" };
                let _ = crate::auth_snapshot::preserve_current(&conn, plat);
                if agent == "claude-code" {
                    if let Ok(prepared) = crate::claude_auth::prepare_current() {
                        let _ = prepared.preserve(&conn);
                    }
                } else if creds.kind == "auth" {
                    if let Some(secret) = creds.secret.as_deref() {
                        let _ = crate::auth_snapshot::capture(&conn, connection_id, "codex", secret);
                    }
                }
            }
        }
        let plan = direct::plan_wire_direct_with_context(
            &conn,
            agent,
            connection_id,
            model,
            subagent_model,
            tiers,
            &settings.claude_long_context,
            effort_level,
            reusable.as_deref(),
            prior_record.as_ref(),
            &model_meta,
            true,
            bridge_port,
            None,
        )?;
        for item in &plan.files {
            backup_encrypted(&item.path, &backup_dir)?;
        }
        let enc_snap = plan
            .snapshot
            .as_ref()
            .map(encrypt_snapshot_value)
            .transpose()?
            .and_then(|v| serde_json::to_string(&v).ok());
        store::mark_pending(
            &conn,
            agent,
            &settings.instance_id,
            "direct",
            enc_snap.as_deref(),
            &plan.applied,
            plan.applied.token.as_deref(),
        )
        .map_err(|e| format!("写入接线状态失败：{e}"))?;
        write_group_expected(&plan.files)?;
        store::mark_wired(&conn, agent, chrono::Local::now().timestamp_millis())
            .map_err(|e| format!("更新接线状态失败：{e}"))?;
        crate::gateway::profiles::set_active(&conn, None);
        if agent == "antigravity-desktop" {
            tauri::async_runtime::spawn(crate::gateway::adapter::antigravity::shutdown_bridge());
        }
        let name = plan.applied.connection_name.clone().unwrap_or_default();
        Ok((name, plan.applied.is_direct_bridge()))
    })();

    let (conn_name, wired_bridge) = match result {
        Ok(v) => v,
        Err(err) => {
            if switching_across_modes {
                if let Ok(conn) = app.state::<crate::Db>().0.lock() {
                    let _ = store::mark_idle(&conn, agent);
                }
            }
            stop_idle_bridge_listener(app);
            crate::gateway::runtime_state::invalidate_global();
            return Err(err);
        }
    };

    if !wired_bridge {
        stop_idle_bridge_listener(app);
    }
    crate::gateway::runtime_state::invalidate_global();
    let _ = app.state::<crate::Cfg>().0.try_update(|cfg| {
        cfg.gateway_wiring.remove(agent);
    });
    Ok(if wired_bridge {
        format!("已将 {} 设为单连接路由到「{}」", agent_display_label(agent), conn_name)
    } else {
        format!("已将 {} 直连到「{}」", agent_display_label(agent), conn_name)
    })
}

/// 把内置主力工具接入单一连接（自动按原生直连或 `DirectBridge` 单连接路由接入）。
#[allow(clippy::too_many_arguments)]
pub fn wire_direct(
    app: &tauri::AppHandle,
    agent: &str,
    connection_id: &str,
    model: Option<&str>,
    subagent_model: Option<&str>,
    tiers: Option<&TierModels>,
) -> Result<String, String> {
    let msg = crate::cli_switch::with_switch(|| {
        wire_direct_locked(app, agent, connection_id, model, subagent_model, tiers)
    })?;
    let _ = app.emit(crate::events::GATEWAY_WIRING_CHANGED, ());
    Ok(msg)
}

/// 预览直连或单连接路由改动：若已接入同一连接且未传新模型配置则返回已改 diff（脱敏）；否则预览即将写入的 diff。
pub fn preview_direct(
    app: &tauri::AppHandle,
    agent: &str,
    connection_id: &str,
    model: Option<&str>,
    subagent_model: Option<&str>,
    tiers: Option<&TierModels>,
) -> Result<crate::gateway::escape::WiringPreview, String> {
    let settings = app.state::<crate::Cfg>().0.get();
    let active_port = active_bridge_or_proxy_port(&settings);
    let prior_record = {
        let state = app.state::<crate::Db>();
        let conn = state.0.lock().map_err(|_| "数据库不可用".to_string())?;
        store::load(&conn, agent)
    };
    let status = status_with(agent, active_port, prior_record.as_ref());
    let same_target = status.is_direct_wired
        && status.direct_connection_id.as_deref() == Some(connection_id);
    if same_target && model.is_none() && subagent_model.is_none() && tiers.is_none() {
        return Ok(crate::gateway::escape::WiringPreview {
            mode: "wired",
            files: wiring::preview_wired(agent, active_port, prior_record.as_ref())?,
        });
    }
    let catalog = crate::gateway::models_dev::cached(app);
    let model_meta = |m: &str| {
        let (bare, _) = store::split_tier_value(m);
        let bare = bare.trim().trim_end_matches("[1m]").trim_end_matches("[1M]").trim();
        let tail = bare.rsplit('/').next().unwrap_or(bare);
        catalog
            .as_ref()
            .and_then(|c| crate::gateway::models_dev::lookup_meta(c, tail).or_else(|| crate::gateway::models_dev::lookup_meta(c, bare)))
            .map(|meta| (Some(meta.context_window), Some(meta.max_output)))
    };
    let reusable = wiring::reusable_snapshot(agent, active_port, prior_record.as_ref()).map(str::to_string);
    let effort_level = (!settings.claude_effort_level.trim().is_empty())
        .then(|| settings.claude_effort_level.clone());
    let plan = {
        let state = app.state::<crate::Db>();
        let conn = state.0.lock().map_err(|_| "数据库不可用".to_string())?;
        direct::plan_wire_direct_with_context(
            &conn,
            agent,
            connection_id,
            model,
            subagent_model,
            tiers,
            &settings.claude_long_context,
            effort_level,
            reusable.as_deref(),
            prior_record.as_ref(),
            &model_meta,
            false,
            active_port,
            None,
        )?
    };
    let files = plan
        .files
        .iter()
        .map(|item| {
            let before = item
                .expected_before
                .as_deref()
                .map(|b| String::from_utf8_lossy(b).into_owned());
            let after = String::from_utf8_lossy(&item.next);
            diff::diff_file(&item.path, before.as_deref(), &after)
        })
        .collect();
    Ok(crate::gateway::escape::WiringPreview { mode: "wire", files })
}

/// 当连接凭证、协议或地址更新并勾选「同步直连工具」时：
/// - 若从桥接升级为原生直连（或反之），平滑完成 `DirectBridge <-> Direct` 互切（保留初始原值快照）；
/// - 若编辑后协议不再兼容，自动安全断开还原原配置并记录提示；
/// - 发生外部改动的工具保持原样，交由状态诊断标出 `credential_outdated` 漂移。
pub fn sync_direct_for_connection(app: &tauri::AppHandle, connection_id: &str) -> Result<Vec<String>, String> {
    let settings = app.state::<crate::Cfg>().0.get();
    let active_port = active_bridge_or_proxy_port(&settings);
    let targets = {
        let state = app.state::<crate::Db>();
        let conn = state.0.lock().map_err(|_| "数据库不可用".to_string())?;
        store::direct_agents_for_connection(&conn, connection_id)
    };
    if targets.is_empty() {
        crate::gateway::runtime_state::invalidate_global();
        return Ok(Vec::new());
    }
    let mut synced = Vec::new();
    for rec in targets {
        let status = status_with(&rec.agent, active_port, Some(&rec));
        if !status.is_direct_wired || status.drift.is_some() {
            continue;
        }
        let compat = {
            let state = app.state::<crate::Db>();
            let conn = state.0.lock().map_err(|_| "数据库不可用".to_string())?;
            direct::direct_candidates(&conn, &rec.agent)
                .into_iter()
                .find(|c| c.connection_id == connection_id)
        };
        let Some(cand) = compat else {
            continue;
        };
        if !cand.compatible {
            let reason = cand.reason.unwrap_or_else(|| "协议不再兼容".into());
            let _ = crate::cli_switch::with_switch(|| unwire_locked(app, &rec.agent));
            synced.push(format!("{}（已自动断开：{}）", agent_display_label(&rec.agent), reason));
            continue;
        }
        let applied = rec.applied();
        let model = applied.as_ref().and_then(|a| a.model.clone()).map(|m| {
            if rec.agent == "opencode" {
                let mut s = m.trim();
                while let Some(rest) = s.strip_prefix("jolu/") {
                    s = rest.trim();
                }
                s.to_string()
            } else {
                m
            }
        });
        let subagent = applied.as_ref().and_then(|a| a.subagent_model.clone());
        let tiers = applied.as_ref().and_then(|a| a.tiers.clone());
        crate::cli_switch::with_switch(|| {
            wire_direct_locked(
                app,
                &rec.agent,
                connection_id,
                model.as_deref(),
                subagent.as_deref(),
                tiers.as_ref(),
            )
        })?;
        synced.push(agent_display_label(&rec.agent).to_string());
    }
    let _ = crate::cli_switch::with_switch(|| {
        stop_idle_bridge_listener(app);
        Ok::<(), String>(())
    });
    crate::gateway::runtime_state::invalidate_global();
    let _ = app.emit(crate::events::GATEWAY_WIRING_CHANGED, ());
    Ok(synced)
}

/// 端口修改或启动对账时，仅将所有 `DirectBridge` CLI 配置文件重写到 `new_port`（保 `original_json` 与外部修改保护；原生 `Direct` 零改动）。
pub(crate) fn sync_direct_bridge_ports_locked(app: &tauri::AppHandle, new_port: u16) -> Vec<String> {
    let backup_dir = match backup_dir_for(app) {
        Ok(d) => d,
        Err(_) => return Vec::new(),
    };
    let settings = app.state::<crate::Cfg>().0.get();
    let records: Vec<WiringRecord> = {
        let state = app.state::<crate::Db>();
        let Ok(conn) = state.0.lock() else {
            return Vec::new();
        };
        store::all(&conn)
            .into_iter()
            .filter(|r| r.state != "idle" && r.is_direct_bridge())
            .collect()
    };
    let mut updated = Vec::new();
    for rec in records {
        let Some(applied) = rec.applied() else { continue };
        let Some(path) = config_path(&rec.agent) else { continue };
        let Ok(text) = crate::steady::read_to_string(&path) else { continue };
        let expected_base = direct_bridge::bridge_base_for_agent(&rec.agent, new_port);
        if direct_bridge::is_wired_bridge(&rec.agent, &text, &rec)
            && applied.base.trim().trim_end_matches('/') == expected_base
        {
            continue;
        }
        if !direct_bridge::is_bridge_ours_any_port(&rec.agent, &text, &rec) {
            continue;
        }
        let Some(token) = applied.token.clone().or_else(|| rec.token.clone()) else { continue };
        let Some(conn_id) = applied.connection_id.clone() else { continue };
        let Some(flavor) = crate::agents::wiring::specs::spec(&rec.agent).and_then(|s| s.direct).map(|d| d.flavor) else {
            continue;
        };
        let upstream_proto = applied
            .direct_upstream_protocol
            .clone()
            .unwrap_or_else(|| "openai".into());
        let caller_proto = applied
            .direct_caller_protocol
            .clone()
            .unwrap_or_else(|| direct_bridge::caller_protocol(flavor).to_string());
        let effort_level = (!settings.claude_effort_level.trim().is_empty())
            .then(|| settings.claude_effort_level.clone());
        let reusable_val = rec
            .original_json
            .as_deref()
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
            .and_then(|v| decrypt_snapshot_value(&v).ok());
        let catalog = crate::gateway::models_dev::cached(app);
        let model_meta = |m: &str| {
            let (bare, _) = store::split_tier_value(m);
            let bare = bare.trim().trim_end_matches("[1m]").trim_end_matches("[1M]").trim();
            let tail = bare.rsplit('/').next().unwrap_or(bare);
            catalog
                .as_ref()
                .and_then(|c| crate::gateway::models_dev::lookup_meta(c, tail).or_else(|| crate::gateway::models_dev::lookup_meta(c, bare)))
                .map(|meta| (Some(meta.context_window), Some(meta.max_output)))
        };

        let conn_db = app.state::<crate::Db>();
        let Ok(conn) = conn_db.0.lock() else { continue };
        let fake_src;
        let src_ref = match direct::load_source_by_id(&conn, &conn_id) {
            Ok(s) => s,
            Err(_) => {
                fake_src = direct::ConnectionSource {
                    id: conn_id.clone(),
                    name: applied.connection_name.clone().unwrap_or_default(),
                    platform: "custom".into(),
                    kind: "api".into(),
                    secret: None,
                    base_url: applied.direct_base_url.clone(),
                    protocol: Some(upstream_proto.clone()),
                    supported_protocols: vec![upstream_proto.clone()],
                    protocol_urls: Default::default(),
                    has_explicit_supported_protocols: false,
                    masked: String::new(),
                    status: "connected".into(),
                    model: applied.model.clone(),
                    models: applied.model.iter().cloned().collect(),
                };
                fake_src
            }
        };
        let Ok(plan) = direct_bridge::plan_wire_bridge_with_context(
            flavor,
            &rec.agent,
            &src_ref,
            &upstream_proto,
            &caller_proto,
            applied.direct_base_url.clone(),
            new_port,
            &token,
            applied.model.clone(),
            applied.subagent_model.as_deref(),
            applied.tiers.as_ref(),
            &settings.claude_long_context,
            effort_level,
            reusable_val,
            Some(&applied),
            &model_meta,
            false,
        ) else {
            continue;
        };
        if plan.files.iter().any(|item| backup_encrypted(&item.path, &backup_dir).is_err()) {
            continue;
        }
        if write_group_expected(&plan.files).is_ok()
            && store::update_applied(&conn, &rec.agent, &plan.applied).is_ok()
        {
            updated.push(rec.agent.clone());
        }
    }
    if !updated.is_empty() {
        crate::gateway::runtime_state::invalidate_global();
        let _ = app.emit(crate::events::GATEWAY_WIRING_CHANGED, ());
    }
    updated
}

/// 删除连接前自动清理引用它的直连与桥接记录：未漂移者先还原配置再置 idle（按需停桥接监听），已漂移者只清除连接引用保留现网配置。
pub fn cleanup_direct_on_remove(app: &tauri::AppHandle, connection_id: &str) -> bool {
    let settings = app.state::<crate::Cfg>().0.get();
    let active_port = active_bridge_or_proxy_port(&settings);
    let targets = {
        let state = app.state::<crate::Db>();
        let Ok(conn) = state.0.lock() else { return false };
        store::direct_agents_for_connection(&conn, connection_id)
    };
    if targets.is_empty() {
        return false;
    }
    let _ = crate::cli_switch::with_switch(|| {
        for rec in &targets {
            let st = status_with(&rec.agent, active_port, Some(rec));
            if st.is_direct_wired {
                if unwire_locked(app, &rec.agent).is_ok() {
                    continue;
                }
            }
            if let Ok(conn) = app.state::<crate::Db>().0.lock() {
                let _ = store::clear_direct_reference(&conn, &rec.agent);
            }
        }
        stop_idle_bridge_listener(app);
        crate::gateway::runtime_state::invalidate_global();
        Ok::<(), String>(())
    });
    true
}

/// 编辑连接 / 替换密钥后的统一直连收尾：勾选同步则重刷未漂移工具，否则仅在有直连引用时通知前端刷新状态（显现 `credential_outdated`）。
pub async fn finish_direct_sync(
    app: &tauri::AppHandle,
    id: &str,
    sync_direct: Option<bool>,
) -> Result<Vec<String>, String> {
    if sync_direct.unwrap_or(true) {
        let app_for_sync = app.clone();
        let sync_id = id.to_string();
        return tauri::async_runtime::spawn_blocking(move || {
            sync_direct_for_connection(&app_for_sync, &sync_id)
        })
        .await
        .map_err(|e| e.to_string())?;
    }
    let has_direct = {
        let state = app.state::<crate::Db>();
        let conn = state.0.lock().map_err(|_| "数据库不可用".to_string())?;
        !store::direct_agents_for_connection(&conn, id).is_empty()
    };
    if has_direct {
        let _ = app.emit(crate::events::GATEWAY_WIRING_CHANGED, ());
    }
    Ok(Vec::new())
}

/// 账号卡片「启用」收口到统一直连通道：把默认对应的 CLI 接到此连接。
pub fn enable_connection_direct(app: &tauri::AppHandle, id: &str) -> Result<String, String> {
    let creds = {
        let state = app.state::<crate::Db>();
        let conn = state.0.lock().map_err(|_| "数据库不可用".to_string())?;
        crate::connections::creds_of(&conn, id).map_err(|e| e.to_string())?
    }
    .ok_or_else(|| "连接不存在".to_string())?;
    let agent = match creds.platform.as_str() {
        "claude" => "claude-code",
        "codex" => "codex",
        "gemini" => "gemini",
        "opencode" => "opencode",
        other => return Err(format!("暂不支持将 {other} 连接直接启用到 CLI")),
    };
    let msg = wire_direct(app, agent, id, creds.model.as_deref(), None, None)?;
    {
        let state = app.state::<crate::Db>();
        let conn = state.0.lock().map_err(|_| "数据库不可用".to_string())?;
        crate::connections::set_paused(&conn, id, false)?;
    }
    crate::gateway::runtime_state::invalidate_global();
    Ok(msg)
}
