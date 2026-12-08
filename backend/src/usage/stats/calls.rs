use rusqlite::{types::Value, Connection};
use serde::Serialize;
use super::*;

#[derive(Debug, Serialize)]
pub struct CallRow {
    /// 本次请求的单价快照（用于费用拆解）；无价目时为 None
    pub price: Option<PriceSnapshot>,
    pub id: i64,
    pub call_id: String,
    pub source: String,
    pub ts: i64,
    pub platform: String,
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub served_model: Option<String>,
    pub session_id: Option<String>,
    pub fresh_input: Option<i64>,
    pub cache_read: Option<i64>,
    pub cache_write: Option<i64>,
    pub cache_write_1h: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<i64>,
    pub output: Option<i64>,
    pub total: Option<i64>,
    pub cost: Option<f64>,
    pub billing_mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unpriced_reason: Option<String>,
    pub effort: Option<String>,
    pub duration_ms: Option<i64>,
    pub first_token_ms: Option<i64>,
    pub status_code: Option<i64>,
    /// 上游错误或原生 `failed`；**不含取消**
    pub failed: bool,
    /// 原生来源明确标记的取消；与 `failed` 互斥
    pub cancelled: bool,
    pub unknown: bool,
    /// 这条调用归到的已存连接（`exact` / `mapped`）；归不出唯一结论时是 `platform` 档。
    pub attribution: crate::attribution::AttributionView,
}

impl From<Req> for CallRow {
    fn from(r: Req) -> Self {
        Self {
            price: r.price,
            id: r.id,
            call_id: r.call_id,
            source: r.source,
            ts: r.ts,
            platform: r.platform,
            model: r.model,
            upstream_model: r.upstream_model,
            served_model: r.served_model,
            session_id: r.session_id,
            fresh_input: r.fresh_input,
            cache_read: r.cache_read,
            cache_write: r.cache_write,
            cache_write_1h: r.cache_write_1h,
            reasoning: r.reasoning,
            tool: r.tool,
            output: r.output,
            total: r.total,
            cost: r.cost,
            billing_mode: r.billing_mode.as_str().to_string(),
            unpriced_reason: r.unpriced_reason.map(str::to_string),
            effort: r.effort,
            duration_ms: r.duration_ms,
            first_token_ms: r.first_token_ms,
            status_code: r.status_code,
            failed: r.failed,
            cancelled: r.cancelled,
            unknown: r.unknown,
            attribution: r.attribution,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct CallPage {
    pub rows: Vec<CallRow>,
    pub total_count: i64,
    pub unpriced_count: i64,
    pub page: u32,
    pub page_size: u32,
    pub page_count: u32,
    /// 当前区间、供应商与账号下出现过的模型，供「全部模型」下拉使用
    pub models: Vec<String>,
}

pub const CALL_PAGE_SIZE: u32 = 20;

fn scope_allows(mode: crate::pricing::BillingMode, scope: Option<&str>) -> bool {
    match scope {
        Some("api") => mode == crate::pricing::BillingMode::Api,
        Some("subscription") => mode == crate::pricing::BillingMode::Subscription,
        _ => true,
    }
}

fn count_via_raw_group(
    conn: &Connection,
    f: &StatsFilter,
    eval: &mut hybrid::EvalCache,
) -> rusqlite::Result<(i64, i64)> {
    let (clause, args) = where_clause(f, true);
    let sql = format!(
        "SELECT r.platform, r.model, r.upstream_model, r.served_model,
                r.connection_id, r.attribution_source, r.provider_key,
                (r.input_known != 0 AND r.output_known != 0) AS io_known,
                COUNT(*)
         FROM requests r
         WHERE {clause}
         GROUP BY r.platform, r.model, r.upstream_model, r.served_model,
                  r.connection_id, r.attribution_source, r.provider_key, io_known"
    );
    let scope = f.billing_scope.as_deref();
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, Option<String>>(6)?,
            r.get::<_, i64>(7)? != 0,
            r.get::<_, i64>(8)?,
        ))
    })?;
    let (mut total_count, mut unpriced_count) = (0i64, 0i64);
    for row in rows {
        let (plat, model, up, served, cid, attr_src, prov, io_known, cnt) = row?;
        let eid = eval.resolve_id(
            &plat,
            model.as_deref(),
            up.as_deref(),
            served.as_deref(),
            cid.as_deref(),
            attr_src.as_deref(),
            prov.as_deref(),
        );
        let entry = eval.get(eid);
        if !scope_allows(entry.spec.billing_mode, scope) {
            continue;
        }
        total_count += cnt;
        if !(io_known && entry.spec.is_priced_when_io_known()) {
            unpriced_count += cnt;
        }
    }
    Ok((total_count, unpriced_count))
}

