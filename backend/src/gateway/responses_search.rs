//! 替身联网搜索（Responses 调用方版）：上游不会执行 OpenAI 的 `web_search` 时，由网关代为搜索。
//!
//! 为什么：Codex 的联网搜索是 Responses 的**内置工具**（`{"type":"web_search"}`），由 OpenAI 服务端执行。
//! 经 Jolu 路由到只说 Chat 的第三方（DeepSeek、GLM、WorkBuddy……）或 Anthropic 兼容端点时，Chat 没有对应物，
//! 以前直接省略，Codex 经这些来源就「搜不了」。搜索执行、脱敏、轮数与时限复用 [`super::tool_loop`]。
//!
//! 原则：网关只做统一，不改变 AI 原本的行为——
//! - **流式照常透传**：Codex 每个请求都声明 `web_search`，不能因此把所有请求改成非流式。上游事件逐个转发，
//!   只扣下模型对 `web_search` 的调用；模型不搜索时，客户端收到的与原来逐字节等价（只重编了序号）。
//! - **不改写回答**：搜索过程用 OpenAI 原生的 `web_search_call` 输出项表示（Codex 本来就认识），不往模型
//!   的回答里插说明文字；失败、轮数 / 时限用尽只记日志。
//! - **多轮合成一条回复**：模型调用了搜索时，网关执行后把调用与结果续进 `input` 再问一轮，后续轮次的事件
//!   接在同一条流里（输出序号顺延、项 id 加轮次后缀防重复），最后一个 `response.completed` 带全部输出与
//!   各轮用量之和。每轮仍是一次独立的上游调用，按原有逻辑各自记用量与路由流水。
//!
//! 不管什么：OpenAI / Codex 订阅 / Grok 订阅（上游自己执行 `web_search`，原样转发）；模型同时调用了
//! agent 自己的工具时，网关不执行搜索，把 agent 的调用交还（与 Anthropic 版一致）。

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use super::tool_loop::Call;

/// 替身函数名（与 OpenAI 内置工具同名，模型更容易认）。
const SEARCH: &str = "web_search";

/// 上游自己会执行 `web_search`：OpenAI 官方 API、Codex / OpenCode（ChatGPT）订阅、Grok 订阅（xAI Responses）。
pub(crate) fn upstream_runs_web_search(entry: &super::route::PoolEntry) -> bool {
    if entry.kind == "api" {
        entry.supports("openai_responses")
            || (entry.supports("openai")
                && super::responses_chat::serves_responses(entry.protocol_url("openai").as_deref()))
    } else {
        matches!(entry.platform.as_str(), "codex" | "opencode" | "grok")
    }
}

fn is_search_tool(tool: &Value) -> bool {
    tool.get("type").and_then(Value::as_str).is_some_and(|t| t.starts_with("web_search"))
}

/// 请求里有没有要网关接管的 `web_search`；agent 自己有同名普通工具时不接管（名字被占用）。
pub(crate) fn wants_takeover(body: &Value) -> bool {
    let Some(tools) = body.get("tools").and_then(Value::as_array) else { return false };
    let taken = tools.iter().any(|t| {
        matches!(t.get("type").and_then(Value::as_str), Some("function" | "custom")) && t.get("name").and_then(Value::as_str) == Some(SEARCH)
    });
    !taken && tools.iter().any(is_search_tool)
}

/// 改写请求：内置工具换成同名普通函数，强制指定它的 `tool_choice` 跟着换。**不动 `stream`**。
pub(crate) fn rewrite_request(body: &mut Value) {
    if let Some(tools) = body.get_mut("tools").and_then(Value::as_array_mut) {
        tools.retain(|t| !is_search_tool(t));
        tools.push(json!({
            "type": "function",
            "name": SEARCH,
            "description": "Search the web. Returns titles, links and snippets of matching pages. Use it for up-to-date information or facts you are unsure about.",
            "parameters": {"type": "object", "properties": {"query": {"type": "string", "description": "Search query"}}, "required": ["query"]},
        }));
    }
    if body.get("tool_choice").is_some_and(is_search_tool) {
        body["tool_choice"] = json!({"type": "function", "name": SEARCH});
    }
}

