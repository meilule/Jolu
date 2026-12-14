//! 供应商连接的编辑、密钥轮换、启停与删除实现（由 `commands/providers.rs` 的命令壳委托）。

use std::collections::HashMap;

use tauri::{Emitter, Manager, State};

use crate::app::state::{invalidate_network_cache, with_database, Cfg, Db};
use crate::{
    auth_snapshot, claude_auth, connections, island_clones, native_sources, platforms,
    provider_browser_auth, provider_key, quota, refresh_tray_menu, update_tray_icon, validation,
};

use super::providers::{QuotaExtrasInput, QuotaExtrasResult};

/// 恢复连接前先验证它保存的凭证还能用（浏览器授权、本机原生登录、API Key 三种各走各的校验）。
pub(crate) async fn validate_restored_connection(
    id: &str,
    current: &connections::Creds,
) -> Result<(), String> {
    let (id, current) = (id.to_string(), current.clone());
    tauri::async_runtime::spawn_blocking(move || {
        if current.kind == "auth" && provider_browser_auth::is_browser(current.secret.as_deref()) {
            return provider_browser_auth::validate(
                &id,
                &current.platform,
                current.secret.as_deref().unwrap_or_default(),
            );
        }
        if platforms::native(&current.platform) && current.kind == "auth" {
            return native_sources::check(&id, &current.platform).map(|_| ());
        }
        let secret = current
            .secret
            .ok_or("该连接没有保存凭证，请重新授权或读取本地登录")?;
        quota::validate_connection(
            &current.platform,
            &current.kind,
            &secret,
            current.base_url.as_deref(),
            current.model.as_deref(),
        )
    })
    .await
    .map_err(|_| "连接验证异常")?
}

