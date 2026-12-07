//! 自绘菜单使用独立、按需创建的 WebView；不占用灵动岛的内容窗口。
use std::sync::Mutex;
use tauri::{Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};

const LABEL: &str = "context-menu";
static ANCHOR: Mutex<Option<(f64, f64)>> = Mutex::new(None);
/// 本次菜单所属的灵动岛分身 id；None 表示本体或托盘。位置与分身操作据此定位目标岛。
static TARGET: Mutex<Option<String>> = Mutex::new(None);
static SOURCE: Mutex<MenuSource> = Mutex::new(MenuSource {
    island: false,
    clone: None,
    active: false,
});

/// Windows 自动隐藏任务栏弹起时的典型高度（48px）加 4px 呼吸留白。
const AUTOHIDE_TASKBAR_MARGIN: f64 = 52.0;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct MenuSource {
    island: bool,
    clone: Option<String>,
    active: bool,
}

fn fit_position(x: f64, y: f64, width: f64, height: f64, area: (f64, f64, f64, f64)) -> (f64, f64) {
    let (left, top, w, h) = area;
    (x.clamp(left, (left + w - width).max(left)), y.clamp(top, (top + h - height).max(top)))
}

/// 推算实际可用工作区（物理像素）：开启自动隐藏任务栏时，系统 `work_area` 与整屏边界重合，
/// 在托盘右键触发且光标位于屏底/屏顶时预留任务栏高度，防止弹起的任务栏遮住底部「退出 Jolu」。
fn effective_work_area(
    monitor: (f64, f64, f64, f64),
    work: (f64, f64, f64, f64),
    cursor_y: f64,
    island: bool,
    scale: f64,
) -> (f64, f64, f64, f64) {
    if island {
        return work;
    }
    let (m_left, m_top, _m_w, m_h) = monitor;
    let (w_left, mut w_top, w_w, mut w_h) = work;
    let edge_tol = 16.0 * scale;
    let probe_band = 80.0 * scale;
    let reserve = AUTOHIDE_TASKBAR_MARGIN * scale;
    let m_bottom = m_top + m_h;
    let w_bottom = w_top + w_h;
    if (m_bottom - w_bottom).abs() < edge_tol && cursor_y >= m_bottom - probe_band && w_h > reserve + 120.0 * scale {
        w_h -= reserve;
    } else if (w_top - m_top).abs() < edge_tol && cursor_y <= m_top + probe_band && w_h > reserve + 120.0 * scale {
        w_top += reserve;
        w_h -= reserve;
    }
    let _ = m_left;
    (w_left, w_top, w_w, w_h)
}

/// 构建右键菜单窗口（隐藏状态）。首次构建要拉起一个 WebView，耗时明显——
/// 调用方应在应用启动后用 [`prewarm`] 提前建好，右键时才能立刻显示。
fn build_window(app: &tauri::AppHandle, island: bool, clone: Option<&str>) -> Result<tauri::WebviewWindow, String> {
    let query = clone.map(|id| format!("&clone={id}")).unwrap_or_default();
    let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App(format!("index.html?window=menu&source={}{query}", if island { "island" } else { "tray" }).into()))
        .title("Jolu Menu").inner_size(292.0, 460.0)
        .decorations(false).transparent(true).shadow(false).resizable(false)
        .skip_taskbar(true).always_on_top(true).visible(false).focused(false)
        .build().map_err(|e| e.to_string())?;
    let handle = window.clone();
    let focused_once = std::sync::atomic::AtomicBool::new(false);
    window.on_window_event(move |event| {
        if matches!(event, tauri::WindowEvent::Focused(true)) {
            focused_once.store(true, std::sync::atomic::Ordering::Relaxed);
        } else if matches!(event, tauri::WindowEvent::Focused(false))
            && focused_once.load(std::sync::atomic::Ordering::Relaxed)
        {
            // 只隐藏不销毁：保留 WebView 供下次右键立即复用（销毁后重建要几百毫秒）
            let _ = handle.hide();
        }
    });
    Ok(window)
}

