//! Antigravity（agy CLI）额度查询：驱动 agy 自己的 `usage` 子命令，由 agy 向 Google 取额度。
//!
//! 参照 magpie 的 `agy-cli` 做法：Jolu 既不直接调用 Google 的 Code Assist 接口，也不读
//! Windows 凭据管理器里的 `gemini:antigravity`，更不去 `agy.exe` 里刮 OAuth 客户端密钥。
//! 只跑：
//!
//! ```text
//! agy usage --output-format json
//! ```
//!
//! 由 agy 自己发请求、自己续期访问令牌。好处是 Google 侧只看到 agy 的请求，Jolu 不保管任何
//! 令牌；代价是一次真实查询约 7 秒（agy 每次都要启动自己的后端），且必须 agy 已经登录过。
//!
//! 已知限制：`~/.gemini/config/config.json` 里打开桌面端网关（`gateway.enabled`）时，
//! agy 的 `/usage` 返回空分组，这里按「被网关接管」如实报告，不做 magpie 那套镜像目录绕过
//! （那需要符号链接加去掉 gateway 的影子配置，成本与收益不匹配）。
//!
//! 纪律：只读查询；不写任何配置文件；不把结果回写给 agy。

use crate::quota::{QuotaState, QuotaWindow};
use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

/// agy 启动后端本身要几秒，官方文档的 `--print-timeout` 上限是 120 秒；这里留足余量。
const TIMEOUT: Duration = Duration::from_secs(45);
const POLL: Duration = Duration::from_millis(50);
/// 正常输出约 2KB；超过这个量说明不是额度报告，读到这里就停。
const MAX_OUTPUT: usize = 1024 * 1024;

/// 同一个 agy 实例不适合被并发驱动（magpie 在四核机器上同时起 7 个 agy 会互相拖死）。
/// 只有一个平台走这里，串行化不会挡住其他供应商的额度查询。
static USAGE_LOCK: Mutex<()> = Mutex::new(());

/// 一次 `agy usage` 的执行结果。`timed_out` 与普通失败分开，因为给用户的建议完全不同。
#[derive(Debug)]
struct UsageRun {
    stdout: String,
    stderr: String,
    success: bool,
    timed_out: bool,
}

/// 解析结论。空分组与结构损坏要分开：前者通常是网关接管，后者是版本或环境问题。
#[derive(Debug)]
enum Report {
    Windows(Vec<QuotaWindow>),
    Empty,
    Malformed(String),
}

/// 本机 Antigravity 登录的额度查询入口（`QuotaRoute::LocalLogin`）。
pub(crate) fn local_quota() -> QuotaState {
    if crate::validation::isolated() {
        return QuotaState::Unauthorized { reason: "隔离环境不读取本机 Antigravity 登录".into() };
    }
    let Some(home) = crate::creds::home() else {
        return QuotaState::Failed { reason: "无法定位用户主目录，读不到 Antigravity 登录".into() };
    };
    let Some(bin) = binary(&home) else {
        return QuotaState::Unauthorized { reason: "未找到 Antigravity CLI（agy），请先安装并登录 Antigravity".into() };
    };
    let _guard = USAGE_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut run = match spawn(&bin, "--output-format") {
        Ok(run) => run,
        Err(state) => return state,
    };
    // 老版本只认 `--json`；只在失败且输出像「不认识这个参数」时重试一次。
    if !run.success && unknown_flag(&run) {
        run = match spawn(&bin, "--json") {
            Ok(retry) => retry,
            Err(state) => return state,
        };
    }
    report(&run)
}

fn binary(home: &Path) -> Option<PathBuf> {
    crate::agent_discovery::find_bin("agy", home)
}

/// 把一次执行结果翻译成界面状态。纯粹的映射，便于单测。
fn report(run: &UsageRun) -> QuotaState {
    if run.timed_out {
        return QuotaState::Failed { reason: "Antigravity 额度查询超时：agy 超过 45 秒仍未返回，请稍后重试".into() };
    }
    if !run.success {
        return failure(&format!("{}\n{}", run.stdout, run.stderr));
    }
    match parse_report(&run.stdout) {
        Report::Windows(windows) => QuotaState::Ok { windows, plan: None, account: None },
        Report::Empty => QuotaState::Failed {
            reason: "Antigravity 没有返回可用的额度分组：可能是 Antigravity 桌面端的网关接管了请求，关闭网关后重试".into(),
        },
        Report::Malformed(detail) => {
            let text = format!("{}\n{}\n{detail}", run.stdout, run.stderr);
            match failure(&text) {
                QuotaState::Failed { .. } => QuotaState::Failed { reason: format!("Antigravity 额度响应无法解析：{detail}") },
                state => state,
            }
        }
    }
}

