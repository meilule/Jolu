//! OpenAI Responses ⇄ Chat Completions（3.3）：让 Codex（只说 Responses）用只提供 Chat 接口的第三方来源。
//!
//! 为什么：Codex CLI 只发 `/v1/responses`，而 DeepSeek、Kimi、GLM、OpenRouter 等绝大多数第三方只有
//! `/v1/chat/completions`。不翻译时这些来源对 Codex 一律 404，只能用 OpenAI 自己。
//!
//! 管什么：
//! - 请求：instructions、消息（文本与图片）、`function_call` / `function_call_output` 历史、Codex 的
//!   自由格式工具（`custom`，如 apply_patch：包成只有一个 `input` 字符串参数的函数，回来再拆回去）、
//!   tools、tool_choice、max_output_tokens、reasoning.effort、temperature / top_p；命名空间工具
//!   （`namespace`：Codex 的多智能体、目标与各 MCP 服务器）展平成 `命名空间__子工具` 的普通函数，
//!   回复里再拆回 `name` + `namespace`（见 [`flat_tool_name`]）；
//! - 回复：非流式完整对象，以及流式事件（`response.created` → 文本 / 参数增量 →
//!   `response.output_item.done` → `response.completed` 带用量）；推理内容（`reasoning_content`）作为
//!   reasoning 项的摘要给出。
//!
//! 不管什么：Responses 的内置工具（web_search、file_search、local_shell 等）Chat 没有对应物，这里丢弃并在
//! 日志里说明（`web_search` 在转发层已由 [`super::responses_search`] 换成网关代搜的普通函数，到这里已不是内置工具）；`previous_response_id` 这类服务端会话状态 Chat 没有，Codex 默认不用。
//!
//! Codex 远程压缩（N15，参照 magpie `internal/codexsummary`）：Codex 以为对面是 OpenAI 时（保留 ChatGPT
//! 登录的接线）压缩会话发的是 V2 协议——普通 Responses 请求里带一项 `{"type":"compaction_trigger"}`，
//! 要求回复里**恰好一项** `{"type":"compaction","encrypted_content":…}`，之后每轮把它原样放回 input。
//! 第三方模型不认这两种项，以前在这里被静默丢掉，压缩就失败。现在：触发项换成 Codex 自己的压缩提示词
//! （Apache-2.0，`prompts/templates/compact/prompt.md`），回复的文字包成 `jolu1:` + base64 的压缩项；
//! 后续轮次里 `jolu1:` 的压缩项还原成「摘要前缀 + 摘要」的用户消息（Codex 本地压缩留下的同款形状）。
//! OpenAI 自己封的压缩项第三方读不了，跳过。

use base64::Engine;
use serde_json::{json, Value};

/// 包装 Codex 自由格式工具时用的参数名。
const CUSTOM_INPUT: &str = "input";

/// Jolu 生成的压缩项内容前缀
pub(crate) const COMPACTION_MARK: &str = "jolu1:";
/// 混在「自由格式工具名」清单里的内部标记：这次请求是压缩，回复要包成压缩项（调用方都只把这份清单
/// 原样转给 `response_body`，借它传话不用改各个调用点；工具名不可能以控制字符开头）
const COMPACTION_REPLY: &str = "\u{1}jolu-compaction";

/// Codex 的压缩提示词（openai/codex `prompts/templates/compact/prompt.md`，Apache-2.0）
const COMPACT_PROMPT: &str = "You are performing a CONTEXT CHECKPOINT COMPACTION. Create a handoff summary for another LLM that will resume the task.\n\nInclude:\n- Current progress and key decisions made\n- Important context, constraints, or user preferences\n- What remains to be done (clear next steps)\n- Any critical data, examples, or references needed to continue\n\nBe concise, structured, and focused on helping the next LLM seamlessly continue the work.";
/// Codex 的摘要前缀（`prompts/templates/compact/summary_prefix.md`，Apache-2.0）
const SUMMARY_PREFIX: &str = "Another language model started to solve this problem and produced a summary of its thinking process. You also have access to the state of the tools that were used by that language model. Use this to build on the work that has already been done and avoid duplicating work. Here is the summary produced by the other language model, use the information in this summary to assist with your own analysis:";

/// Responses 请求转 Chat 时会被省略的内置工具（`web_search`、`file_search`、`mcp` 等，取类型名）。
///
/// 压缩请求本来就不带工具，不算省略。转换仍然省略它们，但路由流水要写明（P3 盘点 S7）。
pub(crate) fn builtin_tools_dropped_for_chat(body: &Value) -> Vec<String> {
    if compaction_requested(body) {
        return Vec::new();
    }
    body.get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|tool| match tool.get("type").and_then(Value::as_str) {
            Some("function" | "custom") => Vec::new(),
            // 命名空间展平成普通函数；只有里面 Chat 接不住的子工具才算省略
            Some("namespace") => tool
                .get("tools")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|sub| match sub.get("type").and_then(Value::as_str) {
                    Some("function" | "custom") => None,
                    other => Some(format!("{}/{}", tool.get("name").and_then(Value::as_str).unwrap_or("namespace"), other.unwrap_or("未标类型的工具"))),
                })
                .collect(),
            Some(other) => vec![other.to_string()],
            None => vec!["未标类型的工具".to_string()],
        })
        .collect()
}

/// 这个 Responses 请求是不是 Codex 的远程压缩（input 里有 `compaction_trigger`）
pub(crate) fn compaction_requested(body: &Value) -> bool {
    body.get("input").and_then(Value::as_array).is_some_and(|items| items.iter().any(|item| item.get("type").and_then(Value::as_str) == Some("compaction_trigger")))
}

/// 摘要 → 压缩项的 encrypted_content
pub(crate) fn compaction_content(summary: &str) -> String {
    format!("{COMPACTION_MARK}{}", base64::engine::general_purpose::STANDARD.encode(summary.as_bytes()))
}

/// 压缩项 → 用户消息；不是 Jolu 生成的（OpenAI 封的）或读不出来返回 None
fn compaction_message(encrypted: &str) -> Option<Value> {
    let encoded = encrypted.strip_prefix(COMPACTION_MARK)?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(encoded).ok()?;
    let summary = String::from_utf8(bytes).ok()?;
    Some(json!({"role": "user", "content": format!("{SUMMARY_PREFIX}\n{summary}")}))
}

fn compaction_reply(custom: &[String]) -> bool {
    custom.iter().any(|name| name == COMPACTION_REPLY)
}

/// 混在工具名清单里的命名空间映射项：`\u{2}展平名\u{1f}命名空间\u{1f}子工具名`（同 [`COMPACTION_REPLY`] 借清单传话）。
const NAMESPACED: char = '\u{2}';
const NAMESPACED_SEP: char = '\u{1f}';
/// Chat 函数名上限（OpenAI：`^[a-zA-Z0-9_-]{1,64}$`）。
const CHAT_NAME_MAX: usize = 64;

/// Responses 命名空间工具（`{"type":"namespace","name":"multi_agent_v1","tools":[…]}`）里的子工具在 Chat 里的扁平名。
///
/// 为什么：Codex 把多智能体（`multi_agent_v1`）、目标（goals）和每个 MCP 服务器（`mcp__<服务器>__`）都按命名空间发，
/// 模型调用时回 `function_call{name, namespace}`。Chat 没有命名空间，以前整组丢掉，Codex 经第三方来源就没了这些工具。
/// MCP 命名空间以 `_` 结尾，直接拼接正好是 Codex 旧版的扁平名 `mcp__linear__list_issues`；其余用 `__` 连接。
/// 超长时截断并补稳定摘要（每次请求都由同一函数重算，定义与历史调用对得上）。
pub(crate) fn flat_tool_name(namespace: &str, name: &str) -> String {
    let joined = if namespace.ends_with('_') { format!("{namespace}{name}") } else { format!("{namespace}__{name}") };
    if joined.len() <= CHAT_NAME_MAX {
        return joined;
    }
    // FNV-1a：跨进程稳定，不依赖 std 哈希的随机种子
    let hash = joined.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3));
    // 按字节截（上限是字节数）；落在多字节字符中间时退到字符边界
    let mut cut = CHAT_NAME_MAX - 9;
    while !joined.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}_{:08x}", &joined[..cut], hash as u32)
}