fn is_managed_call(item: &Value) -> bool {
    item.get("type").and_then(Value::as_str) == Some("function_call")
        && item.get("name").and_then(Value::as_str) == Some(SEARCH)
        && item.get("namespace").and_then(Value::as_str).is_none_or(str::is_empty)
}

/// 读一轮的完整回复：网关要执行的搜索，以及有没有 agent 自己的工具调用。
pub(crate) fn calls_in(response: &Value) -> (Vec<Call>, bool) {
    let mut calls = Vec::new();
    let mut foreign = false;
    for item in response.get("output").and_then(Value::as_array).into_iter().flatten() {
        if is_managed_call(item) {
            let arguments = item.get("arguments").and_then(Value::as_str).unwrap_or("{}");
            let query = serde_json::from_str::<Value>(arguments)
                .ok()
                .and_then(|v| v.get("query").and_then(Value::as_str).map(str::to_string))
                .unwrap_or_default();
            calls.push(Call { id: item.get("call_id").and_then(Value::as_str).unwrap_or_default().to_string(), kind: "search", argument: query });
        } else if item.get("type").and_then(Value::as_str).is_some_and(|t| t.ends_with("_call")) {
            foreign = true;
        }
    }
    (calls, foreign)
}

/// 把这一轮的输出与搜索结果续进 `input`；强制调用只对第一轮有意义，之后放开成 `auto`。
pub(crate) fn append_round(body: &mut Value, response: &Value, results: &[(String, String, bool)]) {
    if body.get("tool_choice").is_some_and(|c| c.is_object() || c.as_str() == Some("required")) {
        body["tool_choice"] = json!("auto");
    }
    if let Some(text) = body.get("input").and_then(Value::as_str).map(str::to_string) {
        body["input"] = json!([{"type": "message", "role": "user", "content": text}]);
    }
    if !body.get("input").is_some_and(Value::is_array) {
        body["input"] = json!([]);
    }
    let Some(input) = body.get_mut("input").and_then(Value::as_array_mut) else { return };
    input.extend(response.get("output").and_then(Value::as_array).into_iter().flatten().cloned());
    for (call_id, text, _) in results {
        input.push(json!({"type": "function_call_output", "call_id": call_id, "output": text}));
    }
}

/// 各轮用量之和；缓存 / 推理两项任何一轮报过才写（未知不是零）。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Usage {
    pub input: i64,
    pub output: i64,
    pub cached: Option<i64>,
    pub reasoning: Option<i64>,
}

pub(crate) fn add_usage(total: &mut Usage, response: &Value) {
    let field = |path: &str| response.pointer(path).and_then(Value::as_i64);
    total.input += field("/usage/input_tokens").unwrap_or(0);
    total.output += field("/usage/output_tokens").unwrap_or(0);
    if let Some(value) = field("/usage/input_tokens_details/cached_tokens") {
        total.cached = Some(total.cached.unwrap_or(0) + value);
    }
    if let Some(value) = field("/usage/output_tokens_details/reasoning_tokens") {
        total.reasoning = Some(total.reasoning.unwrap_or(0) + value);
    }
}

fn usage_json(usage: Usage) -> Value {
    let mut total = json!({"input_tokens": usage.input, "output_tokens": usage.output, "total_tokens": usage.input + usage.output});
    if let Some(value) = usage.cached {
        total["input_tokens_details"] = json!({"cached_tokens": value});
    }
    if let Some(value) = usage.reasoning {
        total["output_tokens_details"] = json!({"reasoning_tokens": value});
    }
    total
}

/// 一轮非流式回复；上游不理会 `stream:false` 时取事件流里 `response.completed` 的完整对象。
pub(crate) fn parse_round(bytes: &[u8]) -> Option<Value> {
    if let Ok(value) = serde_json::from_slice::<Value>(bytes) {
        return Some(value);
    }
    String::from_utf8_lossy(bytes)
        .lines()
        .filter_map(|line| line.trim().strip_prefix("data:").map(str::trim))
        .filter_map(|data| serde_json::from_str::<Value>(data).ok())
        .filter(|event| event.get("type").and_then(Value::as_str) == Some("response.completed"))
        .last()
        .map(|event| event["response"].clone())
}

