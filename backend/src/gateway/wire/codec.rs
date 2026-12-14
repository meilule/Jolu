//! 跨协议双向转换器：统一封装 API 直连与 Chat-only 订阅源共享的 `Anthropic / Responses <-> Chat` 转换。

use axum::body::Bytes;
use axum::http::StatusCode;
use axum::response::Response;
use serde_json::Value;

use super::{error_response, CallerProtocol};
use crate::gateway::route;

/// 直连来源的协议转换方式（3.3）。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Conversion {
    None,
    ResponsesToChat,
    AnthropicToChat,
    /// Chat / Responses 调用方 → anthropic 协议的 API 来源。
    ChatToAnthropic,
    ResponsesToAnthropic,
}

/// 原始 Responses 请求里的自由格式工具名（复用共享 `ParsedBody`）。
pub(crate) fn original_custom_tools_parsed(parsed: &super::body::ParsedBody) -> Vec<String> {
    if !parsed.has_tools() {
        return Vec::new();
    }
    parsed
        .dom()
        .map(|value| crate::gateway::responses_chat::custom_tool_names(value))
        .unwrap_or_default()
}

/// 原始 Responses 请求里的自由格式工具名。
pub(crate) fn original_custom_tools(body: &Bytes) -> Vec<String> {
    serde_json::from_slice::<Value>(body)
        .map(|value| crate::gateway::responses_chat::custom_tool_names(&value))
        .unwrap_or_default()
}

pub(crate) fn wire_label(protocol: CallerProtocol) -> &'static str {
    match protocol {
        CallerProtocol::Anthropic => "Anthropic Messages",
        CallerProtocol::Chat => "OpenAI Chat",
        CallerProtocol::Responses => "OpenAI Responses",
    }
}

/// 这次转发经协议转换会省略哪些服务端工具；复用共享 `ParsedBody`，无 `tools` 时零反序列化。
pub(crate) fn target_upstream_protocol(
    protocol: CallerProtocol,
    conversion: Conversion,
    entry: &route::PoolEntry,
) -> &'static str {
    match conversion {
        Conversion::None => match protocol {
            CallerProtocol::Anthropic => "anthropic",
            CallerProtocol::Chat => "openai",
            CallerProtocol::Responses => {
                if entry.supports("openai_responses") {
                    "openai_responses"
                } else {
                    "openai"
                }
            }
        },
        Conversion::ResponsesToChat | Conversion::AnthropicToChat => "openai",
        Conversion::ChatToAnthropic | Conversion::ResponsesToAnthropic => "anthropic",
    }
}

pub(crate) fn dropped_tools_note_parsed(
    protocol: CallerProtocol,
    entry: &route::PoolEntry,
    parsed: &super::body::ParsedBody,
) -> Option<String> {
    let converts_to_chat = match entry.kind.as_str() {
        "api" => matches!(
            decide_api_conversion(protocol, entry),
            Ok(Conversion::ResponsesToChat | Conversion::AnthropicToChat | Conversion::ResponsesToAnthropic)
        ),
        _ => matches!(entry.platform.as_str(), "gemini" | "workbuddy" | "qoder" | "trae" | "croli" | "mimo")
            && protocol != CallerProtocol::Chat,
    };
    if !converts_to_chat || !parsed.has_tools() {
        return None;
    }
    let value = parsed.dom()?;
    let dropped = match protocol {
        CallerProtocol::Anthropic => crate::gateway::translate::anthropic_tools_dropped_for_chat(value),
        CallerProtocol::Responses => crate::gateway::responses_chat::builtin_tools_dropped_for_chat(value),
        CallerProtocol::Chat => return None,
    };
    (!dropped.is_empty()).then(|| format!("来源不支持，已省略服务端工具：{}", dropped.join("、")))
}

/// 将任意调用方协议请求体转换为 OpenAI Chat Completions 请求体（API 直连与 Chat-only 订阅共用）。
pub(crate) fn to_chat_body(protocol: CallerProtocol, body: &Bytes, prefix_err: bool) -> Result<Bytes, Response> {
    match protocol {
        CallerProtocol::Chat => Ok(
            crate::gateway::chat_compat::sanitize_bytes(None, body)
                .map(Bytes::from)
                .unwrap_or_else(|| body.clone()),
        ),
        CallerProtocol::Anthropic => crate::gateway::translate::anthropic_request(body).map_err(|reason| {
            let msg = if prefix_err {
                format!("Anthropic 请求转 Chat 失败：{reason}")
            } else {
                reason
            };
            error_response(StatusCode::BAD_REQUEST, &msg)
        }),
        CallerProtocol::Responses => serde_json::from_slice::<Value>(body)
            .map_err(|error| error.to_string())
            .and_then(|value| crate::gateway::responses_chat::request(&value))
            .map(|chat| Bytes::from(chat.to_string()))
            .map_err(|reason| {
                let msg = if prefix_err {
                    format!("Responses 请求转 Chat 失败：{reason}")
                } else {
                    reason
                };
                error_response(StatusCode::BAD_REQUEST, &msg)
            }),
    }
}

