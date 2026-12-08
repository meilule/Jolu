//! 胶囊灵动岛的全局指针采样、轮廓命中检测与自适应鼠标穿透（island-rendering-tech.md §3）。
//!
//! 舞台窗口固定为最大形态尺寸、默认 `set_ignore_cursor_events(true)`；
//! 本线程用 `GetCursorPos` 直接读桌面物理坐标（不经事件循环）：
//! - **命中检测**：前端上报岛当前轮廓矩形（含四角圆角 `[tl, tr, br, bl]`）与强制交互态
//!   （如下拉菜单打开时）；鼠标进入轮廓即关闭穿透，离开立即恢复穿透，且离开 ≥ 200ms 时
//!   再兜底确认一次穿透，避免卡死挡住桌面点击。
//! - **两档自适应轮询**：鼠标落在任一岛轮廓外扩 40px 范围内（或正在交互 / 拖动）时 60Hz（16ms），
//!   远离时降到 4Hz（250ms），避免空转耗电。
//! - **眼睛视线跟随**：非免打扰、非拖动且鼠标移动 ≥ 0.5 物理像素时，以约 30Hz 广播 `island-pointer`。
//!
//! 只发坐标与命中判定，不记录、不落盘。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use serde::Deserialize;
use tauri::{Emitter, Manager};

pub(crate) const EVENT: &str = crate::events::ISLAND_POINTER;
/// 鼠标在岛附近（轮廓外扩 40px）或交互中：60Hz
const NEAR_INTERVAL: Duration = Duration::from_millis(16);
/// 鼠标远离所有岛：4Hz
const FAR_INTERVAL: Duration = Duration::from_millis(250);
/// 眼睛跟随事件节流（约 30Hz）
const GAZE_MIN_INTERVAL: Duration = Duration::from_millis(32);
/// 非胶囊样式或灵动岛隐藏时的休眠间隔
const IDLE_INTERVAL: Duration = Duration::from_millis(500);
/// 设置复查周期
const SETTINGS_RECHECK: Duration = Duration::from_millis(300);
/// 鼠标离开轮廓 200ms 后再兜底复核一次穿透，防止穿透状态卡住（§7）
const FALLBACK_PASSTHROUGH_MS: Duration = Duration::from_millis(200);
/// 60Hz 高频唤醒的外扩边距（逻辑像素，§3.4）
const NEAR_MARGIN_LOGICAL: f64 = 40.0;

#[derive(Clone, Copy, serde::Serialize)]
struct Pointer { x: f64, y: f64 }

/// 窗口内逻辑坐标下的圆角矩形命中区。
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub(crate) struct HitRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// `[top-left, top-right, bottom-right, bottom-left]` 逻辑像素圆角半径
    #[serde(default)]
    pub radii: [f64; 4],
}

#[derive(Debug, Clone, Default)]
struct WindowHitRegion {
    rects: Vec<HitRect>,
    /// 菜单/下拉等浮层展开时，强制关闭穿透，避免点不到弹层
    force_interactive: bool,
}

static HIT_REGIONS: LazyLock<Mutex<HashMap<String, WindowHitRegion>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static HIT_REGIONS_REV: AtomicU64 = AtomicU64::new(0);

/// 缓存可见灵动岛与独立圆球窗口的物理左上角坐标、DPI 缩放与显隐状态，
/// 由 `WindowEvent::Moved` / `Resized` / `ScaleFactorChanged` 与窗口宿主同步更新，
/// 避免 60Hz 指针轮询每次都跨越线程查询 Win32 窗口几何（且绝不使用 SetWindowRgn，保留透明柔影）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct WindowGeometry {
    pub origin_x: i32,
    pub origin_y: i32,
    pub scale: f64,
    pub visible: bool,
}

static WINDOW_GEOMETRY: LazyLock<Mutex<HashMap<String, WindowGeometry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static WINDOW_GEOMETRY_REV: AtomicU64 = AtomicU64::new(0);

