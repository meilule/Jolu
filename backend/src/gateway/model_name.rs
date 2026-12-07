//! 模型名称规范化、后缀拆解与目标目录内同型号对齐。
//!
//! 职责与诚实边界：
//! 1. **客户端后缀剥离**：不论先后顺序统一剥净 `[1m]`/`[1M]` 窗口标记与 `:effort` 推理档位，
//!    避免订阅源收到 `claude-opus-5.5[1m]` 或 `GLM-5.3:high` 被上游拒单；保留 `qwen:7b`、`r1:free` 等非档位冒号。
//! 2. **来源前缀安全剥离**：按连接 `slug`、所属 `pool_slug` 与平台名剥前缀，不误伤 `deepseek-ai/DeepSeek-V3` 这类原生带斜杠的模型名。
//! 3. **目标来源目录内无歧义对齐**：仅当所选连接已有明确模型目录、字面未命中、且去掉大小写 / 数字间 `.`↔`-` / 尾部 `-YYYYMMDD` 日期后
//!    在目录中**唯一**对应同一型号时，才改写为该目录的真实 ID；跨代（如 `5-5` vs `5`）、跨系列或存在多候选歧义时一律原样保留，绝不猜测降级。

use std::sync::Mutex;

use axum::body::Bytes;
use serde_json::{json, Value};

use crate::gateway::route::PoolEntry;
use crate::gateway::wire::CallerProtocol;

const EFFORT_LEVELS: &[&str] = &["none", "minimal", "low", "medium", "high", "xhigh", "max"];

fn strip_once_1m(s: &str) -> Option<&str> {
    let trimmed = s.trim_end();
    if trimmed.len() > 4 && trimmed.as_bytes()[trimmed.len() - 4..].eq_ignore_ascii_case(b"[1m]") {
        let rest = trimmed[..trimmed.len() - 4].trim_end();
        (!rest.is_empty()).then_some(rest)
    } else {
        None
    }
}

fn strip_once_effort(s: &str) -> Option<(&str, String)> {
    let (head, tail) = s.trim_end().rsplit_once(':')?;
    let head = head.trim_end();
    let lower = tail.trim().to_ascii_lowercase();
    if !head.is_empty() && EFFORT_LEVELS.contains(&lower.as_str()) {
        Some((head, lower))
    } else {
        None
    }
}

/// 剥离模型名尾部的 `[1m]`/`[1M]` 与 `:effort`（任意顺序），返回 `(干净模型名, 内联档位)`。
pub(crate) fn strip_markers_and_effort(raw: &str) -> (String, Option<String>) {
    let mut cur = raw.trim();
    let mut effort: Option<String> = None;
    loop {
        if let Some(next) = strip_once_1m(cur) {
            cur = next;
            continue;
        }
        if effort.is_none() {
            if let Some((next, eff)) = strip_once_effort(cur) {
                cur = next;
                effort = Some(eff);
                continue;
            }
        }
        break;
    }
    (cur.to_string(), effort)
}

/// 将请求模型名自带的 `:effort`（如 `croli/claude-opus-5.5:high`）写入请求体。
/// Anthropic 沿用 `member_effort::apply`（尊重标题等 `thinking: disabled` 子请求）；
/// Chat / Responses 在调用方未显式关闭思考时补入对应推理档位，供 DSH / Pi 等无档位开关的客户端使用。
pub(crate) fn apply_inline_effort(protocol: CallerProtocol, body: &Bytes, effort: &str) -> Bytes {
    if protocol == CallerProtocol::Anthropic {
        return crate::gateway::member_effort::apply(protocol, body, effort);
    }
    let Ok(mut value) = serde_json::from_slice::<Value>(body) else {
        return body.clone();
    };
    let changed = match protocol {
        CallerProtocol::Chat => {
            if value.pointer("/thinking/type").and_then(Value::as_str) == Some("disabled") {
                false
            } else if effort == "none" {
                if value.get("reasoning_effort").is_some() {
                    value["reasoning_effort"] = Value::String("none".into());
                    true
                } else {
                    false
                }
            } else {
                value["reasoning_effort"] = Value::String(effort.into());
                true
            }
        }
        CallerProtocol::Responses => {
            if effort == "none" {
                false
            } else {
                if !value.get("reasoning").is_some_and(Value::is_object) {
                    value["reasoning"] = json!({});
                }
                value["reasoning"]["effort"] = Value::String(effort.into());
                true
            }
        }
        CallerProtocol::Anthropic => false,
    };
    if !changed {
        return body.clone();
    }
    serde_json::to_vec(&value).map(Bytes::from).unwrap_or_else(|_| body.clone())
}

