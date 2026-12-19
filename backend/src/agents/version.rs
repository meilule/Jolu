//! Agent CLI 与桌面客户端的版本检测、官方最新版本对比与更新方式识别。
//!
//! 语义边界（与 AGENTS.md 的「未知值不冒充」一致）：
//! - `found: false` 表示本机未检测到该命令或桌面应用，不是「版本未知」；
//! - `version: None` 且 `found: true` 表示命令在，但 `--version` 没输出可解析的版本号；
//! - `latest_version` 只在联网查到官方有效版本号时填充，查不到保持 `None` 并记录 `check_error`；
//! - `can_update` 与 `update_command` 只在确切识别出安装方式（self / npm / bun / pnpm / brew / uv / pip / winget）时为真，
//!   识别不出时不猜包管理器，只保留版本与更新提醒。

use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;

use super::desktop::{self, DesktopVariant};
use super::update::{self, LatestSource};

/// 一个 agent 的 CLI / 桌面客户端探测与官方发布源规格。
pub(crate) struct CliSpec {
    /// 与 `gateway::wiring::SPECS` 和 `agent_discovery::SPECS` 同一套 id
    pub agent: &'static str,
    pub name: &'static str,
    /// CLI 命令名；纯桌面客户端可为空串
    pub bin: &'static str,
    /// npm 包名（当前主包在前，旧版包在后）
    pub npm: &'static [&'static str],
    /// Homebrew formula / cask 名
    pub brew: &'static [&'static str],
    /// PyPI 包名（如 kimi-cli）
    pub pypi: Option<&'static str>,
    /// 桌面客户端变体（无 CLI 时按 Windows 卸载注册表读本机版本 + winget 查新版与升级）
    pub desktop: &'static [DesktopVariant],
    /// npm 包是否依赖 postinstall 脚本落盘平台原生二进制（bun 需要 `--trust`，pnpm 需要 `--allow-build=<pkg>`）
    pub needs_postinstall: bool,
    /// 是否检查官方版本并提供更新支持
    pub updatable: bool,
}

const DESKTOP_ZCODE: &[DesktopVariant] = &[
    DesktopVariant { display_prefix: "ZCode", winget_id: "ZhipuAI.ZCode" },
    DesktopVariant { display_prefix: "Z Code", winget_id: "ZhipuAI.ZCode" },
];

const DESKTOP_WORKBUDDY: &[DesktopVariant] = &[
    DesktopVariant { display_prefix: "WorkBuddy AI", winget_id: "Tencent.WorkBuddy.Global" },
    DesktopVariant { display_prefix: "WorkBuddy", winget_id: "Tencent.WorkBuddy" },
];

const DESKTOP_QODER: &[DesktopVariant] = &[
    DesktopVariant { display_prefix: "Qoder", winget_id: "Alibaba.Qoder" },
];

const DESKTOP_VSCODE: &[DesktopVariant] = &[
    DesktopVariant { display_prefix: "Microsoft Visual Studio Code", winget_id: "Microsoft.VisualStudioCode" },
];

const DESKTOP_ANTIGRAVITY: &[DesktopVariant] = &[
    DesktopVariant { display_prefix: "Antigravity", winget_id: "Google.Antigravity" },
];

