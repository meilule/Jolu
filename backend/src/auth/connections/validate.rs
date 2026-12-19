/// 上游错误体里给人看的短消息：`{"message":…}` 或 OpenAI 形态的 `{"error":{"message":…}}`。
/// 超过 120 字、空串、或不是对象都不取——宁可用通用文案，也不把整页 HTML 塞进提示。
pub fn upstream_message(body: &str) -> Option<String> {
    let body: serde_json::Value = serde_json::from_str(body).ok()?;
    let message = body
        .get("message")
        .and_then(|value| value.as_str())
        .or_else(|| body.get("error").and_then(|error| error.get("message")).and_then(|value| value.as_str()))?;
    let message = message.trim();
    (!message.is_empty() && message.chars().count() <= 120).then(|| message.to_string())
}

/// new-api 系中转站的非对话接口类型：生图、视频、向量、重排模型混进代码模型池只会报错。
const NON_CHAT_ENDPOINT_TYPES: &[&str] = &[
    "image-generation",
    "openai-video",
    "embeddings",
    "jina-rerank",
];

/// 常见的 Anthropic / 编程套餐兼容子路径；主地址 `/v1/models` 返回 404/405 时按长度降序剥离重试。
const KNOWN_COMPAT_SUFFIXES: &[&str] = &[
    "/anthropic/tokenplan/personal",
    "/anthropic/tokenplan/team",
    "/api/claudecode",
    "/api/anthropic",
    "/apps/anthropic",
    "/plan/anthropic",
    "/api/coding",
    "/api/plan",
    "/claudecode",
    "/anthropic",
    "/step_plan",
    "/coding",
    "/claude",
];

fn is_non_chat_model(entry: &serde_json::Value) -> bool {
    entry
        .get("supported_endpoint_types")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.first())
        .and_then(|v| v.as_str())
        .is_some_and(|kind| NON_CHAT_ENDPOINT_TYPES.contains(&kind))
}

fn push_unique_model(ids: &mut Vec<String>, id: &str) {
    let trimmed = id.trim();
    if !trimmed.is_empty() && !ids.iter().any(|existing| existing == trimmed) {
        ids.push(trimmed.to_string());
    }
}

/// 从 `/v1/models` 或目录响应中提取模型 ID（去重、保序、滤除非对话模型）。
/// 优先读 `data[].id`（OpenAI / Anthropic / new-api），若无则兼容 `models[].slug|id|name`（Gemini / Codex）。
pub fn extract_model_ids(body: &serde_json::Value) -> Vec<String> {
    let mut ids = Vec::new();
    if let Some(items) = body.get("data").and_then(|d| d.as_array()) {
        for item in items {
            if is_non_chat_model(item) {
                continue;
            }
            if let Some(id) = item.get("id").and_then(|v| v.as_str()) {
                push_unique_model(&mut ids, id);
            }
        }
    }
    if !ids.is_empty() {
        return ids;
    }
    if let Some(items) = body.get("models").and_then(|m| m.as_array()) {
        for item in items {
            let candidate = ["slug", "id"]
                .iter()
                .find_map(|k| item.get(*k).and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()))
                .or_else(|| {
                    item.get("name")
                        .and_then(|v| v.as_str())
                        .and_then(|s| s.strip_prefix("models/"))
                        .filter(|s| !s.trim().is_empty())
                });
            if let Some(id) = candidate {
                push_unique_model(&mut ids, id);
            }
        }
    }
    ids
}

/// 构造模型列表候选地址：首选标准 `models_endpoint`，遇到兼容子路径（如 `/api/anthropic`、`/coding`）
/// 时追加剥离后缀后的 `/v1/models` 与 `/models`，仅在 404/405 时顺序回退（同源、不跟随重定向）。
pub fn models_url_candidates(base_url: &str, protocol: &str) -> Result<Vec<String>, String> {
    let primary = models_endpoint(base_url, protocol, None)?;
    let mut out = vec![primary];
    let mut push = |url: String| {
        if !out.contains(&url) {
            out.push(url);
        }
    };
    let trimmed = base_url.trim().trim_end_matches('/');
    let lower = trimmed.to_ascii_lowercase();
    for suffix in KNOWN_COMPAT_SUFFIXES {
        if lower.ends_with(suffix) {
            let stripped = trimmed[..trimmed.len() - suffix.len()].trim_end_matches('/');
            if let Ok(url) = api_endpoint(stripped, "openai", "/models") {
                push(url);
            }
            if !stripped.ends_with("/models") {
                push(format!("{stripped}/models"));
            }
            break;
        }
    }
    if !trimmed.ends_with("/models") {
        push(format!("{trimmed}/models"));
    }
    Ok(out)
}

