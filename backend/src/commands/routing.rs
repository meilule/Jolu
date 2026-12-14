//! 模型路由：网关状态、服务池、分组、预设、流水与上下文观察。

use tauri::{Emitter, Manager, State};

use crate::app::state::{with_app_database, with_app_reader, with_reader, Cfg, Db, DbRead};
use crate::{connections, service, settings};

pub(crate) type GatewayStatus = service::gateway::status::GatewayStatus;

pub(crate) fn build_catalog_on_conn(
    app: &tauri::AppHandle,
    conn: &rusqlite::Connection,
) -> Result<Vec<crate::gateway::catalog::CatalogModel>, String> {
    crate::gateway::models_dev::refresh_if_stale(app);
    let meta_catalog = crate::gateway::models_dev::cached(app);
    service::gateway::catalog::list(conn, &|model: &str| {
        meta_catalog
            .as_ref()
            .and_then(|catalog| crate::gateway::models_dev::lookup_meta(catalog, model))
    })
}

pub(crate) fn build_pools_on_conn(
    app: &tauri::AppHandle,
    conn: &rusqlite::Connection,
    default_conn: Option<&str>,
) -> Result<Vec<crate::gateway::pools::VendorPoolView>, String> {
    crate::gateway::models_dev::refresh_if_stale(app);
    let meta_catalog = crate::gateway::models_dev::cached(app);
    let running = crate::proxy::running_deps();
    let now = chrono::Utc::now().timestamp_millis();
    let cooldown_ms_of = |cred_key: &str| -> u64 {
        let Some(deps) = running.as_ref() else { return 0 };
        let Some(cd) = deps.cooldowns.as_ref() else { return 0 };
        let rem = cd.lock().ok().map(|g| g.remaining_ms(cred_key, now)).unwrap_or(0);
        if rem <= 0 { 0 } else { rem as u64 }
    };
    let sessions_of = |connection_id: &str| -> usize {
        let Some(deps) = running.as_ref() else { return 0 };
        let Some(aff) = deps.affinity.as_ref() else { return 0 };
        aff.lock().ok().map(|g| g.count_for(connection_id)).unwrap_or(0)
    };
    crate::gateway::pools::overview(
        conn,
        default_conn,
        &cooldown_ms_of,
        &sessions_of,
        &|model: &str| {
            meta_catalog
                .as_ref()
                .and_then(|catalog| crate::gateway::models_dev::lookup_meta(catalog, model))
        },
    )
}

pub(crate) fn build_day_overview_on_conn(
    conn: &rusqlite::Connection,
    range: Option<&str>,
) -> Result<crate::gateway::route_log::DayOverview, String> {
    let today = chrono::Local::now().date_naive();
    let range = crate::gateway::route_log::Range::parse(range);
    let (current_start, prior_start) = range.bounds(today);
    let prior_end = range.prior_end(today, chrono::Local::now().timestamp_millis());
    crate::gateway::route_log::day_overview_until(
        conn,
        current_start,
        prior_start,
        prior_end,
        range.end_exclusive(today),
    )
    .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn gateway_set_default_source(
    app: tauri::AppHandle,
    connection_id: Option<String>,
) -> Result<Option<String>, String> {
    if let Some(id) = connection_id.clone() {
        with_app_reader(&app, move |conn| {
            service::gateway::status::validate_default_source(conn, &id)
        })
        .await?;
    }
    let next_id = connection_id.clone();
    let app_for_save = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        app_for_save
            .state::<Cfg>()
            .0
            .try_update(|settings| {
                settings.gateway_default_connection = next_id.clone();
            })
            .map_err(|error| format!("保存默认来源失败：{error}"))
    })
    .await
    .map_err(|e| e.to_string())??;
    crate::events::settings_changed(&app);
    Ok(connection_id)
}

#[tauri::command]
pub(crate) async fn gateway_status(app: tauri::AppHandle) -> GatewayStatus {
    let settings = app.state::<Cfg>().0.get();
    let fallback = settings.clone();
    match with_app_reader(&app, move |conn| {
        Ok(service::gateway::status::status(&settings, conn))
    })
    .await
    {
        Ok(status) => status,
        Err(_) => service::gateway::status::status_without_db(&fallback),
    }
}

