//! 协议感知 JSON 脱敏：
//! - 保护协议字段（`kept`）、ID 键（`is_id_key`）、媒体 `data:` URI；
//! - 工具/Schema 定义区（`defs`）只脱敏 `description`；
//! - 工具调用参数（`tool_use.input` / `functionCall.args`）解除键名豁免；
//! - 嵌套 JSON 字符串参数（`arguments` / `partial_json` / arguments `delta`）做转义感知保护；
//! - 带签名思考块（`thinking`/`reasoning`/`thoughtSignature`）两阶段处理，只回填已脱敏值与已知密钥，不破坏厂商签名。

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::config::{Action, MaskConfig};
use super::custom::{
    collect_custom_rule_spans, collect_word_spans, Span, BY_KNOWN, BY_RULE, BY_WORD, BY_YOURS,
};
use super::known::collect_sent_known_spans;
use super::personal::collect_personal_spans;
use super::records::{head_chars, preview, tail_chars, Hit, Report, CONTEXT_CHARS, REPORT_HITS_MAX};
use super::rules::{apply_false_positive_filters, collect_secret_spans, floor_boundary};
use super::shape::existing_shape_ranges;
use super::store::{BlockCacheKey, CachedBlock, MaskStore, BLOCK_CACHE_MIN_BYTES};

const KEPT_KEYS: [&str; 31] = [
    "signature",
    "encrypted_content",
    "data",
    "thoughtSignature",
    "thought_signature",
    "media_type",
    "mime_type",
    "mimeType",
    "url",
    "image_url",
    "file_id",
    "model",
    "id",
    "tool_use_id",
    "call_id",
    "item_id",
    "type",
    "role",
    "name",
    "namespace",
    "server_label",
    "server_name",
    "previous_response_id",
    "prompt_cache_key",
    "reasoning_effort",
    "effort",
    "stop_reason",
    "finish_reason",
    "status",
    "object",
    "event",
];

const DEF_TOP_KEYS: [&str; 16] = [
    "tools",
    "tool_choice",
    "functions",
    "function_call",
    "toolConfig",
    "tool_config",
    "response_format",
    "text",
    "reasoning",
    "include",
    "output_format",
    "output_config",
    "generationConfig",
    "generation_config",
    "stream_options",
    "client_metadata",
];

fn is_id_key(key: &str) -> bool {
    key == "id"
        || key == "ids"
        || key.ends_with("_id")
        || key.ends_with("_ids")
        || key.ends_with("Id")
        || key.ends_with("Ids")
}

pub(crate) fn is_kept_key(key: &str) -> bool {
    KEPT_KEYS.contains(&key) || is_id_key(key)
}

/// 嵌套 JSON 字符串字段（工具调用参数），需要做转义视图识别与反转义存表。
pub(crate) fn is_nested_json_key(key: &str, event_type: &str) -> bool {
    key == "arguments"
        || key == "partial_json"
        || (key == "delta" && event_type.contains("arguments"))
}

/// 判断一个 JSON 对象是否是带厂商签名的密封思考/推理块。
fn is_sealed_block(obj: &serde_json::Map<String, Value>) -> bool {
    let has_nonempty = |k: &str| {
        obj.get(k)
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty())
    };
    if has_nonempty("thoughtSignature") || has_nonempty("thought_signature") {
        return true;
    }
    let ty = obj.get("type").and_then(Value::as_str).unwrap_or("");
    let is_thinking = ty == "thinking" || ty == "reasoning" || ty.starts_with("reasoning.");
    is_thinking && (has_nonempty("signature") || has_nonempty("encrypted_content"))
}

fn is_tool_args_parent(obj: &serde_json::Map<String, Value>, child_key: &str) -> bool {
    if child_key == "input" {
        let ty = obj.get("type").and_then(Value::as_str).unwrap_or("");
        return ty == "tool_use" || ty == "server_tool_use";
    }
    if child_key == "args" {
        return obj.contains_key("name") && obj.get("args").is_some_and(Value::is_object);
    }
    false
}

#[derive(Clone, Copy)]
struct WalkMode {
    in_defs: bool,
    in_args: bool,
    preview_only: bool,
}

