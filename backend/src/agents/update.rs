//! Agent CLI 与桌面客户端的安全内置更新执行器。
//!
//! 职责分离：
//! - `version.rs` 负责本机可执行文件探测、`--version` 读取与缓存；
//! - `desktop.rs` 负责 Windows 卸载注册表读本机桌面端版本与 `winget` 查询/升级；
//! - `latest.rs` 负责官方最新版本查询、Claude 通道解析、SemVer 比较与结果缓存；
//! - `update_detect.rs` 负责从可执行文件路径与垫片识别真实安装方式并构造 [`UpdatePlan`]；
//! - 本模块负责在 Jolu 内安全执行升级（直传 argv 不经 shell 拼接、按 agent 加并发锁、Windows 隐藏控制台窗口、5 分钟超时整树回收）。

use serde::Serialize;
use std::collections::HashSet;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use super::desktop;
pub(crate) use super::latest::{
    clear_latest_cache, fetch_latest_cached, is_newer, LatestSource,
};
pub(crate) use super::update_detect::{resolve_desktop_plan, resolve_plan, UpdatePlan};
use super::version::CliSpec;

const UPDATE_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Serialize)]
pub struct AgentUpdateResult {
    pub agent: String,
    pub name: String,
    pub before_version: Option<String>,
    pub after_version: Option<String>,
    pub latest_version: Option<String>,
    pub updated: bool,
    pub via: String,
    pub command: String,
    pub output: String,
}

/* ─────────────────────────── 安全内置更新执行 ─────────────────────────── */

static UPDATING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

struct UpdateGuard(String);
impl Drop for UpdateGuard {
    fn drop(&mut self) {
        if let Ok(mut set) = UPDATING.lock() {
            set.remove(&self.0);
        }
    }
}

fn acquire_update_lock(agent: &str) -> Result<UpdateGuard, String> {
    let mut set = UPDATING.lock().unwrap_or_else(|p| p.into_inner());
    if !set.insert(agent.to_string()) {
        return Err(format!("{agent} 正在更新中，请稍候"));
    }
    Ok(UpdateGuard(agent.to_string()))
}

/// 在 Jolu 内执行对应 Agent（CLI 或桌面客户端 winget）的官方升级命令，完成后刷新版本缓存。
pub fn run_update(agent_id: &str) -> Result<AgentUpdateResult, String> {
    let spec = super::version::spec_for(agent_id)
        .ok_or_else(|| format!("不支持在 Jolu 内更新该工具：{agent_id}"))?;
    let _guard = acquire_update_lock(spec.agent)?;
    let home = crate::creds::home().unwrap_or_else(|| PathBuf::from("."));

    let cli_bin = (!spec.bin.is_empty())
        .then(|| crate::agent_discovery::find_bin(spec.bin, &home))
        .flatten();

    if let Some(bin) = cli_bin {
        let before_version = super::version::probe_binary_version(&bin);
        let (plan, note, _) = resolve_plan(spec, &bin, before_version.as_deref(), &home);
        let mut plan = plan.ok_or_else(|| format!("{} 暂不支持一键更新：{}", spec.name, note))?;
        let (latest_before, _) = fetch_latest_cached(&plan.source, &home);
        if plan.needs_target {
            if let Some(ref target) = latest_before {
                plan.argv.push(target.clone());
                plan.shown = format!("{} {}", plan.shown, target);
            }
        }
        let output = execute_update_argv(&plan)?;
        super::version::forget_version_cache();
        crate::agent_discovery::forget_bin_lookups();
        let new_bin = crate::agent_discovery::find_bin(spec.bin, &home).unwrap_or(bin);
        let after_version = super::version::probe_binary_version(&new_bin);
        return Ok(build_update_result(spec, before_version, after_version, latest_before, plan, output));
    }

    if !spec.desktop.is_empty() {
        let installed = desktop::detect_installed(spec.desktop)
            .ok_or_else(|| format!("未在本机检测到 {} 客户端，无法执行更新", spec.name))?;
        let before_version = Some(installed.version.clone());
        let (plan, note, _) = resolve_desktop_plan(spec, &installed, &home);
        let plan = plan.ok_or_else(|| format!("{} 暂不支持一键更新：{}", spec.name, note))?;
        let (latest_before, _) = fetch_latest_cached(&plan.source, &home);
        let output = execute_update_argv(&plan)?;
        let after_version = desktop::detect_installed(spec.desktop).map(|d| d.version);
        return Ok(build_update_result(spec, before_version, after_version, latest_before, plan, output));
    }

    Err(format!("未在本机检测到 {}，无法执行更新", spec.name))
}

fn build_update_result(
    spec: &CliSpec,
    before_version: Option<String>,
    after_version: Option<String>,
    latest_version: Option<String>,
    plan: UpdatePlan,
    output: String,
) -> AgentUpdateResult {
    let updated = match (&before_version, &after_version) {
        (Some(before), Some(after)) => is_newer(after, before) || after != before,
        (None, Some(_)) => true,
        _ => false,
    };
    AgentUpdateResult {
        agent: spec.agent.to_string(),
        name: spec.name.to_string(),
        before_version,
        after_version,
        latest_version,
        updated,
        via: plan.via.to_string(),
        command: plan.shown,
        output,
    }
}