/// 失败文本分类。只有授权失效在真实机器上验证过；订阅拒绝 / 账号停用 / 地区不支持沿用
/// magpie 的措辞，本机账号正常，属于**未验证**分支。
fn failure(text: &str) -> QuotaState {
    let text = text.to_ascii_lowercase();
    let hit = |needles: &[&str]| needles.iter().any(|needle| text.contains(needle));
    if hit(&["needs authentication", "not logged in", "please log in", "please sign in", "unauthenticated", "invalid_grant", "invalid authentication credentials"]) {
        return QuotaState::Unauthorized { reason: "Antigravity 登录已失效，请打开一次 agy 重新登录".into() };
    }
    if hit(&["valid license of this product", "(#3501)", "license"]) {
        return QuotaState::Forbidden { reason: "当前账号的 Antigravity 订阅不可用（许可证校验未通过）".into() };
    }
    if hit(&["eligibility check failed", "not eligible", "unsupported country", "unsupported region", "does not support google tos"]) {
        return QuotaState::Forbidden { reason: "当前账号或所在地区不在 Antigravity 的服务范围内".into() };
    }
    if hit(&["rate limit", "too many requests", "429"]) {
        return QuotaState::RateLimited { reason: "Antigravity 额度查询触发限流，请稍后重试".into() };
    }
    QuotaState::Failed { reason: "Antigravity 额度查询失败，请稍后重试".into() }
}

fn unknown_flag(run: &UsageRun) -> bool {
    let text = format!("{}{}", run.stdout, run.stderr).to_ascii_lowercase();
    ["unknown flag", "flag provided but not defined", "incorrect usage", "unexpected argument", "invalid flag"]
        .iter()
        .any(|needle| text.contains(needle))
}

fn spawn(bin: &Path, flag: &str) -> Result<UsageRun, QuotaState> {
    let mut command = Command::new(bin);
    command
        .arg("usage")
        .arg(flag)
        .arg("json")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // 不弹控制台窗口
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().map_err(|error| QuotaState::Failed {
        reason: format!("无法启动 Antigravity CLI（agy）：{error}"),
    })?;
    // 边等边把两个管道排空，避免 agy 输出把管道写满后卡住（也就不会误判成超时）。
    let stdout = child.stdout.take().map(|pipe| pump(pipe));
    let stderr = child.stderr.take().map(|pipe| pump(pipe));
    let status = crate::proc::wait_or_kill_tree(&mut child, TIMEOUT, POLL);
    Ok(UsageRun {
        stdout: join(stdout),
        stderr: join(stderr),
        success: status.is_some_and(|status| status.success()),
        timed_out: status.is_none(),
    })
}

type Pipe = std::thread::JoinHandle<String>;

fn pump(mut pipe: impl Read + Send + 'static) -> Pipe {
    std::thread::spawn(move || {
        let mut kept: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    let room = MAX_OUTPUT.saturating_sub(kept.len());
                    kept.extend_from_slice(&chunk[..read.min(room)]);
                }
            }
        }
        String::from_utf8_lossy(&kept).into_owned()
    })
}

fn join(handle: Option<Pipe>) -> String {
    handle.and_then(|handle| handle.join().ok()).unwrap_or_default()
}

