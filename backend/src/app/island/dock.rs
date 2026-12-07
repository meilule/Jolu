//! 灵动岛拖动与贴边停靠（§2.1.3）
//!
//! 分工：拖动本身由 webview 的 `data-tauri-drag-region` 承担，
//! 这里负责**吸附判定与几何落位**——只有 Rust 能拿到显示器工作区，
//! 才能做到「不跨显示器、不覆盖任务栏」。
//!
//! 停靠态与收缩/展开是两个维度：停靠 = 位置贴边 + 尺寸收到极小。

use serde::Serialize;
use tauri::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize, WebviewWindow};

#[cfg(target_os = "windows")]
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Rect { left: i32, top: i32, right: i32, bottom: i32 }
#[cfg(target_os = "windows")]
#[repr(C)]
struct MonitorInfo { size: u32, monitor: Rect, work: Rect, flags: u32 }
#[cfg(target_os = "windows")]
#[link(name = "user32")]
extern "system" {
    fn MonitorFromWindow(hwnd: isize, flags: u32) -> isize;
    fn GetMonitorInfoW(monitor: isize, info: *mut MonitorInfo) -> i32;
    fn GetCursorPos(point: *mut WinPoint) -> i32;
    fn ReleaseCapture() -> i32;
    fn SendMessageW(hwnd: isize, message: u32, wparam: usize, lparam: isize) -> isize;
}

#[cfg(target_os = "windows")]
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct WinPoint { x: i32, y: i32 }

#[cfg(target_os = "windows")]
fn current_cursor_logical(scale: f64) -> Option<(f64, f64)> {
    if scale <= 0.0 { return None; }
    let mut pt = WinPoint::default();
    (unsafe { GetCursorPos(&mut pt) } != 0).then(|| (f64::from(pt.x) / scale, f64::from(pt.y) / scale))
}
#[cfg(not(target_os = "windows"))]
fn current_cursor_logical(_scale: f64) -> Option<(f64, f64)> {
    None
}

/// SendMessage 的系统移动循环返回时，鼠标已松开，不依赖 WebView 的 pointerup。
#[cfg(target_os = "windows")]
pub fn drag(win: &WebviewWindow) -> Result<(), String> {
    let hwnd = win.hwnd().map_err(|e| e.to_string())?.0 as isize;
    unsafe {
        ReleaseCapture();
        SendMessageW(hwnd, 0x0112, 0xF012, 0); // WM_SYSCOMMAND / SC_MOVE | HTCAPTION
    }
    Ok(())
}
#[cfg(not(target_os = "windows"))]
pub fn drag(win: &WebviewWindow) -> Result<(), String> {
    win.start_dragging().map_err(|e| e.to_string())
}

/// 窗口在工作区内距边缘 ≤ 24 逻辑像素，或已经越过边缘时触发吸附。
/// 沿边距中点同样采用此阈值。
pub const SNAP_THRESHOLD: f64 = 24.0;
pub static DRAGGING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 停靠条尺寸：上/下 120×14，左/右 14×120
const BAR_LONG: f64 = 120.0;
const BAR_SHORT: f64 = 14.0;

/// 自由态收缩尺寸，经典样式解除停靠时恢复
pub const FREE_W: f64 = 428.0;
pub const FREE_H: f64 = 124.0;

/// 胶囊样式舞台窗口固定尺寸（逻辑像素，docs/specs/2026-11-24-island-rendering-tech.md §3）。
/// 容纳展开卡片（380px）、双层硬件阴影与分离气泡，形变全程不再调用 resize_island。
pub const STAGE_W: f64 = 520.0;
pub const STAGE_H: f64 = 680.0;

pub use crate::settings::types::{DockState, Edge};

/// 吸附结果，交给前端切换形态
#[derive(Debug, Serialize)]
pub struct SnapResult {
    pub edge: Option<Edge>,
    pub offset: f64,
}

