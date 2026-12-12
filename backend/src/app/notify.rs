//! 操作通知（画板 94 / D-10）：前台卡片与后台系统通知共用任务和余额提醒规则。
//!
//! - 只在 Rust 端发通知，前端没有通知权限；Windows 没有运行时通知权限，画板上的「引导入口」不做。
//! - 免打扰期间一律不弹；任务通知按「额度恢复与任务继续」「任务完成与失败」两个开关分别判断。
//! - 「需要处理」和「等待超时」归入失败类通知；任务已取消的收尾不通知。
//! - 使用 notification 2.7 的桌面点击回调（2.6 首次引入），任务正文点击通过 MainIntent 打开任务详情。
//!   回调必须在发送通知前注册；仅支持应用仍在运行时，完全退出后的系统通知不会冷启动应用。
//! - 开发模式下 Windows 通知显示 PowerShell 的名字和图标（插件只给安装版设置 AppUserModelID），属已知限制。

use std::collections::HashMap;
use std::sync::{atomic::{AtomicU64, Ordering}, LazyLock, Mutex};

use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;

use crate::settings::Settings;

#[derive(Debug, Clone, PartialEq)]
pub enum TaskNotice {
    Resumed,
    Completed,
    Failed { reason: String },
}

/// 失败原因在通知正文里最多保留的字数
const REASON_LIMIT: usize = 60;
/// 通知附带的任务 ID；余额通知使用独立的连接 ID 定位账号。
const TASK_KEY: &str = "task_id";
const CONNECTION_KEY: &str = "connection_id";

#[derive(Clone, serde::Serialize)]
pub struct AppNotice {
    id: u64,
    #[serde(flatten)]
    body: NoticeBody,
}

