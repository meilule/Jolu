//! 主面板、启动窗口、协议唤醒与原生窗口事件响应。

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};

use tauri::{Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

use crate::app::island::{
    bot_orb, clones as island_clones, dock, island_dock, pointer as island_pointer, DockHintEvent,
};
use crate::app::state::{
    Cfg, MainIntent, MAIN, MAIN_INTENT, MAIN_PLACEMENT, MAIN_READY, STARTUP, STARTUP_ERROR,
    STARTUP_READY, STARTUP_REQUESTED,
};
use crate::app::{main_window, toast_link, tray};
use crate::{keep_awake, proxy, session_handoff, settings};

#[cfg(target_os = "windows")]
const MAIN_SUSPEND_DELAY: std::time::Duration = std::time::Duration::from_secs(20);

static MAIN_HIDDEN: AtomicBool = AtomicBool::new(false);
static MAIN_SUSPENDED: AtomicBool = AtomicBool::new(false);
static MAIN_SUSPEND_GEN: AtomicU64 = AtomicU64::new(0);
static SUSPEND_INHIBIT_COUNT: AtomicUsize = AtomicUsize::new(0);

#[cfg(target_os = "windows")]
mod webview2_suspend {
    use std::cell::Cell;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicU32, Ordering};

    use windows::core::{BOOL, GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface};

    const IID_ICOREWEBVIEW2_3: GUID = GUID::from_u128(0xa0d6df20_3b92_416d_aa0c_437a9c727857);
    const IID_TRY_SUSPEND_HANDLER: GUID = GUID::from_u128(0x00f206a7_9d17_4605_91f6_4e8e4de192e3);
    const SLOT_TRY_SUSPEND: usize = 68;
    const SLOT_RESUME: usize = 69;
    const E_NOINTERFACE: HRESULT = HRESULT(0x80004002_u32 as i32);
    const E_POINTER: HRESULT = HRESULT(0x80004003_u32 as i32);

    #[repr(C)]
    struct TrySuspendHandlerVtbl {
        base: IUnknown_Vtbl,
        invoke: unsafe extern "system" fn(*mut c_void, HRESULT, BOOL) -> HRESULT,
    }

    #[repr(C)]
    struct TrySuspendHandlerObj {
        vtbl: &'static TrySuspendHandlerVtbl,
        ref_count: AtomicU32,
        callback: Cell<Option<Box<dyn FnOnce(bool)>>>,
    }

    impl TrySuspendHandlerObj {
        const VTABLE: TrySuspendHandlerVtbl = TrySuspendHandlerVtbl {
            base: IUnknown_Vtbl {
                QueryInterface: Self::query_interface,
                AddRef: Self::add_ref,
                Release: Self::release,
            },
            invoke: Self::invoke,
        };

        fn into_raw(callback: impl FnOnce(bool) + 'static) -> *mut c_void {
            Box::into_raw(Box::new(Self {
                vtbl: &Self::VTABLE,
                ref_count: AtomicU32::new(1),
                callback: Cell::new(Some(Box::new(callback))),
            })) as *mut c_void
        }

        unsafe extern "system" fn query_interface(
            this: *mut c_void,
            iid: *const GUID,
            out: *mut *mut c_void,
        ) -> HRESULT {
            if out.is_null() {
                return E_POINTER;
            }
            if iid.is_null() || this.is_null() {
                unsafe { *out = std::ptr::null_mut() };
                return E_POINTER;
            }
            let requested = unsafe { *iid };
            if requested == IUnknown::IID || requested == IID_TRY_SUSPEND_HANDLER {
                unsafe {
                    Self::add_ref(this);
                    *out = this;
                }
                HRESULT(0)
            } else {
                unsafe { *out = std::ptr::null_mut() };
                E_NOINTERFACE
            }
        }

        unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
            let obj = unsafe { &*(this as *const Self) };
            obj.ref_count.fetch_add(1, Ordering::Relaxed) + 1
        }

        unsafe extern "system" fn release(this: *mut c_void) -> u32 {
            let prev = unsafe { &*(this as *const Self) }
                .ref_count
                .fetch_sub(1, Ordering::AcqRel);
            if prev == 1 {
                drop(unsafe { Box::from_raw(this as *mut Self) });
            }
            prev.saturating_sub(1)
        }

        unsafe extern "system" fn invoke(
            this: *mut c_void,
            errorcode: HRESULT,
            is_successful: BOOL,
        ) -> HRESULT {
            let obj = unsafe { &*(this as *const Self) };
            if let Some(cb) = obj.callback.take() {
                cb(errorcode.is_ok() && is_successful.as_bool());
            }
            HRESULT(0)
        }
    }

    fn query_webview2_3(webview: &tauri::webview::PlatformWebview) -> Option<IUnknown> {
        let controller = webview.controller();
        let core = unsafe { controller.CoreWebView2() }.ok()?;
        let unknown: &IUnknown = unsafe { &*((&core as *const _) as *const IUnknown) };
        let mut raw: *mut c_void = std::ptr::null_mut();
        let hr = unsafe {
            (unknown.vtable().QueryInterface)(unknown.as_raw(), &IID_ICOREWEBVIEW2_3, &mut raw)
        };
        if hr.is_ok() && !raw.is_null() {
            Some(unsafe { IUnknown::from_raw(raw) })
        } else {
            None
        }
    }

    pub(super) fn try_suspend(
        webview: &tauri::webview::PlatformWebview,
        on_done: impl FnOnce(bool) + 'static,
    ) {
        let controller = webview.controller();
        if unsafe { controller.SetIsVisible(false) }.is_err() {
            on_done(false);
            return;
        }
        let Some(wv3) = query_webview2_3(webview) else {
            let _ = unsafe { controller.SetIsVisible(true) };
            on_done(false);
            return;
        };
        let handler = TrySuspendHandlerObj::into_raw(on_done);
        let hr = unsafe {
            let vtbl = *(wv3.as_raw() as *const *const *const c_void);
            let try_suspend_fn: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT =
                std::mem::transmute(*vtbl.add(SLOT_TRY_SUSPEND));
            try_suspend_fn(wv3.as_raw(), handler)
        };
        if hr.is_err() {
            let _ = unsafe { controller.SetIsVisible(true) };
            if let Some(cb) = unsafe { &*(handler as *const TrySuspendHandlerObj) }
                .callback
                .take()
            {
                cb(false);
            }
        }
        unsafe {
            TrySuspendHandlerObj::release(handler);
        }
    }

    pub(super) fn resume(webview: &tauri::webview::PlatformWebview) {
        if let Some(wv3) = query_webview2_3(webview) {
            unsafe {
                let vtbl = *(wv3.as_raw() as *const *const *const c_void);
                let resume_fn: unsafe extern "system" fn(*mut c_void) -> HRESULT =
                    std::mem::transmute(*vtbl.add(SLOT_RESUME));
                let _ = resume_fn(wv3.as_raw());
            }
        }
        let _ = unsafe { webview.controller().SetIsVisible(true) };
    }

    pub(super) fn restore_visibility(webview: &tauri::webview::PlatformWebview) {
        let _ = unsafe { webview.controller().SetIsVisible(true) };
    }
}

