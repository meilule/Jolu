//! 后台自动检查更新定时器与更新状态同步运行时。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};

use crate::settings::Settings;
use crate::updater::{self, UpdateCheck, UpdateDownloadState};

/// 检查更新总开关：与 `infra/updater.rs` 及前端 `lib/updateState.ts` 一致。
const UPDATES_ENABLED: bool = match option_env!("JOLU_UPDATES_ENABLED") {
    Some(value) => !matches!(value.as_bytes(), [b'0']),
    None => true,
};
const DEFAULT_UPDATE_INTERVAL_MINUTES: u32 = 30;
const DOWNLOAD_CANCELLED: &str = "更新下载已取消";

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub struct UpdateInfoSnapshot {
    pub current_version: String,
    pub available_version: String,
    pub notes: Option<String>,
    pub pub_date: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub struct UpdateProgressSnapshot {
    pub downloaded: u64,
    pub total: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub struct AppUpdateState {
    pub phase: String,
    pub info: Option<UpdateInfoSnapshot>,
    pub progress: UpdateProgressSnapshot,
    pub prepared_version: Option<String>,
    pub error: Option<String>,
    pub error_kind: Option<String>,
}

impl Default for AppUpdateState {
    fn default() -> Self {
        Self {
            phase: "idle".to_string(),
            info: None,
            progress: UpdateProgressSnapshot::default(),
            prepared_version: None,
            error: None,
            error_kind: None,
        }
    }
}

static UPDATE_STATE: LazyLock<Mutex<AppUpdateState>> =
    LazyLock::new(|| Mutex::new(AppUpdateState::default()));
static LAST_CHECK_AT: LazyLock<Mutex<Option<Instant>>> = LazyLock::new(|| Mutex::new(None));
static CHECK_MUTEX: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(|| tokio::sync::Mutex::new(()));
static DOWNLOAD_MUTEX: LazyLock<tokio::sync::Mutex<()>> =
    LazyLock::new(|| tokio::sync::Mutex::new(()));
static TIMER_WAKE: LazyLock<tokio::sync::Notify> = LazyLock::new(tokio::sync::Notify::new);
static TIMER_STARTED: AtomicBool = AtomicBool::new(false);
static WAKE_CHECK_IMMEDIATE: AtomicBool = AtomicBool::new(false);
static CANCEL_REQUESTED: AtomicBool = AtomicBool::new(false);

fn info_from_check(check: &UpdateCheck) -> UpdateInfoSnapshot {
    UpdateInfoSnapshot {
        current_version: check.current_version.clone(),
        available_version: check.available_version.clone(),
        notes: check.notes.clone(),
        pub_date: check.pub_date.clone(),
    }
}

fn check_from_info(info: &UpdateInfoSnapshot) -> UpdateCheck {
    UpdateCheck {
        available: true,
        current_version: info.current_version.clone(),
        available_version: info.available_version.clone(),
        notes: info.notes.clone(),
        pub_date: info.pub_date.clone(),
    }
}

fn update_and_emit(app: &AppHandle, mutate: impl FnOnce(&mut AppUpdateState)) {
    let snapshot = {
        let Ok(mut state) = UPDATE_STATE.lock() else {
            return;
        };
        mutate(&mut state);
        state.clone()
    };
    let _ = app.emit(crate::events::UPDATE_STATE_CHANGED, snapshot);
}

pub(crate) fn current_state() -> AppUpdateState {
    UPDATE_STATE
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default()
}

fn is_cancel_reason(reason: &str) -> bool {
    reason.contains(DOWNLOAD_CANCELLED)
}

fn needs_download(phase: &str, prepared_version: Option<&str>, available_version: &str) -> bool {
    if available_version.is_empty() {
        return false;
    }
    if matches!(phase, "downloading" | "installing" | "ready") {
        return false;
    }
    !(phase == "downloaded" && prepared_version == Some(available_version))
}

fn auto_check_interval_duration(interval_minutes: u32) -> Duration {
    let minutes = if interval_minutes > 0 {
        interval_minutes
    } else {
        DEFAULT_UPDATE_INTERVAL_MINUTES
    };
    Duration::from_secs(u64::from(minutes) * 60)
}

fn next_timer_wait(
    auto_check_updates: bool,
    interval_minutes: u32,
    last_checked: Option<Instant>,
    now: Instant,
) -> Option<Duration> {
    if !auto_check_updates {
        return None;
    }
    let interval = auto_check_interval_duration(interval_minutes);
    let remaining = match last_checked {
        Some(at) => interval.saturating_sub(now.saturating_duration_since(at)),
        None => Duration::ZERO,
    };
    Some(remaining)
}

fn mark_checked_now() {
    if let Ok(mut guard) = LAST_CHECK_AT.lock() {
        *guard = Some(Instant::now());
    }
}

fn last_checked_at() -> Option<Instant> {
    LAST_CHECK_AT.lock().ok().and_then(|g| *g)
}

/// 由 `app/background.rs` 在应用初始化就绪后拉起：
/// 启动 1 秒后检查一次，之后按 `update_interval_minutes`（默认 30 分钟）后台检查并自动下载；
/// 即使主窗口隐藏或已调用 WebView2 `TrySuspend()` 休眠，仍保持检查与下载能力。
pub(crate) fn spawn_auto_update_loop(app: AppHandle) {
    if !UPDATES_ENABLED || crate::validation::isolated() {
        return;
    }
    if TIMER_STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let mut initial = true;
        loop {
            let cfg = app.state::<crate::Cfg>().0.get();
            if cfg.auto_check_updates {
                let force_wake = WAKE_CHECK_IMMEDIATE.swap(false, Ordering::AcqRel);
                let interval = auto_check_interval_duration(cfg.update_interval_minutes);
                let due = initial
                    || force_wake
                    || last_checked_at().is_none_or(|at| at.elapsed() >= interval);
                initial = false;
                if due {
                    run_background_update_cycle(&app).await;
                }
            } else {
                initial = false;
                WAKE_CHECK_IMMEDIATE.store(false, Ordering::Release);
            }

            let latest = app.state::<crate::Cfg>().0.get();
            match next_timer_wait(
                latest.auto_check_updates,
                latest.update_interval_minutes,
                last_checked_at(),
                Instant::now(),
            ) {
                Some(wait) => {
                    let sleep_for = wait.max(Duration::from_secs(1));
                    tokio::select! {
                        _ = tokio::time::sleep(sleep_for) => {}
                        _ = TIMER_WAKE.notified() => {}
                    }
                }
                None => {
                    TIMER_WAKE.notified().await;
                }
            }
        }
    });
}

