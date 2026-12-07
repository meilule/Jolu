//! OpenAI Chat Completions 出站兼容清洗（DSH / Pi / OpenCode / Kimi Code 等调用方）。
//!
//! 为什么需要：
//! - DSH（`pi-ai`）与 OpenCode 等工具走自定义 `openai-completions` 路由时，因不识别本机网关地址，
//!   默认把目标当成官方 OpenAI，随请求附带 `store: false`、`max_completion_tokens`、
//!   `messages[].role: "developer"`、`tools[].function.strict: false` 以及
//!   `prompt_cache_retention` / `prompt_cache_key`；
//! - Croli（new-api）、DeepSeek、Z.ai、华龙及各类第三方中转/订阅后端遇到上述 OpenAI 专有字段
//!   往往直接返回 400（new-api 还会把错误脱敏成通用文案，无法靠错误体字段名事后重试）。
//!
//! 边界（按上游域名分级，不伤官方特性）：
//! - 官方 OpenAI（`openai.com` / `*.openai.com`）：完全原样透传；
//! - Azure OpenAI / AWS Bedrock OpenAI 端点：保留 `max_completion_tokens`（其推理/GPT 模型要求此键），
//!   仅收敛 `developer` → `system`、剥除 `tools[].function.strict: false` 与平台私有 `store` / `prompt_cache_*`；
//! - 其余第三方 OpenAI 兼容端点与 Chat-only 订阅源：在上面基础上把 `max_completion_tokens` 归一为 `max_tokens`。

use serde_json::Value;

const SCAN_NEEDLES: &[&[u8]] = &[
    b"\"developer\"",
    b"\"strict\"",
    b"\"store\"",
    b"\"prompt_cache_",
    b"\"max_completion_tokens\"",
];

const OPENAI_ONLY_TOP_FIELDS: &[&str] = &[
    "store",
    "prompt_cache_retention",
    "prompt_cache_key",
];

fn host_of(base_url: Option<&str>) -> Option<String> {
    base_url
        .and_then(|raw| url::Url::parse(raw.trim()).ok())
        .and_then(|parsed| parsed.host_str().map(str::to_ascii_lowercase))
}

fn is_official_openai(host: &str) -> bool {
    host == "openai.com" || host.ends_with(".openai.com")
}

fn prefers_max_completion_tokens(host: &str) -> bool {
    is_official_openai(host)
        || host.ends_with(".openai.azure.com")
        || host.ends_with(".cognitiveservices.azure.com")
        || host.ends_with(".services.ai.azure.com")
        || (host.contains("bedrock")
            && (host.ends_with(".amazonaws.com") || host.ends_with(".amazonaws.com.cn")))
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack.len() >= needle.len()
        && haystack.windows(needle.len()).any(|w| w == needle)
}

fn needs_scan(body: &[u8]) -> bool {
    SCAN_NEEDLES.iter().any(|needle| contains_subslice(body, needle))
}

/// 判断请求路径是否为 Chat Completions（忽略查询串与尾斜杠），避免误触 `/responses` 或 `/messages`。
pub(crate) fn is_chat_completions_path(path_and_query: &str) -> bool {
    let path = path_and_query
        .split_once('?')
        .map_or(path_and_query, |(p, _)| p)
        .trim_end_matches('/');
    path.ends_with("/chat/completions")
}

/// 就地清洗解析后的 Chat Completions 请求对象；返回是否实际改动了字段。
pub(crate) fn sanitize_value(base_url: Option<&str>, value: &mut Value) -> bool {
    let host = host_of(base_url);
    if host.as_deref().is_some_and(is_official_openai) {
        return false;
    }
    let keep_max_completion = host.as_deref().is_some_and(prefers_max_completion_tokens);
    let Some(obj) = value.as_object_mut() else {
        return false;
    };

    let mut changed = false;

    for key in OPENAI_ONLY_TOP_FIELDS {
        if obj.remove(*key).is_some() {
            changed = true;
        }
    }

    if !keep_max_completion {
        if let Some(limit) = obj.remove("max_completion_tokens") {
            changed = true;
            if !limit.is_null() && obj.get("max_tokens").is_none_or(Value::is_null) {
                obj.insert("max_tokens".into(), limit);
            }
        }
    }

    if let Some(messages) = obj.get_mut("messages").and_then(Value::as_array_mut) {
        for msg in messages {
            if msg.get("role").and_then(Value::as_str) == Some("developer") {
                msg["role"] = Value::String("system".into());
                changed = true;
            }
        }
    }

    if let Some(tools) = obj.get_mut("tools").and_then(Value::as_array_mut) {
        for tool in tools {
            if let Some(func) = tool.get_mut("function").and_then(Value::as_object_mut) {
                if matches!(func.get("strict"), Some(Value::Bool(false) | Value::Null)) {
                    func.remove("strict");
                    changed = true;
                }
            }
        }
    }

    changed
}

