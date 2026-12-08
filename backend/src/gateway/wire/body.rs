//! 单次请求体解析与轻量顶层扫描（Phase 2 Single-Pass `ParsedBody`）。
//!
//! 职责：
//! - 纯透传热路径（无中间件改写、无脱敏、只改 `model` 等）通过深度-1 顶层 JSON 扫描
//!   直接提取 `model` / `prompt_cache_key` / `max_tokens` 并按字节范围原地替换 `model`，
//!   避免整棵 `serde_json::Value` DOM 分配与二次序列化；
//! - 需要完整 DOM（脱敏、中间件、首轮文本指纹、协议转换、`Capture` 等）时按需解析一次并
//!   通过 `Arc<Value>` 跨模块共享，杜绝多处重复 `serde_json::from_slice`。

use std::sync::{Arc, OnceLock};

use axum::body::Bytes;
use serde_json::Value;

#[derive(Clone, Debug, Default)]
pub(crate) struct TopScan {
    pub valid_object: bool,
    pub model: Option<(usize, usize, String)>,
    pub prompt_cache_key: Option<String>,
    pub session_id: Option<String>,
    pub conversation_id: Option<String>,
    pub max_tokens_hint: Option<i64>,
    pub has_tools: bool,
    pub has_metadata: bool,
    pub has_generation_config: bool,
}

#[derive(Clone)]
pub(crate) struct ParsedBody {
    raw: Bytes,
    dom: Arc<OnceLock<Option<Arc<Value>>>>,
    top: Arc<OnceLock<TopScan>>,
}

impl ParsedBody {
    pub(crate) fn from_bytes(raw: Bytes) -> Self {
        Self {
            raw,
            dom: Arc::new(OnceLock::new()),
            top: Arc::new(OnceLock::new()),
        }
    }

    pub(crate) fn from_value(raw: Bytes, value: Value) -> Self {
        let dom = OnceLock::new();
        let _ = dom.set(Some(Arc::new(value)));
        Self {
            raw,
            dom: Arc::new(dom),
            top: Arc::new(OnceLock::new()),
        }
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        &self.raw
    }

    pub(crate) fn bytes(&self) -> &Bytes {
        &self.raw
    }

    pub(crate) fn clone_bytes(&self) -> Bytes {
        self.raw.clone()
    }

    pub(crate) fn len(&self) -> usize {
        self.raw.len()
    }

    pub(crate) fn top(&self) -> &TopScan {
        self.top.get_or_init(|| scan_top_level(&self.raw))
    }

    pub(crate) fn dom(&self) -> Option<&Arc<Value>> {
        self.dom
            .get_or_init(|| serde_json::from_slice::<Value>(&self.raw).ok().map(Arc::new))
            .as_ref()
    }

    pub(crate) fn extract_model(&self) -> Option<String> {
        let scan = self.top();
        if scan.valid_object {
            return scan.model.as_ref().map(|(_, _, m)| m.clone());
        }
        self.dom()?
            .get("model")
            .and_then(Value::as_str)
            .map(str::to_string)
    }

    pub(crate) fn has_tools(&self) -> bool {
        let scan = self.top();
        if scan.valid_object {
            return scan.has_tools;
        }
        self.dom().is_some_and(|v| v.get("tools").is_some())
    }

    pub(crate) fn prompt_cache_key(&self) -> Option<String> {
        let scan = self.top();
        if scan.valid_object {
            return scan
                .prompt_cache_key
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
        self.dom()?
            .get("prompt_cache_key")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }

    /// 优先用顶层扫描区间零 DOM 原地改写 `model`；无法安全切片时再退回 `Value`。
    pub(crate) fn with_rewritten_model(&self, model: &str) -> Result<Self, String> {
        let scan = self.top();
        if scan.valid_object {
            if let Some((vs, ve, current)) = &scan.model {
                if current == model {
                    return Ok(self.clone());
                }
                let encoded = serde_json::to_string(model).map_err(|e| e.to_string())?;
                let mut out = Vec::with_capacity(self.raw.len() - (ve - vs) + encoded.len());
                out.extend_from_slice(&self.raw[..*vs]);
                out.extend_from_slice(encoded.as_bytes());
                out.extend_from_slice(&self.raw[*ve..]);
                return Ok(Self::from_bytes(Bytes::from(out)));
            }
        }
        let mut value = self
            .dom()
            .map(|v| (**v).clone())
            .ok_or_else(|| "请求体不是有效 JSON".to_string())?;
        if value.get("model").and_then(Value::as_str) == Some(model) {
            return Ok(self.clone());
        }
        value["model"] = Value::String(model.to_string());
        let bytes = Bytes::from(value.to_string());
        Ok(Self::from_value(bytes, value))
    }
}

fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
        i += 1;
    }
    i
}