/// 当前窗口所在显示器的工作区（逻辑像素）。
/// 使用窗口主要所在的显示器，避免左上角与 Win32 工作区选择不同显示器。
pub(crate) fn work_area(win: &WebviewWindow) -> Option<(f64, f64, f64, f64, f64, Option<String>)> {
    // 与 MonitorFromWindow 一致，选择窗口主要所在的显示器。
    let hit = win.current_monitor().ok().flatten()
        .or_else(|| win.primary_monitor().ok().flatten())?;

    let scale = hit.scale_factor();
    let mp = hit.position();
    let ms = hit.size();
    #[cfg(target_os = "windows")]
    if let Ok(hwnd) = win.hwnd() {
        let mut info = MonitorInfo { size: std::mem::size_of::<MonitorInfo>() as u32,
            monitor: Rect::default(), work: Rect::default(), flags: 0 };
        unsafe {
            let monitor = MonitorFromWindow(hwnd.0 as isize, 2);
            if GetMonitorInfoW(monitor, &mut info) != 0 {
                let r = info.work;
                return Some((r.left as f64 / scale, r.top as f64 / scale,
                    (r.right-r.left) as f64 / scale, (r.bottom-r.top) as f64 / scale,
                    scale, hit.name().cloned()));
            }
        }
    }
    Some((
        mp.x as f64 / scale,
        mp.y as f64 / scale,
        ms.width as f64 / scale,
        ms.height as f64 / scale,
        scale,
        hit.name().cloned(),
    ))
}

/// 松手时判定是否吸附。返回 None 表示不靠边、保持自由态。
///
/// 使用窗口边缘到工作区边缘的距离，沿边方向用窗口中心判断居中。
pub fn snap_on_release(win: &WebviewWindow) -> Option<SnapResult> {
    let hint = hover_hint(win)?;
    apply_dock(win, hint.edge, hint.offset);
    Some(SnapResult { edge: Some(hint.edge), offset: hint.offset })
}

/// 预览与松手共用的落位结果，绿色仅表示松手后会居中。
#[derive(Debug, Clone, Copy, Serialize)]
pub struct SnapHint {
    pub edge: Edge,
    pub offset: f64,
    pub centered: bool,
}

fn edge_center(edge: Edge, width: f64, height: f64) -> f64 {
    match edge {
        Edge::Top | Edge::Bottom => width / 2.0,
        Edge::Left | Edge::Right => height / 2.0,
    }
}

pub fn centered_offset(win: &WebviewWindow, edge: Edge) -> Option<f64> {
    let (_, _, width, height, _, _) = work_area(win)?;
    Some(edge_center(edge, width, height))
}

/// 首次安装先把自由态灵动岛放在主屏工作区上方居中，供用户发现入口。
pub fn place_free_top_center(win: &WebviewWindow) -> Result<(), String> {
    if let Some(monitor) = win.primary_monitor().map_err(|error| error.to_string())? {
        let position = monitor.position();
        let size = monitor.size();
        let current_size = win.outer_size().map_err(|error| error.to_string())?;
        win.set_position(PhysicalPosition::new(
            position.x + (size.width as i32 - current_size.width as i32) / 2,
            position.y + (size.height as i32 - current_size.height as i32) / 2,
        )).map_err(|error| error.to_string())?;
    }
    let (wx, wy, ww, wh, scale, _) = work_area(win).ok_or("无法读取灵动岛工作区")?;
    let size = win.outer_size().map_err(|error| error.to_string())?;
    let left = (wx * scale).round() as i32;
    let top = (wy * scale).round() as i32;
    let width = (ww * scale).round() as i32;
    let height = (wh * scale).round() as i32;
    let x = left + (width - size.width as i32).max(0) / 2;
    let y = top + (48.0 * scale).round() as i32;
    win.set_position(PhysicalPosition::new(
        x,
        y.min(top + (height - size.height as i32).max(0)),
    )).map_err(|error| error.to_string())
}

fn snap_hint(area: (f64, f64, f64, f64), rect: (f64, f64, f64, f64)) -> Option<SnapHint> {
    let (wx, wy, ww, wh) = area;
    let (x, y, w, h) = rect;
    let mut best = (SNAP_THRESHOLD, None);
    for (distance, edge) in [
        (x - wx, Edge::Left),
        (y - wy, Edge::Top),
        (wx + ww - x - w, Edge::Right),
        (wy + wh - y - h, Edge::Bottom),
    ] {
        // 正数是工作区内的间距，负数是越界深度。快速拖动可能直接跨过
        // 整个提示区；越界越深越应优先回收，不能取绝对值后排除。
        if distance <= best.0 { best = (distance, Some(edge)); }
    }
    let edge = best.1?;
    let offset = match edge {
        Edge::Top | Edge::Bottom => x + w / 2.0 - wx,
        Edge::Left | Edge::Right => y + h / 2.0 - wy,
    };
    let center = edge_center(edge, ww, wh);
    let centered = (offset - center).abs() <= SNAP_THRESHOLD;
    Some(SnapHint { edge, offset: if centered { center } else { offset }, centered })
}

