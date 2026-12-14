use serde::Deserialize;
use crate::db::RequestRecord;
use super::{iso_to_millis, OptI64, OptObj, OptStr, SessionFileState, SOURCE_LOCAL};

/// Codex：`~/.codex/sessions/<y>/<m>/<d>/rollout-*.jsonl`
///
/// `token_usage_record` 行的 payload：
///   - `usage`              每次响应的**增量**（我们要的）
///   - `turn_token_usage` / `thread_token_usage`  **累计值**，不能直接求和
///   - `response_id`        去重键
///
/// model 不在该行上，需沿用文件中最近一条 `turn_context` 的 payload.model。
#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct CodexSettings<'a> {
    #[serde(borrow)]
    pub(crate) reasoning_effort: OptStr<'a>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct CodexCollabMode<'a> {
    #[serde(borrow)]
    pub(crate) settings: OptObj<CodexSettings<'a>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct CodexThreadSettings<'a> {
    #[serde(borrow)]
    pub(crate) reasoning_effort: OptStr<'a>,
    #[serde(borrow)]
    pub(crate) collaboration_mode: OptObj<CodexCollabMode<'a>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct CodexUsage {
    pub(crate) input_tokens: OptI64,
    pub(crate) output_tokens: OptI64,
    pub(crate) cached_input_tokens: OptI64,
    pub(crate) cache_write_input_tokens: OptI64,
    pub(crate) total_tokens: OptI64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct CodexTokenCountInfo {
    pub(crate) total_token_usage: OptObj<CodexUsage>,
    pub(crate) last_token_usage: OptObj<CodexUsage>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct CodexPayload<'a> {
    #[serde(borrow)]
    pub(crate) id: OptStr<'a>,
    #[serde(rename = "type", borrow)]
    pub(crate) kind: OptStr<'a>,
    #[serde(borrow)]
    pub(crate) model: OptStr<'a>,
    #[serde(borrow)]
    pub(crate) phase: OptStr<'a>,
    #[serde(borrow)]
    pub(crate) role: OptStr<'a>,
    #[serde(borrow)]
    pub(crate) response_id: OptStr<'a>,
    #[serde(borrow)]
    pub(crate) session_id: OptStr<'a>,
    pub(crate) usage: OptObj<CodexUsage>,
    pub(crate) info: OptObj<CodexTokenCountInfo>,
    #[serde(borrow)]
    pub(crate) thread_settings: OptObj<CodexThreadSettings<'a>>,
    #[serde(borrow)]
    pub(crate) collaboration_mode: OptObj<CodexCollabMode<'a>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct CodexLine<'a> {
    #[serde(rename = "type", borrow)]
    pub(crate) kind: OptStr<'a>,
    #[serde(borrow)]
    pub(crate) timestamp: OptStr<'a>,
    #[serde(borrow)]
    pub(crate) payload: OptObj<CodexPayload<'a>>,
}

pub(crate) fn parse_codex_line(
    line: &CodexLine<'_>,
    current_model: &mut Option<String>,
    current_effort: &mut Option<String>,
) -> Option<RequestRecord> {
    let ty = line.kind.as_deref()?;

    if ty == "turn_context" {
        let payload = line.payload.0.as_ref();
        if let Some(m) = payload.and_then(|p| p.model.as_deref()) {
            *current_model = Some(m.to_string());
        }
        // 思考强度同样只在 turn_context 上，按会话继承到后续的用量行。
        // 实测存在三种嵌套位置，按由内到外的顺序回退；都没有就保持上一轮的值。
        if let Some(p) = payload {
            if let Some(e) = p
                .thread_settings
                .0
                .as_ref()
                .and_then(|ts| ts.reasoning_effort.as_deref())
                .or_else(|| {
                    p.thread_settings
                        .0
                        .as_ref()
                        .and_then(|ts| ts.collaboration_mode.0.as_ref())
                        .and_then(|cm| cm.settings.0.as_ref())
                        .and_then(|s| s.reasoning_effort.as_deref())
                })
                .or_else(|| {
                    p.collaboration_mode
                        .0
                        .as_ref()
                        .and_then(|cm| cm.settings.0.as_ref())
                        .and_then(|s| s.reasoning_effort.as_deref())
                })
            {
                *current_effort = Some(e.to_string());
            }
        }
        return None;
    }
    if ty != "token_usage_record" {
        return None;
    }

    let payload = line.payload.0.as_ref()?;
    let dedup_key = payload.response_id.as_deref()?.to_string();
    let ts = iso_to_millis(line.timestamp.as_deref()?)?;
    // 取增量而非累计
    let usage = payload.usage.0.as_ref()?;

    let input = usage.input_tokens.0;
    let output = usage.output_tokens.0;
    let cached = usage.cached_input_tokens.0;
    let cache_write = usage.cache_write_input_tokens.0;

    // Codex 提供语义明确的 total_tokens，且其 input_tokens 已含 cached 部分，
    // 因此直接采用来源总值，不再把缓存累加一次（§7.5）。
    let total = usage
        .total_tokens
        .0
        .or_else(|| input.zip(output).map(|(input, output)| input + output));

    Some(RequestRecord {
        platform: "codex".into(),
        source: SOURCE_LOCAL.into(),
        dedup_key,
        session_id: payload.session_id.as_deref().map(String::from),
        ts,
        model: current_model.clone(),
        input_tokens: input,
        output_tokens: output,
        cache_read_tokens: cached,
        cache_write_tokens: cache_write,
        total_tokens: total,
        effort: current_effort.clone(),
    })
}

/// 同一 rollout 文件的 `event_msg (token_count)` 增量解析恢复状态（写入 `scan_state.parser_extra`）。
#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct CodexTokenCountState {
    pub has_usage_records: bool,
    pub emitted_fallback: bool,
    /// `[input_tokens, cached_input_tokens, output_tokens, total_tokens]`
    pub prev_total: Option<[i64; 4]>,
    #[serde(default)]
    pub prev_cache_write: Option<i64>,
}

struct TcUsage {
    input: i64,
    cached: Option<i64>,
    cache_write: Option<i64>,
    output: i64,
    total: Option<i64>,
}

fn read_tc_usage(u: &CodexUsage) -> Option<TcUsage> {
    let input = u.input_tokens.0.filter(|v| *v >= 0)?;
    let output = u.output_tokens.0.filter(|v| *v >= 0)?;
    let cached = u.cached_input_tokens.0.filter(|v| *v >= 0);
    let cache_write = u.cache_write_input_tokens.0.filter(|v| *v >= 0);
    let total = u.total_tokens.0.filter(|v| *v >= 0);
    Some(TcUsage { input, cached, cache_write, output, total })
}

/// 兜底解析老版本 / 仅发 `event_msg (payload.type == "token_count")` 的 Codex 会话行。
/// 若同一文件已存在逐请求 `token_usage_record`，立即跳过以防双重计数。
pub(crate) fn parse_codex_token_count(
    line: &CodexLine<'_>,
    state: &mut CodexTokenCountState,
    file_stem: &str,
    session_id: Option<&str>,
    current_model: &Option<String>,
    current_effort: &Option<String>,
) -> Option<RequestRecord> {
    if state.has_usage_records {
        return None;
    }
    if line.kind.as_deref()? != "event_msg" {
        return None;
    }
    let payload = line.payload.0.as_ref()?;
    if payload.kind.as_deref()? != "token_count" {
        return None;
    }
    let info = payload.info.0.as_ref()?;
    let ts = iso_to_millis(line.timestamp.as_deref()?)?;

    let tot = info.total_token_usage.0.as_ref().and_then(read_tc_usage);
    let last = info.last_token_usage.0.as_ref().and_then(read_tc_usage);

    let (d_in, d_cached, d_cache_write, d_out, d_total) = if let Some(t) = tot {
        let cur = [t.input, t.cached.unwrap_or(0), t.output, t.total.unwrap_or(t.input + t.output)];
        if state.prev_total == Some(cur) && state.prev_cache_write == t.cache_write {
            return None;
        }
        let prev = state.prev_total;
        let prev_cw = state.prev_cache_write;
        state.prev_total = Some(cur);
        if let Some(p) = prev.filter(|p| cur[0] >= p[0] && cur[1] >= p[1] && cur[2] >= p[2] && cur[3] >= p[3]) {
            state.prev_cache_write = t.cache_write.or(prev_cw);
            let di = cur[0] - p[0];
            let dc = t.cached.map(|_| cur[1] - p[1]);
            let dcw = match (t.cache_write, prev_cw) {
                (Some(cw), Some(pcw)) if cw >= pcw => Some(cw - pcw),
                (Some(cw), None) => last.as_ref().and_then(|l| l.cache_write).or(Some(cw)),
                _ => last.as_ref().and_then(|l| l.cache_write),
            };
            let do_ = cur[2] - p[2];
            let dt = t.total.map(|_| cur[3] - p[3]).unwrap_or(di + do_);
            (di, dc, dcw, do_, Some(dt))
        } else {
            state.prev_cache_write = t.cache_write;
            if let Some(l) = last {
                (l.input, l.cached, l.cache_write, l.output, Some(l.total.unwrap_or(l.input + l.output)))
            } else {
                (t.input, t.cached, t.cache_write, t.output, Some(t.total.unwrap_or(t.input + t.output)))
            }
        }
    } else if let Some(l) = last {
        (l.input, l.cached, l.cache_write, l.output, Some(l.total.unwrap_or(l.input + l.output)))
    } else {
        return None;
    };

    if d_in == 0 && d_out == 0 && d_cached.unwrap_or(0) == 0 && d_cache_write.unwrap_or(0) == 0 {
        return None;
    }

    let sid = session_id.filter(|s| !s.is_empty()).unwrap_or(file_stem);
    let dedup_key = match state.prev_total {
        Some(c) => format!("codex-tc:{sid}:{ts}:{}:{}", c[0], c[2]),
        None => format!("codex-tc:{sid}:{ts}:{d_in}:{d_out}"),
    };

    Some(RequestRecord {
        platform: "codex".into(),
        source: SOURCE_LOCAL.into(),
        dedup_key,
        session_id: session_id.map(str::to_string),
        ts,
        model: current_model.clone(),
        input_tokens: Some(d_in),
        output_tokens: Some(d_out),
        cache_read_tokens: d_cached,
        cache_write_tokens: d_cache_write,
        total_tokens: d_total,
        effort: current_effort.clone(),
    })
}

#[cfg(test)]
pub(crate) fn parse_codex_file_state<I, S>(lines: I) -> SessionFileState
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut state = SessionFileState::default();
    for line in lines {
        if let Ok(parsed) = serde_json::from_str::<CodexLine<'_>>(line.as_ref()) {
            apply_codex_file_state(&mut state, &parsed);
        }
    }
    state
}