/// 火山方舟 Coding Plan / Agent Plan 内置模型列表（对照 Magpie / models.dev 2026-12-19）。
/// Coding 的 `/models` 会返回方舟通用大盘而非套餐模型，Agent 的 `/models` 直接 404；按量 `/api/v3` 仍走实时拉取。
const VOLCENGINE_PLAN_MODELS: &[&str] = &[
    "ark-code-latest",
    "doubao-seed-evolving",
    "doubao-seed-2.1-pro",
    "doubao-seed-2.1-lite",
    "doubao-seed-2.0-mini",
    "glm-5.4",
    "glm-5.3-flash",
    "glm-5.3",
    "deepseek-v4.1-flash-1214",
    "deepseek-v4.1-flash",
    "deepseek-v4.1-flash-economy",
    "deepseek-v4-flash",
    "deepseek-v4-pro",
    "kimi-k3.1-pro",
    "kimi-k3",
    "kimi-k2.8-preview",
];

/// 阿里百炼 / 千问平台 / Qwen Cloud Token Plan 兜底文本模型列表（对照 Magpie / models.dev 2026-12-19）。
const ALIBABA_PLAN_MODELS: &[&str] = &[
    "auto",
    "qwen4-max",
    "qwen4-max-preview",
    "qwen3.8-max",
    "qwen3.8-flash",
    "qwen3.7-max",
    "qwen3.7-plus",
    "qwen3.6-flash",
    "deepseek-v4.1-flash-1214",
    "deepseek-v4.1-flash",
    "deepseek-v4.1-flash-1017",
    "deepseek-v4-pro",
    "deepseek-v4-pro-0813",
    "deepseek-v4-flash-0731",
    "glm-5.4",
    "glm-5.3",
    "glm-5.2",
    "kimi-k3.1-pro",
];

/// 百度千帆个人 / 企业 Token Plan 内置模型列表（`/models` 返 404，按量 `/v2` 仍实时拉取）。
const QIANFAN_PLAN_MODELS: &[&str] = &[
    "qianfan-code-latest",
    "deepseek-v4.1-flash",
    "deepseek-v4-pro",
    "deepseek-v4-pro-0813",
    "deepseek-v4-flash",
    "deepseek-v4-flash-0731",
    "deepseek-v3.2",
    "glm-5.3",
    "glm-5.3-flash",
    "glm-5.2",
    "glm-5.1",
    "glm-5",
];

/// 腾讯云 Token Plan 国内站（个人与企业已统一迁至 `tokenhub.tencentmaas.com/plan*`，对照 Magpie / models.dev 2026-12-19）。
const TENCENT_CHINA_PLAN_MODELS: &[&str] = &[
    "tc-code-latest",
    "auto",
    "hy4",
    "hy4-flash",
    "hy3",
    "glm-5.4",
    "glm-5.3",
    "glm-5.3-flash",
    "glm-5.3-flashx",
    "glm-5.2",
    "kimi-k3.1-pro",
    "kimi-k3.1-pro-highspeed",
    "kimi-k3",
    "kimi-k2.8-preview",
    "kimi-k2.7-code",
    "kimi-k2.7-code-highspeed",
    "kimi-k2.6",
    "deepseek-v4.1-flash-1214",
    "deepseek-v4.1-flash-1017",
    "deepseek-v4.1-flash",
    "deepseek-v4-pro",
    "deepseek-v4-pro-0813",
    "deepseek-v4-pro-202606",
    "minimax-m4",
    "minimax-m4-highspeed",
    "minimax-m3.1-flash",
    "minimax-m3",
    "mimo-v2.6-pro",
    "mimo-v2.6-flash",
    "step-5",
];

/// 腾讯云企业 Token Plan（国际站 `tokenhub-intl.tencentmaas.com/plan*` / `tokenhub-intl.tencentcloudmaas.com/plan*`）兜底模型列表（对照 Magpie / models.dev 2026-12-19）。
const TENCENT_ENTERPRISE_INTL_PLAN_MODELS: &[&str] = &[
    "auto",
    "hy4",
    "hy4-flash",
    "glm-5.4",
    "glm-5.3",
    "glm-5.3-flash",
    "glm-5.3-flashx",
    "glm-5.2",
    "kimi-k3.1-pro",
    "kimi-k3.1-pro-highspeed",
    "kimi-k3",
    "kimi-k2.8-preview",
    "kimi-k2.7-code",
    "kimi-k2.7-code-highspeed",
    "deepseek-v4.1-flash-1214",
    "deepseek-v4.1-flash-1017",
    "deepseek-v4.1-flash",
    "deepseek-v4-pro",
    "deepseek-v4-pro-0813",
    "deepseek-v4-pro-202606",
    "minimax-m4",
    "minimax-m4-highspeed",
    "minimax-m3.1-flash",
    "minimax-m3",
    "mimo-v2.6-pro",
    "mimo-v2.6-flash",
    "step-5",
];