/// 预建右键菜单窗口：应用启动后调用，把首次右键的 WebView 构建耗时挪到空闲期。
/// 默认按 `tray` 形态预热，避免冷启动期间事件未就绪时误显灵动岛菜单而缺少「退出 Jolu」。
pub fn prewarm(app: &tauri::AppHandle) {
    if crate::validation::isolated() {
        return;
    }
    if app.get_webview_window(LABEL).is_some() {
        return;
    }
    if let Err(error) = build_window(app, false, None) {
        eprintln!("[菜单] 预建右键菜单窗口失败（不影响使用，右键时按需创建）：{error}");
    }
}

pub fn open(app: &tauri::AppHandle, island: bool, clone: Option<String>) -> Result<(), String> {
    let cursor = app.cursor_position().map_err(|e| e.to_string())?;
    *ANCHOR.lock().map_err(|e| e.to_string())? = Some((cursor.x, cursor.y));
    let clone = if island { clone } else { None };
    *TARGET.lock().map_err(|e| e.to_string())? = clone.clone();
    let source = MenuSource {
        island,
        clone: clone.clone(),
        active: true,
    };
    *SOURCE.lock().map_err(|e| e.to_string())? = source.clone();
    if let Some(window) = app.get_webview_window(LABEL) {
        window.emit(crate::events::MENU_REOPEN, source).map_err(|e| e.to_string())?;
        // 前端切回根菜单并完成布局后再更新尺寸，避免先撑大再收缩。
        return Ok(());
    }
    let _window = build_window(app, island, clone.as_deref())?;
    // 前端应用布局后由 menu_show 显示，避免空白闪烁与提前失焦。
    Ok(())
}

/// 关闭菜单：只隐藏窗口，保留 WebView 供下次右键立即复用。
pub fn menu_close(app: tauri::AppHandle) {
    if let Ok(mut source) = SOURCE.lock() {
        source.active = false;
    }
    if let Some(window) = app.get_webview_window(LABEL) { let _ = window.hide(); }
}

pub fn menu_source() -> MenuSource {
    SOURCE.lock().map(|guard| guard.clone()).unwrap_or(MenuSource {
        island: false,
        clone: None,
        active: false,
    })
}

pub fn menu_refreshing() -> bool { crate::TRAY_REFRESHING.load(std::sync::atomic::Ordering::Relaxed) }

// 根菜单与侧边子菜单共用稳定画布，悬浮时不移动或缩放窗口。
#[derive(serde::Serialize)]
pub struct MenuLayout {
    root_x: f64,
    root_y: f64,
    root_width: f64,
    sub_width: f64,
    side: &'static str,
    max_root_height: f64,
}

fn menu_layout(
    x: f64,
    y: f64,
    root_height: f64,
    w: f64,
    h: f64,
    prefer_above: bool,
) -> (f64, f64, f64, f64, MenuLayout) {
    let root_width = 268.0_f64.min(((w - 18.0) / 2.0).max(1.0));
    let sub_width = 300.0_f64.min((w - root_width - 18.0).max(1.0));
    let width = (root_width + sub_width + 18.0).min(w);
    let height = 620.0_f64.max(root_height + 12.0).min(h);
    let clamped_root_height = root_height.min((height - 12.0).max(1.0));
    let mut root_left = x.clamp(6.0, (w - root_width - 6.0).max(6.0));
    let side = if root_left + root_width + sub_width + 12.0 <= w { "right" } else { "left" };
    if side == "left" { root_left = root_left.max(sub_width + 12.0); }
    let desired_top = if prefer_above && y > h * 0.5 {
        y - clamped_root_height - 8.0
    } else if !prefer_above && y + clamped_root_height + 6.0 > h && y - clamped_root_height - 8.0 >= 6.0 {
        y - clamped_root_height - 8.0
    } else {
        y
    };
    let root_top = desired_top.clamp(6.0, (h - clamped_root_height - 6.0).max(6.0));
    let canvas_left = if side == "right" { root_left - 6.0 } else { root_left - sub_width - 12.0 };
    let (_, canvas_top) = fit_position(canvas_left, root_top - 6.0, width, height, (0.0, 0.0, w, h));
    let root_y = root_top - canvas_top;
    let max_root_height = (height - root_y - 6.0).max(1.0);
    (canvas_left, canvas_top, width, height, MenuLayout {
        root_x: root_left - canvas_left,
        root_y,
        root_width,
        sub_width,
        side,
        max_root_height,
    })
}

