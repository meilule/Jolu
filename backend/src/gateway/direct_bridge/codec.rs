//! `DirectBridge` 协议转换矩阵、模型解析、头清洗与 URL 构造。
//!
//! 严格对齐 frozen 4×4 转换矩阵，100% 复用仓库现有 4 组转换器：
//! `Anthropic <-> Chat`、`Responses -> Chat`、`Responses -> Anthropic`、`Gemini <-> Chat` + 4 个同协议直通。

use axum::body::Bytes;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::Response;
use serde_json::Value;

use super::snapshot::DirectBridgeTarget;
use crate::gateway::context::Protocol;
use crate::gateway::model_name::strip_markers_and_effort;
use crate::gateway::wire::body::ParsedBody;
use crate::gateway::wire::error_response;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CallerProtocol {
    Anthropic,
    Chat,
    Responses,
    Gemini,
}

impl CallerProtocol {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::Chat => "openai",
            Self::Responses => "openai_responses",
            Self::Gemini => "gemini",
        }
    }

    pub(crate) fn display_name(self) -> &'static str {
        match self {
            Self::Anthropic => "Anthropic",
            Self::Chat => "OpenAI Chat",
            Self::Responses => "Responses",
            Self::Gemini => "Gemini",
        }
    }

    #[allow(dead_code)]
    pub(crate) fn from_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "anthropic" => Some(Self::Anthropic),
            "openai" | "chat" => Some(Self::Chat),
            "openai_responses" | "responses" => Some(Self::Responses),
            "gemini" => Some(Self::Gemini),
            _ => None,
        }
    }

    pub(crate) fn context_protocol(self) -> Protocol {
        match self {
            Self::Anthropic => Protocol::Anthropic,
            Self::Chat => Protocol::Chat,
            Self::Responses => Protocol::Responses,
            Self::Gemini => Protocol::Gemini,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BridgeConversion {
    PassThrough,
    AnthropicToChat,
    ChatToAnthropic,
    ResponsesToChat,
    ResponsesToAnthropic,
    GeminiToChat,
}

/// 冻结的 4×4 协议转换矩阵：与 M3 `supports_bridge` 共用同一判定真值表。
pub(crate) fn supports_bridge(
    caller: CallerProtocol,
    upstream: &str,
) -> Result<BridgeConversion, String> {
    let upstream_norm = upstream.trim().to_ascii_lowercase();
    match (caller, upstream_norm.as_str()) {
        (CallerProtocol::Anthropic, "anthropic")
        | (CallerProtocol::Chat, "openai")
        | (CallerProtocol::Responses, "openai_responses")
        | (CallerProtocol::Gemini, "gemini") => Ok(BridgeConversion::PassThrough),

        (CallerProtocol::Anthropic, "openai") => Ok(BridgeConversion::AnthropicToChat),
        (CallerProtocol::Chat, "anthropic") => Ok(BridgeConversion::ChatToAnthropic),
        (CallerProtocol::Responses, "openai") => Ok(BridgeConversion::ResponsesToChat),
        (CallerProtocol::Responses, "anthropic") => Ok(BridgeConversion::ResponsesToAnthropic),
        (CallerProtocol::Gemini, "openai") => Ok(BridgeConversion::GeminiToChat),

        (CallerProtocol::Anthropic, "openai_responses") => {
            Err("暂不支持从 Anthropic 协议转换到 OpenAI Responses".into())
        }
        (CallerProtocol::Anthropic, "gemini") => {
            Err("暂不支持从 Anthropic 协议转换到 Gemini".into())
        }
        (CallerProtocol::Chat, "openai_responses") => {
            Err("暂不支持从 OpenAI Chat 协议转换到 OpenAI Responses".into())
        }
        (CallerProtocol::Chat, "gemini") => {
            Err("暂不支持从 OpenAI Chat 协议转换到 Gemini".into())
        }
        (CallerProtocol::Responses, "gemini") => {
            Err("暂不支持从 Responses 协议转换到 Gemini".into())
        }
        (CallerProtocol::Gemini, "anthropic") => {
            Err("暂不支持从 Gemini 协议转换到 Anthropic".into())
        }
        (CallerProtocol::Gemini, "openai_responses") => {
            Err("暂不支持从 Gemini 协议转换到 OpenAI Responses".into())
        }
        (_, other) => Err(format!(
            "暂不支持从 {} 协议转换到 {}",
            caller.display_name(),
            other
        )),
    }
}

#[allow(dead_code)]
pub(crate) fn supports_bridge_str(
    caller: &str,
    upstream: &str,
) -> Result<BridgeConversion, String> {
    let Some(parsed) = CallerProtocol::from_str(caller) else {
        return Err(format!("未知调用方协议：{caller}"));
    };
    supports_bridge(parsed, upstream)
}

/// 模型覆盖优先级：`tier_models` > `default_model` > 裸 CLI 模型名（绝不加 `<slug>/`）。
pub(crate) fn resolve_effective_model(
    requested_model: &str,
    target: &DirectBridgeTarget,
) -> String {
    let (bare_req, _) = strip_markers_and_effort(requested_model);

    if let Some(tiers) = target.tier_models.as_ref() {
        let configured: [Option<&str>; 4] = [
            tiers.opus.as_deref(),
            tiers.sonnet.as_deref(),
            tiers.haiku.as_deref(),
            tiers.fable.as_deref(),
        ];
        // 若 CLI 已在本地替换为某档位配置模型（如 ANTHROPIC_DEFAULT_SONNET_MODEL），保留该档位模型。
        if !bare_req.is_empty()
            && configured
                .iter()
                .flatten()
                .map(|raw| strip_markers_and_effort(raw).0)
                .any(|m| !m.is_empty() && m == bare_req)
        {
            return bare_req;
        }
        let lower = bare_req.to_ascii_lowercase();
        let tier_override = if lower == "opus" || lower.starts_with("claude-opus-") {
            tiers.opus.as_deref()
        } else if lower == "sonnet" || lower.starts_with("claude-sonnet-") {
            tiers.sonnet.as_deref()
        } else if lower == "haiku" || lower.starts_with("claude-haiku-") {
            tiers.haiku.as_deref()
        } else if lower == "fable" || lower.starts_with("claude-fable-") {
            tiers.fable.as_deref()
        } else {
            None
        };
        if let Some(raw) = tier_override.map(str::trim).filter(|s| !s.is_empty()) {
            let (clean, _) = strip_markers_and_effort(raw);
            if !clean.is_empty() {
                return clean;
            }
        }
    }

    if let Some(def) = target
        .default_model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let (clean, _) = strip_markers_and_effort(def);
        if !clean.is_empty() {
            return clean;
        }
    }

    bare_req
}

pub(crate) fn upstream_url(
    target: &DirectBridgeTarget,
    conversion: BridgeConversion,
    inbound_path_and_query: &str,
    effective_model: &str,
    is_stream: bool,
) -> Result<String, String> {
    let base = target.upstream_base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err("连接缺少上游 Base URL".into());
    }
    match target.upstream_protocol.as_str() {
        "anthropic" => {
            let query = match conversion {
                BridgeConversion::PassThrough => inbound_path_and_query
                    .split_once('?')
                    .map(|(_, q)| format!("?{q}"))
                    .unwrap_or_default(),
                _ => String::new(),
            };
            crate::connections::api_endpoint(base, "anthropic", &format!("/messages{query}"))
        }
        "openai" => crate::connections::api_endpoint(base, "openai", "/chat/completions"),
        "openai_responses" => {
            if base.to_ascii_lowercase().ends_with("/backend-api/codex") {
                Ok(format!("{base}/responses"))
            } else {
                crate::connections::api_endpoint(base, "openai_responses", "/responses")
            }
        }
        "gemini" => {
            let model_path = effective_model
                .trim()
                .strip_prefix("models/")
                .unwrap_or(effective_model.trim());
            if model_path.is_empty() {
                return Err("Gemini 请求缺少模型名称".into());
            }
            let suffix = if is_stream {
                format!("/models/{model_path}:streamGenerateContent?alt=sse")
            } else {
                format!("/models/{model_path}:generateContent")
            };
            crate::connections::api_endpoint(base, "gemini", &suffix)
        }
        other => Err(format!("不支持的上游协议：{other}")),
    }
}

