//! 华为云码道（CodeArts）Chat 请求体改写、超长工具名截断/还原、SSE 头部错误嗅探与流式折叠。
//!
//! 协议参考 MIT 开源插件 `magpie-community/plugins`（`packages/codearts/index.mjs`）。

use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap, HashSet};

use crate::auth::browser::codearts::sha256_hex;

pub(crate) const MAX_OUTPUT_TOKENS: i64 = 65_536;
pub(crate) const MAX_SIGNED_BODY: usize = 12 * 1024 * 1024;
pub(crate) const INFERHUB_BODY_LIMIT: usize = 10 * 1000 * 1000;
pub(crate) const SSE_PEEK_LIMIT: usize = 16 * 1024;
pub(crate) const SESSION_LIMIT_ERROR: &str = "TM.00001041";
pub(crate) const GATEWAY_REFUSED: &str = "TM.00000001";

const TOOL_NAME_LIMIT: usize = 64;
const TOOL_NAME_KEEP: usize = 55;

pub(crate) struct PreparedChat {
    pub(crate) body: Value,
    pub(crate) model: String,
    pub(crate) fold: bool,
    pub(crate) injected_thinking: bool,
    pub(crate) injected_tool_stream: bool,
    pub(crate) tool_names: Option<HashMap<String, String>>,
}

pub(crate) fn upstream_model_id(raw: &str) -> &str {
    raw.strip_prefix("codearts/").unwrap_or(raw).trim()
}

fn reasoning_levels_for(model: &str) -> &'static [&'static str] {
    match model.to_ascii_lowercase().as_str() {
        "deepseek-v4.1-flash-1017"
        | "deepseek-v4.1-flash"
        | "glm-5.3"
        | "glm-5.2"
        | "glm-5.2-sft-harmony"
        | "openpangu-2.0-pro"
        | "openpangu-2.0-flash"
        | "speed" => &["none", "low", "medium", "high", "xhigh", "max"],
        "glm-5.3-flash" => &["none", "low", "high", "max"],
        "kimi-k3" | "kimi-k3.1-pro" => &["low", "medium", "high", "xhigh", "max"],
        _ => &[],
    }
}

fn cut_tool_name(name: &str, salt: u32) -> String {
    let head: String = name.chars().take(TOOL_NAME_KEEP).collect();
    let input = if salt == 0 {
        name.to_string()
    } else {
        format!("{name}\0{salt}")
    };
    let digest = sha256_hex(input.as_bytes());
    format!("{head}_{}", &digest[..8])
}

fn collect_tool_names(body: &Value) -> Vec<String> {
    let mut names = Vec::new();
    if let Some(tools) = body.get("tools").and_then(Value::as_array) {
        for t in tools {
            if let Some(n) = t.pointer("/function/name").and_then(Value::as_str) {
                names.push(n.to_string());
            }
        }
    }
    if let Some(funcs) = body.get("functions").and_then(Value::as_array) {
        for f in funcs {
            if let Some(n) = f.get("name").and_then(Value::as_str) {
                names.push(n.to_string());
            }
        }
    }
    if let Some(n) = body.pointer("/tool_choice/function/name").and_then(Value::as_str) {
        names.push(n.to_string());
    }
    if let Some(n) = body.pointer("/function_call/name").and_then(Value::as_str) {
        names.push(n.to_string());
    }
    if let Some(msgs) = body.get("messages").and_then(Value::as_array) {
        for m in msgs {
            if let Some(calls) = m.get("tool_calls").and_then(Value::as_array) {
                for c in calls {
                    if let Some(n) = c.pointer("/function/name").and_then(Value::as_str) {
                        names.push(n.to_string());
                    }
                }
            }
            if let Some(n) = m.pointer("/function_call/name").and_then(Value::as_str) {
                names.push(n.to_string());
            }
            if matches!(m.get("role").and_then(Value::as_str), Some("tool" | "function")) {
                if let Some(n) = m.get("name").and_then(Value::as_str) {
                    names.push(n.to_string());
                }
            }
        }
    }
    names
}