pub fn menu_fit(app: tauri::AppHandle, root_height: f64) -> Result<MenuLayout, String> {
    if !root_height.is_finite() || !(40.0..=2000.0).contains(&root_height) {
        return Err("菜单尺寸无效".into());
    }
    let window = app.get_webview_window(LABEL).ok_or("菜单已关闭")?;
    let (x, y) = ANCHOR.lock().map_err(|e| e.to_string())?.ok_or("缺少菜单位置")?;
    let source = menu_source();
    let monitor = app.monitor_from_point(x, y).map_err(|e| e.to_string())?
        .or(app.primary_monitor().map_err(|e| e.to_string())?).ok_or("找不到显示器")?;
    let m_pos = monitor.position();
    let m_size = monitor.size();
    let area = monitor.work_area();
    let scale = monitor.scale_factor();
    let (left, top, work_w, work_h) = effective_work_area(
        (f64::from(m_pos.x), f64::from(m_pos.y), f64::from(m_size.width), f64::from(m_size.height)),
        (f64::from(area.position.x), f64::from(area.position.y), f64::from(area.size.width), f64::from(area.size.height)),
        y,
        source.island,
        scale,
    );
    let (px, py, width, height, layout) = menu_layout(
        (x - left) / scale,
        (y - top) / scale,
        root_height,
        work_w / scale,
        work_h / scale,
        !source.island,
    );
    let prev_scale = window.scale_factor().unwrap_or(scale);
    let target_pos = PhysicalPosition::new((left + px * scale).round() as i32, (top + py * scale).round() as i32);
    let target_size = PhysicalSize::new((width * scale).ceil() as u32, (height * scale).ceil() as u32);
    window.set_position(target_pos).map_err(|e| e.to_string())?;
    window.set_size(target_size).map_err(|e| e.to_string())?;
    // 跨不同 DPI 屏幕迁移时，Windows 可能在 WM_DPICHANGED 中回弹窗口尺寸，再校正一次。
    if (prev_scale - scale).abs() > 0.01 {
        let _ = window.set_position(target_pos);
        let _ = window.set_size(target_size);
    }
    Ok(layout)
}

pub fn menu_show(app: tauri::AppHandle) -> Result<(), String> {
    let window = app.get_webview_window(LABEL).ok_or("菜单已关闭")?;
    window.show().map_err(|e| e.to_string())?;
    window.set_focus().map_err(|e| e.to_string())
}