/// 把窗口收成停靠条并对齐到指定边缘。
/// 沿边偏移会被夹在工作区内，避免停靠条半截在屏幕外。
pub fn apply_dock(win: &WebviewWindow, edge: Edge, offset: f64) {
    let (w, h) = match edge {
        Edge::Top | Edge::Bottom => (BAR_LONG, BAR_SHORT),
        Edge::Left | Edge::Right => (BAR_SHORT, BAR_LONG),
    };
    if let Err(error) = anchor(win, edge, offset, w, h) {
        eprintln!("[停靠] {} 落位失败: {error}", edge.as_str());
    }
}

/// 按保存的显示器名称恢复停靠位置。目标屏仍存在时先把窗口移入该屏，
/// 再由 `work_area` 读取其真实工作区；屏幕已拔除时回退主显示器。
/// 返回最终使用的显示器名称，调用方据此修正过期配置。
pub fn restore_dock(win: &WebviewWindow, state: &DockState) -> Option<String> {
    let edge = state.edge?;
    let monitors = win.available_monitors().ok()?;
    let target = state.monitor.as_deref()
        .and_then(|name| monitors.iter().find(|monitor| monitor.name().map(String::as_str) == Some(name)))
        .or_else(|| monitors.iter().find(|monitor| {
            win.primary_monitor().ok().flatten().as_ref().is_some_and(|primary| {
                primary.name() == monitor.name()
            })
        }))
        .or_else(|| monitors.first())?;
    let position = target.position();
    let size = target.size();
    // 先放进目标显示器中心，确保 Windows 的 MonitorFromWindow 选中正确屏幕。
    let _ = win.set_position(PhysicalPosition::new(
        position.x + size.width as i32 / 2,
        position.y + size.height as i32 / 2,
    ));
    apply_dock(win, edge, state.offset);
    win.current_monitor().ok().flatten().and_then(|monitor| monitor.name().cloned())
}

pub fn monitor_exists(win: &WebviewWindow, name: Option<&str>) -> bool {
    let Some(name) = name else { return false };
    win.available_monitors().ok().is_some_and(|monitors| {
        monitors.iter().any(|monitor| monitor.name().map(String::as_str) == Some(name))
    })
}

// 尺寸和坐标使用同一组物理像素，避免 125% DPI 下右/下边缘取整越界。
fn anchored_rect(area: (f64, f64, f64, f64), scale: f64, edge: Edge,
    offset: f64, w: f64, h: f64) -> (i32, i32, u32, u32) {
    let (x, y, width, height) = area;
    let left = (x * scale).round() as i32;
    let top = (y * scale).round() as i32;
    let right = ((x + width) * scale).round() as i32;
    let bottom = ((y + height) * scale).round() as i32;
    let pw = ((w * scale).round() as u32).max(1).min((right - left).max(1) as u32);
    let ph = ((h * scale).round() as u32).max(1).min((bottom - top).max(1) as u32);
    let cx = (((x + offset) * scale).round() as i32 - pw as i32 / 2)
        .clamp(left, (right - pw as i32).max(left));
    let cy = (((y + offset) * scale).round() as i32 - ph as i32 / 2)
        .clamp(top, (bottom - ph as i32).max(top));
    let (px, py) = match edge {
        Edge::Top => (cx, top),
        Edge::Bottom => (cx, bottom - ph as i32),
        Edge::Left => (left, cy),
        Edge::Right => (right - pw as i32, cy),
    };
    (px, py, pw, ph)
}

/// 先读取原显示器工作区，再统一调整尺寸和贴边位置。
pub fn anchor(win: &WebviewWindow, edge: Edge, offset: f64, w: f64, h: f64) -> Result<(), String> {
    let (x, y, width, height, scale, _) = work_area(win).ok_or("无法读取停靠工作区")?;
    let (px, py, pw, ph) = anchored_rect((x, y, width, height), scale, edge, offset, w, h);
    win.set_size(PhysicalSize::new(pw, ph)).map_err(|e| e.to_string())?;
    win.set_position(PhysicalPosition::new(px, py)).map_err(|e| e.to_string())
}