pub(crate) fn set_window_geometry(
    label: &str,
    origin_x: i32,
    origin_y: i32,
    scale: f64,
    visible: bool,
) {
    if !scale.is_finite() || scale <= 0.0 {
        return;
    }
    let next = WindowGeometry {
        origin_x,
        origin_y,
        scale,
        visible,
    };
    if let Ok(mut map) = WINDOW_GEOMETRY.lock() {
        if map.get(label) != Some(&next) {
            map.insert(label.to_string(), next);
            WINDOW_GEOMETRY_REV.fetch_add(1, Ordering::Release);
        }
    }
}

pub(crate) fn update_window_position(label: &str, origin_x: i32, origin_y: i32) -> bool {
    let Ok(mut map) = WINDOW_GEOMETRY.lock() else {
        return false;
    };
    let Some(entry) = map.get_mut(label) else {
        return false;
    };
    if entry.scale <= 0.0 {
        return false;
    }
    if entry.origin_x != origin_x || entry.origin_y != origin_y {
        entry.origin_x = origin_x;
        entry.origin_y = origin_y;
        WINDOW_GEOMETRY_REV.fetch_add(1, Ordering::Release);
    }
    true
}

pub(crate) fn set_window_visible(label: &str, visible: bool) {
    if let Ok(mut map) = WINDOW_GEOMETRY.lock() {
        if let Some(entry) = map.get_mut(label) {
            if entry.visible != visible {
                entry.visible = visible;
                WINDOW_GEOMETRY_REV.fetch_add(1, Ordering::Release);
            }
        }
    }
}

pub(crate) fn clear_window_geometry(label: &str) {
    if let Ok(mut map) = WINDOW_GEOMETRY.lock() {
        if map.remove(label).is_some() {
            WINDOW_GEOMETRY_REV.fetch_add(1, Ordering::Release);
        }
    }
}

fn cached_visible_or(label: &str, fallback: impl FnOnce() -> bool) -> bool {
    WINDOW_GEOMETRY
        .lock()
        .ok()
        .and_then(|map| map.get(label).map(|g| g.visible))
        .unwrap_or_else(fallback)
}

pub(crate) fn sync_window_geometry(window: &tauri::WebviewWindow, visible: bool) {
    if let (Ok(pos), Ok(scale)) = (window.outer_position(), window.scale_factor()) {
        set_window_geometry(window.label(), pos.x, pos.y, scale, visible);
    }
}

pub(crate) fn sync_window_geometry_preserving_visibility(window: &tauri::WebviewWindow) {
    let visible = cached_visible_or(window.label(), || window.is_visible().unwrap_or(false));
    sync_window_geometry(window, visible);
}

pub(crate) fn on_window_moved(window: &tauri::Window, origin_x: i32, origin_y: i32) {
    if update_window_position(window.label(), origin_x, origin_y) {
        return;
    }
    let scale = window.scale_factor().unwrap_or(1.0);
    let visible = window.is_visible().unwrap_or(false);
    set_window_geometry(window.label(), origin_x, origin_y, scale, visible);
}

pub(crate) fn on_window_resized_or_scaled(window: &tauri::Window, scale_override: Option<f64>) {
    let Ok(pos) = window.outer_position() else {
        return;
    };
    let Some(scale) = scale_override
        .filter(|s| s.is_finite() && *s > 0.0)
        .or_else(|| window.scale_factor().ok().filter(|s| s.is_finite() && *s > 0.0))
    else {
        return;
    };
    let visible = cached_visible_or(window.label(), || window.is_visible().unwrap_or(false));
    set_window_geometry(window.label(), pos.x, pos.y, scale, visible);
}

fn seed_missing_windows(app: &tauri::AppHandle, seed_islands: bool, seed_orb: bool) {
    if seed_islands {
        for win in super::island_windows(app) {
            if let Ok(true) = win.is_visible() {
                sync_window_geometry(&win, true);
            }
        }
    }
    if seed_orb {
        if let Some(orb) = super::bot_orb::visible_window(app) {
            sync_window_geometry(&orb, true);
        }
    }
}

pub(crate) fn set_hit_region(label: &str, rects: Vec<HitRect>, force_interactive: bool) {
    let valid = rects
        .into_iter()
        .filter(|r| {
            r.x.is_finite()
                && r.y.is_finite()
                && r.width.is_finite()
                && r.height.is_finite()
                && r.width > 0.0
                && r.height > 0.0
        })
        .collect();
    if let Ok(mut map) = HIT_REGIONS.lock() {
        map.insert(label.to_string(), WindowHitRegion { rects: valid, force_interactive });
        HIT_REGIONS_REV.fetch_add(1, Ordering::Release);
    }
}