/// 把一条完整的 Responses 回复写成流式事件（上游这一轮回了 JSON 时，转成事件交给 [`Merger`]）。
pub(crate) fn response_to_sse(response: &Value) -> String {
    let mut out = String::new();
    let mut event = |name: &str, mut data: Value| {
        data["type"] = json!(name);
        out.push_str(&format!("event: {name}\ndata: {data}\n\n"));
    };
    let mut head = response.clone();
    head["status"] = json!("in_progress");
    head["output"] = json!([]);
    if let Some(object) = head.as_object_mut() {
        object.remove("usage");
    }
    event("response.created", json!({"response": head.clone()}));
    event("response.in_progress", json!({"response": head}));
    for (index, item) in response.get("output").and_then(Value::as_array).into_iter().flatten().enumerate() {
        let id = item.get("id").cloned().unwrap_or(json!(""));
        match item.get("type").and_then(Value::as_str) {
            Some("message") => {
                event("response.output_item.added", json!({"output_index": index, "item": {"type": "message", "id": id, "role": "assistant", "status": "in_progress", "content": []}}));
                for (part_index, part) in item.get("content").and_then(Value::as_array).into_iter().flatten().enumerate() {
                    let text = part.get("text").cloned().unwrap_or(json!(""));
                    event("response.content_part.added", json!({"item_id": id, "output_index": index, "content_index": part_index, "part": {"type": "output_text", "text": "", "annotations": []}}));
                    event("response.output_text.delta", json!({"item_id": id, "output_index": index, "content_index": part_index, "delta": text}));
                    event("response.output_text.done", json!({"item_id": id, "output_index": index, "content_index": part_index, "text": text}));
                    event("response.content_part.done", json!({"item_id": id, "output_index": index, "content_index": part_index, "part": part}));
                }
            }
            Some("reasoning") => {
                event("response.output_item.added", json!({"output_index": index, "item": {"type": "reasoning", "id": id, "summary": []}}));
                for (summary_index, summary) in item.get("summary").and_then(Value::as_array).into_iter().flatten().enumerate() {
                    event("response.reasoning_summary_text.delta", json!({"item_id": id, "output_index": index, "summary_index": summary_index, "delta": summary.get("text").cloned().unwrap_or(json!(""))}));
                }
            }
            Some("function_call") => {
                let mut added = item.clone();
                added["arguments"] = json!("");
                event("response.output_item.added", json!({"output_index": index, "item": added}));
                let arguments = item.get("arguments").cloned().unwrap_or(json!("{}"));
                event("response.function_call_arguments.delta", json!({"item_id": id, "output_index": index, "delta": arguments}));
                event("response.function_call_arguments.done", json!({"item_id": id, "output_index": index, "arguments": arguments}));
            }
            _ => event("response.output_item.added", json!({"output_index": index, "item": item})),
        }
        event("response.output_item.done", json!({"output_index": index, "item": item}));
    }
    let mut completed = response.clone();
    completed["status"] = json!("completed");
    event("response.completed", json!({"response": completed}));
    out
}

/// 一次搜索的 `web_search_call` 输出项（OpenAI 原生形状）。
fn search_item(call: &Call, status: &str) -> Value {
    json!({"type": "web_search_call", "id": format!("ws_{}", call.id), "status": status, "action": {"type": "search", "query": call.argument}})
}

/// 多轮上游回复 → 客户端看到的一条 Responses 流。
///
/// 每轮的事件经 [`Merger::feed`] 透传：第一轮的 `response.created` / `in_progress` 照发，之后各轮不再发；
/// `response.completed` 扣下（由 [`Merger::take_round`] 取走判断要不要续轮）；模型对 `web_search` 的调用
/// 整项隐藏；其余事件的 `output_index` 顺延重编、`sequence_number` 全局重编、后续轮次的项 id 加 `_r<n>`。
#[derive(Debug, Default)]
pub(crate) struct Merger {
    sequence: u64,
    line: Vec<u8>,
    head: Option<Value>,
    announced: bool,
    round: usize,
    /// 本轮上游输出序号 → 客户端输出序号
    map: HashMap<u64, usize>,
    /// 本轮被隐藏的上游输出序号（网关接管的搜索调用）
    hidden: HashSet<u64>,
    next_index: usize,
    /// 已完成的可见输出项（客户端序号，项）
    output: Vec<(usize, Value)>,
    completed: Option<Value>,
    failed: bool,
}