fn replace_tool_name_slot(slot: &mut Value, map: &HashMap<String, String>) {
    if let Some(cur) = slot.as_str() {
        if let Some(cut) = map.get(cur) {
            *slot = Value::String(cut.clone());
        }
    }
}

/// 将超过 64 字符的 MCP 工具名稳定截断为 `前55字符_8位SHA256`，返回「短名 -> 原名」映射。
pub(crate) fn shorten_tool_names(body: &mut Value) -> Option<HashMap<String, String>> {
    let all = collect_tool_names(body);
    if !all.iter().any(|n| n.chars().count() > TOOL_NAME_LIMIT) {
        return None;
    }
    let taken: HashSet<String> = all
        .iter()
        .filter(|n| n.chars().count() <= TOOL_NAME_LIMIT)
        .cloned()
        .collect();
    let long: BTreeSet<String> = all
        .into_iter()
        .filter(|n| n.chars().count() > TOOL_NAME_LIMIT)
        .collect();
    let mut forward: HashMap<String, String> = HashMap::new();
    let mut reverse: HashMap<String, String> = HashMap::new();
    for name in long {
        let mut cut = cut_tool_name(&name, 0);
        let mut salt = 1u32;
        while taken.contains(&cut) || reverse.contains_key(&cut) {
            cut = cut_tool_name(&name, salt);
            salt += 1;
        }
        forward.insert(name.clone(), cut.clone());
        reverse.insert(cut, name);
    }
    if let Some(tools) = body.get_mut("tools").and_then(Value::as_array_mut) {
        for t in tools {
            if let Some(slot) = t.pointer_mut("/function/name") {
                replace_tool_name_slot(slot, &forward);
            }
        }
    }
    if let Some(funcs) = body.get_mut("functions").and_then(Value::as_array_mut) {
        for f in funcs {
            if let Some(slot) = f.get_mut("name") {
                replace_tool_name_slot(slot, &forward);
            }
        }
    }
    if let Some(slot) = body.pointer_mut("/tool_choice/function/name") {
        replace_tool_name_slot(slot, &forward);
    }
    if let Some(slot) = body.pointer_mut("/function_call/name") {
        replace_tool_name_slot(slot, &forward);
    }
    if let Some(msgs) = body.get_mut("messages").and_then(Value::as_array_mut) {
        for m in msgs {
            if let Some(calls) = m.get_mut("tool_calls").and_then(Value::as_array_mut) {
                for c in calls {
                    if let Some(slot) = c.pointer_mut("/function/name") {
                        replace_tool_name_slot(slot, &forward);
                    }
                }
            }
            if let Some(slot) = m.pointer_mut("/function_call/name") {
                replace_tool_name_slot(slot, &forward);
            }
            if matches!(m.get("role").and_then(Value::as_str), Some("tool" | "function")) {
                if let Some(slot) = m.get_mut("name") {
                    replace_tool_name_slot(slot, &forward);
                }
            }
        }
    }
    Some(reverse)
}

