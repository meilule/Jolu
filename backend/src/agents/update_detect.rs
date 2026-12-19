//! Agent CLI 与桌面客户端的安装方式识别与升级方案解析。
//!
//! 职责分离：
//! - 本模块只负责从可执行文件路径、垫片或桌面端卸载信息识别真实安装方式，构造 [`UpdatePlan`]；
//! - 实际升级进程执行、并发锁与错误友好化见 `update.rs`。

use std::path::{Path, PathBuf};

use super::desktop::{self, DesktopInstall};
use super::latest::{npm_source, LatestSource};
use super::version::CliSpec;

#[derive(Debug, Clone)]
pub(crate) struct UpdatePlan {
    /// 安装方式标识：self / npm / bun / pnpm / brew / uv / pip / winget
    pub via: &'static str,
    /// 直接执行的 argv（argv[0] 是可执行文件路径，不走 shell 拼接）
    pub argv: Vec<String>,
    /// 展示给用户看的可读更新命令
    pub shown: String,
    /// 安装方式中文说明
    pub note: String,
    /// 执行子进程时置于 PATH 最前的目录（如对应的 node/npm 目录）
    pub extra_path_dir: Option<PathBuf>,
    /// self 更新器是否需要把目标版本号作为最后一个参数传入（OpenCode）
    pub needs_target: bool,
    /// 查询官方最新版本的来源
    pub source: LatestSource,
}

/// 从 CLI 可执行文件路径识别安装方式与升级方案。
pub(crate) fn resolve_plan(
    spec: &CliSpec,
    bin: &Path,
    installed_version: Option<&str>,
    home: &Path,
) -> (Option<UpdatePlan>, String, LatestSource) {
    let claude_tag = (spec.agent == "claude-code")
        .then(super::latest::claude_update_channel)
        .flatten();
    let fallback_source = default_latest_source(spec, installed_version, claude_tag.as_deref());
    if !spec.updatable {
        return (None, "由工具自身或桌面客户端管理升级".into(), LatestSource::None);
    }
    let real = std::fs::canonicalize(bin).unwrap_or_else(|_| bin.to_path_buf());
    let slash = to_slash(&real);
    let bin_slash = to_slash(bin);
    let lower_real = slash.to_ascii_lowercase();
    let lower_bin = bin_slash.to_ascii_lowercase();

    // 1. 工具自带更新器（官方独立安装脚本）
    if let Some(plan) = detect_self_updater(
        spec,
        bin,
        &lower_real,
        &lower_bin,
        installed_version,
        claude_tag.as_deref(),
    ) {
        let note = plan.note.clone();
        let src = plan.source.clone();
        return (Some(plan), note, src);
    }

    // 2. Homebrew（Cellar / Caskroom）— brew 不遵循 Claude Code 的 autoUpdatesChannel
    if let Some(plan) = detect_brew_updater(spec, &slash, home) {
        let note = plan.note.clone();
        let src = plan.source.clone();
        return (Some(plan), note, src);
    }

    // 3. npm / bun / pnpm（解析 node_modules 路径、Windows .cmd 垫片、bun .bunx 垫片）
    if !spec.npm.is_empty() {
        match detect_node_updater(spec, bin, &real, &slash, &bin_slash, home, claude_tag.as_deref()) {
            NodeMatch::Plan(plan) => {
                let note = plan.note.clone();
                let src = plan.source.clone();
                return (Some(plan), note, src);
            }
            NodeMatch::Unmanaged(reason) => {
                return (None, reason, fallback_source);
            }
            NodeMatch::None => {}
        }
    }

    // 4. Qoder / Qoder CN 独立脚本安装版（非 npm/brew 时走自带 `qodercli update` / `qoderclicn update`）
    if matches!(spec.agent, "qoder" | "qoder-cn") {
        let cmd_name = if spec.agent == "qoder-cn" {
            "qoderclicn"
        } else {
            "qodercli"
        };
        let source = if spec.agent == "qoder" {
            npm_source("@qoder-ai/qodercli", None)
        } else {
            LatestSource::None
        };
        let plan = UpdatePlan {
            via: "self",
            argv: vec![bin.to_string_lossy().to_string(), "update".into()],
            shown: format!("{cmd_name} update"),
            note: format!("通过官方安装器安装（{cmd_name} update）"),
            extra_path_dir: None,
            needs_target: false,
            source: source.clone(),
        };
        let note = plan.note.clone();
        return (Some(plan), note, source);
    }

    // 5. Python 工具（Kimi CLI 1.x: uv tool / pip）
    if let Some(pypi) = spec.pypi {
        if let Some(plan) = detect_python_updater(pypi, bin, &lower_real, &lower_bin, home) {
            let note = plan.note.clone();
            let src = plan.source.clone();
            return (Some(plan), note, src);
        }
    }

    (
        None,
        "安装方式未能识别：请按官方文档升级，避免用错包管理器".into(),
        fallback_source,
    )
}