#[cfg(any(target_os = "windows", test))]
fn should_attempt_suspend(expected_gen: u64) -> bool {
    MAIN_SUSPEND_GEN.load(Ordering::Acquire) == expected_gen
        && MAIN_HIDDEN.load(Ordering::Acquire)
        && MAIN_READY.load(Ordering::Acquire)
        && SUSPEND_INHIBIT_COUNT.load(Ordering::Acquire) == 0
}

#[cfg(target_os = "windows")]
fn schedule_main_suspend(app: &tauri::AppHandle) {
    let gen = MAIN_SUSPEND_GEN.fetch_add(1, Ordering::AcqRel) + 1;
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(MAIN_SUSPEND_DELAY).await;
        if !should_attempt_suspend(gen) {
            return;
        }
        let ui_app = handle.clone();
        let _ = handle.run_on_main_thread(move || {
            if !should_attempt_suspend(gen) {
                return;
            }
            let Some(window) = ui_app.get_webview_window(MAIN) else {
                return;
            };
            if window.is_visible().unwrap_or(true) {
                return;
            }
            let cb_app = ui_app.clone();
            let _ = window.with_webview(move |webview| {
                if !should_attempt_suspend(gen) {
                    return;
                }
                webview2_suspend::try_suspend(&webview, move |succeeded| {
                    if !succeeded {
                        if let Some(w) = cb_app.get_webview_window(MAIN) {
                            let _ = w.with_webview(|wv| webview2_suspend::restore_visibility(&wv));
                        }
                        return;
                    }
                    if !should_attempt_suspend(gen) {
                        resume_main_webview(&cb_app);
                        return;
                    }
                    MAIN_SUSPENDED.store(true, Ordering::Release);
                });
            });
        });
    });
}