/// 跳过从 `start`（指向开引号 `"`）开始的 JSON 字符串；返回 `(闭引号后的下标, 是否含反斜杠转义)`。
fn scan_json_string(bytes: &[u8], start: usize) -> Option<(usize, bool)> {
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut i = start + 1;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            escaped = true;
            i += 2;
            continue;
        }
        if b == b'"' {
            return Some((i + 1, escaped));
        }
        i += 1;
    }
    None
}

fn decode_json_string(bytes: &[u8], start: usize, end: usize, escaped: bool) -> Option<String> {
    if !escaped {
        return std::str::from_utf8(&bytes[start + 1..end - 1])
            .ok()
            .map(str::to_string);
    }
    serde_json::from_slice::<String>(&bytes[start..end]).ok()
}

/// 跳过任意嵌套的 JSON `{...}` / `[...]` / 字面量，返回该值结束后的下标。
fn skip_json_value(bytes: &[u8], start: usize) -> Option<usize> {
    let first = *bytes.get(start)?;
    match first {
        b'"' => scan_json_string(bytes, start).map(|(end, _)| end),
        b'{' | b'[' => {
            let mut depth = 0usize;
            let mut i = start;
            while i < bytes.len() {
                let b = bytes[i];
                if b == b'"' {
                    let (end, _) = scan_json_string(bytes, i)?;
                    i = end;
                    continue;
                }
                if b == b'{' || b == b'[' {
                    depth += 1;
                } else if b == b'}' || b == b']' {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        return Some(i + 1);
                    }
                }
                i += 1;
            }
            None
        }
        _ => {
            let mut i = start;
            while i < bytes.len()
                && !matches!(bytes[i], b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n')
            {
                i += 1;
            }
            (i > start).then_some(i)
        }
    }
}

fn parse_i64_slice(slice: &[u8]) -> Option<i64> {
    std::str::from_utf8(slice).ok()?.parse::<i64>().ok()
}