/// 桌面客户端（ZCode / WorkBuddy / Qoder Desktop / VS Code）的 winget 更新方案。
pub(crate) fn resolve_desktop_plan(
    spec: &CliSpec,
    installed: &DesktopInstall,
    home: &Path,
) -> (Option<UpdatePlan>, String, LatestSource) {
    if !spec.updatable {
        return (None, "由工具自身或桌面客户端管理升级".into(), LatestSource::None);
    }
    let Some(winget) = desktop::find_winget(home) else {
        return (
            None,
            "桌面客户端：请打开客户端内置更新器升级（本机未检测到 winget）".into(),
            LatestSource::None,
        );
    };
    let (argv, shown) = desktop::winget_upgrade_argv(&winget, installed.winget_id);
    let source = LatestSource::Winget(installed.winget_id.to_string());
    let note = format!("桌面客户端（winget: {}）", installed.winget_id);
    let plan = UpdatePlan {
        via: "winget",
        argv,
        shown,
        note: note.clone(),
        extra_path_dir: winget.parent().map(Path::to_path_buf),
        needs_target: false,
        source: source.clone(),
    };
    (Some(plan), note, source)
}

fn default_latest_source(
    spec: &CliSpec,
    installed_version: Option<&str>,
    claude_tag: Option<&str>,
) -> LatestSource {
    if !spec.updatable {
        return LatestSource::None;
    }
    if spec.agent == "antigravity" {
        return LatestSource::AgyManifest;
    }
    if spec.agent == "opencode" {
        if let Some(pkg) = opencode_line_pkg(installed_version) {
            return npm_source(pkg, None);
        }
    }
    if spec.agent == "kimi" {
        if let Some(major) = major_version(installed_version) {
            if major < 2 {
                if let Some(pypi) = spec.pypi {
                    return LatestSource::PyPi(pypi.to_string());
                }
            }
        }
    }
    if let Some(pkg) = spec.npm.first() {
        return npm_source(pkg, claude_tag);
    }
    if let Some(pypi) = spec.pypi {
        return LatestSource::PyPi(pypi.to_string());
    }
    LatestSource::None
}

fn major_version(version: Option<&str>) -> Option<u64> {
    let raw = version?.trim().trim_start_matches(['v', 'V']);
    raw.split('.').next()?.parse::<u64>().ok()
}

fn opencode_line_pkg(version: Option<&str>) -> Option<&'static str> {
    let major = major_version(version)?;
    Some(if major < 2 { "opencode-ai" } else { "@opencode/cli" })
}

