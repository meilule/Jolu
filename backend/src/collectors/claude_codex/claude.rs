use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use serde::de::{Deserialize, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize as DeriveDeserialize, Serialize};
use crate::db::RequestRecord;
use super::{iso_to_millis, OptApiBlockIndex, OptBool, OptI64, OptObj, OptStr, KeyPresent, SessionFileState, SOURCE_LOCAL};

/// Claude Code 的 ai-title；Codex 标题从独立的 session_index.jsonl 同步。
pub(crate) struct TitleHit {
    pub(crate) platform: &'static str,
    pub(crate) session_id: String,
    pub(crate) title: String,
}

#[derive(Default, DeriveDeserialize)]
#[serde(default)]
pub(crate) struct ClaudeCacheCreation {
    pub(crate) ephemeral_5m_input_tokens: OptI64,
    pub(crate) ephemeral_1h_input_tokens: OptI64,
}

#[derive(Default, DeriveDeserialize)]
#[serde(default)]
pub(crate) struct ClaudeUsage {
    pub(crate) input_tokens: OptI64,
    pub(crate) output_tokens: OptI64,
    pub(crate) cache_creation_input_tokens: OptI64,
    pub(crate) cache_read_input_tokens: OptI64,
    pub(crate) cache_creation: OptObj<ClaudeCacheCreation>,
}

/// 仅提取生命周期判定所需的三个布尔信号，跳过大型工具输出与正文文本而不堆分配。
#[derive(Default, Clone, Copy)]
pub(crate) struct ClaudeContentSummary {
    pub(crate) interrupted: bool,
    pub(crate) has_tool_result: bool,
    pub(crate) has_tool_use: bool,
}

fn is_interrupted_text(s: &str) -> bool {
    matches!(
        s.trim(),
        "[Request interrupted by user]" | "[Request interrupted by user for tool use]"
    )
}

#[derive(Default, DeriveDeserialize)]
#[serde(default)]
struct ClaudeContentPart<'a> {
    #[serde(rename = "type", borrow)]
    kind: OptStr<'a>,
    #[serde(borrow)]
    text: OptStr<'a>,
    #[serde(borrow)]
    content: OptStr<'a>,
}

impl<'de> Deserialize<'de> for ClaudeContentSummary {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = ClaudeContentSummary;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("claude message content string or block array")
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(ClaudeContentSummary {
                    interrupted: is_interrupted_text(v),
                    ..Default::default()
                })
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut out = ClaudeContentSummary::default();
                while let Some(part) = seq.next_element::<OptObj<ClaudeContentPart<'_>>>()? {
                    let Some(part) = part.0 else { continue };
                    match part.kind.as_deref() {
                        Some("text") => {
                            if part.text.as_deref().is_some_and(is_interrupted_text) {
                                out.interrupted = true;
                            }
                        }
                        Some("tool_result") => {
                            out.has_tool_result = true;
                            if part.content.as_deref().is_some_and(is_interrupted_text) {
                                out.interrupted = true;
                            }
                        }
                        Some("tool_use" | "server_tool_use" | "mcp_tool_use") => {
                            out.has_tool_use = true;
                        }
                        _ => {}
                    }
                }
                Ok(out)
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> { Ok(Default::default()) }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> { Ok(Default::default()) }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> { Ok(Default::default()) }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> { Ok(Default::default()) }
            fn visit_unit<E>(self) -> Result<Self::Value, E> { Ok(Default::default()) }
            fn visit_none<E>(self) -> Result<Self::Value, E> { Ok(Default::default()) }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(Default::default())
            }
        }
        deserializer.deserialize_any(V)
    }
}

#[derive(Default, DeriveDeserialize)]
#[serde(default)]
pub(crate) struct ClaudeMessage<'a> {
    #[serde(borrow)]
    pub(crate) id: OptStr<'a>,
    #[serde(borrow)]
    pub(crate) model: OptStr<'a>,
    #[serde(borrow)]
    pub(crate) stop_reason: OptStr<'a>,
    pub(crate) usage: OptObj<ClaudeUsage>,
    pub(crate) content: ClaudeContentSummary,
}