fn free_rect(area: (f64, f64, f64, f64), scale: f64,
    position: (i32, i32), size: (f64, f64)) -> (i32, i32, u32, u32) {
    let (wx, wy, ww, wh) = area;
    let left = (wx * scale).round() as i32;
    let top = (wy * scale).round() as i32;
    let right = ((wx + ww) * scale).round() as i32;
    let bottom = ((wy + wh) * scale).round() as i32;
    let width = ((size.0 * scale).round() as u32).max(1);
    let height = ((size.1 * scale).round() as u32).max(1);
    (position.0.clamp(left, (right - width as i32).max(left)),
     position.1.clamp(top, (bottom - height as i32).max(top)), width, height)
}

/// 自由态展开时保持内容尺寸，并将窗口移回当前工作区，避免底部落到屏幕外。
pub fn resize_free(win: &WebviewWindow, width: f64, height: f64) -> Result<(), String> {
    let (wx, wy, ww, wh, scale, _) = work_area(win).ok_or("无法读取窗口工作区")?;
    let position = win.outer_position().map_err(|error| error.to_string())?;
    let (x, y, w, h) = free_rect((wx, wy, ww, wh), scale,
        (position.x, position.y), (width, height));
    win.set_size(PhysicalSize::new(w, h)).map_err(|error| error.to_string())?;
    win.set_position(PhysicalPosition::new(x, y)).map_err(|error| error.to_string())
}

/// 中心缩放的位置计算：新左边界 = 旧左边界 − 宽度差的一半，再夹回工作区。
fn free_rect_centered(area: (f64, f64, f64, f64), scale: f64,
    position: (i32, i32), old_width: i32, size: (f64, f64)) -> (i32, i32, u32, u32) {
    let (wx, wy, ww, wh) = area;
    let left = (wx * scale).round() as i32;
    let top = (wy * scale).round() as i32;
    let right = ((wx + ww) * scale).round() as i32;
    let bottom = ((wy + wh) * scale).round() as i32;
    let width = ((size.0 * scale).round() as u32).max(1);
    let height = ((size.1 * scale).round() as u32).max(1);
    let x = position.0 + (old_width - width as i32) / 2;
    (x.clamp(left, (right - width as i32).max(left)),
     position.1.clamp(top, (bottom - height as i32).max(top)), width, height)
}

/// 解除停靠：恢复自由态尺寸，并从边缘挪开一点，避免立刻又被判定吸附
pub fn undock(win: &WebviewWindow) {
    let _ = win.set_size(LogicalSize::new(FREE_W, FREE_H));
    if let Some((wx, wy, ww, wh, scale, _)) = work_area(win) {
        if let Ok(pos) = win.outer_position() {
            let x = (pos.x as f64 / scale).clamp(wx + SNAP_THRESHOLD + 1.0, wx + ww - FREE_W);
            let y = (pos.y as f64 / scale).clamp(wy + SNAP_THRESHOLD + 1.0, wy + wh - FREE_H);
            let _ = win.set_position(LogicalPosition::new(x, y));
        }
    }
}

/// 结合可见胶囊轮廓与拖拽时的物理指针位置共同判定吸附。
///
/// Windows `SC_MOVE` 会把透明大舞台窗的顶边钳制在 `work_area.top` 以下，
/// 若自由胶囊或左右/底部停靠的胶囊在舞台内存在顶部偏移，仅靠 `rect` 会导致顶边无法吸附；
/// 补充指针距屏边判定后，只要指针到达任一屏幕边缘 <= 24px 即可稳定触发贴边。
fn snap_hint_with_cursor(
    area: (f64, f64, f64, f64),
    rect: (f64, f64, f64, f64),
    cursor: Option<(f64, f64)>,
) -> Option<SnapHint> {
    if let Some(hit) = snap_hint(area, rect) {
        return Some(hit);
    }
    let (cx, cy) = cursor?;
    snap_hint(area, (cx, cy, 0.0, 0.0))
}

pub fn hover_hint(win: &WebviewWindow) -> Option<SnapHint> {
    hover_hint_rect(win, None)
}

/// 按给定窗口内轮廓矩形（逻辑像素）计算吸附提示；`local_rect` 为 None 时按整窗外框判定（经典样式）。
/// 胶囊舞台窗口固定 520×680，必须用岛的实际可见轮廓判定贴边，否则透明边距会提前触发吸附。
pub fn hover_hint_rect(win: &WebviewWindow, local_rect: Option<(f64, f64, f64, f64)>) -> Option<SnapHint> {
    let (wx, wy, ww, wh, scale, _) = work_area(win)?;
    let pos = win.outer_position().ok()?;
    let size = win.outer_size().ok()?;
    let win_x = pos.x as f64 / scale;
    let win_y = pos.y as f64 / scale;
    let rect = match local_rect {
        Some((lx, ly, lw, lh)) if lw > 4.0 && lh > 4.0 => (win_x + lx, win_y + ly, lw, lh),
        _ => (win_x, win_y, size.width as f64 / scale, size.height as f64 / scale),
    };
    snap_hint_with_cursor((wx, wy, ww, wh), rect, current_cursor_logical(scale))
}