#[cfg(not(target_os = "windows"))]
fn schedule_main_suspend(_app: &tauri::AppHandle) {}

#[cfg(target_os = "windows")]
fn resume_main_window(window: &WebviewWindow) {
    MAIN_SUSPENDED.store(false, Ordering::Release);
    let _ = window.with_webview(|webview| webview2_suspend::resume(&webview));
}

#[cfg(not(target_os = "windows"))]
fn resume_main_window(_window: &WebviewWindow) {
    MAIN_SUSPENDED.store(false, Ordering::Release);
}

fn resume_main_webview(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN) {
        resume_main_window(&window);
    } else {
        MAIN_SUSPENDED.store(false, Ordering::Release);
    }
}

fn on_main_hidden(app: &tauri::AppHandle) {
    MAIN_HIDDEN.store(true, Ordering::Release);
    if SUSPEND_INHIBIT_COUNT.load(Ordering::Acquire) == 0 {
        schedule_main_suspend(app);
    } else {
        MAIN_SUSPEND_GEN.fetch_add(1, Ordering::AcqRel);
    }
}

fn on_main_showing(window: Option<&WebviewWindow>) {
    let was_hidden = MAIN_HIDDEN.swap(false, Ordering::AcqRel);
    let was_suspended = MAIN_SUSPENDED.swap(false, Ordering::AcqRel);
    MAIN_SUSPEND_GEN.fetch_add(1, Ordering::AcqRel);
    if let Some(window) = window {
        if was_hidden || was_suspended {
            resume_main_window(window);
        }
    }
}

fn on_main_destroyed() {
    MAIN_HIDDEN.store(false, Ordering::Release);
    MAIN_SUSPENDED.store(false, Ordering::Release);
    MAIN_SUSPEND_GEN.fetch_add(1, Ordering::AcqRel);
    SUSPEND_INHIBIT_COUNT.store(0, Ordering::Release);
}

fn decrement_inhibit_count() -> usize {
    let mut current = SUSPEND_INHIBIT_COUNT.load(Ordering::Acquire);
    loop {
        if current == 0 {
            return 0;
        }
        match SUSPEND_INHIBIT_COUNT.compare_exchange_weak(
            current,
            current - 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(prev) => return prev,
            Err(observed) => current = observed,
        }
    }
}

pub(crate) fn apply_suspend_inhibit(app: &tauri::AppHandle, inhibit: bool) {
    if inhibit {
        SUSPEND_INHIBIT_COUNT.fetch_add(1, Ordering::AcqRel);
        MAIN_SUSPEND_GEN.fetch_add(1, Ordering::AcqRel);
        if MAIN_SUSPENDED.swap(false, Ordering::AcqRel) {
            resume_main_webview(app);
        }
    } else {
        let prev = decrement_inhibit_count();
        if prev <= 1 && MAIN_HIDDEN.load(Ordering::Acquire) && MAIN_READY.load(Ordering::Acquire) {
            schedule_main_suspend(app);
        }
    }
}

pub(crate) fn persist_main_placement(app: &tauri::AppHandle, placement: main_window::Placement) {
    if !placement.valid() {
        return;
    }
    app.state::<Cfg>()
        .0
        .update(|settings| settings.main_window = Some(placement));
}

