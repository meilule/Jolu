//! 检查更新与下载安装命令（状态与后台定时循环由 `app::updater` 托管）。

use tauri::{AppHandle, State};

use crate::app::updater as app_updater;
use crate::settings::Settings;
use crate::updater::{self, UpdateCheck, UpdateDownloadState};

pub use crate::app::updater::AppUpdateState;

#[tauri::command]
pub fn app_update_state() -> AppUpdateState {
    app_updater::current_state()
}

#[tauri::command]
pub fn set_auto_check_updates(app: AppHandle, on: bool) -> Result<Settings, String> {
    app_updater::set_auto_check_updates(app, on)
}

#[tauri::command]
pub fn set_update_interval(app: AppHandle, minutes: u32) -> Result<Settings, String> {
    app_updater::set_update_interval(app, minutes)
}

#[tauri::command]
pub async fn check_app_update_available(app: AppHandle) -> Result<UpdateCheck, String> {
    app_updater::check_app_update_available(app).await
}

#[tauri::command]
pub async fn download_app_update(
    app: AppHandle,
    _state: State<'_, UpdateDownloadState>,
) -> Result<UpdateCheck, String> {
    app_updater::download_app_update(app).await
}

#[tauri::command]
pub fn cancel_app_update_download(state: State<'_, UpdateDownloadState>) -> Result<(), String> {
    app_updater::mark_cancel_requested();
    updater::cancel_app_update_download(state)
}

#[tauri::command]
pub async fn install_downloaded_update_and_restart(app: AppHandle) -> Result<(), String> {
    app_updater::install_downloaded_update_and_restart(app).await
}