#[tauri::command]
pub(crate) async fn gateway_suggest_port(app: tauri::AppHandle) -> Result<u16, String> {
    let settings = app.state::<Cfg>().0.get();
    let bind_host = if settings.gateway_shared_lan {
        "0.0.0.0"
    } else {
        "127.0.0.1"
    };
    let port = settings.proxy_port;
    tauri::async_runtime::spawn_blocking(move || crate::proxy::suggest_port(bind_host, port))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn gateway_set_port(
    app: tauri::AppHandle,
    port: u16,
    restore_wired: Option<bool>,
) -> Result<crate::proxy::GatewayPortOutcome, String> {
    let restore = restore_wired.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || crate::proxy::set_gateway_port(&app, port, restore))
        .await
        .map_err(|e| e.to_string())?
}

fn gateway_set_mode_sync(
    app: &tauri::AppHandle,
    mode: String,
    default_connection: Option<String>,
) -> Result<settings::Settings, String> {
    if !matches!(mode.as_str(), "observe" | "relay") {
        return Err("模式只能是 observe 或 relay".into());
    }
    let settings = app.state::<Cfg>().0.get();
    if mode == "observe" && settings.proxy_mode == "relay" {
        crate::gateway::escape::manual(app);
    }
    if mode == "relay" && settings.proxy_mode != "relay" {
        crate::cli_switch::with_switch(|| {
            crate::proxy::stop();
            let _ = crate::proxy_config::restore_all_saved(app);
            Ok::<(), String>(())
        })?;
    }
    let previous_mode = settings.proxy_mode.clone();
    let previous_enabled = settings.proxy_enabled;
    let next = app
        .state::<Cfg>()
        .0
        .try_update(|settings| {
            settings.proxy_mode = mode.clone();
            settings.gateway_default_connection = default_connection;
            if mode == "relay" {
                settings.proxy_enabled = true;
            }
        })
        .map_err(|error| format!("保存网关设置失败：{error}"))?;
    if mode == "relay" {
        if let Err(error) = crate::proxy::start(app) {
            app.state::<Cfg>().0.update(|settings| {
                settings.proxy_mode = previous_mode;
                settings.proxy_enabled = previous_enabled;
            });
            crate::events::settings_changed(app);
            if previous_enabled {
                let _ = crate::proxy::set_proxy(app, settings.proxy_port, true, settings.proxy_fallback_direct);
            }
            return Err(format!("启动模型入口失败：{error}"));
        }
    }
    crate::events::settings_changed(app);
    Ok(next)
}

