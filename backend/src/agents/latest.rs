//! Agent 官方最新版本查询、通道解析、SemVer 比较与结果缓存。
//!
//! 支持的官方版本来源：
//! - npm registry（优先轻量 `/-/package/<pkg>/dist-tags`，尊重 `~/.npmrc` 镜像与 Claude Code `stable` 通道）；
//! - Antigravity CLI 官方自动更新清单（`manifests/<os>_<arch>.json`）；
//! - PyPI（旧版 Python `kimi-cli`）；
//! - Windows `winget` 官方源（ZCode / WorkBuddy / Qoder Desktop / VS Code）。
//!
//! 缓存策略：成功缓存 6 小时，失败退避 15 分钟并保留上次已知版本号。

use std::collections::HashMap;
use std::path::Path;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use super::desktop;
use super::version::parse_version;

const LATEST_OK_TTL: Duration = Duration::from_secs(6 * 3600);
const LATEST_FAIL_TTL: Duration = Duration::from_secs(15 * 60);
const FETCH_TIMEOUT: Duration = Duration::from_secs(6);
const DEFAULT_NPM_REGISTRY: &str = "https://registry.npmjs.org";
const AGY_MANIFEST_BASE: &str =
    "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LatestSource {
    None,
    /// npm 包 + 可选 dist-tag（如 Claude Code 选了 stable 通道）
    Npm { pkg: String, tag: Option<String> },
    PyPi(String),
    /// Antigravity CLI 官方自动更新清单
    AgyManifest,
    /// Windows winget 官方源
    Winget(String),
}

pub(crate) fn npm_source(pkg: &str, tag: Option<&str>) -> LatestSource {
    LatestSource::Npm {
        pkg: pkg.to_string(),
        tag: tag.map(str::to_string),
    }
}

/* ─────────────────────────── SemVer 比较 ─────────────────────────── */

/// 判断 `latest` 是否严格新于 `current`（数字段逐位比，正式版新于同号预发布版）。
pub(crate) fn is_newer(latest: &str, current: &str) -> bool {
    let a = latest.trim().trim_start_matches(['v', 'V']);
    let b = current.trim().trim_start_matches(['v', 'V']);
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let (a_num, a_pre) = split_pre(a);
    let (b_num, b_pre) = split_pre(b);
    let xs: Vec<&str> = a_num.split('.').collect();
    let ys: Vec<&str> = b_num.split('.').collect();
    let max_len = xs.len().max(ys.len());
    for i in 0..max_len {
        let p = xs.get(i).and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
        let q = ys.get(i).and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
        if p != q {
            return p > q;
        }
    }
    match (a_pre, b_pre) {
        (x, y) if x == y => false,
        ("", _) => true,
        (_, "") => false,
        (x, y) => pre_newer(x, y),
    }
}

fn split_pre(version: &str) -> (&str, &str) {
    let clean = version.split('+').next().unwrap_or(version);
    match clean.split_once('-') {
        Some((num, pre)) => (num, pre),
        None => (clean, ""),
    }
}

fn pre_newer(a: &str, b: &str) -> bool {
    let xs: Vec<&str> = a.split('.').collect();
    let ys: Vec<&str> = b.split('.').collect();
    for (x, y) in xs.iter().zip(ys.iter()) {
        match (x.parse::<u64>(), y.parse::<u64>()) {
            (Ok(p), Ok(q)) if p != q => return p > q,
            (Ok(_), Ok(_)) => continue,
            _ if x != y => return x > y,
            _ => continue,
        }
    }
    xs.len() > ys.len()
}

/* ─────────────────────────── Claude 更新通道 ─────────────────────────── */

/// 读取 `~/.claude/settings.json` 里的 `autoUpdatesChannel`（对齐 cc-switch #7102）。
/// 只有明确设为 `stable` 时返回 `Some("stable")`；其它值按 `latest` 处理。
pub(crate) fn claude_update_channel() -> Option<String> {
    let path = crate::creds::claude_dir()?.join("settings.json");
    let text = std::fs::read_to_string(path).ok()?;
    parse_claude_update_channel(&text)
}

pub(crate) fn parse_claude_update_channel(text: &str) -> Option<String> {
    let root: serde_json::Value = serde_json::from_str(text).ok()?;
    let channel = root.get("autoUpdatesChannel")?.as_str()?.trim().to_ascii_lowercase();
    (channel == "stable").then_some(channel)
}

/* ─────────────────────────── 官方最新版本查询与缓存 ─────────────────────────── */

struct LatestEntry {
    version: Option<String>,
    error: Option<String>,
    at: Instant,
    ok: bool,
}