static PENDING_PLACEMENT_MS: AtomicI64 = AtomicI64::new(0);

fn schedule_persist_placement(window: &tauri::Window, placement: main_window::Placement) {
    let now = chrono::Utc::now().timestamp_millis();
    PENDING_PLACEMENT_MS.store(now, Ordering::Release);
    let handle = window.app_handle().clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(800)).await;
        if PENDING_PLACEMENT_MS.load(Ordering::Acquire) != now {
            return;
        }
        let _ = tauri::async_runtime::spawn_blocking(move || {
            persist_main_placement(&handle, placement);
        })
        .await;
    });
}

fn record_main_window_event(window: &tauri::Window, event: &WindowEvent) {
    if !MAIN_READY.load(Ordering::Acquire) {
        return;
    }
    let placement = {
        let Ok(mut current) = MAIN_PLACEMENT.lock() else {
            return;
        };
        let Some(placement) = current.as_mut() else {
            return;
        };
        let mut next = placement.clone();
        match event {
            WindowEvent::Moved(position) => {
                next.x = position.x;
                next.y = position.y;
            }
            WindowEvent::Resized(size) => {
                next.width = size.width;
                next.height = size.height;
            }
            WindowEvent::CloseRequested { .. } => {}
            _ => return,
        }
        if !next.valid() {
            return;
        }
        *placement = next.clone();
        next
    };
    if matches!(event, WindowEvent::Moved(_) | WindowEvent::Resized(_)) {
        schedule_persist_placement(window, placement.clone());
    }
    if matches!(event, WindowEvent::CloseRequested { .. }) {
        persist_main_placement(window.app_handle(), placement);
    }
}

pub(crate) fn show_startup(app: &tauri::AppHandle) -> tauri::Result<()> {
    let window = if let Some(window) = app.get_webview_window(STARTUP) {
        window
    } else {
        let cfg = app.try_state::<Cfg>().map(|c| c.0.get());
        let theme = cfg
            .as_ref()
            .map(|c| c.theme.as_str())
            .filter(|t| matches!(*t, "light" | "dark" | "system"))
            .unwrap_or("system");
        let lang = cfg
            .as_ref()
            .map(|c| crate::settings::resolve_language(&c.language))
            .unwrap_or("zh-CN");
        let url = format!("startup.html?theme={theme}&lang={lang}");
        let (width, height) = startup_size(app);
        WebviewWindowBuilder::new(app, STARTUP, WebviewUrl::App(url.into()))
            .title(if lang == "en" { "Jolu · Starting" } else { "Jolu · 启动中" })
            .inner_size(width, height)
            .resizable(false)
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .skip_taskbar(true)
            .center()
            .build()?
    };
    window.show()?;
    let _ = window.set_focus();
    Ok(())
}

fn startup_size_for_monitor(monitor: Option<tauri::Monitor>) -> (f64, f64) {
    let scale = monitor
        .map(|monitor| {
            let factor = monitor.scale_factor();
            let area = monitor.work_area().size;
            fit_scale(area.width as f64 / factor, area.height as f64 / factor)
        })
        .unwrap_or(1.0);
    (1280.0 * scale, 720.0 * scale)
}

fn startup_size(app: &tauri::AppHandle) -> (f64, f64) {
    startup_size_for_monitor(app.primary_monitor().ok().flatten())
}

pub(crate) fn default_main_size(app: &tauri::AppHandle) -> (f64, f64) {
    let (width, height) = startup_size(app);
    (width.max(900.0), height.max(600.0))
}