impl Merger {
    fn event(&mut self, name: &str, mut data: Value) -> String {
        data["type"] = json!(name);
        data["sequence_number"] = json!(self.sequence);
        self.sequence += 1;
        format!("event: {name}\ndata: {data}\n\n")
    }

    /// 上游在流里报错（或网关自己判定失败）之后，不再续轮。
    pub fn failed(&self) -> bool {
        self.failed
    }

    /// 喂一段本轮上游的事件流字节，返回要发给客户端的事件文本。
    pub fn feed(&mut self, bytes: &[u8]) -> String {
        let mut out = String::new();
        for byte in bytes {
            if *byte != b'\n' {
                self.line.push(*byte);
                continue;
            }
            let line = std::mem::take(&mut self.line);
            out.push_str(&self.line_event(&line));
        }
        out
    }

    /// 本轮流结束：处理最后一行（没有换行结尾时）。
    pub fn flush(&mut self) -> String {
        let line = std::mem::take(&mut self.line);
        self.line_event(&line)
    }

    fn line_event(&mut self, line: &[u8]) -> String {
        let text = String::from_utf8_lossy(line);
        let Some(data) = text.trim().strip_prefix("data:").map(str::trim) else { return String::new() };
        match serde_json::from_str::<Value>(data) {
            Ok(event) => self.on_event(event),
            Err(_) => String::new(),
        }
    }

    fn rename(&self, id: &Value) -> Value {
        match id.as_str() {
            Some(id) if self.round > 0 && !id.is_empty() => json!(format!("{id}_r{}", self.round)),
            _ => id.clone(),
        }
    }

    fn on_event(&mut self, mut event: Value) -> String {
        let kind = event.get("type").and_then(Value::as_str).unwrap_or_default().to_string();
        match kind.as_str() {
            "response.created" | "response.in_progress" => {
                if self.head.is_none() {
                    self.head = event.get("response").cloned();
                }
                if self.round > 0 {
                    return String::new();
                }
                self.announced = true;
                return self.event(&kind, event);
            }
            "response.completed" => {
                self.completed = event.get("response").cloned();
                return String::new();
            }
            "response.failed" | "response.incomplete" | "error" => {
                self.failed = true;
                return self.event(&kind, event);
            }
            _ => {}
        }
        let Some(upstream) = event.get("output_index").and_then(Value::as_u64) else {
            return self.event(&kind, event);
        };
        if kind == "response.output_item.added" && event.get("item").is_some_and(is_managed_call) {
            self.hidden.insert(upstream);
            return String::new();
        }
        if self.hidden.contains(&upstream) {
            return String::new();
        }
        let index = match self.map.get(&upstream) {
            Some(index) => *index,
            None => {
                let index = self.next_index;
                self.next_index += 1;
                self.map.insert(upstream, index);
                index
            }
        };
        event["output_index"] = json!(index);
        if let Some(id) = event.get("item_id").map(|id| self.rename(id)) {
            event["item_id"] = id;
        }
        if let Some(id) = event.pointer("/item/id").map(|id| self.rename(id)) {
            event["item"]["id"] = id;
        }
        if kind == "response.output_item.done" {
            self.output.push((index, event["item"].clone()));
        }
        self.event(&kind, event)
    }

    /// 取走本轮的完整回复（上游原样，含被隐藏的搜索调用），并为下一轮重置本轮状态。没收到 completed 为 None。
    pub fn take_round(&mut self) -> Option<Value> {
        self.map.clear();
        self.hidden.clear();
        self.round += 1;
        self.completed.take()
    }

    /// 开始执行一次搜索：发一个进行中的 `web_search_call` 项，返回它的输出序号。
    pub fn search_started(&mut self, call: &Call) -> (usize, String) {
        let index = self.next_index;
        self.next_index += 1;
        let out = self.event("response.output_item.added", json!({"output_index": index, "item": search_item(call, "in_progress")}));
        (index, out)
    }