/// 剥离调用方认证与 hop-by-hop 头，仅注入上游真实认证。
pub(crate) fn build_upstream_headers(
    inbound: &HeaderMap,
    target: &DirectBridgeTarget,
) -> reqwest::header::HeaderMap {
    let mut out = reqwest::header::HeaderMap::new();
    for (name, value) in inbound {
        let key = name.as_str().to_ascii_lowercase();
        if key.starts_with("x-jolu-")
            || matches!(
                key.as_str(),
                "authorization"
                    | "x-api-key"
                    | "x-goog-api-key"
                    | "host"
                    | "content-length"
                    | "connection"
                    | "accept-encoding"
                    | "transfer-encoding"
                    | "keep-alive"
                    | "proxy-authenticate"
                    | "proxy-authorization"
                    | "te"
                    | "trailer"
                    | "upgrade"
            )
        {
            continue;
        }
        if let (Ok(hname), Ok(hval)) = (
            reqwest::header::HeaderName::from_bytes(name.as_str().as_bytes()),
            reqwest::header::HeaderValue::from_bytes(value.as_bytes()),
        ) {
            out.append(hname, hval);
        }
    }

    out.insert(
        reqwest::header::CONTENT_TYPE,
        reqwest::header::HeaderValue::from_static("application/json"),
    );
    out.insert(
        reqwest::header::ACCEPT_ENCODING,
        reqwest::header::HeaderValue::from_static("identity"),
    );

    match target.upstream_protocol.as_str() {
        "anthropic" => {
            if let Ok(val) = reqwest::header::HeaderValue::from_str(&target.secret) {
                out.insert(
                    reqwest::header::HeaderName::from_static("x-api-key"),
                    val,
                );
            }
            if !out.contains_key("anthropic-version") {
                out.insert(
                    reqwest::header::HeaderName::from_static("anthropic-version"),
                    reqwest::header::HeaderValue::from_static("2023-06-01"),
                );
            }
        }
        "gemini" => {
            if let Ok(val) = reqwest::header::HeaderValue::from_str(&target.secret) {
                out.insert(
                    reqwest::header::HeaderName::from_static("x-goog-api-key"),
                    val,
                );
            }
        }
        _ => {
            if let Ok(val) =
                reqwest::header::HeaderValue::from_str(&format!("Bearer {}", target.secret))
            {
                out.insert(reqwest::header::AUTHORIZATION, val);
            }
        }
    }
    out
}