/// 支持探测版本的 Agent 清单（含 CLI 与桌面客户端）。顺序即界面展示顺序。
pub(crate) const CLI_SPECS: &[CliSpec] = &[
    CliSpec {
        agent: "claude-code",
        name: "Claude Code",
        bin: "claude",
        npm: &["@anthropic-ai/claude-code"],
        brew: &["claude-code", "claude-code@latest"],
        pypi: None,
        desktop: &[],
        needs_postinstall: true,
        updatable: true,
    },
    CliSpec {
        agent: "codex",
        name: "Codex",
        bin: "codex",
        npm: &["@openai/codex"],
        brew: &["codex"],
        pypi: None,
        desktop: &[],
        needs_postinstall: false,
        updatable: true,
    },
    CliSpec {
        agent: "gemini",
        name: "Gemini CLI",
        bin: "gemini",
        npm: &["@google/gemini-cli"],
        brew: &["gemini-cli"],
        pypi: None,
        desktop: &[],
        needs_postinstall: false,
        updatable: true,
    },
    CliSpec {
        agent: "opencode",
        name: "OpenCode",
        bin: "opencode",
        npm: &["@opencode/cli", "opencode-ai"],
        brew: &["opencode", "opencode-v2"],
        pypi: None,
        desktop: &[],
        needs_postinstall: true,
        updatable: true,
    },
    CliSpec {
        agent: "openclaw",
        name: "OpenClaw",
        bin: "openclaw",
        npm: &["openclaw"],
        brew: &[],
        pypi: None,
        desktop: &[],
        needs_postinstall: false,
        updatable: true,
    },
    CliSpec {
        agent: "antigravity",
        name: "Antigravity CLI",
        bin: "agy",
        npm: &[],
        brew: &[],
        pypi: None,
        desktop: &[],
        needs_postinstall: false,
        updatable: true,
    },
    CliSpec {
        agent: "antigravity-desktop",
        name: "Antigravity",
        bin: "",
        npm: &[],
        brew: &[],
        pypi: None,
        desktop: DESKTOP_ANTIGRAVITY,
        needs_postinstall: false,
        updatable: false,
    },
    CliSpec {
        agent: "zcode",
        name: "ZCode",
        bin: "zcode",
        npm: &[],
        brew: &[],
        pypi: None,
        desktop: DESKTOP_ZCODE,
        needs_postinstall: false,
        updatable: true,
    },
    CliSpec {
        agent: "qwen",
        name: "Qwen Code",
        bin: "qwen",
        npm: &["@qwen-code/qwen-code"],
        brew: &[],
        pypi: None,
        desktop: &[],
        needs_postinstall: false,
        updatable: true,
    },
    CliSpec {
        agent: "kimi",
        name: "Kimi CLI",
        bin: "kimi",
        npm: &["@moonshot-ai/kimi-code"],
        brew: &["kimi-code"],
        pypi: Some("kimi-cli"),
        desktop: &[],
        needs_postinstall: false,
        updatable: true,
    },
    CliSpec {
        agent: "pi",
        name: "Pi",
        bin: "pi",
        npm: &["@earendil-works/pi-coding-agent", "@mariozechner/pi-coding-agent"],
        brew: &["pi-coding-agent"],
        pypi: None,
        desktop: &[],
        needs_postinstall: false,
        updatable: true,
    },
    CliSpec {
        agent: "dsh",
        name: "DeepSeek Harness",
        bin: "dsh",
        npm: &["@deepseek-ai/dsh"],
        brew: &[],
        pypi: None,
        desktop: &[],
        needs_postinstall: false,
        updatable: true,
    },
    CliSpec {
        agent: "cline",
        name: "Cline",
        bin: "cline",
        npm: &["cline"],
        brew: &["cline"],
        pypi: None,
        desktop: &[],
        needs_postinstall: true,
        updatable: true,
    },
    CliSpec {
        agent: "continue",
        name: "Continue",
        bin: "cn",
        npm: &["@continuedev/cli"],
        brew: &[],
        pypi: None,
        desktop: &[],
        needs_postinstall: false,
        updatable: true,
    },
    CliSpec {
        agent: "copilot",
        name: "Copilot CLI",
        bin: "copilot",
        npm: &["@github/copilot"],
        brew: &["copilot-cli"],
        pypi: None,
        desktop: &[],
        needs_postinstall: false,
        updatable: true,
    },
    CliSpec {
        agent: "codebuddy",
        name: "CodeBuddy Code",
        bin: "codebuddy",
        npm: &["@tencent-ai/codebuddy-code"],
        brew: &[],
        pypi: None,
        desktop: &[],
        needs_postinstall: false,
        updatable: true,
    },
    CliSpec {
        agent: "qoder",
        name: "Qoder",
        bin: "qodercli",
        npm: &["@qoder-ai/qodercli"],
        brew: &[],
        pypi: None,
        desktop: DESKTOP_QODER,
        needs_postinstall: false,
        updatable: true,
    },
    CliSpec {
        agent: "qoder-cn",
        name: "Qoder CN",
        bin: "qoderclicn",
        npm: &[],
        brew: &[],
        pypi: None,
        desktop: &[],
        needs_postinstall: false,
        updatable: true,
    },
    CliSpec {
        agent: "workbuddy",
        name: "WorkBuddy",
        bin: "",
        npm: &[],
        brew: &[],
        pypi: None,
        desktop: DESKTOP_WORKBUDDY,
        needs_postinstall: false,
        updatable: true,
    },
    CliSpec {
        agent: "vscode",
        name: "VS Code",
        bin: "",
        npm: &[],
        brew: &[],
        pypi: None,
        desktop: DESKTOP_VSCODE,
        needs_postinstall: false,
        updatable: true,
    },
];