pub(crate) fn apply_codex_file_state(state: &mut SessionFileState, line: &CodexLine<'_>) {
    let Some(kind) = line.kind.as_deref() else { return };
    let payload = line.payload.0.as_ref();

    let line_ts = line.timestamp.as_deref().and_then(iso_to_millis);
    if let Some(ts) = line_ts {
        state.updated_at_ms = Some(state.updated_at_ms.map_or(ts, |old| old.max(ts)));
    }
    if kind == "session_meta" {
        if let Some(session_id) = payload.and_then(|p| p.id.as_deref()) {
            state.session_id = Some(session_id.to_string());
        }
    }
    if kind == "turn_context" {
        if let Some(model) = payload.and_then(|p| p.model.as_deref()) {
            state.model = Some(model.to_string());
        }
    }
    if kind == "token_usage_record" && state.session_id.is_none() {
        state.session_id = payload
            .and_then(|p| p.session_id.as_deref())
            .map(String::from);
    }

    let event = payload.and_then(|p| p.kind.as_deref());
    let phase = payload.and_then(|p| p.phase.as_deref());
    match event {
        Some("task_started") => {
            state.activity_state = Some("running".into());
            state.turn_started_ms = line_ts;
        }
        Some("user_message") => {
            if state.activity_state.as_deref() != Some("running") {
                state.activity_state = Some("running".into());
                state.turn_started_ms = line_ts;
            }
        }
        Some(
            "function_call"
            | "custom_tool_call"
            | "local_shell_call"
            | "web_search_call"
            | "exec_command_begin"
            | "mcp_tool_call_begin",
        ) => {
            if state.activity_state.as_deref() != Some("running") {
                state.turn_started_ms = state.turn_started_ms.or(line_ts);
            }
            state.activity_state = Some("running".into());
        }
        Some("task_complete") => state.activity_state = Some("done".into()),
        Some("turn_aborted") => state.activity_state = Some("failed".into()),
        Some("agent_message") if phase == Some("final_answer") => {
            state.activity_state = Some("done".into());
        }
        _ if kind == "response_item" && event == Some("message") && phase == Some("final_answer") => {
            state.activity_state = Some("done".into());
        }
        _ => {}
    }
}

pub(crate) fn is_codex_boundary(line: &CodexLine<'_>) -> bool {
    let ty = line.kind.as_deref();
    let payload = line.payload.0.as_ref();
    let payload_ty = payload.and_then(|p| p.kind.as_deref());
    matches!(ty, Some("turn_context"))
        || matches!(
            payload_ty,
            Some("user_message" | "task_started" | "function_call_output" | "custom_tool_call_output")
        )
        || (ty == Some("response_item")
            && payload_ty == Some("message")
            && payload.and_then(|p| p.role.as_deref()) == Some("user"))
}