pub(crate) fn error_for_caller(
    caller: CallerProtocol,
    status: StatusCode,
    message: &str,
) -> Response {
    match caller {
        CallerProtocol::Gemini => crate::gateway::adapter::gemini::error_response(status, message),
        _ => error_response(status, message),
    }
}

pub(crate) fn encode_request(
    caller: CallerProtocol,
    conversion: BridgeConversion,
    parsed: &ParsedBody,
    effective_model: &str,
    gemini_stream: bool,
) -> Result<(Bytes, Vec<String>), Response> {
    let custom_tools = match caller {
        CallerProtocol::Responses => parsed
            .dom()
            .map(|v| crate::gateway::responses_chat::custom_tool_names(v))
            .unwrap_or_default(),
        _ => Vec::new(),
    };

    let mut body = parsed.clone_bytes();
    if caller != CallerProtocol::Gemini && !effective_model.is_empty() {
        body = rewrite_json_model(&body, effective_model);
    }

    let encoded = match conversion {
        BridgeConversion::PassThrough => {
            if caller == CallerProtocol::Chat {
                crate::gateway::chat_compat::sanitize_bytes(None, &body)
                    .map(Bytes::from)
                    .unwrap_or(body)
            } else {
                body
            }
        }
        BridgeConversion::AnthropicToChat => {
            crate::gateway::translate::anthropic_request(&body).map_err(|reason| {
                error_for_caller(
                    caller,
                    StatusCode::BAD_REQUEST,
                    &format!("Anthropic 请求转 Chat 失败：{reason}"),
                )
            })?
        }
        BridgeConversion::ChatToAnthropic => {
            let sanitized = crate::gateway::chat_compat::sanitize_bytes(None, &body)
                .map(Bytes::from)
                .unwrap_or(body);
            crate::gateway::translate::chat_to_anthropic_request(&sanitized).map_err(|reason| {
                error_for_caller(
                    caller,
                    StatusCode::BAD_REQUEST,
                    &format!("请求转 Anthropic Messages 失败：{reason}"),
                )
            })?
        }
        BridgeConversion::ResponsesToChat => {
            let value: Value = serde_json::from_slice(&body).map_err(|err| {
                error_for_caller(
                    caller,
                    StatusCode::BAD_REQUEST,
                    &format!("请求体 JSON 格式无效：{err}"),
                )
            })?;
            let chat = crate::gateway::responses_chat::request(&value).map_err(|reason| {
                error_for_caller(
                    caller,
                    StatusCode::BAD_REQUEST,
                    &format!("Responses 请求转 Chat 失败：{reason}"),
                )
            })?;
            Bytes::from(chat.to_string())
        }
        BridgeConversion::ResponsesToAnthropic => {
            let value: Value = serde_json::from_slice(&body).map_err(|err| {
                error_for_caller(
                    caller,
                    StatusCode::BAD_REQUEST,
                    &format!("请求体 JSON 格式无效：{err}"),
                )
            })?;
            let chat = crate::gateway::responses_chat::request(&value).map_err(|reason| {
                error_for_caller(
                    caller,
                    StatusCode::BAD_REQUEST,
                    &format!("Responses 请求转 Chat 失败：{reason}"),
                )
            })?;
            let chat_str = chat.to_string();
            crate::gateway::translate::chat_to_anthropic_request(chat_str.as_bytes()).map_err(
                |reason| {
                    error_for_caller(
                        caller,
                        StatusCode::BAD_REQUEST,
                        &format!("请求转 Anthropic Messages 失败：{reason}"),
                    )
                },
            )?
        }
        BridgeConversion::GeminiToChat => {
            let chat = crate::gateway::adapter::gemini::to_openai_chat(
                &body,
                effective_model,
                gemini_stream,
            )
            .map_err(|reason| error_for_caller(caller, StatusCode::BAD_REQUEST, &reason))?;
            Bytes::from(chat.to_string())
        }
    };

    let final_bytes = if caller != CallerProtocol::Gemini
        && conversion != BridgeConversion::PassThrough
        && !effective_model.is_empty()
    {
        rewrite_json_model(&encoded, effective_model)
    } else {
        encoded
    };

    Ok((final_bytes, custom_tools))
}

