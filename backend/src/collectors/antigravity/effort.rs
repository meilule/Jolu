//! Antigravity 思考强度提取与历史回填。

use rusqlite::params;
use serde_json::Value;

use crate::db::Store;

const BACKFILL_KIND: &str = "antigravity_effort_backfill_v1";
const MODEL_EFFORT_SUFFIXES: &[&str] = &[
    "-xhigh", "-minimal", "-medium", "-ultra", "-high", "-low", "-max", "-none", "-off",
];

/// 规范化思考强度字符串：去空白并转小写，空串视为 `None`。
pub(crate) fn normalize_effort_word(raw: &str) -> Option<String> {
    let normalized = raw.trim().to_ascii_lowercase();
    (!normalized.is_empty()).then_some(normalized)
}

/// 从 `transcript.jsonl` 的 `PLANNER_RESPONSE` 节点读取显式思考强度字段。
pub(crate) fn extract_transcript_effort(value: &Value) -> Option<String> {
    value
        .get("effort")
        .or_else(|| value.get("thinking_effort"))
        .or_else(|| value.get("thinking_level"))
        .or_else(|| value.get("reasoning_effort"))
        .and_then(Value::as_str)
        .and_then(normalize_effort_word)
}

/// 从 Antigravity 模型后缀（如 `gemini-4-hydrogen-xhigh`、`claude-opus-5-5-high`）提取思考强度；
/// 保留原始模型名不变，未带思考强度后缀返回 `None`。
pub(crate) fn extract_effort_from_model(model: &str) -> Option<String> {
    let lower = model.trim().to_ascii_lowercase();
    for suffix in MODEL_EFFORT_SUFFIXES {
        if let Some(rest) = lower.strip_suffix(suffix) {
            if !rest.is_empty() {
                return Some(suffix[1..].to_string());
            }
        }
    }
    None
}

/// 幂等一次性回填历史 `antigravity` 请求的思考强度（以 `migration_log` 防重复执行）。
pub(crate) fn backfill_missing_effort(db: &mut impl Store) -> Result<usize, String> {
    let already: bool = db.write(|conn| {
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM migration_log WHERE kind = ?1)",
            [BACKFILL_KIND],
            |r| r.get::<_, bool>(0),
        )
        .unwrap_or(false)
    });
    if already {
        return Ok(0);
    }

    db.write(|conn| -> Result<usize, String> {
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let pending: Vec<(i64, String)> = {
            let mut stmt = tx
                .prepare(
                    "SELECT id, model FROM requests
                     WHERE platform = 'antigravity' AND effort IS NULL AND model IS NOT NULL",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
                .map_err(|e| e.to_string())?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(|e| e.to_string())?;
            rows
        };

        let mut updated = 0usize;
        {
            let mut update_stmt = tx
                .prepare_cached("UPDATE requests SET effort = ?2 WHERE id = ?1 AND effort IS NULL")
                .map_err(|e| e.to_string())?;
            for (id, model) in pending {
                if let Some(effort) = extract_effort_from_model(&model) {
                    updated += update_stmt
                        .execute(params![id, effort])
                        .map_err(|e| e.to_string())?;
                }
            }
        }

        tx.execute(
            "INSERT INTO migration_log(at_ms, kind, detail) VALUES(?1, ?2, ?3)",
            params![
                chrono::Utc::now().timestamp_millis(),
                BACKFILL_KIND,
                format!("Antigravity 思考强度回填：更新 {updated} 行"),
            ],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(updated)
    })
}