    /// 搜索结束：该项完成（或失败）。
    pub fn search_done(&mut self, index: usize, call: &Call, ok: bool) -> String {
        let item = search_item(call, if ok { "completed" } else { "failed" });
        self.output.push((index, item.clone()));
        self.event("response.output_item.done", json!({"output_index": index, "item": item}))
    }

    /// 整条回复：最后一轮的字段 + 各轮可见输出 + 用量之和；id 与第一轮的 `response.created` 一致。
    pub fn final_response(&self, last: &Value, usage: Usage) -> Value {
        let mut response = last.clone();
        let mut output = self.output.clone();
        output.sort_by_key(|(index, _)| *index);
        response["output"] = Value::Array(output.into_iter().map(|(_, item)| item).collect());
        response["usage"] = usage_json(usage);
        response["status"] = json!("completed");
        if let Some(id) = self.head.as_ref().and_then(|head| head.get("id")).filter(|id| id.is_string()) {
            response["id"] = id.clone();
        }
        response
    }

    /// 只有一轮、没执行过搜索：原样转发上游的 `response.completed`（只重编序号），不做任何拼装。
    pub fn complete_untouched(&mut self, done: &Value) -> String {
        self.event("response.completed", json!({"response": done}))
    }

    /// 多轮收尾事件 `response.completed`。
    pub fn complete(&mut self, last: &Value, usage: Usage) -> String {
        let response = self.final_response(last, usage);
        self.event("response.completed", json!({"response": response}))
    }

