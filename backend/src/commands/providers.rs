//! 供应商连接：增删改、凭据、模型清单与本机导入。

use tauri::{Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;

use crate::app::state::{
    data_paths, invalidate_network_cache, with_database, with_reader, Cfg, Db, DbRead,
};
use crate::{
    auth_snapshot, claude_auth, cli_apply, connections, creds, current_connection, island_clones,
    login_detect, native_sources, platforms, provider_browser_auth, provider_key, quota,
    refresh_tray_menu, update_tray_icon, validation,
};

/// 本机导入扫描：Magpie / CC Switch / Claude Code / Codex 的现有上游读成草稿。
/// 键不出后端——草稿里只有掩码，落库由 `providers_import_apply` 重读原文或取后端暂存。
#[tauri::command]
pub(crate) async fn providers_import_scan(db: State<'_, DbRead>) -> Result<serde_json::Value, String> {
    with_reader(db.0.clone(), move |conn| crate::gateway::import_sources::scan(conn)).await
}

/// 选择 Magpie 便携目录或 `.magpie-backup` / `providers.json` 备份文件。
#[tauri::command]
pub(crate) async fn providers_import_pick_magpie(
    app: tauri::AppHandle,
    mode: String,
) -> Result<Option<String>, String> {
    let window = app.get_webview_window("main").ok_or("请从主面板选择路径")?;
    let is_backup = mode == "backup";
    let picked = tauri::async_runtime::spawn_blocking(move || {
        if is_backup {
            app.dialog()
                .file()
                .set_parent(&window)
                .set_title("选择 Magpie 备份或 providers.json 文件")
                .add_filter("Magpie 备份与配置", &["magpie-backup", "json"])
                .blocking_pick_file()
        } else {
            app.dialog()
                .file()
                .set_parent(&window)
                .set_title("选择 Magpie 配置目录或便携版 data 目录")
                .blocking_pick_folder()
        }
    })
    .await
    .map_err(|e| e.to_string())?;
    match picked {
        None => Ok(None),
        Some(path) => path
            .into_path()
            .map(|p| Some(p.display().to_string()))
            .map_err(|e| e.to_string()),
    }
}

/// 扫描用户手动选择的 Magpie 目录或解密 `.magpie-backup` 文件（明文键仅驻留后端暂存区）。
#[tauri::command]
pub(crate) async fn providers_import_scan_magpie(
    db: State<'_, DbRead>,
    path: String,
    passphrase: Option<String>,
) -> Result<serde_json::Value, String> {
    let target = std::path::PathBuf::from(path.trim());
    with_reader(db.0.clone(), move |conn| {
        crate::gateway::import_sources::scan_magpie_custom(conn, &target, passphrase.as_deref())
    })
    .await
}

/// 按引用落库导入的连接：网络刷新 / 鉴权与模型拉取全部在数据库锁之外执行，单条成功即落库保留已轮换令牌。
#[tauri::command]
pub(crate) async fn providers_import_apply(
    app: tauri::AppHandle,
    db: tauri::State<'_, Db>,
    references: Vec<String>,
    serve: Option<bool>,
    auto_serve: Option<bool>,
) -> Result<crate::gateway::import_sources::ApplyResult, String> {
    use crate::gateway::import_sources::{
        commit_api_draft, fetch_api_draft_models, resolve_apply_targets, ApplyFailure, ApplyResult,
        ApplyTarget,
    };

    let pool = db.0.clone();
    let should_serve = serve.or(auto_serve).unwrap_or(true);
    let targets = tokio::task::spawn_blocking(move || resolve_apply_targets(&references))
        .await
        .map_err(|e| format!("读取导入任务失败：{e}"))??;

    let mut created = Vec::new();
    let mut failed = Vec::new();

    for target in targets {
        let ref_id = target.reference().to_string();
        let display = target.display_name();
        let outcome = match target {
            ApplyTarget::Api(draft) => {
                let draft_for_models = draft.clone();
                let models = tokio::task::spawn_blocking(move || fetch_api_draft_models(&draft_for_models))
                    .await
                    .ok()
                    .flatten();
                with_database(pool.clone(), move |conn| {
                    commit_api_draft(conn, &draft, models.as_deref(), should_serve)
                })
                .await
            }
            ApplyTarget::Sub(sub) => {
                let ready = match tokio::task::spawn_blocking(move || {
                    crate::gateway::magpie_handover::handover(&sub)
                })
                .await
                {
                    Ok(Ok(ready)) => Ok(ready),
                    Ok(Err(reason)) => Err(reason),
                    Err(e) => Err(format!("执行订阅接管任务失败：{e}")),
                };
                match ready {
                    Ok(ready) => {
                        with_database(pool.clone(), move |conn| {
                            crate::gateway::magpie_handover::commit(conn, ready, should_serve)
                        })
                        .await
                    }
                    Err(reason) => Err(reason),
                }
            }
        };
        match outcome {
            Ok(label) => created.push(label),
            Err(reason) => failed.push(ApplyFailure {
                reference: ref_id,
                name: display,
                reason,
            }),
        }
    }

    if !created.is_empty() {
        let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ());
        if should_serve {
            crate::events::catalog_changed(&app);
        }
    }
    Ok(ApplyResult { created, failed })
}

#[tauri::command]
pub(crate) async fn list_connections(db: State<'_, DbRead>) -> Result<Vec<connections::ConnectionDto>, String> {
    with_reader(db.0.clone(), move |conn| {
        connections::list(conn).map_err(|e| e.to_string())
    })
    .await
}