pub(crate) fn reset_main_window_size(app: &tauri::AppHandle) -> Result<(u32, u32), String> {
    let window = app.get_webview_window(MAIN).ok_or("找不到主面板")?;
    if window.is_maximized().unwrap_or(false) {
        let _ = window.unmaximize();
    }
    let monitor = window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| app.primary_monitor().ok().flatten());
    let (raw_w, raw_h) = startup_size_for_monitor(monitor);
    let (width, height) = (raw_w.max(900.0).round(), raw_h.max(600.0).round());
    window
        .set_size(tauri::LogicalSize::new(width, height))
        .map_err(|error| format!("重置主窗口尺寸失败：{error}"))?;
    let _ = window.center();
    PENDING_PLACEMENT_MS.store(0, Ordering::Release);
    let captured = main_window::capture(&window);
    if let Ok(mut placement) = MAIN_PLACEMENT.lock() {
        *placement = captured;
    }
    if let Some(cfg) = app.try_state::<Cfg>() {
        let _ = cfg.0.try_update(|settings| {
            settings.main_window = None;
        });
    }
    Ok((width as u32, height as u32))
}

fn fit_scale(width: f64, height: f64) -> f64 {
    (width * 0.9 / 1280.0)
        .min(height * 0.9 / 720.0)
        .clamp(0.4, 1.0)
}

pub(crate) fn report_startup_error(app: &tauri::AppHandle, error: String) {
    eprintln!("[启动] {error}");
    if let Ok(mut current) = STARTUP_ERROR.lock() {
        *current = Some(error.clone());
    }
    if STARTUP_REQUESTED.load(Ordering::Acquire) {
        let _ = show_startup(app);
        let _ = app.emit(crate::events::STARTUP_ERROR, error);
    }
}

pub(crate) fn link_intent(app: &tauri::AppHandle, target: toast_link::LinkTarget) -> MainIntent {
    match target {
        toast_link::LinkTarget::Task(task_id) => MainIntent::Automation { task_id },
        toast_link::LinkTarget::Connection(connection_id) => {
            MainIntent::Providers { connection_id }
        }
        toast_link::LinkTarget::Main => MainIntent::Overview {
            settings: app
                .try_state::<Cfg>()
                .map(|cfg| cfg.0.get())
                .unwrap_or_default(),
        },
    }
}

pub(crate) fn activate_with_link(app: &tauri::AppHandle, target: toast_link::LinkTarget) {
    if STARTUP_READY.load(Ordering::Acquire) {
        let intent = link_intent(app, target);
        show_main_with_intent(app, intent);
        return;
    }
    let intent = link_intent(app, target);
    if let Ok(mut pending) = MAIN_INTENT.lock() {
        *pending = Some(intent);
    }
    STARTUP_REQUESTED.store(true, Ordering::Release);
    if let Err(error) = show_startup(app) {
        eprintln!("[启动] 无法显示启动窗口: {error}");
    }
}

pub(crate) fn activate_existing_instance(app: &tauri::AppHandle) {
    STARTUP_REQUESTED.store(true, Ordering::Release);
    if STARTUP_READY.load(Ordering::Acquire) {
        let settings = app
            .try_state::<Cfg>()
            .map(|cfg| cfg.0.get())
            .unwrap_or_default();
        show_main_with_intent(app, MainIntent::Overview { settings });
    } else if let Err(error) = show_startup(app) {
        eprintln!("[启动] 无法显示启动窗口: {error}");
    }
}

/// 界面缩放只作用于 `main` 窗口（D-21）；灵动岛、菜单等窗口各自独立，保持原大小。
pub(crate) fn apply_main_zoom(window: &WebviewWindow, zoom: u16) -> Result<(), String> {
    window.set_zoom(f64::from(zoom) / 100.0).map_err(|error| {
        eprintln!("[窗口] 设置主面板缩放失败: {error}");
        error.to_string()
    })
}