/// 华为云 MaaS Token Plan 兜底模型列表（对照 Magpie / models.dev 2026-12-19）。
const HUAWEICLOUD_PLAN_MODELS: &[&str] = &[
    "openpangu-2.0-pro",
    "openpangu-2.0-flash",
    "glm-5.3",
    "glm-5.2",
    "glm-5.1",
    "kimi-k2.6",
    "deepseek-v4.1-flash-1017",
    "deepseek-v4.1-flash",
    "deepseek-v4-flash",
];

fn under_path(path: &str, prefix: &str) -> bool {
    path == prefix || path.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('/'))
}

/// 明确无 `/models` 枚举接口（或返回非套餐大盘）的官方套餐端点，直接提供对应内置模型清单。
fn fixed_plan_models(base_url: &str) -> Option<&'static [&'static str]> {
    let parsed = reqwest::Url::parse(base_url.trim()).ok()?;
    if parsed.scheme() != "https" {
        return None;
    }
    let host = parsed.host_str()?.to_ascii_lowercase();
    let path = parsed.path().trim_end_matches('/');
    if host.starts_with("ark.") && host.ends_with(".volces.com")
        && (under_path(path, "/api/coding") || under_path(path, "/api/plan"))
    {
        return Some(VOLCENGINE_PLAN_MODELS);
    }
    match host.as_str() {
        "qianfan.baidubce.com"
            if under_path(path, "/v2/tokenplan/personal")
                || under_path(path, "/v2/tokenplan/team")
                || under_path(path, "/anthropic/tokenplan/personal")
                || under_path(path, "/anthropic/tokenplan/team") =>
        {
            Some(QIANFAN_PLAN_MODELS)
        }
        "api.lkeap.cloud.tencent.com" if under_path(path, "/plan") => Some(TENCENT_CHINA_PLAN_MODELS),
        _ => None,
    }
}

/// 优先尝试远端 `/models`、在 404/405 或空列表时回退内置清单的官方套餐端点。
pub(super) fn fallback_plan_models(base_url: &str) -> Option<&'static [&'static str]> {
    let parsed = reqwest::Url::parse(base_url.trim()).ok()?;
    if parsed.scheme() != "https" {
        return None;
    }
    let host = parsed.host_str()?.to_ascii_lowercase();
    let path = parsed.path().trim_end_matches('/');
    match host.as_str() {
        "token-plan.cn-beijing.maas.aliyuncs.com"
        | "token-plan.ap-southeast-1.maas.aliyuncs.com"
        | "token-plan.maas.qianwenaiapi.com"
        | "token-plan.maas.qwencloudapi.com" => Some(ALIBABA_PLAN_MODELS),
        "tokenhub.tencentmaas.com" if under_path(path, "/plan") => Some(TENCENT_CHINA_PLAN_MODELS),
        "tokenhub-intl.tencentmaas.com" | "tokenhub-intl.tencentcloudmaas.com" if under_path(path, "/plan") => Some(TENCENT_ENTERPRISE_INTL_PLAN_MODELS),
        "api.modelarts-maas.com" if under_path(path, "/plan") => Some(HUAWEICLOUD_PLAN_MODELS),
        _ => None,
    }
}

/// 连接指回本机 Jolu 网关自身时的统一提示（见 `gateway::wiring::is_self_upstream`）。
pub const SELF_UPSTREAM_ERROR: &str = "这个地址和 Key 是 Jolu 自己的模型路由（接线后写进工具配置的值），不能再作为上游来源；请填写真实供应商的地址与 Key";