/// 刷新某个来源的模型清单并落库（写 `connections.models_json`）。
///
/// 为什么需要单独一条命令：界面读的 `catalog::list` 只读缓存、从不打上游，所以缓存为空时
/// 永远显示 0 模型。两类来源走两条路：
///
/// - **API 连接**（`kind = api`）：直接在原进程按保存的地址与协议打 `<base>/v1/models`，
///   与「获取模型」同一个 `fetch_models`。从本机导入的连接、以及手填地址但当时模型接口
///   不通的连接，就靠这条补上清单。
/// - **订阅连接**（`kind = auth`）：交给各平台适配器（codex / zcode / grok / gemini /
///   qoder / trae / workbuddy）。适配器的模型路径只碰 db 与 HTTP 客户端，网关没在监听时用
///   [`proxy::detached_deps`] 兜住，账号卡随时能拉。
///
/// 只从已存连接取凭证，不接受前端传入的 Key；凭据不出后端。
#[tauri::command]
pub(crate) async fn gateway_refresh_models(app: tauri::AppHandle, connection_id: String) -> Result<Vec<String>, String> {
    // 订阅适配器要按 PoolEntry 读凭证（qoder / trae），API 连接只要地址与密钥
    let (platform, kind, slug, name, base_url, secret, protocol, account_fp, model, status) = {
        let state = app.state::<Db>();
        let conn = state.0.lock().map_err(|_| "数据库不可用".to_string())?;
        conn.query_row(
            "SELECT platform, kind, slug, name, base_url, secret, protocol, account_fp, model, status
             FROM connections WHERE id = ?1",
            [&connection_id],
            |r| Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, Option<String>>(7)?,
                r.get::<_, Option<String>>(8)?,
                r.get::<_, String>(9)?,
            )),
        )
        .map_err(|_| "来源不存在".to_string())?
    };
    let fetched = if kind == "api" {
        let base = base_url.unwrap_or_default();
        let secret = secret.unwrap_or_default();
        if base.trim().is_empty() || secret.trim().is_empty() {
            return Err("这个连接没有可用的地址或密钥，请先编辑连接补全".into());
        }
        let platform_for_fetch = platform.clone();
        tauri::async_runtime::spawn_blocking(move || {
            connections::fetch_models(&platform_for_fetch, protocol.as_deref(), &base, &secret)
        })
        .await
        .map_err(|error| error.to_string())??
    } else {
        // 订阅连接：状态不是可用时先让用户重新登录，拿旧凭证打上游只会得到 401
        if !matches!(status.as_str(), "connected" | "ok" | "valid") {
            return Err("该来源当前不可用：请先重新登录或检查凭证".into());
        }
        // 订阅适配器的模型路径只用 db 与 HTTP 客户端（缓存读写、凭证读取、快照比对都
        // 打在真实连接上，不查池索引），网关没在监听时给一份不接监听的 deps，账号卡的
        // 「拉取清单」就不必先开「允许接入」；转发路径仍只能用运行中的 deps（running_deps）。
        let deps = crate::proxy::running_deps().unwrap_or_else(|| {
            let db = app.state::<Db>().0.clone();
            crate::proxy::detached_deps(db)
        });
        // qoder / trae 的适配器按 PoolEntry 取凭证与站点配置；拼法与 load_pool 一致
        let entry = crate::gateway::route::PoolEntry {
            connection_id: connection_id.clone(),
            slug: slug.unwrap_or_default(),
            name,
            platform: platform.clone(),
            kind: kind.clone(),
            protocol: connections::auth_protocol(&platform, protocol.as_deref()).to_string(),
            base_url: base_url.clone().map(|b| b.trim().trim_end_matches('/').to_string()),
            secret,
            account_fp,
            model,
            status: status.clone(),
            unredacted: false,
        };
        match platform.as_str() {
            "codex" => crate::gateway::adapter::codex::models(&deps, &connection_id).await,
            "zcode" => crate::gateway::adapter::zcode::models(&deps, &connection_id).await,
            "grok" => crate::gateway::adapter::grok::models(&deps, &connection_id).await,
            "gemini" => crate::gateway::adapter::gemini_subscription::models(&deps, &connection_id).await,
            "qoder" => crate::gateway::adapter::qoder::models(&deps, &entry).await,
            "trae" => crate::gateway::adapter::trae_models::models(&deps, &entry).await,
            "workbuddy" => crate::gateway::adapter::workbuddy::models(&deps, &connection_id).await,
            "croli" => crate::gateway::adapter::croli::models(&deps, &connection_id).await,
            "mimo" => crate::gateway::adapter::mimo::models(&deps, &connection_id).await,
            "minimax" => crate::gateway::adapter::minimax::models(&deps, &connection_id).await,
            "codearts" => crate::gateway::adapter::codearts::models(&deps, &connection_id).await,
            "antigravity" => crate::gateway::adapter::antigravity::models(&deps, &connection_id).await,
            _ => Err(format!("该平台没有可实时拉取的模型清单（{platform}）")),
        }?
    };
    if fetched.is_empty() {
        return Err("上游返回了空清单：请确认该账号已开通可用的模型".into());
    }
    // qoder / trae / workbuddy 的适配器在拉取时已经把**富缓存**写进 models_json
    // （凭证指纹守卫 + 带官方 display_name 的条目），这里再用纯 key 数组覆盖一次
    // 会把 display_name 砸掉、指纹校验也会失败——账号卡将退回内置清单。
    // 只有适配器不自管缓存的平台（zcode / grok / gemini 与 API 连接）才在这里落库。
    if !matches!(platform.as_str(), "qoder" | "trae" | "workbuddy") {
        let state = app.state::<Db>();
        let conn = state.0.lock().map_err(|_| "数据库不可用".to_string())?;
        let json = serde_json::to_string(&fetched).map_err(|error| format!("清单序列化失败：{error}"))?;
        conn.execute(
            "UPDATE connections SET models_json = ?2 WHERE id = ?1",
            rusqlite::params![connection_id, json],
        )
        .map_err(|error| format!("保存模型清单失败：{error}"))?;
        crate::gateway::server::update_model_cache(&connection_id, &fetched);
    }
    crate::events::catalog_changed(&app);
    Ok(fetched)
}