pub async fn menu_action(app: tauri::AppHandle, id: String) -> Result<(), String> {
    if !matches!(id.as_str(), "open_main" | "refresh" | "toggle_island" | "dnd" | "topmost" | "reset_layout" | "about" | "open_source_settings" | "pos_free" | "pos_top" | "pos_bottom" | "pos_left" | "pos_right" | "clone_create" | "clone_destroy" | "clone_promote" | "quit") {
        return Err("不支持的菜单操作".into());
    }
    let target = TARGET.lock().map_err(|e| e.to_string())?.clone();
    // 操作先在后端接收，再销毁菜单，避免前端关闭后丢失 IPC；失败时菜单留下显示原因。
    super::handle_tray_menu(&app, &id, target.as_deref())?;
    menu_close(app);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{effective_work_area, fit_position, menu_layout};
    #[test]
    fn submenu_canvas_fits_edges_and_keeps_root_at_cursor() {
        for (w, h) in [(1920.0, 1040.0), (1280.0, 720.0), (512.0, 400.0)] {
            for (x, y) in [(0.0, 0.0), (w - 1.0, 0.0), (0.0, h - 1.0), (w - 1.0, h - 1.0), (w / 2.0, h / 2.0)] {
                for prefer_above in [false, true] {
                    let (left, top, width, height, layout) = menu_layout(x, y, 160.0, w, h, prefer_above);
                    assert!(left >= 0.0 && left + width <= w);
                    assert!(top >= 0.0 && top + height <= h);
                    assert!(layout.root_x >= 6.0 && layout.root_x + layout.root_width <= width - 6.0);
                    assert!(layout.root_y >= 6.0 && layout.root_y + 160.0 <= height - 6.0);
                    assert!(layout.root_y + layout.max_root_height <= height - 5.9);
                    let sub_x = if layout.side == "left" { layout.root_x - layout.sub_width - 6.0 } else { layout.root_x + layout.root_width + 6.0 };
                    assert!(sub_x >= 6.0 && sub_x + layout.sub_width <= width - 6.0);
                }
            }
        }
        let (x, y, _, _, layout) = menu_layout(100.0, 200.0, 160.0, 1920.0, 1040.0, false);
        assert_eq!((x + layout.root_x, y + layout.root_y), (100.0, 200.0));
        assert_eq!(layout.side, "right");
        assert_eq!(menu_layout(1919.0, 900.0, 160.0, 1920.0, 1040.0, false).4.side, "left");
    }
    #[test]
    fn tray_menu_opens_above_overflow_cursor_and_never_clips_bottom() {
        // 模拟 Windows 11 托盘溢出面板（光标在工作区底部上方 100px）：菜单底边应停在光标上方，避免被溢出面板遮住
        let (_, top, _, height, layout) = menu_layout(1820.0, 932.0, 428.0, 1920.0, 1032.0, true);
        let root_bottom = top + layout.root_y + 428.0;
        assert!(root_bottom <= 932.0 - 7.9, "托盘菜单底边应位于溢出光标上方：{root_bottom}");
        assert!(layout.root_y + layout.max_root_height <= height - 5.9);

        // 模拟 1920x1080 @ 200% 缩放（逻辑工作区高 492，菜单高 428）与更矮 380px 屏
        let (_, top_small, _, h_small, layout_small) = menu_layout(920.0, 370.0, 428.0, 960.0, 380.0, true);
        assert_eq!(top_small, 0.0);
        assert_eq!(h_small, 380.0);
        assert!(layout_small.root_y >= 6.0);
        assert!((layout_small.max_root_height - (380.0 - layout_small.root_y - 6.0)).abs() < 0.01);
    }
    #[test]
    fn reserves_space_when_autohide_taskbar_matches_monitor_bottom() {
        // 自动隐藏任务栏开启时 work_area 等于整屏 1920x1080（scale 1.5），底部托盘右键应自动上移 52*1.5 = 78px
        let (_, top, _, h) = effective_work_area(
            (0.0, 0.0, 1920.0, 1080.0),
            (0.0, 0.0, 1920.0, 1080.0),
            1060.0,
            false,
            1.5,
        );
        assert_eq!(top, 0.0);
        assert_eq!(h, 1080.0 - 78.0);
        // 正常常驻任务栏已从 work_area 扣除 72px，不再二次扣除
        let (_, _, _, h_normal) = effective_work_area(
            (0.0, 0.0, 1920.0, 1080.0),
            (0.0, 0.0, 1920.0, 1008.0),
            1060.0,
            false,
            1.5,
        );
        assert_eq!(h_normal, 1008.0);
        // 灵动岛自身右键不受托盘任务栏预留影响
        let (_, _, _, h_island) = effective_work_area(
            (0.0, 0.0, 1920.0, 1080.0),
            (0.0, 0.0, 1920.0, 1080.0),
            1060.0,
            true,
            1.5,
        );
        assert_eq!(h_island, 1080.0);
    }
    #[test]
    fn fits_all_edges_negative_monitors_and_scaled_windows() {
        let area = (-1920.0, -100.0, 1920.0, 1040.0);
        for (x, y) in [(-1920.0, -100.0), (-1.0, -100.0), (-1920.0, 939.0), (-1.0, 939.0)] {
            let (x, y) = fit_position(x, y, 365.0, 487.5, area);
            assert!(x >= -1920.0 && x + 365.0 <= 0.0);
            assert!(y >= -100.0 && y + 487.5 <= 940.0);
        }
        assert_eq!(fit_position(100.0, 100.0, 300.0, 400.0, (0.0, 0.0, 200.0, 200.0)), (0.0, 0.0));
    }
}