pub(crate) fn spec_for(agent: &str) -> Option<&'static CliSpec> {
    let key = match agent {
        "claude" => "claude-code",
        other => other,
    };
    CLI_SPECS.iter().find(|s| s.agent == key)
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentVersion {
    /// 与 `gateway::wiring::SPECS` 同一套 id，前端可直接贴到 Agent 卡片与详情页
    pub agent: String,
    pub name: String,
    /// 本机是否存在该命令或桌面应用
    pub found: bool,
    /// 解析出的本机版本号（如 `2.0.31`）；找到但读不出来时为 None
    pub version: Option<String>,
    /// `--version` 的原始首行或桌面端来源标注，排错时对照用
    pub raw: Option<String>,
    /// 官方最新版本号；未检查或查询失败时为 None
    pub latest_version: Option<String>,
    /// 是否存在比本机更新的官方版本
    pub has_update: bool,
    /// 识别出的安装方式（self / npm / bun / pnpm / brew / uv / pip / winget）
    pub install_via: Option<String>,
    /// Jolu 是否可以直接一键执行升级
    pub can_update: bool,
    /// 可读的更新命令；无法确定安装方式时为 None
    pub update_command: Option<String>,
    /// 安装方式标注或无法自动升级的说明
    pub update_note: String,
    /// 找到的可执行文件路径（诊断展示用）
    pub binary_path: Option<String>,
    /// 官方版本检查失败时的简短原因（成功或未检查时为 None）
    pub check_error: Option<String>,
    /// 总超时到了还没探测完（该条的其他字段不可靠，前端标「探测中」）
    #[serde(default)]
    pub pending: bool,
}

/// 从 `--version` 的输出里取版本号：取第一个形如 `1.2` 或 `1.2.3`（可带预发布后缀）的片段。
pub(crate) fn parse_version(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if !bytes[index].is_ascii_digit() {
            index += 1;
            continue;
        }
        let start = index;
        let mut cursor = index;
        let mut dots = 0;
        loop {
            while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
                cursor += 1;
            }
            if cursor < bytes.len()
                && bytes[cursor] == b'.'
                && cursor + 1 < bytes.len()
                && bytes[cursor + 1].is_ascii_digit()
            {
                dots += 1;
                cursor += 1;
            } else {
                break;
            }
        }
        if dots > 0 {
            if cursor + 1 < bytes.len()
                && bytes[cursor] == b'-'
                && bytes[cursor + 1].is_ascii_alphanumeric()
            {
                let mut pre_end = cursor + 1;
                while pre_end < bytes.len()
                    && (bytes[pre_end].is_ascii_alphanumeric()
                        || bytes[pre_end] == b'.'
                        || bytes[pre_end] == b'-')
                {
                    pre_end += 1;
                }
                let slice = raw[start..pre_end].trim_end_matches(['.', '-']);
                return Some(slice.to_string());
            }
            return Some(raw[start..cursor].to_string());
        }
        index = cursor.max(index + 1);
    }
    None
}