/// 「获取模型」（画布 18）：用用户填写的地址与 Key 拉取网关模型列表。
/// Key 只在本命令内使用，不落库、不打印。
#[tauri::command]
pub(crate) async fn fetch_remote_models(platform: String, base_url: String, secret: String, protocol: Option<String>) -> Result<Vec<String>, String> {
    // Gemini / Grok / Croli 走各自官方 OpenAI 兼容的 /models（Bearer 鉴权）；自定义供应商按所选协议鉴权
    if !matches!(platform.as_str(), "claude" | "codex" | "gemini" | "grok" | "croli" | "mimo" | "minimax" | "codearts" | "ollama" | "custom" | "zcode" | "opencode") {
        return Err("不支持的平台".into());
    }
    // 协议只对自定义供应商与多协议 API 平台有效，其他平台忽略传入值
    let protocol = if matches!(platform.as_str(), "custom" | "zcode" | "opencode" | "mimo" | "minimax" | "codearts" | "ollama") { protocol } else { None };
    tauri::async_runtime::spawn_blocking(move || connections::fetch_models(&platform, protocol.as_deref(), &base_url, &secret))
        .await
        .map_err(|e| e.to_string())?
}

/// 「验证模型」（任务 3.4，画板 27）：自定义供应商的模型接口不可用、手填模型 ID 时，由用户确认后发送一次最小请求。
/// 可能产生少量 API 用量；Key 只在本命令内使用，不落库、不打印。
#[tauri::command]
pub(crate) async fn verify_custom_model(base_url: String, secret: String, protocol: String, model: String) -> Result<(), String> {
    if !matches!(protocol.as_str(), "openai" | "anthropic") {
        return Err("协议只能是 OpenAI 兼容或 Anthropic 兼容".into());
    }
    tauri::async_runtime::spawn_blocking(move || connections::verify_model(&protocol, &base_url, &secret, &model))
        .await
        .map_err(|e| e.to_string())?
}

/// 启用连接（画布 18 后续，对齐 cc-switch）：把连接保存的凭证与地址写入
/// 对应 CLI 的配置文件（Claude settings.json / .credentials.json、Codex auth.json
/// / config.toml），写前自动备份；同时在本应用内恢复该连接的额度查询。
/// 返回写入说明文案（供 Toast 展示），不含任何凭证内容。
#[tauri::command]
pub(crate) async fn enable_connection(app: tauri::AppHandle, db: State<'_, Db>, id: String) -> Result<String, String> {
    let info = with_database(db.0.clone(), {
        let id = id.clone();
        move |conn| connections::creds_of(conn, &id).map_err(|e| e.to_string())
    })
    .await?
    .ok_or("连接不存在")?;
    if provider_key::supported(&info.platform) && info.kind == "api" {
        let secret=info.secret.clone().ok_or("该连接没有保存 API Key")?;
        tauri::async_runtime::spawn_blocking(move || provider_key::validate(&info.platform,&secret,info.base_url.as_deref()))
            .await.map_err(|e|e.to_string())??;
        let key=id.clone();
        with_database(db.0.clone(),move |conn|connections::set_paused(conn,&key,false)).await?;
        invalidate_network_cache(&id);
        let _=app.emit(crate::events::CONNECTIONS_CHANGED,());
        return Ok("官方 Key 检测通过；仅保存连接，不修改外部应用登录或授予余额权限".into());
    }
    if matches!(info.platform.as_str(),"zcode"|"opencode") && info.kind=="api" {
        let secret=info.secret.clone().ok_or("该连接没有保存 API Key")?;
        tauri::async_runtime::spawn_blocking(move || quota::validate_connection(&info.platform,"api",&secret,info.base_url.as_deref(),info.model.as_deref())).await.map_err(|e|e.to_string())??;
        let key=id.clone();with_database(db.0.clone(),move|conn|connections::set_paused(conn,&key,false)).await?;
        invalidate_network_cache(&id);let _=app.emit(crate::events::CONNECTIONS_CHANGED,());crate::events::refresh_requested(&app, Some(id.as_str()));
        return Ok("已恢复连接查询，原工具配置保持原样".into());
    }
    if info.kind=="auth" && (platforms::native(&info.platform)||provider_browser_auth::is_browser(info.secret.as_deref())) {
        validate_restored_connection(&id,&info).await?;
        let key=id.clone();
        with_database(db.0.clone(),move |conn|connections::set_paused(conn,&key,false)).await?;
        invalidate_network_cache(&id);
        let _=app.emit(crate::events::CONNECTIONS_CHANGED,());
        crate::events::refresh_requested(&app, Some(id.as_str()));
        return Ok("已验证并恢复账号查询".into());
    }
    let secret = info.secret.clone().ok_or("该连接没有保存凭证，无法写入 CLI 配置")?;
    let claude_prepared = if info.platform == "claude" && info.kind == "auth" {
        let saved = with_database(db.0.clone(), move |conn| auth_snapshot::claude_saved(conn)).await?;
        Some(tauri::async_runtime::spawn_blocking(move || claude_auth::prepare_with_saved(saved)).await.map_err(|e| e.to_string())??)
    } else { None };
    let backup_dir = data_paths(&app).map_err(|e| e.to_string())?.0.join("cli-backups");
    let pool = db.0.clone();
    let snapshot_id = id.clone();
    let note = tauri::async_runtime::spawn_blocking(move || cli_apply::serialized_switch(|| {
        // 保持写数据库锁到 CLI 写入和连接状态更新结束，其他窗口不能删除或替换目标。
        let conn = pool.lock().map_err(|_| "连接数据库锁不可用")?;
        let current = connections::creds_of(&conn, &snapshot_id).map_err(|e| e.to_string())?.ok_or("连接不存在")?;
        if current.secret.as_deref() != Some(secret.as_str()) || current.platform != info.platform || current.kind != info.kind || current.base_url != info.base_url {
            return Err("连接在准备期间已变化，请重试".into());
        }
        auth_snapshot::preserve_current(&conn, &info.platform)?;
        if let Some(prepared) = &claude_prepared { prepared.preserve(&conn)?; }
        // 保全时可能已安全同步同账号的新 token，必须使用最新的完整授权。
        let current = connections::creds_of(&conn, &snapshot_id).map_err(|e| e.to_string())?.ok_or("连接不存在")?;
        let secret = current.secret.as_deref().ok_or("该连接没有保存凭证")?;
        let snapshot = if matches!(current.platform.as_str(), "codex" | "claude") && current.kind == "auth" {
            if current.platform == "codex" { auth_snapshot::capture(&conn, &snapshot_id, &current.platform, secret)?; }
            auth_snapshot::load(&conn, &snapshot_id, secret)?
        } else { None };
        let note = if let Some(prepared) = &claude_prepared {
            cli_apply::apply_claude_verified(secret, &backup_dir, snapshot.as_ref().ok_or("该 Claude 账号缺少完整身份快照，请切回原账号重新同步")?, prepared)?
        } else {
            cli_apply::apply_to_cli(&current.platform, &current.kind, secret, current.base_url.as_deref(), &backup_dir, snapshot.as_ref())?
        };
        connections::set_paused(&conn, &snapshot_id, false)?;
        Ok(note)
    })).await.map_err(|e| e.to_string())??;
    invalidate_network_cache(&id);
    let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ());
    Ok(note.message)
}

