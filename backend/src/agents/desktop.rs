//! 桌面客户端 Agent 的本机版本识别（Windows 卸载注册表）与 `winget` 更新支持。
//!
//! 适用对象：ZCode、WorkBuddy、VS Code 等由官方桌面客户端分发、没有独立 npm CLI 的工具。
//! - 本机版本：读取 Windows `Uninstall` 注册表（`HKCU` + `HKLM`，含 32/64 位视图），与 `zcode_version.rs` 同源；
//! - 官方最新版：调用本机 `winget show --id <ID> --exact --accept-source-agreements` 解析版本（不依赖界面语言，兼容中英文输出）；
//! - 一键升级：调用 `winget upgrade --id <ID> --exact --accept-source-agreements --accept-package-agreements`。
//!
//! 非 Windows 平台或本机未安装 `winget` 时静默降级为不支持，不猜版本号也不伪造命令。

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use super::version::parse_version;

const WINGET_SHOW_TIMEOUT: Duration = Duration::from_secs(12);

/// 一项桌面客户端的注册表匹配规则与对应 winget 包 ID。
#[derive(Debug, Clone, Copy)]
pub(crate) struct DesktopVariant {
    /// Windows 卸载注册表 `DisplayName` 前缀（大小写不敏感匹配）
    pub display_prefix: &'static str,
    /// Microsoft winget 精确包 ID
    pub winget_id: &'static str,
}

/// 探测到的桌面客户端安装信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DesktopInstall {
    pub version: String,
    pub winget_id: &'static str,
}

/// 查找本机 `winget` 可执行文件。
pub(crate) fn find_winget(home: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        crate::agent_discovery::find_bin("winget", home)
    }
    #[cfg(not(windows))]
    {
        let _ = home;
        None
    }
}