#[derive(Default, DeriveDeserialize)]
#[serde(default)]
pub(crate) struct ClaudeLine<'a> {
    #[serde(rename = "type", borrow)]
    pub(crate) kind: OptStr<'a>,
    #[serde(borrow)]
    pub(crate) subtype: OptStr<'a>,
    #[serde(rename = "sessionId", borrow)]
    pub(crate) session_id: OptStr<'a>,
    #[serde(rename = "aiTitle", borrow)]
    pub(crate) ai_title: OptStr<'a>,
    #[serde(borrow)]
    pub(crate) timestamp: OptStr<'a>,
    #[serde(borrow)]
    pub(crate) effort: OptStr<'a>,
    #[serde(borrow)]
    pub(crate) uuid: OptStr<'a>,
    #[serde(rename = "parentUuid", borrow)]
    pub(crate) parent_uuid: OptStr<'a>,
    #[serde(rename = "apiBlockIndex")]
    pub(crate) api_block_index: OptApiBlockIndex,
    #[serde(rename = "isSidechain")]
    pub(crate) is_sidechain: OptBool,
    #[serde(rename = "isMeta")]
    pub(crate) is_meta: OptBool,
    #[serde(rename = "isApiErrorMessage")]
    pub(crate) is_api_error_message: OptBool,
    #[serde(rename = "toolUseResult")]
    pub(crate) has_tool_use_result: KeyPresent,
    #[serde(rename = "sourceToolAssistantUUID")]
    pub(crate) has_source_tool_assistant_uuid: KeyPresent,
    #[serde(borrow)]
    pub(crate) message: OptObj<ClaudeMessage<'a>>,
}

pub(crate) fn parse_claude_title(line: &ClaudeLine<'_>) -> Option<TitleHit> {
    if line.kind.as_deref()? != "ai-title" {
        return None;
    }
    Some(TitleHit {
        platform: "claude",
        session_id: line.session_id.as_deref()?.to_string(),
        title: line.ai_title.as_deref()?.trim().to_string(),
    })
}

pub(crate) fn claude_projects_dir(home: &Path) -> PathBuf {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".claude"))
        .join("projects")
}

/// NULL，界面显示「—」，不伪造。
pub(crate) fn parse_claude_line(line: &ClaudeLine<'_>) -> Option<RequestRecord> {
    if line.kind.as_deref()? != "assistant" {
        return None;
    }
    let msg = line.message.0.as_ref()?;
    let usage = msg.usage.0.as_ref()?;
    let dedup_key = msg.id.as_deref()?.to_string();
    let ts = iso_to_millis(line.timestamp.as_deref()?)?;

    let input = usage.input_tokens.0;
    let output = usage.output_tokens.0;
    let cache_write = usage.cache_creation_input_tokens.0.or_else(|| {
        let cc = usage.cache_creation.0.as_ref()?;
        let e5m = cc.ephemeral_5m_input_tokens.0.filter(|&v| v >= 0);
        let e1h = cc.ephemeral_1h_input_tokens.0.filter(|&v| v >= 0);
        match (e5m, e1h) {
            (Some(a), Some(b)) => a.checked_add(b),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    });
    let cache_read = usage.cache_read_input_tokens.0;
    let model = msg.model.as_deref().map(String::from);

    // Claude Code 在权限拒绝、本地报错或合成响应时会写出 model="<synthetic>" 且四项 token 全 0 的占位行；
    // 跳过它避免虚增调用次数与制造虚假「<synthetic> 未计价」告警。
    if model.as_deref() == Some("<synthetic>")
        && [input, output, cache_write, cache_read]
            .iter()
            .all(|v| v.unwrap_or(0) == 0)
    {
        return None;
    }

    // Claude 的 input_tokens 不含缓存部分（缓存单列）；第三方兼容端点可能不上报 cache_*，
    // 缺失的缓存字段保持 None（cache_*_known = 0，不伪造为 0），total 按已知项相加。
    let total = input
        .zip(output)
        .map(|(input, output)| input + output + cache_write.unwrap_or(0) + cache_read.unwrap_or(0));

    Some(RequestRecord {
        platform: "claude".into(),
        source: SOURCE_LOCAL.into(),
        dedup_key,
        session_id: line.session_id.as_deref().map(String::from),
        ts,
        model,
        input_tokens: input,
        output_tokens: output,
        cache_read_tokens: cache_read,
        cache_write_tokens: cache_write,
        total_tokens: total,
        // 思考强度就在同一条 assistant 行上，与 usage 同源，无需跨行继承
        effort: line.effort.as_deref().map(String::from),
    })
}

pub(crate) fn parse_claude_cache_write_1h(line: &ClaudeLine<'_>) -> Option<i64> {
    if line.kind.as_deref()? != "assistant" {
        return None;
    }
    line.message
        .0
        .as_ref()?
        .usage
        .0
        .as_ref()?
        .cache_creation
        .0
        .as_ref()?
        .ephemeral_1h_input_tokens
        .0
        .filter(|&tokens| tokens > 0)
}

/// 测试用：按原始日志行驱动生命周期解析。
#[cfg(test)]
pub(crate) fn apply_claude_file_state(state: &mut SessionFileState, line: &str) {
    if let Ok(parsed) = serde_json::from_str::<ClaudeLine<'_>>(line) {
        apply_claude_line(state, &parsed);
    }
}

