//! Skills 管理（模块 F）命令薄壳。

use tauri::{Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

use crate::app::state::{DbRead, MAIN};
use crate::skills::{
    blocking, cleanup_checkout, config_guard, context, context_mut, copy_with, data_dir,
    detail_with, file_with, git_temp_root, homes, ignore_project_with, import_git_with,
    import_scan_with, import_with, locate, locate_for, overview_with, remove_with,
    save_config, save_dir_settings_with, save_with, set_enabled_impl, set_global_dir_with,
    set_projects_with, skill_name, with_config, Config, CopyResult, Detail, DirSettings, FileContent, GitImportScan, ImportChoice,
    ImportResult, ImportScan, Overview, SaveInput, SaveResult, ScanError, Scope,
};

struct CachedSkillsOverview {
    config_stamp: Option<(u128, u64)>,
    cached_at: std::time::Instant,
    overview: Overview,
}

static SKILLS_OVERVIEW_CACHE: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, CachedSkillsOverview>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

fn invalidate_skills_overview_cache() {
    if let Ok(mut guard) = SKILLS_OVERVIEW_CACHE.lock() {
        guard.clear();
    }
}

fn skills_config_stamp(dir: &std::path::Path) -> Option<(u128, u64)> {
    let meta = std::fs::metadata(dir.join("skills.json")).ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some((mtime, meta.len()))
}

#[tauri::command]
pub async fn skills_overview(
    app: tauri::AppHandle,
    db: State<'_, DbRead>,
    platform: String,
    force: bool,
) -> Result<Overview, String> {
    if force {
        invalidate_skills_overview_cache();
    } else if let Ok(dir) = data_dir(&app) {
        let stamp = skills_config_stamp(&dir);
        if let Ok(guard) = SKILLS_OVERVIEW_CACHE.lock() {
            if let Some(entry) = guard.get(&platform) {
                if entry.config_stamp == stamp && entry.cached_at.elapsed() < std::time::Duration::from_secs(8) {
                    return Ok(entry.overview.clone());
                }
            }
        }
    }
    let (dir, cfg) = context(&app, &db, force).await?;
    let key = platform.clone();
    let overview = blocking(move || {
        let mut overview = overview_with(&homes()?, &cfg, &platform)?;
        if let Err(reason) = config_guard(&dir) {
            overview.errors.insert(
                0,
                ScanError {
                    path: dir.join("skills.json").display().to_string(),
                    reason,
                },
            );
        }
        Ok((skills_config_stamp(&dir), overview))
    })
    .await?;
    let (config_stamp, overview) = overview;
    if let Ok(mut guard) = SKILLS_OVERVIEW_CACHE.lock() {
        guard.insert(
            key,
            CachedSkillsOverview {
                config_stamp,
                cached_at: std::time::Instant::now(),
                overview: overview.clone(),
            },
        );
    }
    Ok(overview)
}

#[tauri::command]
pub async fn skill_detail(
    app: tauri::AppHandle,
    db: State<'_, DbRead>,
    platform: String,
    path: String,
) -> Result<Detail, String> {
    let (_, cfg) = context(&app, &db, false).await?;
    blocking(move || detail_with(&homes()?, &cfg, &platform, &path)).await
}

#[tauri::command]
pub async fn skill_file(
    app: tauri::AppHandle,
    db: State<'_, DbRead>,
    platform: String,
    path: String,
    rel: String,
) -> Result<FileContent, String> {
    let (_, cfg) = context(&app, &db, false).await?;
    blocking(move || file_with(&homes()?, &cfg, &platform, &path, &rel)).await
}

#[tauri::command]
pub async fn skill_set_enabled(
    app: tauri::AppHandle,
    db: State<'_, DbRead>,
    platform: String,
    path: String,
    enabled: bool,
) -> Result<String, String> {
    let (dir, stale) = context_mut(&app, &db).await?;
    blocking(move || {
        with_config(&dir, stale, |cfg| {
            invalidate_skills_overview_cache();
            let h = homes()?;
            let (root, skill_dir) = locate_for(&h, cfg, &platform, &path)?;
            let name = skill_name(&skill_dir);
            set_enabled_impl(&h, cfg, &root, &skill_dir, &name, enabled, &dir)
        })
    })
    .await
}

#[tauri::command]
pub async fn skill_save(
    app: tauri::AppHandle,
    db: State<'_, DbRead>,
    input: SaveInput,
) -> Result<SaveResult, String> {
    let (dir, stale) = context_mut(&app, &db).await?;
    blocking(move || {
        invalidate_skills_overview_cache();
        with_config(&dir, stale, |cfg| save_with(&homes()?, cfg, input, &dir))
    })
    .await
}

#[tauri::command]
pub async fn skill_copy(
    app: tauri::AppHandle,
    db: State<'_, DbRead>,
    path: String,
    platform: String,
    scope: Scope,
    project: Option<String>,
    dry_run: bool,
) -> Result<CopyResult, String> {
    let (_, cfg) = if dry_run {
        context(&app, &db, false).await?
    } else {
        context_mut(&app, &db).await?
    };
    blocking(move || {
        copy_with(
            &homes()?,
            &cfg,
            &path,
            &platform,
            scope,
            project.as_deref(),
            dry_run,
        )
    })
    .await
}

#[tauri::command]
pub async fn skill_remove(
    app: tauri::AppHandle,
    db: State<'_, DbRead>,
    platform: String,
    path: String,
) -> Result<String, String> {
    let (dir, stale) = context_mut(&app, &db).await?;
    blocking(move || with_config(&dir, stale, |cfg| remove_with(&homes()?, cfg, &platform, &path, &dir))).await
}

#[tauri::command]
pub async fn skills_import_scan(
    app: tauri::AppHandle,
    db: State<'_, DbRead>,
    source: String,
    platform: String,
    scope: Scope,
    project: Option<String>,
) -> Result<ImportScan, String> {
    let (_, cfg) = context(&app, &db, false).await?;
    blocking(move || {
        import_scan_with(&homes()?, &cfg, &source, &platform, scope, project.as_deref())
    })
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn skills_import(
    app: tauri::AppHandle,
    db: State<'_, DbRead>,
    source: String,
    platform: String,
    scope: Scope,
    project: Option<String>,
    choices: Vec<ImportChoice>,
    enable: bool,
) -> Result<ImportResult, String> {
    let (dir, stale) = context_mut(&app, &db).await?;
    blocking(move || {
        with_config(&dir, stale, |cfg| {
            invalidate_skills_overview_cache();
            let result = import_with(
                &homes()?,
                cfg,
                &source,
                &platform,
                scope,
                project.as_deref(),
                choices,
                enable,
                &dir,
            )?;
            save_config(&dir, cfg)?;
            Ok(result)
        })
    })
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn skills_import_git(
    app: tauri::AppHandle,
    db: State<'_, DbRead>,
    url: String,
    branch: Option<String>,
    platform: String,
    scope: Scope,
    project: Option<String>,
) -> Result<GitImportScan, String> {
    let (_, cfg) = context(&app, &db, false).await?;
    blocking(move || {
        import_git_with(
            &homes()?,
            &cfg,
            &git_temp_root(),
            "git",
            &url,
            branch.as_deref(),
            &platform,
            scope,
            project.as_deref(),
        )
    })
    .await
}

#[tauri::command]
pub async fn skills_import_git_cleanup(checkout_dir: String) -> Result<(), String> {
    blocking(move || cleanup_checkout(&git_temp_root(), &checkout_dir)).await
}

#[tauri::command]
pub async fn skills_set_projects(
    app: tauri::AppHandle,
    projects: Vec<String>,
) -> Result<Vec<String>, String> {
    let dir = data_dir(&app)?;
    blocking(move || {
        with_config(&dir, Config::default(), |cfg| {
            invalidate_skills_overview_cache();
            let list = set_projects_with(cfg, projects)?;
            save_config(&dir, cfg)?;
            Ok(list)
        })
    })
    .await
}

#[tauri::command]
pub async fn skills_ignore_project(
    app: tauri::AppHandle,
    path: String,
    ignored: bool,
) -> Result<(), String> {
    let dir = data_dir(&app)?;
    blocking(move || {
        with_config(&dir, Config::default(), |cfg| {
            invalidate_skills_overview_cache();
            ignore_project_with(cfg, &path, ignored);
            save_config(&dir, cfg)
        })
    })
    .await
}

#[tauri::command]
pub async fn skills_set_global_dir(
    app: tauri::AppHandle,
    db: State<'_, DbRead>,
    platform: String,
    path: Option<String>,
) -> Result<Overview, String> {
    let (dir, stale) = context_mut(&app, &db).await?;
    blocking(move || {
        with_config(&dir, stale, |cfg| {
            invalidate_skills_overview_cache();
            let h = homes()?;
            set_global_dir_with(&h, cfg, &platform, path.as_deref())?;
            save_config(&dir, cfg)?;
            overview_with(&h, cfg, &platform)
        })
    })
    .await
}

#[tauri::command]
pub async fn skills_save_dir_settings(
    app: tauri::AppHandle,
    db: State<'_, DbRead>,
    input: DirSettings,
) -> Result<(), String> {
    let (dir, stale) = context_mut(&app, &db).await?;
    blocking(move || {
        with_config(&dir, stale, |cfg| {
            invalidate_skills_overview_cache();
            save_dir_settings_with(&homes()?, cfg, input)?;
            save_config(&dir, cfg)
        })
    })
    .await
}

#[tauri::command]
pub async fn skills_pick_folder(
    app: tauri::AppHandle,
    title: String,
) -> Result<Option<String>, String> {
    let window = app.get_webview_window(MAIN).ok_or("请从主面板选择目录")?;
    let dialog = app.dialog().file().set_parent(&window).set_title(title);
    let picked = tauri::async_runtime::spawn_blocking(move || dialog.blocking_pick_folder())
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

#[tauri::command]
pub async fn skill_open_dir(
    app: tauri::AppHandle,
    db: State<'_, DbRead>,
    path: String,
) -> Result<(), String> {
    let (_, cfg) = context(&app, &db, false).await?;
    let target = blocking(move || locate(&homes()?, &cfg, &path).map(|(_, d)| d)).await?;
    app.opener()
        .open_path(target.display().to_string(), None::<&str>)
        .map_err(|e| e.to_string())
}