async fn read_capped_drain(mut pipe: impl tokio::io::AsyncRead + Unpin, cap: usize) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let n = pipe.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        if out.len() < cap {
            let take = (cap - out.len()).min(n);
            out.extend_from_slice(&chunk[..take]);
        }
    }
    Ok(out)
}

/// 在异步 Tokio 任务内运行 `--version`：并发排空 stdout/stderr（避免管道写满死锁），保留 Windows `CREATE_NO_WINDOW`。
async fn read_version_async(executable: &Path) -> Option<String> {
    let mut command = tokio::process::Command::new(executable);
    command
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().ok()?;
    let pid = child.id();
    let stdout = child.stdout.take()?;
    let stderr = child.stderr.take()?;

    let outcome = tokio::time::timeout(Duration::from_secs(5), async {
        let (status, out_res, _err_res) = tokio::join!(
            child.wait(),
            read_capped_drain(stdout, 256 * 1024),
            read_capped_drain(stderr, 64 * 1024),
        );
        let _ = status.ok()?;
        out_res.ok()
    })
    .await;

    match outcome {
        Ok(Some(output)) => {
            let text = String::from_utf8_lossy(&output);
            text.lines()
                .find(|line| !line.trim().is_empty())
                .map(|line| line.trim().to_string())
        }
        _ => {
            if let Some(pid) = pid {
                let _ = tokio::task::spawn_blocking(move || crate::proc::kill_tree(pid)).await;
            }
            let _ = child.start_kill();
            None
        }
    }
}

fn run_tokio<T: Send>(make_fut: impl FnOnce() -> std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send>> + Send) -> T {
    let run_fresh = || -> T {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("create tokio current_thread runtime for agent probes");
        rt.block_on(make_fut())
    };
    if tokio::runtime::Handle::try_current().is_ok() {
        // 已在 Tokio 运行时内时放进单条辅助线程，避免 nested block_on panic，相比此前 18 条 OS 线程仍收敛到 ≤1 条。
        std::thread::scope(|s| s.spawn(run_fresh).join().expect("tokio probe thread panicked"))
    } else {
        run_fresh()
    }
}

pub(crate) fn probe_binary_version(executable: &Path) -> Option<String> {
    cached_version(executable).as_deref().and_then(parse_version)
}

const MAX_PROBE_CONCURRENCY: usize = 6;