fn detect_self_updater(
    spec: &CliSpec,
    bin: &Path,
    lower_real: &str,
    lower_bin: &str,
    installed_version: Option<&str>,
    claude_tag: Option<&str>,
) -> Option<UpdatePlan> {
    let bin_str = bin.to_string_lossy().to_string();
    match spec.agent {
        "claude-code" => {
            let is_official = lower_real.contains("/.local/share/claude/versions/")
                || lower_real.ends_with("/.local/bin/claude.exe")
                || lower_bin.ends_with("/.local/bin/claude.exe")
                || lower_real.contains("/.claude/local/");
            if is_official {
                let channel_note = if claude_tag == Some("stable") {
                    "通过官方安装器安装（claude update · stable 通道）"
                } else {
                    "通过官方安装器安装（claude update）"
                };
                return Some(UpdatePlan {
                    via: "self",
                    argv: vec![bin_str, "update".into()],
                    shown: "claude update".into(),
                    note: channel_note.into(),
                    extra_path_dir: None,
                    needs_target: false,
                    source: npm_source("@anthropic-ai/claude-code", claude_tag),
                });
            }
        }
        "codex" => {
            if lower_real.contains("/.codex/packages/standalone/")
                || lower_bin.contains("/openai/codex/")
            {
                return Some(UpdatePlan {
                    via: "self",
                    argv: vec![bin_str, "update".into()],
                    shown: "codex update".into(),
                    note: "通过官方独立安装器安装（codex update）".into(),
                    extra_path_dir: None,
                    needs_target: false,
                    source: npm_source("@openai/codex", None),
                });
            }
        }
        "opencode" => {
            if lower_real.contains("/.opencode/bin/") || lower_bin.contains("/.opencode/bin/") {
                let pkg = opencode_line_pkg(installed_version);
                return Some(UpdatePlan {
                    via: "self",
                    argv: vec![bin_str, "upgrade".into()],
                    shown: "opencode upgrade".into(),
                    note: "通过官方安装器安装（opencode upgrade）".into(),
                    extra_path_dir: None,
                    needs_target: true,
                    source: pkg.map(|p| npm_source(p, None)).unwrap_or(LatestSource::None),
                });
            }
        }
        "antigravity" => {
            return Some(UpdatePlan {
                via: "self",
                argv: vec![bin_str, "update".into()],
                shown: "agy update".into(),
                note: "通过官方安装器安装（agy update）".into(),
                extra_path_dir: None,
                needs_target: false,
                source: LatestSource::AgyManifest,
            });
        }
        _ => {}
    }
    None
}

fn detect_brew_updater(spec: &CliSpec, slash: &str, home: &Path) -> Option<UpdatePlan> {
    if spec.brew.is_empty() {
        return None;
    }
    for (marker, is_cask) in [("/Cellar/", false), ("/Caskroom/", true)] {
        let Some(pos) = slash.find(marker) else { continue };
        let rest = &slash[pos + marker.len()..];
        let formula = rest.split('/').next().unwrap_or("");
        if !spec.brew.contains(&formula) {
            continue;
        }
        let prefix = &slash[..pos];
        let candidate = PathBuf::from(prefix).join("bin").join("brew");
        let brew_bin = if candidate.is_file() {
            candidate
        } else {
            crate::agent_discovery::find_bin("brew", home)?
        };
        let mut argv = vec![brew_bin.to_string_lossy().to_string(), "upgrade".into()];
        let shown = if is_cask {
            argv.push("--cask".into());
            format!("brew upgrade --cask {formula}")
        } else {
            format!("brew upgrade {formula}")
        };
        argv.push(formula.to_string());
        let source = spec
            .npm
            .first()
            .map(|p| npm_source(p, None))
            .unwrap_or(LatestSource::None);
        return Some(UpdatePlan {
            via: "brew",
            argv,
            shown,
            note: "通过 Homebrew 安装".into(),
            extra_path_dir: None,
            needs_target: false,
            source,
        });
    }
    None
}

enum NodeMatch {
    Plan(UpdatePlan),
    Unmanaged(String),
    None,
}

