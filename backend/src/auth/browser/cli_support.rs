//! 官方 CLI 浏览器授权的跨平台辅助：命令定位（macOS / Linux）、子进程 PATH、钥匙串新条目比对、
//! 从 CLI 输出里提取授权链接。全部是纯逻辑或只读文件系统，便于在 Windows 上单测。
#![cfg_attr(windows, allow(dead_code))]

use std::path::{Path, PathBuf};

/// 链接长度上限：官方授权链接通常 1–2 KB，超长的一律不信任。
const URL_LIMIT: usize = 8192;

/// 各平台可接受的授权页主机。只认官方域名，避免把输出里的文档链接、代理地址当成授权链接。
fn allowed_host(platform: &str, host: &str) -> bool {
    match platform {
        "claude" => matches!(host, "claude.ai" | "claude.com" | "console.anthropic.com" | "platform.claude.com"),
        "codex" | "opencode" => host == "auth.openai.com",
        "gemini" => host == "accounts.google.com",
        _ => false,
    }
}

/// 从一行 CLI 输出里取第一个符合平台白名单的 https 授权链接。
pub(crate) fn extract_login_url(line: &str, platform: &str) -> Option<String> {
    let mut rest = line;
    while let Some(start) = rest.find("https://") {
        let candidate = &rest[start..];
        let end = candidate.find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`')).unwrap_or(candidate.len());
        let raw = candidate[..end].trim_end_matches(['.', ',', ';', ')', ']']);
        if raw.len() <= URL_LIMIT && !raw.chars().any(char::is_control) {
            if let Ok(url) = reqwest::Url::parse(raw) {
                let official = url.scheme() == "https" && url.username().is_empty() && url.password().is_none()
                    && url.port().is_none_or(|port| port == 443)
                    && url.host_str().is_some_and(|host| allowed_host(platform, &host.to_ascii_lowercase()));
                if official { return Some(url.to_string()); }
            }
        }
        // 跳过整个被拒的链接，避免把它内部嵌套的官方地址当成独立链接。
        rest = &candidate[end..];
    }
    None
}

/// 文件以 `#!` 开头即为脚本（npm 装的 Node 包装、shell 包装）。
pub(crate) fn is_script(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 2];
    std::fs::File::open(path).and_then(|mut file| file.read_exact(&mut head)).is_ok() && &head == b"#!"
}

/// 从 npm 全局命令（通常是指向包内脚本的符号链接）找回包根目录，例如 `@openai/codex`。
pub(crate) fn npm_package_root(bin: &Path, scope: &str, name: &str) -> Option<PathBuf> {
    let resolved = std::fs::canonicalize(bin).ok()?;
    resolved.ancestors().find(|dir| {
        dir.file_name().is_some_and(|n| n == name) && dir.parent().and_then(Path::file_name).is_some_and(|n| n == scope)
    }).map(Path::to_path_buf)
}

/// 当前机器对应的 Codex 原生包名与目标三元组（npm 的 `@openai/codex-<os>-<arch>`）。
fn codex_target() -> (&'static str, &'static str) {
    match (cfg!(target_os = "macos"), cfg!(target_arch = "aarch64")) {
        (true, true) => ("codex-darwin-arm64", "aarch64-apple-darwin"),
        (true, false) => ("codex-darwin-x64", "x86_64-apple-darwin"),
        (false, true) => ("codex-linux-arm64", "aarch64-unknown-linux-musl"),
        (false, false) => ("codex-linux-x64", "x86_64-unknown-linux-musl"),
    }
}

/// npm 版 Codex 的原生二进制。优先用它而不是 Node 包装脚本：取消授权时结束的就是登录进程本身，
/// 不会留下占着 1455 端口的孤儿进程。
pub(crate) fn codex_native_in(package: &Path) -> Option<PathBuf> {
    let (platform_package, triple) = codex_target();
    let vendors = [
        package.join("node_modules/@openai").join(platform_package).join("vendor"),
        package.parent()?.join(platform_package).join("vendor"),
        package.join("vendor"),
    ];
    vendors.iter().flat_map(|vendor| [vendor.join(triple).join("codex/codex"), vendor.join(triple).join("bin/codex")])
        .find(|path| path.is_file() && !is_script(path))
}

/// 子进程 PATH：命令所在目录与 node 所在目录放最前，再接当前 PATH 和兜底目录，去重。
/// mac 应用从访达启动时 PATH 只有系统目录，`#!/usr/bin/env node` 的脚本否则会找不到 node。
pub(crate) fn child_path(front: &[PathBuf], current: Option<&std::ffi::OsStr>, fallback: &[PathBuf]) -> Option<std::ffi::OsString> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let current: Vec<PathBuf> = current.map(|path| std::env::split_paths(path).collect()).unwrap_or_default();
    for dir in front.iter().cloned().chain(current).chain(fallback.iter().cloned()) {
        if !dir.as_os_str().is_empty() && !dirs.contains(&dir) { dirs.push(dir); }
    }
    std::env::join_paths(dirs).ok()
}