/// 探测全部 agent 版本，按需有界并发检查已安装工具的官方最新版本（复用单 Tokio 运行时 + `tokio::process::Command`）。
///
/// - `force`: 丢弃本机版本缓存、命令查找缓存与官方最新版本缓存后重查；
/// - `check_latest`: 对本机已找到（`found == true`）且有官方源的 Agent 查最新版本号（6 小时缓存）。
pub fn detect_with(check_latest: bool, force: bool) -> Vec<AgentVersion> {
    if force {
        forget_version_cache();
        crate::agent_discovery::forget_bin_lookups();
        update::clear_latest_cache();
    }
    let home = crate::creds::home().unwrap_or_else(|| std::path::PathBuf::from("."));
    crate::agent_discovery::warm_bin_lookups(&home);
    let timeout = if check_latest {
        Duration::from_secs(10)
    } else {
        Duration::from_secs(3)
    };
    let slots = run_tokio(move || {
        let home = home.clone();
        Box::pin(async move {
            let mut slots: Vec<Option<AgentVersion>> = (0..CLI_SPECS.len()).map(|_| None).collect();
            let sem = Arc::new(tokio::sync::Semaphore::new(MAX_PROBE_CONCURRENCY));
            let mut set = tokio::task::JoinSet::new();
            for (index, spec) in CLI_SPECS.iter().enumerate() {
                let sem = sem.clone();
                let home = home.clone();
                set.spawn(async move {
                    let _permit = sem.acquire_owned().await;
                    (index, probe_async(spec, check_latest, &home).await)
                });
            }
            let _ = tokio::time::timeout(timeout, async {
                while let Some(joined) = set.join_next().await {
                    if let Ok((index, value)) = joined {
                        slots[index] = Some(value);
                    }
                }
            })
            .await;
            set.abort_all();
            slots
        })
    });

    slots
        .into_iter()
        .enumerate()
        .map(|(index, entry)| {
            entry.unwrap_or_else(|| {
                let spec = &CLI_SPECS[index];
                AgentVersion {
                    agent: spec.agent.to_string(),
                    name: spec.name.to_string(),
                    found: false,
                    version: None,
                    raw: None,
                    latest_version: None,
                    has_update: false,
                    install_via: None,
                    can_update: false,
                    update_command: None,
                    update_note: "探测超时，稍后重试".into(),
                    binary_path: None,
                    check_error: None,
                    pending: true,
                }
            })
        })
        .collect()
}

/// 单个 agent 的异步探测（CLI 优先；无 CLI 时按桌面客户端卸载注册表 + winget 兜底）。
async fn probe_async(spec: &'static CliSpec, check_latest: bool, home: &Path) -> AgentVersion {
    let found_path = (!spec.bin.is_empty())
        .then(|| crate::agent_discovery::find_bin(spec.bin, home))
        .flatten();

    if let Some(path) = found_path {
        let raw = cached_version_async(&path).await;
        let version = raw.as_deref().and_then(parse_version);
        let (plan, update_note, latest_source) =
            update::resolve_plan(spec, &path, version.as_deref(), home);
        return finalize_probe_async(
            spec,
            true,
            version,
            raw,
            Some(path.display().to_string()),
            plan,
            update_note,
            latest_source,
            check_latest,
            home,
        )
        .await;
    }

    if !spec.desktop.is_empty() {
        let desktop_specs = spec.desktop;
        let installed = tokio::task::spawn_blocking(move || desktop::detect_installed(desktop_specs))
            .await
            .ok()
            .flatten();
        if let Some(installed) = installed {
            let (plan, update_note, latest_source) =
                update::resolve_desktop_plan(spec, &installed, home);
            return finalize_probe_async(
                spec,
                true,
                Some(installed.version.clone()),
                Some(format!("{} (桌面客户端)", installed.version)),
                None,
                plan,
                update_note,
                latest_source,
                check_latest,
                home,
            )
            .await;
        }
    }

    AgentVersion {
        agent: spec.agent.to_string(),
        name: spec.name.to_string(),
        found: false,
        version: None,
        raw: None,
        latest_version: None,
        has_update: false,
        install_via: None,
        can_update: false,
        update_command: None,
        update_note: if spec.bin.is_empty() {
            "未检测到本机安装该桌面客户端".into()
        } else {
            "未检测到命令：先安装并确保在 PATH 中".into()
        },
        binary_path: None,
        check_error: None,
        pending: false,
    }
}