async fn run_background_update_cycle(app: &AppHandle) {
    let check = match check_internal(app, false).await {
        Ok(check) => check,
        Err(_) => return,
    };
    if !check.available {
        return;
    }
    let state_now = current_state();
    if needs_download(
        &state_now.phase,
        state_now.prepared_version.as_deref(),
        &check.available_version,
    ) {
        let _ = download_internal(app).await;
    }
}

async fn check_internal(app: &AppHandle, record_check_error: bool) -> Result<UpdateCheck, String> {
    if !UPDATES_ENABLED {
        return Err("检查更新暂时停用".into());
    }
    let _check_guard = CHECK_MUTEX.lock().await;
    let snapshot = current_state();
    if matches!(
        snapshot.phase.as_str(),
        "downloading" | "installing" | "ready"
    ) {
        if let Some(info) = snapshot.info.as_ref() {
            return Ok(check_from_info(info));
        }
    }

    let was_downloaded = snapshot.phase == "downloaded";
    if !was_downloaded {
        update_and_emit(app, |state| {
            if state.phase == "idle" || state.phase == "downloadError" || state.phase == "available"
            {
                state.phase = "checking".to_string();
                state.error = None;
                state.error_kind = None;
            }
        });
    }

    let result = updater::check_app_update_available(app.clone()).await;
    mark_checked_now();

    match result {
        Ok(check) => {
            if !check.available {
                update_and_emit(app, |state| {
                    if state.phase != "downloaded" {
                        state.phase = "idle".to_string();
                        state.info = None;
                    }
                    state.error = None;
                    state.error_kind = None;
                });
            } else {
                let next_info = info_from_check(&check);
                update_and_emit(app, |state| {
                    state.info = Some(next_info);
                    state.error = None;
                    state.error_kind = None;
                    let keep_downloaded = state.phase == "downloaded"
                        && state.prepared_version.as_deref() == Some(check.available_version.as_str());
                    if !keep_downloaded
                        && !matches!(
                            state.phase.as_str(),
                            "downloading" | "installing" | "ready"
                        )
                    {
                        state.phase = "available".to_string();
                    }
                });
            }
            Ok(check)
        }
        Err(reason) => {
            update_and_emit(app, |state| {
                if state.phase == "checking" {
                    state.phase = "idle".to_string();
                }
                if record_check_error {
                    state.error = Some(reason.clone());
                    state.error_kind = Some("check".to_string());
                }
            });
            Err(reason)
        }
    }
}