pub(crate) fn prepare_chat_body(raw: &[u8], edition: &str) -> Result<PreparedChat, String> {
    let mut body: Value = serde_json::from_slice(raw).map_err(|_| "请求体不是有效 JSON".to_string())?;
    let Some(obj) = body.as_object_mut() else {
        return Err("请求体必须是 JSON 对象".into());
    };
    let raw_model = obj
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let model = upstream_model_id(&raw_model).to_string();
    if model.is_empty() {
        return Err("请求缺少 model 字段".into());
    }
    obj.insert("model".into(), Value::String(model.clone()));

    let spoken = obj
        .get("reasoning_effort")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let levels = reasoning_levels_for(&model);
    if !spoken.is_empty() {
        if matches!(spoken.as_str(), "none" | "off" | "disabled") {
            obj.remove("reasoning_effort");
            if !obj.contains_key("thinking") {
                obj.insert("thinking".into(), json!({ "type": "disabled" }));
            }
        } else if levels.is_empty() || levels.contains(&spoken.as_str()) {
            obj.insert("reasoning_effort".into(), Value::String(spoken.clone()));
        } else {
            obj.remove("reasoning_effort");
        }
    }
    let injected_thinking = spoken.is_empty() && !obj.contains_key("thinking");
    if injected_thinking {
        obj.insert("thinking".into(), json!({ "type": "enabled" }));
    }

    let is_glm = model.to_ascii_lowercase().starts_with("glm-");
    let has_tools = obj.get("tools").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
    let injected_tool_stream = is_glm && has_tools && !obj.contains_key("tool_stream");
    if injected_tool_stream {
        obj.insert("tool_stream".into(), Value::Bool(true));
    }

    for k in ["max_tokens", "max_completion_tokens"] {
        if let Some(n) = obj.get(k).and_then(Value::as_i64) {
            if n > MAX_OUTPUT_TOKENS {
                obj.insert(k.into(), json!(MAX_OUTPUT_TOKENS));
            }
        }
    }

    if let Some(stop_val) = obj.remove("stop") {
        if edition == "global" {
            let list: Vec<Value> = match stop_val {
                Value::Array(arr) => arr
                    .into_iter()
                    .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
                    .collect(),
                Value::String(s) if !s.is_empty() => vec![Value::String(s)],
                _ => Vec::new(),
            };
            if !list.is_empty() {
                obj.insert("stop".into(), Value::Array(list));
            }
        }
    }

    let fold = obj.get("stream").and_then(Value::as_bool) != Some(true);
    obj.insert("stream".into(), Value::Bool(true));

    let tool_names = shorten_tool_names(&mut body);
    Ok(PreparedChat {
        body,
        model,
        fold,
        injected_thinking,
        injected_tool_stream,
        tool_names,
    })
}

pub(crate) fn restore_tool_names_in_completion(completion: &mut Value, names: &HashMap<String, String>) {
    if let Some(choices) = completion.get_mut("choices").and_then(Value::as_array_mut) {
        for ch in choices {
            if let Some(msg) = ch.get_mut("message") {
                if let Some(calls) = msg.get_mut("tool_calls").and_then(Value::as_array_mut) {
                    for c in calls {
                        if let Some(slot) = c.pointer_mut("/function/name") {
                            replace_tool_name_slot(slot, names);
                        }
                    }
                }
                if let Some(slot) = msg.pointer_mut("/function_call/name") {
                    replace_tool_name_slot(slot, names);
                }
            }
        }
    }
}

pub(crate) fn restore_tool_names_in_sse_line(line: &str, names: &HashMap<String, String>) -> String {
    let trimmed = line.trim_end_matches('\r');
    let Some(rest) = trimmed.strip_prefix("data:") else {
        return line.to_string();
    };
    let payload = rest.trim();
    if payload.is_empty() || payload == "[DONE]" {
        return line.to_string();
    }
    if !payload.contains("tool_calls") && !payload.contains("function_call") {
        return line.to_string();
    }
    let Ok(mut ev) = serde_json::from_str::<Value>(payload) else {
        return line.to_string();
    };
    let mut changed = false;
    if let Some(choices) = ev.get_mut("choices").and_then(Value::as_array_mut) {
        for ch in choices {
            if let Some(delta) = ch.get_mut("delta") {
                if let Some(calls) = delta.get_mut("tool_calls").and_then(Value::as_array_mut) {
                    for c in calls {
                        if let Some(slot) = c.pointer_mut("/function/name") {
                            if let Some(cur) = slot.as_str() {
                                if let Some(own) = names.get(cur) {
                                    *slot = Value::String(own.clone());
                                    changed = true;
                                }
                            }
                        }
                    }
                }
                if let Some(slot) = delta.pointer_mut("/function_call/name") {
                    if let Some(cur) = slot.as_str() {
                        if let Some(own) = names.get(cur) {
                            *slot = Value::String(own.clone());
                            changed = true;
                        }
                    }
                }
            }
        }
    }
    if !changed {
        return line.to_string();
    }
    let cr = if line.ends_with('\r') { "\r" } else { "" };
    format!("data: {}{cr}", serde_json::to_string(&ev).unwrap_or_else(|_| payload.to_string()))
}