#[allow(clippy::too_many_arguments)]
async fn finalize_probe_async(
    spec: &CliSpec,
    found: bool,
    version: Option<String>,
    raw: Option<String>,
    binary_path: Option<String>,
    plan: Option<update::UpdatePlan>,
    update_note: String,
    latest_source: LatestSource,
    check_latest: bool,
    home: &Path,
) -> AgentVersion {
    let (latest_version, check_error) = if found && check_latest && latest_source != LatestSource::None {
        let home_owned = home.to_path_buf();
        tokio::task::spawn_blocking(move || update::fetch_latest_cached(&latest_source, &home_owned))
            .await
            .unwrap_or((None, None))
    } else {
        (None, None)
    };

    let has_update = match (latest_version.as_deref(), version.as_deref()) {
        (Some(latest), Some(current)) => update::is_newer(latest, current),
        _ => false,
    };

    let (install_via, can_update, update_command) = match plan {
        Some(plan) => {
            let shown = if plan.needs_target {
                match latest_version.as_deref() {
                    Some(target) => format!("{} {target}", plan.shown),
                    None => plan.shown,
                }
            } else {
                plan.shown
            };
            (Some(plan.via.to_string()), true, Some(shown))
        }
        None => (None, false, None),
    };

    AgentVersion {
        agent: spec.agent.to_string(),
        name: spec.name.to_string(),
        found,
        version,
        raw,
        latest_version,
        has_update,
        install_via,
        can_update,
        update_command,
        update_note,
        binary_path,
        check_error,
        pending: false,
    }
}

struct VersionCacheEntry {
    value: Option<String>,
    at: Instant,
    ok: bool,
}

static VERSION_CACHE: LazyLock<Mutex<HashMap<String, VersionCacheEntry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn forget_version_cache() {
    if let Ok(mut cache) = VERSION_CACHE.lock() {
        cache.clear();
    }
}

/// 版本缓存：键 = 可执行文件路径 + 大小 + 修改时间。
/// 命中 24 小时内的成功值直接返回；失败 10 分钟内不重试。
fn cached_version_key(executable: &Path) -> Option<String> {
    let real_path = std::fs::canonicalize(executable).unwrap_or_else(|_| executable.to_path_buf());
    let real = std::fs::metadata(&real_path).or_else(|_| std::fs::metadata(executable)).ok()?;
    let mtime = real
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|delta| delta.as_nanos())
        .unwrap_or(0);
    Some(format!("{}|{}|{}", real_path.display(), real.len(), mtime))
}

fn lookup_cached_version(key: &str) -> Option<Option<String>> {
    const OK_TTL: Duration = Duration::from_secs(24 * 3600);
    const FAIL_TTL: Duration = Duration::from_secs(10 * 60);
    let cache = VERSION_CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = cache.get(key)?;
    let ttl = if entry.ok { OK_TTL } else { FAIL_TTL };
    (entry.at.elapsed() < ttl).then(|| entry.value.clone())
}

fn store_cached_version(key: String, value: Option<String>) {
    let mut cache = VERSION_CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    cache.insert(
        key,
        VersionCacheEntry {
            value: value.clone(),
            at: Instant::now(),
            ok: value.is_some(),
        },
    );
}

async fn cached_version_async(executable: &Path) -> Option<String> {
    let key = cached_version_key(executable)?;
    if let Some(hit) = lookup_cached_version(&key) {
        return hit;
    }
    let value = read_version_async(executable).await;
    store_cached_version(key, value.clone());
    value
}