#[derive(Clone, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum NoticeBody {
    Balance { connection_id: String, connection_name: String, platform: String, remaining: f64, currency: String, threshold: f64 },
    Task { task_id: i64, state: &'static str, platform: String, task_name: String, reason: Option<String> },
    /// 额度主动提醒（P2-2）：`alert` = low（将尽）/ expired（登录失效）/ failed（连续查询失败）
    Quota { connection_id: String, connection_name: String, platform: String, alert: &'static str, detail: String },
    /// 费用预算提醒（P2）：全局或单连接触及预警线 / 上限
    Budget { scope_key: String, title: String, detail: String },
}

static NEXT_NOTICE: AtomicU64 = AtomicU64::new(1);
static PENDING_NOTICES: LazyLock<Mutex<Vec<AppNotice>>> = LazyLock::new(|| Mutex::new(Vec::new()));

fn clicked_connection_id(action: &tauri_plugin_notification::ActionPerformed) -> Option<String> {
    if action.action_id() != "tap" { return None; }
    action.notification()?.extra().get(CONNECTION_KEY)?.as_str()
        .filter(|id| !id.is_empty() && id.len() <= 128 && !id.chars().any(char::is_control)).map(str::to_owned)
}

fn clicked_task_id(action: &tauri_plugin_notification::ActionPerformed) -> Option<i64> {
    if action.action_id() != "tap" { return None; }
    action.notification()?.extra().get(TASK_KEY)?.as_i64().filter(|id| *id > 0)
}

/// setup 中注册一次，早于自动化调度启动；窗口操作交回主线程。
pub fn register_click_handler(app: &AppHandle) -> tauri_plugin_notification::Result<()> {
    let handle = app.clone();
    app.notification().on_action(move |action| {
        let intent = if let Some(task_id) = clicked_task_id(action) { crate::MainIntent::Automation { task_id } }
            else if let Some(connection_id) = clicked_connection_id(action) { crate::MainIntent::Providers { connection_id } }
            else { return };
        let target = handle.clone();
        if let Err(error) = handle.run_on_main_thread(move || {
            crate::show_main_with_intent(&target, intent);
        }) {
            eprintln!("[通知] 打开对应页面失败：{error}");
        }
    })
}

/// 遮蔽失败原因里可能带出的凭证：直接用会话交接的共享规则（`handoff_facts::redact`），两处口径一致
pub fn mask_secrets(text: &str) -> String {
    crate::handoff_facts::redact(text)
}

/// 失败原因合并成一行、遮蔽凭证，超过 60 字截断并以「…」结尾
fn short_reason(reason: &str) -> String {
    let line = mask_secrets(&reason.split_whitespace().collect::<Vec<_>>().join(" "));
    if line.chars().count() <= REASON_LIMIT { return line; }
    format!("{}…", line.chars().take(REASON_LIMIT).collect::<String>())
}

pub fn task_message_lang(kind: &TaskNotice, platform: &str, task_name: &str, en: bool) -> (String, String) {
    match kind {
        TaskNotice::Resumed => {
            if en {
                ("Task Resumed".into(), format!("{platform} quota recovered. \"{task_name}\" is continuing in the original session."))
            } else {
                ("任务已继续".into(), format!("{platform} 额度已恢复，「{task_name}」正在原会话中继续。"))
            }
        }
        TaskNotice::Completed => {
            if en {
                ("Task Completed".into(), format!("\"{task_name}\" has finished running."))
            } else {
                ("任务已完成".into(), format!("「{task_name}」已运行完成。"))
            }
        }
        TaskNotice::Failed { reason } => {
            if en {
                ("Task Failed".into(), format!("\"{task_name}\": {}", short_reason(reason)))
            } else {
                ("任务失败".into(), format!("「{task_name}」：{}", short_reason(reason)))
            }
        }
    }
}

#[cfg(test)]
pub fn task_message(kind: &TaskNotice, platform: &str, task_name: &str) -> (String, String) {
    task_message_lang(kind, platform, task_name, false)
}

/// 免打扰时一律不弹；恢复通知看「额度恢复与任务继续」，完成与失败看「任务完成与失败」
pub fn should_notify(settings: &Settings, kind: &TaskNotice) -> bool {
    if settings.dnd { return false; }
    match kind {
        TaskNotice::Resumed => settings.notify_task_resumed,
        TaskNotice::Completed | TaskNotice::Failed { .. } => settings.notify_task_finished,
    }
}

/// 只在从阈值以上（或第一次读到）跌到阈值以下时为 true；等于阈值不算低于
pub fn balance_crossed(prev_remaining: Option<f64>, now_remaining: f64, threshold: f64) -> bool {
    now_remaining < threshold && prev_remaining.is_none_or(|prev| prev >= threshold)
}

/// 上次读到的余额，按连接记在内存里；连同当时的阈值与币种，阈值改了就按第一次读到处理
type BalanceMemory = HashMap<String, (f64, f64, String)>;

/// 是否该弹低余额提醒，并记下这次读到的余额。
/// 未开启提醒时忘掉上次余额；币种与阈值币种不同时不比较、不记录；
/// 免打扰期间照常记录（这次跌破算已经发生过），只是不弹，结束后也不补弹
pub fn balance_alert(memory: &mut BalanceMemory, settings: &Settings, connection_id: &str, remaining: f64, currency: &str) -> bool {
    let Some(threshold) = settings.balance_alert_threshold else {
        memory.remove(connection_id);
        return false;
    };
    let currency = currency.trim().to_ascii_uppercase();
    if currency != settings.balance_alert_currency || !remaining.is_finite() { return false; }
    let prev = memory.get(connection_id)
        .filter(|(_, at, unit)| *at == threshold && *unit == currency)
        .map(|(value, ..)| *value);
    let crossed = balance_crossed(prev, remaining, threshold);
    memory.insert(connection_id.to_string(), (remaining, threshold, currency));
    crossed && !settings.dnd
}

pub fn balance_message_lang(connection_name: &str, remaining: f64, currency: &str, en: bool) -> (String, String) {
    let unit = currency.trim().to_ascii_uppercase();
    if en {
        ("Low Balance".into(), format!("{connection_name} has {remaining:.2} {unit} left, below alert threshold."))
    } else {
        ("余额偏低".into(), format!("{connection_name}剩余 {remaining:.2} {unit}，低于提醒阈值。"))
    }
}

#[cfg(test)]
pub fn balance_message(connection_name: &str, remaining: f64, currency: &str) -> (String, String) {
    balance_message_lang(connection_name, remaining, currency, false)
}

/// Windows 实际发送与点击监听在插件后台线程进行；这里只能记录通知准备阶段返回的错误。
pub(crate) fn show(app: &AppHandle, title: String, body: String, task_id: Option<i64>) {
    // 安装版走协议激活的提示框：进了通知中心或 Jolu 已退出时点它也能打开对应页面（4.6）
    let target = task_id.map_or(crate::toast_link::LinkTarget::Main, crate::toast_link::LinkTarget::Task);
    if crate::toast_link::show(&app.config().identifier, &title, &body, &target) { return; }
    let mut builder = app.notification().builder().title(title).body(body);
    if let Some(id) = task_id { builder = builder.extra(TASK_KEY, id); }
    if let Err(error) = builder.show() { eprintln!("[通知] 发送失败：{error}"); }
}

pub fn notify_task(app: &AppHandle, task_id: i64, kind: TaskNotice, platform: &str, task_name: &str) {
    let Some(cfg) = app.try_state::<crate::Cfg>() else { return };
    if !should_notify(&cfg.0.get(), &kind) { return; }
    let (state, reason) = match kind {
        TaskNotice::Resumed => ("resumed", None),
        TaskNotice::Completed => ("completed", None),
        TaskNotice::Failed { reason } => ("failed", Some(short_reason(&reason))),
    };
    dispatch(app, NoticeBody::Task { task_id, state, platform: platform.into(), task_name: mask_secrets(task_name), reason });
}

fn allowed(settings: &Settings, notice: &AppNotice) -> bool {
    if settings.dnd { return false; }
    match &notice.body {
        NoticeBody::Balance { threshold, currency, .. } => settings.balance_alert_threshold == Some(*threshold) && settings.balance_alert_currency == *currency,
        NoticeBody::Task { state, .. } => if *state == "resumed" { settings.notify_task_resumed } else { settings.notify_task_finished },
        NoticeBody::Quota { .. } => settings.notify_quota_alerts,
        NoticeBody::Budget { .. } => true,
    }
}

/// 只允许主窗口读取，不广播金额；订阅建立后补读启动期间先到达的提醒。
pub fn take_app_notices(app: AppHandle, window: tauri::WebviewWindow) -> Result<Vec<AppNotice>, String> {
    if window.label() != crate::MAIN { return Err("仅主窗口可读取操作通知".into()); }
    let settings = app.state::<crate::Cfg>().0.get();
    let mut pending = PENDING_NOTICES.lock().map_err(|_| "通知队列暂不可用")?;
    Ok(pending.drain(..).filter(|notice| allowed(&settings, notice)).collect())
}

fn app_is_english(app: &AppHandle) -> bool {
    app.try_state::<crate::Cfg>()
        .is_some_and(|c| crate::settings::is_english(&c.0.get().language))
}

fn native_notice(app: &AppHandle, notice: &AppNotice) {
    let en = app_is_english(app);
    match &notice.body {
        NoticeBody::Balance { connection_id, connection_name, remaining, currency, .. } => {
            let (title, body) = balance_message_lang(connection_name, *remaining, currency, en);
            let target = crate::toast_link::LinkTarget::Connection(connection_id.clone());
            if crate::toast_link::show(&app.config().identifier, &title, &body, &target) { return; }
            if let Err(error) = app.notification().builder().title(title).body(body).extra(CONNECTION_KEY, connection_id.clone()).show() {
                eprintln!("[通知] 发送失败：{error}");
            }
        }
        NoticeBody::Quota { connection_id, connection_name, alert, detail, .. } => {
            let (title, body) = quota_message_lang(alert, connection_name, detail, en);
            let target = crate::toast_link::LinkTarget::Connection(connection_id.clone());
            if crate::toast_link::show(&app.config().identifier, &title, &body, &target) { return; }
            if let Err(error) = app.notification().builder().title(title).body(body).extra(CONNECTION_KEY, connection_id.clone()).show() {
                eprintln!("[通知] 发送失败：{error}");
            }
        }
        NoticeBody::Task { task_id, state, reason, platform, task_name } => {
            let kind = match *state { "resumed" => TaskNotice::Resumed, "completed" => TaskNotice::Completed, _ => TaskNotice::Failed { reason: reason.clone().unwrap_or_default() } };
            let (title, body) = task_message_lang(&kind, platform, task_name, en);
            show(app, title, body, Some(*task_id));
        }
        NoticeBody::Budget { title, detail, .. } => {
            show(app, title.clone(), detail.clone(), None);
        }
    }
}

fn deliver(foreground: bool, in_app: impl FnOnce() -> bool, native: impl FnOnce()) {
    if !foreground || !in_app() { native(); }
}

/// 所有提醒（前台卡片与系统通知）发出前的统一闸门：免打扰与各类开关（深测 H3：额度提醒
/// 以前不经过这里，系统通知无视免打扰和「额度提醒」开关）。余额、任务、预算在进来之前
/// 已按同样规则过滤，这里再过一遍结果不变；读不到设置时不发，与它们原来的处理一致
fn dispatch_allowed(settings: Option<&Settings>, notice: &AppNotice) -> bool {
    settings.is_some_and(|settings| allowed(settings, notice))
}

fn dispatch(app: &AppHandle, body: NoticeBody) {
    let notice = AppNotice { id: NEXT_NOTICE.fetch_add(1, Ordering::Relaxed), body };
    let settings = app.try_state::<crate::Cfg>().map(|cfg| cfg.0.get());
    if !dispatch_allowed(settings.as_ref(), &notice) { return; }
    let foreground = crate::MAIN_READY.load(Ordering::Acquire) && app.get_webview_window(crate::MAIN)
        .is_some_and(|window| window.is_visible().unwrap_or(false) && window.is_focused().unwrap_or(false) && !window.is_minimized().unwrap_or(true));
    deliver(foreground, || {
        if let Ok(mut pending) = PENDING_NOTICES.lock() { pending.push(notice.clone()); } else { return false; }
        // 不持队列锁调用窗口接口，避免与主窗口读取互相等待。
        if app.emit_to(crate::MAIN, crate::events::APP_NOTICE, ()).is_ok() { return true; }
        if let Ok(mut pending) = PENDING_NOTICES.lock() { pending.retain(|item| item.id != notice.id); }
        false
    }, || native_notice(app, &notice));
}

static BALANCES: LazyLock<Mutex<BalanceMemory>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// 余额刷新后调用：跌破阈值时提醒一次（重启后第一次读到低于阈值会再提醒一次）
pub fn check_balance(app: &AppHandle, connection_id: &str, connection_name: &str, platform: &str, remaining: f64, currency: &str) {
    let Some(cfg) = app.try_state::<crate::Cfg>() else { return };
    let settings = cfg.0.get();
    let alert = {
        let mut memory = BALANCES.lock().unwrap_or_else(|p| p.into_inner());
        balance_alert(&mut memory, &settings, connection_id, remaining, currency)
    };
    if !alert { return; }
    let Some(threshold) = settings.balance_alert_threshold else { return };
    dispatch(app, NoticeBody::Balance { connection_id: connection_id.into(), connection_name: mask_secrets(connection_name), platform: platform.into(), remaining, currency: currency.trim().to_ascii_uppercase(), threshold });
}

/* ─────────────────────────── 额度主动提醒（P2-2） ─────────────────────────── */

/// 已用比例到这里算「将尽」（剩余 20%）
pub const QUOTA_LOW_PERCENT: f64 = 80.0;
/// 同一账号同一种提醒的最短间隔
pub const QUOTA_REPEAT_MS: i64 = 24 * 60 * 60 * 1000;
/// 连续失败几次才提醒（单次网络抖动不打扰）
pub const QUOTA_FAILURES: u32 = 2;

/// 一次额度查询结果要不要提醒：(种类, 说明)。只看官方口径：网关观测值（Observed）、
/// 能力不支持、被限流都不提醒；失败只在连续 [`QUOTA_FAILURES`] 次后提醒。
fn english_window_name(key: &str, window_name: &str) -> String {
    match (key, window_name.trim()) {
        ("5h", _) | (_, "5 小时") => "5h".into(),
        ("7d", _) | (_, "周额度" | "7 天") => "Weekly".into(),
        (_, "月额度") => "Monthly".into(),
        (_, "当日额度" | "每日额度") => "Daily".into(),
        (_, "总额度") => "Total".into(),
        (_, "本期订阅额度") => "Plan Quota".into(),
        (_, name) => {
            if let Some(rest) = name.strip_suffix("小时").map(str::trim).filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || c == '.')) {
                return format!("{rest}h");
            }
            if let Some(rest) = name.strip_suffix('天').map(str::trim).filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || c == '.')) {
                return format!("{rest}d");
            }
            if !name.is_empty() && name.is_ascii() {
                name.to_string()
            } else if !key.is_empty() {
                key.to_string()
            } else {
                "Quota".into()
            }
        }
    }
}