/// 统一编辑连接（画布 18）：完整快照式更新。
/// auth 连接只接受名称（凭证由 CLI 管理）；api 连接可改网关地址、Key 与默认参数。
/// secret 为空表示不更换 Key；地址或 Key 变化时先用组合后的凭证做一次网络验证，
/// 验证通过才落库，避免把不可用的配置存进去。
#[tauri::command]
pub(crate) async fn update_connection(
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
) -> Result<(), String> {
    let lookup_id = id.clone();
    let Some(current) = with_database(db.0.clone(), move |conn| {
        connections::creds_of(conn, &lookup_id).map_err(|e| e.to_string())
    })
    .await?
    else {
        return Err("连接不存在".into());
    };
    let trimmed_name = name.trim().to_string();

    if current.kind != "api" {
        // 官方订阅：凭证由 CLI 登录管理，编辑仅限名称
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
        let base_changed = final_base != current.base_url;
        let key_changed = new_secret.as_deref().is_some_and(|s| Some(s) != current.secret.as_deref());
        // 自定义供应商换 Key / 地址须同时提供模型；可达性由前端获取或验证模型保证（任务 3.4）
        if base_changed || key_changed {
            connections::check_custom_key_change(&current.platform, model.as_deref())?;
        }
        if base_changed || key_changed {
            let platform = current.platform.clone();
            let probe_secret = new_secret.clone().or_else(|| current.secret.clone()).ok_or("该连接没有保存凭证，请填写 API Key")?;
            // 改完会指回本机网关自身：写库与联网校验之前就拒绝，免得只改了一半
            if final_base.as_deref().is_some_and(|base| crate::gateway::wiring::is_self_upstream(base, &probe_secret)) {
                return Err(connections::SELF_UPSTREAM_ERROR.into());
            }
            let probe_base = final_base.clone();
            let probe_model = model.clone();
            tauri::async_runtime::spawn_blocking(move || {
                quota::validate_connection(&platform, "api", &probe_secret, probe_base.as_deref(), probe_model.as_deref())
            })
            .await
            .map_err(|e| e.to_string())??;
        }
        let update_id = id.clone();
        let rename_name = trimmed_name.clone();
        with_database(db.0.clone(), move |conn| {
            connections::rename_connection(conn, &update_id, &rename_name)?;
            if let Some(new_secret) = new_secret {
                connections::replace_api_key(conn, &update_id, &new_secret)?;
            }
            connections::update_params(
                conn,
                &update_id,
                final_base.as_deref(),
                model.as_deref().map(str::trim).filter(|m| !m.is_empty()),
                effort.as_deref().map(str::trim).filter(|e| !e.is_empty()),
                context_1m,
            )
        })
        .await?;
        if key_changed {
            crate::events::refresh_requested(&app, Some(id.as_str()));
        }
    }
    // 名称若是任一灵动岛的当前连接，同步快照（与 rename_connection 命令同一套逻辑）
    let mut renamed = false;
    cfg.0.try_update(|s| { renamed = island_clones::rename_connection(s, &id, &trimmed_name); })?;
    if renamed {
        crate::events::settings_changed(&app);
        refresh_tray_menu(&app);
    }
    invalidate_network_cache(&id);
    let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ());
    Ok(())
}

