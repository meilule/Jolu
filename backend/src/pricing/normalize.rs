//! 模型 ID 规范化与内置 / models.dev 候选匹配。

use std::collections::HashSet;

use crate::gateway::models_dev::{CachedCatalog, ModelCost};
use super::table::PRICES;
use super::Price;

/// 日期快照后缀：`-2025-09-29`（11 字符）或 `-20250929`（9 字符）。
pub(super) fn is_date_snapshot_suffix(value: &str) -> bool {
    let bytes = value.as_bytes();
    match bytes.len() {
        11 => {
            bytes[0] == b'-'
                && bytes[1..].iter().enumerate().all(|(index, byte)| {
                    if matches!(index, 4 | 7) { *byte == b'-' } else { byte.is_ascii_digit() }
                })
        }
        9 => bytes[0] == b'-' && bytes[1..].iter().all(u8::is_ascii_digit),
        _ => false,
    }
}

pub(super) fn strip_date_suffix(model: &str) -> Option<String> {
    for suffix_len in [11usize, 9usize] {
        if model.len() > suffix_len {
            let split = model.len() - suffix_len;
            if model.is_char_boundary(split) && is_date_snapshot_suffix(&model[split..]) {
                return Some(model[..split].to_string());
            }
        }
    }
    None
}

pub(super) fn strip_bedrock_prefix(model: &str) -> Option<String> {
    const PREFIXES: &[&str] = &[
        "global.", "us-gov.", "us.", "eu.", "apac.", "jp.", "au.", "ca.", "in.",
        "anthropic.", "openai.", "google.", "meta.", "deepseek.", "xai.",
    ];
    for prefix in PREFIXES {
        if let Some(rest) = model.strip_prefix(prefix) {
            if !rest.is_empty() {
                return Some(rest.to_string());
            }
        }
    }
    None
}

pub(super) fn strip_window_marker(model: &str) -> Option<String> {
    if let Some(idx) = model.rfind('[') {
        if model.ends_with(']') && idx > 0 {
            let inside = &model[idx + 1..model.len() - 1];
            if inside.ends_with('m') || inside.ends_with('k') {
                return Some(model[..idx].trim_end_matches('-').to_string());
            }
        }
    }
    if let Some(idx) = model.rfind('@') {
        if idx > 0 {
            let tail = &model[idx + 1..];
            if tail.chars().take_while(|c| c.is_ascii_digit()).count() > 0
                && (tail.ends_with('k') || tail.ends_with('m'))
            {
                return Some(model[..idx].to_string());
            }
        }
    }
    None
}

pub(super) fn strip_colon_tag(model: &str) -> Option<String> {
    let idx = model.rfind(':')?;
    if idx == 0 {
        return None;
    }
    let tail = &model[idx + 1..];
    // 兼容 Bedrock `-v1:0`
    if let Some(base) = model[..idx].strip_suffix("-v1").or_else(|| model[..idx].strip_suffix("-v2")) {
        if tail.chars().all(|c| c.is_ascii_digit()) {
            return Some(base.to_string());
        }
    }
    Some(model[..idx].to_string())
}

pub(super) fn colon_to_dash(model: &str) -> Option<String> {
    if model.contains(':') {
        Some(model.replace(':', "-"))
    } else {
        None
    }
}

pub(super) fn strip_effort_dash_suffix(model: &str) -> Option<String> {
    const EFFORTS: &[&str] = &["-minimal", "-low", "-medium", "-high", "-xhigh", "-max"];
    for suffix in EFFORTS {
        if let Some(rest) = model.strip_suffix(suffix) {
            if !rest.is_empty() {
                // Qwen 与 Codex Max 系列的 `-max` 是官方型号档位名，而非思考强度后缀，禁止剥离防误退化到低价模型。
                if *suffix == "-max"
                    && (model.starts_with("qwen")
                        || model.contains("/qwen")
                        || model.ends_with("-codex-max"))
                {
                    continue;
                }
                return Some(rest.to_string());
            }
        }
    }
    None
}

/// Gemini / Antigravity 原生 `-tiered` 接口后缀（如 `gemini-4-hydrogen-tiered`、`gemini-3.8-flash-tiered`），
/// 仅限 Gemini 模型精确剥离，避免误伤其他厂商模型名。
pub(super) fn strip_gemini_tiered_suffix(model: &str) -> Option<String> {
    if !is_gemini_model(model) {
        return None;
    }
    let rest = model.strip_suffix("-tiered")?;
    (!rest.is_empty()).then(|| rest.to_string())
}

/// 生成按优先级排序的规范化模型候选名（不随意剥离未知 `-custom` 后缀，防误匹配）。
pub fn normalize_model_candidates(raw: &str) -> Vec<String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut queue = std::collections::VecDeque::new();
    queue.push_back(trimmed);

    while let Some(cand) = queue.pop_front() {
        let cand = cand.trim().to_string();
        if cand.is_empty() || !seen.insert(cand.clone()) {
            continue;
        }
        out.push(cand.clone());

        if let Some((_, tail)) = cand.rsplit_once('/') {
            if !tail.is_empty() {
                queue.push_back(tail.to_string());
            }
        }
        if let Some(s) = strip_bedrock_prefix(&cand) {
            queue.push_back(s);
        }
        if let Some(s) = strip_window_marker(&cand) {
            queue.push_back(s);
        }
        if let Some(s) = colon_to_dash(&cand) {
            queue.push_back(s);
        }
        if let Some(s) = strip_colon_tag(&cand) {
            queue.push_back(s);
        }
        if let Some(s) = strip_date_suffix(&cand) {
            queue.push_back(s);
        }
        if let Some(s) = strip_effort_dash_suffix(&cand) {
            queue.push_back(s);
        }
        if let Some(s) = strip_gemini_tiered_suffix(&cand) {
            queue.push_back(s);
        }
        if cand.starts_with("claude-") {
            if cand.contains('.') {
                queue.push_back(cand.replace('.', "-"));
            }
            // 将 `claude-opus-4-6` 同步尝试 `claude-opus-4.6`（兼容 models.dev 部分点号条目）
            if let Some(dotted) = claude_dash_to_dot(&cand) {
                queue.push_back(dotted);
            }
        }
    }
    out
}