pub(crate) fn apply_claude_line(state: &mut SessionFileState, line: &ClaudeLine<'_>) {
    if line.is_sidechain.0 == Some(true) { return; }
    let Some(id) = line.session_id.as_deref() else { return };
    let Some(ts) = line.timestamp.as_deref().and_then(iso_to_millis) else { return };
    if state.updated_at_ms.is_some_and(|old| ts < old) { return; }
    state.session_id = Some(id.into());
    state.updated_at_ms = Some(ts);
    let kind = line.kind.as_deref();
    let msg = line.message.0.as_ref();
    let content = msg.map(|m| m.content).unwrap_or_default();
    let interrupted = content.interrupted;
    let tool_result = line.has_tool_use_result.0
        || line.has_source_tool_assistant_uuid.0
        || content.has_tool_result;
    let has_tool_use = content.has_tool_use;
    let stop_reason = msg.and_then(|m| m.stop_reason.as_deref());
    match kind {
        Some("user") if interrupted => {
            state.activity_state = Some("failed".into());
        }
        Some("user") if !tool_result && line.is_meta.0 != Some(true) => {
            if state.activity_state.as_deref() != Some("running") {
                state.activity_state = Some("running".into());
                state.turn_started_ms = Some(ts);
            }
        }
        // Claude Code 2.x 在每次真正发出请求瞬间写入 api-request（含队列出队续跑场景），
        // 无需傻等十几秒后的首条 assistant 落盘即可点亮运行态。
        Some("api-request") => {
            if state.activity_state.as_deref() != Some("running") {
                state.activity_state = Some("running".into());
                state.turn_started_ms = Some(ts);
            }
        }
        // 重试耗尽或不可重试时 CLI 写出的合成错误记录（isApiErrorMessage）是本轮
        // 最终失败的唯一终止信号；期间 source=request_retry 的 system 记录只是自动
        // 重试，不算结束。缺了这一臂，报错的会话会永远停留在 running 一直计时。
        Some("assistant") if line.is_api_error_message.0 == Some(true) => {
            state.activity_state = Some("failed".into());
        }
        // 只要消息携带 tool_use 块或明确 stop_reason=tool_use，接下来必然进入工具/命令执行期
        // （部分第三方网关把带 tool_calls 的响应仍映射成 stop_reason=end_turn，绝不能据此误判结束）。
        Some("assistant") if has_tool_use || stop_reason == Some("tool_use") => {
            if state.activity_state.as_deref() != Some("running") {
                state.turn_started_ms = Some(ts);
            }
            state.activity_state = Some("running".into());
        }
        Some("assistant") if matches!(stop_reason, Some("end_turn" | "stop_sequence" | "max_tokens")) => {
            state.activity_state = Some("done".into());
        }
        Some("system") if line.subtype.as_deref() == Some("turn_duration") => {
            state.activity_state = Some("done".into());
        }
        _ => {}
    }
}