fn detect_node_updater(
    spec: &CliSpec,
    bin: &Path,
    real: &Path,
    slash: &str,
    bin_slash: &str,
    home: &Path,
    claude_tag: Option<&str>,
) -> NodeMatch {
    let lower_combined = format!("{}|{}", slash.to_ascii_lowercase(), bin_slash.to_ascii_lowercase());

    if lower_combined.contains("/.volta/") {
        return NodeMatch::Unmanaged("通过 Volta 安装：请使用 volta install 升级".into());
    }
    if lower_combined.contains("/yarn/") || lower_combined.contains("/.yarn/") {
        return NodeMatch::Unmanaged("通过 Yarn 安装：请使用 yarn global upgrade 升级".into());
    }

    let mut matched: Option<(&str, Option<PathBuf>)> = None;
    for pkg in spec.npm {
        if let Some(modules_dir) = find_node_modules_for(pkg, bin, real, slash) {
            matched = Some((pkg, modules_dir));
            break;
        }
    }

    if matched.is_none()
        && (lower_combined.contains("/node_modules/")
            || lower_combined.contains("/npm/")
            || lower_combined.contains("/.bun/")
            || lower_combined.contains("/pnpm/")
            || lower_combined.contains("/.pnpm/"))
    {
        if let Some(first) = spec.npm.first() {
            matched = Some((first, None));
        }
    }

    let Some((pkg, modules_dir)) = matched else {
        return NodeMatch::None;
    };

    let dist_tag = claude_tag.unwrap_or("latest");
    let pkg_spec = format!("{pkg}@{dist_tag}");
    let source = npm_source(pkg, claude_tag);

    if lower_combined.contains("/.bun/") || bunx_names(bin, pkg) {
        let bun_bin = bin
            .parent()
            .map(|d| d.join(exe_name("bun")))
            .filter(|p| p.is_file())
            .or_else(|| crate::agent_discovery::find_bin("bun", home));
        let Some(bun_bin) = bun_bin else {
            return NodeMatch::Unmanaged(format!(
                "通过 Bun 安装，但未找到 bun 命令（可手动执行 bun add -g {pkg_spec}）"
            ));
        };
        let mut argv = vec![bun_bin.to_string_lossy().to_string(), "add".into(), "-g".into()];
        let shown = if spec.needs_postinstall {
            argv.push("--trust".into());
            format!("bun add -g --trust {pkg_spec}")
        } else {
            format!("bun add -g {pkg_spec}")
        };
        argv.push(pkg_spec);
        return NodeMatch::Plan(UpdatePlan {
            via: "bun",
            argv,
            shown,
            note: "通过 Bun 全局安装".into(),
            extra_path_dir: bun_bin.parent().map(Path::to_path_buf),
            needs_target: false,
            source,
        });
    }

    if lower_combined.contains("/pnpm/") || lower_combined.contains("/.pnpm/") {
        let Some(pnpm_bin) = crate::agent_discovery::find_bin("pnpm", home) else {
            return NodeMatch::Unmanaged(format!(
                "通过 pnpm 安装，但未找到 pnpm 命令（可手动执行 pnpm add -g {pkg_spec}）"
            ));
        };
        let mut argv = vec![pnpm_bin.to_string_lossy().to_string(), "add".into(), "-g".into()];
        let shown = if spec.needs_postinstall {
            argv.push(format!("--allow-build={pkg}"));
            format!("pnpm add -g --allow-build={pkg} {pkg_spec}")
        } else {
            format!("pnpm add -g {pkg_spec}")
        };
        argv.push(pkg_spec);
        return NodeMatch::Plan(UpdatePlan {
            via: "pnpm",
            argv,
            shown,
            note: "通过 pnpm 全局安装".into(),
            extra_path_dir: pnpm_bin.parent().map(Path::to_path_buf),
            needs_target: false,
            source,
        });
    }

    let prefix = npm_prefix_from(modules_dir.as_deref());
    let npm_bin = prefix
        .as_deref()
        .and_then(npm_in_prefix)
        .or_else(|| crate::agent_discovery::find_bin("npm", home));
    let npm_exec = npm_bin
        .as_ref()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| if cfg!(windows) { "npm.cmd".into() } else { "npm".into() });

    let mut argv = vec![npm_exec, "install".into(), "-g".into()];
    if let Some(ref p) = prefix {
        argv.push("--prefix".into());
        argv.push(p.to_string_lossy().to_string());
    }
    argv.push(pkg_spec.clone());

    NodeMatch::Plan(UpdatePlan {
        via: "npm",
        argv,
        shown: format!("npm install -g {pkg_spec}"),
        note: "通过 npm 全局安装".into(),
        extra_path_dir: npm_bin.and_then(|p| p.parent().map(Path::to_path_buf)),
        needs_target: false,
        source,
    })
}

