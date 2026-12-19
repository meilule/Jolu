//! 自动签到后台调度（启动延迟补签 + 本地时间 00:05 / 10:05 双档巡检）。
//!
//! 规则：
//! - 仅在全局 `auto_checkin_enabled = true` 且非隔离验收环境时执行；
//! - 只对 `auto_checkin = 1` 且未暂停的可手动签到版本（`workbuddy:cn`、`qoder:cn`、
//!   `qoder:global`、`trae:cn`、`minimax:cn`、`minimax:global`、`codearts:cn`、`croli:main`）执行查询与就绪领取；
//! - ZCode 因需要客户端/浏览器人机验证（3007），绝不自动提交代领，仅保留只读查询；
//! - 每个日期档位（`startup`、`00:05`、`10:05`）进程内去重，不重复触发。

use chrono::Timelike;
use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};
use tauri::{Emitter, Manager};

static RAN_SLOTS: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn due_slot(date: &str, hour: u32, minute: u32, ran: &HashSet<String>) -> Option<String> {
    if (hour > 10 || (hour == 10 && minute >= 5)) && !ran.contains(&format!("{date}:10:05")) {
        return Some(format!("{date}:10:05"));
    }
    if (hour > 0 || minute >= 5) && !ran.contains(&format!("{date}:00:05")) {
        return Some(format!("{date}:00:05"));
    }
    None
}

fn claimable_edition(platform: &str, edition: Option<&str>) -> bool {
    matches!(
        (platform, edition.unwrap_or_default()),
        ("workbuddy", "cn")
            | ("qoder", "cn" | "global")
            | ("trae", "cn")
            | ("minimax", "cn" | "global")
            | ("codearts", "cn")
            | ("croli", "main")
    )
}

pub(crate) fn start(app: tauri::AppHandle) {
    if crate::validation::isolated()
        || STARTED.swap(true, std::sync::atomic::Ordering::AcqRel)
    {
        return;
    }
    let startup_app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(8)).await;
        if startup_app.state::<crate::app::state::Cfg>().0.get().auto_checkin_enabled {
            let today = chrono::Local::now().format("%Y-%m-%d").to_string();
            let key = format!("{today}:startup");
            let should_run = RAN_SLOTS.lock().map(|mut s| s.insert(key)).unwrap_or(false);
            if should_run {
                run_patrol(&startup_app).await;
            }
        }
    });

    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(45)).await;
            if !app.state::<crate::app::state::Cfg>().0.get().auto_checkin_enabled {
                continue;
            }
            let now = chrono::Local::now();
            let today = now.format("%Y-%m-%d").to_string();
            let next_slot = RAN_SLOTS.lock().ok().and_then(|mut s| {
                let slot = due_slot(&today, now.hour(), now.minute(), &s)?;
                s.insert(slot.clone());
                Some(slot)
            });
            if next_slot.is_some() {
                run_patrol(&app).await;
            }
        }
    });
}

pub(crate) async fn run_patrol(app: &tauri::AppHandle) {
    let Some(db_read) = app.try_state::<crate::app::state::DbRead>() else {
        return;
    };
    let targets: Vec<String> = crate::app::state::with_reader(db_read.0.clone(), |conn| {
        let rows = crate::connections::list(conn).map_err(|e| e.to_string())?;
        Ok(rows
            .into_iter()
            .filter(|c| {
                c.kind == "auth"
                    && c.status != "paused"
                    && c.auto_checkin
                    && claimable_edition(
                        &c.platform,
                        c.edition.as_deref().or_else(|| super::native_edition(&c.id, &c.platform)).or_else(|| super::default_edition(&c.platform)),
                    )
            })
            .map(|c| c.id)
            .collect())
    })
    .await
    .unwrap_or_default();

    let mut any_changed = false;
    for id in targets {
        let Ok(status_update) = super::execute_internal(app.clone(), id.clone(), false, None, "auto").await else {
            continue;
        };
        if status_update.outcome.state == crate::checkin_types::State::Ready {
            if let Some(account_key) = status_update.account_key {
                if super::execute_internal(app.clone(), id, true, Some(account_key), "auto")
                    .await
                    .is_ok()
                {
                    any_changed = true;
                }
            }
        }
    }
    if any_changed {
        let _ = app.emit(crate::events::DAILY_CHECKIN_CHANGED, "");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_slots_trigger_once_for_0005_and_1005() {
        let mut ran = HashSet::new();
        assert_eq!(due_slot("2026-11-28", 0, 4, &ran), None);
        let first = due_slot("2026-11-28", 0, 5, &ran).unwrap();
        assert_eq!(first, "2026-11-28:00:05");
        ran.insert(first);
        assert_eq!(due_slot("2026-11-28", 9, 59, &ran), None);
        let second = due_slot("2026-11-28", 10, 5, &ran).unwrap();
        assert_eq!(second, "2026-11-28:10:05");
        ran.insert(second);
        assert_eq!(due_slot("2026-11-28", 23, 30, &ran), None);
    }

    #[test]
    fn zcode_and_auto_active_editions_are_excluded_from_background_claim() {
        assert!(claimable_edition("trae", Some("cn")));
        assert!(claimable_edition("qoder", Some("global")));
        assert!(claimable_edition("workbuddy", Some("cn")));
        assert!(claimable_edition("minimax", Some("cn")));
        assert!(claimable_edition("minimax", Some("global")));
        assert!(claimable_edition("codearts", Some("cn")));
        assert!(claimable_edition("croli", Some("main")));
        assert!(!claimable_edition("codearts", Some("global")));
        assert!(!claimable_edition("zcode", Some("main")));
        assert!(!claimable_edition("workbuddy", Some("ai")));
        assert!(!claimable_edition("trae", Some("global")));
    }
}