/// 轻量扫描 JSON 顶层键，只提取热点网关字段并定位 `"model"` 值字节区间。
pub(crate) fn scan_top_level(bytes: &[u8]) -> TopScan {
    let mut out = TopScan::default();
    let mut i = skip_ws(bytes, 0);
    if bytes.get(i) != Some(&b'{') {
        return out;
    }
    i = skip_ws(bytes, i + 1);
    if bytes.get(i) == Some(&b'}') {
        i = skip_ws(bytes, i + 1);
        out.valid_object = i == bytes.len();
        return out;
    }

    loop {
        if bytes.get(i) != Some(&b'"') {
            return TopScan::default();
        }
        let (key_end, key_escaped) = match scan_json_string(bytes, i) {
            Some(pair) => pair,
            None => return TopScan::default(),
        };
        let key_cow: std::borrow::Cow<'_, str> = if !key_escaped {
            match std::str::from_utf8(&bytes[i + 1..key_end - 1]) {
                Ok(s) => std::borrow::Cow::Borrowed(s),
                Err(_) => return TopScan::default(),
            }
        } else {
            match serde_json::from_slice::<String>(&bytes[i..key_end]) {
                Ok(s) => std::borrow::Cow::Owned(s),
                Err(_) => return TopScan::default(),
            }
        };

        i = skip_ws(bytes, key_end);
        if bytes.get(i) != Some(&b':') {
            return TopScan::default();
        }
        i = skip_ws(bytes, i + 1);
        let val_start = i;
        let val_end = match skip_json_value(bytes, val_start) {
            Some(end) => end,
            None => return TopScan::default(),
        };

        match key_cow.as_ref() {
            "model" => {
                if bytes.get(val_start) == Some(&b'"') {
                    let escaped = bytes[val_start + 1..val_end - 1].contains(&b'\\');
                    let Some(val) = decode_json_string(bytes, val_start, val_end, escaped) else {
                        return TopScan::default();
                    };
                    out.model = Some((val_start, val_end, val));
                } else {
                    out.model = None;
                }
            }
            "prompt_cache_key" if bytes.get(val_start) == Some(&b'"') => {
                let escaped = bytes[val_start + 1..val_end - 1].contains(&b'\\');
                out.prompt_cache_key = decode_json_string(bytes, val_start, val_end, escaped);
            }
            "session_id" if bytes.get(val_start) == Some(&b'"') => {
                let escaped = bytes[val_start + 1..val_end - 1].contains(&b'\\');
                out.session_id = decode_json_string(bytes, val_start, val_end, escaped);
            }
            "conversation_id" if bytes.get(val_start) == Some(&b'"') => {
                let escaped = bytes[val_start + 1..val_end - 1].contains(&b'\\');
                out.conversation_id = decode_json_string(bytes, val_start, val_end, escaped);
            }
            "max_tokens" | "max_output_tokens" | "max_completion_tokens" => {
                if out.max_tokens_hint.is_none() {
                    if let Some(n) = parse_i64_slice(&bytes[val_start..val_end]).filter(|n| *n > 0) {
                        out.max_tokens_hint = Some(n);
                    }
                }
            }
            "tools" => out.has_tools = true,
            "metadata" => out.has_metadata = true,
            "generationConfig" => out.has_generation_config = true,
            _ => {}
        }

        i = skip_ws(bytes, val_end);
        match bytes.get(i) {
            Some(&b',') => i = skip_ws(bytes, i + 1),
            Some(&b'}') => {
                i = skip_ws(bytes, i + 1);
                out.valid_object = i == bytes.len();
                return out;
            }
            _ => return TopScan::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_scan_handles_escapes_nested_arrays_and_rewrites_model_without_dom() {
        let raw = Bytes::from_static(
            br#"{
                "messages": [{"role": "user", "content": "literal \"model\": \"fake\" and } brace"}],
                "model": "kimi/kimi-k2",
                "max_tokens": 512,
                "prompt_cache_key": "pc-1"
            }"#,
        );
        let parsed = ParsedBody::from_bytes(raw);
        assert_eq!(parsed.extract_model().as_deref(), Some("kimi/kimi-k2"));
        assert_eq!(parsed.prompt_cache_key().as_deref(), Some("pc-1"));
        assert_eq!(parsed.top().max_tokens_hint, Some(512));
        assert!(!parsed.has_tools());

        // 相同模型零拷贝复用原 Bytes
        let same = parsed.with_rewritten_model("kimi/kimi-k2").unwrap();
        assert_eq!(same.as_bytes().as_ptr(), parsed.as_bytes().as_ptr());

        // 不同模型原地替换字节切片，不打乱其它字段与空格
        let rewritten = parsed.with_rewritten_model("kimi-k2").unwrap();
        assert_eq!(rewritten.extract_model().as_deref(), Some("kimi-k2"));
        let val: Value = serde_json::from_slice(rewritten.as_bytes()).unwrap();
        assert_eq!(val["model"], "kimi-k2");
        assert_eq!(val["max_tokens"], 512);
        assert_eq!(
            val["messages"][0]["content"],
            r#"literal "model": "fake" and } brace"#
        );
    }

    #[test]
    fn duplicate_model_keys_keep_last_value_matching_serde() {
        let raw = Bytes::from_static(br#"{"model":"old","x":1,"model":"new"}"#);
        let parsed = ParsedBody::from_bytes(raw);
        assert_eq!(parsed.extract_model().as_deref(), Some("new"));
        let rewritten = parsed.with_rewritten_model("final").unwrap();
        let val: Value = serde_json::from_slice(rewritten.as_bytes()).unwrap();
        assert_eq!(val["model"], "final");
    }
}