/// Chat 函数个数上限（OpenAI：「A max of 128 functions are supported」）。
const CHAT_TOOLS_MAX: usize = 128;

/// 请求顶层的普通工具名：命名空间子工具展平后与它们重名时，保留顶层的、跳过展平的
/// （否则 Chat 请求里出现两个同名函数，回复也分不清该拆回哪一个）。
fn top_level_names(body: &Value) -> std::collections::HashSet<String> {
    body.get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|tool| matches!(tool.get("type").and_then(Value::as_str), Some("function" | "custom")))
        .filter_map(|tool| tool.get("name").and_then(Value::as_str).map(str::to_string))
        .collect()
}

/// 扁平名 → (命名空间, 子工具名)
fn namespaced<'a>(custom: &'a [String], flat: &str) -> Option<(&'a str, &'a str)> {
    custom.iter().find_map(|entry| {
        let mut parts = entry.strip_prefix(NAMESPACED)?.split(NAMESPACED_SEP);
        (parts.next()? == flat).then_some(())?;
        Some((parts.next()?, parts.next()?))
    })
}

/// 请求里的命名空间及其子工具（只取 function / custom 两种；其他类型 Chat 接不住）。
fn namespace_members(body: &Value) -> Vec<(&str, &str, &Value)> {
    let taken = top_level_names(body);
    let mut out = Vec::new();
    for tool in body.get("tools").and_then(Value::as_array).into_iter().flatten() {
        if tool.get("type").and_then(Value::as_str) != Some("namespace") {
            continue;
        }
        let Some(namespace) = tool.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()) else { continue };
        for sub in tool.get("tools").and_then(Value::as_array).into_iter().flatten() {
            if !matches!(sub.get("type").and_then(Value::as_str), Some("function" | "custom")) {
                continue;
            }
            if let Some(name) = sub.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()) {
                if !taken.contains(&flat_tool_name(namespace, name)) {
                    out.push((namespace, name, sub));
                }
            }
        }
    }
    out
}

/// 一个 function / custom 工具定义 → Chat 函数（custom 包成只有一个 `input` 字符串参数的函数）。
fn chat_function(tool: &Value, name: &str, description: String) -> Option<Value> {
    let parameters = match tool.get("type").and_then(Value::as_str) {
        Some("function") => tool.get("parameters").cloned().unwrap_or(json!({"type": "object", "properties": {}})),
        Some("custom") => json!({"type": "object", "properties": {CUSTOM_INPUT: {"type": "string", "description": "工具的完整输入原文"}}, "required": [CUSTOM_INPUT]}),
        _ => return None,
    };
    Some(json!({"type": "function", "function": {"name": name, "description": description, "parameters": parameters}}))
}

/// 历史里的调用项在 Chat 里用的函数名：带命名空间的换成扁平名。
fn call_name(item: &Value) -> Value {
    let name = item.get("name").and_then(Value::as_str).unwrap_or_default();
    match item.get("namespace").and_then(Value::as_str).filter(|n| !n.is_empty()) {
        Some(namespace) => json!(flat_tool_name(namespace, name)),
        None => json!(name),
    }
}

fn compaction_item(summary: &str) -> Value {
    json!({"type": "compaction", "id": "cmp_0", "encrypted_content": compaction_content(summary)})
}