/// 「获取模型」（画布 18）：从网关拉取可用模型列表。
/// Claude 与 Anthropic 兼容的自定义供应商走 x-api-key + anthropic-version，OpenAI 兼容网关走 Bearer；
/// 主地址返回 404/405 时按兼容候选列表顺序回退。
pub fn fetch_models(platform: &str, protocol: Option<&str>, base_url: &str, secret: &str) -> Result<Vec<String>, String> {
    if crate::gateway::wiring::is_self_upstream(base_url, secret) {
        return Err(SELF_UPSTREAM_ERROR.into());
    }
    if platform == "croli" || crate::croli_quota::is_croli_gateway_base(base_url) {
        return crate::croli_quota::fetch_models_blocking(secret);
    }
    if let Some(models) = fixed_plan_models(base_url) {
        if secret.trim().is_empty() {
            return Err("获取模型失败：请先填写 API Key".into());
        }
        return Ok(models.iter().map(|m| (*m).to_string()).collect());
    }
    let protocol = auth_protocol(platform, protocol);
    let candidates = models_url_candidates(base_url, protocol)?;
    let fallback = fallback_plan_models(base_url);
    let client = keyed_client(10)?;
    let mut last_err: Option<String> = None;

    for (idx, url) in candidates.iter().enumerate() {
        let resp = apply_auth(client.get(url), protocol, secret)
            .send()
            .map_err(|e| format!("无法连接网关：{}", e.without_url()))?;
        let status = resp.status();
        if status.is_redirection() {
            return Err(redirect_error(status));
        }
        if !status.is_success() {
            let detail = upstream_message(&resp.text().unwrap_or_default());
            let err = match detail {
                Some(message) => format!("获取模型失败：HTTP {status}（{message}），请检查 Key 与地址"),
                None => format!("获取模型失败：HTTP {status}，请检查 Key 与地址"),
            };
            if matches!(status.as_u16(), 404 | 405) && idx + 1 < candidates.len() {
                last_err = Some(err);
                continue;
            }
            if matches!(status.as_u16(), 404 | 405) {
                if let Some(models) = fallback {
                    return Ok(models.iter().map(|m| (*m).to_string()).collect());
                }
            }
            return Err(err);
        }
        let Ok(body) = resp.json::<serde_json::Value>() else {
            if idx + 1 < candidates.len() {
                last_err = Some("响应解析失败：返回的不是有效 JSON".into());
                continue;
            }
            return Err("响应解析失败：网关返回的不是有效 JSON".into());
        };
        let ids = extract_model_ids(&body);
        if !ids.is_empty() {
            return Ok(ids);
        }
        if idx + 1 < candidates.len() {
            last_err = Some("网关返回了空模型列表".into());
            continue;
        }
        if let Some(models) = fallback {
            return Ok(models.iter().map(|m| (*m).to_string()).collect());
        }
        return Err("网关返回了空模型列表".into());
    }

    if let Some(models) = fallback {
        return Ok(models.iter().map(|m| (*m).to_string()).collect());
    }
    Err(last_err.unwrap_or_else(|| "网关返回了空模型列表".into()))
}

/// 「获取强度」已移除：思考强度没有网关端点，由用户按模型直接选择
/// off/low/medium/high（与请求日志 effort 列同口径），无需网络请求。

/// {base} → {base}/v1/models[/{model}]。用户可能填 https://gw.test
/// 或已带 /v1 的地址，两种都归一；仅接受 HTTP(S)。
/// {base} → {base}/v1/models[/{model}]。用户可能填 https://gw.test
/// 或已带 /v1 的地址，两种都归一；仅接受 HTTP(S)。
/// 「获取模型」与「获取强度」（effort_map）共用。
pub fn models_endpoint(base_url: &str, protocol: &str, model: Option<&str>) -> Result<String, String> {
    let tail = match model {
        Some(m) => format!("/models/{m}"),
        None => "/models".to_string(),
    };
    api_endpoint(base_url, protocol, &tail)
}

/// 判断已去尾斜杠的 `base_url` 是否已携带版本或协议根路径，无需再补 `/v1` 或 `/v1beta`。
///
/// - Gemini 兼容：仅 `/v1beta`、`/v1`、`/v1alpha` 视为已带版本前缀；
/// - OpenAI 兼容：以 `/v<数字>`（`/v1`、火山 `/api/v3`、智谱 `/paas/v4`、千帆 `/v2`、华为 `/plan/v2` 等）、
///   `/openai`（Gemini）、`/openrouter`（Kilo）或百度千帆 `/tokenplan/personal` / `/tokenplan/team` 结尾均视为已带前缀；
/// - Anthropic 兼容：仅 `/v1` 与 `/openai` 不再补 `/v1`（`/api/coding`、`/anthropic` 等仍拼 `/v1/messages`）。
pub fn base_has_version_prefix(trimmed_base: &str, protocol: &str) -> bool {
    let lower = trimmed_base.to_ascii_lowercase();
    if protocol == "gemini" {
        return lower.ends_with("/v1beta") || lower.ends_with("/v1") || lower.ends_with("/v1alpha");
    }
    if lower.ends_with("/v1") || lower.ends_with("/openai") {
        return true;
    }
    if protocol == "anthropic" {
        return false;
    }
    let versioned = lower.rsplit('/').next().is_some_and(|last| {
        last.len() > 1 && last.starts_with('v') && last[1..].bytes().all(|b| b.is_ascii_digit())
    });
    versioned
        || lower.ends_with("/tokenplan/personal")
        || lower.ends_with("/tokenplan/team")
        || lower.ends_with("/openrouter")
}