static LATEST_CACHE: LazyLock<Mutex<HashMap<String, LatestEntry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn clear_latest_cache() {
    if let Ok(mut map) = LATEST_CACHE.lock() {
        map.clear();
    }
}

/// 查询官方最新版本号（带 6 小时成功缓存 / 15 分钟失败退避）。
pub(crate) fn fetch_latest_cached(source: &LatestSource, home: &Path) -> (Option<String>, Option<String>) {
    let key = match source {
        LatestSource::None => return (None, None),
        LatestSource::Npm { pkg, tag } => format!("npm:{pkg}:{}", tag.as_deref().unwrap_or("latest")),
        LatestSource::PyPi(pkg) => format!("pypi:{pkg}"),
        LatestSource::AgyManifest => "agy:manifest".to_string(),
        LatestSource::Winget(id) => format!("winget:{id}"),
    };
    {
        let cache = LATEST_CACHE.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(entry) = cache.get(&key) {
            let ttl = if entry.ok { LATEST_OK_TTL } else { LATEST_FAIL_TTL };
            if entry.at.elapsed() < ttl {
                return (entry.version.clone(), entry.error.clone());
            }
        }
    }
    let result = match source {
        LatestSource::None => return (None, None),
        LatestSource::Npm { pkg, tag } => fetch_npm_latest(pkg, tag.as_deref(), home),
        LatestSource::PyPi(pkg) => fetch_pypi_latest(pkg),
        LatestSource::AgyManifest => fetch_agy_manifest_latest(),
        LatestSource::Winget(id) => desktop::fetch_winget_latest(id, home),
    };
    let mut cache = LATEST_CACHE.lock().unwrap_or_else(|p| p.into_inner());
    match result {
        Ok(version) => {
            cache.insert(
                key,
                LatestEntry {
                    version: Some(version.clone()),
                    error: None,
                    at: Instant::now(),
                    ok: true,
                },
            );
            (Some(version), None)
        }
        Err(error) => {
            let kept = cache.get(&key).and_then(|e| e.version.clone());
            cache.insert(
                key,
                LatestEntry {
                    version: kept.clone(),
                    error: Some(error.clone()),
                    at: Instant::now(),
                    ok: false,
                },
            );
            (kept, Some(error))
        }
    }
}

fn npm_registry_base(home: &Path) -> String {
    if let Ok(env) = std::env::var("NPM_CONFIG_REGISTRY") {
        let trimmed = env.trim().trim_end_matches('/');
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            return trimmed.to_string();
        }
    }
    if let Ok(text) = std::fs::read_to_string(home.join(".npmrc")) {
        if let Some(url) = parse_npmrc_registry(&text) {
            return url;
        }
    }
    DEFAULT_NPM_REGISTRY.to_string()
}

pub(crate) fn parse_npmrc_registry(text: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else { continue };
        if key.trim().eq_ignore_ascii_case("registry") {
            let url = value.trim().trim_matches('"').trim_matches('\'').trim_end_matches('/');
            if url.starts_with("http://") || url.starts_with("https://") {
                return Some(url.to_string());
            }
        }
    }
    None
}

/// 优先走轻量 `/-/package/<pkg>/dist-tags`（同时支持 `stable` / `latest`），不支持该端点的镜像再回退 `/<pkg>/latest`。
fn fetch_npm_latest(pkg: &str, tag: Option<&str>, home: &Path) -> Result<String, String> {
    let base = npm_registry_base(home);
    let client = crate::net::blocking_builder()
        .timeout(FETCH_TIMEOUT)
        .build()
        .map_err(|e| format!("创建网络客户端失败：{e}"))?;

    let encoded = pkg.replace('/', "%2f");
    let tags_url = format!("{base}/-/package/{encoded}/dist-tags");
    if let Ok(resp) = client
        .get(&tags_url)
        .header("Accept", "application/json")
        .header("User-Agent", "Jolu")
        .send()
    {
        if resp.status().is_success() {
            if let Ok(tags) = resp.json::<serde_json::Map<String, serde_json::Value>>() {
                if let Some(ver) = pick_npm_dist_tag(&tags, tag) {
                    return Ok(ver);
                }
            }
        }
    }

    let wanted_tag = tag.unwrap_or("latest");
    let fallback_url = format!("{base}/{pkg}/{wanted_tag}");
    let resp = client
        .get(&fallback_url)
        .header("Accept", "application/json")
        .header("User-Agent", "Jolu")
        .send()
        .map_err(|e| format!("查询 {pkg} 最新版本失败：{e}"))?;
    if !resp.status().is_success() {
        return Err(format!("查询 {pkg} 最新版本失败（HTTP {}）", resp.status().as_u16()));
    }
    let body: serde_json::Value = resp
        .json()
        .map_err(|e| format!("解析 {pkg} 版本响应失败：{e}"))?;
    body.get("version")
        .and_then(|v| v.as_str())
        .and_then(parse_version)
        .ok_or_else(|| format!("{pkg} 响应缺少有效版本号"))
}