/// 授权后新出现的钥匙串条目：只取授权前不存在的，授权前已有的一律不碰。
pub(crate) fn new_entries(before: &[(String, Option<String>)], after: &[(String, Option<String>)]) -> Vec<(String, Option<String>)> {
    after.iter().filter(|entry| !before.contains(entry)).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_login_url_accepts_only_official_https_hosts() {
        let codex = "  https://auth.openai.com/oauth/authorize?client_id=synthetic&state=s1";
        assert_eq!(extract_login_url(codex, "codex").as_deref(), Some("https://auth.openai.com/oauth/authorize?client_id=synthetic&state=s1"));
        assert_eq!(extract_login_url(codex, "opencode").as_deref(), Some("https://auth.openai.com/oauth/authorize?client_id=synthetic&state=s1"));
        assert!(extract_login_url("Starting local login server on http://localhost:1455.", "codex").is_none());
        assert!(extract_login_url("https://evil.example/https://auth.openai.com/x", "codex").is_none(), "主机必须是官方域名");
        assert!(extract_login_url("https://auth.openai.com.evil.example/x", "codex").is_none());
        assert!(extract_login_url("https://user@auth.openai.com/x", "codex").is_none());
        assert!(extract_login_url("https://auth.openai.com:8443/x", "codex").is_none());
        assert_eq!(extract_login_url("visit: https://claude.ai/oauth/authorize?code=true&state=s2.", "claude").as_deref(), Some("https://claude.ai/oauth/authorize?code=true&state=s2"));
        assert!(extract_login_url("https://claude.ai/oauth/authorize", "codex").is_none(), "不能跨平台");
        assert!(extract_login_url("see https://docs.anthropic.com then https://claude.ai/oauth/authorize?x=1", "claude").is_some_and(|url| url.starts_with("https://claude.ai/")));
        assert!(extract_login_url("\"https://accounts.google.com/o/oauth2/v2/auth?client_id=x\"", "gemini").is_some());
        let long = format!("https://auth.openai.com/{}", "a".repeat(URL_LIMIT));
        assert!(extract_login_url(&long, "codex").is_none());
        assert!(extract_login_url("no link here", "claude").is_none());
    }

    #[test]
    fn new_entries_only_returns_items_created_after_start() {
        let entry = |service: &str, account: Option<&str>| (service.to_string(), account.map(str::to_string));
        let before = vec![entry("Claude Code-credentials", Some("me")), entry("Claude Code-credentials-aaaa", Some("me"))];
        let after = vec![entry("Claude Code-credentials", Some("me")), entry("Claude Code-credentials-aaaa", Some("me")), entry("Claude Code-credentials-bbbb", Some("me"))];
        assert_eq!(new_entries(&before, &after), vec![entry("Claude Code-credentials-bbbb", Some("me"))]);
        assert!(new_entries(&after, &before).is_empty());
    }

    #[test]
    fn child_path_puts_tool_dirs_first_and_dedupes() {
        let (tool, node, sys) = (PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/Users/x/.volta/bin"), PathBuf::from("/usr/bin"));
        let current = std::env::join_paths([sys.clone(), tool.clone()]).unwrap();
        let joined = child_path(&[tool.clone(), node.clone()], Some(&current), &[tool.clone(), PathBuf::from("/usr/local/bin")]).unwrap();
        let dirs: Vec<PathBuf> = std::env::split_paths(&joined).collect();
        assert_eq!(dirs, vec![tool, node, sys, PathBuf::from("/usr/local/bin")]);
    }

    #[test]
    fn npm_package_and_codex_native_binary_are_found() {
        let root = std::env::temp_dir().join(format!("jolu-cli-support-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let package = root.join("lib/node_modules/@openai/codex");
        std::fs::create_dir_all(package.join("bin")).unwrap();
        std::fs::write(package.join("bin/codex.js"), b"#!/usr/bin/env node\n").unwrap();
        assert!(is_script(&package.join("bin/codex.js")));
        assert_eq!(npm_package_root(&package.join("bin/codex.js"), "@openai", "codex"), std::fs::canonicalize(&package).ok());
        assert!(codex_native_in(&package).is_none());
        let (platform_package, triple) = codex_target();
        let native = package.parent().unwrap().join(platform_package).join("vendor").join(triple).join("codex");
        std::fs::create_dir_all(&native).unwrap();
        std::fs::write(native.join("codex"), b"\x7fELF").unwrap();
        assert_eq!(codex_native_in(&package), Some(native.join("codex")));
        assert!(!is_script(&native.join("codex")));
        let _ = std::fs::remove_dir_all(&root);
    }
}