fn find_node_modules_for(pkg: &str, bin: &Path, _real: &Path, slash: &str) -> Option<Option<PathBuf>> {
    let mark = format!("/node_modules/{pkg}/");
    let lower_slash = slash.to_ascii_lowercase();
    let lower_mark = mark.to_ascii_lowercase();
    if let Some(idx) = lower_slash.find(&lower_mark) {
        let modules = PathBuf::from(&slash[..idx]).join("node_modules");
        return Some(Some(modules));
    }
    if shim_names(bin, pkg) {
        let dir = bin.parent().map(|d| d.join("node_modules"));
        let valid = dir.as_ref().filter(|m| m.join(pkg).is_dir()).cloned();
        return Some(valid);
    }
    if bunx_names(bin, pkg) {
        return Some(None);
    }
    if let Some(parent) = bin.parent() {
        let candidate = parent.join("node_modules");
        if candidate.join(pkg).is_dir() {
            return Some(Some(candidate));
        }
    }
    None
}

fn npm_prefix_from(modules: Option<&Path>) -> Option<PathBuf> {
    let modules = modules?;
    let parent = modules.parent()?;
    if cfg!(windows) {
        Some(parent.to_path_buf())
    } else if parent.file_name().and_then(|n| n.to_str()) == Some("lib") {
        parent.parent().map(Path::to_path_buf)
    } else {
        None
    }
}

fn npm_in_prefix(prefix: &Path) -> Option<PathBuf> {
    let candidate = if cfg!(windows) {
        prefix.join("npm.cmd")
    } else {
        prefix.join("bin").join("npm")
    };
    candidate.is_file().then_some(candidate)
}

fn detect_python_updater(
    pypi: &str,
    bin: &Path,
    lower_real: &str,
    lower_bin: &str,
    home: &Path,
) -> Option<UpdatePlan> {
    let is_uv = lower_real.contains("/uv/tools/")
        || lower_bin.contains("/.local/bin/")
        || lower_real.contains("/.local/bin/");
    if is_uv {
        if let Some(uv) = crate::agent_discovery::find_bin("uv", home) {
            return Some(UpdatePlan {
                via: "uv",
                argv: vec![
                    uv.to_string_lossy().to_string(),
                    "tool".into(),
                    "upgrade".into(),
                    pypi.to_string(),
                ],
                shown: format!("uv tool upgrade {pypi}"),
                note: "通过 uv tool 安装".into(),
                extra_path_dir: uv.parent().map(Path::to_path_buf),
                needs_target: false,
                source: LatestSource::PyPi(pypi.to_string()),
            });
        }
    }
    if let Some(parent) = bin.parent() {
        for pip_name in [exe_name("pip"), exe_name("pip3")] {
            let pip = parent.join(pip_name);
            if pip.is_file() {
                return Some(UpdatePlan {
                    via: "pip",
                    argv: vec![
                        pip.to_string_lossy().to_string(),
                        "install".into(),
                        "-U".into(),
                        pypi.to_string(),
                    ],
                    shown: format!("pip install -U {pypi}"),
                    note: "通过 pip 安装".into(),
                    extra_path_dir: Some(parent.to_path_buf()),
                    needs_target: false,
                    source: LatestSource::PyPi(pypi.to_string()),
                });
            }
        }
    }
    None
}

fn shim_names(bin: &Path, pkg: &str) -> bool {
    let Ok(meta) = std::fs::metadata(bin) else { return false };
    if meta.len() > 64 * 1024 {
        return false;
    }
    let Ok(bytes) = std::fs::read(bin) else { return false };
    let text = String::from_utf8_lossy(&bytes).replace('\\', "/").to_ascii_lowercase();
    text.contains(&format!("node_modules/{}/", pkg.to_ascii_lowercase()))
}