pub(crate) fn parse_sse_events(text: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for line in text.lines() {
        let s = line.trim();
        let Some(rest) = s.strip_prefix("data:") else { continue };
        let payload = rest.trim();
        if payload.is_empty() || payload == "[DONE]" {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<Value>(payload) {
            out.push(v);
        }
    }
    out
}

pub(crate) fn error_code_of(text: &str) -> Option<String> {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#""(?:error_code|code)"\s*:\s*"((?:[A-Za-z]+\.)*[A-Za-z]*[0-9][0-9A-Za-z.]*)""#)
            .unwrap()
    });
    RE.captures(text)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

pub(crate) fn error_message_of(text: &str) -> Option<String> {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#""(?:error_msg|message)"\s*:\s*"((?:[^"\\]|\\.)*)""#).unwrap()
    });
    let raw = RE.captures(text)?.get(1)?.as_str();
    serde_json::from_str::<String>(&format!("\"{raw}\"")).ok().or_else(|| Some(raw.to_string()))
}

pub(crate) fn is_body_too_large(text: &str) -> bool {
    text.to_ascii_lowercase().contains("body too large")
}

pub(crate) fn is_over_inferhub_limit(bytes: usize, text: &str) -> bool {
    bytes > INFERHUB_BODY_LIMIT && text.contains("InferHub.001001005")
}

pub(crate) fn is_stale_credential(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("apig.0301")
        || lower.contains("apig.0307")
        || lower.contains("apig.0602")
        || lower.contains("security token has expired")
        || lower.contains("verify ak sk signature fail")
}

pub(crate) fn is_content_refused(text: &str) -> bool {
    text.contains("InferHub.ModelArts.81011")
}

pub(crate) fn is_not_multimodal(text: &str) -> bool {
    text.contains("InferHub.001001020.406") || text.to_ascii_lowercase().contains("not multimodal")
}

pub(crate) fn is_rate_limit_code(code: &str) -> bool {
    code.contains("4291")
        || code.contains("8111")
        || code == "429"
        || code.ends_with(".429")
        || code.contains(".429.")
}

pub(crate) fn embedded_error_status(code: &str) -> u16 {
    if is_rate_limit_code(code) {
        return 429;
    }
    if is_not_multimodal(code)
        || code.contains("InferHub.400")
        || code.ends_with(".400")
        || code.ends_with(".404")
        || code.contains(".400.")
        || code.contains(".404.")
    {
        return 400;
    }
    502
}

