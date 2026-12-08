//! 独立 Bot 圆球窗口生命周期、120 秒热缓存、物理坐标同步与全屏防打扰检测（I-24 / I-25 / I-26）。
//!
//! 设计要点：
//! - 独立窗口标签固定为 `"bot-orb"`（不以 `"island-"` 开头，与分身系统 `clones.rs` 彻底解耦）；
//! - 固定 300×300 透明无边框置顶舞台（收起态中心 68×68 圆形穿透，轮盘态 286×286 圆形穿透），零改窗闪烁；
//! - 首次拔出才懒创建，平时零内存；回巢后先 `hide()` 缓存 120 秒，超时闲置自动 `destroy()` 释放 WebView2 内存。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{Emitter, LogicalPosition, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use crate::app::state::Cfg;

use super::{dock, island_window, pointer};

pub(crate) const BOT_ORB_LABEL: &str = "bot-orb";
/// 固定透明舞台逻辑尺寸（同时容纳 68px 圆球与 286px 360° 环形轮盘，无需改窗尺寸）
pub(crate) const ORB_STAGE_SIZE: f64 = 300.0;
/// 回巢后热缓存时长：120 秒内二次拔出 < 15ms，超时销毁释放 WebView2 内存
const HOT_CACHE_SECS: u64 = 120;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub(crate) struct BotOrbState {
    pub active: bool,
    pub owner_island: Option<String>,
    /// 独立圆球正被拖回所属主胶囊附近：通知主胶囊提前预扩展留出左侧 Bot 回归槽位
    #[serde(default)]
    pub approaching: bool,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct LogicalPoint {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct LogicalRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct BotOrbStageInfo {
    pub work_area: LogicalRect,
    pub window_pos: LogicalPoint,
    pub stage_size: f64,
    pub owner_center: Option<LogicalPoint>,
    pub fullscreen_busy: bool,
}

static STATE: LazyLock<Mutex<BotOrbState>> = LazyLock::new(|| Mutex::new(BotOrbState::default()));
static HIDE_GEN: AtomicU64 = AtomicU64::new(0);

pub(crate) fn is_bot_orb_label(label: &str) -> bool {
    label == BOT_ORB_LABEL
}

pub(crate) fn current_state() -> BotOrbState {
    STATE.lock().map(|s| s.clone()).unwrap_or_default()
}

pub(crate) fn is_active() -> bool {
    STATE.lock().map(|s| s.active).unwrap_or(false)
}

pub(crate) fn visible_window(app: &tauri::AppHandle) -> Option<WebviewWindow> {
    if !is_active() {
        return None;
    }
    let win = app.get_webview_window(BOT_ORB_LABEL)?;
    win.is_visible().unwrap_or(false).then_some(win)
}

fn emit_state(app: &tauri::AppHandle, state: &BotOrbState) {
    let _ = app.emit(crate::events::BOT_ORB_STATE, state);
}

/// 将圆球中心目标点转换为舞台窗口左上角（并夹在当前工作区内，保证圆球不跑出屏幕）。
pub(crate) fn stage_origin_for_center(
    center_x: f64,
    center_y: f64,
    work_x: f64,
    work_y: f64,
    work_w: f64,
    work_h: f64,
    stage: f64,
) -> (f64, f64) {
    let half = stage / 2.0;
    let margin = 34.0; // 圆球半径 34px，保证中心距工作区边缘至少留出半个圆球
    let min_cx = work_x + margin;
    let max_cx = (work_x + work_w - margin).max(min_cx);
    let min_cy = work_y + margin;
    let max_cy = (work_y + work_h - margin).max(min_cy);
    let cx = center_x.clamp(min_cx, max_cx);
    let cy = center_y.clamp(min_cy, max_cy);
    (cx - half, cy - half)
}

fn ensure_orb_window(app: &tauri::AppHandle) -> Result<WebviewWindow, String> {
    if let Some(win) = app.get_webview_window(BOT_ORB_LABEL) {
        return Ok(win);
    }
    let settings = app.state::<Cfg>().0.get();
    let win = WebviewWindowBuilder::new(
        app,
        BOT_ORB_LABEL,
        WebviewUrl::App("bot-orb.html".into()),
    )
    .title("Jolu Bot")
    .inner_size(ORB_STAGE_SIZE, ORB_STAGE_SIZE)
    .resizable(false)
    .decorations(false)
    .transparent(true)
    .shadow(false)
    .always_on_top(settings.always_on_top)
    .skip_taskbar(true)
    .visible(false)
    .center()
    .build()
    .map_err(|e| e.to_string())?;
    // 刚建好默认穿透，等前端上报中心圆形 HitRect 后精准命中
    let _ = win.set_ignore_cursor_events(true);
    Ok(win)
}

/// 计算主胶囊/所属岛左侧 Bot 槽位的桌面逻辑坐标中心（供磁吸回巢判定用）。
fn owner_bot_center_logical(app: &tauri::AppHandle, owner_island: Option<&str>) -> Option<LogicalPoint> {
    let owner = island_window(app, owner_island)?;
    if !owner.is_visible().unwrap_or(false) {
        return None;
    }
    let origin = owner.outer_position().ok()?;
    let scale = owner.scale_factor().ok().filter(|&s| s > 0.0)?;
    let ox = f64::from(origin.x) / scale;
    let oy = f64::from(origin.y) / scale;
    if let Some((rx, ry, _rw, rh)) = pointer::primary_contour(owner.label()) {
        // 胶囊左侧 Bot 中心距胶囊左缘约 24px、垂直居中
        return Some(LogicalPoint {
            x: ox + rx + 24.0,
            y: oy + ry + rh / 2.0,
        });
    }
    let size = owner.outer_size().ok()?;
    Some(LogicalPoint {
        x: ox + f64::from(size.width) / (2.0 * scale),
        y: oy + f64::from(size.height) / (2.0 * scale),
    })
}

/// 拔出 / 放出独立 Bot 圆球，并将圆球中心对齐到指定桌面逻辑坐标（未传则对齐当前指针或所属岛下方）。
pub(crate) fn detach(
    app: &tauri::AppHandle,
    owner_island: Option<String>,
    center_x_logical: Option<f64>,
    center_y_logical: Option<f64>,
) -> Result<BotOrbState, String> {
    // 取消任何等待销毁的 120s 倒计时
    HIDE_GEN.fetch_add(1, Ordering::AcqRel);

    let win = ensure_orb_window(app)?;
    let settings = app.state::<Cfg>().0.get();
    let _ = win.set_always_on_top(settings.always_on_top);

    let ref_win = island_window(app, owner_island.as_deref()).unwrap_or_else(|| win.clone());
    let (wx, wy, ww, wh, scale, _) = dock::work_area(&ref_win).unwrap_or((0.0, 0.0, 1920.0, 1040.0, 1.0, None));

    let (target_cx, target_cy) = match (center_x_logical, center_y_logical) {
        (Some(x), Some(y)) if x.is_finite() && y.is_finite() => (x, y),
        _ => {
            if let Some(owner_pt) = owner_bot_center_logical(app, owner_island.as_deref()) {
                (owner_pt.x, owner_pt.y + 88.0)
            } else {
                (wx + ww / 2.0, wy + 180.0)
            }
        }
    };

    let (lx, ly) = stage_origin_for_center(target_cx, target_cy, wx, wy, ww, wh, ORB_STAGE_SIZE);
    let px = (lx * scale).round() as i32;
    let py = (ly * scale).round() as i32;
    let _ = win.set_position(PhysicalPosition::new(px, py));
    // 窗口首次加载 WebView2 期间先预注册中心 76×76 圆形命中区，避免首帧被穿透卡住无法点击
    let idle_d = 76.0;
    let idle_off = (ORB_STAGE_SIZE - idle_d) / 2.0;
    let idle_r = idle_d / 2.0;
    pointer::set_hit_region(
        BOT_ORB_LABEL,
        vec![pointer::HitRect {
            x: idle_off,
            y: idle_off,
            width: idle_d,
            height: idle_d,
            radii: [idle_r, idle_r, idle_r, idle_r],
        }],
        false,
    );
    win.show().map_err(|e| e.to_string())?;
    pointer::sync_window_geometry(&win, true);

    let next = BotOrbState {
        active: true,
        owner_island,
        approaching: false,
    };
    if let Ok(mut guard) = STATE.lock() {
        *guard = next.clone();
    }
    emit_state(app, &next);
    Ok(next)
}

/// 召回独立 Bot 圆球：立即隐藏并清理命中区，120 秒内热缓存，超时闲置自动销毁。
pub(crate) fn recall(app: &tauri::AppHandle) -> Result<BotOrbState, String> {
    let owner_island = current_state().owner_island;
    let next = BotOrbState {
        active: false,
        owner_island,
        approaching: false,
    };
    if let Ok(mut guard) = STATE.lock() {
        *guard = next.clone();
    }
    pointer::clear_hit_region(BOT_ORB_LABEL);
    pointer::set_window_visible(BOT_ORB_LABEL, false);
    if let Some(win) = app.get_webview_window(BOT_ORB_LABEL) {
        let _ = win.set_ignore_cursor_events(true);
        let _ = win.hide();
    }
    emit_state(app, &next);

    let gen = HIDE_GEN.fetch_add(1, Ordering::AcqRel) + 1;
    let handle = app.clone();
    let _ = std::thread::Builder::new()
        .name("bot-orb-gc".into())
        .spawn(move || {
            std::thread::sleep(Duration::from_secs(HOT_CACHE_SECS));
            if HIDE_GEN.load(Ordering::Acquire) != gen || is_active() {
                return;
            }
            let app_inner = handle.clone();
            let _ = handle.run_on_main_thread(move || {
                if !is_active() {
                    pointer::clear_window_geometry(BOT_ORB_LABEL);
                    if let Some(win) = app_inner.get_webview_window(BOT_ORB_LABEL) {
                        let _ = win.destroy();
                    }
                }
            });
        });

    Ok(next)
}

/// 同步圆球靠近所属主胶囊的预扩展状态（仅状态翻转时广播，避免拖拽期 IPC 刷屏）。
pub(crate) fn set_approaching(app: &tauri::AppHandle, approaching: bool) -> BotOrbState {
    let mut changed = false;
    let snapshot = if let Ok(mut guard) = STATE.lock() {
        let target = guard.active && approaching;
        if guard.approaching != target {
            guard.approaching = target;
            changed = true;
        }
        guard.clone()
    } else {
        BotOrbState::default()
    };
    if changed {
        emit_state(app, &snapshot);
    }
    snapshot
}

/// 同步圆球窗口置顶状态（配合主设置页「灵动岛置顶」开关）。
pub(crate) fn sync_topmost(app: &tauri::AppHandle, on: bool) {
    if let Some(win) = app.get_webview_window(BOT_ORB_LABEL) {
        let _ = win.set_always_on_top(on);
    }
}

/// 隐藏灵动岛时同步隐藏圆球；重新显示时不强行弹出（保留用户手动拔出意图）。
pub(crate) fn on_islands_hidden(app: &tauri::AppHandle) {
    if is_active() {
        let _ = recall(app);
    }
}

/// 非阻塞移动独立圆球窗口到指定逻辑坐标（供 60fps 抛投弹跳、任务栏栖息与侧边探头动画使用）。
pub(crate) fn move_stage(window: &WebviewWindow, x: f64, y: f64) -> Result<(), String> {
    if !is_bot_orb_label(window.label()) {
        return Err("只有独立 Bot 圆球窗口能执行此操作".into());
    }
    if !x.is_finite() || !y.is_finite() {
        return Err("圆球坐标无效".into());
    }
    window
        .set_position(LogicalPosition::new(x, y))
        .map_err(|e| e.to_string())
}

/// Windows 全屏应用（游戏 / 全屏视频）检测：前台窗口覆盖整块显示器时返回 true，用于圆球自动侧边半隐藏防打扰。
#[cfg(target_os = "windows")]
fn is_foreground_fullscreen(orb_win: &WebviewWindow) -> bool {
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct Rect { left: i32, top: i32, right: i32, bottom: i32 }
    #[repr(C)]
    struct MonitorInfo { size: u32, monitor: Rect, work: Rect, flags: u32 }
    #[link(name = "user32")]
    extern "system" {
        fn GetForegroundWindow() -> isize;
        fn GetWindowRect(hwnd: isize, rect: *mut Rect) -> i32;
        fn MonitorFromWindow(hwnd: isize, flags: u32) -> isize;
        fn GetMonitorInfoW(monitor: isize, info: *mut MonitorInfo) -> i32;
        fn GetDesktopWindow() -> isize;
        fn GetShellWindow() -> isize;
    }

    unsafe {
        let fg = GetForegroundWindow();
        if fg == 0 || fg == GetDesktopWindow() || fg == GetShellWindow() {
            return false;
        }
        if let Ok(hwnd) = orb_win.hwnd() {
            if fg == hwnd.0 as isize {
                return false;
            }
        }
        let mut rect = Rect::default();
        if GetWindowRect(fg, &mut rect) == 0 {
            return false;
        }
        let mon = MonitorFromWindow(fg, 2);
        let mut info = MonitorInfo {
            size: std::mem::size_of::<MonitorInfo>() as u32,
            monitor: Rect::default(),
            work: Rect::default(),
            flags: 0,
        };
        if GetMonitorInfoW(mon, &mut info) == 0 {
            return false;
        }
        let m = info.monitor;
        rect.left <= m.left && rect.top <= m.top && rect.right >= m.right && rect.bottom >= m.bottom
    }
}

#[cfg(not(target_os = "windows"))]
fn is_foreground_fullscreen(_orb_win: &WebviewWindow) -> bool {
    false
}

/// 读取独立圆球所在显示器的工作区、当前窗口逻辑位置、主胶囊 Bot 槽位中心及全屏防打扰状态。
pub(crate) fn stage_info(app: &tauri::AppHandle, window: &WebviewWindow) -> Result<BotOrbStageInfo, String> {
    if !is_bot_orb_label(window.label()) {
        return Err("只有独立 Bot 圆球窗口能查询舞台几何".into());
    }
    let (wx, wy, ww, wh, scale, _) = dock::work_area(window).unwrap_or((0.0, 0.0, 1920.0, 1040.0, 1.0, None));
    let safe_scale = if scale > 0.0 { scale } else { 1.0 };
    let pos = window.outer_position().map_err(|e| e.to_string())?;
    let owner_island = current_state().owner_island;
    let owner_center = owner_bot_center_logical(app, owner_island.as_deref());

    Ok(BotOrbStageInfo {
        work_area: LogicalRect { x: wx, y: wy, width: ww, height: wh },
        window_pos: LogicalPoint {
            x: f64::from(pos.x) / safe_scale,
            y: f64::from(pos.y) / safe_scale,
        },
        stage_size: ORB_STAGE_SIZE,
        owner_center,
        fullscreen_busy: is_foreground_fullscreen(window),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bot_orb_label_never_collides_with_island_clones() {
        assert!(is_bot_orb_label(BOT_ORB_LABEL));
        assert!(!super::super::clones::is_island_label(BOT_ORB_LABEL));
    }

    #[test]
    fn stage_origin_clamps_center_inside_work_area() {
        let (x, y) = stage_origin_for_center(500.0, 400.0, 0.0, 0.0, 1920.0, 1040.0, 300.0);
        assert_eq!((x, y), (350.0, 250.0));

        // 超出左上角时夹在 margin=34px 处
        let (lx, ly) = stage_origin_for_center(-100.0, -50.0, 0.0, 0.0, 1920.0, 1040.0, 300.0);
        assert_eq!((lx, ly), (34.0 - 150.0, 34.0 - 150.0));

        // 超出右下角任务栏顶边时夹在 1040 - 34 = 1006 处
        let (rx, ry) = stage_origin_for_center(2200.0, 1200.0, 0.0, 0.0, 1920.0, 1040.0, 300.0);
        assert_eq!((rx, ry), (1920.0 - 34.0 - 150.0, 1040.0 - 34.0 - 150.0));
    }
}