pub(crate) fn pick_npm_dist_tag(
    tags: &serde_json::Map<String, serde_json::Value>,
    preferred: Option<&str>,
) -> Option<String> {
    if let Some(tag) = preferred {
        if let Some(v) = tags.get(tag).and_then(|v| v.as_str()).and_then(parse_version) {
            return Some(v);
        }
    }
    tags.get("latest")
        .and_then(|v| v.as_str())
        .and_then(parse_version)
}

fn fetch_agy_manifest_latest() -> Result<String, String> {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        "linux" => "linux",
        "windows" => "windows",
        other => return Err(format!("不支持的操作系统：{other}")),
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => return Err(format!("不支持的处理器架构：{other}")),
    };
    let url = format!("{AGY_MANIFEST_BASE}/{os}_{arch}.json");
    let client = crate::net::blocking_builder()
        .timeout(FETCH_TIMEOUT)
        .build()
        .map_err(|e| format!("创建网络客户端失败：{e}"))?;
    let resp = client
        .get(&url)
        .header("Accept", "application/json")
        .header("User-Agent", "Jolu")
        .send()
        .map_err(|e| format!("查询 Antigravity CLI 清单失败：{e}"))?;
    if !resp.status().is_success() {
        return Err(format!("查询 Antigravity CLI 清单失败（HTTP {}）", resp.status().as_u16()));
    }
    let body: serde_json::Value = resp
        .json()
        .map_err(|e| format!("解析 Antigravity CLI 清单失败：{e}"))?;
    body.get("version")
        .and_then(|v| v.as_str())
        .and_then(parse_version)
        .ok_or_else(|| "Antigravity CLI 清单缺少有效版本号".into())
}

fn fetch_pypi_latest(pkg: &str) -> Result<String, String> {
    let url = format!("https://pypi.org/pypi/{pkg}/json");
    let client = crate::net::blocking_builder()
        .timeout(FETCH_TIMEOUT)
        .build()
        .map_err(|e| format!("创建网络客户端失败：{e}"))?;
    let resp = client
        .get(&url)
        .header("Accept", "application/json")
        .header("User-Agent", "Jolu")
        .send()
        .map_err(|e| format!("查询 {pkg} 最新版本失败：{e}"))?;
    if !resp.status().is_success() {
        return Err(format!("查询 {pkg} 最新版本失败（HTTP {}）", resp.status().as_u16()));
    }
    let body: serde_json::Value = resp
        .json()
        .map_err(|e| format!("解析 {pkg} 版本响应失败：{e}"))?;
    body.pointer("/info/version")
        .and_then(|v| v.as_str())
        .and_then(parse_version)
        .ok_or_else(|| format!("{pkg} 响应缺少有效版本号"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_releases_and_prereleases() {
        assert!(is_newer("2.1.0", "2.0.99"));
        assert!(is_newer("v2.0.32", "2.0.31"));
        assert!(is_newer("1.0.87", "1.0.87-0"));
        assert!(is_newer("1.0.87-beta.2", "1.0.87-beta.1"));
        assert!(!is_newer("2.0.31", "2.0.31"));
        assert!(!is_newer("2.0.30", "2.0.31"));
        assert!(!is_newer("1.0.87-0", "1.0.87"));
        assert!(!is_newer("", "1.0.0"));
    }

    #[test]
    fn npmrc_registry_parsing_ignores_comments_and_quotes() {
        let rc = "# comment\n; semi\nregistry = \"https://registry.npmmirror.com/\"\n";
        assert_eq!(
            parse_npmrc_registry(rc).as_deref(),
            Some("https://registry.npmmirror.com")
        );
        assert_eq!(parse_npmrc_registry("other=1\n"), None);
    }

    #[test]
    fn claude_channel_and_dist_tag_selection_respect_stable() {
        assert_eq!(
            parse_claude_update_channel(r#"{"autoUpdatesChannel":"stable"}"#).as_deref(),
            Some("stable")
        );
        assert_eq!(parse_claude_update_channel(r#"{"autoUpdatesChannel":"latest"}"#), None);
        let tags = serde_json::json!({"latest": "2.1.337", "stable": "2.1.310"});
        let map = tags.as_object().unwrap();
        assert_eq!(pick_npm_dist_tag(map, Some("stable")).as_deref(), Some("2.1.310"));
        assert_eq!(pick_npm_dist_tag(map, None).as_deref(), Some("2.1.337"));
    }
}