/// 将网关入站路径（如 `/v1/chat/completions`、`/v1/responses`、`/v1/messages?beta=true`）
/// 归一到上游 `base_url` 下，返回去除多余 `/v1` 后的有效相对路径。
pub fn strip_redundant_v1<'a>(base_url: &str, protocol: &str, path_and_query: &'a str) -> &'a str {
    let trimmed = base_url.trim().trim_end_matches('/');
    if base_has_version_prefix(trimmed, protocol) && path_and_query.starts_with("/v1/") {
        &path_and_query[3..]
    } else {
        path_and_query
    }
}

/// {base} → {base}/v1{tail}（Gemini 为 `/v1beta{tail}`）；已带版本前缀时直接拼接。仅接受 HTTP(S)。
pub fn api_endpoint(base_url: &str, protocol: &str, tail: &str) -> Result<String, String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    let parsed = reqwest::Url::parse(trimmed).map_err(|_| "网关地址格式无效".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("网关地址必须使用 HTTP 或 HTTPS".into());
    }
    if base_has_version_prefix(trimmed, protocol) {
        Ok(format!("{trimmed}{tail}"))
    } else if protocol == "gemini" {
        Ok(format!("{trimmed}/v1beta{tail}"))
    } else {
        Ok(format!("{trimmed}/v1{tail}"))
    }
}

/// 「验证模型」（画板 27「接口不支持模型列表」）：模型接口不可用、用户手填模型 ID 时，
/// 由用户确认后发送**一次**最小请求（max_tokens = 1）确认地址、密钥与模型可用。可能产生少量 API 用量，
/// 只在用户点击并确认后调用；Key 只用于本次请求，错误信息不回显 Key。
pub fn verify_model(protocol: &str, base_url: &str, secret: &str, model: &str) -> Result<(), String> {
    let model = model.trim();
    if model.is_empty() {
        return Err("请填写模型 ID".into());
    }
    let (url, proto, body) = if protocol == "gemini" {
        let model_path = model.strip_prefix("models/").unwrap_or(model);
        let url = api_endpoint(base_url, "gemini", &format!("/models/{model_path}:generateContent"))?;
        let body = serde_json::json!({
            "contents": [{ "role": "user", "parts": [{ "text": "ping" }] }],
            "generationConfig": { "maxOutputTokens": 1 }
        });
        (url, "gemini", body)
    } else if protocol == "openai_responses" {
        let url = api_endpoint(base_url, "openai_responses", "/responses")?;
        let body = serde_json::json!({
            "model": model,
            "input": "ping",
            "max_output_tokens": 16
        });
        (url, "openai_responses", body)
    } else {
        let anthropic = protocol == "anthropic";
        let proto = if anthropic { "anthropic" } else { "openai" };
        let url = api_endpoint(base_url, proto, if anthropic { "/messages" } else { "/chat/completions" })?;
        let body = serde_json::json!({
            "model": model,
            "max_tokens": 1,
            "messages": [{ "role": "user", "content": "ping" }]
        });
        (url, proto, body)
    };
    let resp = apply_auth(keyed_client(30)?.post(&url), proto, secret)
        .json(&body)
        .send()
        .map_err(|e| format!("无法连接服务：{}", e.without_url()))?;
    check_verify_response(resp, secret)
}