pub(crate) async fn enable_connection_impl(
    app: tauri::AppHandle,
    db: State<'_, Db>,
    id: String,
) -> Result<String, String> {
    let info = with_database(db.0.clone(), {
        let id = id.clone();
        move |conn| connections::creds_of(conn, &id).map_err(|e| e.to_string())
    })
    .await?
    .ok_or("连接不存在")?;
    if provider_key::supported(&info.platform) && info.kind == "api" {
        let secret = info.secret.clone().ok_or("该连接没有保存 API Key")?;
        tauri::async_runtime::spawn_blocking(move || {
            provider_key::validate(&info.platform, &secret, info.base_url.as_deref())
        })
        .await
        .map_err(|e| e.to_string())??;
        let key = id.clone();
        with_database(db.0.clone(), move |conn| {
            connections::set_paused(conn, &key, false)
        })
        .await?;
        crate::gateway::runtime_state::invalidate_global();
        invalidate_network_cache(&id);
        let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ());
        return Ok("官方 Key 检测通过；仅保存连接，不修改外部应用登录或授予余额权限".into());
    }
    if matches!(info.platform.as_str(), "zcode" | "opencode") && info.kind == "api" {
        let secret = info.secret.clone().ok_or("该连接没有保存 API Key")?;
        tauri::async_runtime::spawn_blocking(move || {
            quota::validate_connection(
                &info.platform,
                "api",
                &secret,
                info.base_url.as_deref(),
                info.model.as_deref(),
            )
        })
        .await
        .map_err(|e| e.to_string())??;
        let key = id.clone();
        with_database(db.0.clone(), move |conn| {
            connections::set_paused(conn, &key, false)
        })
        .await?;
        crate::gateway::runtime_state::invalidate_global();
        invalidate_network_cache(&id);
        let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ());
        crate::events::refresh_requested(&app, Some(id.as_str()));
        return Ok("已恢复连接查询，原工具配置保持原样".into());
    }
    if info.kind == "auth"
        && (platforms::native(&info.platform)
            || provider_browser_auth::is_browser(info.secret.as_deref()))
    {
        validate_restored_connection(&id, &info).await?;
        let key = id.clone();
        with_database(db.0.clone(), move |conn| {
            connections::set_paused(conn, &key, false)
        })
        .await?;
        crate::gateway::runtime_state::invalidate_global();
        invalidate_network_cache(&id);
        let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ());
        crate::events::refresh_requested(&app, Some(id.as_str()));
        return Ok("已验证并恢复账号查询".into());
    }
    let result = tauri::async_runtime::spawn_blocking({
        let app = app.clone();
        let target = id.clone();
        move || crate::gateway::direct_ops::enable_connection_direct(&app, &target)
    })
    .await
    .map_err(|e| e.to_string())??;
    crate::gateway::runtime_state::invalidate_global();
    invalidate_network_cache(&id);
    let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ());
    Ok(result)
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn update_connection_impl(
    app: tauri::AppHandle,
    db: State<'_, Db>,
    cfg: State<'_, Cfg>,
    id: String,
    name: String,
    base_url: Option<String>,
    secret: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    context_1m: Option<bool>,
    protocol: Option<String>,
    supported_protocols: Option<Vec<String>>,
    protocol_urls: Option<HashMap<String, String>>,
    models: Option<Vec<String>>,
    sync_direct: Option<bool>,
) -> Result<Vec<String>, String> {
    let lookup_id = id.clone();
    let Some(current) = with_database(db.0.clone(), move |conn| {
        connections::creds_of(conn, &lookup_id).map_err(|e| e.to_string())
    })
    .await?
    else {
        return Err("连接不存在".into());
    };
    let trimmed_name = name.trim().to_string();
    let mut should_emit_catalog = false;

    if current.kind != "api" {
        let rename_id = id.clone();
        let rename_name = trimmed_name.clone();
        with_database(db.0.clone(), move |conn| {
            connections::rename_connection(conn, &rename_id, &rename_name)
        })
        .await?;
    } else {
        let final_base = base_url
            .map(|value| value.trim().trim_end_matches('/').to_string())
            .filter(|value| !value.is_empty());
        let final_base = connections::normalized_base_for(&current.platform, final_base);
        if provider_key::supported(&current.platform) {
            provider_key::check_base(&current.platform, final_base.as_deref())?;
        }
        let new_secret = secret
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        if new_secret.is_some() && current.paused {
            return Err("连接已断开，请先重新连接".into());
        }

        let clean_protocol = protocol
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(str::to_string);
        if let Some(ref p) = clean_protocol {
            if !connections::is_valid_protocol(p) {
                return Err("协议只能是 OpenAI 兼容、OpenAI Responses、Anthropic 兼容或 Gemini 兼容".into());
            }
        }
        let normalized_supported = match supported_protocols.as_deref() {
            Some(list) => Some(connections::normalize_supported_protocols(
                &current.platform,
                clean_protocol.as_deref().or(current.protocol.as_deref()),
                Some(list),
            )?),
            None => None,
        };
        let normalized_urls = match protocol_urls.as_ref() {
            Some(map) => {
                let norm = connections::normalize_protocol_urls(Some(map))?;
                let check_secret = new_secret
                    .as_deref()
                    .or(current.secret.as_deref())
                    .unwrap_or("");
                for url in norm.values() {
                    if crate::gateway::wiring::is_self_upstream(url, check_secret) {
                        return Err(connections::SELF_UPSTREAM_ERROR.into());
                    }
                }
                Some(norm)
            }
            None => None,
        };

        let base_changed = final_base != current.base_url;
        let key_changed = new_secret
            .as_deref()
            .is_some_and(|s| Some(s) != current.secret.as_deref());
        let cleaned_model = model
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_string);
        if base_changed || key_changed {
            connections::check_custom_key_change(&current.platform, cleaned_model.as_deref())?;
            let platform = current.platform.clone();
            let probe_secret = new_secret
                .clone()
                .or_else(|| current.secret.clone())
                .ok_or("该连接没有保存凭证，请填写 API Key")?;
            if final_base
                .as_deref()
                .is_some_and(|base| crate::gateway::wiring::is_self_upstream(base, &probe_secret))
            {
                return Err(connections::SELF_UPSTREAM_ERROR.into());
            }
            let probe_base = final_base.clone();
            let probe_model = cleaned_model.clone();
            tauri::async_runtime::spawn_blocking(move || {
                quota::validate_connection(
                    &platform,
                    "api",
                    &probe_secret,
                    probe_base.as_deref(),
                    probe_model.as_deref(),
                )
            })
            .await
            .map_err(|e| e.to_string())??;
        }
        should_emit_catalog = models.is_some()
            || clean_protocol.is_some()
            || normalized_supported.is_some()
            || normalized_urls.is_some()
            || base_changed;

        let update_id = id.clone();
        let rename_name = trimmed_name.clone();
        let cleaned_effort = effort
            .as_deref()
            .map(str::trim)
            .filter(|e| !e.is_empty())
            .map(str::to_string);
        with_database(db.0.clone(), move |conn| {
            apply_api_update_in_tx(
                conn,
                &update_id,
                &rename_name,
                new_secret.as_deref(),
                final_base.as_deref(),
                cleaned_model.as_deref(),
                cleaned_effort.as_deref(),
                context_1m,
                clean_protocol.as_deref(),
                normalized_supported.as_deref(),
                normalized_urls.as_ref(),
                models.as_deref(),
            )
        })
        .await?;
        if key_changed {
            crate::events::refresh_requested(&app, Some(id.as_str()));
        }
    }

    let mut renamed = false;
    cfg.0.try_update(|s| {
        renamed = island_clones::rename_connection(s, &id, &trimmed_name);
    })?;
    if renamed {
        crate::events::settings_changed(&app);
        refresh_tray_menu(&app);
    }
    crate::gateway::runtime_state::invalidate_global();
    invalidate_network_cache(&id);
    let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ());
    if should_emit_catalog {
        crate::events::catalog_changed(&app);
    }
    if current.kind == "api" {
        crate::gateway::direct_ops::finish_direct_sync(&app, &id, sync_direct).await
    } else {
        Ok(Vec::new())
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_api_update_in_tx(
    conn: &rusqlite::Connection,
    id: &str,
    name: &str,
    new_secret: Option<&str>,
    base_url: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
    context_1m: Option<bool>,
    protocol: Option<&str>,
    supported_protocols: Option<&[String]>,
    protocol_urls: Option<&HashMap<String, String>>,
    models: Option<&[String]>,
) -> Result<(), String> {
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    connections::rename_connection(&tx, id, name)?;
    if let Some(secret) = new_secret {
        connections::replace_api_key(&tx, id, secret)?;
    }
    connections::update_protocol_and_params(
        &tx,
        id,
        base_url,
        model,
        effort,
        context_1m,
        protocol,
        supported_protocols,
        protocol_urls,
        models,
    )?;
    tx.commit().map_err(|e| e.to_string())
}

pub(crate) async fn remove_connection_impl(
    app: tauri::AppHandle,
    db: State<'_, Db>,
    id: String,
) -> Result<(), String> {
    let cleanup_app = app.clone();
    let cleanup_id = id.clone();
    let cleaned_direct = tauri::async_runtime::spawn_blocking(move || {
        crate::gateway::direct_ops::cleanup_direct_on_remove(&cleanup_app, &cleanup_id)
    })
    .await
    .unwrap_or(false);
    let remove_id = id.clone();
    with_database(db.0.clone(), move |conn| {
        connections::remove(conn, &remove_id).map_err(|e| e.to_string())
    })
    .await?;
    crate::gateway::runtime_state::invalidate_global();
    invalidate_network_cache(&id);
    let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ());
    crate::events::catalog_changed(&app);
    if cleaned_direct {
        let _ = app.emit(crate::events::GATEWAY_WIRING_CHANGED, ());
    }
    Ok(())
}

