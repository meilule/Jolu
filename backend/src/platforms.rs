//! 前后端共用的平台目录。来源是否存在由本机检测决定，不能由图标推断。
use serde::Deserialize;
use std::sync::LazyLock;

#[derive(Deserialize)]
pub struct Platform {
    pub id: String,
    pub name: String,
    pub capabilities: Vec<String>,
    pub limitation: Option<String>,
}

static CATALOG: LazyLock<Vec<Platform>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../frontend/src/lib/platformCatalog.json"))
        .expect("随程序打包的平台目录必须有效")
});

pub fn get(id: &str) -> Option<&'static Platform> {
    CATALOG.iter().find(|p| p.id == id)
}
/// 目录里的全部平台 id（实时监听与注册表一致性共用，避免各处手写白名单遗漏新平台）。
pub fn ids() -> Vec<String> {
    CATALOG.iter().map(|p| p.id.clone()).collect()
}
pub fn known(id: &str) -> bool {
    get(id).is_some()
}
/// 使用本机来源的平台。自定义供应商（`custom`）与浏览器/Key 混合云平台（`mimo` / `minimax` / `codearts`）不属于本机来源。
pub fn native(id: &str) -> bool {
    known(id) && !matches!(id, "claude" | "codex" | "custom" | "mimo" | "minimax" | "codearts")
}
pub fn uses_native_quota(platform: &str, kind: &str) -> bool {
    native(platform) && kind == "auth"
}
pub fn supports(id: &str, capability: &str) -> bool {
    get(id).is_some_and(|p| p.capabilities.iter().any(|c| c == capability))
}
pub fn limitation(id: &str) -> String {
    get(id)
        .and_then(|p| p.limitation.clone())
        .unwrap_or_else(|| "该平台未提供此项数据".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn api_plan_quota_is_not_blocked_by_native_platform() {
        for p in ["zcode","opencode","gemini","grok","qoder","workbuddy","trae"] {
            assert!(!uses_native_quota(p,"api"));
            assert!(uses_native_quota(p,"auth"));
        }
    }
    #[test]
    fn all_fifteen_platforms_have_unique_ids() {
        assert_eq!(CATALOG.len(), 20);
        for id in [
            "claude",
            "codex",
            "gemini",
            "grok",
            "opencode",
            "zcode",
            "trae",
            "qoder",
            "workbuddy",
            "ollama",
            "croli",
            "custom",
            "antigravity",
            "kimi",
            "pi",
            "dsh",
            "qwen",
            "mimo",
            "minimax",
            "codearts",
        ] {
            assert_eq!(CATALOG.iter().filter(|p| p.id == id).count(), 1);
        }
        assert!(!known("tare"));
        assert!(!supports("trae", "local_sessions"));
        assert!(supports("opencode","local_sessions"));
        for id in ["kimi", "pi", "dsh", "qwen"] {
            assert!(known(id) && native(id) && supports(id, "local_sessions"));
            assert!(!supports(id, "auth_connection") && !supports(id, "subscription_quota"));
        }
        // Antigravity 由 agy 自己登录并向 Google 查额度：Jolu 不代管授权，但额度照常展示
        assert!(known("antigravity") && native("antigravity"));
        assert!(supports("antigravity", "local_sessions"));
        assert!(!supports("antigravity", "auth_connection"));
        assert!(supports("antigravity", "subscription_quota"));
        // 自定义供应商只有用户填写的 API Key 连接，不是本机来源平台
        assert!(known("custom") && !native("custom"));
        assert!(supports("custom", "api_connection") && !supports("custom", "local_sessions"));
    }
}