async fn download_internal(app: &AppHandle) -> Result<UpdateCheck, String> {
    if !UPDATES_ENABLED {
        return Err("检查更新暂时停用".into());
    }
    let _dl_guard = DOWNLOAD_MUTEX.lock().await;
    let snapshot = current_state();
    if snapshot.phase == "downloaded" {
        if let (Some(prepared), Some(info)) = (snapshot.prepared_version.as_ref(), snapshot.info.as_ref()) {
            if *prepared == info.available_version {
                return Ok(check_from_info(info));
            }
        }
    }

    CANCEL_REQUESTED.store(false, Ordering::Release);
    update_and_emit(app, |state| {
        state.phase = "downloading".to_string();
        state.prepared_version = None;
        state.progress = UpdateProgressSnapshot::default();
        state.error = None;
        state.error_kind = None;
    });

    let dl_state = app.state::<UpdateDownloadState>();
    let result = updater::download_app_update(app.clone(), dl_state).await;
    match result {
        Ok(check) => {
            let next_info = info_from_check(&check);
            let version = check.available_version.clone();
            update_and_emit(app, |state| {
                state.info = Some(next_info);
                state.prepared_version = Some(version);
                state.phase = "downloaded".to_string();
                state.error = None;
                state.error_kind = None;
            });
            Ok(check)
        }
        Err(reason) => {
            let cancelled = CANCEL_REQUESTED.swap(false, Ordering::AcqRel) || is_cancel_reason(&reason);
            update_and_emit(app, |state| {
                if cancelled {
                    state.phase = "idle".to_string();
                    state.error = None;
                    state.error_kind = None;
                } else {
                    state.phase = "downloadError".to_string();
                    state.error = Some(reason.clone());
                    state.error_kind = Some("download".to_string());
                }
            });
            Err(reason)
        }
    }
}

pub(crate) fn set_auto_check_updates(app: AppHandle, on: bool) -> Result<Settings, String> {
    let was_on = app.state::<crate::Cfg>().0.get().auto_check_updates;
    let next = updater::set_auto_check_updates(app, on)?;
    if on && !was_on {
        WAKE_CHECK_IMMEDIATE.store(true, Ordering::Release);
    }
    TIMER_WAKE.notify_one();
    Ok(next)
}

pub(crate) fn set_update_interval(app: AppHandle, minutes: u32) -> Result<Settings, String> {
    let next = updater::set_update_interval(app, minutes)?;
    TIMER_WAKE.notify_one();
    Ok(next)
}

pub(crate) async fn check_app_update_available(app: AppHandle) -> Result<UpdateCheck, String> {
    check_internal(&app, true).await
}

pub(crate) async fn download_app_update(app: AppHandle) -> Result<UpdateCheck, String> {
    download_internal(&app).await
}

pub(crate) fn mark_cancel_requested() {
    CANCEL_REQUESTED.store(true, Ordering::Release);
}

pub(crate) async fn install_downloaded_update_and_restart(app: AppHandle) -> Result<(), String> {
    update_and_emit(&app, |state| {
        state.phase = "installing".to_string();
        state.error = None;
        state.error_kind = None;
    });
    match updater::install_downloaded_update_and_restart(app.clone()).await {
        Ok(()) => {
            update_and_emit(&app, |state| {
                state.phase = "ready".to_string();
                state.error = None;
                state.error_kind = None;
            });
            Ok(())
        }
        Err(reason) => {
            update_and_emit(&app, |state| {
                state.phase = "downloaded".to_string();
                state.error = Some(reason.clone());
                state.error_kind = Some("install".to_string());
            });
            Err(reason)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_check_interval_falls_back_to_default_30_minutes_when_zero() {
        assert_eq!(auto_check_interval_duration(0), Duration::from_secs(30 * 60));
        assert_eq!(auto_check_interval_duration(15), Duration::from_secs(15 * 60));
        assert_eq!(auto_check_interval_duration(120), Duration::from_secs(120 * 60));
    }

    #[test]
    fn timer_wait_respects_auto_check_updates_and_elapsed_time() {
        let now = Instant::now();
        assert_eq!(next_timer_wait(false, 30, None, now), None);
        assert_eq!(next_timer_wait(true, 30, None, now), Some(Duration::ZERO));
        let ten_min_ago = now - Duration::from_secs(10 * 60);
        assert_eq!(
            next_timer_wait(true, 30, Some(ten_min_ago), now),
            Some(Duration::from_secs(20 * 60))
        );
        let forty_min_ago = now - Duration::from_secs(40 * 60);
        assert_eq!(
            next_timer_wait(true, 30, Some(forty_min_ago), now),
            Some(Duration::ZERO)
        );
    }

    #[test]
    fn needs_download_skips_active_and_already_prepared_versions() {
        assert!(needs_download("idle", None, "0.2.0"));
        assert!(needs_download("available", None, "0.2.0"));
        assert!(needs_download("downloadError", None, "0.2.0"));
        assert!(!needs_download("downloading", None, "0.2.0"));
        assert!(!needs_download("installing", None, "0.2.0"));
        assert!(!needs_download("ready", None, "0.2.0"));
        assert!(!needs_download("downloaded", Some("0.2.0"), "0.2.0"));
        assert!(needs_download("downloaded", Some("0.2.0"), "0.2.1"));
        assert!(!needs_download("idle", None, ""));
    }

    #[test]
    fn cancel_reason_matches_backend_cancel_message() {
        assert!(is_cancel_reason("更新下载已取消"));
        assert!(!is_cancel_reason("network timeout"));
    }
}