pub(crate) async fn set_connection_paused_impl(
    app: tauri::AppHandle,
    db: State<'_, Db>,
    id: String,
    paused: bool,
) -> Result<(), String> {
    if !paused {
        let lookup_id = id.clone();
        let current = with_database(db.0.clone(), move |conn| {
            connections::creds_of(conn, &lookup_id).map_err(|e| e.to_string())
        })
        .await?
        .ok_or("连接不存在")?;
        validate_restored_connection(&id, &current).await?;
    }
    let update_id = id.clone();
    let has_direct = with_database(db.0.clone(), move |conn| {
        connections::set_paused(conn, &update_id, paused)?;
        Ok(!crate::agents::wiring::store::direct_agents_for_connection(conn, &update_id).is_empty())
    })
    .await?;
    crate::gateway::runtime_state::invalidate_global();
    invalidate_network_cache(&id);
    if app.state::<Cfg>().0.get().island_connection_id.as_deref() == Some(id.as_str()) {
        update_tray_icon(&app);
    }
    let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ());
    if has_direct {
        let _ = app.emit(crate::events::GATEWAY_WIRING_CHANGED, ());
    }
    if !paused {
        crate::events::refresh_requested(&app, Some(id.as_str()));
    }
    Ok(())
}

pub(crate) async fn fetch_credentials_impl(
    app: tauri::AppHandle,
    db: State<'_, Db>,
    id: String,
) -> Result<connections::FetchResult, String> {
    if validation::isolated() {
        return Err("隔离验收不读取本机凭证".into());
    }
    let lookup = id.clone();
    let info = with_database(db.0.clone(), move |conn| {
        connections::creds_of(conn, &lookup).map_err(|e| e.to_string())
    })
    .await?
    .ok_or("连接不存在")?;
    if native_sources::monitor_id(&id).is_some()
        || provider_browser_auth::is_browser(info.secret.as_deref())
    {
        if info.paused {
            return Err("连接已断开，请先恢复查询".into());
        }
        validate_restored_connection(&id, &info).await?;
        let key = id.clone();
        with_database(db.0.clone(), move |conn| {
            if connections::creds_of(conn, &key)
                .map_err(|e| e.to_string())?
                .as_ref()
                != Some(&info)
            {
                return Err("连接在验证期间发生变化，请重新查询".into());
            }
            Ok(())
        })
        .await?;
        crate::gateway::runtime_state::invalidate_global();
        invalidate_network_cache(&id);
        let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ());
        crate::events::refresh_requested(&app, Some(id.as_str()));
        return Ok(connections::FetchResult {
            ok: true,
            masked: None,
            message: "已核实所选账号的查询授权".into(),
            scanned: vec![],
            changed: false,
        });
    }
    let claude_prepared = if info.platform == "claude" && info.kind == "auth" {
        if info.paused {
            return Err("连接已断开，请先重新连接".into());
        }
        Some(
            tauri::async_runtime::spawn_blocking(claude_auth::prepare_current)
                .await
                .map_err(|e| e.to_string())??,
        )
    } else {
        None
    };
    let fetch_id = id.clone();
    let result = with_database(db.0.clone(), move |conn| {
        if let Some(prepared) = claude_prepared {
            let current = connections::creds_of(conn, &fetch_id)
                .map_err(|e| e.to_string())?
                .ok_or("连接不存在")?;
            if current.secret != info.secret || current.paused {
                return Err("连接在准备期间已变化，请重试".into());
            }
            let changed = prepared.sync(conn, &fetch_id)?;
            let token = prepared.require(None)?["claudeAiOauth"]["accessToken"]
                .as_str()
                .ok_or("Claude 授权不完整")?;
            return Ok(connections::FetchResult {
                ok: true,
                masked: Some(connections::mask(token)),
                message: "已核实 Claude 身份并保存完整授权".into(),
                scanned: vec![],
                changed,
            });
        }
        let result = connections::fetch_local(conn, &fetch_id).map_err(|e| e.to_string())?;
        if result.ok {
            if let Some(info) = connections::creds_of(conn, &fetch_id).map_err(|e| e.to_string())? {
                if info.kind == "auth" {
                    auth_snapshot::capture(
                        conn,
                        &fetch_id,
                        &info.platform,
                        info.secret.as_deref().unwrap_or_default(),
                    )?;
                }
            }
        }
        Ok(result)
    })
    .await?;
    if result.ok {
        crate::gateway::runtime_state::invalidate_global();
        invalidate_network_cache(&id);
        let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ());
        crate::events::refresh_requested(&app, Some(id.as_str()));
    }
    Ok(result)
}