pub(crate) const CLAUDE_CHAIN_SEED_BYTES: i64 = 256 * 1024;
pub(crate) const MAX_CHAIN_HOPS: usize = 32;

pub(crate) struct ClaudeChainNode {
    pub(crate) parent: Option<String>,
    pub(crate) ts_ms: Option<i64>,
    pub(crate) is_attachment: bool,
}

#[derive(Default)]
pub(crate) struct ClaudeChain {
    pub(crate) nodes: HashMap<String, ClaudeChainNode>,
    pub(crate) order: Vec<String>,
}

pub(crate) struct ClaudeMsgTiming {
    pub(crate) first_parent: Option<String>,
    pub(crate) starts_at_first_block: bool,
    pub(crate) end_ms: Option<i64>,
    pub(crate) completed: bool,
}

#[derive(Debug, Clone, Serialize, DeriveDeserialize)]
pub(crate) struct ClaudeChainEntry {
    pub(crate) uuid: String,
    pub(crate) parent: Option<String>,
    pub(crate) ts_ms: Option<i64>,
    pub(crate) is_attachment: bool,
}

#[derive(Debug, Clone, Serialize, DeriveDeserialize)]
pub(crate) struct ClaudePendingTiming {
    pub(crate) msg_id: String,
    pub(crate) first_parent: Option<String>,
    pub(crate) starts_at_first_block: bool,
    pub(crate) end_ms: Option<i64>,
}

/// 持久化到 `scan_state.parser_extra` 的 32 跳尾部父链与未完成消息耗时快照。
/// 追加写入时直接从位点恢复，避免每次向后回读 256 KB。
#[derive(Debug, Default, Clone, Serialize, DeriveDeserialize)]
pub(crate) struct ClaudeScanExtra {
    pub(crate) chain: Vec<ClaudeChainEntry>,
    #[serde(default)]
    pub(crate) pending_timings: Vec<ClaudePendingTiming>,
}

impl ClaudeChain {
    pub(crate) fn insert(&mut self, uuid: String, node: ClaudeChainNode) {
        if !self.nodes.contains_key(&uuid) {
            self.order.push(uuid.clone());
        }
        self.nodes.insert(uuid, node);
    }

    pub(crate) fn restore(&mut self, extra: &ClaudeScanExtra, timings: &mut HashMap<String, ClaudeMsgTiming>) {
        for entry in &extra.chain {
            self.insert(
                entry.uuid.clone(),
                ClaudeChainNode {
                    parent: entry.parent.clone(),
                    ts_ms: entry.ts_ms,
                    is_attachment: entry.is_attachment,
                },
            );
        }
        for pending in &extra.pending_timings {
            timings.entry(pending.msg_id.clone()).or_insert_with(|| ClaudeMsgTiming {
                first_parent: pending.first_parent.clone(),
                starts_at_first_block: pending.starts_at_first_block,
                end_ms: pending.end_ms,
                completed: false,
            });
        }
    }