/// 请求里的自由格式工具名（回复时要把同名的函数调用拆回 `custom_tool_call`）；压缩请求另带内部标记。
pub(crate) fn custom_tool_names(body: &Value) -> Vec<String> {
    let mut names: Vec<String> = body
        .get("tools")
        .and_then(Value::as_array)
        .map(|tools| {
            tools
                .iter()
                .filter(|tool| tool.get("type").and_then(Value::as_str) == Some("custom"))
                .filter_map(|tool| tool.get("name").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    for (namespace, name, sub) in namespace_members(body) {
        let flat = flat_tool_name(namespace, name);
        if sub.get("type").and_then(Value::as_str) == Some("custom") {
            names.push(flat.clone());
        }
        names.push(format!("{NAMESPACED}{flat}{NAMESPACED_SEP}{namespace}{NAMESPACED_SEP}{name}"));
    }
    if compaction_requested(body) {
        names.push(COMPACTION_REPLY.to_string());
    }
    names
}

fn content_parts(content: &Value) -> Value {
    match content {
        Value::String(text) => Value::String(text.clone()),
        Value::Array(items) => {
            let parts: Vec<Value> = items
                .iter()
                .filter_map(|part| match part.get("type").and_then(Value::as_str) {
                    Some("input_text" | "output_text" | "text") => Some(json!({"type": "text", "text": part.get("text").cloned().unwrap_or(json!(""))})),
                    Some("input_image") => {
                        let url = part.get("image_url").and_then(Value::as_str).map(str::to_string)
                            .or_else(|| part.pointer("/image_url/url").and_then(Value::as_str).map(str::to_string))?;
                        Some(json!({"type": "image_url", "image_url": {"url": url}}))
                    }
                    _ => None,
                })
                .collect();
            // 只有文字时合成一个字符串：部分第三方不认数组形式的 assistant 内容
            if parts.iter().all(|p| p["type"] == "text") {
                Value::String(parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join(""))
            } else {
                Value::Array(parts)
            }
        }
        _ => Value::String(String::new()),
    }
}

/// Responses 工具 → Chat 函数：普通 / 自由格式工具照转，命名空间展平；超过 Chat 的个数上限时，
/// 先舍弃展平出来的命名空间子工具（顶层工具是 agent 的核心能力，优先保留），并记日志。
fn chat_tools(body: &Value, tools: &[Value]) -> Vec<Value> {
    let description = |tool: &Value| tool.get("description").and_then(Value::as_str).unwrap_or_default().to_string();
    let taken = top_level_names(body);
    // (Chat 函数, 是否来自命名空间展平)
    let mut converted: Vec<(Value, bool)> = Vec::new();
    for tool in tools {
        match tool.get("type").and_then(Value::as_str) {
            Some("function" | "custom") => {
                let name = tool.get("name").and_then(Value::as_str).unwrap_or_default();
                converted.extend(chat_function(tool, name, description(tool)).map(|f| (f, false)));
            }
            // 命名空间展平：子工具逐个变成 Chat 函数；命名空间自己的说明只附在第一个子工具上，不重复计费
            Some("namespace") => {
                let namespace = tool.get("name").and_then(Value::as_str).unwrap_or_default();
                let group = description(tool);
                let mut first = true;
                for sub in tool.get("tools").and_then(Value::as_array).into_iter().flatten() {
                    let Some(name) = sub.get("name").and_then(Value::as_str).filter(|n| !n.is_empty() && !namespace.is_empty()) else { continue };
                    let flat = flat_tool_name(namespace, name);
                    if taken.contains(&flat) {
                        eprintln!("[协议转换] 命名空间 {namespace} 的 {name} 展平后与已有工具 {flat} 重名，保留已有的");
                        continue;
                    }
                    let mut text = description(sub);
                    if first && !group.trim().is_empty() {
                        text = format!("{text}\n\n[{namespace}] {group}");
                    }
                    match chat_function(sub, &flat, text) {
                        Some(function) => {
                            converted.push((function, true));
                            first = false;
                        }
                        None => eprintln!("[协议转换] 命名空间 {namespace} 里的工具 {name} 类型不受 Chat 支持，已省略"),
                    }
                }
            }
            other => eprintln!("[协议转换] Responses 内置工具 {other:?} 在 Chat 接口没有对应物，已省略"),
        }
    }
    let mut over = converted.len().saturating_sub(CHAT_TOOLS_MAX);
    if over > 0 {
        let mut dropped = Vec::new();
        for at in (0..converted.len()).rev() {
            if over == 0 {
                break;
            }
            if converted[at].1 {
                let (function, _) = converted.remove(at);
                dropped.push(function["function"]["name"].as_str().unwrap_or_default().to_string());
                over -= 1;
            }
        }
        eprintln!("[协议转换] 工具超过 Chat 上限 {CHAT_TOOLS_MAX} 个，省略命名空间工具：{}", dropped.join("、"));
    }
    converted.into_iter().map(|(function, _)| function).collect()
}

/// 推理项摘要里的文字（`summary[].text` 依次拼接）；没有文字（如只有 `encrypted_content`）为 None。
fn reasoning_summary(item: &Value) -> Option<String> {
    let text: String = item
        .get("summary")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|part| part.get("text").and_then(Value::as_str))
        .collect();
    (!text.is_empty()).then_some(text)
}

/// 把推理文字并到已有的 assistant 消息上（已有就接在后面）。
fn attach_reasoning(message: &mut Value, text: String) {
    match message.get("reasoning_content").and_then(Value::as_str) {
        Some(existing) => message["reasoning_content"] = json!(format!("{existing}{text}")),
        None => message["reasoning_content"] = json!(text),
    }
}

/// Responses 请求 → Chat 请求。
pub(crate) fn request(body: &Value) -> Result<Value, String> {
    let mut messages: Vec<Value> = Vec::new();
    if let Some(instructions) = body.get("instructions").and_then(Value::as_str).filter(|t| !t.is_empty()) {
        messages.push(json!({"role": "system", "content": instructions}));
    }
    match body.get("input") {
        Some(Value::String(text)) => messages.push(json!({"role": "user", "content": text})),
        Some(Value::Array(items)) => {
            // 推理项的摘要文字：挂到紧随其后的 assistant 消息上（DeepSeek 等思考模式带 tools 时要求回传，深测 E3）
            let mut reasoning: Option<String> = None;
            for item in items {
                let kind = item.get("type").and_then(Value::as_str).unwrap_or("message");
                match kind {
                    "message" => {
                        let role = match item.get("role").and_then(Value::as_str).unwrap_or("user") {
                            "developer" => "system",
                            other => other,
                        };
                        let mut message = json!({"role": role, "content": content_parts(item.get("content").unwrap_or(&Value::Null))});
                        // 推理后面不是 assistant 回答（不该出现）：丢掉，免得挂到后面无关的回答上
                        let pending = reasoning.take();
                        if role == "assistant" {
                            if let Some(text) = pending {
                                message["reasoning_content"] = json!(text);
                            }
                        }
                        messages.push(message);
                    }
                    "function_call" | "custom_tool_call" => {
                        let arguments = if kind == "custom_tool_call" {
                            json!({CUSTOM_INPUT: item.get("input").cloned().unwrap_or(json!(""))}).to_string()
                        } else {
                            item.get("arguments").and_then(Value::as_str).unwrap_or("{}").to_string()
                        };
                        let call = json!({
                            "id": item.get("call_id").cloned().unwrap_or(json!("")),
                            "type": "function",
                            "function": {"name": call_name(item), "arguments": arguments},
                        });
                        // 连续的调用并进同一条 assistant 消息（Chat 的形状）
                        match messages.last_mut() {
                            Some(last) if last["role"] == "assistant" && last.get("tool_calls").is_some() => {
                                last["tool_calls"].as_array_mut().map(|calls| calls.push(call));
                                if let Some(text) = reasoning.take() {
                                    attach_reasoning(last, text);
                                }
                            }
                            _ => {
                                let mut message = json!({"role": "assistant", "content": Value::Null, "tool_calls": [call]});
                                if let Some(text) = reasoning.take() {
                                    message["reasoning_content"] = json!(text);
                                }
                                messages.push(message);
                            }
                        }
                    }
                    "function_call_output" | "custom_tool_call_output" => {
                        let output = match item.get("output") {
                            Some(Value::String(text)) => text.clone(),
                            Some(other) => other.to_string(),
                            None => String::new(),
                        };
                        reasoning = None;
                        messages.push(json!({"role": "tool", "tool_call_id": item.get("call_id").cloned().unwrap_or(json!("")), "content": output}));
                    }
                    // 有摘要文字才回传；只有加密内容（OpenAI 封装）的第三方读不了，照旧跳过
                    "reasoning" => {
                        if let Some(text) = reasoning_summary(item) {
                            match reasoning.as_mut() {
                                Some(pending) => pending.push_str(&text),
                                None => reasoning = Some(text),
                            }
                        }
                    }
                    // Codex 远程压缩：触发项换成压缩提示词；Jolu 生成的压缩项还原成摘要消息
                    "compaction_trigger" => {
                        reasoning = None;
                        messages.push(json!({"role": "user", "content": COMPACT_PROMPT}));
                    }
                    "compaction" => match item.get("encrypted_content").and_then(Value::as_str).and_then(compaction_message) {
                        Some(message) => messages.push(message),
                        None => eprintln!("[协议转换] 跳过一项第三方读不了的压缩记录（OpenAI 封装的）"),
                    },
                    // 其他服务端状态 Chat 接不住，跳过
                    _ => {}
                }
            }
        }
        _ => return Err("Responses 请求缺少 input".into()),
    }
    let mut chat = json!({"model": body.get("model").cloned().unwrap_or(json!("")), "messages": messages});
    let streaming = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
    if streaming {
        chat["stream"] = json!(true);
        chat["stream_options"] = json!({"include_usage": true});
    }
    // 压缩请求只要一段摘要文字：不给工具，免得模型去调工具
    let compacting = compaction_requested(body);
    if let Some(tools) = body.get("tools").and_then(Value::as_array).filter(|_| !compacting) {
        let converted = chat_tools(body, tools);
        if !converted.is_empty() {
            chat["tools"] = Value::Array(converted);
        }
    }
    match body.get("tool_choice").filter(|_| !compacting) {
        Some(Value::String(choice)) => chat["tool_choice"] = json!(choice),
        Some(choice) if choice.get("name").is_some() => chat["tool_choice"] = json!({"type": "function", "function": {"name": call_name(choice)}}),
        _ => {}
    }
    for (from, to) in [("max_output_tokens", "max_tokens"), ("temperature", "temperature"), ("top_p", "top_p"), ("parallel_tool_calls", "parallel_tool_calls")] {
        if let Some(value) = body.get(from).filter(|v| !v.is_null()) {
            chat[to] = value.clone();
        }
    }
    if let Some(effort) = body.pointer("/reasoning/effort").and_then(Value::as_str).filter(|e| !e.is_empty() && *e != "none") {
        chat["reasoning_effort"] = json!(effort);
    }
    Ok(chat)
}

fn now_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

fn usage_of(chat_usage: &Value) -> Value {
    let input = chat_usage.get("prompt_tokens").and_then(Value::as_i64).unwrap_or(0);
    let output = chat_usage.get("completion_tokens").and_then(Value::as_i64).unwrap_or(0);
    let mut usage = json!({"input_tokens": input, "output_tokens": output, "total_tokens": chat_usage.get("total_tokens").and_then(Value::as_i64).unwrap_or(input + output)});
    if let Some(cached) = chat_usage.pointer("/prompt_tokens_details/cached_tokens") {
        usage["input_tokens_details"] = json!({"cached_tokens": cached});
    }
    if let Some(reasoning) = chat_usage.pointer("/completion_tokens_details/reasoning_tokens") {
        usage["output_tokens_details"] = json!({"reasoning_tokens": reasoning});
    }
    usage
}

fn call_item(id: &str, call_id: &str, name: &str, arguments: &str, custom: &[String]) -> Value {
    let mut item = plain_call_item(id, call_id, name, arguments, custom);
    // 展平过的命名空间工具：拆回 `name` + `namespace`，Codex 按这两个字段分派
    if let Some((namespace, original)) = namespaced(custom, name) {
        item["name"] = json!(original);
        item["namespace"] = json!(namespace);
    }
    item
}

fn plain_call_item(id: &str, call_id: &str, name: &str, arguments: &str, custom: &[String]) -> Value {
    if custom.iter().any(|c| c == name) {
        let input = serde_json::from_str::<Value>(arguments)
            .ok()
            .and_then(|v| v.get(CUSTOM_INPUT).and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| arguments.to_string());
        json!({"type": "custom_tool_call", "id": id, "call_id": call_id, "name": name, "input": input, "status": "completed"})
    } else {
        json!({"type": "function_call", "id": id, "call_id": call_id, "name": name, "arguments": arguments, "status": "completed"})
    }
}

/// 非流式 Chat 回复 → Responses 完整对象。
pub(crate) fn response(chat: &Value, custom: &[String]) -> Value {
    let message = chat.pointer("/choices/0/message").cloned().unwrap_or(json!({}));
    let mut output: Vec<Value> = Vec::new();
    if compaction_reply(custom) {
        output.push(compaction_item(message.get("content").and_then(Value::as_str).unwrap_or_default()));
    } else if let Some(reasoning) = message.get("reasoning_content").and_then(Value::as_str).filter(|t| !t.is_empty()) {
        output.push(json!({"type": "reasoning", "id": "rs_0", "summary": [{"type": "summary_text", "text": reasoning}]}));
    }
    if let Some(text) = message.get("content").and_then(Value::as_str).filter(|t| !t.is_empty() && !compaction_reply(custom)) {
        output.push(json!({"type": "message", "id": "msg_0", "role": "assistant", "status": "completed",
            "content": [{"type": "output_text", "text": text, "annotations": []}]}));
    }
    for (index, call) in message.get("tool_calls").and_then(Value::as_array).into_iter().flatten().filter(|_| !compaction_reply(custom)).enumerate() {
        let call_id = call.get("id").and_then(Value::as_str).unwrap_or_default();
        output.push(call_item(&format!("fc_{index}"), call_id, call.pointer("/function/name").and_then(Value::as_str).unwrap_or_default(),
            call.pointer("/function/arguments").and_then(Value::as_str).unwrap_or("{}"), custom));
    }
    json!({
        "id": chat.get("id").and_then(Value::as_str).map(|id| format!("resp_{id}")).unwrap_or_else(|| "resp_jolu".into()),
        "object": "response",
        "created_at": chat.get("created").cloned().unwrap_or(json!(now_secs())),
        "status": "completed",
        "model": chat.get("model").cloned().unwrap_or(json!("")),
        "output": output,
        "usage": usage_of(chat.get("usage").unwrap_or(&Value::Null)),
    })
}

/// 流式翻译：逐个喂 Chat 的 SSE 数据块，吐出 Responses 的 SSE 事件文本。
#[derive(Debug, Default)]
pub(crate) struct StreamTranslator {
    custom: Vec<String>,
    started: bool,
    id: String,
    model: String,
    reasoning: String,
    reasoning_index: Option<usize>,
    text: String,
    text_index: Option<usize>,
    /// Chat 的工具调用序号 → (输出序号, call_id, name, arguments)
    calls: Vec<(usize, usize, String, String, String)>,
    next_index: usize,
    usage: Option<Value>,
    sequence: u64,
    /// 已发过 `response.failed`：之后的数据块与收尾都不再输出
    failed: bool,
}

impl StreamTranslator {
    pub fn new(custom: Vec<String>) -> Self {
        Self { custom, ..Default::default() }
    }

    fn event(&mut self, out: &mut String, name: &str, mut data: Value) {
        data["type"] = json!(name);
        data["sequence_number"] = json!(self.sequence);
        self.sequence += 1;
        out.push_str(&format!("event: {name}\ndata: {data}\n\n"));
    }

    fn base(&self, status: &str, output: Vec<Value>) -> Value {
        let mut value = json!({"id": self.id, "object": "response", "created_at": now_secs(), "status": status, "model": self.model, "output": output});
        if let Some(usage) = &self.usage {
            value["usage"] = usage.clone();
        }
        value
    }

    /// 喂一个 Chat 流式数据块（`data:` 后面的 JSON）。
    pub fn push(&mut self, chunk: &Value) -> String {
        let mut out = String::new();
        if self.failed {
            return out;
        }
        if !self.started {
            self.started = true;
            self.id = chunk.get("id").and_then(Value::as_str).map(|id| format!("resp_{id}")).unwrap_or_else(|| "resp_jolu".into());
            self.model = chunk.get("model").and_then(Value::as_str).unwrap_or_default().to_string();
            let created = self.base("in_progress", Vec::new());
            self.event(&mut out, "response.created", json!({"response": created.clone()}));
            self.event(&mut out, "response.in_progress", json!({"response": created}));
        }
        // 上游在流中途报错（Qoder / Trae / Gemini 订阅等会发 `{"error": …}` 数据块）：
        // 以前这一块没有 choices 被直接跳过，收尾仍发 `response.completed`，Codex 把半截回答
        // 当成功（P3 盘点 D5）。现在发 `response.failed` 并结束，`finish` 不再补 completed。
        if let Some(error) = chunk.get("error").filter(|e| !e.is_null()) {
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .or_else(|| error.as_str())
                .unwrap_or("上游在流式输出中途报错")
                .to_string();
            let code = error.get("code").or_else(|| error.get("type")).and_then(Value::as_str).unwrap_or("upstream_error").to_string();
            let mut failed = self.base("failed", Vec::new());
            failed["error"] = json!({"code": code, "message": message});
            self.event(&mut out, "response.failed", json!({"response": failed}));
            self.started = false;
            self.failed = true;
            return out;
        }
        if self.failed {
            return out;
        }
        if let Some(usage) = chunk.get("usage").filter(|u| u.is_object()) {
            self.usage = Some(usage_of(usage));
        }
        let Some(delta) = chunk.pointer("/choices/0/delta") else { return out };
        // 压缩：只收文字，结束时一次给出压缩项（Codex 只认 output_item.done 里的那一项）
        if compaction_reply(&self.custom) {
            if let Some(text) = delta.get("content").and_then(Value::as_str) {
                self.text.push_str(text);
            }
            return out;
        }
        if let Some(reasoning) = delta.get("reasoning_content").and_then(Value::as_str).filter(|t| !t.is_empty()) {
            if self.reasoning_index.is_none() {
                let index = self.next_index;
                self.next_index += 1;
                self.reasoning_index = Some(index);
                self.event(&mut out, "response.output_item.added", json!({"output_index": index, "item": {"type": "reasoning", "id": "rs_0", "summary": []}}));
            }
            self.reasoning.push_str(reasoning);
            let index = self.reasoning_index.unwrap_or(0);
            self.event(&mut out, "response.reasoning_summary_text.delta", json!({"item_id": "rs_0", "output_index": index, "summary_index": 0, "delta": reasoning}));
        }
        if let Some(text) = delta.get("content").and_then(Value::as_str).filter(|t| !t.is_empty()) {
            if self.text_index.is_none() {
                let index = self.next_index;
                self.next_index += 1;
                self.text_index = Some(index);
                self.event(&mut out, "response.output_item.added", json!({"output_index": index, "item": {"type": "message", "id": "msg_0", "role": "assistant", "status": "in_progress", "content": []}}));
                self.event(&mut out, "response.content_part.added", json!({"item_id": "msg_0", "output_index": index, "content_index": 0, "part": {"type": "output_text", "text": "", "annotations": []}}));
            }
            self.text.push_str(text);
            let index = self.text_index.unwrap_or(0);
            self.event(&mut out, "response.output_text.delta", json!({"item_id": "msg_0", "output_index": index, "content_index": 0, "delta": text}));
        }
        for call in delta.get("tool_calls").and_then(Value::as_array).into_iter().flatten() {
            let chat_index = call.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
            let position = match self.calls.iter().position(|c| c.0 == chat_index) {
                Some(position) => position,
                None => {
                    let index = self.next_index;
                    self.next_index += 1;
                    let call_id = call.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
                    let name = call.pointer("/function/name").and_then(Value::as_str).unwrap_or_default().to_string();
                    self.calls.push((chat_index, index, call_id.clone(), name.clone(), String::new()));
                    let item = call_item(&format!("fc_{chat_index}"), &call_id, &name, "", &self.custom);
                    self.event(&mut out, "response.output_item.added", json!({"output_index": index, "item": item}));
                    self.calls.len() - 1
                }
            };
            if let Some(arguments) = call.pointer("/function/arguments").and_then(Value::as_str).filter(|a| !a.is_empty()) {
                self.calls[position].4.push_str(arguments);
                let (chat_index, index) = (self.calls[position].0, self.calls[position].1);
                // 自由格式工具的参数是包装后的 JSON，增量没法逐字拆回原文：等结束时一次给出
                if !self.custom.iter().any(|c| *c == self.calls[position].3) {
                    self.event(&mut out, "response.function_call_arguments.delta", json!({"item_id": format!("fc_{chat_index}"), "output_index": index, "delta": arguments}));
                }
            }
        }
        out
    }

    /// 流结束：补齐各项的 done 事件与 `response.completed`。
    pub fn finish(&mut self) -> String {
        let mut out = String::new();
        if !self.started {
            return out;
        }
        let mut items: Vec<(usize, Value)> = Vec::new();
        if compaction_reply(&self.custom) {
            let item = compaction_item(&self.text);
            self.event(&mut out, "response.output_item.added", json!({"output_index": 0, "item": item.clone()}));
            self.event(&mut out, "response.output_item.done", json!({"output_index": 0, "item": item.clone()}));
            let completed = self.base("completed", vec![item]);
            self.event(&mut out, "response.completed", json!({"response": completed}));
            self.started = false;
            return out;
        }
        if let Some(index) = self.reasoning_index {
            let item = json!({"type": "reasoning", "id": "rs_0", "summary": [{"type": "summary_text", "text": self.reasoning}]});
            self.event(&mut out, "response.output_item.done", json!({"output_index": index, "item": item.clone()}));
            items.push((index, item));
        }
        if let Some(index) = self.text_index {
            let text = self.text.clone();
            self.event(&mut out, "response.output_text.done", json!({"item_id": "msg_0", "output_index": index, "content_index": 0, "text": text}));
            let part = json!({"type": "output_text", "text": text, "annotations": []});
            self.event(&mut out, "response.content_part.done", json!({"item_id": "msg_0", "output_index": index, "content_index": 0, "part": part.clone()}));
            let item = json!({"type": "message", "id": "msg_0", "role": "assistant", "status": "completed", "content": [part]});
            self.event(&mut out, "response.output_item.done", json!({"output_index": index, "item": item.clone()}));
            items.push((index, item));
        }
        for (chat_index, index, call_id, name, arguments) in self.calls.clone() {
            let arguments = if arguments.is_empty() { "{}".to_string() } else { arguments };
            if !self.custom.iter().any(|c| *c == name) {
                self.event(&mut out, "response.function_call_arguments.done", json!({"item_id": format!("fc_{chat_index}"), "output_index": index, "arguments": arguments}));
            }
            let item = call_item(&format!("fc_{chat_index}"), &call_id, &name, &arguments, &self.custom);
            self.event(&mut out, "response.output_item.done", json!({"output_index": index, "item": item.clone()}));
            items.push((index, item));
        }
        items.sort_by_key(|(index, _)| *index);
        let completed = self.base("completed", items.into_iter().map(|(_, item)| item).collect());
        self.event(&mut out, "response.completed", json!({"response": completed}));
        self.started = false;
        out
    }
}

/// 把上游的 Chat 回复（流式或非流式）转成 Responses 回复。
pub(crate) async fn response_body(upstream: axum::response::Response, custom: Vec<String>) -> axum::response::Response {
    use axum::http::StatusCode;
    let status = upstream.status();
    if !status.is_success() {
        return upstream;
    }
    let streaming = upstream.headers().get("content-type").and_then(|v| v.to_str().ok()).is_some_and(|ct| ct.contains("event-stream"));
    if !streaming {
        let Ok(bytes) = axum::body::to_bytes(upstream.into_body(), 32 * 1024 * 1024).await else {
            return crate::gateway::wire::error_response(StatusCode::BAD_GATEWAY, "上游回复读取失败");
        };
        let Ok(chat) = serde_json::from_slice::<Value>(&bytes) else {
            return crate::gateway::wire::error_response(StatusCode::BAD_GATEWAY, "上游回复不是 JSON，无法转成 Responses");
        };
        return axum::response::Response::builder()
            .status(StatusCode::OK)
            .header("content-type", "application/json")
            .body(axum::body::Body::from(response(&chat, &custom).to_string()))
            .unwrap_or_else(|_| crate::gateway::wire::error_response(StatusCode::BAD_GATEWAY, "构造回复失败"));
    }
    let stream = SseTranslate { inner: upstream.into_body().into_data_stream(), line: Vec::new(), translator: StreamTranslator::new(custom), done: false };
    axum::response::Response::builder()
        .status(StatusCode::OK)
        .header("content-type", "text/event-stream")
        .header("cache-control", "no-cache")
        .body(axum::body::Body::from_stream(stream))
        .unwrap_or_else(|_| crate::gateway::wire::error_response(StatusCode::BAD_GATEWAY, "构造回复失败"))
}

struct SseTranslate {
    inner: axum::body::BodyDataStream,
    line: Vec<u8>,
    translator: StreamTranslator,
    done: bool,
}

impl SseTranslate {
    fn feed(&mut self, chunk: &[u8]) -> String {
        enum Action { Ignore, Done, Value(Value) }
        let mut out = String::new();
        for byte in chunk {
            if *byte != b'\n' {
                self.line.push(*byte);
                continue;
            }
            let action = {
                let text = String::from_utf8_lossy(&self.line);
                match text.trim().strip_prefix("data:").map(str::trim) {
                    None => Action::Ignore,
                    Some("[DONE]") => Action::Done,
                    Some(data) => match serde_json::from_str::<Value>(data) {
                        Ok(value) => Action::Value(value),
                        Err(_) => Action::Ignore,
                    },
                }
            };
            self.line.clear();
            match action {
                Action::Ignore => {}
                Action::Done => out.push_str(&self.translator.finish()),
                Action::Value(value) => out.push_str(&self.translator.push(&value)),
            }
        }
        out
    }
}

impl futures_util::Stream for SseTranslate {
    type Item = Result<axum::body::Bytes, axum::Error>;
    fn poll_next(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Option<Self::Item>> {
        use std::task::Poll;
        loop {
            if self.done {
                return Poll::Ready(None);
            }
            match std::pin::Pin::new(&mut self.inner).poll_next(cx) {
                Poll::Ready(Some(Ok(chunk))) => {
                    let out = self.feed(&chunk);
                    if !out.is_empty() {
                        return Poll::Ready(Some(Ok(axum::body::Bytes::from(out))));
                    }
                }
                Poll::Ready(Some(Err(error))) => return Poll::Ready(Some(Err(error))),
                Poll::Ready(None) => {
                    self.done = true;
                    // 上游没发 [DONE] 也要收尾
                    let out = self.translator.finish();
                    return if out.is_empty() { Poll::Ready(None) } else { Poll::Ready(Some(Ok(axum::body::Bytes::from(out)))) };
                }
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

/// 这个 OpenAI 协议来源自己能不能接 Responses：OpenAI 官方与 Azure OpenAI 能，其余按只有 Chat 处理。
pub(crate) fn serves_responses(base_url: Option<&str>) -> bool {
    base_url
        .and_then(|base| url::Url::parse(base).ok())
        .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
        .is_some_and(|host| host == "api.openai.com" || host.ends_with(".openai.azure.com"))
}

/// 调用方路径换成 Chat 的路径：`…/responses` → `…/chat/completions`，`…/messages` 同理；查询串保留。
pub(crate) fn chat_path(path_and_query: &str) -> String {
    let (path, query) = path_and_query.split_once('?').map(|(p, q)| (p, Some(q))).unwrap_or((path_and_query, None));
    let base = path.trim_end_matches('/').rsplit_once('/').map(|(head, _)| head).unwrap_or("");
    let path = format!("{base}/chat/completions");
    match query {
        Some(query) if !query.is_empty() && !query.starts_with("beta=") => format!("{path}?{query}"),
        _ => path,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_codex_request_with_history_and_tools_becomes_chat() {
        let body = json!({
            "model": "deepseek/deepseek-chat", "stream": true, "instructions": "你是编程助手",
            "reasoning": {"effort": "high"}, "max_output_tokens": 4096,
            "tools": [
                {"type": "function", "name": "shell", "description": "运行命令", "parameters": {"type": "object", "properties": {"cmd": {"type": "string"}}}},
                {"type": "custom", "name": "apply_patch", "description": "改文件"},
                {"type": "web_search"}
            ],
            "input": [
                {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "看一下目录"}, {"type": "input_image", "image_url": "data:image/png;base64,AAAA"}]},
                {"type": "reasoning", "encrypted_content": "x"},
                {"type": "function_call", "call_id": "c1", "name": "shell", "arguments": "{\"cmd\":\"ls\"}"},
                {"type": "custom_tool_call", "call_id": "c2", "name": "apply_patch", "input": "*** Begin Patch"},
                {"type": "function_call_output", "call_id": "c1", "output": "a.rs"},
                {"type": "custom_tool_call_output", "call_id": "c2", "output": "ok"},
                {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "好了"}]}
            ]
        });
        let chat = request(&body).unwrap();
        let messages = chat["messages"].as_array().unwrap();
        assert_eq!(messages[0], json!({"role": "system", "content": "你是编程助手"}));
        assert_eq!(messages[1]["content"][1]["image_url"]["url"], "data:image/png;base64,AAAA", "图片保留");
        assert_eq!(messages[2]["tool_calls"].as_array().unwrap().len(), 2, "连续调用并进一条 assistant 消息");
        assert_eq!(messages[2]["tool_calls"][1]["function"]["arguments"], r#"{"input":"*** Begin Patch"}"#, "自由格式工具包成 input 参数");
        assert_eq!(messages[3], json!({"role": "tool", "tool_call_id": "c1", "content": "a.rs"}));
        assert_eq!(messages[5], json!({"role": "assistant", "content": "好了"}), "纯文字内容合成字符串");
        assert_eq!(chat["tools"].as_array().unwrap().len(), 2, "内置 web_search 省略");
        assert_eq!(chat["tools"][1]["function"]["parameters"]["required"][0], "input");
        assert_eq!((chat["reasoning_effort"].as_str(), chat["max_tokens"].as_i64()), (Some("high"), Some(4096)));
        assert_eq!(chat["stream_options"]["include_usage"], true);
        assert_eq!(custom_tool_names(&body), vec!["apply_patch".to_string()]);
    }

    #[test]
    fn a_chat_reply_becomes_a_responses_object_with_custom_calls_unwrapped() {
        let chat = json!({"id": "x1", "model": "m", "created": 1, "choices": [{"message": {
            "content": "改好了", "reasoning_content": "想了想",
            "tool_calls": [
                {"id": "c1", "function": {"name": "shell", "arguments": "{\"cmd\":\"ls\"}"}},
                {"id": "c2", "function": {"name": "apply_patch", "arguments": "{\"input\":\"*** Begin Patch\"}"}}
            ]
        }}], "usage": {"prompt_tokens": 10, "completion_tokens": 5, "prompt_tokens_details": {"cached_tokens": 4}}});
        let out = response(&chat, &["apply_patch".to_string()]);
        let types: Vec<&str> = out["output"].as_array().unwrap().iter().map(|i| i["type"].as_str().unwrap()).collect();
        assert_eq!(types, ["reasoning", "message", "function_call", "custom_tool_call"]);
        assert_eq!(out["output"][3]["input"], "*** Begin Patch");
        assert_eq!(out["usage"], json!({"input_tokens": 10, "output_tokens": 5, "total_tokens": 15, "input_tokens_details": {"cached_tokens": 4}}));
    }

    /// P3 盘点 D5：上游流中途的错误块要让 Codex 看到失败，而不是一个「完成」的半截回答。
    #[test]
    fn an_upstream_error_chunk_fails_the_stream_instead_of_completing() {
        let mut t = StreamTranslator::new(vec![]);
        let mut all = String::new();
        all += &t.push(&json!({"id": "s", "model": "m", "choices": [{"delta": {"content": "半截"}}]}));
        all += &t.push(&json!({"error": {"message": "quota exceeded", "code": "rate_limit"}}));
        all += &t.push(&json!({"choices": [{"delta": {"content": "不该再出现"}}]}));
        all += &t.finish();
        let names: Vec<&str> = all.lines().filter_map(|l| l.strip_prefix("event: ")).collect();
        assert_eq!(names.last(), Some(&"response.failed"));
        assert!(!names.contains(&"response.completed"), "出错后不能再补 completed：{names:?}");
        assert!(!all.contains("不该再出现"));
        let failed: Value = serde_json::from_str(all.lines().filter_map(|l| l.strip_prefix("data: ")).last().unwrap()).unwrap();
        assert_eq!(failed["response"]["status"], "failed");
        assert_eq!(failed["response"]["error"]["message"], "quota exceeded");
        assert_eq!(failed["response"]["error"]["code"], "rate_limit");
    }

    #[test]
    fn streamed_chat_becomes_responses_events_ending_in_completed() {
        let mut t = StreamTranslator::new(vec![]);
        let mut all = String::new();
        all += &t.push(&json!({"id": "s", "model": "m", "choices": [{"delta": {"content": "你"}}]}));
        all += &t.push(&json!({"choices": [{"delta": {"content": "好"}}]}));
        all += &t.push(&json!({"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "c1", "function": {"name": "shell", "arguments": "{\"cmd\""}}]}}]}));
        all += &t.push(&json!({"choices": [{"delta": {"tool_calls": [{"index": 0, "function": {"arguments": ":\"ls\"}"}}]}}]}));
        all += &t.push(&json!({"choices": [], "usage": {"prompt_tokens": 3, "completion_tokens": 2}}));
        all += &t.finish();
        let names: Vec<&str> = all.lines().filter_map(|l| l.strip_prefix("event: ")).collect();
        assert_eq!(names.first(), Some(&"response.created"));
        assert_eq!(names.last(), Some(&"response.completed"));
        assert_eq!(names.iter().filter(|n| **n == "response.output_text.delta").count(), 2);
        assert!(names.contains(&"response.function_call_arguments.done"));
        let completed: Value = serde_json::from_str(all.lines().filter_map(|l| l.strip_prefix("data: ")).last().unwrap()).unwrap();
        assert_eq!(completed["response"]["output"][0]["content"][0]["text"], "你好");
        assert_eq!(completed["response"]["output"][1]["arguments"], "{\"cmd\":\"ls\"}");
        assert_eq!(completed["response"]["usage"]["total_tokens"], 5);
        assert!(t.finish().is_empty(), "只收尾一次");
    }

    /// Codex 的多智能体 / 目标 / MCP 都按命名空间发：展平成 Chat 函数，历史调用按同名编码，回复拆回 name + namespace。
    #[test]
    fn namespace_tools_are_flattened_for_chat_and_split_back_in_replies() {
        let body = json!({
            "model": "g/m", "stream": true,
            "input": [
                {"type": "message", "role": "user", "content": "开个子代理"},
                {"type": "function_call", "name": "spawn_agent", "namespace": "multi_agent_v1", "arguments": "{}", "call_id": "c0"},
                {"type": "function_call_output", "call_id": "c0", "output": "ok"}
            ],
            "tools": [
                {"type": "function", "name": "exec_command", "parameters": {"type": "object"}},
                {"type": "namespace", "name": "multi_agent_v1", "description": "多智能体协作", "tools": [
                    {"type": "function", "name": "spawn_agent", "description": "开子代理", "parameters": {"type": "object", "properties": {"task": {"type": "string"}}}},
                    {"type": "function", "name": "wait_agent", "description": "等子代理", "parameters": {"type": "object"}}
                ]},
                {"type": "namespace", "name": "mcp__linear__", "description": "", "tools": [
                    {"type": "custom", "name": "query", "description": "自由格式查询"}
                ]},
                {"type": "web_search"}
            ],
            "tool_choice": {"type": "function", "name": "spawn_agent", "namespace": "multi_agent_v1"}
        });
        let chat = request(&body).unwrap();
        let names: Vec<&str> = chat["tools"].as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["exec_command", "multi_agent_v1__spawn_agent", "multi_agent_v1__wait_agent", "mcp__linear__query"]);
        assert!(chat["tools"][1]["function"]["description"].as_str().unwrap().contains("多智能体协作"), "命名空间说明附在第一个子工具");
        assert!(!chat["tools"][2]["function"]["description"].as_str().unwrap().contains("多智能体协作"), "不重复附");
        assert_eq!(chat["tools"][3]["function"]["parameters"]["required"][0], CUSTOM_INPUT);
        assert_eq!(chat["messages"][1]["tool_calls"][0]["function"]["name"], "multi_agent_v1__spawn_agent", "历史调用按扁平名编码");
        assert_eq!(chat["tool_choice"]["function"]["name"], "multi_agent_v1__spawn_agent");
        assert_eq!(builtin_tools_dropped_for_chat(&body), ["web_search"], "只有真正的内置工具算省略");

        let custom = custom_tool_names(&body);
        let reply = json!({"id": "x", "choices": [{"message": {"role": "assistant", "content": null, "tool_calls": [
            {"id": "c1", "type": "function", "function": {"name": "multi_agent_v1__spawn_agent", "arguments": "{\"task\":\"a\"}"}},
            {"id": "c2", "type": "function", "function": {"name": "mcp__linear__query", "arguments": "{\"input\":\"is:open\"}"}},
            {"id": "c3", "type": "function", "function": {"name": "exec_command", "arguments": "{}"}}
        ]}}]});
        let out = response(&reply, &custom);
        assert_eq!(out["output"][0], json!({"type": "function_call", "id": "fc_0", "call_id": "c1", "name": "spawn_agent", "namespace": "multi_agent_v1", "arguments": "{\"task\":\"a\"}", "status": "completed"}));
        assert_eq!(out["output"][1]["type"], "custom_tool_call");
        assert_eq!((out["output"][1]["name"].as_str(), out["output"][1]["namespace"].as_str(), out["output"][1]["input"].as_str()), (Some("query"), Some("mcp__linear__"), Some("is:open")));
        assert!(out["output"][2].get("namespace").is_none(), "普通函数不带命名空间");

        let mut t = StreamTranslator::new(custom);
        let mut all = t.push(&json!({"id": "s", "model": "m", "choices": [{"delta": {"tool_calls": [{"index": 0, "id": "c1", "function": {"name": "multi_agent_v1__wait_agent", "arguments": "{}"}}]}}]}));
        all += &t.finish();
        let completed: Value = serde_json::from_str(all.lines().filter_map(|l| l.strip_prefix("data: ")).last().unwrap()).unwrap();
        assert_eq!((completed["response"]["output"][0]["name"].as_str(), completed["response"]["output"][0]["namespace"].as_str()), (Some("wait_agent"), Some("multi_agent_v1")));
    }

    #[test]
    fn long_namespaced_names_fit_chat_limits_and_stay_stable() {
        let long = flat_tool_name("mcp__a_very_long_server_name_for_testing__", "and_an_equally_long_tool_name_here");
        assert!(long.len() <= CHAT_NAME_MAX, "{long}");
        assert_eq!(long, flat_tool_name("mcp__a_very_long_server_name_for_testing__", "and_an_equally_long_tool_name_here"));
        assert!(long.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'));
    }

    /// 展平名与顶层工具重名：保留顶层的，子工具跳过，回复也不会被错拆成命名空间调用。
    #[test]
    fn namespace_names_colliding_with_top_level_tools_keep_the_top_level_one() {
        let body = json!({"input": "x", "tools": [
            {"type": "function", "name": "mcp__linear__query", "parameters": {"type": "object"}},
            {"type": "namespace", "name": "mcp__linear__", "tools": [{"type": "custom", "name": "query"}, {"type": "function", "name": "list"}]}
        ]});
        let chat = request(&body).unwrap();
        let names: Vec<&str> = chat["tools"].as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["mcp__linear__query", "mcp__linear__list"], "不出现两个同名函数");
        let custom = custom_tool_names(&body);
        let reply = json!({"choices": [{"message": {"tool_calls": [{"id": "c", "function": {"name": "mcp__linear__query", "arguments": "{}"}}]}}]});
        let item = &response(&reply, &custom)["output"][0];
        assert_eq!((item["type"].as_str(), item.get("namespace")), (Some("function_call"), None), "顶层调用原样");
    }

    #[test]
    fn too_many_tools_drop_namespace_members_first() {
        let subs: Vec<Value> = (0..200).map(|i| json!({"type": "function", "name": format!("t{i}")})).collect();
        let body = json!({"input": "x", "tools": [
            {"type": "function", "name": "exec_command"},
            {"type": "namespace", "name": "mcp__big__", "tools": subs},
            {"type": "function", "name": "apply_patch"}
        ]});
        let chat = request(&body).unwrap();
        let names: Vec<&str> = chat["tools"].as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap()).collect();
        assert_eq!(names.len(), CHAT_TOOLS_MAX);
        assert!(names.contains(&"exec_command") && names.contains(&"apply_patch"), "顶层工具保留");
        let codex = json!({"input": "x", "tools": [{"type": "function", "name": "a"}, {"type": "namespace", "name": "n", "tools": [{"type": "function", "name": "b"}]}]});
        assert_eq!(request(&codex).unwrap()["tools"].as_array().unwrap().len(), 2, "没超就不动");
    }

    /// 命名空间里的自由格式工具在流式下：不发参数增量，结束时拆回 input；截断过的长名也能拆回原名。
    #[test]
    fn streamed_namespace_custom_tools_and_long_names_split_back() {
        let long_ns = "mcp__a_very_long_server_name_for_testing__";
        let long_name = "and_an_equally_long_tool_name_here";
        let body = json!({"input": "x", "tools": [
            {"type": "namespace", "name": "mcp__pad__", "tools": [{"type": "custom", "name": "edit"}]},
            {"type": "namespace", "name": long_ns, "tools": [{"type": "function", "name": long_name}]}
        ]});
        let custom = custom_tool_names(&body);
        let flat = flat_tool_name(long_ns, long_name);
        let mut t = StreamTranslator::new(custom);
        let mut all = t.push(&json!({"id": "s", "model": "m", "choices": [{"delta": {"tool_calls": [
            {"index": 0, "id": "c1", "function": {"name": "mcp__pad__edit", "arguments": "{\"input\":"}},
            {"index": 1, "id": "c2", "function": {"name": flat, "arguments": "{}"}}]}}]}));
        all += &t.push(&json!({"choices": [{"delta": {"tool_calls": [{"index": 0, "function": {"arguments": "\"改这里\"}"}}]}}]}));
        all += &t.finish();
        assert!(!all.contains("\"item_id\":\"fc_0\",\"output_index\":0,\"delta\""), "自由格式工具不发参数增量");
        let completed: Value = serde_json::from_str(all.lines().filter_map(|l| l.strip_prefix("data: ")).last().unwrap()).unwrap();
        let output = &completed["response"]["output"];
        assert_eq!((output[0]["type"].as_str(), output[0]["name"].as_str(), output[0]["namespace"].as_str(), output[0]["input"].as_str()),
            (Some("custom_tool_call"), Some("edit"), Some("mcp__pad__"), Some("改这里")));
        assert_eq!((output[1]["name"].as_str(), output[1]["namespace"].as_str()), (Some(long_name), Some(long_ns)), "截断名拆回原名");
    }

    /// 真实 Codex 0.169 请求：5 个多智能体子工具不再丢，只省略 web_search。
    #[test]
    fn real_codex_request_keeps_multi_agent_tools() {
        let body: Value = serde_json::from_str(include_str!("context/testdata/codex-0.169.0-1.responses.json")).unwrap();
        let chat = request(&body).unwrap();
        let names: Vec<&str> = chat["tools"].as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap()).collect();
        for expected in ["exec_command", "multi_agent_v1__spawn_agent", "multi_agent_v1__wait_agent", "create_goal"] {
            assert!(names.contains(&expected), "{expected} 不在 {names:?}");
        }
        assert_eq!(names.len(), 12);
        assert_eq!(builtin_tools_dropped_for_chat(&body), ["web_search"]);
    }

    #[test]
    fn only_openai_hosts_take_responses_directly_and_paths_switch_to_chat() {
        assert!(serves_responses(Some("https://api.openai.com/v1")));
        assert!(serves_responses(Some("https://my.openai.azure.com")));
        assert!(!serves_responses(Some("https://api.deepseek.com")));
        assert_eq!(chat_path("/v1/responses"), "/v1/chat/completions");
        assert_eq!(chat_path("/v1/messages?beta=true"), "/v1/chat/completions", "Claude Code 的 beta 查询不带给 Chat");
        assert_eq!(chat_path("/responses"), "/chat/completions");
    }

    /// Codex V2 远程压缩：触发项变压缩提示词、不带工具；回复包成恰好一项压缩项；下一轮还原成摘要消息
    #[test]
    fn codex_remote_compaction_round_trip_non_stream() {
        let body = json!({
            "model": "kimi/k2", "stream": false,
            "tools": [{"type": "function", "name": "shell", "parameters": {}}], "tool_choice": "auto",
            "input": [
                {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "修好登录"}]},
                {"type": "compaction", "encrypted_content": "openai-sealed"},
                {"type": "compaction_trigger"}
            ]
        });
        assert!(compaction_requested(&body));
        let chat = request(&body).unwrap();
        let messages = chat["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 2, "OpenAI 封的压缩项读不了，跳过：{messages:?}");
        assert!(messages[1]["content"].as_str().unwrap().starts_with("You are performing a CONTEXT CHECKPOINT COMPACTION"));
        assert!(chat.get("tools").is_none() && chat.get("tool_choice").is_none(), "压缩不给工具");

        let custom = custom_tool_names(&body);
        let reply = response(&json!({"id": "x", "choices": [{"message": {"content": "摘要：登录已修到一半"}}], "usage": {"prompt_tokens": 9, "completion_tokens": 3}}), &custom);
        let output = reply["output"].as_array().unwrap();
        assert_eq!(output.len(), 1, "恰好一项");
        assert_eq!(output[0]["type"], "compaction");
        let content = output[0]["encrypted_content"].as_str().unwrap();
        assert!(content.starts_with(COMPACTION_MARK));

        // 下一轮：Codex 把这项原样放回 input
        let next = json!({"model": "kimi/k2", "input": [output[0].clone(), {"type": "message", "role": "user", "content": "继续"}]});
        assert!(!compaction_requested(&next));
        let chat = request(&next).unwrap();
        let first = chat["messages"][0]["content"].as_str().unwrap();
        assert!(first.starts_with("Another language model started to solve this problem") && first.ends_with("
摘要：登录已修到一半"), "{first}");
        assert!(!custom_tool_names(&next).iter().any(|n| n == COMPACTION_REPLY));
    }

    #[test]
    fn codex_remote_compaction_stream_emits_one_compaction_item() {
        let body = json!({"model": "kimi/k2", "stream": true, "input": [{"type": "compaction_trigger"}]});
        let mut translator = StreamTranslator::new(custom_tool_names(&body));
        let mut out = translator.push(&json!({"id": "c1", "model": "k2", "choices": [{"delta": {"reasoning_content": "想一想"}}]}));
        out += &translator.push(&json!({"choices": [{"delta": {"content": "第一段"}}]}));
        out += &translator.push(&json!({"choices": [{"delta": {"content": "，第二段"}}], "usage": {"prompt_tokens": 5, "completion_tokens": 2}}));
        out += &translator.finish();
        assert!(!out.contains("output_text.delta") && !out.contains("reasoning_summary_text"), "压缩时不发文字增量：{out}");
        let done: Vec<&str> = out.lines().filter(|l| l.starts_with("data:") && l.contains("response.output_item.done")).collect();
        assert_eq!(done.len(), 1);
        let item: Value = serde_json::from_str(done[0].trim_start_matches("data:").trim()).unwrap();
        assert_eq!(item["item"]["type"], "compaction");
        let summary = compaction_message(item["item"]["encrypted_content"].as_str().unwrap()).unwrap();
        assert!(summary["content"].as_str().unwrap().ends_with("第一段，第二段"));
        assert!(out.contains("response.completed"));
    }
}
#[cfg(test)]
mod e_tests {
    use super::*;

    /// E-9：Codex 把上一轮的推理项（网关自己从 reasoning_content 生成的 summary）随历史发回，
    /// 转 Chat 时被丢弃；DeepSeek 思考模式带 tools 时要求回传 reasoning_content，否则 400。
    #[test]
    fn e_reasoning_items_are_not_passed_back_as_reasoning_content() {
        let body = serde_json::json!({
            "model": "ds/deepseek-reasoner",
            "input": [
                {"type": "message", "role": "user", "content": "列目录"},
                {"type": "reasoning", "id": "rs_0", "summary": [{"type": "summary_text", "text": "先 ls 看看"}]},
                {"type": "function_call", "call_id": "c1", "name": "shell", "arguments": "{\"cmd\":\"ls\"}"},
                {"type": "function_call_output", "call_id": "c1", "output": "a.rs"}
            ],
            "tools": [{"type": "function", "name": "shell", "parameters": {"type": "object"}}]
        });
        let chat = request(&body).unwrap();
        let assistant = chat["messages"].as_array().unwrap().iter().find(|m| m["role"] == "assistant").unwrap().clone();
        eprintln!("E-9 assistant={assistant}");
        assert_eq!(assistant["reasoning_content"], "先 ls 看看", "带 tools 的后续请求要回传 reasoning_content");
    }

    #[test]
    fn reasoning_goes_to_the_following_assistant_and_encrypted_only_is_skipped() {
        let body = serde_json::json!({
            "model": "ds/deepseek-reasoner",
            "input": [
                {"type": "message", "role": "user", "content": "列目录"},
                {"type": "reasoning", "encrypted_content": "opaque"},
                {"type": "function_call", "call_id": "c1", "name": "shell", "arguments": "{}"},
                {"type": "function_call_output", "call_id": "c1", "output": "a.rs"},
                {"type": "reasoning", "summary": [{"type": "summary_text", "text": "看到了 "}, {"type": "summary_text", "text": "a.rs"}]},
                {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "只有 a.rs"}]},
                {"type": "reasoning", "summary": [{"type": "summary_text", "text": "孤立的推理"}]},
                {"type": "message", "role": "user", "content": "再看看"},
                {"type": "message", "role": "assistant", "content": "好"}
            ]
        });
        let chat = request(&body).unwrap();
        let messages = chat["messages"].as_array().unwrap();
        assert!(messages[1].get("reasoning_content").is_none(), "只有加密内容时不回传：{}", messages[1]);
        assert_eq!(messages[3], serde_json::json!({"role": "assistant", "content": "只有 a.rs", "reasoning_content": "看到了 a.rs"}));
        assert!(messages[5].get("reasoning_content").is_none(), "推理后面先来了用户消息，不挂到之后无关的回答上：{}", messages[5]);
    }
}