/// 设置本机/局域网 API 连接的免脱敏开关（订阅与公网地址由后端拒绝）。
#[tauri::command]
pub(crate) async fn connection_unredacted_set(
    app: tauri::AppHandle,
    db: State<'_, Db>,
    id: String,
    unredacted: bool,
) -> Result<(), String> {
    let target = id.clone();
    with_database(db.0.clone(), move |conn| {
        connections::set_unredacted(conn, &target, unredacted)
    })
    .await?;
    let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ());
    Ok(())
}

#[derive(serde::Deserialize)]
pub(crate) struct AddConnectionInput {
    #[serde(flatten)]
    pub(crate) inner: connections::NewConnection,
    #[serde(default)]
    pub(crate) serve: Option<bool>,
    #[serde(default)]
    pub(crate) models: Option<Vec<String>>,
}

#[tauri::command]
pub(crate) async fn add_connection(
    app: tauri::AppHandle,
    db: State<'_, Db>,
    input: AddConnectionInput,
    auto_serve: Option<bool>,
    fetched_models: Option<Vec<String>>,
) -> Result<String, String> {
    let serve = input.serve.or(auto_serve) == Some(true);
    let models = input.models.or(fetched_models);
    let input = input.inner;
    if validation::isolated() && input.secret.as_deref().map_or(true, |s| s.trim().is_empty()) {
        return Err("隔离验收必须显式提供测试凭证".into());
    }
    let input = connections::prepare_new(input)?;
    let platform = input.platform.clone();
    let kind = input.kind.clone();
    let secret = input.secret.clone().ok_or("连接尚未准备好凭证")?;
    let base_url = input.base_url.clone();
    let model = input.model.clone();
    let claude_prepared = if platform == "claude" && kind == "auth" {
        let expected = secret.clone();
        Some(tauri::async_runtime::spawn_blocking(move || {
            let prepared = claude_auth::prepare_current()?;
            prepared.require(Some(&expected))?;
            Ok::<_, String>(prepared)
        }).await.map_err(|e| e.to_string())??)
    } else { None };
    tauri::async_runtime::spawn_blocking(move || {
        quota::validate_connection(&platform, &kind, &secret, base_url.as_deref(), model.as_deref())
    }).await.map_err(|e| e.to_string())??;
    let id = with_database(db.0.clone(), move |conn| {
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let id = connections::add_with_options(&tx, input, serve, models.as_deref())?;
        if let Some(prepared) = &claude_prepared { prepared.sync(&tx, &id)?; }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(id)
    })
    .await?;
    invalidate_network_cache(&id);
    let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ());
    if serve {
        crate::events::catalog_changed(&app);
    }
    Ok(id)
}

/// 移除连接：只删凭证与配置，历史统计保留（§6.3）
#[tauri::command]
pub(crate) async fn remove_connection(app: tauri::AppHandle, db: State<'_, Db>, id: String) -> Result<(), String> {
    let remove_id = id.clone();
    with_database(db.0.clone(), move |conn| {
        connections::remove(conn, &remove_id).map_err(|e| e.to_string())
    })
    .await?;
    invalidate_network_cache(&id);
    let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ());
    Ok(())
}

#[tauri::command]
pub(crate) async fn set_connection_paused(app: tauri::AppHandle, db: State<'_, Db>, id: String, paused: bool) -> Result<(), String> {
    if !paused {
        let lookup_id = id.clone();
        let current = with_database(db.0.clone(), move |conn| {
            connections::creds_of(conn, &lookup_id).map_err(|e| e.to_string())
        }).await?.ok_or("连接不存在")?;
        validate_restored_connection(&id,&current).await?;
    }
    let update_id = id.clone();
    with_database(db.0.clone(), move |conn| connections::set_paused(conn, &update_id, paused)).await?;
    invalidate_network_cache(&id);
    if app.state::<Cfg>().0.get().island_connection_id.as_deref() == Some(id.as_str()) {
        update_tray_icon(&app);
    }
    let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ());
    // 重新连接后立刻取数，否则界面要停在「等待连接数据更新」直到下一轮轮询。
    // 断开则不必：此时界面本就该显示已断开，多发一次查询只是白跑。
    if !paused {
        crate::events::refresh_requested(&app, Some(id.as_str()));
    }
    Ok(())
}