/// 解析 `agy usage --output-format json` 的报告。字段是 snake_case，桶标识叫 `id`
/// （不是 magpie 里兼容的 `bucketId`），`window` 取 `weekly` / `5h`。
fn parse_report(text: &str) -> Report {
    let Ok(value) = serde_json::from_str::<Value>(text.trim()) else {
        return Report::Malformed("输出不是有效 JSON".into());
    };
    if !value.is_object() {
        return Report::Malformed("输出不是 JSON 对象".into());
    }
    let status = value.get("status").and_then(Value::as_str).unwrap_or_default();
    if !status.eq_ignore_ascii_case("SUCCESS") {
        return Report::Malformed(if status.is_empty() { "报告缺少 status".into() } else { format!("status = {status}") });
    }
    let command = value.get("command");
    let name = command.and_then(|c| c.get("name")).and_then(Value::as_str).unwrap_or_default();
    if !name.eq_ignore_ascii_case("usage") {
        return Report::Malformed(format!("command.name = {name}，不是 usage"));
    }
    let groups = command.and_then(|c| c.get("data")).and_then(|d| d.get("groups"));
    let Some(groups) = groups.and_then(Value::as_array) else {
        return Report::Malformed("缺少 command.data.groups".into());
    };
    let mut windows: Vec<QuotaWindow> = Vec::new();
    for (group_index, group) in groups.iter().enumerate() {
        let group_name = group.get("name").and_then(Value::as_str).unwrap_or_default();
        let label = group_label(group_name);
        let Some(buckets) = group.get("buckets").and_then(Value::as_array) else { continue };
        for (bucket_index, bucket) in buckets.iter().enumerate() {
            if !bucket.is_object() || bucket.get("disabled").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            // 拿不到比例就没法画进度条；宁可不显示这一行，也不编造百分比。
            let Some(fraction) = bucket.get("remaining_fraction").and_then(Value::as_f64)
                .filter(|f| f.is_finite() && (0.0..=1.0).contains(f)) else { continue };
            let id = ["id", "bucketId", "bucket_id"].iter()
                .find_map(|key| bucket.get(*key).and_then(Value::as_str))
                .map(str::trim).filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("{group_index}-{bucket_index}"));
            let bucket_name = bucket.get("name").and_then(Value::as_str);
            let window = bucket.get("window").and_then(Value::as_str);
            let key = format!("antigravity:{group_name}:{id}");
            if windows.iter().any(|existing| existing.key == key) {
                continue;
            }
            windows.push(QuotaWindow {
                key,
                window_name: format!("{label} · {}", cadence(window, bucket_name)),
                used_percent: Some(percent(fraction)),
                amount_text: None,
                // 来源只给比例，不给剩余次数；绝对数量不推断。
                remaining_text: None,
                resets_at: reset_at(bucket.get("reset_time")),
            });
        }
    }
    if windows.is_empty() { Report::Empty } else { Report::Windows(windows) }
}

/// 分组名归一：`Gemini Models` → `Gemini`，`Claude and GPT models` → `Claude & GPT`。
fn group_label(name: &str) -> String {
    let trimmed = name.trim();
    let stripped = trimmed
        .strip_suffix(" Models")
        .or_else(|| trimmed.strip_suffix(" models"))
        .unwrap_or(trimmed);
    let joined = stripped.replace(" and ", " & ");
    let label = joined.trim();
    if label.is_empty() { "额度".to_string() } else { label.to_string() }
}

/// 窗口归一。未知窗口原样透传，不猜成周窗口。
fn cadence(window: Option<&str>, bucket_name: Option<&str>) -> String {
    if let Some(raw) = window.map(str::trim).filter(|s| !s.is_empty()) {
        let lower = raw.to_ascii_lowercase();
        return match lower.as_str() {
            "5h" | "five hour" | "five_hour" | "5-hour" | "5 hour" | "session" => "5 小时".into(),
            "weekly" | "week" | "7d" | "7-day" | "7 day" => "每周".into(),
            _ => raw.to_string(),
        };
    }
    let name = bucket_name.unwrap_or_default().to_ascii_lowercase();
    if name.contains("week") {
        "每周".into()
    } else if name.contains("five hour") || name.contains("5 hour") || name.contains("5-hour") {
        "5 小时".into()
    } else {
        "额度".into()
    }
}

fn percent(fraction: f64) -> f64 {
    ((1.0 - fraction) * 1000.0).round() / 10.0
}

