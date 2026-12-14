//! 账号汇聚网关（模块 J）：把 `connections` 表里已登记的订阅与 API Key
//! 汇成统一模型源，各 CLI 工具把 base_url 指向本机网关后按 `slug/model` 取用。
//!
//! 设计依据：`docs/plans/2026-10-29-magpie-style-gateway-design.md`。
//!
//! 纪律：
//! - **与观测模式严格分流**：观测模式（`proxy.rs`）保持零转换透传与「不注入凭证」；
//!   网关模式在 [`crate::gateway`] 内改写凭证与模型名，两条数据路径不共用 `forward()`。
//! - **凭证只进不出**：上游凭证仅存在后端内存与 `connections` 表，DTO / 日志 / 导出
//!   一律只有掩码（沿用 `connections.rs` 的纪律）。
//! - **同协议直通优先**：`connections.protocol` 已声明每个连接的协议；跨协议组合
//!   返回明确的 400 引导换端点，不做静默翻译（协议转换是后续扩展位）。

pub mod activity;
pub mod adapter;
pub(crate) mod antigravity_models;
pub mod access;
pub mod allow;
pub mod base64_input;
pub mod budget;
pub(crate) mod settlement;
pub mod key_slots;
pub(crate) mod chat_compat;
pub(crate) mod model_name;
pub mod member_effort;
pub mod catalog;
pub mod pools;
/// Agent 上下文观察（V10）：请求体 → 八类上下文组成与 token 估算。
pub mod context;
pub mod direct_bridge;
pub mod direct_ops;
pub mod escape;
pub mod groups;
pub mod mcp_hub;
pub mod routing_groups;
pub(crate) mod intent;
pub mod profiles;
pub mod models_dev;
pub mod zcode_start_prompt;
pub mod quota_snapshot;
pub(crate) mod ratelimit;
pub mod middleware;
pub(crate) mod js_hooks;
pub mod identity;
pub mod import_sources;
pub(crate) mod magpie_handover;
pub(crate) mod magpie_import;
pub(crate) mod magpie_subscriptions;
/// 隐私脱敏（P5）：网关中转的请求出机前换占位符、响应回来再换回（参照 magpie masking）。
pub mod mask;
/// 无签名 thinking 块过滤：跨模型分组切回 Claude 时，外来 thinking 块会让 Claude 连续 400
/// （参照 magpie `a6a9971`）。
pub mod thinking_guard;
pub mod tool_loop;
/// 替身联网搜索的 Responses 调用方版（Codex 的 `web_search` 经第三方来源时由网关代搜）。
pub(crate) mod responses_search;
/// 来源级模型上限覆盖：来源实测值优先于 models.dev（WorkBuddy deepseek-v4.1-flash 案例）。
pub mod model_overrides;
/// 地址安全校验：Jolu 没选过的 URL 解析出的地址能不能连（参照 magpie netguard）。
pub mod net_guard;
/// 网页搜索后端（能力汇聚第 1 层）：Tavily / SearXNG / 豆包 + 多 Key 轮转。
pub mod search;
pub mod route_log;
pub(crate) mod runtime_state;
pub mod responses_chat;
pub mod route;
pub(crate) mod sessions;
pub mod server;
pub(crate) mod subscription;
pub(crate) mod translate;
pub mod wire;
pub(crate) mod header_probe;
pub(crate) mod yaml_lines;
#[path = "wiring/wsl.rs"]
pub(crate) mod wiring_wsl;
pub use crate::agents::wiring;
pub use wiring::{diff as wiring_diff, store as wiring_store};
pub(crate) use wiring::{
    antigravity as wiring_antigravity, dsh as wiring_dsh, pi as wiring_pi,
    qwen as wiring_qwen, specs as wiring_specs,
};

/// 本地代理的工作模式。默认 `Observe`，行为与历史版本完全一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// 观测透传：`proxy.rs::forward`，不改写凭证与模型。
    Observe,
    /// 账号汇聚网关：按模型 slug 选连接，改写上游地址 / 凭证 / 模型名。
    Relay,
}

/// 从设置解析模式。未知值按 `Observe` 处理并给出原因，绝不因配置写错而拒服务。
pub fn mode_from(settings: &crate::settings::Settings) -> (Mode, Option<String>) {
    match settings.proxy_mode.trim() {
        "" | "observe" => (Mode::Observe, None),
        "relay" => (Mode::Relay, None),
        other => (
            Mode::Observe,
            Some(format!("未知的代理模式「{other}」，按观测模式处理")),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_parses_known_values_and_falls_back_to_observe() {
        let mut s = crate::settings::Settings::default();
        assert_eq!(mode_from(&s), (Mode::Observe, None));
        s.proxy_mode = "relay".into();
        assert_eq!(mode_from(&s), (Mode::Relay, None));
        s.proxy_mode = "  ".into();
        assert_eq!(mode_from(&s), (Mode::Observe, None));
        s.proxy_mode = " Relay ".into();
        let (mode, warn) = mode_from(&s);
        assert_eq!(mode, Mode::Observe);
        assert!(warn.as_deref().unwrap_or("").contains("未知"), "{warn:?}");
    }
}