pub(crate) async fn decode_response(
    conversion: BridgeConversion,
    response: Response,
    requested_model: &str,
    effective_model: &str,
    custom_tools: Vec<String>,
) -> Response {
    let label_model = if requested_model.trim().is_empty() {
        effective_model
    } else {
        requested_model
    };
    match conversion {
        BridgeConversion::PassThrough => response,
        BridgeConversion::AnthropicToChat => {
            crate::gateway::translate::anthropic_response(response, label_model).await
        }
        BridgeConversion::ChatToAnthropic => {
            crate::gateway::translate::chat_response(response, label_model).await
        }
        BridgeConversion::ResponsesToChat => {
            crate::gateway::responses_chat::response_body(response, custom_tools).await
        }
        BridgeConversion::ResponsesToAnthropic => {
            let chat_form = crate::gateway::translate::chat_response(response, label_model).await;
            crate::gateway::responses_chat::response_body(chat_form, custom_tools).await
        }
        BridgeConversion::GeminiToChat => {
            crate::gateway::adapter::gemini::response_from_openai_chat(response, effective_model)
                .await
        }
    }
}

fn rewrite_json_model(bytes: &[u8], model: &str) -> Bytes {
    let Ok(mut value) = serde_json::from_slice::<Value>(bytes) else {
        return Bytes::copy_from_slice(bytes);
    };
    let Some(obj) = value.as_object_mut() else {
        return Bytes::copy_from_slice(bytes);
    };
    let current = obj
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if current == model {
        return Bytes::copy_from_slice(bytes);
    }
    obj.insert("model".to_string(), Value::String(model.to_string()));
    Bytes::from(value.to_string())
}

pub(crate) fn copy_upstream_headers_to_axum(
    upstream_headers: &reqwest::header::HeaderMap,
) -> HeaderMap {
    let mut out = HeaderMap::new();
    for (name, value) in upstream_headers {
        let key = name.as_str().to_ascii_lowercase();
        if matches!(
            key.as_str(),
            "connection"
                | "keep-alive"
                | "proxy-authenticate"
                | "proxy-authorization"
                | "te"
                | "trailer"
                | "transfer-encoding"
                | "upgrade"
                | "content-length"
        ) {
            continue;
        }
        if let (Ok(hname), Ok(hval)) = (
            HeaderName::from_bytes(name.as_str().as_bytes()),
            HeaderValue::from_bytes(value.as_bytes()),
        ) {
            out.append(hname, hval);
        }
    }
    out
}