    /// 网关这一侧判定失败（上游断流、续轮被拒等）：发 `response.failed` 收尾。
    pub fn fail(&mut self, message: &str) -> String {
        let mut out = String::new();
        let mut response = self.head.clone().unwrap_or_else(|| json!({"id": "resp_jolu", "object": "response", "output": []}));
        if !self.announced {
            self.announced = true;
            response["status"] = json!("in_progress");
            out.push_str(&self.event("response.created", json!({"response": response.clone()})));
        }
        response["status"] = json!("failed");
        response["error"] = json!({"code": "upstream_error", "message": message});
        self.failed = true;
        out.push_str(&self.event("response.failed", json!({"response": response})));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codex_body() -> Value {
        json!({"model": "g/m", "stream": true, "input": "今天上海天气",
            "tools": [{"type": "function", "name": "exec_command", "parameters": {"type": "object"}}, {"type": "web_search", "external_web_access": true}],
            "tool_choice": {"type": "web_search"}})
    }

    fn search_round(query: &str) -> Value {
        json!({"id": "resp_1", "object": "response", "status": "completed", "output": [
            {"type": "reasoning", "id": "rs_0", "summary": [{"type": "summary_text", "text": "要查一下"}]},
            {"type": "function_call", "id": "fc_0", "call_id": "c1", "name": "web_search", "arguments": format!("{{\"query\":\"{query}\"}}"), "status": "completed"}
        ], "usage": {"input_tokens": 10, "output_tokens": 2, "input_tokens_details": {"cached_tokens": 4}}})
    }

    fn answer_round() -> Value {
        json!({"id": "resp_2", "object": "response", "status": "completed", "output": [
            {"type": "message", "id": "msg_0", "role": "assistant", "content": [{"type": "output_text", "text": "晴，25 度", "annotations": []}]}
        ], "usage": {"input_tokens": 20, "output_tokens": 5}})
    }

    fn events(sse: &str) -> Vec<Value> {
        sse.lines().filter_map(|l| l.strip_prefix("data: ")).map(|d| serde_json::from_str(d).unwrap()).collect()
    }

    #[test]
    fn takeover_only_when_web_search_is_declared_and_the_name_is_free() {
        assert!(wants_takeover(&codex_body()));
        assert!(!wants_takeover(&json!({"tools": [{"type": "function", "name": "exec_command"}]})));
        assert!(!wants_takeover(&json!({"tools": [{"type": "web_search"}, {"type": "function", "name": "web_search"}]})), "agent 自己有同名工具");
        assert!(wants_takeover(&json!({"tools": [{"type": "web_search_preview"}]})));
    }

    #[test]
    fn rewrite_swaps_the_builtin_for_a_function_and_keeps_streaming() {
        let mut body = codex_body();
        rewrite_request(&mut body);
        assert_eq!(body["stream"], true, "流式保持原样");
        let tools = body["tools"].as_array().unwrap();
        assert!(tools.iter().all(|t| t["type"] == "function"));
        assert_eq!(tools[1]["name"], "web_search");
        assert_eq!(body["tool_choice"], json!({"type": "function", "name": "web_search"}));
    }

    #[test]
    fn calls_are_read_and_rounds_append_calls_with_results() {
        let round = search_round("上海 天气");
        let (calls, foreign) = calls_in(&round);
        assert!(!foreign);
        assert_eq!((calls[0].id.as_str(), calls[0].argument.as_str()), ("c1", "上海 天气"));
        let mut mixed = round.clone();
        mixed["output"].as_array_mut().unwrap().push(json!({"type": "function_call", "call_id": "c2", "name": "exec_command", "arguments": "{}"}));
        assert!(calls_in(&mixed).1, "agent 自己的调用算外来");
        assert!(calls_in(&json!({"output": [{"type": "function_call", "name": "web_search", "namespace": "x"}]})).0.is_empty(), "命名空间里的同名工具不是替身");

        let mut body = codex_body();
        rewrite_request(&mut body);
        append_round(&mut body, &round, &[("c1".into(), "1. 晴".into(), false)]);
        let input = body["input"].as_array().unwrap();
        assert_eq!(input[0], json!({"type": "message", "role": "user", "content": "今天上海天气"}), "字符串输入转成消息");
        assert_eq!(input[2]["type"], "function_call");
        assert_eq!(input[3], json!({"type": "function_call_output", "call_id": "c1", "output": "1. 晴"}));
        assert_eq!(body["tool_choice"], "auto", "强制只管第一轮");
        let chat = super::super::responses_chat::request(&body).unwrap();
        let messages = chat["messages"].as_array().unwrap();
        assert_eq!(messages[1]["tool_calls"][0]["function"]["name"], "web_search");
        assert_eq!((messages[2]["role"].as_str(), messages[2]["tool_call_id"].as_str()), (Some("tool"), Some("c1")));
    }

    /// 模型不搜索时：除序号重编外，事件与上游一致，回答一字不改。
    #[test]
    fn a_round_without_search_passes_through_unchanged() {
        let upstream = response_to_sse(&answer_round());
        let mut merger = Merger::default();
        let mut out = merger.feed(upstream.as_bytes());
        out += &merger.flush();
        let done = merger.take_round().unwrap();
        assert!(calls_in(&done).0.is_empty());
        out += &merger.complete_untouched(&done);
        let strip = |events: Vec<Value>| events.into_iter().map(|mut e| { e.as_object_mut().unwrap().remove("sequence_number"); e }).collect::<Vec<_>>();
        assert_eq!(strip(events(&out)), strip(events(&upstream)), "透传，回答不被改写");
    }

    /// 搜索一轮 + 回答一轮：搜索调用不外露，换成 web_search_call 项；后续轮次接在同一条流里。
    #[test]
    fn search_rounds_merge_into_one_stream_with_web_search_call_items() {
        let mut merger = Merger::default();
        let mut out = merger.feed(response_to_sse(&search_round("天气")).as_bytes());
        let first = merger.take_round().unwrap();
        let (calls, _) = calls_in(&first);
        let mut usage = Usage::default();
        add_usage(&mut usage, &first);
        let (index, started) = merger.search_started(&calls[0]);
        out += &started;
        out += &merger.search_done(index, &calls[0], true);
        out += &merger.feed(response_to_sse(&answer_round()).as_bytes());
        let last = merger.take_round().unwrap();
        add_usage(&mut usage, &last);
        out += &merger.complete(&last, usage);

        let all = events(&out);
        assert_eq!(all.iter().filter(|e| e["type"] == "response.created").count(), 1, "只开一次头");
        assert_eq!(all.iter().filter(|e| e["type"] == "response.completed").count(), 1, "只收一次尾");
        assert!(all.iter().all(|e| e.pointer("/item/name").and_then(Value::as_str) != Some("web_search")), "接管的调用不外露");
        let sequence: Vec<u64> = all.iter().map(|e| e["sequence_number"].as_u64().unwrap()).collect();
        assert_eq!(sequence, (0..all.len() as u64).collect::<Vec<_>>(), "序号连续");
        let completed = all.last().unwrap()["response"].clone();
        assert_eq!(completed["id"], "resp_1", "id 与开头一致");
        let output = completed["output"].as_array().unwrap();
        assert_eq!(output.iter().map(|i| i["type"].as_str().unwrap()).collect::<Vec<_>>(), ["reasoning", "web_search_call", "message"]);
        assert_eq!(output[1]["action"], json!({"type": "search", "query": "天气"}));
        assert_eq!(output[2]["id"], "msg_0_r1", "后续轮次的项 id 不与前面撞");
        assert_eq!(output[2]["content"][0]["text"], "晴，25 度", "回答不插说明");
        assert_eq!(completed["usage"], json!({"input_tokens": 30, "output_tokens": 7, "total_tokens": 37, "input_tokens_details": {"cached_tokens": 4}}));
    }

    #[test]
    fn upstream_failures_are_forwarded_and_gateway_failures_close_the_stream() {
        let mut merger = Merger::default();
        let out = merger.feed(b"data: {\"type\":\"response.created\",\"response\":{\"id\":\"r\"}}\ndata: {\"type\":\"response.failed\",\"response\":{\"id\":\"r\",\"status\":\"failed\"}}\n");
        assert!(merger.failed());
        assert_eq!(events(&out).last().unwrap()["type"], "response.failed");

        let mut fresh = Merger::default();
        let out = fresh.fail("上游连接中断");
        let all = events(&out);
        assert_eq!((all[0]["type"].as_str(), all[1]["type"].as_str()), (Some("response.created"), Some("response.failed")), "没开过头也要先开头再报失败");
        assert_eq!(all[1]["response"]["error"]["message"], "上游连接中断");
    }

    #[test]
    fn rounds_parse_from_json_or_the_completed_event() {
        let response = answer_round();
        assert_eq!(parse_round(response.to_string().as_bytes()).unwrap(), response);
        assert_eq!(parse_round(response_to_sse(&response).as_bytes()).unwrap()["output"], response["output"]);
        assert!(parse_round(b"not json").is_none());
    }

    #[test]
    fn native_upstreams_keep_their_own_web_search() {
        let entry = |kind: &str, platform: &str, protocol: &str, base: Option<&str>| super::super::route::PoolEntry {
            connection_id: "c".into(), slug: "s".into(), name: "n".into(), platform: platform.into(), kind: kind.into(),
            protocol: protocol.into(), supported_protocols: vec![protocol.into()], protocol_urls: HashMap::new(), base_url: base.map(str::to_string), secret: None, account_fp: None, model: None,
            status: "connected".into(), unredacted: false,
        };
        assert!(upstream_runs_web_search(&entry("api", "openai", "openai", Some("https://api.openai.com/v1"))));
        assert!(upstream_runs_web_search(&entry("auth", "codex", "openai", None)));
        assert!(upstream_runs_web_search(&entry("auth", "grok", "openai", None)));
        assert!(!upstream_runs_web_search(&entry("api", "custom", "openai", Some("https://api.deepseek.com"))));
        assert!(!upstream_runs_web_search(&entry("api", "custom", "anthropic", Some("https://api.openai.com/v1"))));
        assert!(!upstream_runs_web_search(&entry("auth", "workbuddy", "openai", None)));

        let mut resp_entry = entry("api", "custom", "openai", Some("https://relay.example.com/v1"));
        resp_entry.supported_protocols = vec!["openai".into(), "openai_responses".into()];
        assert!(
            upstream_runs_web_search(&resp_entry),
            "显式支持 openai_responses 的中转站应原生透传 web_search，不改写为 function"
        );

        let mut url_entry = entry("api", "custom", "anthropic", Some("https://anth.example.com"));
        url_entry.supported_protocols = vec!["anthropic".into(), "openai".into()];
        url_entry.protocol_urls.insert("openai".into(), "https://api.openai.com/v1".into());
        assert!(
            upstream_runs_web_search(&url_entry),
            "多协议条目在 openai 协议覆盖地址指向 api.openai.com 时应原生执行 web_search"
        );
    }
}