fn event_has_content(ev: &Value) -> bool {
    let Some(ch) = ev.pointer("/choices/0") else { return false };
    if ch.get("finish_reason").is_some_and(|v| !v.is_null()) || ch.get("message").is_some() {
        return true;
    }
    let Some(delta) = ch.get("delta") else { return false };
    if delta.get("content").and_then(Value::as_str).is_some_and(|s| !s.is_empty()) {
        return true;
    }
    if delta.get("reasoning_content").and_then(Value::as_str).is_some_and(|s| !s.is_empty()) {
        return true;
    }
    delta.get("tool_calls").and_then(Value::as_array).is_some_and(|a| !a.is_empty())
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum HeadVerdict {
    Answer,
    Error(String),
    NeedMore,
}

pub(crate) fn classify_head(text: &str, done: bool) -> HeadVerdict {
    if parse_sse_events(text).iter().any(event_has_content) {
        return HeadVerdict::Answer;
    }
    if done {
        if let Ok(v) = serde_json::from_str::<Value>(text) {
            if v.get("choices").and_then(Value::as_array).is_some() {
                return HeadVerdict::Answer;
            }
        }
    }
    if let Some(code) = error_code_of(text) {
        if done || text.find(&code).is_some_and(|i| text[i..].contains('\n')) {
            return HeadVerdict::Error(code);
        }
        return HeadVerdict::NeedMore;
    }
    if done || text.lines().any(|l| l.trim() == "data: [DONE]" || l.trim() == "data:[DONE]") {
        return HeadVerdict::Answer;
    }
    HeadVerdict::NeedMore
}

/// 将上游 SSE 完整文本折叠为单个 OpenAI `chat.completion` JSON 对象（供 `stream: false` 调用方）。
pub(crate) fn fold_sse_to_completion(
    text: &str,
    fallback_model: &str,
    tool_names: Option<&HashMap<String, String>>,
) -> Result<Value, (u16, Option<String>, String)> {
    let events = parse_sse_events(text);
    if events.iter().any(|ev| ev.get("choices").and_then(Value::as_array).is_some_and(|a| !a.is_empty())) {
        let mut content = String::new();
        let mut reasoning = String::new();
        let mut tool_calls: Vec<Value> = Vec::new();
        let mut open_slot: HashMap<usize, usize> = HashMap::new();
        let mut finish: Option<String> = None;
        let mut usage: Option<Value> = None;
        let mut model = fallback_model.to_string();
        let mut id = String::new();
        let mut created = 0i64;

        for ev in &events {
            if id.is_empty() {
                if let Some(s) = ev.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    id = s.to_string();
                }
            }
            if created == 0 {
                created = ev.get("created").and_then(Value::as_i64).unwrap_or(0);
            }
            if let Some(u) = ev.get("usage").filter(|u| !u.is_null()) {
                usage = Some(u.clone());
            }
            if let Some(m) = ev.get("model").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                model = m.to_string();
            }
            let Some(ch) = ev.pointer("/choices/0") else { continue };
            if let Some(fr) = ch.get("finish_reason").and_then(Value::as_str) {
                finish = Some(fr.to_string());
            }
            let Some(delta) = ch.get("delta") else { continue };
            if let Some(c) = delta.get("content").and_then(Value::as_str) {
                content.push_str(c);
            }
            if let Some(r) = delta.get("reasoning_content").and_then(Value::as_str) {
                reasoning.push_str(r);
            }
            if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
                for call in calls {
                    let idx = call.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                    let cid = call.get("id").and_then(Value::as_str).unwrap_or("");
                    let slot_pos = match open_slot.get(&idx).copied() {
                        Some(pos) => {
                            let existing_id = tool_calls[pos].get("id").and_then(Value::as_str).unwrap_or("");
                            if !cid.is_empty() && !existing_id.is_empty() && cid != existing_id {
                                let new_pos = tool_calls.len();
                                tool_calls.push(json!({ "id": "", "type": "function", "function": { "name": "", "arguments": "" } }));
                                open_slot.insert(idx, new_pos);
                                new_pos
                            } else {
                                pos
                            }
                        }
                        None => {
                            let new_pos = tool_calls.len();
                            tool_calls.push(json!({ "id": "", "type": "function", "function": { "name": "", "arguments": "" } }));
                            open_slot.insert(idx, new_pos);
                            new_pos
                        }
                    };
                    let slot = &mut tool_calls[slot_pos];
                    if !cid.is_empty() {
                        slot["id"] = Value::String(cid.to_string());
                    }
                    if let Some(t) = call.get("type").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                        slot["type"] = Value::String(t.to_string());
                    }
                    if let Some(name) = call.pointer("/function/name").and_then(Value::as_str) {
                        let cur = slot.pointer("/function/name").and_then(Value::as_str).unwrap_or("");
                        slot["function"]["name"] = Value::String(format!("{cur}{name}"));
                    }
                    if let Some(args) = call.pointer("/function/arguments").and_then(Value::as_str) {
                        let cur = slot.pointer("/function/arguments").and_then(Value::as_str).unwrap_or("");
                        slot["function"]["arguments"] = Value::String(format!("{cur}{args}"));
                    }
                }
            }
        }

        let mut msg = json!({ "role": "assistant", "content": content });
        if !reasoning.is_empty() {
            msg["reasoning_content"] = Value::String(reasoning);
        }
        if !tool_calls.is_empty() {
            msg["tool_calls"] = Value::Array(tool_calls.clone());
        }
        let finish_reason = finish.unwrap_or_else(|| if !tool_calls.is_empty() { "tool_calls" } else { "stop" }.into());
        let mut out = json!({
            "id": if id.is_empty() { format!("chatcmpl-{}", chrono::Utc::now().timestamp_millis()) } else { id },
            "object": "chat.completion",
            "created": if created > 0 { created } else { chrono::Utc::now().timestamp() },
            "model": model,
            "choices": [{ "index": 0, "message": msg, "finish_reason": finish_reason }],
        });
        if let Some(u) = usage {
            out["usage"] = u;
        }
        if let Some(map) = tool_names {
            restore_tool_names_in_completion(&mut out, map);
        }
        return Ok(out);
    }

    if let Ok(mut whole) = serde_json::from_str::<Value>(text) {
        if whole.get("choices").and_then(Value::as_array).is_some() {
            if let Some(map) = tool_names {
                restore_tool_names_in_completion(&mut whole, map);
            }
            return Ok(whole);
        }
    }
    let code = error_code_of(text);
    let status = code.as_deref().map(embedded_error_status).unwrap_or(502);
    let msg = error_message_of(text).unwrap_or_else(|| "华为云码道返回了空响应".into());
    Err((status, code, msg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepare_chat_body_rewrites_thinking_glm_tool_stream_and_long_tool_names() {
        let long_name = "mcp__plugin_android-emulator_android-emulator__android_discover_project";
        assert!(long_name.len() > 64);
        let req = json!({
            "model": "codearts/glm-5.3-flash",
            "messages": [{"role": "user", "content": "hi"}],
            "max_tokens": 99999,
            "stop": "END",
            "stream": false,
            "tools": [{"type": "function", "function": {"name": long_name, "parameters": {}}}]
        });
        let prepared = prepare_chat_body(&serde_json::to_vec(&req).unwrap(), "cn").unwrap();
        assert_eq!(prepared.model, "glm-5.3-flash");
        assert!(prepared.fold);
        assert!(prepared.injected_thinking);
        assert!(prepared.injected_tool_stream);
        assert_eq!(prepared.body["stream"], true);
        assert_eq!(prepared.body["max_tokens"], MAX_OUTPUT_TOKENS);
        assert!(prepared.body.get("stop").is_none());
        assert_eq!(prepared.body["tool_stream"], true);
        let short = prepared.body["tools"][0]["function"]["name"].as_str().unwrap();
        assert_eq!(short.len(), 64);
        let names = prepared.tool_names.as_ref().unwrap();
        assert_eq!(names.get(short).map(String::as_str), Some(long_name));

        let sse = format!(
            "data: {{\"id\":\"c1\",\"model\":\"glm-5.3-flash\",\"choices\":[{{\"index\":0,\"delta\":{{\"reasoning_content\":\"think\",\"tool_calls\":[{{\"index\":0,\"id\":\"t1\",\"type\":\"function\",\"function\":{{\"name\":\"{short}\",\"arguments\":\"{{\\\"a\\\":1}}\"}}}}]}}}}]}}\n\ndata: [DONE]\n\n"
        );
        let folded = fold_sse_to_completion(&sse, "glm-5.3-flash", Some(names)).unwrap();
        assert_eq!(folded["choices"][0]["message"]["reasoning_content"], "think");
        assert_eq!(folded["choices"][0]["message"]["tool_calls"][0]["function"]["name"], long_name);
    }

    #[test]
    fn classify_head_detects_embedded_session_limit_and_answer() {
        let err_head = "data: {\"error_code\":\"TM.00001041\",\"error_msg\":\"并发会话数已达上限\"}\n\n";
        assert_eq!(classify_head(err_head, false), HeadVerdict::Error("TM.00001041".into()));

        let ok_head = "data: {\"choices\":[{\"delta\":{\"content\":\"你好\"}}]}\n\n";
        assert_eq!(classify_head(ok_head, false), HeadVerdict::Answer);
    }
}