pub(crate) async fn replace_api_key_impl(
    app: tauri::AppHandle,
    db: State<'_, Db>,
    id: String,
    secret: String,
    sync_direct: Option<bool>,
) -> Result<Vec<String>, String> {
    let secret = secret.trim().to_string();
    if secret.is_empty() {
        return Err("API Key 不能为空".into());
    }
    let lookup_id = id.clone();
    let Some(current) = with_database(db.0.clone(), move |conn| {
        connections::creds_of(conn, &lookup_id).map_err(|e| e.to_string())
    })
    .await?
    else {
        return Err("连接不存在".into());
    };
    if current.paused {
        return Err("连接已断开，请先重新连接".into());
    }
    if current.kind != "api" {
        return Err("该连接不是 API Key 连接".into());
    }
    connections::check_custom_key_change(&current.platform, None)?;
    let platform = current.platform;
    let base_url = current.base_url;
    let model = current.model;
    let probe_secret = secret.clone();
    tauri::async_runtime::spawn_blocking(move || {
        quota::validate_connection(
            &platform,
            "api",
            &probe_secret,
            base_url.as_deref(),
            model.as_deref(),
        )
    })
    .await
    .map_err(|e| e.to_string())??;
    let replace_id = id.clone();
    with_database(db.0.clone(), move |conn| {
        connections::replace_api_key(conn, &replace_id, &secret)
    })
    .await?;
    crate::gateway::runtime_state::invalidate_global();
    invalidate_network_cache(&id);
    let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ());
    crate::events::refresh_requested(&app, Some(id.as_str()));
    crate::gateway::direct_ops::finish_direct_sync(&app, &id, sync_direct).await
}