/// 「获取」：重读本机凭证刷新已有连接。失败不破坏现有连接（§6.3）
#[tauri::command]
pub(crate) async fn fetch_credentials(app: tauri::AppHandle, db: State<'_, Db>, id: String) -> Result<connections::FetchResult, String> {
    if validation::isolated() { return Err("隔离验收不读取本机凭证".into()); }
    let lookup = id.clone();
    let info = with_database(db.0.clone(), move |conn| connections::creds_of(conn, &lookup).map_err(|e| e.to_string())).await?.ok_or("连接不存在")?;
    // 本机/浏览器来源验证可能涉及外部进程与网络；不得持数据库锁等待。
    if native_sources::monitor_id(&id).is_some() || provider_browser_auth::is_browser(info.secret.as_deref()) {
        if info.paused { return Err("连接已断开，请先恢复查询".into()); }
        validate_restored_connection(&id,&info).await?;
        let key=id.clone();
        with_database(db.0.clone(),move |conn| {
            if connections::creds_of(conn,&key).map_err(|e|e.to_string())?.as_ref()!=Some(&info) { return Err("连接在验证期间发生变化，请重新查询".into()); }
            Ok(())
        }).await?;
        invalidate_network_cache(&id);
        let _=app.emit(crate::events::CONNECTIONS_CHANGED,());
        crate::events::refresh_requested(&app, Some(id.as_str()));
        return Ok(connections::FetchResult {ok:true,masked:None,message:"已核实所选账号的查询授权".into(),scanned:vec![],changed:false});
    }
    let claude_prepared = if info.platform == "claude" && info.kind == "auth" {
        if info.paused { return Err("连接已断开，请先重新连接".into()); }
        Some(tauri::async_runtime::spawn_blocking(claude_auth::prepare_current).await.map_err(|e| e.to_string())??)
    } else { None };
    let fetch_id = id.clone();
    let result = with_database(db.0.clone(), move |conn| {
        if let Some(prepared) = claude_prepared {
            let current = connections::creds_of(conn, &fetch_id).map_err(|e| e.to_string())?.ok_or("连接不存在")?;
            if current.secret != info.secret || current.paused { return Err("连接在准备期间已变化，请重试".into()); }
            let changed = prepared.sync(conn, &fetch_id)?;
            let token = prepared.require(None)?["claudeAiOauth"]["accessToken"].as_str().ok_or("Claude 授权不完整")?;
            return Ok(connections::FetchResult { ok: true, masked: Some(connections::mask(token)), message: "已核实 Claude 身份并保存完整授权".into(), scanned: vec![], changed });
        }
        let result = connections::fetch_local(conn, &fetch_id).map_err(|e| e.to_string())?;
        if result.ok {
            if let Some(info) = connections::creds_of(conn, &fetch_id).map_err(|e| e.to_string())? {
                if info.kind == "auth" { auth_snapshot::capture(conn, &fetch_id, &info.platform, info.secret.as_deref().unwrap_or_default())?; }
            }
        }
        Ok(result)
    })
    .await?;
    if result.ok {
        invalidate_network_cache(&id);
        let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ());
        // 缓存刚被清空，无论凭证是否变化都立即重查。用户按「更新」的意图是
        // 「我要最新数据」：凭证没变时同样该看到刷新，而不是毫无动静——
        // 只在 changed 时通知，会让「本机凭证未变化」这条最常见的路径彻底没反馈。
        // 携带目标连接 ID：只有这条连接被灵动岛/总览选中时才重查，避免更新一行广播刷新另一条。
        crate::events::refresh_requested(&app, Some(id.as_str()));
    }
    Ok(result)
}

#[tauri::command]
pub(crate) async fn replace_api_key(
    app: tauri::AppHandle,
    db: State<'_, Db>,
    id: String,
    secret: String,
) -> Result<(), String> {
    let secret = secret.trim().to_string();
    if secret.is_empty() { return Err("API Key 不能为空".into()); }
    let lookup_id = id.clone();
    let Some(current) = with_database(db.0.clone(), move |conn| {
        connections::creds_of(conn, &lookup_id).map_err(|e| e.to_string())
    }).await? else { return Err("连接不存在".into()); };
    if current.paused { return Err("连接已断开，请先重新连接".into()); }
    if current.kind != "api" { return Err("该连接不是 API Key 连接".into()); }
    // 自定义供应商只能通过「编辑」带上重新获取或验证过的模型更换 Key（update_connection，任务 3.4）
    connections::check_custom_key_change(&current.platform, None)?;
    let platform = current.platform;
    let base_url = current.base_url;
    let model = current.model;
    let probe_secret = secret.clone();
    tauri::async_runtime::spawn_blocking(move || {
        quota::validate_connection(&platform, "api", &probe_secret, base_url.as_deref(), model.as_deref())
    }).await.map_err(|e| e.to_string())??;
    let replace_id = id.clone();
    with_database(db.0.clone(), move |conn| connections::replace_api_key(conn, &replace_id, &secret)).await?;
    invalidate_network_cache(&id);
    let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ());
    // 换了 Key 必然要用新凭证重查，否则界面会一直停在旧 Key 的结果上
    // 更换 API Key 同样只刷新目标连接；全局刷新入口仍发送空 payload。
    crate::events::refresh_requested(&app, Some(id.as_str()));
    Ok(())
}