fn count_via_hybrid(
    conn: &Connection,
    f: &StatsFilter,
    eval: &mut hybrid::EvalCache,
) -> rusqlite::Result<(i64, i64)> {
    let bounds = hybrid::HourBoundaries::new(f.start, f.end);
    let scope = f.billing_scope.as_deref();
    let (mut total_count, mut unpriced_count) = (0i64, 0i64);

    if let Some((hs, he)) = bounds.rollup_hours {
        let (clause, args) = hybrid::rollup_where_clause(f, hs, he, true);
        let sql = format!(
            "SELECT platform, model, upstream_model, served_model,
                    connection_id, attribution_source, provider_key,
                    ((usage_mask & 3) = 3) AS io_known,
                    SUM(requests)
             FROM usage_utc_hourly_rollup
             WHERE {clause}
             GROUP BY platform, model, upstream_model, served_model,
                      connection_id, attribution_source, provider_key, io_known"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, i64>(7)? != 0,
                r.get::<_, i64>(8)?,
            ))
        })?;
        for row in rows {
            let (plat, m_enc, u_enc, s_enc, c_enc, a_enc, p_enc, io_known, cnt) = row?;
            let eid = eval.resolve_id(
                &plat,
                crate::db::rollup::decode_opt_key(&m_enc),
                crate::db::rollup::decode_opt_key(&u_enc),
                crate::db::rollup::decode_opt_key(&s_enc),
                crate::db::rollup::decode_opt_key(&c_enc),
                crate::db::rollup::decode_opt_key(&a_enc),
                crate::db::rollup::decode_opt_key(&p_enc),
            );
            let entry = eval.get(eid);
            if !scope_allows(entry.spec.billing_mode, scope) {
                continue;
            }
            total_count += cnt;
            if !(io_known && entry.spec.is_priced_when_io_known()) {
                unpriced_count += cnt;
            }
        }
    }

    for range in [bounds.left_raw, bounds.right_raw].into_iter().flatten() {
        let sub = f.with_range(range.0, range.1);
        let (t, u) = count_via_raw_group(conn, &sub, eval)?;
        total_count += t;
        unpriced_count += u;
    }
    Ok((total_count, unpriced_count))
}

const SELECT_CALL_COLS: &str =
    "SELECT r.id, r.dedup_key, r.platform, r.model, r.ts, r.session_id,
            r.input_tokens, r.output_tokens, r.cache_read_tokens, r.cache_write_tokens, r.total_tokens,
            r.input_known, r.output_known, r.cache_read_known, r.cache_write_known, r.total_known,
            r.input_semantics, r.effort, r.duration_ms, r.first_token_ms, r.status_code, r.native_outcome,
            m.reasoning, m.tool, r.connection_id, r.provider_key,
            r.source, r.upstream_model, r.served_model, r.cache_write_1h_tokens, m.credits,
            r.attribution_source
     FROM requests r LEFT JOIN request_metrics m ON m.request_id = r.id";