pub(crate) fn show_main(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN) {
        if MAIN_READY.load(Ordering::Acquire) {
            on_main_showing(Some(&window));
            let _ = window.show();
            let _ = window.unminimize();
            let _ = window.set_focus();
        } else {
            on_main_showing(None);
            let _ = show_startup(app);
        }
        return;
    }
    on_main_showing(None);
    MAIN_READY.store(false, Ordering::Release);
    if let Err(error) = show_startup(app) {
        eprintln!("[启动] 无法显示启动窗口: {error}");
    }
    let (width, height) = default_main_size(app);
    let window = WebviewWindowBuilder::new(app, MAIN, WebviewUrl::App("index.html".into()))
        .title("Jolu")
        .inner_size(width, height)
        .min_inner_size(900.0, 600.0)
        .decorations(false)
        .visible(false)
        .center()
        .build();
    match window {
        Ok(window) => {
            let _ = window.set_icon(tray::icon::taskbar(window.scale_factor().unwrap_or(1.0)));
            if let Some(cfg) = app.try_state::<Cfg>() {
                let _ = apply_main_zoom(&window, settings::normalize_zoom(cfg.0.get().main_zoom));
            }
            if let Some(saved) = app.try_state::<Cfg>().and_then(|cfg| cfg.0.get().main_window) {
                if let Err(error) = main_window::restore(&window, &saved) {
                    eprintln!("[窗口] 恢复主面板位置失败: {error}");
                }
            }
        }
        Err(error) => report_startup_error(app, format!("创建主面板失败：{error}")),
    }
}

pub(crate) fn show_main_with_intent(app: &tauri::AppHandle, intent: MainIntent) {
    if let Ok(mut pending) = MAIN_INTENT.lock() {
        *pending = Some(intent);
    }
    show_main(app);
    let _ = app.emit(crate::events::MAIN_INTENT, ());
}

pub(crate) fn handle_window_event(window: &tauri::Window, event: &WindowEvent) {
    if window.label() == MAIN {
        record_main_window_event(window, event);
        if let WindowEvent::ScaleFactorChanged { scale_factor, .. } = event {
            let _ = window.set_icon(tray::icon::taskbar(*scale_factor));
        }
        if let WindowEvent::Focused(true) = event {
            on_main_showing(window.app_handle().get_webview_window(MAIN).as_ref());
        }
        if let WindowEvent::Destroyed = event {
            on_main_destroyed();
        }
        if let WindowEvent::CloseRequested { api, .. } = event {
            if MAIN_READY.load(Ordering::Acquire) {
                api.prevent_close();
                if let Err(error) = window.hide() {
                    eprintln!("[窗口] 隐藏主面板失败: {error}");
                } else {
                    on_main_hidden(window.app_handle());
                }
                return;
            }
        }
    }
    let label = window.label();
    if island_clones::is_island_label(label) || bot_orb::is_bot_orb_label(label) {
        match event {
            WindowEvent::Moved(position) => {
                island_pointer::on_window_moved(window, position.x, position.y);
            }
            WindowEvent::Resized(_) => {
                island_pointer::on_window_resized_or_scaled(window, None);
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                island_pointer::on_window_resized_or_scaled(window, Some(*scale_factor));
            }
            WindowEvent::Destroyed => {
                island_pointer::clear_hit_region(label);
                island_pointer::clear_window_geometry(label);
            }
            _ => {}
        }
    }
    if island_clones::is_island_label(label) {
        if let WindowEvent::Focused(false) = event {
            let id = island_clones::id_from_label(label).flatten();
            let _ = window.app_handle().emit(crate::events::ISLAND_BLUR, id);
        }
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            if let Err(error) = window.hide() {
                eprintln!("[窗口] 隐藏灵动岛失败: {error}");
            } else {
                island_pointer::set_window_visible(label, false);
            }
            return;
        }
    }
    if island_clones::is_island_label(window.label())
        && matches!(
            event,
            WindowEvent::Moved(_) | WindowEvent::ScaleFactorChanged { .. }
        )
    {
        static PENDING: LazyLock<Mutex<HashSet<String>>> =
            LazyLock::new(|| Mutex::new(HashSet::new()));
        let label = window.label().to_string();
        let queued = PENDING
            .lock()
            .map(|mut set| set.insert(label.clone()))
            .unwrap_or(false);
        if queued {
            let app = window.app_handle().clone();
            let scale_changed = matches!(event, WindowEvent::ScaleFactorChanged { .. });
            tauri::async_runtime::spawn_blocking(move || {
                if let (Some(webview), Some(store)) =
                    (app.get_webview_window(&label), app.try_state::<Cfg>())
                {
                    let id = island_clones::id_from_label(&label).flatten();
                    let cfg = store.0.get();
                    let dock_state = island_dock(&cfg, id.as_deref());
                    let is_capsule = cfg.island_style == "capsule";
                    if dock::DRAGGING.load(Ordering::Relaxed) {
                        let hint = if cfg.dock_enabled {
                            if is_capsule {
                                dock::hover_hint_rect(
                                    &webview,
                                    island_pointer::primary_contour(&label),
                                )
                            } else {
                                dock::hover_hint(&webview)
                            }
                        } else {
                            None
                        };
                        let _ = app.emit(
                            crate::events::DOCK_HINT,
                            DockHintEvent {
                                island: id.clone(),
                                hint,
                            },
                        );
                    } else if dock_state.edge.is_some()
                        && (scale_changed
                            || !dock::monitor_exists(&webview, dock_state.monitor.as_deref()))
                    {
                        let restored = if is_capsule {
                            dock::restore_stage_dock(&webview, &dock_state)
                        } else {
                            dock::restore_dock(&webview, &dock_state)
                        };
                        if let Some(monitor) = restored {
                            store.0.update(|settings| {
                                island_clones::set_dock(
                                    settings,
                                    id.as_deref(),
                                    dock::DockState {
                                        monitor: Some(monitor),
                                        ..dock_state.clone()
                                    },
                                );
                            });
                            crate::events::settings_changed(&app);
                        }
                    }
                }
                if let Ok(mut set) = PENDING.lock() {
                    set.remove(&label);
                }
            });
        }
    }
}