fn execute_update_argv(plan: &UpdatePlan) -> Result<String, String> {
    let Some((program, args)) = plan.argv.split_first() else {
        return Err("更新命令为空".into());
    };
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("NONINTERACTIVE", "1")
        .env("CI", "1")
        .env("NO_COLOR", "1")
        .env("HOMEBREW_NO_AUTO_UPDATE", "1")
        .env("HOMEBREW_NO_ENV_HINTS", "1");

    if let Some(dir) = &plan.extra_path_dir {
        let mut paths = vec![dir.clone()];
        if let Some(existing) = std::env::var_os("PATH") {
            paths.extend(std::env::split_paths(&existing));
        }
        if let Ok(joined) = std::env::join_paths(paths) {
            command.env("PATH", joined);
        }
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = command
        .spawn()
        .map_err(|error| format!("启动更新命令「{}」失败：{error}", plan.shown))?;

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let out_handle = std::thread::spawn(move || read_capped(stdout_pipe, 256 * 1024));
    let err_handle = std::thread::spawn(move || read_capped(stderr_pipe, 256 * 1024));

    let status = crate::proc::wait_or_kill_tree(&mut child, UPDATE_TIMEOUT, Duration::from_millis(50));
    let stdout = out_handle.join().unwrap_or_default();
    let stderr = err_handle.join().unwrap_or_default();
    let combined = combine_output(&stdout, &stderr);

    let Some(status) = status else {
        return Err(format!("更新超时（超过 5 分钟）已中止；可手动在终端执行：{}", plan.shown));
    };
    if !status.success() {
        return Err(friendly_update_error(&plan.shown, status.code(), &combined));
    }
    Ok(tail_lines(&combined, 12))
}

fn read_capped<R: Read>(mut pipe: Option<R>, limit: usize) -> String {
    let Some(mut reader) = pipe.take() else { return String::new() };
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    while let Ok(n) = reader.read(&mut chunk) {
        if n == 0 {
            break;
        }
        let remain = limit.saturating_sub(buf.len());
        if remain > 0 {
            buf.extend_from_slice(&chunk[..n.min(remain)]);
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn combine_output(stdout: &str, stderr: &str) -> String {
    match (stdout.trim().is_empty(), stderr.trim().is_empty()) {
        (true, true) => String::new(),
        (false, true) => stdout.trim().to_string(),
        (true, false) => stderr.trim().to_string(),
        (false, false) => format!("{}\n{}", stdout.trim(), stderr.trim()),
    }
}

fn tail_lines(text: &str, max_lines: usize) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim_end).filter(|l| !l.trim().is_empty()).collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].join("\n")
}

pub(crate) fn friendly_update_error(command: &str, code: Option<i32>, output: &str) -> String {
    let lower = output.to_ascii_lowercase();
    let hint = if lower.contains("eperm")
        || lower.contains("ebusy")
        || lower.contains("access is denied")
        || lower.contains("permission denied")
        || lower.contains("拒绝访问")
    {
        "文件被占用或缺少目录写入权限：请先关闭正在运行的该 Agent 窗口/终端，或在管理员终端中手动执行。"
    } else if lower.contains("enotfound")
        || lower.contains("etimedout")
        || lower.contains("econnreset")
        || lower.contains("network")
    {
        "网络请求失败：请检查网络或代理设置后重试。"
    } else {
        ""
    };
    let tail = tail_lines(output, 4);
    let code_str = code.map(|c| format!("（退出码 {c}）")).unwrap_or_default();
    let mut parts = vec![format!("执行「{command}」失败{code_str}")];
    if !hint.is_empty() {
        parts.push(hint.to_string());
    }
    if !tail.is_empty() {
        parts.push(tail);
    }
    parts.join("：")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn friendly_error_mentions_locked_file_hint() {
        let msg = friendly_update_error(
            "npm install -g @openai/codex@latest",
            Some(1),
            "npm error EPERM: operation not permitted",
        );
        assert!(msg.contains("占用") || msg.contains("权限"));
    }

    #[test]
    fn friendly_error_mentions_network_and_trims_tail_lines() {
        let output = "l1\nl2\nl3\nl4\nl5\nETIMEDOUT while fetching registry";
        let msg = friendly_update_error("npm install -g pkg", Some(1), output);
        assert!(msg.contains("网络请求失败"));
        assert!(!msg.contains("l1"));
        assert!(msg.contains("ETIMEDOUT"));
        assert_eq!(combine_output("out", "err"), "out\nerr");
        assert_eq!(combine_output("  ", "err"), "err");
        assert_eq!(tail_lines("a\n\nb\nc\nd\ne", 2), "d\ne");
    }

    #[test]
    fn update_lock_rejects_concurrent_agent_and_releases_on_drop() {
        let g1 = acquire_update_lock("__test-lock-agent__").unwrap();
        assert!(acquire_update_lock("__test-lock-agent__").is_err());
        drop(g1);
        assert!(acquire_update_lock("__test-lock-agent__").is_ok());
    }

    #[test]
    fn build_update_result_detects_version_change() {
        let spec = super::super::version::spec_for("codex").unwrap();
        let mk_plan = || UpdatePlan {
            via: "npm",
            argv: vec!["npm".into()],
            shown: "npm install -g @openai/codex@latest".into(),
            note: "npm".into(),
            extra_path_dir: None,
            needs_target: false,
            source: LatestSource::None,
        };
        let upgraded = build_update_result(spec, Some("0.40.0".into()), Some("0.41.0".into()), Some("0.41.0".into()), mk_plan(), "ok".into());
        assert!(upgraded.updated);
        let unchanged = build_update_result(spec, Some("0.41.0".into()), Some("0.41.0".into()), Some("0.41.0".into()), mk_plan(), "ok".into());
        assert!(!unchanged.updated);
        let fresh = build_update_result(spec, None, Some("0.41.0".into()), None, mk_plan(), "ok".into());
        assert!(fresh.updated);
    }
}