fn fetch_page_rows(
    conn: &Connection,
    f: &StatsFilter,
    offset: usize,
    eval: &mut hybrid::EvalCache,
) -> rusqlite::Result<Vec<CallRow>> {
    let (clause, mut args) = where_clause(f, true);
    let scope = f.billing_scope.as_deref();
    if matches!(scope, None | Some("all")) {
        let sql = format!(
            "{SELECT_CALL_COLS} WHERE {clause} ORDER BY r.ts DESC, r.id DESC LIMIT ? OFFSET ?"
        );
        args.push(Value::Integer(i64::from(CALL_PAGE_SIZE)));
        args.push(Value::Integer(offset as i64));
        let reqs = super::query::map_raw_reqs(conn, &sql, args, eval, true, None)?;
        return Ok(reqs.into_iter().map(CallRow::from).collect());
    }

    // 带 billing_scope 时按索引顺序扫出当前页的 20 个 id，再按主键拉回完整行并计价。
    let scan_sql = format!(
        "SELECT r.id, r.platform, r.model, r.connection_id, r.attribution_source, r.provider_key
         FROM requests r
         WHERE {clause}
         ORDER BY r.ts DESC, r.id DESC"
    );
    let mut stmt = conn.prepare(&scan_sql)?;
    let iter = stmt.query_map(rusqlite::params_from_iter(args), |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, Option<String>>(5)?,
        ))
    })?;
    let mut matched_ids = Vec::with_capacity(CALL_PAGE_SIZE as usize);
    let mut seen = 0usize;
    for row in iter {
        let (id, plat, model, cid, attr_src, prov) = row?;
        let eid = eval.resolve_id(
            &plat,
            model.as_deref(),
            None,
            None,
            cid.as_deref(),
            attr_src.as_deref(),
            prov.as_deref(),
        );
        if !scope_allows(eval.get(eid).spec.billing_mode, scope) {
            continue;
        }
        if seen >= offset {
            matched_ids.push(id);
            if matched_ids.len() == CALL_PAGE_SIZE as usize {
                break;
            }
        }
        seen += 1;
    }
    if matched_ids.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = vec!["?"; matched_ids.len()].join(",");
    let fetch_sql = format!(
        "{SELECT_CALL_COLS} WHERE r.id IN ({placeholders}) ORDER BY r.ts DESC, r.id DESC"
    );
    let id_args: Vec<Value> = matched_ids.into_iter().map(Value::Integer).collect();
    let reqs = super::query::map_raw_reqs(conn, &fetch_sql, id_args, eval, true, None)?;
    Ok(reqs.into_iter().map(CallRow::from).collect())
}

pub fn calls(conn: &Connection, f: &StatsFilter, page: u32) -> rusqlite::Result<CallPage> {
    let mut eval = hybrid::EvalCache::load(conn);
    let has_search = f.search.as_deref().map(str::trim).is_some_and(|s| !s.is_empty());
    let (total_count, unpriced_count) = if has_search {
        count_via_raw_group(conn, f, &mut eval)?
    } else {
        count_via_hybrid(conn, f, &mut eval)?
    };
    let page_count = (total_count as u32).div_ceil(CALL_PAGE_SIZE).max(1);
    let page = page.clamp(1, page_count);
    let rows = if total_count == 0 {
        Vec::new()
    } else {
        fetch_page_rows(conn, f, ((page - 1) * CALL_PAGE_SIZE) as usize, &mut eval)?
    };
    let models = hybrid::collect_distinct_models_hybrid(
        conn,
        &StatsFilter { model: None, status: None, search: None, ..f.clone() },
        true,
    )?;
    Ok(CallPage { rows, total_count, unpriced_count, page, page_size: CALL_PAGE_SIZE, page_count, models })
}

#[cfg(test)]
pub(crate) fn calls_legacy(conn: &Connection, f: &StatsFilter, page: u32) -> rusqlite::Result<CallPage> {
    let reqs = load(conn, f, true, true)?;
    let total_count = reqs.len() as i64;
    let page_count = (reqs.len() as u32).div_ceil(CALL_PAGE_SIZE).max(1);
    let page = page.clamp(1, page_count);
    let unpriced_count = reqs.iter().filter(|r| r.cost.is_none()).count() as i64;
    let rows = reqs
        .into_iter()
        .skip(((page - 1) * CALL_PAGE_SIZE) as usize)
        .take(CALL_PAGE_SIZE as usize)
        .map(CallRow::from)
        .collect();
    let (clause, args) = where_clause(&StatsFilter { model: None, status: None, search: None, ..f.clone() }, true);
    let mut stmt = conn.prepare(&format!("SELECT DISTINCT r.model FROM requests r WHERE {clause} AND r.model IS NOT NULL ORDER BY r.model"))?;
    let models = stmt.query_map(rusqlite::params_from_iter(args), |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(CallPage { rows, total_count, unpriced_count, page, page_size: CALL_PAGE_SIZE, page_count, models })
}