/// 舞台窗口在当前显示器工作区内的目标逻辑尺寸（小屏按工作区夹紧）。
pub fn stage_dimensions(area: (f64, f64, f64, f64)) -> (f64, f64) {
    (STAGE_W.min(area.2.max(240.0)), STAGE_H.min(area.3.max(240.0)))
}

/// 胶囊舞台窗口按指定边贴齐：靠边一侧零余量，沿边按 offset 居中。
pub fn apply_stage_dock(win: &WebviewWindow, edge: Edge, offset: f64) {
    let Some((x, y, width, height, scale, _)) = work_area(win) else { return };
    let (sw, sh) = stage_dimensions((x, y, width, height));
    let (px, py, pw, ph) = anchored_rect((x, y, width, height), scale, edge, offset, sw, sh);
    if let Err(error) = win.set_size(PhysicalSize::new(pw, ph))
        .and_then(|_| win.set_position(PhysicalPosition::new(px, py)))
    {
        eprintln!("[停靠·舞台] {} 落位失败: {error}", edge.as_str());
    }
}

/// 胶囊舞台窗口恢复持久化停靠状态（目标屏不在时回退主屏）。
pub fn restore_stage_dock(win: &WebviewWindow, state: &DockState) -> Option<String> {
    let edge = state.edge?;
    let monitors = win.available_monitors().ok()?;
    let target = state.monitor.as_deref()
        .and_then(|name| monitors.iter().find(|monitor| monitor.name().map(String::as_str) == Some(name)))
        .or_else(|| monitors.iter().find(|monitor| {
            win.primary_monitor().ok().flatten().as_ref().is_some_and(|primary| {
                primary.name() == monitor.name()
            })
        }))
        .or_else(|| monitors.first())?;
    let position = target.position();
    let size = target.size();
    let _ = win.set_position(PhysicalPosition::new(
        position.x + size.width as i32 / 2,
        position.y + size.height as i32 / 2,
    ));
    apply_stage_dock(win, edge, state.offset);
    win.current_monitor().ok().flatten().and_then(|monitor| monitor.name().cloned())
}

/// 胶囊舞台窗口切换为自由态固定尺寸，保持水平中心并确保舞台落在工作区内。
pub fn apply_stage_free(win: &WebviewWindow) -> Result<(f64, f64), String> {
    let (wx, wy, ww, wh, scale, _) = work_area(win).ok_or("无法读取灵动岛工作区")?;
    let (sw, sh) = stage_dimensions((wx, wy, ww, wh));
    let position = win.outer_position().map_err(|e| e.to_string())?;
    let old = win.outer_size().map_err(|e| e.to_string())?;
    let (x, y, w, h) = free_rect_centered((wx, wy, ww, wh), scale, (position.x, position.y), old.width as i32, (sw, sh));
    win.set_size(PhysicalSize::new(w, h)).map_err(|e| e.to_string())?;
    win.set_position(PhysicalPosition::new(x, y)).map_err(|e| e.to_string())?;
    Ok((sw, sh))
}

/// 胶囊舞台窗口首次安装 / 重置位置：置顶居中于主显示器工作区。
pub fn place_stage_free_top_center(win: &WebviewWindow) -> Result<(f64, f64), String> {
    if let Some(monitor) = win.primary_monitor().map_err(|e| e.to_string())? {
        let position = monitor.position();
        let size = monitor.size();
        let _ = win.set_position(PhysicalPosition::new(
            position.x + size.width as i32 / 2,
            position.y + size.height as i32 / 2,
        ));
    }
    let (wx, wy, ww, wh, scale, _) = work_area(win).ok_or("无法读取灵动岛工作区")?;
    let (sw, sh) = stage_dimensions((wx, wy, ww, wh));
    let pw = (sw * scale).round() as u32;
    let ph = (sh * scale).round() as u32;
    let left = (wx * scale).round() as i32;
    let top = (wy * scale).round() as i32;
    let width = (ww * scale).round() as i32;
    let x = left + (width - pw as i32).max(0) / 2;
    let y = top + (24.0 * scale).round() as i32;
    win.set_size(PhysicalSize::new(pw, ph)).map_err(|e| e.to_string())?;
    win.set_position(PhysicalPosition::new(x, y)).map_err(|e| e.to_string())?;
    Ok((sw, sh))
}