pub(crate) fn clear_hit_region(label: &str) {
    if let Ok(mut map) = HIT_REGIONS.lock() {
        if map.remove(label).is_some() {
            HIT_REGIONS_REV.fetch_add(1, Ordering::Release);
        }
    }
}

/// 取岛的主轮廓矩形（首条命中区）供拖动贴边判定使用。
pub(crate) fn primary_contour(label: &str) -> Option<(f64, f64, f64, f64)> {
    let map = HIT_REGIONS.lock().ok()?;
    let first = map.get(label)?.rects.first()?;
    Some((first.x, first.y, first.width, first.height))
}

/// 精确判断点 `(px, py)` 是否落在含独立四角圆角的矩形内（支持 0px 贴边直角）。
pub(crate) fn point_in_rounded_rect(px: f64, py: f64, rect: &HitRect) -> bool {
    if px < rect.x || px > rect.x + rect.width || py < rect.y || py > rect.y + rect.height {
        return false;
    }
    let lx = px - rect.x;
    let ly = py - rect.y;
    let half = (rect.width.min(rect.height) / 2.0).max(0.0);
    let [tl, tr, br, bl] = rect.radii.map(|r| if r.is_finite() { r.clamp(0.0, half) } else { 0.0 });

    if tl > 0.0 && lx < tl && ly < tl {
        let dx = tl - lx;
        let dy = tl - ly;
        return dx * dx + dy * dy <= tl * tl;
    }
    if tr > 0.0 && lx > rect.width - tr && ly < tr {
        let dx = lx - (rect.width - tr);
        let dy = tr - ly;
        return dx * dx + dy * dy <= tr * tr;
    }
    if br > 0.0 && lx > rect.width - br && ly > rect.height - br {
        let dx = lx - (rect.width - br);
        let dy = ly - (rect.height - br);
        return dx * dx + dy * dy <= br * br;
    }
    if bl > 0.0 && lx < bl && ly > rect.height - bl {
        let dx = bl - lx;
        let dy = ly - (rect.height - bl);
        return dx * dx + dy * dy <= bl * bl;
    }
    true
}

fn point_in_region(px: f64, py: f64, region: &WindowHitRegion) -> bool {
    region.rects.iter().any(|r| point_in_rounded_rect(px, py, r))
}

fn point_near_region(px: f64, py: f64, region: &WindowHitRegion, margin: f64) -> bool {
    region.rects.iter().any(|r| {
        px >= r.x - margin
            && px <= r.x + r.width + margin
            && py >= r.y - margin
            && py <= r.y + r.height + margin
    })
}

/// 两次采样的位置差小于半个物理像素时不发事件。
fn moved(previous: Option<(f64, f64)>, next: (f64, f64)) -> bool {
    previous.map_or(true, |(x, y)| (x - next.0).abs() >= 0.5 || (y - next.1).abs() >= 0.5)
}

fn should_sample_gaze(settings: &crate::settings::Settings) -> bool {
    (settings.island_style == "capsule" && settings.island_visible || super::bot_orb::is_active()) && !settings.dnd
}

fn should_hit_test(settings: &crate::settings::Settings) -> bool {
    (settings.island_style == "capsule" && settings.island_visible) || super::bot_orb::is_active()
}

/// 经典样式且没有上报命中区的岛窗口整窗可点，是拖动的前提：
/// 本线程若按「不在轮廓内」替它切穿透，卡片就点不到也拖不动。
/// 圆球自己仍照常判定。
fn leaves_window_alone(classic_islands: bool, is_orb: bool, has_region: bool) -> bool {
    classic_islands && !is_orb && !has_region
}