/// 将 OpenAI Chat Completions 响应还原为调用方协议响应（API 直连与 Chat-only 订阅共用）。
pub(crate) async fn from_chat_response(
    protocol: CallerProtocol,
    response: Response,
    requested_model: &str,
    original_body: &Bytes,
) -> Response {
    match protocol {
        CallerProtocol::Chat => response,
        CallerProtocol::Anthropic => crate::gateway::translate::anthropic_response(response, requested_model).await,
        CallerProtocol::Responses => {
            crate::gateway::responses_chat::response_body(response, original_custom_tools(original_body)).await
        }
    }
}

pub(crate) fn decide_api_conversion(
    protocol: CallerProtocol,
    entry: &route::PoolEntry,
) -> Result<Conversion, Response> {
    match protocol {
        CallerProtocol::Anthropic => {
            if entry.supports("anthropic") {
                return Ok(Conversion::None);
            }
            if entry.supports("openai") {
                return Ok(Conversion::AnthropicToChat);
            }
        }
        CallerProtocol::Chat => {
            if entry.supports("openai") {
                return Ok(Conversion::None);
            }
            if entry.supports("anthropic") {
                return Ok(Conversion::ChatToAnthropic);
            }
        }
        CallerProtocol::Responses => {
            if entry.supports("openai_responses") {
                return Ok(Conversion::None);
            }
            let openai_base = entry.protocol_url("openai");
            if entry.supports("openai")
                && crate::gateway::responses_chat::serves_responses(openai_base.as_deref())
            {
                return Ok(Conversion::None);
            }
            if entry.protocol == "openai" {
                return Ok(Conversion::ResponsesToChat);
            }
            if entry.protocol == "anthropic" {
                return Ok(Conversion::ResponsesToAnthropic);
            }
            if entry.supports("openai") {
                return Ok(Conversion::ResponsesToChat);
            }
            if entry.supports("anthropic") {
                return Ok(Conversion::ResponsesToAnthropic);
            }
        }
    }
    let declared = if entry.supported_protocols.is_empty() {
        entry.protocol.clone()
    } else {
        entry.supported_protocols.join(" / ")
    };
    Err(error_response(
        StatusCode::BAD_REQUEST,
        &format!(
            "连接「{}」只提供 {} 协议端点，不能服务 {} 请求；请为该连接选择 {} 兼容地址",
            entry.slug,
            declared,
            wire_label(protocol),
            wire_label(protocol),
        ),
    ))
}

pub(crate) fn encode_api_request_parsed(
    conversion: Conversion,
    protocol: CallerProtocol,
    parsed: &super::body::ParsedBody,
    path_and_query: &str,
) -> Result<(super::body::ParsedBody, String), Response> {
    match conversion {
        Conversion::None => Ok((parsed.clone(), path_and_query.to_string())),
        _ => {
            let (bytes, path) = encode_api_request(conversion, protocol, parsed.as_bytes(), path_and_query)?;
            Ok((super::body::ParsedBody::from_bytes(bytes), path))
        }
    }
}

pub(crate) fn encode_api_request(
    conversion: Conversion,
    protocol: CallerProtocol,
    body: &[u8],
    path_and_query: &str,
) -> Result<(Bytes, String), Response> {
    match conversion {
        Conversion::None => Ok((Bytes::copy_from_slice(body), path_and_query.to_string())),
        Conversion::ResponsesToChat | Conversion::AnthropicToChat => {
            let chat = to_chat_body(protocol, &Bytes::copy_from_slice(body), true)?;
            Ok((chat, crate::gateway::responses_chat::chat_path(path_and_query)))
        }
        Conversion::ChatToAnthropic | Conversion::ResponsesToAnthropic => {
            let chat = match protocol {
                CallerProtocol::Responses => serde_json::from_slice::<Value>(body)
                    .map_err(|error| error.to_string())
                    .and_then(|value| crate::gateway::responses_chat::request(&value).map(|chat| chat.to_string())),
                _ => serde_json::from_slice::<Value>(body)
                    .map_err(|error| error.to_string())
                    .map(|value| value.to_string()),
            };
            let anthropic = chat.and_then(|text| crate::gateway::translate::chat_to_anthropic_request(text.as_bytes()));
            match anthropic {
                Ok(bytes) => Ok((bytes, crate::gateway::translate::messages_path().to_string())),
                Err(reason) => Err(error_response(StatusCode::BAD_REQUEST, &format!("请求转 Anthropic Messages 失败：{reason}"))),
            }
        }
    }
}