    /// 提取尾部 32 跳可达父链与未完成消息耗时。
    pub(crate) fn snapshot_tail(&self, timings: &HashMap<String, ClaudeMsgTiming>) -> ClaudeScanExtra {
        let mut keep = HashSet::new();
        let mut mark_ancestors = |start: Option<&str>| {
            let mut cursor = start;
            for _ in 0..MAX_CHAIN_HOPS {
                let Some(id) = cursor else { break };
                if !keep.insert(id.to_string()) {
                    break;
                }
                cursor = self.nodes.get(id).and_then(|n| n.parent.as_deref());
            }
        };

        mark_ancestors(self.order.last().map(String::as_str));
        let mut pending_timings = Vec::new();
        for (msg_id, timing) in timings {
            if !timing.completed {
                mark_ancestors(timing.first_parent.as_deref());
                pending_timings.push(ClaudePendingTiming {
                    msg_id: msg_id.clone(),
                    first_parent: timing.first_parent.clone(),
                    starts_at_first_block: timing.starts_at_first_block,
                    end_ms: timing.end_ms,
                });
            }
        }
        // 保留尾部最近的节点，覆盖末行孤立（无 parentUuid）而下一行指向前序消息的情况
        let tail_start = self.order.len().saturating_sub(MAX_CHAIN_HOPS);
        for uuid in &self.order[tail_start..] {
            keep.insert(uuid.clone());
        }

        let mut chain = Vec::with_capacity(keep.len());
        for uuid in &self.order {
            if keep.remove(uuid) {
                if let Some(node) = self.nodes.get(uuid) {
                    chain.push(ClaudeChainEntry {
                        uuid: uuid.clone(),
                        parent: node.parent.clone(),
                        ts_ms: node.ts_ms,
                        is_attachment: node.is_attachment,
                    });
                }
            }
        }
        ClaudeScanExtra { chain, pending_timings }
    }
}

pub(crate) fn record_claude_timing_line(
    line: &ClaudeLine<'_>,
    chain: &mut ClaudeChain,
    timings: &mut HashMap<String, ClaudeMsgTiming>,
) {
    let ts_ms = line.timestamp.as_deref().and_then(iso_to_millis);
    if let Some(uuid) = line.uuid.as_deref() {
        chain.insert(
            uuid.to_string(),
            ClaudeChainNode {
                parent: line.parent_uuid.as_deref().map(String::from),
                ts_ms,
                is_attachment: line.kind.as_deref() == Some("attachment"),
            },
        );
    }
    if line.kind.as_deref() != Some("assistant") {
        return;
    }
    let Some(msg) = line.message.0.as_ref() else { return };
    let Some(msg_id) = msg.id.as_deref() else { return };
    let entry = timings.entry(msg_id.to_string()).or_insert_with(|| ClaudeMsgTiming {
        first_parent: line.parent_uuid.as_deref().map(String::from),
        starts_at_first_block: line.api_block_index.0.is_none_or(|idx| idx == Some(0)),
        end_ms: None,
        completed: false,
    });
    if let Some(ts) = ts_ms {
        entry.end_ms = Some(entry.end_ms.map_or(ts, |old| old.max(ts)));
    }
    if msg.stop_reason.as_deref().is_some() {
        entry.completed = true;
    }
}

pub(crate) fn resolve_claude_start_ms(chain: &ClaudeChain, first_parent: Option<&str>) -> Option<i64> {
    let mut cursor = first_parent?;
    for _ in 0..MAX_CHAIN_HOPS {
        let node = chain.nodes.get(cursor)?;
        if !node.is_attachment {
            return node.ts_ms;
        }
        cursor = node.parent.as_deref()?;
    }
    None
}

pub(crate) fn seed_claude_chain(
    file: &mut std::fs::File,
    offset: i64,
    chain: &mut ClaudeChain,
    timings: &mut HashMap<String, ClaudeMsgTiming>,
) {
    let len = offset.clamp(0, CLAUDE_CHAIN_SEED_BYTES);
    if len == 0 {
        return;
    }
    let mut buf = vec![0u8; len as usize];
    let ok = file
        .seek(SeekFrom::Start((offset - len) as u64))
        .and_then(|_| file.read_exact(&mut buf))
        .is_ok();
    let _ = file.seek(SeekFrom::Start(offset as u64));
    if !ok {
        return;
    }
    let mut lines = buf.split(|b| *b == b'\n');
    if offset > len {
        lines.next();
    }
    for line in lines {
        let raw = line.strip_suffix(b"\r").unwrap_or(line);
        let Ok(text) = std::str::from_utf8(raw) else { continue };
        if text.trim().is_empty() { continue; }
        if let Ok(parsed) = serde_json::from_str::<ClaudeLine<'_>>(text) {
            record_claude_timing_line(&parsed, chain, timings);
        }
    }
}