pub fn quota_alert_lang(state: &crate::quota::QuotaState, failures: u32, en: bool) -> Option<(&'static str, String)> {
    use crate::quota::QuotaState;
    match state {
        QuotaState::Ok { windows, .. } => windows
            .iter()
            .filter_map(|window| window.used_percent.map(|used| (window, used)))
            .filter(|(_, used)| *used >= QUOTA_LOW_PERCENT)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(window, used)| {
                let pct = (100.0 - used).max(0.0).round();
                let detail = if en {
                    let name = english_window_name(&window.key, &window.window_name);
                    format!("{name}: {pct}% left")
                } else {
                    format!("{}剩余 {pct}%", window.window_name)
                };
                ("low", detail)
            }),
        QuotaState::Unauthorized { .. } => Some((
            "expired",
            if en { "Session expired; quota updates paused" } else { "登录已失效，额度停止更新" }.into(),
        )),
        QuotaState::Failed { reason } if failures >= QUOTA_FAILURES => Some(("failed", short_reason(reason))),
        _ => None,
    }
}

#[cfg(test)]
pub fn quota_alert(state: &crate::quota::QuotaState, failures: u32) -> Option<(&'static str, String)> {
    quota_alert_lang(state, failures, false)
}

pub fn quota_message_lang(alert: &str, connection_name: &str, detail: &str, en: bool) -> (String, String) {
    let title = match (alert, en) {
        ("low", true) => "Quota Running Low",
        ("low", false) => "额度快用完了",
        ("expired", true) => "Account Re-login Required",
        ("expired", false) => "账号需要重新登录",
        (_, true) => "Quota Check Failed Repeatedly",
        (_, false) => "额度查询连续失败",
    };
    let body = if en { format!("{connection_name}: {detail}") } else { format!("{connection_name}：{detail}") };
    (title.into(), body)
}