/// 判定窗口当前是否应保持非穿透（接收鼠标事件）。
///
/// 关键安全不变量：
/// - 只要鼠标是从窗口**内部**按下左键开始拖拽（`was_interactive && lbutton_down`），
///   拖出 40px 胶囊边界期间绝不切回穿透，避免 16ms 轮询提前掐断拉丝拔出；
/// - 若鼠标是从窗口**外部**按下左键（如操作桌面其他程序），`was_interactive` 为 false，
///   全程保持穿透，绝不干扰其他程序；
/// - 一旦物理左键抬起（`lbutton_down == false`），立刻退回精确轮廓判定，绝不残留隐形拦截墙。
fn should_stay_interactive(
    was_interactive: bool,
    lbutton_down: bool,
    dragging: bool,
    forced: bool,
    in_region: bool,
) -> bool {
    dragging || forced || in_region || (was_interactive && lbutton_down)
}

#[cfg(target_os = "windows")]
fn left_button_down() -> bool {
    #[link(name = "user32")]
    extern "system" { fn GetAsyncKeyState(vkey: i32) -> i16; }
    // 最高位为 1 表示物理鼠标左键当前正被按下
    unsafe { GetAsyncKeyState(0x01) < 0 }
}

#[cfg(not(target_os = "windows"))]
fn left_button_down() -> bool {
    true
}

#[cfg(target_os = "windows")]
fn cursor(_app: &tauri::AppHandle) -> Option<(f64, f64)> {
    #[repr(C)]
    struct Point { x: i32, y: i32 }
    #[link(name = "user32")]
    extern "system" { fn GetCursorPos(point: *mut Point) -> i32; }
    let mut point = Point { x: 0, y: 0 };
    // 锁屏、安全桌面等情况下会失败，此时不发事件
    (unsafe { GetCursorPos(&mut point) } != 0).then(|| (f64::from(point.x), f64::from(point.y)))
}

#[cfg(not(target_os = "windows"))]
fn cursor(app: &tauri::AppHandle) -> Option<(f64, f64)> {
    app.cursor_position().ok().map(|p| (p.x, p.y))
}

struct WindowPassthroughState {
    ignoring: bool,
    outside_since: Option<Instant>,
    fallback_reasserted: bool,
}

struct HitTestTickState {
    cached_rev: u64,
    cached_regions: HashMap<String, WindowHitRegion>,
    states: HashMap<String, WindowPassthroughState>,
    last_hit_pos: Option<(f64, f64)>,
    last_lbutton: bool,
    last_dragging: bool,
    prev_classic_islands: bool,
    last_win_count: usize,
    last_any_near: bool,
}

impl Default for HitTestTickState {
    fn default() -> Self {
        Self {
            cached_rev: u64::MAX,
            cached_regions: HashMap::new(),
            states: HashMap::new(),
            last_hit_pos: None,
            last_lbutton: false,
            last_dragging: false,
            prev_classic_islands: false,
            last_win_count: usize::MAX,
            last_any_near: false,
        }
    }
}

fn apply_ignore_cursor(app: &tauri::AppHandle, label: String, ignore: bool) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(win) = handle.get_webview_window(&label) {
            let _ = win.set_ignore_cursor_events(ignore);
        }
    });
}