pub(crate) async fn decode_api_response(
    conversion: Conversion,
    protocol: CallerProtocol,
    response: Response,
    requested_model: &str,
    original_body: &Bytes,
) -> Response {
    let original = super::body::ParsedBody::from_bytes(original_body.clone());
    decode_api_response_parsed(conversion, protocol, response, requested_model, &original).await
}

pub(crate) async fn decode_api_response_parsed(
    conversion: Conversion,
    protocol: CallerProtocol,
    response: Response,
    requested_model: &str,
    original: &super::body::ParsedBody,
) -> Response {
    match conversion {
        Conversion::None => response,
        Conversion::ResponsesToChat | Conversion::AnthropicToChat => {
            from_chat_response(protocol, response, requested_model, &original.clone_bytes()).await
        }
        Conversion::ChatToAnthropic => crate::gateway::translate::chat_response(response, requested_model).await,
        Conversion::ResponsesToAnthropic => {
            let chat_form = crate::gateway::translate::chat_response(response, requested_model).await;
            crate::gateway::responses_chat::response_body(chat_form, original_custom_tools_parsed(original)).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn pool_entry(
        protocol: &str,
        supported: Vec<&str>,
        base_url: Option<&str>,
        protocol_urls: HashMap<String, String>,
    ) -> route::PoolEntry {
        route::PoolEntry {
            connection_id: "c-test".into(),
            slug: "relay".into(),
            name: "Relay".into(),
            platform: "custom".into(),
            kind: "api".into(),
            protocol: protocol.into(),
            supported_protocols: supported.into_iter().map(str::to_string).collect(),
            protocol_urls,
            base_url: base_url.map(str::to_string),
            secret: Some("sk-test".into()),
            account_fp: Some("fp-test".into()),
            model: None,
            status: "connected".into(),
            unredacted: false,
        }
    }

    #[test]
    fn explicit_openai_responses_passes_through_without_chat_conversion() {
        let mut urls = HashMap::new();
        urls.insert("openai_responses".into(), "https://resp.relay.test/v1".into());
        let entry = pool_entry(
            "openai",
            vec!["openai", "openai_responses"],
            Some("https://chat.relay.test/v1"),
            urls,
        );
        assert!(matches!(
            decide_api_conversion(CallerProtocol::Responses, &entry),
            Ok(Conversion::None)
        ));
        assert!(matches!(
            decide_api_conversion(CallerProtocol::Chat, &entry),
            Ok(Conversion::None)
        ));
        assert!(matches!(
            decide_api_conversion(CallerProtocol::Anthropic, &entry),
            Ok(Conversion::AnthropicToChat)
        ));
        assert_eq!(
            entry.protocol_url("openai_responses").as_deref(),
            Some("https://resp.relay.test/v1")
        );
        assert_eq!(
            entry.protocol_url("openai").as_deref(),
            Some("https://chat.relay.test/v1")
        );

        let parsed = super::super::body::ParsedBody::from_bytes(Bytes::from_static(
            br#"{"model":"gpt-5","tools":[{"type":"web_search"}]}"#,
        ));
        assert!(
            dropped_tools_note_parsed(CallerProtocol::Responses, &entry, &parsed).is_none(),
            "显式支持 openai_responses 时不走 Chat 降级，不省略 web_search"
        );
    }

    #[test]
    fn openai_only_third_party_still_converts_responses_to_chat() {
        let entry = pool_entry("openai", vec!["openai"], Some("https://thirdparty.test/v1"), HashMap::new());
        assert!(matches!(
            decide_api_conversion(CallerProtocol::Responses, &entry),
            Ok(Conversion::ResponsesToChat)
        ));
    }

    #[test]
    fn multi_protocol_prefers_native_passthrough_over_translation() {
        let entry = pool_entry(
            "openai",
            vec!["openai", "anthropic"],
            Some("https://multi.relay.test"),
            HashMap::new(),
        );
        assert!(matches!(
            decide_api_conversion(CallerProtocol::Anthropic, &entry),
            Ok(Conversion::None)
        ));
        assert!(matches!(
            decide_api_conversion(CallerProtocol::Chat, &entry),
            Ok(Conversion::None)
        ));
        assert!(matches!(
            decide_api_conversion(CallerProtocol::Responses, &entry),
            Ok(Conversion::ResponsesToChat)
        ));
    }

    #[test]
    fn gemini_only_entry_rejects_non_gemini_wire_protocols() {
        let entry = pool_entry("gemini", vec!["gemini"], Some("https://generativelanguage.googleapis.com/v1beta"), HashMap::new());
        assert!(decide_api_conversion(CallerProtocol::Chat, &entry).is_err());
        assert!(decide_api_conversion(CallerProtocol::Anthropic, &entry).is_err());
        assert!(decide_api_conversion(CallerProtocol::Responses, &entry).is_err());
    }
}