fn check_verify_response(resp: reqwest::blocking::Response, secret: &str) -> Result<(), String> {
    let status = resp.status();
    if status.is_success() {
        return Ok(());
    }
    if status.is_redirection() {
        return Err(redirect_error(status));
    }
    // 服务返回的错误说明（截断）有助于判断是模型 ID 还是参数问题；服务若回显了 Key，先打码
    let detail = resp.json::<serde_json::Value>().ok()
        .and_then(|v| v.pointer("/error/message").and_then(|m| m.as_str()).map(str::to_string))
        .map(|m| if secret.is_empty() { m } else { m.replace(secret, "****") })
        .map(|m| format!("：{}", m.chars().take(160).collect::<String>()))
        .unwrap_or_default();
    Err(match status.as_u16() {
        401 | 403 => format!("验证失败：HTTP {status}，API Key 无效或没有该模型的权限{detail}"),
        404 => format!("验证失败：HTTP {status}，服务未找到该模型或接口，请检查模型 ID 与 Base URL{detail}"),
        429 => format!("验证失败：HTTP {status}，服务限流或额度不足，请稍后再试{detail}"),
        _ => format!("验证失败：HTTP {status}{detail}"),
    })
}

/// 带 Key 请求用的客户端：**不跟随重定向**。reqwest 跨主机跳转只删 Authorization 等头、不删 x-api-key，
/// https 跳到同主机 http 时还会明文发出 Key（先例：provider_key.rs、quota.rs）。
pub fn keyed_client(timeout_secs: u64) -> Result<reqwest::blocking::Client, String> {
    // 代理按应用联网方式（任务 2.3）
    crate::net::blocking_builder()
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.without_url().to_string())
}

/// 3xx 一律不跟随，也不回显 Location（目标地址可能带凭证）
pub fn redirect_error(status: reqwest::StatusCode) -> String {
    format!("服务返回重定向（HTTP {status}），请填写最终地址")
}

/// 自定义供应商更换 API Key 时必须同时带上模型：后端校验只看「有模型」（D-11），
/// 新 Key 的可达性由前端用新 Key 获取模型或「验证模型」保证（画板 27）。
pub fn check_custom_key_change(platform: &str, model: Option<&str>) -> Result<(), String> {
    if platform != "custom" || model.is_some_and(|m| !m.trim().is_empty()) {
        return Ok(());
    }
    Err("自定义供应商更换 API Key 后，请在「编辑」中用新密钥重新获取模型或验证手填模型，再保存".into())
}

/// 鉴权协议：Claude 固定为 anthropic；其余按保存的协议，未记录时按 OpenAI 兼容。
pub fn auth_protocol(platform: &str, protocol: Option<&str>) -> &'static str {
    if platform == "claude" || protocol == Some("anthropic") {
        "anthropic"
    } else if protocol == Some("gemini") {
        "gemini"
    } else if protocol == Some("openai_responses") {
        "openai_responses"
    } else {
        "openai"
    }
}

/// 按主协议与多协议/分协议地址覆盖顺序拉取可用模型；主协议成功后立即返回，失败时尝试其余已支持协议。
pub fn fetch_models_with_urls(
    platform: &str,
    primary_protocol: Option<&str>,
    supported_protocols: &[String],
    base_url: Option<&str>,
    protocol_urls: &std::collections::HashMap<String, String>,
    secret: &str,
) -> Result<Vec<String>, String> {
    let primary = auth_protocol(platform, primary_protocol);
    let mut order: Vec<String> = vec![primary.to_string()];
    for proto in supported_protocols {
        if !order.iter().any(|existing| existing == proto) {
            order.push(proto.clone());
        }
    }
    let mut first_err: Option<String> = None;
    for proto in order {
        let Some(url) = super::resolve_protocol_url(&proto, base_url, protocol_urls) else {
            continue;
        };
        match fetch_models(platform, Some(&proto), &url, secret) {
            Ok(list) if !list.is_empty() => return Ok(list),
            Ok(_) => {
                if first_err.is_none() {
                    first_err = Some("网关返回了空模型列表".into());
                }
            }
            Err(err) => {
                if first_err.is_none() {
                    first_err = Some(err);
                }
            }
        }
    }
    Err(first_err.unwrap_or_else(|| "这个连接没有可用的地址，请先编辑连接补全".into()))
}

/// 鉴权头：anthropic 走 x-api-key + anthropic-version；gemini 走 x-goog-api-key；其余（OpenAI 兼容）走 Bearer。
pub fn apply_auth(req: reqwest::blocking::RequestBuilder, protocol: &str, secret: &str) -> reqwest::blocking::RequestBuilder {
    if protocol == "anthropic" {
        req.header("x-api-key", secret).header("anthropic-version", "2023-06-01")
    } else if protocol == "gemini" {
        req.header("x-goog-api-key", secret)
    } else {
        req.header("Authorization", format!("Bearer {secret}"))
    }
}