/// 按变体顺序检测本机是否安装了该桌面客户端（先匹配更具体的前缀，如 `WorkBuddy AI` 先于 `WorkBuddy`）。
pub(crate) fn detect_installed(variants: &[DesktopVariant]) -> Option<DesktopInstall> {
    #[cfg(windows)]
    {
        let entries = read_uninstall_entries();
        for variant in variants {
            let prefix_lower = variant.display_prefix.to_ascii_lowercase();
            if let Some((_, version)) = entries.iter().find(|(name, _)| {
                let trimmed = name.trim_start().to_ascii_lowercase();
                trimmed.starts_with(&prefix_lower)
            }) {
                let parsed = parse_version(version).unwrap_or_else(|| version.trim().to_string());
                if !parsed.is_empty() {
                    return Some(DesktopInstall {
                        version: parsed,
                        winget_id: variant.winget_id,
                    });
                }
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        let _ = variants;
        None
    }
}

/// 通过 `winget show` 查询官方源中的最新版本号。
pub(crate) fn fetch_winget_latest(winget_id: &str, home: &Path) -> Result<String, String> {
    let winget = find_winget(home).ok_or_else(|| "本机未安装 winget".to_string())?;
    let mut cmd = Command::new(&winget);
    cmd.args(["show", "--id", winget_id, "--exact", "--accept-source-agreements"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动 winget 失败：{e}"))?;
    let stdout_pipe = child.stdout.take();
    let reader = std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = Vec::new();
        if let Some(mut pipe) = stdout_pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    });
    let status = crate::proc::wait_or_kill_tree(&mut child, WINGET_SHOW_TIMEOUT, Duration::from_millis(30));
    let output = reader.join().unwrap_or_default();
    let Some(status) = status else {
        return Err(format!("查询 winget {winget_id} 超时"));
    };
    if !status.success() {
        return Err(format!("winget 未找到 {winget_id}"));
    }
    parse_winget_show_version(&output)
        .ok_or_else(|| format!("无法从 winget 输出解析 {winget_id} 版本号"))
}

/// 从 `winget show` 输出中解析 `Version:` / `版本:` 行的版本号（兼容中英文与多语言）。
pub(crate) fn parse_winget_show_version(output: &str) -> Option<String> {
    for raw_line in output.lines() {
        let line = raw_line.trim();
        let Some((label, value)) = line.split_once(':').or_else(|| line.split_once('：')) else {
            continue;
        };
        let label_clean = label.trim().to_ascii_lowercase();
        if matches!(
            label_clean.as_str(),
            "version" | "版本" | "バージョン" | "버전" | "versión" | "versione"
        ) {
            if let Some(ver) = parse_version(value.trim()) {
                return Some(ver);
            }
        }
    }
    None
}

/// 构造 `winget upgrade` 的执行参数与展示命令。
pub(crate) fn winget_upgrade_argv(winget: &Path, winget_id: &str) -> (Vec<String>, String) {
    let argv = vec![
        winget.to_string_lossy().to_string(),
        "upgrade".into(),
        "--id".into(),
        winget_id.to_string(),
        "--exact".into(),
        "--accept-source-agreements".into(),
        "--accept-package-agreements".into(),
    ];
    let shown = format!("winget upgrade --id {winget_id} --exact");
    (argv, shown)
}

#[cfg(windows)]
fn read_uninstall_entries() -> Vec<(String, String)> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
        HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_SZ,
    };

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn read_str(key: HKEY, name: &str) -> Option<String> {
        let name = wide(name);
        let mut buffer = vec![0u16; 512];
        let mut size = (buffer.len() * 2) as u32;
        let status = unsafe {
            RegGetValueW(
                key,
                std::ptr::null(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if status != 0 {
            return None;
        }
        let len = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
        Some(String::from_utf16_lossy(&buffer[..len]))
    }

    let paths = [
        r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
        r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
    ];
    let mut results = Vec::new();
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        for sub in paths {
            let path = wide(sub);
            let mut uninstall: HKEY = std::ptr::null_mut();
            if unsafe { RegOpenKeyExW(root, path.as_ptr(), 0, KEY_READ, &mut uninstall) } != 0 {
                continue;
            }
            for index in 0.. {
                let mut name = vec![0u16; 256];
                let mut len = name.len() as u32;
                let status = unsafe {
                    RegEnumKeyExW(
                        uninstall,
                        index,
                        name.as_mut_ptr(),
                        &mut len,
                        std::ptr::null(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                    )
                };
                if status != 0 {
                    break;
                }
                let mut entry: HKEY = std::ptr::null_mut();
                if unsafe { RegOpenKeyExW(uninstall, name.as_ptr(), 0, KEY_READ, &mut entry) } != 0
                {
                    continue;
                }
                if let (Some(display), Some(version)) =
                    (read_str(entry, "DisplayName"), read_str(entry, "DisplayVersion"))
                {
                    if !display.trim().is_empty() && !version.trim().is_empty() {
                        results.push((display, version));
                    }
                }
                unsafe { RegCloseKey(entry) };
            }
            unsafe { RegCloseKey(uninstall) };
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_winget_show_version_in_chinese_and_english() {
        let zh = "已找到 Z Code [ZhipuAI.ZCode]\n版本: 4.1.2\n发布者: Z.AI\n";
        assert_eq!(parse_winget_show_version(zh).as_deref(), Some("4.1.2"));

        let en = "Found Antigravity CLI [Google.AntigravityCLI]\nVersion: 1.5.25\nPublisher: Google\n";
        assert_eq!(parse_winget_show_version(en).as_deref(), Some("1.5.25"));

        assert_eq!(parse_winget_show_version("No package found"), None);
    }

    #[test]
    fn builds_exact_winget_upgrade_command() {
        let (argv, shown) = winget_upgrade_argv(Path::new("C:/Windows/winget.exe"), "ZhipuAI.ZCode");
        assert_eq!(shown, "winget upgrade --id ZhipuAI.ZCode --exact");
        assert!(argv.contains(&"--accept-package-agreements".to_string()));
        assert!(argv.contains(&"ZhipuAI.ZCode".to_string()));
    }
}