/// 胶囊舞台窗口解除停靠：保持舞台尺寸，从原停靠边向屏内轻推一段，避免立即重新吸附。
pub fn undock_stage(win: &WebviewWindow, prev_edge: Option<Edge>) {
    let Some((wx, wy, ww, wh, scale, _)) = work_area(win) else { return };
    let (sw, sh) = stage_dimensions((wx, wy, ww, wh));
    let pw = (sw * scale).round() as u32;
    let ph = (sh * scale).round() as u32;
    let _ = win.set_size(PhysicalSize::new(pw, ph));
    let Ok(pos) = win.outer_position() else { return };
    let nudge = ((SNAP_THRESHOLD + 24.0) * scale).round() as i32;
    let left = (wx * scale).round() as i32;
    let top = (wy * scale).round() as i32;
    let right = ((wx + ww) * scale).round() as i32;
    let bottom = ((wy + wh) * scale).round() as i32;
    let (nx, ny) = match prev_edge {
        Some(Edge::Top) => (pos.x, pos.y + nudge),
        Some(Edge::Bottom) => (pos.x, pos.y - nudge),
        Some(Edge::Left) => (pos.x + nudge, pos.y),
        Some(Edge::Right) => (pos.x - nudge, pos.y),
        None => (pos.x, pos.y),
    };
    let x = nx.clamp(left, (right - pw as i32).max(left));
    let y = ny.clamp(top, (bottom - ph as i32).max(top));
    let _ = win.set_position(PhysicalPosition::new(x, y));
}