/// 每个账号：上次提醒（种类, 时间）与连续失败次数
#[derive(Default, Clone, Debug, PartialEq)]
pub struct QuotaMemory {
    pub last: Option<(&'static str, i64)>,
    pub failures: u32,
}

/// 记一次查询结果，返回这次要发的提醒。种类变了立即提醒；同一种 24 小时内不重复；恢复正常后清掉记录。
pub fn quota_should_alert_lang(memory: &mut QuotaMemory, state: &crate::quota::QuotaState, now_ms: i64, en: bool) -> Option<(&'static str, String)> {
    use crate::quota::QuotaState;
    match state {
        QuotaState::Failed { .. } => memory.failures = memory.failures.saturating_add(1),
        QuotaState::Ok { .. } | QuotaState::Unauthorized { .. } => memory.failures = 0,
        _ => {}
    }
    let Some((kind, detail)) = quota_alert_lang(state, memory.failures, en) else {
        // 查询成功且没到阈值：恢复正常，下次再跌破时重新提醒
        if matches!(state, QuotaState::Ok { .. }) {
            memory.last = None;
        }
        return None;
    };
    let repeat = memory.last.is_some_and(|(last, at)| last == kind && now_ms - at < QUOTA_REPEAT_MS);
    if repeat {
        return None;
    }
    memory.last = Some((kind, now_ms));
    Some((kind, detail))
}

#[cfg(test)]
pub fn quota_should_alert(memory: &mut QuotaMemory, state: &crate::quota::QuotaState, now_ms: i64) -> Option<(&'static str, String)> {
    quota_should_alert_lang(memory, state, now_ms, false)
}

static QUOTAS: LazyLock<Mutex<HashMap<String, QuotaMemory>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// 额度查询结束后调用（lib.rs 的 finish_quota_query）
pub fn check_quota(app: &AppHandle, connection_id: &str, connection_name: &str, platform: &str, state: &crate::quota::QuotaState) {
    let en = app_is_english(app);
    let alert = {
        let mut map = QUOTAS.lock().unwrap_or_else(|p| p.into_inner());
        let memory = map.entry(connection_id.to_string()).or_default();
        quota_should_alert_lang(memory, state, chrono::Utc::now().timestamp_millis(), en)
    };
    let Some((alert, detail)) = alert else { return };
    dispatch(app, NoticeBody::Quota {
        connection_id: connection_id.into(),
        connection_name: mask_secrets(connection_name),
        platform: platform.into(),
        alert,
        detail: mask_secrets(&detail),
    });
}

static BUDGET_ALERTS: LazyLock<Mutex<HashMap<String, i64>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn budget_notices(status: &crate::pricing::budget::BudgetStatus, en: bool) -> Vec<(String, String, String)> {
    let mut pending: Vec<(String, String, String)> = Vec::new();
    if status.global_enabled {
        if status.global_exceeded {
            let (used, lim) = match (status.global_monthly_limit, status.global_daily_limit) {
                (Some(m), _) if status.global_month_spend >= m => (status.global_month_spend, m),
                (_, Some(d)) => (status.global_today_spend, d),
                _ => (status.global_month_spend, 0.0),
            };
            pending.push((
                "global:exceeded".into(),
                if en { "Global Actual Spend Budget Exceeded" } else { "全局实付预算已超限" }.into(),
                if en {
                    format!("Used ${used:.2} / Limit ${lim:.2} (paid API only)")
                } else {
                    format!("已用 ${used:.2} / 上限 ${lim:.2}（仅实付 API）")
                },
            ));
        } else if status.global_warned {
            pending.push((
                "global:warn".into(),
                if en {
                    format!("Global Actual Spend Near {}% Warning", status.warn_percent)
                } else {
                    format!("全局实付预算接近 {}% 预警线", status.warn_percent)
                },
                if en {
                    format!("Used ${:.2} this month; monitor paid API usage", status.global_month_spend)
                } else {
                    format!("本月已用 ${:.2}，请留意实付 API 消耗", status.global_month_spend)
                },
            ));
        }
    }

    for row in &status.connections {
        let name = mask_secrets(&row.name);
        if row.exceeded {
            pending.push((
                format!("conn:{}:exceeded", row.connection_id),
                if en { format!("Connection \"{name}\" Budget Limit Reached") } else { format!("连接「{name}」已达预算上限") },
                if en {
                    format!("Today ${:.2} · Month ${:.2}", row.today_spend, row.month_spend)
                } else {
                    format!("今日 ${:.2} · 本月 ${:.2}", row.today_spend, row.month_spend)
                },
            ));
        } else if row.warned {
            pending.push((
                format!("conn:{}:warn", row.connection_id),
                if en { format!("Connection \"{name}\" Near Budget Warning") } else { format!("连接「{name}」接近预算预警线") },
                if en {
                    format!("Today ${:.2} · Month ${:.2}", row.today_spend, row.month_spend)
                } else {
                    format!("今日 ${:.2} · 本月 ${:.2}", row.today_spend, row.month_spend)
                },
            ));
        }
    }
    pending
}

/// 检查全局与单连接预算，触及预警线或上限时按 24 小时冷却提醒一次（免打扰期间不弹）。
pub fn check_budgets(app: &AppHandle, status: &crate::pricing::budget::BudgetStatus) {
    let Some(cfg) = app.try_state::<crate::Cfg>() else { return };
    let settings = cfg.0.get();
    if settings.dnd {
        return;
    }
    let en = crate::settings::is_english(&settings.language);
    let now = chrono::Utc::now().timestamp_millis();
    let pending = budget_notices(status, en);

    let mut fired = Vec::new();
    {
        let mut map = BUDGET_ALERTS.lock().unwrap_or_else(|p| p.into_inner());
        for item in pending {
            let recent = map.get(&item.0).is_some_and(|at| now - *at < QUOTA_REPEAT_MS);
            if !recent {
                map.insert(item.0.clone(), now);
                fired.push(item);
            }
        }
    }
    for (scope_key, title, detail) in fired {
        dispatch(app, NoticeBody::Budget { scope_key, title, detail });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(used: f64) -> crate::quota::QuotaWindow {
        crate::quota::QuotaWindow { key: "5h".into(), window_name: "5 小时".into(), used_percent: Some(used), amount_text: None, remaining_text: None, resets_at: None }
    }

    fn quota_notice() -> AppNotice {
        AppNotice { id: 1, body: NoticeBody::Quota { connection_id: "c".into(), connection_name: "账号".into(), platform: "claude".into(), alert: "low", detail: "5 小时剩余 5%".into() } }
    }

    /// 深测 H3：额度提醒（系统通知）以前不经过 allowed()，无视免打扰与「额度提醒」开关
    #[test]
    fn quota_notices_respect_dnd_and_the_quota_switch() {
        let mut settings = Settings::default();
        settings.notify_quota_alerts = true;
        settings.dnd = false;
        assert!(dispatch_allowed(Some(&settings), &quota_notice()));
        settings.dnd = true;
        assert!(!dispatch_allowed(Some(&settings), &quota_notice()), "免打扰期间不弹");
        settings.dnd = false;
        settings.notify_quota_alerts = false;
        assert!(!dispatch_allowed(Some(&settings), &quota_notice()), "关了「额度提醒」不弹");
        assert!(!dispatch_allowed(None, &quota_notice()), "读不到设置时不发（与任务、余额、预算一致）");
    }

    /// 统一闸门不改变余额、任务、预算原有的放行结果：它们在进 dispatch 前已经按同样规则过滤
    #[test]
    fn dispatch_gate_keeps_balance_task_and_budget_semantics() {
        let mut settings = Settings::default();
        settings.dnd = false;
        settings.notify_task_finished = true;
        settings.notify_task_resumed = false;
        settings.balance_alert_threshold = Some(5.0);
        settings.balance_alert_currency = "USD".into();
        let task = |state: &'static str| AppNotice { id: 2, body: NoticeBody::Task { task_id: 1, state, platform: "Codex".into(), task_name: "t".into(), reason: None } };
        assert!(dispatch_allowed(Some(&settings), &task("completed")));
        assert!(dispatch_allowed(Some(&settings), &task("failed")));
        assert!(!dispatch_allowed(Some(&settings), &task("resumed")));
        assert_eq!(dispatch_allowed(Some(&settings), &task("resumed")), should_notify(&settings, &TaskNotice::Resumed), "与 notify_task 的 should_notify 一致");
        let balance = AppNotice { id: 3, body: NoticeBody::Balance { connection_id: "c".into(), connection_name: "n".into(), platform: "p".into(), remaining: 1.0, currency: "USD".into(), threshold: 5.0 } };
        assert!(dispatch_allowed(Some(&settings), &balance), "check_balance 发出的提醒阈值、币种都来自当前设置");
        let budget = AppNotice { id: 4, body: NoticeBody::Budget { scope_key: "global:warn".into(), title: "t".into(), detail: "d".into() } };
        assert!(dispatch_allowed(Some(&settings), &budget));
        settings.dnd = true;
        for notice in [task("completed"), balance, budget] {
            assert!(!dispatch_allowed(Some(&settings), &notice), "免打扰一律不弹");
        }
    }

    #[test]
    fn quota_alerts_fire_once_per_kind_and_rearm_after_recovery() {
        use crate::quota::QuotaState;
        let ok = |used: f64| QuotaState::Ok { windows: vec![window(used)], plan: None, account: None };
        let mut memory = QuotaMemory::default();
        assert_eq!(quota_should_alert(&mut memory, &ok(50.0), 0), None);
        assert_eq!(quota_should_alert(&mut memory, &ok(85.0), 1).map(|a| a.0), Some("low"));
        assert_eq!(quota_should_alert(&mut memory, &ok(90.0), 2), None, "24 小时内同一种不重复");
        assert_eq!(quota_should_alert(&mut memory, &ok(95.0), 2 + QUOTA_REPEAT_MS).map(|a| a.1), Some("5 小时剩余 5%".into()), "过了 24 小时仍将尽再提醒一次");
        assert_eq!(quota_should_alert(&mut memory, &ok(10.0), 3 + QUOTA_REPEAT_MS), None);
        assert_eq!(quota_should_alert(&mut memory, &ok(81.0), 4 + QUOTA_REPEAT_MS).map(|a| a.0), Some("low"), "恢复后再跌破立即提醒");
        let expired = QuotaState::Unauthorized { reason: "x".into() };
        assert_eq!(quota_should_alert(&mut memory, &expired, 5 + QUOTA_REPEAT_MS).map(|a| a.0), Some("expired"), "种类变了立即提醒");
    }

    #[test]
    fn quota_failures_need_two_in_a_row_and_observed_never_alerts() {
        use crate::quota::QuotaState;
        let failed = QuotaState::Failed { reason: "网络超时".into() };
        let mut memory = QuotaMemory::default();
        assert_eq!(quota_should_alert(&mut memory, &failed, 0), None, "单次失败不打扰");
        assert_eq!(quota_should_alert(&mut memory, &failed, 1).map(|a| a.0), Some("failed"));
        let observed = QuotaState::Observed { windows: vec![window(99.0)], observed_at_ms: 0, reason: "x".into() };
        assert_eq!(quota_alert(&observed, 0), None, "网关观测值不是官方口径，不提醒");
    }
    #[test]
    fn delivery_uses_one_channel_and_falls_back_on_in_app_failure() {
        use std::cell::Cell;
        for (foreground, accepted, expected_in_app, expected_native) in [(true, true, 1, 0), (true, false, 1, 1), (false, true, 0, 1)] {
            let in_app = Cell::new(0);
            let native = Cell::new(0);
            deliver(foreground, || { in_app.set(in_app.get()+1); accepted }, || native.set(native.get()+1));
            assert_eq!((in_app.get(), native.get()), (expected_in_app, expected_native));
        }
    }
    #[test]
    fn balance_click_accepts_only_a_valid_connection_target() {
        let action = |kind: &str, extra: serde_json::Value| serde_json::from_value::<tauri_plugin_notification::ActionPerformed>(serde_json::json!({"actionId":kind,"notification":{"id":1,"extra":extra}})).unwrap();
        assert_eq!(clicked_connection_id(&action("tap", serde_json::json!({"connection_id":"synthetic-api"}))).as_deref(), Some("synthetic-api"));
        for extra in [serde_json::json!({}), serde_json::json!({"connection_id":""}), serde_json::json!({"connection_id":12}), serde_json::json!({"connection_id":"bad\nvalue"})] {
            assert!(clicked_connection_id(&action("tap", extra)).is_none());
        }
        assert!(clicked_connection_id(&action("dismiss", serde_json::json!({"connection_id":"synthetic-api"}))).is_none());
    }
    #[test]
    fn pending_notice_respects_current_settings_and_has_no_credentials() {
        let balance = AppNotice { id:1, body: NoticeBody::Balance { connection_id:"synthetic-api".into(), connection_name:"开发连接".into(), platform:"claude".into(), remaining:8.5, currency:"USD".into(), threshold:10.0 } };
        let mut s = settings(); s.balance_alert_threshold=Some(10.0); s.balance_alert_currency="USD".into();
        assert!(allowed(&s,&balance));
        s.dnd=true; assert!(!allowed(&s,&balance)); s.dnd=false;
        s.balance_alert_threshold=Some(20.0); assert!(!allowed(&s,&balance));
        let value=serde_json::to_value(balance).unwrap();
        assert_eq!(value["kind"],"balance"); assert_eq!(value["remaining"],8.5);
        assert!(value.get("secret").is_none() && value.get("token").is_none());
        let resumed=AppNotice { id:2, body:NoticeBody::Task { task_id:7,state:"resumed",platform:"Claude Code".into(),task_name:"测试任务".into(),reason:None } };
        assert!(allowed(&s,&resumed)); s.notify_task_resumed=false; assert!(!allowed(&s,&resumed));
    }

    #[test]
    fn task_click_requires_tap_and_positive_integer_id() {
        let action = |kind: &str, extra: serde_json::Value| {
            serde_json::from_value::<tauri_plugin_notification::ActionPerformed>(serde_json::json!({
                "actionId": kind, "notification": { "id": 1, "extra": extra }
            })).unwrap()
        };
        assert_eq!(clicked_task_id(&action("tap", serde_json::json!({"task_id": 42}))), Some(42));
        for extra in [serde_json::json!({}), serde_json::json!({"task_id": 0}), serde_json::json!({"task_id": -1}), serde_json::json!({"task_id": "42"}), serde_json::json!({"task_id": 1.5})] {
            assert_eq!(clicked_task_id(&action("tap", extra)), None);
        }
        assert_eq!(clicked_task_id(&action("dismiss", serde_json::json!({"task_id": 42}))), None);
        let missing = serde_json::from_value(serde_json::json!({"actionId": "tap"})).unwrap();
        assert_eq!(clicked_task_id(&missing), None);
    }

    fn settings() -> Settings {
        Settings::default()
    }

    fn failed(reason: &str) -> TaskNotice {
        TaskNotice::Failed { reason: reason.into() }
    }

    #[test]
    fn should_notify_respects_dnd_and_switches() {
        let kinds = [TaskNotice::Resumed, TaskNotice::Completed, failed("x")];
        let mut s = settings();
        for kind in &kinds { assert!(should_notify(&s, kind), "默认两个开关都开：{kind:?}"); }
        s.dnd = true;
        for kind in &kinds { assert!(!should_notify(&s, kind), "免打扰时不弹：{kind:?}"); }
        let mut s = settings();
        s.notify_task_resumed = false;
        assert!(!should_notify(&s, &TaskNotice::Resumed), "关掉 resumed 只拦恢复通知");
        assert!(should_notify(&s, &TaskNotice::Completed));
        assert!(should_notify(&s, &failed("x")));
        let mut s = settings();
        s.notify_task_finished = false;
        assert!(should_notify(&s, &TaskNotice::Resumed));
        assert!(!should_notify(&s, &TaskNotice::Completed));
        assert!(!should_notify(&s, &failed("x")));
    }

    #[test]
    fn task_message_texts() {
        assert_eq!(
            task_message(&TaskNotice::Resumed, "Codex", "完善登录流程"),
            ("任务已继续".into(), "Codex 额度已恢复，「完善登录流程」正在原会话中继续。".into()),
        );
        assert_eq!(
            task_message(&TaskNotice::Completed, "Codex", "完善登录流程"),
            ("任务已完成".into(), "「完善登录流程」已运行完成。".into()),
        );
        assert_eq!(
            task_message(&failed("项目目录不可访问，无法在原目录执行。"), "Claude Code", "整理日志"),
            ("任务失败".into(), "「整理日志」：项目目录不可访问，无法在原目录执行。".into()),
        );
        let long = "错".repeat(80);
        let (_, body) = task_message(&failed(&long), "Codex", "t");
        let reason = body.strip_prefix("「t」：").unwrap();
        assert!(reason.ends_with('…'), "超过 60 字以「…」结尾：{reason}");
        assert_eq!(reason.chars().count(), 61, "保留 60 字再加「…」");
        let (_, body) = task_message(&failed(&"错".repeat(60)), "Codex", "t");
        assert_eq!(body, format!("「t」：{}", "错".repeat(60)), "正好 60 字不截断");
        let (_, body) = task_message(&failed("  第一行\n  第二行  "), "Codex", "t");
        assert_eq!(body, "「t」：第一行 第二行", "多行原因合并成一行");
    }

    #[test]
    fn failure_reason_masks_secrets() {
        let body = |reason: &str| task_message(&failed(reason), "Codex", "t").1;
        let cases = [
            ("连接 http://alice:s3cret@proxy.local:8080 失败", "s3cret"),
            ("401 Authorization: Bearer abc.DEF-123_xyz 无效", "abc.DEF-123_xyz"),
            ("invalid api key: sk-proj-AbCdEf0123456789xyz.", "AbCdEf0123456789xyz"),
            ("key=sk-ant-api03-AAAAAAAAAAAAAAAA 已失效", "AAAAAAAAAAAAAAAA"),
            ("token=ghp_AAAAAAAAAAAAAAAAAAAA,key=sk-BBBBBBBBBBBBBBBBBBBB", "ghp_AAAAAAAAAAAAAAAAAAAA"),
            (r#"{"Authorization":"Bearer abc123def456","key":"sk-CCCCCCCCCCCCCCCCCCCC"}"#, "CCCCCCCCCCCCCCCCCCCC"),
            ("Authorization: Basic dXNlcjpwYXNzd29yZA==", "dXNlcjpwYXNzd29yZA"),
            ("token eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig-_x 过期", "eyJzdWIiOiIxIn0"),
        ];
        for (reason, secret) in cases {
            let text = body(reason);
            assert!(!text.contains(secret), "{reason} → {text}");
        }
        assert_eq!(body("task-runner 运行失败；联系 a@b.com"), "「t」：task-runner 运行失败；联系 a@b.com", "普通文字与邮箱不遮蔽");
        let long = format!("{} sk-AAAAAAAAAAAAAAAAAAAAAAAA", "错".repeat(55));
        assert!(!body(&long).contains("AAAA"), "先遮蔽再截断，不会露出半截 Key");
    }

    #[test]
    fn balance_crossed_once() {
        assert!(balance_crossed(None, 5.0, 10.0), "第一次读到就低于阈值");
        assert!(!balance_crossed(Some(5.0), 4.0, 10.0), "已经提醒过，继续下降不再提醒");
        assert!(balance_crossed(Some(12.0), 9.0, 10.0), "从阈值以上跌到以下");
        assert!(!balance_crossed(None, 12.0, 10.0));
        assert!(!balance_crossed(Some(9.0), 10.0, 10.0), "等于阈值不算低于");
        assert!(balance_crossed(Some(10.0), 9.99, 10.0), "回到阈值后重新计数");
    }

    #[test]
    fn balance_alert_compares_same_currency_once_and_respects_dnd() {
        let mut s = settings();
        s.balance_alert_threshold = Some(10.0);
        s.balance_alert_currency = "USD".into();
        let mut memory = BalanceMemory::new();
        assert!(!balance_alert(&mut memory, &s, "a", 5.0, "CNY"), "币种不同不比较");
        assert!(balance_alert(&mut memory, &s, "a", 5.0, "usd"), "币种不区分大小写；第一次读到低于阈值");
        assert!(!balance_alert(&mut memory, &s, "a", 4.0, "USD"), "只提醒一次");
        assert!(!balance_alert(&mut memory, &s, "a", 12.0, "USD"));
        assert!(balance_alert(&mut memory, &s, "a", 8.0, "USD"), "回到阈值以上后重新计数");
        assert!(balance_alert(&mut memory, &s, "b", 1.0, "USD"), "按连接分别记");

        s.dnd = true;
        assert!(!balance_alert(&mut memory, &s, "c", 1.0, "USD"), "免打扰期间不弹");
        s.dnd = false;
        assert!(!balance_alert(&mut memory, &s, "c", 0.5, "USD"), "免打扰期间那次跌破已经算过，结束后不补弹");

        s.balance_alert_threshold = Some(20.0);
        assert!(balance_alert(&mut memory, &s, "a", 15.0, "USD"), "阈值改了按第一次读到处理");
        s.balance_alert_threshold = None;
        assert!(!balance_alert(&mut memory, &s, "a", 1.0, "USD"), "关闭提醒不弹");
        assert!(!memory.contains_key("a"), "关闭提醒时忘掉上次余额");
    }

    #[test]
    fn balance_message_text() {
        assert_eq!(
            balance_message("工作网关", 4.5, "USD"),
            ("余额偏低".into(), "工作网关剩余 4.50 USD，低于提醒阈值。".into()),
        );
    }

    #[test]
    fn english_notifications_format_correctly() {
        assert_eq!(
            task_message_lang(&TaskNotice::Resumed, "Codex", "Auth fix", true),
            ("Task Resumed".into(), "Codex quota recovered. \"Auth fix\" is continuing in the original session.".into()),
        );
        assert_eq!(
            task_message_lang(&TaskNotice::Completed, "Codex", "Auth fix", true),
            ("Task Completed".into(), "\"Auth fix\" has finished running.".into()),
        );
        assert_eq!(
            task_message_lang(&failed("timeout"), "Codex", "Auth fix", true),
            ("Task Failed".into(), "\"Auth fix\": timeout".into()),
        );
        assert_eq!(
            balance_message_lang("Work Gateway", 4.5, "usd", true),
            ("Low Balance".into(), "Work Gateway has 4.50 USD left, below alert threshold.".into()),
        );
        assert_eq!(
            quota_message_lang("low", "Claude", "5h: 10% left", true),
            ("Quota Running Low".into(), "Claude: 5h: 10% left".into()),
        );
        assert_eq!(
            quota_alert_lang(&crate::quota::QuotaState::Unauthorized { reason: "x".into() }, 0, true),
            Some(("expired", "Session expired; quota updates paused".into())),
        );
        assert_eq!(
            quota_alert_lang(&crate::quota::QuotaState::Ok { windows: vec![window(95.0)], plan: None, account: None }, 0, true),
            Some(("low", "5h: 5% left".into())),
        );
        let budget = crate::pricing::budget::BudgetStatus {
            global_enabled: true,
            global_daily_limit: Some(10.0),
            global_monthly_limit: Some(100.0),
            warn_percent: 80,
            global_today_spend: 12.0,
            global_month_spend: 25.0,
            projected_month_spend: Some(50.0),
            global_warned: true,
            global_exceeded: true,
            exceeded_connections: 0,
            has_any_budget: true,
            connections: vec![],
        };
        let rows = budget_notices(&budget, true);
        assert_eq!(rows[0].1, "Global Actual Spend Budget Exceeded");
    }
}