/// 仅在命中区、窗口几何或指针/按键/窗口/兜底定时器状态变化时重算穿透，并返回本 tick 是否接近交互区。
#[allow(clippy::too_many_arguments)]
fn sync_passthrough_for_cursor(
    app: &tauri::AppHandle,
    pos: (f64, f64),
    now: Instant,
    geo_dirty: bool,
    dragging: bool,
    classic_islands: bool,
    cached_active: &[(String, WindowGeometry)],
    hit: &mut HitTestTickState,
) -> bool {
    let rev = HIT_REGIONS_REV.load(Ordering::Acquire);
    let rev_changed = rev != hit.cached_rev;
    if rev_changed {
        if let Ok(map) = HIT_REGIONS.lock() {
            hit.cached_regions = map.clone();
        }
        hit.cached_rev = rev;
    }
    let lbutton = left_button_down();
    let win_count = cached_active.len();
    let has_pending_fallback = hit
        .states
        .values()
        .any(|s| s.ignoring && s.outside_since.is_some() && !s.fallback_reasserted);
    let need_hit_test = rev_changed
        || geo_dirty
        || Some(pos) != hit.last_hit_pos
        || lbutton != hit.last_lbutton
        || dragging != hit.last_dragging
        || dragging
        || classic_islands != hit.prev_classic_islands
        || win_count != hit.last_win_count
        || has_pending_fallback;

    if !need_hit_test {
        return hit.last_any_near;
    }

    let mut any_near = dragging;
    for (label, geo) in cached_active {
        let lx = (pos.0 - f64::from(geo.origin_x)) / geo.scale;
        let ly = (pos.1 - f64::from(geo.origin_y)) / geo.scale;

        let region = hit.cached_regions.get(label);
        if leaves_window_alone(
            classic_islands,
            super::bot_orb::is_bot_orb_label(label),
            region.is_some(),
        ) {
            continue;
        }
        // 安全兜底：bot-orb 的 force_interactive 仅在鼠标左键物理按下拖拽期间生效，
        // 即使前端漏掉 pointerup，松手瞬间物理键位抬起也会立刻恢复穿透，绝不锁死桌面点击。
        let forced = region.is_some_and(|r| {
            r.force_interactive && (!super::bot_orb::is_bot_orb_label(label) || lbutton)
        });
        let in_region = region.is_some_and(|r| point_in_region(lx, ly, r));
        let prev_interactive = hit.states.get(label).is_some_and(|s| !s.ignoring);
        let inside = should_stay_interactive(prev_interactive, lbutton, dragging, forced, in_region);
        let near = inside
            || region.is_some_and(|r| point_near_region(lx, ly, r, NEAR_MARGIN_LOGICAL));
        if near {
            any_near = true;
        }

        let want_ignore = !inside;
        let entry = hit.states.entry(label.clone()).or_insert(WindowPassthroughState {
            ignoring: true,
            outside_since: None,
            fallback_reasserted: false,
        });

        if entry.ignoring != want_ignore {
            entry.ignoring = want_ignore;
            entry.outside_since = if want_ignore { Some(now) } else { None };
            entry.fallback_reasserted = false;
            apply_ignore_cursor(app, label.clone(), want_ignore);
        } else if want_ignore {
            // 离开轮廓 ≥ 200ms 兜底再发一次穿透，防止极端竞态下穿透状态卡住
            if let Some(since) = entry.outside_since {
                if !entry.fallback_reasserted && now.duration_since(since) >= FALLBACK_PASSTHROUGH_MS {
                    entry.fallback_reasserted = true;
                    apply_ignore_cursor(app, label.clone(), true);
                }
            }
        }
    }

    hit.states
        .retain(|label, _| cached_active.iter().any(|(active_label, _)| active_label == label));
    hit.last_hit_pos = Some(pos);
    hit.last_lbutton = lbutton;
    hit.last_dragging = dragging;
    hit.prev_classic_islands = classic_islands;
    hit.last_win_count = win_count;
    hit.last_any_near = any_near;
    any_near
}