/// 重置时间：ISO 字符串或秒/毫秒时间戳。`1970-01-01T00:00:00Z` 表示这个窗口从未启用，
/// 当没有重置时间处理，避免界面上出现「1970 年重置」。
fn reset_at(value: Option<&Value>) -> Option<String> {
    let value = value?;
    let text = match value {
        Value::String(text) => text.trim().to_string(),
        Value::Number(_) => String::new(),
        _ => return None,
    };
    if !text.is_empty() {
        if let Ok(time) = chrono::DateTime::parse_from_rfc3339(&text) {
            return (time.timestamp() > 0).then(|| time.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
        }
    }
    crate::quota::epoch_to_rfc3339(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 真实 `agy usage --output-format json` 的裁剪副本（2026-12-06 本机，1.5.25）。
    const SAMPLE: &str = r#"{
      "conversation_id": "", "status": "SUCCESS",
      "response": "Gemini Models\tWeekly Limit Remaining\t100%\t2026-12-12T22:37:05Z\n",
      "usage": {"input_tokens": 0, "output_tokens": 0},
      "command": {"name": "usage", "data": {"description": "within each group…", "groups": [
        {"name": "Gemini Models", "description": "Models within this group: …", "buckets": [
          {"id": "gemini-weekly", "name": "Weekly Limit Remaining", "description": "…", "window": "weekly", "remaining_fraction": 0.9957587122917175, "reset_time": "2026-12-12T22:37:05Z"},
          {"id": "gemini-5h", "name": "Five Hour Limit Remaining", "window": "5h", "remaining_fraction": 1, "reset_time": "2026-12-06T08:37:05Z"}
        ]},
        {"name": "Claude and GPT models", "buckets": [
          {"id": "3p-weekly", "name": "Weekly Limit Remaining", "window": "weekly", "remaining_fraction": 0.494951456785202, "reset_time": "2026-12-11T08:28:28Z"},
          {"id": "3p-5h", "name": "Five Hour Limit Remaining", "window": "5h", "remaining_fraction": 1, "reset_time": "1970-01-01T00:00:00Z"}
        ]}
      ]}}
    }"#;

    fn windows(report: Report) -> Vec<QuotaWindow> {
        match report {
            Report::Windows(windows) => windows,
            other => panic!("应当是 Ok，实际 {other:?}"),
        }
    }

    #[test]
    fn parses_the_real_report_into_four_windows() {
        let windows = windows(parse_report(SAMPLE));
        assert_eq!(windows.len(), 4);
        let names: Vec<&str> = windows.iter().map(|w| w.window_name.as_str()).collect();
        assert_eq!(names, ["Gemini · 每周", "Gemini · 5 小时", "Claude & GPT · 每周", "Claude & GPT · 5 小时"]);
        let weekly = &windows[0];
        assert_eq!(weekly.key, "antigravity:Gemini Models:gemini-weekly");
        assert_eq!(weekly.used_percent, Some(0.4));
        assert_eq!(weekly.resets_at.as_deref(), Some("2026-12-12T22:37:05Z"));
        assert_eq!(weekly.amount_text, None, "来源不给分母，不能编造");
        assert_eq!(weekly.remaining_text, None, "来源不给绝对剩余量，不能推断");
        assert_eq!(windows[3].used_percent, Some(0.0));
        assert_eq!(windows[3].resets_at, None, "1970 表示该窗口没启用过，不能显示成重置时间");
    }

    #[test]
    fn skips_disabled_buckets_and_invalid_fractions() {
        let text = json!({"status": "SUCCESS", "command": {"name": "usage", "data": {"groups": [
            {"name": "Gemini", "buckets": [
                {"id": "of", "window": "weekly", "remaining_fraction": 0.5, "disabled": true},
                {"id": "bad", "window": "weekly", "remaining_fraction": 1.5},
                {"id": "text", "window": "weekly", "remaining_fraction": "half"},
                {"id": "ok", "window": "weekly", "remaining_fraction": 0.25}
            ]}
        ]}}})
        .to_string();
        let windows = windows(parse_report(&text));
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0].used_percent, Some(75.0));
    }

    #[test]
    fn empty_groups_are_reported_separately_from_malformed_output() {
        let empty = json!({"status": "SUCCESS", "command": {"name": "usage", "data": {"groups": []}}}).to_string();
        assert!(matches!(parse_report(&empty), Report::Empty));
        let no_buckets = json!({"status": "SUCCESS", "command": {"name": "usage", "data": {"groups": [{"name": "Gemini"}]}}}).to_string();
        assert!(matches!(parse_report(&no_buckets), Report::Empty));
        let all_disabled = json!({"status": "SUCCESS", "command": {"name": "usage", "data": {"groups": [
            {"name": "Gemini", "buckets": [{"id": "of", "window": "weekly", "remaining_fraction": 0.5, "disabled": true}]}
        ]}}}).to_string();
        assert!(matches!(parse_report(&all_disabled), Report::Empty));
    }

    #[test]
    fn malformed_reports_carry_the_reason() {
        assert!(matches!(parse_report("not json"), Report::Malformed(_)));
        assert!(matches!(parse_report("[]"), Report::Malformed(_)));
        let failed = json!({"status": "FAILED", "command": {"name": "usage", "data": {"groups": []}}}).to_string();
        assert!(matches!(parse_report(&failed), Report::Malformed(_)));
        let wrong = json!({"status": "SUCCESS", "command": {"name": "login"}}).to_string();
        assert!(matches!(parse_report(&wrong), Report::Malformed(_)));
    }

    #[test]
    fn labels_normalize_groups_and_keep_unknown_windows() {
        assert_eq!(group_label("Gemini Models"), "Gemini");
        assert_eq!(group_label("Claude and GPT models"), "Claude & GPT");
        assert_eq!(group_label("  "), "额度");
        assert_eq!(cadence(Some("weekly"), None), "每周");
        assert_eq!(cadence(Some("5h"), None), "5 小时");
        assert_eq!(cadence(Some("monthly"), None), "monthly", "未知窗口原样透传");
        assert_eq!(cadence(None, Some("Weekly Limit Remaining")), "每周");
        assert_eq!(cadence(None, Some("Five Hour Limit Remaining")), "5 小时");
        assert_eq!(cadence(None, None), "额度");
    }

    #[test]
    fn reset_time_accepts_iso_and_epoch_but_rejects_zero() {
        assert_eq!(reset_at(Some(&json!("2026-12-12T22:37:05Z"))).as_deref(), Some("2026-12-12T22:37:05Z"));
        assert_eq!(reset_at(Some(&json!(1765530000))).is_some(), true);
        assert_eq!(reset_at(Some(&json!("1970-01-01T00:00:00Z"))), None);
        assert_eq!(reset_at(Some(&json!(0))), None);
        assert_eq!(reset_at(None), None);
    }

    #[test]
    fn failures_map_to_the_right_state() {
        let unauth = failure("agy usage needs authentication. Run agy to sign in.");
        assert!(matches!(unauth, QuotaState::Unauthorized { .. }), "登录失效要能区分于普通失败");
        let license = failure("You do not have a valid license of this product (#3501)");
        assert!(matches!(license, QuotaState::Forbidden { .. }));
        let region = failure("Eligibility check failed: unsupported country");
        assert!(matches!(region, QuotaState::Forbidden { .. }));
        let limited = failure("429 Too Many Requests");
        assert!(matches!(limited, QuotaState::RateLimited { .. }));
        assert!(matches!(failure("something odd"), QuotaState::Failed { .. }));
    }

    #[test]
    fn timeout_and_crash_read_differently() {
        let timeout = report(&UsageRun { stdout: String::new(), stderr: String::new(), success: false, timed_out: true });
        assert!(matches!(timeout, QuotaState::Failed { reason } if reason.contains("超时")));
        let crash = report(&UsageRun { stdout: String::new(), stderr: "boom".into(), success: false, timed_out: false });
        assert!(matches!(crash, QuotaState::Failed { .. }));
        let empty = report(&UsageRun {
            stdout: json!({"status": "SUCCESS", "command": {"name": "usage", "data": {"groups": []}}}).to_string(),
            stderr: String::new(), success: true, timed_out: false,
        });
        assert!(matches!(empty, QuotaState::Failed { reason } if reason.contains("网关")));
        let ok = report(&UsageRun { stdout: SAMPLE.into(), stderr: String::new(), success: true, timed_out: false });
        assert!(matches!(ok, QuotaState::Ok { ref windows, .. } if windows.len() == 4));
    }

    #[test]
    fn unknown_flag_detection_is_narrow() {
        let run = |text: &str| UsageRun { stdout: String::new(), stderr: text.into(), success: false, timed_out: false };
        assert!(unknown_flag(&run("unknown flag: --output-format")));
        assert!(unknown_flag(&run("Incorrect Usage: unexpected argument")));
        assert!(!unknown_flag(&run("agy usage needs authentication")));
    }

    /// 真机只读冒烟：会启动一次 agy（约 7 秒），需要鼠鼠授权后才跑。
    #[test]
    #[ignore = "需要授权：真实启动一次 agy 查询额度，只输出状态类别与窗口数"]
    fn local_read_only_smoke() {
        let state = local_quota();
        let kind = serde_json::to_value(&state).unwrap()["state"].as_str().unwrap_or("?").to_string();
        let count = match &state { QuotaState::Ok { windows, .. } => windows.len(), _ => 0 };
        println!("Antigravity: state={kind} windows={count}");
    }
}