fn is_valid_ymd(year: &[u8], month: &[u8], day: &[u8]) -> bool {
    if year.len() != 4 || month.len() != 2 || day.len() != 2 {
        return false;
    }
    if !year.iter().chain(month).chain(day).all(u8::is_ascii_digit) {
        return false;
    }
    let y = (year[0] - b'0') as u16 * 1000
        + (year[1] - b'0') as u16 * 100
        + (year[2] - b'0') as u16 * 10
        + (year[3] - b'0') as u16;
    let m = (month[0] - b'0') * 10 + (month[1] - b'0');
    let d = (day[0] - b'0') * 10 + (day[1] - b'0');
    (2020..=2039).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d)
}

fn strip_release_date(lower: &str) -> &str {
    let bytes = lower.as_bytes();
    // `-YYYYMMDD`（共 9 字节，前段非空）
    if bytes.len() > 9 && bytes[bytes.len() - 9] == b'-' {
        let tail = &bytes[bytes.len() - 8..];
        if is_valid_ymd(&tail[0..4], &tail[4..6], &tail[6..8]) {
            return &lower[..bytes.len() - 9];
        }
    }
    // `-YYYY-MM-DD`（共 11 字节，前段非空）
    if bytes.len() > 11
        && bytes[bytes.len() - 11] == b'-'
        && bytes[bytes.len() - 6] == b'-'
        && bytes[bytes.len() - 3] == b'-'
    {
        let tail = &bytes[bytes.len() - 10..];
        if is_valid_ymd(&tail[0..4], &tail[5..7], &tail[8..10]) {
            return &lower[..bytes.len() - 11];
        }
    }
    lower
}

/// 生成同型号比较键：小写 + 剥尾部发布日期 `-YYYYMMDD` + 数字之间的版本号点号 `.` 归一为 `-`。
pub(crate) fn model_match_key(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    let base = strip_release_date(&lower);
    let bytes = base.as_bytes();
    let mut out = String::with_capacity(base.len());
    for (i, ch) in base.char_indices() {
        if ch == '.'
            && i > 0
            && i + 1 < bytes.len()
            && bytes[i - 1].is_ascii_digit()
            && bytes[i + 1].is_ascii_digit()
        {
            out.push('-');
        } else {
            out.push(ch);
        }
    }
    out
}

/// 在单个来源的已知模型目录里对齐模型名：字面命中优先，其次大小写唯一命中，最后同型号键唯一命中。
pub(crate) fn resolve_in_catalog(requested: &str, catalog: &[String]) -> Option<String> {
    let req = requested.trim();
    if req.is_empty() || catalog.is_empty() {
        return None;
    }
    if let Some(exact) = catalog.iter().find(|m| m.as_str() == req) {
        return Some(exact.clone());
    }
    let mut ci = catalog.iter().filter(|m| m.eq_ignore_ascii_case(req));
    if let (Some(first), None) = (ci.next(), ci.next()) {
        return Some(first.clone());
    }
    let key = model_match_key(req);
    let mut norm = catalog.iter().filter(|m| model_match_key(m) == key);
    let first = norm.next()?;
    if norm.next().is_some() {
        return None;
    }
    Some(first.clone())
}

/// 按所选连接的缓存目录对齐 `requested`；目录为空或无唯一同型号匹配时原样返回。
pub(crate) fn align_for_entry(
    db: &Mutex<rusqlite::Connection>,
    entry: &PoolEntry,
    requested: &str,
) -> String {
    let req = requested.trim();
    if req.is_empty() {
        return String::new();
    }
    let Ok(conn) = db.lock() else {
        return req.to_string();
    };
    let row: Option<(Option<String>, Option<String>, Option<String>)> = conn
        .query_row(
            "SELECT model, models_json, pool_slug FROM connections WHERE id = ?1",
            [&entry.connection_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok();
    let (default_model, models_json, pool_slug) = row.unwrap_or((entry.model.clone(), None, None));
    let mut models = crate::gateway::catalog::connection_models(
        &conn,
        &entry.connection_id,
        &entry.platform,
        &entry.kind,
        default_model,
        models_json.as_deref(),
    );
    let effective_pool = pool_slug
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(entry.slug.as_str());
    if let Some(cfg) = crate::gateway::pools::load_configs(&conn).remove(effective_pool) {
        models.retain(|m| !cfg.disabled_models.contains(m));
        for manual in cfg.manual_models {
            if !cfg.disabled_models.contains(&manual) && !models.contains(&manual) {
                models.push(manual);
            }
        }
    }
    resolve_in_catalog(req, &models).unwrap_or_else(|| req.to_string())
}

/// 剥离属于当前连接的来源前缀（`entry.slug/`、`pool_slug/` 或 `entry.platform/`），保留 `org/model` 原生命名空间斜杠。
pub(crate) fn strip_source_prefix<'a>(
    raw: &'a str,
    entry: &PoolEntry,
    db: &Mutex<rusqlite::Connection>,
) -> &'a str {
    let trimmed = raw.trim();
    let Some((head, tail)) = trimmed.split_once('/') else {
        return trimmed;
    };
    let head = head.trim();
    let tail = tail.trim();
    if tail.is_empty() {
        return "";
    }
    if head.eq_ignore_ascii_case(&entry.slug) || head.eq_ignore_ascii_case(&entry.platform) {
        return tail;
    }
    let matches_pool = db
        .try_lock()
        .ok()
        .and_then(|conn| {
            conn.query_row(
                "SELECT pool_slug FROM connections WHERE id = ?1",
                [&entry.connection_id],
                |r| r.get::<_, Option<String>>(0),
            )
            .ok()
            .flatten()
        })
        .is_some_and(|ps| ps.trim().eq_ignore_ascii_case(head));
    if matches_pool { tail } else { trimmed }
}