/// 两阶段语义 JSON 脱敏：先脱敏普通节点并收集本轮映射，再对带签名思考块做保守回填。
pub(crate) fn mask_json_value(
    store: &MaskStore,
    root: &mut Value,
    cfg: &MaskConfig,
    report: &mut Report,
    preview_only: bool,
) -> Result<(), ()> {
    let mut seen: Vec<(String, String)> = Vec::new();
    let mode = WalkMode { in_defs: false, in_args: false, preview_only };
    walk_phase1(store, root, None, true, mode, cfg, report, &mut seen)?;
    if !seen.is_empty() || cfg.secrets {
        seen.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
        walk_signed_phase2(store, root, None, false, cfg, &seen, report, preview_only)?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn walk_phase1(
    store: &MaskStore,
    val: &mut Value,
    key: Option<&str>,
    is_root: bool,
    mode: WalkMode,
    cfg: &MaskConfig,
    report: &mut Report,
    seen: &mut Vec<(String, String)>,
) -> Result<(), ()> {
    match val {
        Value::String(text) => {
            if text.starts_with("data:") {
                return Ok(());
            }
            if mode.in_defs && key != Some("description") {
                return Ok(());
            }
            if !mode.in_args && key.is_some_and(is_kept_key) {
                return Ok(());
            }
            let escaped = key.is_some_and(|k| is_nested_json_key(k, ""));
            if let Some(masked) = mask_text_internal(
                store,
                text,
                cfg,
                report,
                escaped,
                mode.preview_only,
                Some(seen),
            )? {
                *text = masked;
            }
        }
        Value::Array(items) => {
            for item in items {
                walk_phase1(store, item, None, false, mode, cfg, report, seen)?;
            }
        }
        Value::Object(map) => {
            if is_sealed_block(map) {
                return Ok(());
            }
            let is_tool_search_item = matches!(
                map.get("type").and_then(Value::as_str),
                Some("additional_tools" | "tool_search_output")
            );
            let keys: Vec<String> = map.keys().cloned().collect();
            for k in keys {
                let child_in_args = mode.in_args || is_tool_args_parent(map, &k);
                let child_in_defs = mode.in_defs
                    || (is_root
                        && DEF_TOP_KEYS.contains(&k.as_str())
                        && (k != "text" || map.get(&k).is_some_and(Value::is_object)))
                    || (is_tool_search_item && k == "tools");
                let child_mode = WalkMode {
                    in_defs: child_in_defs,
                    in_args: child_in_args,
                    preview_only: mode.preview_only,
                };
                if let Some(child) = map.get_mut(&k) {
                    walk_phase1(store, child, Some(&k), false, child_mode, cfg, report, seen)?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn walk_signed_phase2(
    store: &MaskStore,
    val: &mut Value,
    key: Option<&str>,
    in_signed: bool,
    cfg: &MaskConfig,
    seen: &[(String, String)],
    report: &mut Report,
    preview_only: bool,
) -> Result<(), ()> {
    match val {
        Value::String(text) if in_signed => {
            if text.starts_with("data:") || key.is_some_and(is_kept_key) {
                return Ok(());
            }
            if let Some(next) = mask_signed_text(store, text, cfg, seen, report, preview_only)? {
                *text = next;
            }
        }
        Value::Array(items) => {
            for item in items {
                walk_signed_phase2(store, item, None, in_signed, cfg, seen, report, preview_only)?;
            }
        }
        Value::Object(map) => {
            let sealed = in_signed || is_sealed_block(map);
            let keys: Vec<String> = map.keys().cloned().collect();
            for k in keys {
                if let Some(child) = map.get_mut(&k) {
                    walk_signed_phase2(
                        store,
                        child,
                        Some(&k),
                        sealed,
                        cfg,
                        seen,
                        report,
                        preview_only,
                    )?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// 带签名思考块内只替换：1) 本轮已脱敏过的值 `seen`；2) 历史已知**密钥**（绝不替换个人数据）。
fn mask_signed_text(
    store: &MaskStore,
    text: &str,
    cfg: &MaskConfig,
    seen: &[(String, String)],
    report: &mut Report,
    preview_only: bool,
) -> Result<Option<String>, ()> {
    let mut out = text.to_string();
    let mut changed = false;
    for (orig, ph) in seen {
        if !orig.is_empty() && out.contains(orig.as_str()) {
            let count = out.matches(orig.as_str()).count();
            out = out.replace(orig.as_str(), ph);
            report.masked += count;
            changed = true;
        }
    }
    if cfg.secrets {
        let mut known_spans = Vec::new();
        collect_sent_known_spans(&out, store, cfg, true, !preview_only, &mut known_spans);
        if !known_spans.is_empty() {
            if let Some(replaced) = apply_spans(store, &out, known_spans, cfg, report, false, preview_only, None)? {
                out = replaced;
                changed = true;
            }
        }
    }
    Ok(changed.then_some(out))
}

/* ───────────────────── 嵌套 JSON 字符串转义视图（arguments / partial_json） ───────────────────── */

/// 构造与 `raw` 等长的反转义视图及所有转义序列字节区间 `(start, end)`，防止 `\n@mcp.tool` 等误报或切进转义。
fn unescaped_view(raw: &str) -> (String, Vec<(usize, usize)>) {
    let bytes = raw.as_bytes();
    let mut view = Vec::with_capacity(bytes.len());
    let mut escapes = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            match bytes[i + 1] {
                b'n' => {
                    escapes.push((i, i + 2));
                    view.push(b' ');
                    view.push(b'\n');
                    i += 2;
                }
                b'r' | b't' | b'b' | b'f' => {
                    escapes.push((i, i + 2));
                    view.push(b' ');
                    view.push(b' ');
                    i += 2;
                }
                b'"' => {
                    escapes.push((i, i + 2));
                    view.push(b' ');
                    view.push(b'"');
                    i += 2;
                }
                b'\\' => {
                    escapes.push((i, i + 2));
                    view.push(b' ');
                    view.push(b'\\');
                    i += 2;
                }
                b'/' => {
                    escapes.push((i, i + 2));
                    view.push(b' ');
                    view.push(b'/');
                    i += 2;
                }
                b'u' if i + 6 <= bytes.len()
                    && bytes[i + 2..i + 6].iter().all(|b| b.is_ascii_hexdigit()) =>
                {
                    escapes.push((i, i + 6));
                    view.extend_from_slice(b"      ");
                    i += 6;
                }
                _ => {
                    view.push(bytes[i]);
                    i += 1;
                }
            }
        } else {
            view.push(bytes[i]);
            i += 1;
        }
    }
    let s = String::from_utf8(view).unwrap_or_else(|_| raw.to_string());
    (s, escapes)
}

/// 将命中边界裁剪到任何 JSON 转义序列之外，避免截断 `\n` / `\uXXXX` 破坏合法 JSON。
fn clip_outside_escapes(raw: &str, spans: Vec<Span>, escapes: &[(usize, usize)]) -> Vec<Span> {
    if escapes.is_empty() {
        return spans;
    }
    let bytes = raw.as_bytes();
    let is_ws_esc = |es: usize| {
        matches!(bytes.get(es + 1), Some(b'n' | b'r' | b't' | b'b' | b'f'))
    };
    let mut out = Vec::with_capacity(spans.len());
    for mut span in spans {
        for &(es, ee) in escapes {
            if span.start > es && span.start < ee {
                span.start = ee;
            }
            if span.end > es && span.end < ee {
                span.end = es;
            }
        }
        // 裁掉贴在开头/结尾的空白转义（例如 PEM 行尾 `\n` 紧邻 `-----END`）
        loop {
            let mut moved = false;
            for &(es, ee) in escapes {
                if !is_ws_esc(es) {
                    continue;
                }
                if span.start == es && span.end > ee {
                    span.start = ee;
                    moved = true;
                } else if span.end == ee && span.start < es {
                    span.end = es;
                    moved = true;
                }
            }
            if !moved {
                break;
            }
        }
        if span.end > span.start {
            out.push(span);
        }
    }
    out
}

fn unescape_json_fragment(fragment: &str) -> String {
    if !fragment.contains('\\') {
        return fragment.to_string();
    }
    let wrapped = format!("\"{fragment}\"");
    serde_json::from_str::<String>(&wrapped).unwrap_or_else(|_| fragment.to_string())
}

/* ───────────────────── 单段字符串完整 5 层脱敏管线 ───────────────────── */

fn apply_cached_block(
    cached: CachedBlock,
    report: &mut Report,
    mut seen: Option<&mut Vec<(String, String)>>,
) -> Option<String> {
    report.masked += cached.masked;
    report.warned += cached.warned;
    for kind in cached.blocked {
        if !report.blocked.contains(&kind) {
            report.blocked.push(kind);
        }
    }
    for hit in cached.hits {
        if report.hits.len() >= REPORT_HITS_MAX {
            break;
        }
        report.hits.push(hit);
    }
    if let Some(ref mut seen_list) = seen {
        seen_list.extend(cached.seen);
    }
    cached.masked_text
}

fn block_text_hash(text: &str) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(text.as_bytes());
    let mut out = [0u8; 32];
    out.copy_from_slice(&h.finalize());
    out
}

/// 对单段文本跑完 5 层发现（自定义词 → 自定义规则 → 内置规则 → 已脱敏记忆层）并应用策略。
pub(crate) fn mask_text_internal(
    store: &MaskStore,
    text: &str,
    cfg: &MaskConfig,
    report: &mut Report,
    escaped: bool,
    preview_only: bool,
    seen: Option<&mut Vec<(String, String)>>,
) -> Result<Option<String>, ()> {
    mask_text_with_freeze(store, text, cfg, report, escaped, preview_only, !preview_only, seen)
}

/// 同 [`mask_text_internal`]，允许显式控制 Prompt Cache `freeze`：
/// 当 `freeze && !preview_only && text.len() >= 512` 时走有界 LRU 缓存。
pub(crate) fn mask_text_with_freeze(
    store: &MaskStore,
    text: &str,
    cfg: &MaskConfig,
    report: &mut Report,
    escaped: bool,
    preview_only: bool,
    freeze: bool,
    mut seen: Option<&mut Vec<(String, String)>>,
) -> Result<Option<String>, ()> {
    if text.is_empty() || !cfg.wanted() {
        return Ok(None);
    }
    let use_block_cache = freeze && !preview_only && text.len() >= BLOCK_CACHE_MIN_BYTES;
    if use_block_cache {
        if !store.available() {
            return Err(());
        }
        let key = BlockCacheKey {
            config_gen: cfg.config_gen(),
            key_gen: store.key_gen(),
            text_hash: block_text_hash(text),
            len: text.len(),
            escaped,
        };
        if let Some(cached) = store.get_cached_block(&key) {
            return Ok(apply_cached_block(cached, report, seen));
        }
        let mut local_report = Report::default();
        let mut local_seen = Vec::new();
        let masked_text = run_text_pipeline(
            store,
            text,
            cfg,
            &mut local_report,
            escaped,
            false,
            true,
            Some(&mut local_seen),
        )?;
        let cached = CachedBlock {
            masked_text: masked_text.clone(),
            hits: local_report.hits,
            masked: local_report.masked,
            warned: local_report.warned,
            blocked: local_report.blocked,
            seen: local_seen,
        };
        store.put_cached_block(key, cached.clone());
        return Ok(apply_cached_block(cached, report, seen));
    }

    run_text_pipeline(store, text, cfg, report, escaped, preview_only, freeze, seen.as_deref_mut())
}

#[allow(clippy::too_many_arguments)]
fn run_text_pipeline(
    store: &MaskStore,
    text: &str,
    cfg: &MaskConfig,
    report: &mut Report,
    escaped: bool,
    preview_only: bool,
    freeze: bool,
    seen: Option<&mut Vec<(String, String)>>,
) -> Result<Option<String>, ()> {
    let (scan_buf, escapes) = if escaped && text.contains('\\') {
        let (v, e) = unescaped_view(text);
        (std::borrow::Cow::Owned(v), e)
    } else {
        (std::borrow::Cow::Borrowed(text), Vec::new())
    };
    let scan_text: &str = &scan_buf;

    let mut spans = Vec::new();
    // 1. 自定义脱敏词（TERM）
    collect_word_spans(scan_text, cfg, &mut spans);
    // 2. 自定义规则（优先于内置规则）
    collect_custom_rule_spans(scan_text, cfg, &mut spans);
    // 3. 内置密钥与个人信息规则
    collect_secret_spans(scan_text, cfg, &mut spans);
    collect_personal_spans(scan_text, cfg, &mut spans);
    // 4. 已脱敏值记忆层（Prompt Cache 冻结）
    if !preview_only {
        collect_sent_known_spans(scan_text, store, cfg, false, freeze, &mut spans);
    }

    if !escapes.is_empty() {
        spans = clip_outside_escapes(text, spans, &escapes);
    }
    spans = apply_false_positive_filters(scan_text, spans);
    apply_spans(store, text, spans, cfg, report, escaped, preview_only, seen)
}

fn find_existing_placeholders(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut ranges = Vec::new();
    let mut i = 0;
    while i + 4 < bytes.len() {
        if bytes[i] == b'{' && bytes[i + 1] == b'{' {
            if let Some(rel) = text[i + 2..].find("}}") {
                let end = i + 2 + rel + 2;
                ranges.push((i, end));
                i = end;
                continue;
            }
        }
        i += 1;
    }
    ranges
}

fn by_priority(by: &str) -> u8 {
    match by {
        BY_WORD => 0,
        BY_YOURS => 1,
        BY_RULE => 2,
        BY_KNOWN => 3,
        _ => 4,
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_spans(
    store: &MaskStore,
    text: &str,
    mut spans: Vec<Span>,
    cfg: &MaskConfig,
    report: &mut Report,
    escaped: bool,
    preview_only: bool,
    mut seen: Option<&mut Vec<(String, String)>>,
) -> Result<Option<String>, ()> {
    if spans.is_empty() {
        return Ok(None);
    }
    let existing_ph = find_existing_placeholders(text);
    let existing_sh = existing_shape_ranges(text, store);

    spans.retain_mut(|span| {
        span.start = floor_boundary(text, span.start.min(text.len()));
        span.end = floor_boundary(text, span.end.min(text.len()));
        if span.end <= span.start {
            return false;
        }
        // 防二次脱敏：跳过与已有占位符或保形假值重叠的区间
        if existing_ph.iter().any(|&(s, e)| span.start < e && span.end > s)
            || existing_sh.iter().any(|&(s, e)| span.start < e && span.end > s)
        {
            return false;
        }
        let raw_val = &text[span.start..span.end];
        let true_val = if escaped {
            unescape_json_fragment(raw_val)
        } else {
            raw_val.to_string()
        };
        !cfg.allows(&true_val)
    });

    if spans.is_empty() {
        return Ok(None);
    }
    // 确定性排序：start 升序 -> 优先级升序（word > yours > rule > known）-> end 降序
    spans.sort_by(|a, b| {
        a.start
            .cmp(&b.start)
            .then_with(|| by_priority(a.by).cmp(&by_priority(b.by)))
            .then_with(|| b.end.cmp(&a.end))
    });

    let mut kept: Vec<Span> = Vec::with_capacity(spans.len());
    let mut cursor = 0usize;
    for span in spans {
        if span.start < cursor {
            continue;
        }
        cursor = span.end;
        kept.push(span);
    }

    let mut out = String::with_capacity(text.len());
    let mut pos = 0usize;
    let mut changed = false;
    for (idx, span) in kept.iter().enumerate() {
        out.push_str(&text[pos..span.start]);
        let raw_val = &text[span.start..span.end];
        let true_val = if escaped {
            unescape_json_fragment(raw_val)
        } else {
            raw_val.to_string()
        };
        let action = cfg.action(&span.kind);
        let token = if action == Action::Mask {
            let ph = if preview_only {
                store.preview_token(&span.kind, &true_val, cfg.shape)
            } else {
                store.register(&span.kind, &true_val, cfg.shape)?
            };
            Some(ph)
        } else {
            None
        };

        if report.hits.len() < REPORT_HITS_MAX {
            let next_start = kept
                .get(idx + 1)
                .map(|s| s.start.max(span.end))
                .unwrap_or(text.len());
            report.hits.push(Hit {
                kind: span.kind.clone(),
                action: action.as_str().to_string(),
                by: span.by.to_string(),
                length: true_val.chars().count(),
                preview: preview(&span.kind, &true_val),
                placeholder: token.clone(),
                left: tail_chars(&out, CONTEXT_CHARS),
                right: head_chars(&text[span.end..next_start], CONTEXT_CHARS),
            });
        }

        match (action, token) {
            (Action::Mask, Some(ph)) => {
                if let Some(ref mut seen_list) = seen {
                    seen_list.push((true_val, ph.clone()));
                }
                out.push_str(&ph);
                report.masked += 1;
                changed = true;
            }
            (Action::Warn, _) => {
                report.warned += 1;
                out.push_str(raw_val);
            }
            (Action::Block, _) => {
                if !report.blocked.contains(&span.kind) {
                    report.blocked.push(span.kind.clone());
                }
                out.push_str(raw_val);
            }
            _ => out.push_str(raw_val),
        }
        pos = span.end;
    }
    out.push_str(&text[pos..]);
    Ok(changed.then_some(out))
}