/// 胶囊舞台窗口拖动松手：按可见轮廓判定吸附；未吸附时保持舞台位置并确保可见轮廓留在屏内。
pub fn snap_on_release_stage(win: &WebviewWindow, local_rect: Option<(f64, f64, f64, f64)>) -> Option<SnapResult> {
    if let Some(hint) = hover_hint_rect(win, local_rect) {
        apply_stage_dock(win, hint.edge, hint.offset);
        return Some(SnapResult { edge: Some(hint.edge), offset: hint.offset });
    }
    // 未吸附：确保可见轮廓留在工作区内，允许透明边距略出屏，避免胶囊离边缘还有一大截就撞墙。
    if let (Some((wx, wy, ww, wh, scale, _)), Ok(pos), Some((lx, ly, lw, lh))) = (work_area(win), win.outer_position(), local_rect) {
        let win_x = pos.x as f64 / scale;
        let win_y = pos.y as f64 / scale;
        let vx = (win_x + lx).clamp(wx + 8.0, (wx + ww - lw - 8.0).max(wx + 8.0));
        let vy = (win_y + ly).clamp(wy + 8.0, (wy + wh - lh - 8.0).max(wy + 8.0));
        let next_x = ((vx - lx) * scale).round() as i32;
        let next_y = ((vy - ly) * scale).round() as i32;
        if (next_x - pos.x).abs() > 1 || (next_y - pos.y).abs() > 1 {
            let _ = win.set_position(PhysicalPosition::new(next_x, next_y));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_drag_past_any_edge_still_snaps_on_final_position() {
        // 使用负坐标副屏和非零工作区起点，直接测试最终位置，不依赖中途命中提示。
        let area = (-1600.0, 40.0, 1600.0, 960.0);
        for overshoot in [25.0, 80.0, 400.0, 2000.0] {
            for (edge, rect) in [
                (Edge::Left, (-1600.0 - overshoot, 460.0, 400.0, 120.0)),
                (Edge::Right, (-400.0 + overshoot, 460.0, 400.0, 120.0)),
                (Edge::Top, (-1000.0, 40.0 - overshoot, 400.0, 120.0)),
                (Edge::Bottom, (-1000.0, 880.0 + overshoot, 400.0, 120.0)),
            ] {
                let hint = snap_hint(area, rect).expect("越过边缘仍应吸附");
                assert_eq!(hint.edge, edge);
                for scale in [1.0, 1.25, 1.5, 2.0] {
                    let (bw, bh) = if matches!(edge, Edge::Top | Edge::Bottom) { (120.0, 14.0) } else { (14.0, 120.0) };
                    let (x, y, w, h) = anchored_rect(area, scale, edge, hint.offset, bw, bh);
                    assert!(x >= (-1600.0 * scale) as i32 && x + w as i32 <= 0);
                    assert!(y >= (40.0 * scale) as i32 && y + h as i32 <= (1000.0 * scale) as i32);
                }
            }
        }
    }

    #[test]
    fn crossed_edge_wins_over_nearby_edge_and_inside_threshold_is_unchanged() {
        let area = (0.0, 0.0, 1600.0, 960.0);
        assert_eq!(snap_hint(area, (10.0, 930.0, 400.0, 120.0)).unwrap().edge, Edge::Bottom);
        assert_eq!(snap_hint(area, (-70.0, -130.0, 400.0, 120.0)).unwrap().edge, Edge::Top);
        assert!(snap_hint(area, (25.0, 300.0, 400.0, 120.0)).is_none());
        assert_eq!(snap_hint(area, (24.0, 300.0, 400.0, 120.0)).unwrap().edge, Edge::Left);
    }

    #[test]
    fn expanded_free_window_moves_inside_work_area_without_clipping() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let (x, y, w, h) = free_rect((-1600.0, 40.0, 1600.0, 960.0), scale,
                ((-200.0 * scale) as i32, (900.0 * scale) as i32), (428.0, 420.0));
            assert_eq!(w, (428.0 * scale).round() as u32);
            assert_eq!(h, (420.0 * scale).round() as u32);
            assert_eq!(x + w as i32, 0);
            assert_eq!(y + h as i32, (1000.0 * scale).round() as i32);
        }
    }

    #[test]
    fn four_edges_snap_to_center_within_threshold() {
        let area = (-1600.0, 40.0, 1600.0, 960.0);
        for (edge, rect, expected) in [
            (Edge::Top, (-980.0, 45.0, 400.0, 120.0), 800.0),
            (Edge::Bottom, (-980.0, 875.0, 400.0, 120.0), 800.0),
            (Edge::Left, (-1595.0, 480.0, 400.0, 120.0), 480.0),
            (Edge::Right, (-405.0, 480.0, 400.0, 120.0), 480.0),
        ] {
            let hint = snap_hint(area, rect).unwrap();
            assert_eq!(hint.edge, edge);
            assert!(hint.centered);
            assert_eq!(hint.offset, expected);
            assert_eq!(edge_center(edge, area.2, area.3), expected);
        }
    }

    #[test]
    fn center_hint_boundary_and_non_edge_drag() {
        let area = (0.0, 0.0, 1600.0, 960.0);
        let near = snap_hint(area, (624.0, 0.0, 400.0, 120.0)).unwrap();
        assert!(near.centered);
        assert_eq!(near.offset, 800.0);
        let away = snap_hint(area, (625.0, 0.0, 400.0, 120.0)).unwrap();
        assert!(!away.centered);
        assert_eq!(away.offset, 825.0);
        assert!(snap_hint(area, (600.0, 300.0, 400.0, 120.0)).is_none());
    }

    #[test]
    fn centered_resize_keeps_horizontal_center() {
        let area = (0.0, 0.0, 1920.0, 1080.0);
        // 246 → 380 宽：左边界左移 67，中心不动
        let (x, y, w, _h) = free_rect_centered(area, 1.0, (800, 100), 246, (380.0, 456.0));
        assert_eq!((x, y, w), (800 - 67, 100, 380));
        // 收回时反向
        let (x, _, w, _) = free_rect_centered(area, 1.0, (733, 100), 380, (246.0, 40.0));
        assert_eq!((x, w), (733 + 67, 246));
        // 贴左边界时夹回工作区，不跑出屏幕
        let (x, _, _, _) = free_rect_centered(area, 1.0, (0, 100), 246, (380.0, 456.0));
        assert_eq!(x, 0);
        // 高分屏按物理像素计算
        let (x, _, w, _) = free_rect_centered(area, 1.25, (1000, 200), 308, (380.0, 456.0));
        assert_eq!((x, w), (1000 - 83, 475));
    }

    #[test]
    fn centered_bar_has_balanced_margins_at_multiple_scales() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
                let horizontal = matches!(edge, Edge::Top | Edge::Bottom);
                let (w, h) = if horizontal { (120.0, 14.0) } else { (14.0, 120.0) };
                let (x, y, pw, ph) = anchored_rect((0.0, 40.0, 1600.0, 960.0), scale,
                    edge, edge_center(edge, 1600.0, 960.0), w, h);
                let error = if horizontal {
                    (x * 2 + pw as i32) as f64 - 1600.0 * scale
                } else {
                    (y * 2 + ph as i32) as f64 - 1040.0 * scale
                };
                assert!(error.abs() <= 1.0);
            }
        }
    }

    #[test]
    fn right_bar_stays_inside_at_125_percent() {
        let (x, _, w, _) = anchored_rect((0.0, 0.0, 1536.0, 816.0), 1.25,
            Edge::Right, 351.6, 14.0, 120.0);
        assert_eq!((x, w, x + w as i32), (1902, 18, 1920));
    }

    #[test]
    fn all_edges_keep_bar_and_peek_in_work_area() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
                for offset in [-1000.0, 351.6, 5000.0] {
                    for (w, h) in [(14.0, 120.0), (120.0, 14.0), (428.0, 129.0)] {
                        let (x, y, pw, ph) = anchored_rect((-1536.0, 0.0, 1536.0, 816.0),
                            scale, edge, offset, w, h);
                        assert!(x >= (-1536.0 * scale).round() as i32 && y >= 0);
                        assert!(x + pw as i32 <= 0);
                        assert!(y + ph as i32 <= (816.0 * scale).round() as i32);
                    }
                }
            }
        }
    }

    #[test]
    fn stage_dimensions_clamp_to_small_work_area() {
        assert_eq!(stage_dimensions((0.0, 0.0, 1920.0, 1040.0)), (STAGE_W, STAGE_H));
        assert_eq!(stage_dimensions((0.0, 0.0, 480.0, 600.0)), (480.0, 600.0));
    }

    #[test]
    fn stage_dock_anchor_flushes_to_all_four_edges_without_gap() {
        let area = (0.0, 0.0, 1920.0, 1040.0);
        let (sw, sh) = stage_dimensions(area);
        for scale in [1.0, 1.25, 1.5] {
            let (tx, ty, tw, _th) = anchored_rect(area, scale, Edge::Top, 960.0, sw, sh);
            assert_eq!(ty, 0);
            assert!(tx >= 0 && tx + tw as i32 <= (1920.0 * scale).round() as i32);
            let (_bx, by, _bw, bh) = anchored_rect(area, scale, Edge::Bottom, 960.0, sw, sh);
            assert_eq!(by + bh as i32, (1040.0 * scale).round() as i32);
            let (lx, _ly, _lw, _lh) = anchored_rect(area, scale, Edge::Left, 520.0, sw, sh);
            assert_eq!(lx, 0);
            let (rx, _ry, rw, _rh) = anchored_rect(area, scale, Edge::Right, 520.0, sw, sh);
            assert_eq!(rx + rw as i32, (1920.0 * scale).round() as i32);
        }
    }

    #[test]
    fn cursor_near_top_snaps_even_when_windows_clamps_stage_top_edge() {
        let area = (0.0, 0.0, 1920.0, 1040.0);
        // 模拟 Windows SC_MOVE 把透明舞台顶边钳在 y=0，导致胶囊轮廓停在 y=27.6（115% 缩放）或 y=320（从左侧停靠向上拖）
        let clamped_top_rect = (840.0, 27.6, 240.0, 40.0);
        assert!(snap_hint(area, clamped_top_rect).is_none());
        let top_hit = snap_hint_with_cursor(area, clamped_top_rect, Some((960.0, 10.0)))
            .expect("指针已到达顶部 10px 时应稳定吸附到顶边");
        assert_eq!(top_hit.edge, Edge::Top);
        assert!(top_hit.centered);

        // 从左侧停靠直接向上拖向顶边（胶囊轮廓在 y=320，指针已到 y=12）
        let from_left_rect = (120.0, 320.0, 240.0, 40.0);
        let top_from_left = snap_hint_with_cursor(area, from_left_rect, Some((420.0, 12.0)))
            .expect("从侧边向上拖至顶边应可吸附");
        assert_eq!(top_from_left.edge, Edge::Top);
        assert_eq!(top_from_left.offset, 420.0);

        // 胶囊和指针都在屏幕中央时绝不误吸附
        assert!(snap_hint_with_cursor(area, (700.0, 400.0, 240.0, 40.0), Some((820.0, 420.0))).is_none());
    }
}