pub(crate) fn handle_run_exit(app: &tauri::AppHandle) {
    // 深测 C2：先结束自动化执行器进程树，避免 Jolu 退出后 AI 仍在改项目
    crate::automation::shutdown_runs(app);
    if let Ok(placement) = MAIN_PLACEMENT.lock() {
        if let Some(placement) = placement.clone() {
            persist_main_placement(app, placement);
        }
    }
    proxy::shutdown_and_restore(app);
    keep_awake::shutdown();
    session_handoff::shutdown();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_board_size_on_large_screens_and_shrinks_on_small_ones() {
        assert_eq!(fit_scale(1920.0, 1040.0), 1.0);
        let scale = fit_scale(1366.0, 728.0);
        assert!(scale < 1.0 && 720.0 * scale <= 728.0 * 0.9 + 0.01);
    }

    #[test]
    fn suspend_guard_tracks_inhibit_and_hidden_generation() {
        MAIN_READY.store(true, Ordering::Release);
        MAIN_HIDDEN.store(false, Ordering::Release);
        MAIN_SUSPENDED.store(false, Ordering::Release);
        SUSPEND_INHIBIT_COUNT.store(0, Ordering::Release);
        let gen = MAIN_SUSPEND_GEN.fetch_add(1, Ordering::AcqRel) + 1;
        assert!(!should_attempt_suspend(gen), "未隐藏不可挂起");

        MAIN_HIDDEN.store(true, Ordering::Release);
        assert!(should_attempt_suspend(gen));

        SUSPEND_INHIBIT_COUNT.store(1, Ordering::Release);
        assert!(!should_attempt_suspend(gen), "有前端长任务阻塞时不可挂起");

        SUSPEND_INHIBIT_COUNT.store(0, Ordering::Release);
        assert!(should_attempt_suspend(gen));
        assert!(!should_attempt_suspend(gen + 1), "过期代数不可挂起");

        // 额外释放不会下溢
        assert_eq!(decrement_inhibit_count(), 0);
        assert_eq!(SUSPEND_INHIBIT_COUNT.load(Ordering::Acquire), 0);

        SUSPEND_INHIBIT_COUNT.store(2, Ordering::Release);
        assert_eq!(decrement_inhibit_count(), 2);
        assert_eq!(SUSPEND_INHIBIT_COUNT.load(Ordering::Acquire), 1);
        assert_eq!(decrement_inhibit_count(), 1);
        assert_eq!(SUSPEND_INHIBIT_COUNT.load(Ordering::Acquire), 0);

        MAIN_HIDDEN.store(false, Ordering::Release);
        MAIN_READY.store(false, Ordering::Release);
    }
}