pub(super) fn claude_dash_to_dot(model: &str) -> Option<String> {
    let bytes = model.as_bytes();
    for i in 1..bytes.len().saturating_sub(2) {
        if bytes[i] == b'-' && bytes[i - 1].is_ascii_digit() && bytes[i + 1].is_ascii_digit() {
            let after_end = i + 2 == bytes.len() || !bytes[i + 2].is_ascii_digit();
            let before_start = i == 1 || bytes[i - 2] == b'-';
            if before_start && after_end {
                let mut s = model.to_string();
                s.replace_range(i..=i, ".");
                return Some(s);
            }
        }
    }
    None
}

pub(crate) fn is_claude_model(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    lower.starts_with("claude-") || lower.contains("/claude-") || lower.contains(".claude-")
}

pub(super) fn is_gemini_model(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    lower.starts_with("gemini-") || lower.contains("/gemini-") || lower.contains(".gemini-")
}

pub(super) fn lookup_builtin_candidate(platform: Option<&str>, candidate: &str) -> Option<Price> {
    PRICES.iter().copied().find(|price| {
        platform.is_none_or(|value| value == price.platform)
            && (candidate == price.model
                || candidate.strip_prefix(price.model).is_some_and(is_date_snapshot_suffix))
    })
}

pub(super) fn lookup_models_dev_candidate<'a>(
    catalog: &'a CachedCatalog,
    candidate: &str,
) -> Option<(&'a str, &'a str, &'a ModelCost)> {
    if let Some((k, meta)) = catalog.models.get_key_value(candidate) {
        if let Some(cost) = meta.cost.as_ref() {
            return Some((k.as_str(), meta.vendor.as_str(), cost));
        }
    }
    for (id, meta) in &catalog.models {
        let Some(cost) = meta.cost.as_ref() else { continue };
        if id.eq_ignore_ascii_case(candidate) {
            return Some((id.as_str(), meta.vendor.as_str(), cost));
        }
        if let Some((_, tail)) = id.rsplit_once('/') {
            if tail.eq_ignore_ascii_case(candidate) {
                return Some((id.as_str(), meta.vendor.as_str(), cost));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gemini_tiered_and_effort_suffixes_resolve_to_base_model() {
        let cands = normalize_model_candidates("gemini-4-hydrogen-tiered-high");
        assert_eq!(cands[0], "gemini-4-hydrogen-tiered-high");
        assert!(cands.iter().any(|c| c == "gemini-4-hydrogen-tiered"));
        assert!(cands.iter().any(|c| c == "gemini-4-hydrogen"));

        let price = cands
            .iter()
            .find_map(|c| lookup_builtin_candidate(None, c))
            .expect("gemini-4-hydrogen-tiered-high 应命中内置 gemini-4-hydrogen 价格");
        assert_eq!(price.model, "gemini-4-hydrogen");
        assert!((price.input - 1.5).abs() < 1e-9);
        assert!((price.output - 7.5).abs() < 1e-9);
        assert!((price.cached_input - 0.075).abs() < 1e-9);

        let flash_cands = normalize_model_candidates("gemini-3.8-flash-tiered");
        assert!(flash_cands.iter().any(|c| c == "gemini-3.8-flash"));

        // 非 Gemini 模型不剥离 `-tiered`
        let other = normalize_model_candidates("custom-model-tiered");
        assert!(!other.iter().any(|c| c == "custom-model"));
    }

    #[test]
    fn gemini_4_family_prices_match_official_standard_tier() {
        for (id, input, cached, output) in [
            ("gemini-4-carbon", 4.0, 0.2, 20.0),
            ("gemini-4-argon", 4.0, 0.2, 20.0),
            ("gemini-4-neon", 3.0, 0.15, 15.0),
            ("gemini-4-hydrogen", 1.5, 0.075, 7.5),
        ] {
            let p = lookup_builtin_candidate(Some("gemini"), id)
                .unwrap_or_else(|| panic!("内置价目缺少 {id}"));
            assert!((p.input - input).abs() < 1e-9, "{id} input");
            assert!((p.cached_input - cached).abs() < 1e-9, "{id} cached_input");
            assert!((p.output - output).abs() < 1e-9, "{id} output");
            assert!(p.cache_write.is_none(), "{id} cache_write");
        }
    }

    #[test]
    fn model_tier_max_suffix_is_not_stripped_as_reasoning_effort() {
        assert!(!normalize_model_candidates("qwen4-max").iter().any(|c| c == "qwen4"));
        assert!(!normalize_model_candidates("alibaba/qwen3.8-max").iter().any(|c| c == "qwen3.8"));
        assert!(!normalize_model_candidates("gpt-5.1-codex-max").iter().any(|c| c == "gpt-5.1-codex"));
        // 真正的思考强度后缀仍正常剥离
        assert!(normalize_model_candidates("claude-opus-5-5-max").iter().any(|c| c == "claude-opus-5-5"));
        assert!(normalize_model_candidates("gpt-6.3-astra-max").iter().any(|c| c == "gpt-6.3-astra"));
    }
}
