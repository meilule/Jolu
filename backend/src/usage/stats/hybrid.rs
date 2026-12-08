//! 边界混合查询与键级记忆化归因/计价公共模块（供 `overview` / `activity` / `calls` 共用）。
//!
//! 将 `[start, end)` 拆为：
//! - 完整 UTC 小时 `[h_start, h_end)` → 直接读取物化表 `usage_utc_hourly_rollup`；
//! - 首尾不足一小时的边界片段 → 通过 `idx_requests_ts` 精确读取 `requests`。
//! 配合查询期按唯一组合键记忆化的 `EvalCache`，避免万行重复执行归因与价表查找。

use std::collections::{BTreeSet, HashMap};

use rusqlite::{types::Value, Connection};

use crate::db::rollup::{decode_opt_key, encode_opt_key, HOUR_MS};
use crate::db::EXCLUDE_DEGENERATE_SQL;

use super::{load_range, Req, StatsFilter, UNATTRIBUTED};

#[derive(Debug, Clone, Copy)]
pub(crate) struct HourBoundaries {
    pub left_raw: Option<(i64, i64)>,
    pub rollup_hours: Option<(i64, i64)>,
    pub right_raw: Option<(i64, i64)>,
}

impl HourBoundaries {
    pub(crate) fn new(start: i64, end: i64) -> Self {
        if start >= end || end.saturating_sub(start) < HOUR_MS {
            return Self {
                left_raw: (start < end).then_some((start, end)),
                rollup_hours: None,
                right_raw: None,
            };
        }
        // 避免极端边界（如 i64::MIN / i64::MAX）乘法溢出：此时回落到原始范围或夹紧安全小时。
        let ceil_hour = |ts: i64| -> i64 {
            let q = ts.div_euclid(HOUR_MS);
            if ts.rem_euclid(HOUR_MS) == 0 { q } else { q + 1 }
        };
        let h_start = ceil_hour(start);
        let h_end = end.div_euclid(HOUR_MS);
        let (Some(h_start_ms), Some(h_end_ms)) = (h_start.checked_mul(HOUR_MS), h_end.checked_mul(HOUR_MS)) else {
            return Self {
                left_raw: Some((start, end)),
                rollup_hours: None,
                right_raw: None,
            };
        };
        if h_start >= h_end {
            return Self {
                left_raw: Some((start, end)),
                rollup_hours: None,
                right_raw: None,
            };
        }
        Self {
            left_raw: (start < h_start_ms).then_some((start, h_start_ms)),
            rollup_hours: Some((h_start, h_end)),
            right_raw: (h_end_ms < end).then_some((h_end_ms, end)),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct RollupRow {
    pub hour_utc: i64,
    pub platform: String,
    pub model_raw: String,
    pub upstream_raw: String,
    pub served_raw: String,
    pub conn_raw: String,
    pub attr_src_raw: String,
    pub prov_raw: String,
    pub input_semantics: String,
    pub status_kind: String,
    pub usage_mask: i64,
    pub ctx_bucket: i64,
    pub requests: i64,
    pub gateway_requests: i64,
    pub fresh_input_sum: i64,
    pub output_sum: i64,
    pub cache_read_sum: i64,
    pub cache_write_sum: i64,
    pub total_sum: i64,
    pub cache_hit_read_sum: i64,
    pub cache_hit_denom_sum: i64,
    pub duration_sum: i64,
    pub duration_count: i64,
    pub p_fresh_input_sum: i64,
    pub p_output_sum: i64,
    pub p_cache_read_sum: i64,
    pub p_cache_write_5m_sum: i64,
    pub p_cache_write_1h_sum: i64,
    pub reasoning_sum: i64,
    pub tool_sum: i64,
    pub credits_sum: f64,
    pub credited_requests: i64,
    pub extra_usage_count: i64,
    pub min_prompt_tokens: i64,
    pub max_prompt_tokens: i64,
    pub max_ts: i64,
}

impl RollupRow {
    pub fn model(&self) -> Option<&str> { decode_opt_key(&self.model_raw) }
    pub fn upstream_model(&self) -> Option<&str> { decode_opt_key(&self.upstream_raw) }
    pub fn served_model(&self) -> Option<&str> { decode_opt_key(&self.served_raw) }
    pub fn connection_id(&self) -> Option<&str> { decode_opt_key(&self.conn_raw) }
    pub fn attribution_source(&self) -> Option<&str> { decode_opt_key(&self.attr_src_raw) }
    pub fn provider_key(&self) -> Option<&str> { decode_opt_key(&self.prov_raw) }

    pub fn fresh_input_known(&self) -> bool {
        match self.input_semantics.as_str() {
            "includes_cache" => (self.usage_mask & 5) == 5,
            "excludes_cache" => (self.usage_mask & 1) == 1,
            _ => false,
        }
    }
    pub fn output_known(&self) -> bool { (self.usage_mask & 2) != 0 }
    pub fn cache_read_known(&self) -> bool { (self.usage_mask & 4) != 0 }
    pub fn cache_write_known(&self) -> bool { (self.usage_mask & 8) != 0 }
    pub fn total_known(&self) -> bool { (self.usage_mask & 16) != 0 }
    pub fn io_known(&self) -> bool { (self.usage_mask & 3) == 3 }
    pub fn cache_hit_computable(&self) -> bool {
        matches!(self.input_semantics.as_str(), "includes_cache" | "excludes_cache")
            && (self.usage_mask & 5) == 5
    }
    pub fn any_usage_count(&self) -> i64 {
        if (self.usage_mask & 31) != 0 {
            self.requests
        } else {
            self.extra_usage_count
        }
    }
}

#[derive(Hash, PartialEq, Eq)]
struct EvalKey {
    platform: String,
    model: Option<String>,
    upstream_model: Option<String>,
    served_model: Option<String>,
    connection_id: Option<String>,
    attribution_source: Option<String>,
    provider_key: Option<String>,
}

pub(crate) struct EvalEntry {
    pub attribution: crate::attribution::AttributionView,
    pub effective_conn_id: Option<String>,
    pub spec: crate::pricing::ResolvedSpec,
}

/// 同一查询内复用的归因 + 计费模式 + 定价规则记忆化缓存。
pub(crate) struct EvalCache {
    snapshot: Option<crate::attribution::Snapshot>,
    pub resolver: crate::pricing::PriceResolver,
    index: HashMap<EvalKey, usize>,
    pub entries: Vec<EvalEntry>,
}

impl EvalCache {
    pub fn load(conn: &Connection) -> Self {
        Self {
            snapshot: crate::attribution::Snapshot::load(conn).ok(),
            resolver: crate::pricing::PriceResolver::load(conn),
            index: HashMap::new(),
            entries: Vec::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn resolve_id(
        &mut self,
        platform: &str,
        model: Option<&str>,
        upstream_model: Option<&str>,
        served_model: Option<&str>,
        connection_id: Option<&str>,
        attribution_source: Option<&str>,
        provider_key: Option<&str>,
    ) -> usize {
        let key = EvalKey {
            platform: platform.to_string(),
            model: model.map(str::to_string),
            upstream_model: upstream_model.map(str::to_string),
            served_model: served_model.map(str::to_string),
            connection_id: connection_id.map(str::to_string),
            attribution_source: attribution_source.map(str::to_string),
            provider_key: provider_key.map(str::to_string),
        };
        if let Some(&idx) = self.index.get(&key) {
            return idx;
        }
        let attribution = self
            .snapshot
            .as_ref()
            .map_or_else(crate::attribution::AttributionView::platform, |snap| {
                snap.resolve_with_source(
                    platform,
                    connection_id,
                    attribution_source,
                    provider_key,
                    model,
                )
            });
        let effective_conn_id = attribution
            .is_connection()
            .then(|| attribution.connection_id.clone())
            .flatten();
        let spec = self.resolver.resolve_spec(
            effective_conn_id.as_deref(),
            platform,
            model,
            upstream_model,
            served_model,
        );
        let idx = self.entries.len();
        self.entries.push(EvalEntry {
            attribution,
            effective_conn_id,
            spec,
        });
        self.index.insert(key, idx);
        idx
    }

    pub fn get(&self, idx: usize) -> &EvalEntry {
        &self.entries[idx]
    }
}

pub(crate) fn rollup_where_clause(
    f: &StatsFilter,
    h_start: i64,
    h_end: i64,
    calls: bool,
) -> (String, Vec<Value>) {
    let mut sql = String::from("hour_utc >= ? AND hour_utc < ?");
    let mut args = vec![Value::Integer(h_start), Value::Integer(h_end)];
    if let Some(p) = &f.platform {
        sql.push_str(" AND platform = ?");
        args.push(Value::Text(p.clone()));
    }
    if !f.connections.is_empty() {
        let ids: Vec<&String> = f.connections.iter().filter(|c| c.as_str() != UNATTRIBUTED).collect();
        let mut parts = Vec::new();
        if !ids.is_empty() {
            parts.push(format!("connection_id IN ({})", vec!["?"; ids.len()].join(",")));
            args.extend(ids.into_iter().map(|id| Value::Text(encode_opt_key(Some(id)))));
        }
        if f.connections.iter().any(|c| c == UNATTRIBUTED) {
            parts.push("connection_id = ''".into());
        }
        sql.push_str(&format!(" AND ({})", parts.join(" OR ")));
    }
    if let Some(m) = &f.model {
        sql.push_str(" AND model = ?");
        args.push(Value::Text(encode_opt_key(Some(m))));
    }
    if calls {
        if let Some(st) = f.status.as_deref() {
            sql.push_str(" AND status_kind = ?");
            args.push(Value::Text(st.to_string()));
        }
    } else {
        sql.push_str(" AND is_degenerate = 0");
    }
    (sql, args)
}

pub(crate) fn query_rollup_rows(
    conn: &Connection,
    f: &StatsFilter,
    h_start: i64,
    h_end: i64,
    calls: bool,
) -> rusqlite::Result<Vec<RollupRow>> {
    let (clause, args) = rollup_where_clause(f, h_start, h_end, calls);
    let sql = format!(
        "SELECT hour_utc, platform, model, upstream_model, served_model,
                connection_id, attribution_source, provider_key, input_semantics,
                status_kind, usage_mask, ctx_bucket,
                requests, gateway_requests,
                fresh_input_sum, output_sum, cache_read_sum, cache_write_sum, total_sum,
                cache_hit_read_sum, cache_hit_denom_sum,
                duration_sum, duration_count,
                p_fresh_input_sum, p_output_sum, p_cache_read_sum, p_cache_write_5m_sum, p_cache_write_1h_sum,
                reasoning_sum, tool_sum, credits_sum, credited_requests, extra_usage_count,
                min_prompt_tokens, max_prompt_tokens, max_ts
         FROM usage_utc_hourly_rollup
         WHERE {clause}"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| {
        Ok(RollupRow {
            hour_utc: r.get(0)?,
            platform: r.get(1)?,
            model_raw: r.get(2)?,
            upstream_raw: r.get(3)?,
            served_raw: r.get(4)?,
            conn_raw: r.get(5)?,
            attr_src_raw: r.get(6)?,
            prov_raw: r.get(7)?,
            input_semantics: r.get(8)?,
            status_kind: r.get(9)?,
            usage_mask: r.get(10)?,
            ctx_bucket: r.get(11)?,
            requests: r.get(12)?,
            gateway_requests: r.get(13)?,
            fresh_input_sum: r.get(14)?,
            output_sum: r.get(15)?,
            cache_read_sum: r.get(16)?,
            cache_write_sum: r.get(17)?,
            total_sum: r.get(18)?,
            cache_hit_read_sum: r.get(19)?,
            cache_hit_denom_sum: r.get(20)?,
            duration_sum: r.get(21)?,
            duration_count: r.get(22)?,
            p_fresh_input_sum: r.get(23)?,
            p_output_sum: r.get(24)?,
            p_cache_read_sum: r.get(25)?,
            p_cache_write_5m_sum: r.get(26)?,
            p_cache_write_1h_sum: r.get(27)?,
            reasoning_sum: r.get(28)?,
            tool_sum: r.get(29)?,
            credits_sum: r.get(30)?,
            credited_requests: r.get(31)?,
            extra_usage_count: r.get(32)?,
            min_prompt_tokens: r.get(33)?,
            max_prompt_tokens: r.get(34)?,
            max_ts: r.get(35)?,
        })
    })?;
    rows.collect()
}

/// 当某一汇总桶包含自定义长上下文阈值跨边界请求（或边界删除导致极值未知）时，精准回退拉取该小时该分组的原始请求行。
pub(crate) fn load_rollup_slice_raw(
    conn: &Connection,
    row: &RollupRow,
    eval: &mut EvalCache,
    calls: bool,
    need_pricing: bool,
) -> rusqlite::Result<Vec<Req>> {
    let h_start = row.hour_utc.saturating_mul(HOUR_MS);
    let h_end = h_start.saturating_add(HOUR_MS);
    let mut sql = String::from(
        "SELECT r.id, r.dedup_key, r.platform, r.model, r.ts, r.session_id,
                r.input_tokens, r.output_tokens, r.cache_read_tokens, r.cache_write_tokens, r.total_tokens,
                r.input_known, r.output_known, r.cache_read_known, r.cache_write_known, r.total_known,
                r.input_semantics, r.effort, r.duration_ms, r.first_token_ms, r.status_code, r.native_outcome,
                m.reasoning, m.tool, r.connection_id, r.provider_key,
                r.source, r.upstream_model, r.served_model, r.cache_write_1h_tokens, m.credits,
                r.attribution_source
         FROM requests r LEFT JOIN request_metrics m ON m.request_id = r.id
         WHERE r.ts >= ? AND r.ts < ? AND r.platform = ?",
    );
    let mut args = vec![
        Value::Integer(h_start),
        Value::Integer(h_end),
        Value::Text(row.platform.clone()),
    ];
    let push_opt = |sql: &mut String, args: &mut Vec<Value>, col: &str, val: Option<&str>| match val {
        Some(v) => {
            sql.push_str(&format!(" AND {col} = ?"));
            args.push(Value::Text(v.to_string()));
        }
        None => sql.push_str(&format!(" AND {col} IS NULL")),
    };
    push_opt(&mut sql, &mut args, "r.model", row.model());
    push_opt(&mut sql, &mut args, "r.upstream_model", row.upstream_model());
    push_opt(&mut sql, &mut args, "r.served_model", row.served_model());
    push_opt(&mut sql, &mut args, "r.connection_id", row.connection_id());
    push_opt(&mut sql, &mut args, "r.attribution_source", row.attribution_source());
    push_opt(&mut sql, &mut args, "r.provider_key", row.provider_key());
    sql.push_str(" AND r.input_semantics = ? AND ");
    sql.push_str(&crate::db::rollup::slice_dim_where_sql("r."));
    args.push(Value::Text(row.input_semantics.clone()));
    args.push(Value::Text(row.status_kind.clone()));
    args.push(Value::Integer(row.usage_mask));
    args.push(Value::Integer(row.ctx_bucket));
    if !calls {
        sql.push_str(EXCLUDE_DEGENERATE_SQL);
    }
    sql.push_str(" ORDER BY r.ts DESC, r.id DESC");
    super::query::map_raw_reqs(conn, &sql, args, eval, need_pricing, None)
}

/// 边界小时区间读取原始 `Req`（最多 < 1 小时），复用同一个 `EvalCache`。
pub(crate) fn load_boundary_reqs(
    conn: &Connection,
    f: &StatsFilter,
    start: i64,
    end: i64,
    calls: bool,
    need_pricing: bool,
    eval: &mut EvalCache,
) -> rusqlite::Result<Vec<Req>> {
    if start >= end {
        return Ok(Vec::new());
    }
    let sub = f.with_range(start, end);
    load_range(conn, &sub, calls, need_pricing, eval)
}

pub(crate) fn collect_distinct_models_hybrid(
    conn: &Connection,
    f: &StatsFilter,
    calls: bool,
) -> rusqlite::Result<Vec<String>> {
    let bounds = HourBoundaries::new(f.start, f.end);
    let mut models = BTreeSet::new();
    if let Some((hs, he)) = bounds.rollup_hours {
        let (clause, args) = rollup_where_clause(f, hs, he, calls);
        let mut stmt = conn.prepare(&format!(
            "SELECT DISTINCT model FROM usage_utc_hourly_rollup WHERE {clause} AND model <> ''"
        ))?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| r.get::<_, String>(0))?;
        for r in rows {
            let encoded = r?;
            if let Some(m) = decode_opt_key(&encoded) {
                models.insert(m.to_string());
            }
        }
    }
    for range in [bounds.left_raw, bounds.right_raw].into_iter().flatten() {
        let (clause, args) = super::where_clause(&f.with_range(range.0, range.1), calls);
        let mut stmt = conn.prepare(&format!(
            "SELECT DISTINCT r.model FROM requests r WHERE {clause} AND r.model IS NOT NULL"
        ))?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| r.get::<_, String>(0))?;
        for r in rows {
            models.insert(r?);
        }
    }
    Ok(models.into_iter().collect())
}