fn cached_version(executable: &Path) -> Option<String> {
    let key = cached_version_key(executable)?;
    if let Some(hit) = lookup_cached_version(&key) {
        return hit;
    }
    let path = executable.to_path_buf();
    let value = run_tokio(move || Box::pin(async move { read_version_async(&path).await }));
    store_cached_version(key, value.clone());
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_version_from_common_output_shapes() {
        assert_eq!(parse_version("2.0.31 (Claude Code)"), Some("2.0.31".into()));
        assert_eq!(parse_version("codex-cli 0.42.0"), Some("0.42.0".into()));
        assert_eq!(parse_version("v1.6"), Some("1.6".into()));
        assert_eq!(parse_version("1.2.3.4"), Some("1.2.3.4".into()));
        assert_eq!(parse_version("1.0.87-beta.2"), Some("1.0.87-beta.2".into()));
        assert_eq!(parse_version("no digits here"), None);
        assert_eq!(parse_version("build 12"), None, "单个整数不算版本号");
        assert_eq!(parse_version(""), None);
    }

    #[test]
    fn version_parse_does_not_start_inside_a_number() {
        assert_eq!(parse_version("2026.1"), Some("2026.1".into()));
    }

    #[test]
    fn npm_install_gives_package_specific_upgrade_command() {
        let spec = spec_for("claude-code").unwrap();
        let path = Path::new("C:/Users/x/AppData/Roaming/npm/node_modules/@anthropic-ai/claude-code/cli.js");
        let (plan, note, _) = update::resolve_plan(spec, path, Some("2.0.31"), Path::new("C:/Users/x"));
        assert_eq!(
            plan.as_ref().map(|p| p.shown.as_str()),
            Some("npm install -g @anthropic-ai/claude-code@latest")
        );
        assert!(note.contains("npm"));
    }

    #[test]
    fn unknown_install_method_does_not_invent_a_command() {
        let spec = spec_for("codex").unwrap();
        let path = Path::new("C:/Program Files/WeirdTool/codex.exe");
        let (plan, note, _) = update::resolve_plan(spec, path, Some("0.42.0"), Path::new("C:/Users/x"));
        assert!(plan.is_none(), "识别不出安装方式时不能瞎给命令");
        assert!(!note.is_empty());
    }

    #[test]
    fn detected_agents_match_wiring_ids() {
        let detected = detect_with(false, false);
        assert_eq!(detected.len(), CLI_SPECS.len());
        assert_eq!(detected[0].agent, "claude-code", "Claude Code id 必须与接线注册表一致");
        assert_eq!(detected[1].agent, "codex");
        for entry in &detected {
            if entry.raw.as_deref().is_some_and(|r| !r.ends_with("(桌面客户端)")) {
                assert_eq!(entry.raw.as_deref().and_then(parse_version), entry.version);
            }
        }
    }

    #[test]
    fn detect_returns_within_deadline_and_pending_entries_stay_unknown() {
        let started = Instant::now();
        let detected = detect_with(false, false);
        assert!(started.elapsed() < Duration::from_secs(10), "探测不该远超总超时");
        for entry in &detected {
            if entry.pending {
                assert!(!entry.found, "pending 条目不得冒充 found");
                assert!(entry.version.is_none(), "pending 条目不得冒充版本号");
            }
        }
    }

    #[test]
    fn version_cache_hits_by_path_size_mtime() {
        let home = std::env::temp_dir().join(format!(
            "jolu-av-cache-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&home).unwrap();
        let exe = home.join("fake-cli.cmd");
        std::fs::write(&exe, "@echo off\r\necho 9.9.9 fake\r\n").unwrap();
        let first = cached_version(&exe);
        let second = cached_version(&exe);
        assert_eq!(first, second, "同一文件两次读取应走缓存");
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&exe, "@echo off\r\necho 1.0.0 fake\r\n").unwrap();
        let third = cached_version(&exe);
        assert_ne!(first, third, "文件变了要重新探测");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[cfg(windows)]
    #[test]
    fn async_probe_drains_large_stdout_and_stderr_without_pipe_deadlock() {
        let dir = std::env::temp_dir().join(format!(
            "jolu-av-pipe-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("noisy-cli.cmd");
        // 同时向 stdout 与 stderr 输出 >16KB（远超 4KB 默认匿名管道缓冲），验证并发排空不会死锁。
        std::fs::write(
            &exe,
            "@echo off\r\n\
             echo 3.1.4 noisy\r\n\
             for /L %%i in (1,1,220) do (\r\n\
               echo stdout-line-%%i-0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ\r\n\
               echo stderr-line-%%i-0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ 1>&2\r\n\
             )\r\n",
        )
        .unwrap();
        let got = run_tokio(|| Box::pin(async move { read_version_async(&exe).await }));
        assert_eq!(got.as_deref(), Some("3.1.4 noisy"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