pub(crate) async fn connection_set_quota_extras_impl(
    app: tauri::AppHandle,
    db: State<'_, Db>,
    id: String,
    input: QuotaExtrasInput,
) -> Result<QuotaExtrasResult, String> {
    if validation::isolated() {
        return Err("隔离验收环境禁止保存套餐额度凭据".into());
    }
    let pool = db.0.clone();
    let lookup_id = id.clone();
    let creds = with_database(pool.clone(), move |conn| {
        connections::creds_of(conn, &lookup_id).map_err(|e| e.to_string())
    })
    .await?
    .ok_or("连接不存在")?;
    let base_url = creds.base_url.as_deref().unwrap_or_default().to_string();
    let expected_kind = quota::plan_extras::kind_for_base(&base_url);

    let sealed_opt: Option<String> = match input {
        QuotaExtrasInput::Clear => None,
        QuotaExtrasInput::Volcengine {
            access_key_id,
            secret_access_key,
        } => {
            if expected_kind != Some(quota::plan_extras::ExtrasKind::Volcengine) {
                return Err("当前连接不是火山方舟 Coding / Agent Plan 套餐地址".into());
            }
            let ak = access_key_id.trim();
            let sk = secret_access_key.trim();
            if ak.is_empty() || sk.is_empty() {
                return Err("请同时填写 AccessKey ID 与 SecretAccessKey".into());
            }
            let extras = quota::plan_extras::StoredExtras::Volcengine {
                access_key_id: ak.to_string(),
                secret_access_key: sk.to_string(),
            };
            Some(quota::plan_extras::seal(&id, &extras)?)
        }
        QuotaExtrasInput::Tencent {
            secret_id,
            secret_key,
        } => {
            if expected_kind != Some(quota::plan_extras::ExtrasKind::TencentEnterprise) {
                return Err("当前连接不是腾讯云企业版 Token Plan 套餐地址".into());
            }
            let sid = secret_id.trim();
            let skey = secret_key.trim();
            if sid.is_empty() || skey.is_empty() {
                return Err("请同时填写 SecretId 与 SecretKey".into());
            }
            let extras = quota::plan_extras::StoredExtras::Tencent {
                secret_id: sid.to_string(),
                secret_key: skey.to_string(),
            };
            Some(quota::plan_extras::seal(&id, &extras)?)
        }
        QuotaExtrasInput::Stepfun { paste } => {
            if expected_kind != Some(quota::plan_extras::ExtrasKind::StepFun) {
                return Err("当前连接不是 StepFun Step Plan 套餐地址".into());
            }
            let site = if base_url.to_ascii_lowercase().contains("api.stepfun.ai") {
                "ai"
            } else {
                "com"
            };
            let extras = quota::plan_extras::parse_stepfun_paste(site, &paste)?;
            let check = extras.clone();
            tauri::async_runtime::spawn_blocking(move || {
                quota::plan_extras::verify_stepfun_session(&check)
            })
            .await
            .map_err(|_| "验证 StepFun 会话异常".to_string())??;
            Some(quota::plan_extras::seal(&id, &extras)?)
        }
    };

    let hint = quota::plan_extras::hint_for(&id, sealed_opt.as_deref());
    let has_quota_extras = sealed_opt.is_some();
    let save_id = id.clone();
    with_database(pool, move |conn| {
        connections::set_quota_extras(conn, &save_id, sealed_opt.as_deref())
    })
    .await?;
    invalidate_network_cache(&id);
    let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ());
    Ok(QuotaExtrasResult {
        has_quota_extras,
        quota_extras_hint: hint,
    })
}