/// 本机可自动发现的连接候选，供「+ 添加连接」预填
/// 账号管理「当前使用」：本机 CLI 正在用的凭证对应哪条连接（每个平台至多一条）。
/// 只比对，不返回凭证；API Key 优先于订阅，与 CLI 同时配置两者时的生效顺序一致。
#[tauri::command]
pub(crate) async fn current_connections(db: State<'_, Db>) -> Result<Vec<String>, String> {
    if validation::isolated() { return Ok(vec![]); }
    let customs = with_database(db.0.clone(), |conn| {
        Ok(crate::custom_agents::list(conn).unwrap_or_default())
    })
    .await?;
    let local = tauri::async_runtime::spawn_blocking(move || current_connection::read_all_local(&customs))
        .await.map_err(|error| error.to_string())?;
    with_database(db.0.clone(), move |conn| {
        let mut ids: Vec<String> = Vec::new();
        for item in &local {
            if let Some((id, _, _)) = crate::local_active::find_matching_saved_connection(conn, item) {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        Ok(ids)
    }).await
}

/// 「检测本机登录」：只读检测，不入库；保存仍走 read_local_connections。
#[tauri::command]
pub(crate) async fn detect_local_login(platform: String, edition: Option<String>) -> Result<login_detect::LoginDetection, String> {
    if validation::isolated() { return Err("隔离验收环境禁止读取真实凭证".into()); }
    tauri::async_runtime::spawn_blocking(move || login_detect::detect_for_edition(&platform,edition.as_deref())).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) fn discover_connections() -> Vec<creds::Candidate> {
    if validation::isolated() { return vec![]; }
    creds::discover()
}

/// 重命名连接：只改显示名称。若改的正是灵动岛当前连接，
/// 需同步刷新设置里的名称快照（托盘/灵动岛显示用的是快照，不实时查库）。
#[tauri::command]
pub(crate) async fn rename_connection(
    app: tauri::AppHandle,
    db: State<'_, Db>,
    cfg: State<'_, Cfg>,
    id: String,
    name: String,
) -> Result<(), String> {
    let rename_id = id.clone();
    let rename_name = name.clone();
    with_database(db.0.clone(), move |conn| {
        connections::rename_connection(conn, &rename_id, &rename_name)
    }).await?;
    let mut renamed = false;
    cfg.0.try_update(|s| { renamed = island_clones::rename_connection(s, &id, &name); })?;
    if renamed {
        crate::events::settings_changed(&app);
        refresh_tray_menu(&app);
    }
    let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ());
    Ok(())
}

#[tauri::command]
pub(crate) async fn read_local_connections(app: tauri::AppHandle, db: State<'_, Db>, platform: String, kind: String, name: Option<String>, edition: Option<String>, serve: Option<bool>, auto_serve: Option<bool>) -> Result<LocalReadSummary, String> {
    if validation::isolated() { return Err("隔离验收环境禁止读取真实凭证".into()); }
    let should_serve = serve.or(auto_serve) == Some(true);
    if platform == "codearts" {
        if kind != "auth" {
            return Err("华为云码道仅支持订阅授权或本机客户端导入".into());
        }
        let target_edition = edition.clone();
        let imported = tauri::async_runtime::spawn_blocking(move || {
            crate::codearts_local_auth::import_local(target_edition.as_deref())
        })
        .await
        .map_err(|e| e.to_string())??;
        let result = with_database(db.0.clone(), move |conn| {
            let (_id, is_new) = provider_browser_auth::save_codearts_imported(
                conn,
                imported.session,
                &imported.detection,
                &imported.models,
                should_serve,
            )?;
            Ok(LocalReadSummary {
                added: usize::from(is_new),
                existing: usize::from(!is_new),
                warnings: vec![],
            })
        })
        .await?;
        let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ());
        if should_serve {
            crate::events::catalog_changed(&app);
        }
        return Ok(result);
    }
    if platform == "croli" {
        if kind != "auth" {
            return Err("Croli 本机登录导入仅支持订阅方式；API Key 请直接填写 csk_ 密钥保存".into());
        }
        let imported = tauri::async_runtime::spawn_blocking(crate::croli_quota::import_desktop_session)
            .await
            .map_err(|e| e.to_string())??;
        let result = with_database(db.0.clone(), move |conn| {
            let (_id, is_new) = provider_browser_auth::save_croli_imported(
                conn,
                imported.session,
                &imported.detection,
                &imported.models,
                should_serve,
            )?;
            Ok(LocalReadSummary {
                added: usize::from(is_new),
                existing: usize::from(!is_new),
                warnings: vec![],
            })
        })
        .await?;
        let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ());
        if should_serve {
            crate::events::catalog_changed(&app);
        }
        return Ok(result);
    }
    if platforms::native(&platform) {
        if kind != "auth" { return Err("该平台请使用本机来源获取".into()); }
        let accounts=if matches!(platform.as_str(),"qoder"|"workbuddy"|"trae") {
            let (selected,region)=(platform.clone(),edition.clone());
            Some(tauri::async_runtime::spawn_blocking(move || login_detect::native_accounts_for(&selected,region.as_deref())).await.map_err(|_|"本地登录检测异常")??)
        } else {None};
        let result=with_database(db.0.clone(), move |conn| {
            register_native(conn, &platform, name.as_deref(), accounts, should_serve)
        }).await?;
        let _=app.emit(crate::events::CONNECTIONS_CHANGED,());
        if should_serve { crate::events::catalog_changed(&app); }
        return Ok(result);
    }
    let (inputs, claude_prepared) = tauri::async_runtime::spawn_blocking(move || {
        let inputs = creds::local_connections(&platform, &kind)?;
        let prepared = if platform == "claude" && kind == "auth" {
            let prepared = claude_auth::prepare_current()?;
            for input in &inputs { prepared.require(input.secret.as_deref())?; }
            Some(prepared)
        } else { None };
        Ok::<_, String>((inputs, prepared))
    }).await.map_err(|e| e.to_string())??;
    let result = with_database(db.0.clone(), move |conn| {
        // 订阅自动识别账号；API Key 可用自定义服务名，校验失败则不写库。
        let inputs = connections::with_custom_name(inputs, name)?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let mut summary = LocalReadSummary { added: 0, existing: 0, warnings: vec![] };
        for input in inputs {
            let (id, added) = connections::register_local(&tx, input)?;
            if let Some(prepared) = &claude_prepared { prepared.sync(&tx, &id)?; }
            if should_serve { let _ = connections::set_serve(&tx, &id, true); }
            if added { summary.added += 1; } else { summary.existing += 1; }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(summary)
    }).await?;
    let _ = app.emit(crate::events::CONNECTIONS_CHANGED, ());
    if should_serve { crate::events::catalog_changed(&app); }
    Ok(result)
}