pub(crate) fn start(app: tauri::AppHandle) {
    std::thread::Builder::new()
        .name("island-pointer".into())
        .spawn(move || {
            let mut last_gaze: Option<(f64, f64)> = None;
            let mut last_gaze_at: Option<Instant> = None;
            let mut hit_active = false;
            let mut gaze_active = false;
            let mut classic_islands = false;
            let mut island_visible = false;
            let mut checked: Option<Instant> = None;
            let mut cached_geo_rev: u64 = u64::MAX;
            let mut cached_geometry: HashMap<String, WindowGeometry> = HashMap::new();
            let mut cached_active: Vec<(String, WindowGeometry)> = Vec::new();
            let mut prev_island_visible = false;
            let mut prev_orb_active = false;
            let mut hit = HitTestTickState::default();

            loop {
                if checked.map_or(true, |at| at.elapsed() >= SETTINGS_RECHECK) {
                    if let Some(cfg) = app.try_state::<crate::Cfg>() {
                        let s = cfg.0.get();
                        hit_active = should_hit_test(&s);
                        gaze_active = should_sample_gaze(&s);
                        classic_islands = s.island_style != "capsule";
                        island_visible = s.island_visible;
                    } else {
                        hit_active = false;
                        gaze_active = false;
                        classic_islands = false;
                        island_visible = false;
                    }
                    checked = Some(Instant::now());
                }

                if !hit_active {
                    last_gaze = None;
                    hit.last_hit_pos = None;
                    hit.last_win_count = usize::MAX;
                    hit.last_any_near = false;
                    hit.states.clear();
                    std::thread::sleep(IDLE_INTERVAL);
                    continue;
                }

                let dragging = crate::dock::DRAGGING.load(Ordering::Relaxed);
                let mut any_near = dragging;
                let now = Instant::now();
                let orb_active = super::bot_orb::is_active();

                let geo_rev = WINDOW_GEOMETRY_REV.load(Ordering::Acquire);
                let mut geo_dirty = geo_rev != cached_geo_rev
                    || island_visible != prev_island_visible
                    || orb_active != prev_orb_active;
                if geo_rev != cached_geo_rev {
                    if let Ok(map) = WINDOW_GEOMETRY.lock() {
                        cached_geometry = map.clone();
                    }
                    cached_geo_rev = geo_rev;
                }

                let has_visible_island = island_visible
                    && cached_geometry
                        .iter()
                        .any(|(label, geo)| super::clones::is_island_label(label) && geo.visible && geo.scale > 0.0);
                let has_visible_orb = orb_active
                    && cached_geometry
                        .get(super::bot_orb::BOT_ORB_LABEL)
                        .is_some_and(|geo| geo.visible && geo.scale > 0.0);
                if (island_visible && !has_visible_island) || (orb_active && !has_visible_orb) {
                    seed_missing_windows(&app, island_visible && !has_visible_island, orb_active && !has_visible_orb);
                    let next_geo_rev = WINDOW_GEOMETRY_REV.load(Ordering::Acquire);
                    if next_geo_rev != cached_geo_rev {
                        if let Ok(map) = WINDOW_GEOMETRY.lock() {
                            cached_geometry = map.clone();
                        }
                        cached_geo_rev = next_geo_rev;
                        geo_dirty = true;
                    }
                }

                if geo_dirty {
                    cached_active.clear();
                    cached_active.extend(
                        cached_geometry
                            .iter()
                            .filter(|(label, geo)| {
                                geo.visible
                                    && geo.scale > 0.0
                                    && ((island_visible && super::clones::is_island_label(label))
                                        || (orb_active && super::bot_orb::is_bot_orb_label(label)))
                            })
                            .map(|(label, geo)| (label.clone(), *geo)),
                    );
                    prev_island_visible = island_visible;
                    prev_orb_active = orb_active;
                }

                if cached_active.is_empty() {
                    if !hit.states.is_empty() {
                        hit.states.clear();
                    }
                    hit.last_hit_pos = None;
                    hit.last_win_count = 0;
                    hit.last_any_near = dragging;
                } else if let Some(pos) = cursor(&app) {
                    // 1. 眼睛跟随推送（约 30Hz），只定投给当前可见的灵动岛与圆球窗口
                    if gaze_active
                        && !dragging
                        && moved(last_gaze, pos)
                        && last_gaze_at.map_or(true, |at| at.elapsed() >= GAZE_MIN_INTERVAL)
                    {
                        last_gaze = Some(pos);
                        last_gaze_at = Some(now);
                        let payload = Pointer { x: pos.0, y: pos.1 };
                        for (label, _) in &cached_active {
                            let _ = app.emit_to(label, EVENT, payload);
                        }
                    }

                    // 2. 命中穿透状态更新
                    any_near = sync_passthrough_for_cursor(
                        &app,
                        pos,
                        now,
                        geo_dirty,
                        dragging,
                        classic_islands,
                        &cached_active,
                        &mut hit,
                    );
                }

                std::thread::sleep(if any_near { NEAR_INTERVAL } else { FAR_INTERVAL });
            }
        })
        .map(|_| ())
        .unwrap_or_else(|error| eprintln!("[灵动岛] 指针与命中线程启动失败：{error}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_emits_when_position_changes() {
        assert!(moved(None, (10.0, 10.0)));
        assert!(!moved(Some((10.0, 10.0)), (10.2, 10.3)));
        assert!(moved(Some((10.0, 10.0)), (10.6, 10.0)));
        assert!(moved(Some((10.0, 10.0)), (10.0, 9.0)));
    }

    #[test]
    fn gaze_and_hit_test_policies() {
        let mut settings = crate::settings::Settings::default();
        assert!(!should_sample_gaze(&settings), "默认经典样式不采样");
        assert!(!should_hit_test(&settings), "经典样式不启舞台命中");
        settings.island_style = "capsule".into();
        assert!(should_sample_gaze(&settings));
        assert!(should_hit_test(&settings));
        settings.dnd = true;
        assert!(!should_sample_gaze(&settings), "免打扰暂停眼睛采样");
        assert!(should_hit_test(&settings), "免打扰下仍保持穿透命中，用户能点击交互");
        settings.dnd = false;
        settings.island_visible = false;
        assert!(!should_sample_gaze(&settings));
        assert!(!should_hit_test(&settings));
    }

    #[test]
    fn rounded_rect_hit_test_respects_all_four_independent_radii() {
        // 顶部贴边胶囊：上两角 0px 直角，下两角 20px 圆角
        let docked_top = HitRect { x: 100.0, y: 0.0, width: 200.0, height: 40.0, radii: [0.0, 0.0, 20.0, 20.0] };
        // 上左直角：紧贴 (100.5, 0.5) 应命中
        assert!(point_in_rounded_rect(100.5, 0.5, &docked_top));
        // 上右直角：紧贴 (299.5, 0.5) 应命中
        assert!(point_in_rounded_rect(299.5, 0.5, &docked_top));
        // 下左 20px 圆角外侧角尖 (101, 39) 不应命中
        assert!(!point_in_rounded_rect(101.0, 39.0, &docked_top));
        // 下右 20px 圆角外侧角尖 (299, 39) 不应命中
        assert!(!point_in_rounded_rect(299.0, 39.0, &docked_top));
        // 中心命中
        assert!(point_in_rounded_rect(200.0, 20.0, &docked_top));
        // 矩形外不命中
        assert!(!point_in_rounded_rect(99.0, 20.0, &docked_top));
        assert!(!point_in_rounded_rect(200.0, 41.0, &docked_top));
    }

    #[test]
    fn classic_islands_without_hit_region_are_left_clickable() {
        // 经典样式未上报命中区的岛窗口不能被本线程切成穿透，否则点不到也拖不动。
        assert!(leaves_window_alone(true, false, false));
        // 上报了命中区的窗口按轮廓做穿透。
        assert!(!leaves_window_alone(true, false, true));
        // 圆球自己照常判定。
        assert!(!leaves_window_alone(true, true, false));
        // 胶囊样式的窗口一直走轮廓判定。
        assert!(!leaves_window_alone(false, false, false));
    }

    #[test]
    fn near_margin_expands_hit_region_by_40px() {
        let region = WindowHitRegion {
            rects: vec![HitRect { x: 100.0, y: 20.0, width: 120.0, height: 40.0, radii: [20.0; 4] }],
            force_interactive: false,
        };
        assert!(point_near_region(60.0, 20.0, &region, NEAR_MARGIN_LOGICAL));
        assert!(!point_near_region(59.0, 20.0, &region, NEAR_MARGIN_LOGICAL));
        assert!(point_near_region(160.0, 100.0, &region, NEAR_MARGIN_LOGICAL));
        // 距轮廓超过 40px 后降回 4Hz，不命中任何圆角轮廓外扩边距。
        assert!(!point_near_region(160.0, 101.0, &region, NEAR_MARGIN_LOGICAL));
    }

    #[test]
    fn window_geometry_cache_updates_position_visibility_and_invalid_scale() {
        let label = "test-island-geo-cache";
        clear_window_geometry(label);
        assert!(!update_window_position(label, 10, 20));
        set_window_geometry(label, 100, 200, 0.0, true);
        assert!(!update_window_position(label, 10, 20), "无效缩放不得入缓存");
        set_window_geometry(label, 100, 200, 1.5, true);
        assert!(update_window_position(label, 300, 400));
        set_window_visible(label, false);
        let guard = WINDOW_GEOMETRY.lock().unwrap();
        assert_eq!(
            guard.get(label).copied(),
            Some(WindowGeometry {
                origin_x: 300,
                origin_y: 400,
                scale: 1.5,
                visible: false,
            })
        );
        drop(guard);
        clear_window_geometry(label);
    }
}