#[tauri::command]
pub(crate) async fn gateway_set_mode(
    app: tauri::AppHandle,
    mode: String,
    default_connection: Option<String>,
) -> Result<settings::Settings, String> {
    tauri::async_runtime::spawn_blocking(move || gateway_set_mode_sync(&app, mode, default_connection))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn gateway_set_serve(
    app: tauri::AppHandle,
    connection_id: String,
    enabled: bool,
) -> Result<(), String> {
    with_app_database(&app, move |db| connections::set_serve(db, &connection_id, enabled)).await?;
    crate::events::catalog_changed(&app);
    Ok(())
}

#[derive(serde::Serialize)]
pub(crate) struct ServeBatchItem {
    connection_id: String,
    ok: bool,
    error: Option<String>,
}

#[tauri::command]
pub(crate) async fn gateway_set_serve_many(
    app: tauri::AppHandle,
    connection_ids: Vec<String>,
    enabled: bool,
) -> Result<Vec<ServeBatchItem>, String> {
    let items: Vec<ServeBatchItem> = with_app_database(&app, move |db| {
        Ok(connection_ids
            .into_iter()
            .map(|id| match connections::set_serve(db, &id, enabled) {
                Ok(()) => ServeBatchItem { connection_id: id, ok: true, error: None },
                Err(error) => ServeBatchItem { connection_id: id, ok: false, error: Some(error) },
            })
            .collect())
    })
    .await?;
    if items.iter().any(|item| item.ok) {
        crate::events::catalog_changed(&app);
    }
    Ok(items)
}

#[tauri::command]
pub(crate) async fn gateway_source_usage(
    app: tauri::AppHandle,
) -> Result<Vec<crate::gateway::route_log::SourceUsage>, String> {
    with_app_reader(&app, |conn| {
        crate::gateway::route_log::source_usage(conn).map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn gateway_source_capabilities(
    app: tauri::AppHandle,
) -> Result<Vec<crate::gateway::subscription::Capability>, String> {
    with_app_reader(&app, |db| crate::gateway::subscription::capabilities(db)).await
}

#[tauri::command]
pub(crate) async fn gateway_groups(app: tauri::AppHandle) -> Result<crate::gateway::groups::GroupsDto, String> {
    with_app_reader(&app, |conn| service::gateway::groups::list(conn)).await
}

#[tauri::command]
pub(crate) async fn gateway_group_create(
    app: tauri::AppHandle,
    kind: String,
    name: String,
) -> Result<crate::gateway::groups::GroupDto, String> {
    with_app_database(&app, move |conn| service::gateway::groups::create(conn, &kind, &name)).await
}

#[tauri::command]
pub(crate) async fn gateway_group_rename(
    app: tauri::AppHandle,
    kind: String,
    id: String,
    name: String,
) -> Result<(), String> {
    with_app_database(&app, move |conn| service::gateway::groups::rename(conn, &kind, &id, &name)).await
}

#[tauri::command]
pub(crate) async fn gateway_group_delete(app: tauri::AppHandle, kind: String, id: String) -> Result<(), String> {
    with_app_database(&app, move |conn| service::gateway::groups::delete(conn, &kind, &id)).await
}

#[tauri::command]
pub(crate) async fn gateway_group_reorder(
    app: tauri::AppHandle,
    kind: String,
    ids: Vec<String>,
) -> Result<(), String> {
    with_app_database(&app, move |conn| service::gateway::groups::reorder(conn, &kind, &ids)).await
}

#[tauri::command]
pub(crate) async fn gateway_group_move(
    app: tauri::AppHandle,
    kind: String,
    member: String,
    group_id: Option<String>,
) -> Result<(), String> {
    with_app_database(&app, move |conn| {
        service::gateway::groups::move_member(conn, &kind, &member, group_id.as_deref())
    })
    .await
}

#[tauri::command]
pub(crate) async fn gateway_set_slug(
    app: tauri::AppHandle,
    connection_id: String,
    slug: String,
) -> Result<String, String> {
    let (old, new, record) = with_app_database(&app, move |conn| {
        let old: Option<String> = conn
            .query_row("SELECT slug FROM connections WHERE id = ?1", [&connection_id], |r| r.get(0))
            .ok()
            .flatten();
        let new = connections::set_slug(conn, &connection_id, &slug)?;
        Ok((old, new, crate::gateway::wiring_store::load(conn, "claude-code")))
    })
    .await?;
    crate::events::catalog_changed(&app);
    if let (Some(old), Some(record)) = (
        old.filter(|o| *o != new),
        record.filter(|r| r.state == "wired" && !r.is_direct()),
    ) {
        if let Some((model, subagent, tiers)) = record
            .applied()
            .and_then(|applied| crate::gateway::wiring_store::renamed_slug(&applied, &old, &new))
        {
            let model = model.map(|m| m.trim_end_matches("[1m]").trim_end_matches("[1M]").to_string());
            let app_wire = app.clone();
            let new_label = new.clone();
            let wire_res = tauri::async_runtime::spawn_blocking(move || {
                crate::gateway::escape::wire_agents(
                    &app_wire,
                    &["claude-code".to_string()],
                    model.as_deref(),
                    subagent.as_deref(),
                    tiers.as_ref(),
                )
            })
            .await
            .map_err(|e| e.to_string())?;
            if let Err(error) = wire_res {
                eprintln!("[接线] 来源改 id 后重写 Claude Code 接线失败：{error}");
                return Err(format!(
                    "菜单 id 已改为「{new_label}」，但 Claude Code 的接线没能同步更新：{error}。请在接线面板重新接线"
                ));
            }
            let _ = app.emit(crate::events::GATEWAY_WIRING_CHANGED, ());
        }
    }
    Ok(new)
}

#[tauri::command]
pub(crate) async fn gateway_catalog(
    app: tauri::AppHandle,
) -> Result<Vec<crate::gateway::catalog::CatalogModel>, String> {
    let app_handle = app.clone();
    with_app_reader(&app, move |conn| build_catalog_on_conn(&app_handle, conn)).await
}

#[tauri::command]
pub(crate) async fn gateway_profiles_list(
    app: tauri::AppHandle,
) -> Result<Vec<crate::gateway::profiles::Profile>, String> {
    with_app_reader(&app, |conn| {
        crate::gateway::profiles::list(conn).map_err(|error| error.to_string())
    })
    .await
}

fn gateway_profiles_save_sync(
    app: &tauri::AppHandle,
    name: String,
) -> Result<crate::gateway::profiles::Profile, String> {
    let state = app.state::<Db>();
    let conn = state.0.lock().map_err(|_| "数据库不可用".to_string())?;
    let agents = crate::gateway::profiles::capture_current(&conn)?;
    let default_connection = app.state::<Cfg>().0.get().gateway_default_connection;
    let extras = crate::gateway::profiles::capture_extras(
        &conn,
        default_connection,
        chrono::Utc::now().timestamp_millis(),
    );
    crate::gateway::profiles::save_with(&conn, &name, &agents, &extras)
}

#[tauri::command]
pub(crate) async fn gateway_profiles_save(
    app: tauri::AppHandle,
    name: String,
) -> Result<crate::gateway::profiles::Profile, String> {
    tauri::async_runtime::spawn_blocking(move || gateway_profiles_save_sync(&app, name))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn gateway_profiles_delete(app: tauri::AppHandle, name: String) -> Result<bool, String> {
    with_app_database(&app, move |conn| crate::gateway::profiles::delete(conn, &name)).await
}

fn gateway_profiles_apply_sync(
    app: &tauri::AppHandle,
    name: String,
) -> Result<crate::gateway::profiles::ApplyResult, String> {
    let state = app.state::<Db>();
    let profile = {
        let conn = state.0.lock().map_err(|_| "数据库不可用".to_string())?;
        crate::gateway::profiles::get(&conn, &name)?.ok_or_else(|| format!("没有名为「{name}」的 Profile"))?
    };
    let wired = {
        let conn = state.0.lock().map_err(|_| "数据库不可用".to_string())?;
        crate::gateway::profiles::capture_current(&conn)?
    };
    let mut switched = Vec::new();
    let mut skipped = Vec::new();
    for (agent, model) in &profile.agents {
        if !wired.contains_key(agent) {
            skipped.push(agent.clone());
            continue;
        }
        let current = {
            let conn = state.0.lock().map_err(|_| "数据库不可用".to_string())?;
            crate::gateway::wiring_store::load(&conn, agent).and_then(|record| record.applied())
        };
        let saved = profile.extras.agents.get(agent);
        let tiers = saved
            .and_then(|s| s.tiers.clone())
            .or_else(|| current.as_ref().and_then(|a| a.tiers.clone()));
        let subagent = saved
            .map(|s| s.subagent_model.clone())
            .unwrap_or_else(|| current.as_ref().and_then(|a| a.subagent_model.clone()));
        match crate::gateway::escape::wire_agents(
            app,
            std::slice::from_ref(agent),
            Some(model),
            subagent.as_deref(),
            tiers.as_ref(),
        ) {
            Ok(_) => switched.push(format!("{agent} → {model}")),
            Err(error) => skipped.push(format!("{agent}（{error}）")),
        }
    }
    if switched.is_empty() {
        return Err(format!(
            "没有可切换的 agent：{}",
            if skipped.is_empty() {
                "Profile 里没有已接线的成员".into()
            } else {
                format!("跳过：{}", skipped.join("、"))
            }
        ));
    }
    if let Some(default_connection) = profile.extras.default_connection.clone() {
        let _ = app
            .state::<Cfg>()
            .0
            .try_update(|settings| settings.gateway_default_connection = Some(default_connection));
    }
    {
        let conn = state.0.lock().map_err(|_| "数据库不可用".to_string())?;
        crate::gateway::profiles::set_active(&conn, Some(&profile.name));
    }
    let mut message = format!("已切换 {}", switched.join("、"));
    if !skipped.is_empty() {
        message.push_str(&format!("；跳过 {}", skipped.join("、")));
    }
    Ok(crate::gateway::profiles::ApplyResult { switched, skipped, message })
}

#[tauri::command]
pub(crate) async fn gateway_profiles_apply(
    app: tauri::AppHandle,
    name: String,
) -> Result<crate::gateway::profiles::ApplyResult, String> {
    tauri::async_runtime::spawn_blocking(move || gateway_profiles_apply_sync(&app, name))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn gateway_routing_group_list(
    app: tauri::AppHandle,
) -> Result<Vec<crate::gateway::routing_groups::RoutingGroup>, String> {
    with_app_reader(&app, |conn| {
        crate::gateway::routing_groups::list(conn).map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn gateway_routing_group_create(
    app: tauri::AppHandle,
    slug: String,
    name: String,
    strategy: String,
    members: Vec<crate::gateway::routing_groups::GroupMember>,
    intent: Option<crate::gateway::routing_groups::IntentConfig>,
    hide_members: Option<bool>,
) -> Result<crate::gateway::routing_groups::RoutingGroup, String> {
    let group = with_app_database(&app, move |conn| {
        let mut group = crate::gateway::routing_groups::create(conn, &slug, &name, &strategy, &members, intent.as_ref())?;
        if let Some(hide) = hide_members {
            crate::gateway::routing_groups::set_hide_members(conn, &slug, hide)?;
            group.hide_members = hide;
        }
        Ok(group)
    })
    .await?;
    crate::events::catalog_changed(&app);
    Ok(group)
}

#[tauri::command]
pub(crate) async fn gateway_routing_group_update(
    app: tauri::AppHandle,
    slug: String,
    name: Option<String>,
    strategy: Option<String>,
    members: Option<Vec<crate::gateway::routing_groups::GroupMember>>,
    intent: Option<crate::gateway::routing_groups::IntentConfig>,
    hide_members: Option<bool>,
) -> Result<(), String> {
    with_app_database(&app, move |conn| {
        crate::gateway::routing_groups::update(
            conn,
            &slug,
            name.as_deref(),
            strategy.as_deref(),
            members.as_deref(),
            intent.as_ref(),
        )?;
        if let Some(hide) = hide_members {
            crate::gateway::routing_groups::set_hide_members(conn, &slug, hide)?;
        }
        Ok(())
    })
    .await?;
    crate::events::catalog_changed(&app);
    Ok(())
}

#[tauri::command]
pub(crate) async fn gateway_routing_group_set_hide_members(
    app: tauri::AppHandle,
    slug: String,
    hide_members: bool,
) -> Result<(), String> {
    with_app_database(&app, move |conn| {
        crate::gateway::routing_groups::set_hide_members(conn, &slug, hide_members)
    })
    .await?;
    crate::events::catalog_changed(&app);
    Ok(())
}

#[tauri::command]
pub(crate) async fn gateway_pools(
    app: tauri::AppHandle,
) -> Result<Vec<crate::gateway::pools::VendorPoolView>, String> {
    let default_conn = app.state::<Cfg>().0.get().gateway_default_connection;
    let app_handle = app.clone();
    with_app_reader(&app, move |conn| {
        build_pools_on_conn(&app_handle, conn, default_conn.as_deref())
    })
    .await
}

#[tauri::command]
pub(crate) async fn gateway_pool_prioritize(
    app: tauri::AppHandle,
    connection_id: String,
) -> Result<(), String> {
    with_app_database(&app, move |conn| {
        crate::gateway::pools::prioritize_connection(conn, &connection_id)
    })
    .await?;
    if let Some(deps) = crate::proxy::running_deps() {
        if let Ok(idx) = deps.pool_index() {
            if let Ok(mut guard) = idx.lock() {
                guard.invalidate();
            }
        }
    }
    let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ());
    crate::events::catalog_changed(&app);
    Ok(())
}

#[tauri::command]
pub(crate) async fn gateway_pool_restore_cooldown(
    app: tauri::AppHandle,
    connection_id: String,
) -> Result<(), String> {
    let cred_key: String = with_app_database(&app, move |conn| {
        let fp: Option<String> = conn
            .query_row("SELECT account_fp FROM connections WHERE id = ?1", [&connection_id], |r| r.get(0))
            .map_err(|_| "账号不存在".to_string())?;
        let _ = conn.execute(
            "UPDATE connections SET status = 'connected', exhausted_day = NULL WHERE id = ?1 AND status = 'exhausted'",
            [&connection_id],
        );
        Ok(fp.unwrap_or_else(|| format!("id:{connection_id}")))
    })
    .await?;
    if let Some(deps) = crate::proxy::running_deps() {
        if let Some(cd) = deps.cooldowns.as_ref() {
            if let Ok(mut guard) = cd.lock() {
                guard.clear(&cred_key);
            }
        }
        if let Ok(idx) = deps.pool_index() {
            if let Ok(mut guard) = idx.lock() {
                guard.invalidate();
            }
        }
    }
    crate::events::catalog_changed(&app);
    Ok(())
}

#[tauri::command]
pub(crate) async fn gateway_pool_set_model_enabled(
    app: tauri::AppHandle,
    pool_slug: String,
    model: String,
    enabled: bool,
) -> Result<(), String> {
    with_app_database(&app, move |conn| {
        crate::gateway::pools::set_model_enabled(conn, &pool_slug, &model, enabled)
    })
    .await?;
    crate::events::catalog_changed(&app);
    Ok(())
}

#[tauri::command]
pub(crate) async fn gateway_pool_set_all_models(
    app: tauri::AppHandle,
    pool_slug: String,
    enabled: bool,
) -> Result<(), String> {
    with_app_database(&app, move |conn| {
        crate::gateway::pools::set_all_models(conn, &pool_slug, enabled)
    })
    .await?;
    crate::events::catalog_changed(&app);
    Ok(())
}

#[tauri::command]
pub(crate) async fn gateway_pool_add_manual_model(
    app: tauri::AppHandle,
    pool_slug: String,
    model: String,
) -> Result<(), String> {
    with_app_database(&app, move |conn| {
        crate::gateway::pools::add_manual_model(conn, &pool_slug, &model)
    })
    .await?;
    crate::events::catalog_changed(&app);
    Ok(())
}

#[tauri::command]
pub(crate) async fn gateway_routing_group_delete(app: tauri::AppHandle, slug: String) -> Result<(), String> {
    with_app_database(&app, move |conn| crate::gateway::routing_groups::delete(conn, &slug)).await?;
    crate::events::catalog_changed(&app);
    Ok(())
}

#[tauri::command]
pub(crate) async fn gateway_route_log(
    app: tauri::AppHandle,
) -> Result<Vec<crate::gateway::route_log::RouteLogEntry>, String> {
    with_app_reader(&app, |conn| {
        crate::gateway::route_log::recent(conn, 20).map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn gateway_route_log_page(
    app: tauri::AppHandle,
    page: i64,
    page_size: i64,
    upper_id: Option<i64>,
) -> Result<crate::gateway::route_log::RouteLogPage, String> {
    with_app_reader(&app, move |conn| {
        crate::gateway::route_log::page(conn, page, page_size, upper_id).map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn gateway_sessions_overview(
    app: tauri::AppHandle,
) -> Result<crate::gateway::sessions::SessionsOverview, String> {
    with_app_reader(&app, |conn| {
        crate::gateway::sessions::overview(conn).map_err(|error| error.to_string())
    })
    .await
}

#[derive(serde::Serialize)]
pub(crate) struct GatewayTodayCounts {
    pub(crate) since: i64,
    pub(crate) at: i64,
    pub(crate) ok: i64,
    pub(crate) rejected: i64,
    pub(crate) failed: i64,
    pub(crate) partial: bool,
}

#[tauri::command]
pub(crate) async fn gateway_today_counts(app: tauri::AppHandle) -> Result<GatewayTodayCounts, String> {
    let since = chrono::Local::now()
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .and_then(|midnight| midnight.and_local_timezone(chrono::Local).earliest())
        .map(|midnight| midnight.timestamp_millis())
        .unwrap_or(0);
    with_app_reader(&app, move |conn| {
        let (ok, rejected, failed) = crate::gateway::route_log::counts_since(conn, since).map_err(|e| e.to_string())?;
        let partial = crate::gateway::route_log::truncated_since(conn, since).map_err(|e| e.to_string())?;
        let at = chrono::Local::now().timestamp_millis();
        Ok(GatewayTodayCounts { since, at, ok, rejected, failed, partial })
    })
    .await
}

#[tauri::command]
pub(crate) async fn gateway_day_overview(
    app: tauri::AppHandle,
    range: Option<String>,
) -> Result<crate::gateway::route_log::DayOverview, String> {
    with_app_reader(&app, move |conn| {
        build_day_overview_on_conn(conn, range.as_deref())
    })
    .await
}

/// 模型路由页单次 WAL 并发快照：把原本 11 次 IPC 合并为 1 次只读查询。
#[derive(serde::Serialize)]
pub(crate) struct GatewayPageSnapshot {
    status: GatewayStatus,
    catalog: Vec<crate::gateway::catalog::CatalogModel>,
    shared_lan: bool,
    day: Option<crate::gateway::route_log::DayOverview>,
    route_log: Option<crate::gateway::route_log::RouteLogPage>,
    contexts: Option<Vec<crate::gateway::context::query::SessionRow>>,
    routing_groups: Vec<crate::gateway::routing_groups::RoutingGroup>,
    middlewares: Option<Vec<crate::gateway::middleware::Middleware>>,
    stats: Option<crate::usage_stats::Overview>,
    pools: Vec<crate::gateway::pools::VendorPoolView>,
    client_keys: Vec<crate::gateway::access::ClientKeySummary>,
}

#[tauri::command]
pub(crate) async fn gateway_page_snapshot(
    app: tauri::AppHandle,
    range: Option<String>,
    log_page_size: Option<i64>,
    stats_start: i64,
    stats_end: i64,
) -> Result<GatewayPageSnapshot, String> {
    let settings = app.state::<Cfg>().0.get();
    let shared_lan = settings.gateway_shared_lan;
    let page_size = log_page_size.unwrap_or(240).clamp(1, 500);
    let app_handle = app.clone();
    let snapshot = with_app_reader(&app, move |conn| {
        let status = service::gateway::status::status(&settings, conn);
        let catalog = build_catalog_on_conn(&app_handle, conn)?;
        let day = build_day_overview_on_conn(conn, range.as_deref()).ok();
        let route_log = crate::gateway::route_log::page(conn, 1, page_size, None).ok();
        let contexts = crate::gateway::context::query::sessions(conn).ok();
        let routing_groups = crate::gateway::routing_groups::list(conn).unwrap_or_default();
        let middlewares = service::gateway::middleware::list(conn).ok();
        let filter = crate::usage_stats::StatsFilter {
            start: stats_start,
            end: stats_end,
            platform: None,
            connections: Vec::new(),
            model: None,
            status: None,
            search: None,
            billing_scope: None,
        };
        let stats = filter
            .validate()
            .ok()
            .and_then(|()| crate::usage_stats::overview(conn, &filter).ok());
        let pools = build_pools_on_conn(&app_handle, conn, settings.gateway_default_connection.as_deref())
            .unwrap_or_default();
        let client_keys = service::gateway::client_keys::list(conn).unwrap_or_default();
        Ok(GatewayPageSnapshot {
            status,
            catalog,
            shared_lan,
            day,
            route_log,
            contexts,
            routing_groups,
            middlewares,
            stats,
            pools,
            client_keys,
        })
    })
    .await?;
    if snapshot
        .stats
        .as_ref()
        .is_some_and(|view| !view.cost.unpriced_no_price.is_empty())
        && app.state::<Cfg>().0.get().models_dev_auto_sync
    {
        crate::gateway::models_dev::refresh_on_missing(&app);
    }
    Ok(snapshot)
}

/// 供应商「账号管理」页签单次 WAL 并发快照：合并目录、路由组、厂商池、接线状态与来源用量。
#[derive(serde::Serialize)]
pub(crate) struct ProvidersRoutingSnapshot {
    status: GatewayStatus,
    catalog: Vec<crate::gateway::catalog::CatalogModel>,
    groups: Vec<crate::gateway::routing_groups::RoutingGroup>,
    pools: Vec<crate::gateway::pools::VendorPoolView>,
    usage: Vec<crate::gateway::route_log::SourceUsage>,
}

#[tauri::command]
pub(crate) async fn providers_routing_snapshot(
    app: tauri::AppHandle,
) -> Result<ProvidersRoutingSnapshot, String> {
    let settings = app.state::<Cfg>().0.get();
    let app_handle = app.clone();
    with_app_reader(&app, move |conn| {
        let status = service::gateway::status::status(&settings, conn);
        let catalog = build_catalog_on_conn(&app_handle, conn).unwrap_or_default();
        let groups = crate::gateway::routing_groups::list(conn).unwrap_or_default();
        let pools = build_pools_on_conn(&app_handle, conn, settings.gateway_default_connection.as_deref())
            .unwrap_or_default();
        let usage = crate::gateway::route_log::source_usage(conn).unwrap_or_default();
        Ok(ProvidersRoutingSnapshot {
            status,
            catalog,
            groups,
            pools,
            usage,
        })
    })
    .await
}

#[tauri::command]
pub(crate) async fn gateway_context_sessions(
    db: State<'_, DbRead>,
) -> Result<Vec<crate::gateway::context::query::SessionRow>, String> {
    with_reader(db.0.clone(), |conn| crate::gateway::context::query::sessions(conn).map_err(|e| e.to_string())).await
}

#[tauri::command]
pub(crate) async fn gateway_context_snapshot(
    db: State<'_, DbRead>,
    platform: String,
    session_id: String,
    snapshot_id: Option<i64>,
) -> Result<Option<crate::gateway::context::query::SnapshotDetail>, String> {
    with_reader(db.0.clone(), move |conn| {
        crate::gateway::context::query::snapshot(conn, &platform, &session_id, snapshot_id).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn gateway_context_items(
    db: State<'_, DbRead>,
    snapshot_id: i64,
    kind: Option<crate::gateway::context::Kind>,
    search: Option<String>,
) -> Result<Option<Vec<crate::gateway::context::query::ItemRow>>, String> {
    with_reader(db.0.clone(), move |conn| {
        crate::gateway::context::query::items(conn, snapshot_id, kind, search.as_deref()).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn gateway_context_tool_items(
    db: State<'_, DbRead>,
    snapshot_id: i64,
    tool: Option<String>,
) -> Result<Option<Vec<crate::gateway::context::ToolResult>>, String> {
    with_reader(db.0.clone(), move |conn| {
        crate::gateway::context::query::tool_items(conn, snapshot_id, tool.as_deref()).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn gateway_context_history(
    db: State<'_, DbRead>,
    platform: String,
    session_id: String,
) -> Result<Vec<crate::gateway::context::query::SnapshotSummary>, String> {
    with_reader(db.0.clone(), move |conn| {
        crate::gateway::context::query::history(conn, &platform, &session_id).map_err(|e| e.to_string())
    })
    .await
}

/// 5.5：执行命令行代办请求（仅限 `cli_requests::ACTIONS` 白名单动作）。
pub(crate) fn handle_cli_request(
    app: &tauri::AppHandle,
    request: &crate::cli_requests::Request,
) -> crate::cli_requests::Response {
    let reply = |result: Result<String, String>| match result {
        Ok(message) => crate::cli_requests::Response { ok: true, message },
        Err(message) => crate::cli_requests::Response { ok: false, message },
    };
    let name = request.name.clone().unwrap_or_default();
    match request.action.as_str() {
        "profile_use" => reply(
            gateway_profiles_apply_sync(app, name).map(|result| result.message),
        ),
        "profile_save" => reply(gateway_profiles_save_sync(app, name).map(|profile| {
            format!("已保存 Profile「{}」：{} 个工具", profile.name, profile.agents.len())
        })),
        "serve" => {
            let settings = app.state::<Cfg>().0.get();
            let (mode, _) = crate::gateway::mode_from(&settings);
            if settings.proxy_enabled && mode == crate::gateway::Mode::Relay {
                return crate::cli_requests::Response {
                    ok: true,
                    message: format!("模型路由已在运行：http://127.0.0.1:{}", settings.proxy_port),
                };
            }
            let result = gateway_set_mode_sync(
                app,
                "relay".into(),
                settings.gateway_default_connection.clone(),
            )
            .map(|next| format!("已开启模型路由：http://127.0.0.1:{}", next.proxy_port));
            crate::events::settings_changed(app);
            reply(result)
        }
        other => crate::cli_requests::Response {
            ok: false,
            message: format!("不支持的请求：{other}"),
        },
    }
}