fn bunx_names(bin: &Path, pkg: &str) -> bool {
    let is_exe = bin
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
    if !is_exe {
        return false;
    }
    let bunx = bin.with_extension("bunx");
    let Ok(meta) = std::fs::metadata(&bunx) else { return false };
    if meta.len() > 64 * 1024 {
        return false;
    }
    let Ok(bytes) = std::fs::read(&bunx) else { return false };
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .collect();
    let decoded = String::from_utf16_lossy(&units).replace('\\', "/").to_ascii_lowercase();
    decoded.contains(&format!("node_modules/{}/", pkg.to_ascii_lowercase()))
}

fn exe_name(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

fn to_slash(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    raw.strip_prefix("//?/").unwrap_or(&raw).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_claude_official_self_installer() {
        let spec = super::super::version::spec_for("claude-code").unwrap();
        let home = Path::new("C:/Users/demo");
        let bin = Path::new("C:/Users/demo/.local/bin/claude.exe");
        let (plan, note, _) = resolve_plan(spec, bin, Some("2.0.31"), home);
        let plan = plan.expect("官方 .local/bin/claude.exe 应识别为 self 更新器");
        assert_eq!(plan.via, "self");
        assert_eq!(plan.shown, "claude update");
        assert!(note.contains("官方安装器"));
    }

    #[test]
    fn resolves_antigravity_and_qoder_self_updaters() {
        let home = Path::new("C:/Users/demo");

        let agy = super::super::version::spec_for("antigravity").unwrap();
        let (agy_plan, _, agy_src) = resolve_plan(agy, Path::new("C:/Users/demo/.local/bin/agy.exe"), Some("1.5.20"), home);
        assert_eq!(agy_plan.as_ref().map(|p| p.shown.as_str()), Some("agy update"));
        assert_eq!(agy_src, LatestSource::AgyManifest);

        let qoder = super::super::version::spec_for("qoder").unwrap();
        let (q_plan, _, q_src) = resolve_plan(qoder, Path::new("C:/Users/demo/.qoder/bin/qodercli.exe"), Some("1.1.100"), home);
        assert_eq!(q_plan.as_ref().map(|p| p.shown.as_str()), Some("qodercli update"));
        assert_eq!(q_src, npm_source("@qoder-ai/qodercli", None));

        let qodercn = super::super::version::spec_for("qoder-cn").unwrap();
        let (qcn_plan, _, qcn_src) = resolve_plan(qodercn, Path::new("C:/Users/demo/.qoder-cn/bin/qoderclicn.exe"), Some("1.1.100"), home);
        assert_eq!(qcn_plan.as_ref().map(|p| p.shown.as_str()), Some("qoderclicn update"));
        assert_eq!(qcn_src, LatestSource::None);
    }

    #[test]
    fn resolves_opencode_self_installer_by_major_line() {
        let spec = super::super::version::spec_for("opencode").unwrap();
        let home = Path::new("C:/Users/demo");
        let bin = Path::new("C:/Users/demo/.opencode/bin/opencode.exe");

        let (plan_v1, _, src_v1) = resolve_plan(spec, bin, Some("1.19.0"), home);
        assert_eq!(plan_v1.as_ref().unwrap().via, "self");
        assert!(plan_v1.as_ref().unwrap().needs_target);
        assert_eq!(src_v1, npm_source("opencode-ai", None));

        let (plan_v2, _, src_v2) = resolve_plan(spec, bin, Some("2.2.0"), home);
        assert_eq!(plan_v2.as_ref().unwrap().via, "self");
        assert_eq!(src_v2, npm_source("@opencode/cli", None));
    }

    #[test]
    fn resolves_windows_cmd_shim_under_npm() {
        let dir = std::env::temp_dir().join(format!(
            "jolu-shim-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let pkg_dir = dir.join("node_modules").join("@openai").join("codex");
        std::fs::create_dir_all(&pkg_dir).unwrap();
        let shim = dir.join("codex.cmd");
        std::fs::write(
            &shim,
            "@ECHO off\r\n\"%~dp0\\node_modules\\@openai\\codex\\bin\\codex.js\" %*\r\n",
        )
        .unwrap();
        let spec = super::super::version::spec_for("codex").unwrap();
        let (plan, note, src) = resolve_plan(spec, &shim, Some("0.42.0"), &dir);
        let plan = plan.expect("Windows .cmd 垫片应识别为 npm");
        assert_eq!(plan.via, "npm");
        assert_eq!(plan.shown, "npm install -g @openai/codex@latest");
        assert_eq!(src, npm_source("@openai/codex", None));
        assert!(note.contains("npm"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn volta_install_is_unmanaged_but_keeps_official_latest_source() {
        let spec = super::super::version::spec_for("codex").unwrap();
        let home = Path::new("C:/Users/demo");
        let bin = Path::new("C:/Users/demo/.volta/bin/codex.exe");
        let (plan, note, src) = resolve_plan(spec, bin, Some("0.42.0"), home);
        assert!(plan.is_none());
        assert!(note.contains("Volta"));
        assert_eq!(src, npm_source("@openai/codex", None));
    }

    #[test]
    fn kimi_selects_npm_v2_or_legacy_pypi_v1_by_version() {
        let spec = super::super::version::spec_for("kimi").unwrap();
        let home = Path::new("C:/Users/demo");
        let bin = Path::new("C:/Users/demo/AppData/Roaming/npm/node_modules/@moonshot-ai/kimi-code/bin/kimi.js");
        let (plan_v2, _, src_v2) = resolve_plan(spec, bin, Some("2.8.0"), home);
        assert_eq!(
            plan_v2.as_ref().map(|p| p.shown.as_str()),
            Some("npm install -g @moonshot-ai/kimi-code@latest")
        );
        assert_eq!(src_v2, npm_source("@moonshot-ai/kimi-code", None));

        let unknown_bin = Path::new("C:/Program Files/Kimi/kimi.exe");
        let (_, _, src_v1) = resolve_plan(spec, unknown_bin, Some("1.50.0"), home);
        assert_eq!(src_v1, LatestSource::PyPi("kimi-cli".into()));
    }

    #[test]
    fn resolves_uv_tool_for_kimi_v1() {
        let dir = std::env::temp_dir().join(format!(
            "jolu-uv-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let uv_dir = dir.join(".local").join("bin");
        std::fs::create_dir_all(&uv_dir).unwrap();
        let uv_bin = uv_dir.join(exe_name("uv"));
        std::fs::write(&uv_bin, b"").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&uv_bin, std::fs::Permissions::from_mode(0o755));
        }

        let spec = super::super::version::spec_for("kimi").unwrap();
        let bin = dir
            .join(".local")
            .join("share")
            .join("uv")
            .join("tools")
            .join("kimi-cli")
            .join("Scripts")
            .join(exe_name("kimi"));
        let (plan, note, src) = resolve_plan(spec, &bin, Some("1.50.0"), &dir);
        let plan = plan.expect("uv tool 路径应识别为 uv 更新");
        assert_eq!(plan.via, "uv");
        assert_eq!(plan.shown, "uv tool upgrade kimi-cli");
        assert!(note.contains("uv"));
        assert_eq!(src, LatestSource::PyPi("kimi-cli".into()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn desktop_plan_honors_updatable_false() {
        let spec = super::super::version::spec_for("antigravity-desktop").unwrap();
        let installed = super::super::desktop::DesktopInstall {
            version: "1.0.0".into(),
            winget_id: "Google.Antigravity",
        };
        let (plan, _, src) = resolve_desktop_plan(spec, &installed, Path::new("."));
        assert!(plan.is_none());
        assert_eq!(src, LatestSource::None);
    }
}