/// 对原始字节按需做 Chat 兼容清洗；无需改动或非 JSON 时返回 `None` 以便调用方零拷贝复用原字节。
pub(crate) fn sanitize_bytes(base_url: Option<&str>, body: &[u8]) -> Option<Vec<u8>> {
    if host_of(base_url).as_deref().is_some_and(is_official_openai) || !needs_scan(body) {
        return None;
    }
    let mut value: Value = serde_json::from_slice(body).ok()?;
    if !sanitize_value(base_url, &mut value) {
        return None;
    }
    serde_json::to_vec(&value).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn dsh_chat_payload_is_cleaned_for_croli_and_third_party_relays() {
        let raw = json!({
            "model": "claude-sonnet-5-5",
            "store": false,
            "prompt_cache_key": "sess-1",
            "prompt_cache_retention": "24h",
            "max_completion_tokens": 32768,
            "stream": true,
            "stream_options": { "include_usage": true },
            "messages": [
                { "role": "developer", "content": "Follow workspace rules." },
                { "role": "user", "content": "hi" }
            ],
            "tools": [
                {
                    "type": "function",
                    "function": { "name": "read_file", "parameters": { "type": "object" }, "strict": false }
                },
                {
                    "type": "function",
                    "function": { "name": "structured_out", "parameters": { "type": "object" }, "strict": true }
                }
            ]
        });
        let out = sanitize_bytes(Some("https://ds.croli.net/v1"), raw.to_string().as_bytes())
            .expect("含 DSH 默认 OpenAI 字段时应发生清洗");
        let cleaned: Value = serde_json::from_slice(&out).unwrap();

        assert!(cleaned.get("store").is_none());
        assert!(cleaned.get("prompt_cache_key").is_none());
        assert!(cleaned.get("prompt_cache_retention").is_none());
        assert!(cleaned.get("max_completion_tokens").is_none());
        assert_eq!(cleaned["max_tokens"], 32768);
        assert_eq!(cleaned["messages"][0]["role"], "system");
        assert!(cleaned["tools"][0]["function"].get("strict").is_none(), "默认 strict:false 应移除");
        assert_eq!(cleaned["tools"][1]["function"]["strict"], true, "显式 strict:true 应保留");

        // 同时带 max_tokens 与 max_completion_tokens 时以显式 max_tokens 为准
        let mut both = json!({ "max_tokens": 4096, "max_completion_tokens": 16384, "messages": [] });
        assert!(sanitize_value(None, &mut both));
        assert_eq!(both["max_tokens"], 4096);
        assert!(both.get("max_completion_tokens").is_none());
    }

    #[test]
    fn host_boundaries_preserve_openai_and_azure_bedrock_token_fields() {
        let sample = json!({
            "model": "gpt-5",
            "store": false,
            "prompt_cache_retention": "24h",
            "max_completion_tokens": 8192,
            "messages": [{ "role": "developer", "content": "sys" }],
            "tools": [{ "type": "function", "function": { "name": "f", "strict": false } }]
        });
        let raw_bytes = sample.to_string().into_bytes();

        // 官方 OpenAI 完全不碰
        assert!(sanitize_bytes(Some("https://api.openai.com/v1"), &raw_bytes).is_none());

        // Azure / Bedrock 保留 max_completion_tokens，但剥除平台私有键与默认 strict:false
        for base in [
            "https://my-resource.openai.azure.com/openai/v1",
            "https://bedrock-runtime.us-east-1.amazonaws.com/openai/v1",
        ] {
            let out = sanitize_bytes(Some(base), &raw_bytes).expect("应清洗非通用字段");
            let v: Value = serde_json::from_slice(&out).unwrap();
            assert_eq!(v["max_completion_tokens"], 8192, "{base} 应保留 max_completion_tokens");
            assert!(v.get("max_tokens").is_none());
            assert!(v.get("store").is_none());
            assert!(v.get("prompt_cache_retention").is_none());
            assert_eq!(v["messages"][0]["role"], "system");
            assert!(v["tools"][0]["function"].get("strict").is_none());
        }
    }

    #[test]
    fn user_text_mentions_and_non_chat_paths_are_not_touched() {
        let mentioned = br#"{"model":"m","messages":[{"role":"user","content":"explain \"max_completion_tokens\", \"developer\" and \"store\""}]}"#;
        assert!(sanitize_bytes(Some("https://ds.croli.net/v1"), mentioned).is_none());

        assert!(is_chat_completions_path("/v1/chat/completions"));
        assert!(is_chat_completions_path("/chat/completions?api-version=2024-10-21"));
        assert!(!is_chat_completions_path("/v1/responses"));
        assert!(!is_chat_completions_path("/v1/messages"));
    }
}