/// 校验模型池手动添加的模型名：允许 `deepseek-ai/DeepSeek-V3` 这类上游原生命名空间，只拦截空段或重复写本池前缀。
pub(crate) fn validate_manual_pool_model(pool_slug: &str, raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("模型名不能为空".into());
    }
    if trimmed.chars().any(char::is_control) {
        return Err("模型名包含无效控制字符".into());
    }
    if trimmed.contains('/') {
        if trimmed.split('/').any(|seg| seg.trim().is_empty()) {
            return Err("模型名格式无效：斜杠前后不能为空".into());
        }
        let own_prefix = format!("{}/", pool_slug.trim().to_ascii_lowercase());
        if trimmed.to_ascii_lowercase().starts_with(&own_prefix) {
            return Err(format!(
                "只需填写模型名本身，不要重复带「{}/」前缀",
                pool_slug.trim().to_ascii_lowercase()
            ));
        }
    }
    Ok(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_and_effort_strip_in_any_order_without_touching_model_tags() {
        assert_eq!(
            strip_markers_and_effort("croli/claude-opus-5.5[1m]:high"),
            ("croli/claude-opus-5.5".into(), Some("high".into()))
        );
        assert_eq!(
            strip_markers_and_effort("zcode/GLM-5.3:XHIGH[1M]"),
            ("zcode/GLM-5.3".into(), Some("xhigh".into()))
        );
        assert_eq!(
            strip_markers_and_effort("ollama/qwen2.5:7b"),
            ("ollama/qwen2.5:7b".into(), None)
        );
        assert_eq!(
            strip_markers_and_effort("openrouter/deepseek/deepseek-r1:free"),
            ("openrouter/deepseek/deepseek-r1:free".into(), None)
        );
        assert_eq!(strip_markers_and_effort("[1m]"), ("[1m]".into(), None));
    }

    #[test]
    fn catalog_alignment_matches_same_version_variants_and_refuses_cross_grade() {
        let croli = vec![
            "DeepSeek-V4.1-Flash".to_string(),
            "claude-opus-5.5".to_string(),
            "claude-sonnet-5".to_string(),
            "gpt-5.6-sol".to_string(),
            "gpt-5.6-luna".to_string(),
        ];
        // 点号/连字符、大小写、Anthropic 日期尾缀均能唯一对齐到目录真名
        assert_eq!(resolve_in_catalog("claude-opus-5-5", &croli).as_deref(), Some("claude-opus-5.5"));
        assert_eq!(
            resolve_in_catalog("claude-opus-5-5-20251101", &croli).as_deref(),
            Some("claude-opus-5.5")
        );
        assert_eq!(
            resolve_in_catalog("deepseek-v4-1-flash", &croli).as_deref(),
            Some("DeepSeek-V4.1-Flash")
        );

        // 绝不跨代或跨变体乱替：5-5 不能降成 5，sol 不能替成 luna，4 位构建号 -1017 不当日期剥除
        assert_eq!(resolve_in_catalog("claude-sonnet-5-5", &croli), None);
        assert_eq!(resolve_in_catalog("gpt-5.6", &croli), None);
        assert_eq!(resolve_in_catalog("deepseek-v4.1-flash-1017", &croli), None);

        // 目录中存在多个同基础型号的日期快照时保持中立不猜
        let multi = vec![
            "claude-sonnet-4-5-20250514".to_string(),
            "claude-sonnet-4-5-20250929".to_string(),
        ];
        assert_eq!(resolve_in_catalog("claude-sonnet-4-5", &multi), None);
    }

    #[test]
    fn manual_pool_models_allow_vendor_namespaces_but_reject_own_prefix() {
        assert_eq!(
            validate_manual_pool_model("siliconflow", "deepseek-ai/DeepSeek-V3").unwrap(),
            "deepseek-ai/DeepSeek-V3"
        );
        assert!(validate_manual_pool_model("deepseek", "deepseek/deepseek-chat").is_err());
        assert!(validate_manual_pool_model("openrouter", "/claude-sonnet-4").is_err());
        assert!(validate_manual_pool_model("openrouter", "anthropic/").is_err());
    }
}