/// 恢复连接前先验证它保存的凭证还能用（浏览器授权、本机原生登录、API Key 三种各走各的校验）。
pub(crate) async fn validate_restored_connection(id:&str,current:&connections::Creds) -> Result<(),String> {
    let (id,current)=(id.to_string(),current.clone());
    tauri::async_runtime::spawn_blocking(move || {
        if current.kind=="auth" && provider_browser_auth::is_browser(current.secret.as_deref()) {
            return provider_browser_auth::validate(&id,&current.platform,current.secret.as_deref().unwrap_or_default());
        }
        if platforms::native(&current.platform) && current.kind=="auth" {
            return native_sources::check(&id,&current.platform).map(|_|());
        }
        let secret=current.secret.ok_or("该连接没有保存凭证，请重新授权或读取本地登录")?;
        quota::validate_connection(&current.platform,&current.kind,&secret,current.base_url.as_deref(),current.model.as_deref())
    }).await.map_err(|_|"连接验证异常")?
}

#[derive(serde::Serialize)]
pub(crate) struct LocalReadSummary { pub(crate) added: usize, pub(crate) existing: usize, pub(crate) warnings: Vec<String> }

/// 本机登录导入：只让本次新增的连接入池。同平台已有账号的「移出模型池」与暂停是用户的选择，
/// 导入另一个账号不能顺带把它们拉回池里，所以先记下导入前已有的 id，只对差集开服务。
fn register_native(conn: &rusqlite::Connection, platform: &str, name: Option<&str>, accounts: Option<Vec<login_detect::NativeAccount>>, should_serve: bool) -> Result<LocalReadSummary, String> {
    let auth_ids = || -> std::collections::HashSet<String> {
        conn.prepare("SELECT id FROM connections WHERE platform = ?1 AND kind = 'auth'")
            .and_then(|mut stmt| stmt.query_map([platform], |r| r.get(0)).map(|rows| rows.flatten().collect()))
            .unwrap_or_default()
    };
    let before = if should_serve { auth_ids() } else { Default::default() };
    let result = match accounts {
        Some(accounts) => native_sources::register_accounts(conn, platform, name, accounts),
        None => native_sources::register(conn, platform, name),
    };
    let out = result.map(|(added, existing, warnings)| LocalReadSummary { added, existing, warnings })?;
    if should_serve {
        for id in auth_ids().difference(&before) { let _ = connections::set_serve(conn, id, true); }
    }
    Ok(out)
}

#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum QuotaExtrasInput {
    Clear,
    Volcengine { access_key_id: String, secret_access_key: String },
    Tencent { secret_id: String, secret_key: String },
    Stepfun { paste: String },
}

#[derive(serde::Serialize)]
pub(crate) struct QuotaExtrasResult {
    pub(crate) has_quota_extras: bool,
    pub(crate) quota_extras_hint: Option<String>,
}

/// 返回 StepFun Step Plan 官网页面一键复制会话的书签脚本。
#[tauri::command]
pub(crate) fn stepfun_plan_bookmarklet() -> String {
    quota::plan_extras::stepfun_bookmarklet()
}

/// 保存或清除连接的套餐额度辅助凭据（火山 AK/SK、腾讯云 SecretId/Key、StepFun 网页会话）。
/// 明文仅在后端校验并用 DPAPI 加密落库，绝不返回前端或写入日志。
#[tauri::command]
pub(crate) async fn connection_set_quota_extras(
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
        QuotaExtrasInput::Volcengine { access_key_id, secret_access_key } => {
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
        QuotaExtrasInput::Tencent { secret_id, secret_key } => {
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
            let site = if base_url.to_ascii_lowercase().contains("api.stepfun.ai") { "ai" } else { "com" };
            let extras = quota::plan_extras::parse_stepfun_paste(site, &paste)?;
            let check = extras.clone();
            tauri::async_runtime::spawn_blocking(move || quota::plan_extras::verify_stepfun_session(&check))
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
    Ok(QuotaExtrasResult { has_quota_extras, quota_extras_hint: hint })
}

#[cfg(test)]
mod native_import_tests {
    use super::*;

    fn serving(conn: &rusqlite::Connection, id: &str) -> bool {
        conn.query_row("SELECT serve_enabled FROM connections WHERE id = ?1", [id], |r| r.get::<_, i64>(0)).unwrap() != 0
    }

    /// A1：本机登录导入只让本次新增的账号入池；同平台已有账号被用户移出模型池或暂停，导入别的账号不能把它们拉回来。
    #[test]
    fn native_import_serves_only_newly_added_accounts() {
        let conn = crate::db::open(std::path::Path::new(":memory:")).unwrap();
        let account = |source_id, name| login_detect::NativeAccount { source_id, name, account: None };
        register_native(&conn, "qoder", None, Some(vec![account("native:qoder:global", "Qoder")]), false).unwrap();
        let old = "monitor:native:qoder:global";
        connections::set_paused(&conn, old, true).unwrap();
        assert!(!serving(&conn, old));

        let summary = register_native(&conn, "qoder", None, Some(vec![account("native:qoder:cn", "Qoder 国内版")]), true).unwrap();
        assert_eq!((summary.added, summary.existing), (1, 0));
        assert!(serving(&conn, "monitor:native:qoder:cn"), "新增账号应入池");
        assert!(!serving(&conn, old), "已暂停、未在池中的旧账号不能被导入别的账号顺带入池");
        assert!(connections::creds_of(&conn, old).unwrap().unwrap().paused);

        // 重新导入已有账号：用户移出模型池的选择保持不变
        connections::set_serve(&conn, "monitor:native:qoder:cn", false).unwrap();
        let summary = register_native(&conn, "qoder", None, Some(vec![account("native:qoder:cn", "Qoder 国内版")]), true).unwrap();
        assert_eq!((summary.added, summary.existing), (0, 1));
        assert!(!serving(&conn, "monitor:native:qoder:cn"));
    }
}

#[cfg(test)]
#[path = "provider_contract_tests.rs"]
mod contract_tests;
