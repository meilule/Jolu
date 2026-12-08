//! 物化汇总表（`usage_utc_hourly_rollup` 与 `session_summary`）与触发器/增量迁移（v2）。
//!
//! - `usage_utc_hourly_rollup` 按 UTC 整点小时 + 统计维度物化聚合作业，供 `overview` / `activity` / `calls` 边界混合查询；
//! - `session_summary` 维护每个 `(platform, session_id)` 的聚合统计（不触碰 `sessions` 表行数），供 `sessions::list` 毫秒级读取；
//! - 触发器在 `requests` 与 `request_metrics` 的 INSERT / UPDATE / DELETE 上保持两表与源表严格一致。

use rusqlite::Connection;

pub(crate) const HOUR_MS: i64 = 3_600_000;

/// 统一编码可空字符串列进复合主键：`NULL` → `''`，`Some(s)` → `'=' || s`，避免 `WITHOUT ROWID` 主键拒收 NULL，同时严格区分 `NULL` 与空串 `""`。
pub(crate) fn encode_opt_key(v: Option<&str>) -> String {
    match v {
        None => String::new(),
        Some(s) => format!("={s}"),
    }
}

pub(crate) fn decode_opt_key(s: &str) -> Option<&str> {
    s.strip_prefix('=')
}

const KEY_MODEL: &str = "CASE WHEN model IS NULL THEN '' ELSE '=' || model END";
const KEY_UPSTREAM: &str = "CASE WHEN upstream_model IS NULL THEN '' ELSE '=' || upstream_model END";
const KEY_SERVED: &str = "CASE WHEN served_model IS NULL THEN '' ELSE '=' || served_model END";
const KEY_CONN: &str = "CASE WHEN connection_id IS NULL THEN '' ELSE '=' || connection_id END";
const KEY_ATTR_SRC: &str = "CASE WHEN attribution_source IS NULL THEN '' ELSE '=' || attribution_source END";
const KEY_PROV: &str = "CASE WHEN provider_key IS NULL THEN '' ELSE '=' || provider_key END";

const HOUR_EXPR: &str = "CASE WHEN ts >= 0 THEN ts / 3600000 ELSE (ts - 3599999) / 3600000 END";

const STATUS_EXPR: &str = "CASE
    WHEN COALESCE(native_outcome, '') = 'cancelled' THEN 'cancelled'
    WHEN (status_code IS NOT NULL AND (status_code < 200 OR status_code >= 300))
      OR COALESCE(native_outcome, '') = 'failed' THEN 'error'
    WHEN COALESCE(native_outcome, '') = 'unknown' THEN 'unknown'
    ELSE 'success'
END";

const DEGEN_EXPR: &str = "CASE
    WHEN platform = 'claude' AND input_known = 1 AND input_tokens = 0
     AND output_known = 1 AND output_tokens = 0
     AND (cache_read_known = 0 OR cache_write_known = 0 OR (COALESCE(model, '') = '<synthetic>' AND COALESCE(total_tokens, 0) = 0))
    THEN 1 ELSE 0
END";

const MASK_EXPR: &str = "(CASE WHEN input_known != 0 THEN 1 ELSE 0 END)
    + (CASE WHEN output_known != 0 THEN 2 ELSE 0 END)
    + (CASE WHEN cache_read_known != 0 THEN 4 ELSE 0 END)
    + (CASE WHEN cache_write_known != 0 THEN 8 ELSE 0 END)
    + (CASE WHEN total_known != 0 THEN 16 ELSE 0 END)";

const FRESH_IN_EXPR: &str = "CASE
    WHEN input_semantics = 'includes_cache' AND input_known != 0 AND cache_read_known != 0
      THEN MAX(input_tokens - cache_read_tokens - CASE WHEN cache_write_known != 0 THEN cache_write_tokens ELSE 0 END, 0)
    WHEN input_semantics = 'excludes_cache' AND input_known != 0
      THEN input_tokens
    ELSE 0
END";

const HIT_READ_EXPR: &str = "CASE
    WHEN input_semantics IN ('includes_cache', 'excludes_cache') AND input_known != 0 AND cache_read_known != 0
      THEN cache_read_tokens
    ELSE 0
END";

const HIT_DENOM_EXPR: &str = "CASE
    WHEN input_semantics = 'includes_cache' AND input_known != 0 AND cache_read_known != 0
      THEN input_tokens
    WHEN input_semantics = 'excludes_cache' AND input_known != 0 AND cache_read_known != 0
      THEN input_tokens + cache_read_tokens + CASE WHEN cache_write_known != 0 THEN cache_write_tokens ELSE 0 END
    ELSE 0
END";

const CW_POS_EXPR: &str = "CASE WHEN cache_write_known != 0 THEN MAX(cache_write_tokens, 0) ELSE 0 END";
const CR_POS_EXPR: &str = "CASE WHEN cache_read_known != 0 THEN MAX(cache_read_tokens, 0) ELSE 0 END";
const CW_1H_EXPR: &str = "MIN(MAX(COALESCE(cache_write_1h_tokens, 0), 0), CASE WHEN cache_write_known != 0 THEN MAX(cache_write_tokens, 0) ELSE 0 END)";

fn p_fresh_sql(prefix: &str) -> String {
    let cw = format!("CASE WHEN {prefix}cache_write_known != 0 THEN MAX({prefix}cache_write_tokens, 0) ELSE 0 END");
    let cr = format!("CASE WHEN {prefix}cache_read_known != 0 THEN MAX({prefix}cache_read_tokens, 0) ELSE 0 END");
    format!(
        "CASE WHEN {prefix}input_known != 0 AND {prefix}output_known != 0 THEN
            CASE
                WHEN {prefix}input_semantics = 'includes_cache' THEN MAX({prefix}input_tokens - ({cr}) - ({cw}), 0)
                WHEN {prefix}input_semantics = 'excludes_cache' THEN MAX({prefix}input_tokens, 0)
                WHEN {prefix}platform = 'codex' THEN MAX({prefix}input_tokens - ({cr}) - ({cw}), 0)
                WHEN {prefix}platform = 'gemini' THEN MAX({prefix}input_tokens - ({cr}), 0)
                ELSE MAX({prefix}input_tokens, 0)
            END
         ELSE 0 END"
    )
}

fn prompt_tokens_sql(prefix: &str) -> String {
    let pf = p_fresh_sql(prefix);
    let cr = format!("CASE WHEN {prefix}input_known != 0 AND {prefix}output_known != 0 AND {prefix}cache_read_known != 0 THEN MAX({prefix}cache_read_tokens, 0) ELSE 0 END");
    let cw = format!("CASE WHEN {prefix}input_known != 0 AND {prefix}output_known != 0 AND {prefix}cache_write_known != 0 THEN MAX({prefix}cache_write_tokens, 0) ELSE 0 END");
    format!("(({pf}) + ({cr}) + ({cw}))")
}

fn ctx_bucket_sql(prefix: &str) -> String {
    let pt = prompt_tokens_sql(prefix);
    format!(
        "CASE
            WHEN {prefix}input_known != 0 AND {prefix}output_known != 0 AND ({pt}) > 272000 THEN 4
            WHEN {prefix}input_known != 0 AND {prefix}output_known != 0 AND ({pt}) > 200000 THEN 3
            WHEN {prefix}input_known != 0 AND {prefix}output_known != 0 AND ({pt}) > 128000 THEN 2
            WHEN {prefix}input_known != 0 AND {prefix}output_known != 0 AND ({pt}) > 32000 THEN 1
            ELSE 0
         END"
    )
}

fn prefix_sql(expr: &str, prefix: &str) -> String {
    let mut out = expr.to_string();
    for col in [
        "ts",
        "platform",
        "model",
        "upstream_model",
        "served_model",
        "connection_id",
        "attribution_source",
        "provider_key",
        "input_semantics",
        "native_outcome",
        "status_code",
        "input_tokens",
        "output_tokens",
        "cache_read_tokens",
        "cache_write_tokens",
        "cache_write_1h_tokens",
        "total_tokens",
        "input_known",
        "output_known",
        "cache_read_known",
        "cache_write_known",
        "total_known",
        "duration_ms",
        "source",
    ] {
        // 仅替换独立列名边界（简单占位：本文件中的常量表达式均无列名前缀冲突）
        out = replace_ident(&out, col, &format!("{prefix}{col}"));
    }
    out
}

fn replace_ident(haystack: &str, ident: &str, replacement: &str) -> String {
    let bytes = haystack.as_bytes();
    let ibytes = ident.as_bytes();
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut out = String::with_capacity(haystack.len() + 32);
    let mut i = 0;
    let mut in_quote = false;
    while i < bytes.len() {
        if bytes[i] == b'\'' {
            in_quote = !in_quote;
            out.push('\'');
            i += 1;
            continue;
        }
        if !in_quote
            && i + ibytes.len() <= bytes.len()
            && &bytes[i..i + ibytes.len()] == ibytes
        {
            let prev_ok = i == 0 || !is_word(bytes[i - 1]);
            let next_ok = i + ibytes.len() == bytes.len() || !is_word(bytes[i + ibytes.len()]);
            if prev_ok && next_ok {
                out.push_str(replacement);
                i += ibytes.len();
                continue;
            }
        }
        let ch = haystack[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// 返回与 `usage_utc_hourly_rollup` 复合主键（`status_kind`、`usage_mask`、`ctx_bucket`）完全一致的 SQL 过滤片段。
pub(crate) fn slice_dim_where_sql(prefix: &str) -> String {
    let st = prefix_sql(STATUS_EXPR, prefix);
    let mk = prefix_sql(MASK_EXPR, prefix);
    let cb = ctx_bucket_sql(prefix);
    format!("({st}) = ? AND ({mk}) = ? AND ({cb}) = ?")
}

fn rollup_upsert_from_row(prefix: &str, m_prefix: &str, has_metrics_lookup: bool) -> String {
    let hour = prefix_sql(HOUR_EXPR, prefix);
    let km = prefix_sql(KEY_MODEL, prefix);
    let ku = prefix_sql(KEY_UPSTREAM, prefix);
    let ks = prefix_sql(KEY_SERVED, prefix);
    let kc = prefix_sql(KEY_CONN, prefix);
    let ka = prefix_sql(KEY_ATTR_SRC, prefix);
    let kp = prefix_sql(KEY_PROV, prefix);
    let st = prefix_sql(STATUS_EXPR, prefix);
    let dg = prefix_sql(DEGEN_EXPR, prefix);
    let mk = prefix_sql(MASK_EXPR, prefix);
    let cb = ctx_bucket_sql(prefix);
    let fi = prefix_sql(FRESH_IN_EXPR, prefix);
    let hr = prefix_sql(HIT_READ_EXPR, prefix);
    let hd = prefix_sql(HIT_DENOM_EXPR, prefix);
    let cw_pos = prefix_sql(CW_POS_EXPR, prefix);
    let cr_pos = prefix_sql(CR_POS_EXPR, prefix);
    let cw_1h = prefix_sql(CW_1H_EXPR, prefix);
    let pf = p_fresh_sql(prefix);
    let pt = prompt_tokens_sql(prefix);

    let (m_reason, m_tool, m_cred, m_cred_cnt, m_extra) = if has_metrics_lookup {
        let m_sub = format!("FROM request_metrics rm WHERE rm.request_id = {prefix}id");
        (
            format!("CASE WHEN {prefix}input_known != 0 AND {prefix}output_known != 0 THEN COALESCE((SELECT MAX(COALESCE(rm.reasoning, 0), 0) {m_sub}), 0) ELSE 0 END"),
            format!("CASE WHEN {prefix}input_known != 0 AND {prefix}output_known != 0 THEN COALESCE((SELECT MAX(COALESCE(rm.tool, 0), 0) {m_sub}), 0) ELSE 0 END"),
            format!("COALESCE((SELECT CASE WHEN typeof(rm.credits) IN ('real','integer') AND rm.credits > 0.0 AND rm.credits < 1e308 THEN rm.credits ELSE 0.0 END {m_sub}), 0.0)"),
            format!("COALESCE((SELECT CASE WHEN typeof(rm.credits) IN ('real','integer') AND rm.credits > 0.0 AND rm.credits < 1e308 THEN 1 ELSE 0 END {m_sub}), 0)"),
            format!("CASE WHEN {prefix}input_known = 0 AND {prefix}output_known = 0 AND {prefix}cache_read_known = 0 AND {prefix}cache_write_known = 0 AND {prefix}total_known = 0 AND EXISTS(SELECT 1 {m_sub} AND (rm.reasoning IS NOT NULL OR rm.tool IS NOT NULL)) THEN 1 ELSE 0 END"),
        )
    } else {
        (
            format!("CASE WHEN {prefix}input_known != 0 AND {prefix}output_known != 0 THEN MAX(COALESCE({m_prefix}reasoning, 0), 0) ELSE 0 END"),
            format!("CASE WHEN {prefix}input_known != 0 AND {prefix}output_known != 0 THEN MAX(COALESCE({m_prefix}tool, 0), 0) ELSE 0 END"),
            format!("CASE WHEN typeof({m_prefix}credits) IN ('real','integer') AND {m_prefix}credits > 0.0 AND {m_prefix}credits < 1e308 THEN {m_prefix}credits ELSE 0.0 END"),
            format!("CASE WHEN typeof({m_prefix}credits) IN ('real','integer') AND {m_prefix}credits > 0.0 AND {m_prefix}credits < 1e308 THEN 1 ELSE 0 END"),
            format!("CASE WHEN {prefix}input_known = 0 AND {prefix}output_known = 0 AND {prefix}cache_read_known = 0 AND {prefix}cache_write_known = 0 AND {prefix}total_known = 0 AND ({m_prefix}reasoning IS NOT NULL OR {m_prefix}tool IS NOT NULL) THEN 1 ELSE 0 END"),
        )
    };

    format!(
        "INSERT INTO usage_utc_hourly_rollup(
            hour_utc, platform, model, upstream_model, served_model,
            connection_id, attribution_source, provider_key, input_semantics,
            status_kind, is_degenerate, usage_mask, ctx_bucket,
            requests, gateway_requests,
            fresh_input_sum, output_sum, cache_read_sum, cache_write_sum, total_sum,
            cache_hit_read_sum, cache_hit_denom_sum,
            duration_sum, duration_count,
            p_fresh_input_sum, p_output_sum, p_cache_read_sum, p_cache_write_5m_sum, p_cache_write_1h_sum,
            reasoning_sum, tool_sum, credits_sum, credited_requests, extra_usage_count,
            min_prompt_tokens, max_prompt_tokens, max_ts
        ) VALUES (
            {hour}, {prefix}platform, {km}, {ku}, {ks},
            {kc}, {ka}, {kp}, {prefix}input_semantics,
            {st}, {dg}, {mk}, {cb},
            1, CASE WHEN {prefix}source LIKE 'gateway%' THEN 1 ELSE 0 END,
            {fi},
            CASE WHEN {prefix}output_known != 0 THEN {prefix}output_tokens ELSE 0 END,
            CASE WHEN {prefix}cache_read_known != 0 THEN {prefix}cache_read_tokens ELSE 0 END,
            CASE WHEN {prefix}cache_write_known != 0 THEN {prefix}cache_write_tokens ELSE 0 END,
            CASE WHEN {prefix}total_known != 0 THEN {prefix}total_tokens ELSE 0 END,
            {hr}, {hd},
            COALESCE({prefix}duration_ms, 0), CASE WHEN {prefix}duration_ms IS NOT NULL THEN 1 ELSE 0 END,
            {pf},
            CASE WHEN {prefix}input_known != 0 AND {prefix}output_known != 0 THEN MAX({prefix}output_tokens, 0) ELSE 0 END,
            CASE WHEN {prefix}input_known != 0 AND {prefix}output_known != 0 THEN ({cr_pos}) ELSE 0 END,
            CASE WHEN {prefix}input_known != 0 AND {prefix}output_known != 0 THEN (({cw_pos}) - ({cw_1h})) ELSE 0 END,
            CASE WHEN {prefix}input_known != 0 AND {prefix}output_known != 0 THEN ({cw_1h}) ELSE 0 END,
            {m_reason}, {m_tool}, {m_cred}, {m_cred_cnt}, {m_extra},
            {pt}, {pt}, {prefix}ts
        )
        ON CONFLICT(
            hour_utc, platform, model, upstream_model, served_model,
            connection_id, attribution_source, provider_key, input_semantics,
            status_kind, is_degenerate, usage_mask, ctx_bucket
        ) DO UPDATE SET
            requests = usage_utc_hourly_rollup.requests + 1,
            gateway_requests = usage_utc_hourly_rollup.gateway_requests + excluded.gateway_requests,
            fresh_input_sum = usage_utc_hourly_rollup.fresh_input_sum + excluded.fresh_input_sum,
            output_sum = usage_utc_hourly_rollup.output_sum + excluded.output_sum,
            cache_read_sum = usage_utc_hourly_rollup.cache_read_sum + excluded.cache_read_sum,
            cache_write_sum = usage_utc_hourly_rollup.cache_write_sum + excluded.cache_write_sum,
            total_sum = usage_utc_hourly_rollup.total_sum + excluded.total_sum,
            cache_hit_read_sum = usage_utc_hourly_rollup.cache_hit_read_sum + excluded.cache_hit_read_sum,
            cache_hit_denom_sum = usage_utc_hourly_rollup.cache_hit_denom_sum + excluded.cache_hit_denom_sum,
            duration_sum = usage_utc_hourly_rollup.duration_sum + excluded.duration_sum,
            duration_count = usage_utc_hourly_rollup.duration_count + excluded.duration_count,
            p_fresh_input_sum = usage_utc_hourly_rollup.p_fresh_input_sum + excluded.p_fresh_input_sum,
            p_output_sum = usage_utc_hourly_rollup.p_output_sum + excluded.p_output_sum,
            p_cache_read_sum = usage_utc_hourly_rollup.p_cache_read_sum + excluded.p_cache_read_sum,
            p_cache_write_5m_sum = usage_utc_hourly_rollup.p_cache_write_5m_sum + excluded.p_cache_write_5m_sum,
            p_cache_write_1h_sum = usage_utc_hourly_rollup.p_cache_write_1h_sum + excluded.p_cache_write_1h_sum,
            reasoning_sum = usage_utc_hourly_rollup.reasoning_sum + excluded.reasoning_sum,
            tool_sum = usage_utc_hourly_rollup.tool_sum + excluded.tool_sum,
            credits_sum = usage_utc_hourly_rollup.credits_sum + excluded.credits_sum,
            credited_requests = usage_utc_hourly_rollup.credited_requests + excluded.credited_requests,
            extra_usage_count = usage_utc_hourly_rollup.extra_usage_count + excluded.extra_usage_count,
            min_prompt_tokens = CASE WHEN usage_utc_hourly_rollup.min_prompt_tokens < 0 THEN -1 ELSE MIN(usage_utc_hourly_rollup.min_prompt_tokens, excluded.min_prompt_tokens) END,
            max_prompt_tokens = CASE WHEN usage_utc_hourly_rollup.min_prompt_tokens < 0 THEN -1 ELSE MAX(usage_utc_hourly_rollup.max_prompt_tokens, excluded.max_prompt_tokens) END,
            max_ts = CASE WHEN usage_utc_hourly_rollup.max_ts < 0 THEN -1 ELSE MAX(usage_utc_hourly_rollup.max_ts, excluded.max_ts) END;"
    )
}

fn rollup_subtract_from_row(prefix: &str) -> String {
    let hour = prefix_sql(HOUR_EXPR, prefix);
    let km = prefix_sql(KEY_MODEL, prefix);
    let ku = prefix_sql(KEY_UPSTREAM, prefix);
    let ks = prefix_sql(KEY_SERVED, prefix);
    let kc = prefix_sql(KEY_CONN, prefix);
    let ka = prefix_sql(KEY_ATTR_SRC, prefix);
    let kp = prefix_sql(KEY_PROV, prefix);
    let st = prefix_sql(STATUS_EXPR, prefix);
    let dg = prefix_sql(DEGEN_EXPR, prefix);
    let mk = prefix_sql(MASK_EXPR, prefix);
    let cb = ctx_bucket_sql(prefix);
    let fi = prefix_sql(FRESH_IN_EXPR, prefix);
    let hr = prefix_sql(HIT_READ_EXPR, prefix);
    let hd = prefix_sql(HIT_DENOM_EXPR, prefix);
    let cw_pos = prefix_sql(CW_POS_EXPR, prefix);
    let cr_pos = prefix_sql(CR_POS_EXPR, prefix);
    let cw_1h = prefix_sql(CW_1H_EXPR, prefix);
    let pf = p_fresh_sql(prefix);
    let pt = prompt_tokens_sql(prefix);

    let m_sub = format!("FROM request_metrics rm WHERE rm.request_id = {prefix}id");
    let m_reason = format!("CASE WHEN {prefix}input_known != 0 AND {prefix}output_known != 0 THEN COALESCE((SELECT MAX(COALESCE(rm.reasoning, 0), 0) {m_sub}), 0) ELSE 0 END");
    let m_tool = format!("CASE WHEN {prefix}input_known != 0 AND {prefix}output_known != 0 THEN COALESCE((SELECT MAX(COALESCE(rm.tool, 0), 0) {m_sub}), 0) ELSE 0 END");
    let m_cred = format!("COALESCE((SELECT CASE WHEN typeof(rm.credits) IN ('real','integer') AND rm.credits > 0.0 AND rm.credits < 1e308 THEN rm.credits ELSE 0.0 END {m_sub}), 0.0)");
    let m_cred_cnt = format!("COALESCE((SELECT CASE WHEN typeof(rm.credits) IN ('real','integer') AND rm.credits > 0.0 AND rm.credits < 1e308 THEN 1 ELSE 0 END {m_sub}), 0)");
    let m_extra = format!("CASE WHEN {prefix}input_known = 0 AND {prefix}output_known = 0 AND {prefix}cache_read_known = 0 AND {prefix}cache_write_known = 0 AND {prefix}total_known = 0 AND EXISTS(SELECT 1 {m_sub} AND (rm.reasoning IS NOT NULL OR rm.tool IS NOT NULL)) THEN 1 ELSE 0 END");

    let key_where = format!(
        "hour_utc = {hour} AND platform = {prefix}platform AND model = {km} AND upstream_model = {ku}
         AND served_model = {ks} AND connection_id = {kc} AND attribution_source = {ka}
         AND provider_key = {kp} AND input_semantics = {prefix}input_semantics
         AND status_kind = {st} AND is_degenerate = {dg} AND usage_mask = {mk} AND ctx_bucket = {cb}"
    );

    format!(
        "UPDATE usage_utc_hourly_rollup SET
            requests = requests - 1,
            gateway_requests = gateway_requests - (CASE WHEN {prefix}source LIKE 'gateway%' THEN 1 ELSE 0 END),
            fresh_input_sum = fresh_input_sum - ({fi}),
            output_sum = output_sum - (CASE WHEN {prefix}output_known != 0 THEN {prefix}output_tokens ELSE 0 END),
            cache_read_sum = cache_read_sum - (CASE WHEN {prefix}cache_read_known != 0 THEN {prefix}cache_read_tokens ELSE 0 END),
            cache_write_sum = cache_write_sum - (CASE WHEN {prefix}cache_write_known != 0 THEN {prefix}cache_write_tokens ELSE 0 END),
            total_sum = total_sum - (CASE WHEN {prefix}total_known != 0 THEN {prefix}total_tokens ELSE 0 END),
            cache_hit_read_sum = cache_hit_read_sum - ({hr}),
            cache_hit_denom_sum = cache_hit_denom_sum - ({hd}),
            duration_sum = duration_sum - COALESCE({prefix}duration_ms, 0),
            duration_count = duration_count - (CASE WHEN {prefix}duration_ms IS NOT NULL THEN 1 ELSE 0 END),
            p_fresh_input_sum = p_fresh_input_sum - ({pf}),
            p_output_sum = p_output_sum - (CASE WHEN {prefix}input_known != 0 AND {prefix}output_known != 0 THEN MAX({prefix}output_tokens, 0) ELSE 0 END),
            p_cache_read_sum = p_cache_read_sum - (CASE WHEN {prefix}input_known != 0 AND {prefix}output_known != 0 THEN ({cr_pos}) ELSE 0 END),
            p_cache_write_5m_sum = p_cache_write_5m_sum - (CASE WHEN {prefix}input_known != 0 AND {prefix}output_known != 0 THEN (({cw_pos}) - ({cw_1h})) ELSE 0 END),
            p_cache_write_1h_sum = p_cache_write_1h_sum - (CASE WHEN {prefix}input_known != 0 AND {prefix}output_known != 0 THEN ({cw_1h}) ELSE 0 END),
            reasoning_sum = reasoning_sum - ({m_reason}),
            tool_sum = tool_sum - ({m_tool}),
            credited_requests = credited_requests - ({m_cred_cnt}),
            credits_sum = CASE WHEN credited_requests - ({m_cred_cnt}) <= 0 THEN 0.0 ELSE MAX(0.0, credits_sum - ({m_cred})) END,
            extra_usage_count = extra_usage_count - ({m_extra}),
            min_prompt_tokens = CASE WHEN min_prompt_tokens = ({pt}) OR max_prompt_tokens = ({pt}) THEN -1 ELSE min_prompt_tokens END,
            max_prompt_tokens = CASE WHEN min_prompt_tokens = ({pt}) OR max_prompt_tokens = ({pt}) THEN -1 ELSE max_prompt_tokens END,
            max_ts = CASE WHEN max_ts = {prefix}ts THEN -1 ELSE max_ts END
         WHERE {key_where};
         DELETE FROM usage_utc_hourly_rollup WHERE {key_where} AND requests <= 0;"
    )
}

fn session_upsert_sql(prefix: &str) -> String {
    let fi_val = format!("CASE {prefix}input_semantics WHEN 'includes_cache' THEN MAX({prefix}input_tokens - {prefix}cache_read_tokens, 0) WHEN 'excludes_cache' THEN {prefix}input_tokens ELSE 0 END");
    let fi_known = format!("CASE {prefix}input_semantics WHEN 'includes_cache' THEN {prefix}input_known * {prefix}cache_read_known WHEN 'excludes_cache' THEN {prefix}input_known ELSE 0 END");
    format!(
        "INSERT INTO session_summary(
            platform, session_id, first_ts, last_ts, req_count,
            fresh_input_sum, fresh_input_known_count,
            cache_read_sum, cache_read_known_count,
            cache_write_sum, cache_write_known_count,
            output_sum, output_known_count,
            null_conn_count, min_conn, max_conn, zcode_native_count
        ) VALUES (
            {prefix}platform, {prefix}session_id, {prefix}ts, {prefix}ts, 1,
            {fi_val}, {fi_known},
            {prefix}cache_read_tokens, CASE WHEN {prefix}cache_read_known != 0 THEN 1 ELSE 0 END,
            {prefix}cache_write_tokens, CASE WHEN {prefix}cache_write_known != 0 THEN 1 ELSE 0 END,
            {prefix}output_tokens, CASE WHEN {prefix}output_known != 0 THEN 1 ELSE 0 END,
            CASE WHEN {prefix}connection_id IS NULL THEN 1 ELSE 0 END,
            {prefix}connection_id, {prefix}connection_id,
            CASE WHEN {prefix}source LIKE 'native:zcode:%' THEN 1 ELSE 0 END
        )
        ON CONFLICT(platform, session_id) DO UPDATE SET
            first_ts = MIN(session_summary.first_ts, excluded.first_ts),
            last_ts = MAX(session_summary.last_ts, excluded.last_ts),
            req_count = session_summary.req_count + 1,
            fresh_input_sum = session_summary.fresh_input_sum + excluded.fresh_input_sum,
            fresh_input_known_count = session_summary.fresh_input_known_count + excluded.fresh_input_known_count,
            cache_read_sum = session_summary.cache_read_sum + excluded.cache_read_sum,
            cache_read_known_count = session_summary.cache_read_known_count + excluded.cache_read_known_count,
            cache_write_sum = session_summary.cache_write_sum + excluded.cache_write_sum,
            cache_write_known_count = session_summary.cache_write_known_count + excluded.cache_write_known_count,
            output_sum = session_summary.output_sum + excluded.output_sum,
            output_known_count = session_summary.output_known_count + excluded.output_known_count,
            null_conn_count = session_summary.null_conn_count + excluded.null_conn_count,
            min_conn = CASE
                WHEN session_summary.min_conn IS NULL THEN excluded.min_conn
                WHEN excluded.min_conn IS NULL THEN session_summary.min_conn
                WHEN excluded.min_conn < session_summary.min_conn THEN excluded.min_conn
                ELSE session_summary.min_conn
            END,
            max_conn = CASE
                WHEN session_summary.max_conn IS NULL THEN excluded.max_conn
                WHEN excluded.max_conn IS NULL THEN session_summary.max_conn
                WHEN excluded.max_conn > session_summary.max_conn THEN excluded.max_conn
                ELSE session_summary.max_conn
            END,
            zcode_native_count = session_summary.zcode_native_count + excluded.zcode_native_count;"
    )
}

fn session_subtract_sql(prefix: &str) -> String {
    let fi_val = format!("CASE {prefix}input_semantics WHEN 'includes_cache' THEN MAX({prefix}input_tokens - {prefix}cache_read_tokens, 0) WHEN 'excludes_cache' THEN {prefix}input_tokens ELSE 0 END");
    let fi_known = format!("CASE {prefix}input_semantics WHEN 'includes_cache' THEN {prefix}input_known * {prefix}cache_read_known WHEN 'excludes_cache' THEN {prefix}input_known ELSE 0 END");
    format!(
        "UPDATE session_summary SET
            req_count = req_count - 1,
            fresh_input_sum = fresh_input_sum - ({fi_val}),
            fresh_input_known_count = fresh_input_known_count - ({fi_known}),
            cache_read_sum = cache_read_sum - {prefix}cache_read_tokens,
            cache_read_known_count = cache_read_known_count - (CASE WHEN {prefix}cache_read_known != 0 THEN 1 ELSE 0 END),
            cache_write_sum = cache_write_sum - {prefix}cache_write_tokens,
            cache_write_known_count = cache_write_known_count - (CASE WHEN {prefix}cache_write_known != 0 THEN 1 ELSE 0 END),
            output_sum = output_sum - {prefix}output_tokens,
            output_known_count = output_known_count - (CASE WHEN {prefix}output_known != 0 THEN 1 ELSE 0 END),
            null_conn_count = null_conn_count - (CASE WHEN {prefix}connection_id IS NULL THEN 1 ELSE 0 END),
            zcode_native_count = zcode_native_count - (CASE WHEN {prefix}source LIKE 'native:zcode:%' THEN 1 ELSE 0 END)
         WHERE platform = {prefix}platform AND session_id = {prefix}session_id;
         DELETE FROM session_summary
         WHERE platform = {prefix}platform AND session_id = {prefix}session_id AND req_count <= 0;
         UPDATE session_summary SET
            first_ts = (SELECT MIN(ts) FROM requests r WHERE r.platform = {prefix}platform AND r.session_id = {prefix}session_id),
            last_ts = (SELECT MAX(ts) FROM requests r WHERE r.platform = {prefix}platform AND r.session_id = {prefix}session_id),
            min_conn = (SELECT MIN(connection_id) FROM requests r WHERE r.platform = {prefix}platform AND r.session_id = {prefix}session_id),
            max_conn = (SELECT MAX(connection_id) FROM requests r WHERE r.platform = {prefix}platform AND r.session_id = {prefix}session_id)
         WHERE platform = {prefix}platform AND session_id = {prefix}session_id
           AND (first_ts = {prefix}ts OR last_ts = {prefix}ts
                OR ({prefix}connection_id IS NOT NULL AND (min_conn = {prefix}connection_id OR max_conn = {prefix}connection_id)));"
    )
}

fn metrics_delta_sql(prefix: &str, sign: i32) -> String {
    let op = if sign > 0 { "+" } else { "-" };
    let r = "r.";
    let hour = prefix_sql(HOUR_EXPR, r);
    let km = prefix_sql(KEY_MODEL, r);
    let ku = prefix_sql(KEY_UPSTREAM, r);
    let ks = prefix_sql(KEY_SERVED, r);
    let kc = prefix_sql(KEY_CONN, r);
    let ka = prefix_sql(KEY_ATTR_SRC, r);
    let kp = prefix_sql(KEY_PROV, r);
    let st = prefix_sql(STATUS_EXPR, r);
    let dg = prefix_sql(DEGEN_EXPR, r);
    let mk = prefix_sql(MASK_EXPR, r);
    let cb = ctx_bucket_sql(r);

    let dr = format!("(CASE WHEN (usage_mask & 3) = 3 THEN MAX(COALESCE({prefix}reasoning, 0), 0) ELSE 0 END)");
    let dt = format!("(CASE WHEN (usage_mask & 3) = 3 THEN MAX(COALESCE({prefix}tool, 0), 0) ELSE 0 END)");
    let dc = format!("(CASE WHEN typeof({prefix}credits) IN ('real','integer') AND {prefix}credits > 0.0 AND {prefix}credits < 1e308 THEN {prefix}credits ELSE 0.0 END)");
    let dcc = format!("(CASE WHEN typeof({prefix}credits) IN ('real','integer') AND {prefix}credits > 0.0 AND {prefix}credits < 1e308 THEN 1 ELSE 0 END)");
    let dex = format!("(CASE WHEN usage_mask = 0 AND ({prefix}reasoning IS NOT NULL OR {prefix}tool IS NOT NULL) THEN 1 ELSE 0 END)");

    let credits_update = if sign > 0 {
        format!("credits_sum = credits_sum + {dc}")
    } else {
        format!("credits_sum = CASE WHEN credited_requests - {dcc} <= 0 THEN 0.0 ELSE MAX(0.0, credits_sum - {dc}) END")
    };

    format!(
        "UPDATE usage_utc_hourly_rollup SET
            reasoning_sum = reasoning_sum {op} {dr},
            tool_sum = tool_sum {op} {dt},
            {credits_update},
            credited_requests = credited_requests {op} {dcc},
            extra_usage_count = extra_usage_count {op} {dex}
         WHERE hour_utc = (SELECT ({hour}) FROM requests r WHERE r.id = {prefix}request_id)
           AND platform = (SELECT r.platform FROM requests r WHERE r.id = {prefix}request_id)
           AND EXISTS (
            SELECT 1 FROM requests r WHERE r.id = {prefix}request_id
              AND usage_utc_hourly_rollup.hour_utc = {hour}
              AND usage_utc_hourly_rollup.platform = r.platform
              AND usage_utc_hourly_rollup.model = {km}
              AND usage_utc_hourly_rollup.upstream_model = {ku}
              AND usage_utc_hourly_rollup.served_model = {ks}
              AND usage_utc_hourly_rollup.connection_id = {kc}
              AND usage_utc_hourly_rollup.attribution_source = {ka}
              AND usage_utc_hourly_rollup.provider_key = {kp}
              AND usage_utc_hourly_rollup.input_semantics = r.input_semantics
              AND usage_utc_hourly_rollup.status_kind = {st}
              AND usage_utc_hourly_rollup.is_degenerate = {dg}
              AND usage_utc_hourly_rollup.usage_mask = {mk}
              AND usage_utc_hourly_rollup.ctx_bucket = {cb}
         );"
    )
}

pub(crate) fn ensure_v2_materializations(conn: &Connection) -> rusqlite::Result<()> {
    ensure_v2_tables(conn)?;
    backfill_v2_materializations(conn)?;
    ensure_v2_rollup_triggers(conn)?;
    ensure_v2_session_triggers(conn)?;
    Ok(())
}

fn ensure_v2_tables(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS usage_utc_hourly_rollup (
            hour_utc                  INTEGER NOT NULL,
            platform                  TEXT    NOT NULL,
            model                     TEXT    NOT NULL DEFAULT '',
            upstream_model            TEXT    NOT NULL DEFAULT '',
            served_model              TEXT    NOT NULL DEFAULT '',
            connection_id             TEXT    NOT NULL DEFAULT '',
            attribution_source        TEXT    NOT NULL DEFAULT '',
            provider_key              TEXT    NOT NULL DEFAULT '',
            input_semantics           TEXT    NOT NULL DEFAULT 'unknown',
            status_kind               TEXT    NOT NULL DEFAULT 'success',
            is_degenerate             INTEGER NOT NULL DEFAULT 0,
            usage_mask                INTEGER NOT NULL DEFAULT 0,
            ctx_bucket                INTEGER NOT NULL DEFAULT 0,
            requests                  INTEGER NOT NULL DEFAULT 0,
            gateway_requests          INTEGER NOT NULL DEFAULT 0,
            fresh_input_sum           INTEGER NOT NULL DEFAULT 0,
            output_sum                INTEGER NOT NULL DEFAULT 0,
            cache_read_sum            INTEGER NOT NULL DEFAULT 0,
            cache_write_sum           INTEGER NOT NULL DEFAULT 0,
            total_sum                 INTEGER NOT NULL DEFAULT 0,
            cache_hit_read_sum        INTEGER NOT NULL DEFAULT 0,
            cache_hit_denom_sum       INTEGER NOT NULL DEFAULT 0,
            duration_sum              INTEGER NOT NULL DEFAULT 0,
            duration_count            INTEGER NOT NULL DEFAULT 0,
            p_fresh_input_sum         INTEGER NOT NULL DEFAULT 0,
            p_output_sum              INTEGER NOT NULL DEFAULT 0,
            p_cache_read_sum          INTEGER NOT NULL DEFAULT 0,
            p_cache_write_5m_sum      INTEGER NOT NULL DEFAULT 0,
            p_cache_write_1h_sum      INTEGER NOT NULL DEFAULT 0,
            reasoning_sum             INTEGER NOT NULL DEFAULT 0,
            tool_sum                  INTEGER NOT NULL DEFAULT 0,
            credits_sum               REAL    NOT NULL DEFAULT 0.0,
            credited_requests         INTEGER NOT NULL DEFAULT 0,
            extra_usage_count         INTEGER NOT NULL DEFAULT 0,
            min_prompt_tokens         INTEGER NOT NULL DEFAULT 0,
            max_prompt_tokens         INTEGER NOT NULL DEFAULT 0,
            max_ts                    INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (
                hour_utc, platform, model, upstream_model, served_model,
                connection_id, attribution_source, provider_key, input_semantics,
                status_kind, is_degenerate, usage_mask, ctx_bucket
            )
        ) WITHOUT ROWID;

        CREATE TABLE IF NOT EXISTS session_summary (
            platform                TEXT NOT NULL,
            session_id              TEXT NOT NULL,
            first_ts                INTEGER NOT NULL,
            last_ts                 INTEGER NOT NULL,
            req_count               INTEGER NOT NULL,
            fresh_input_sum         INTEGER NOT NULL DEFAULT 0,
            fresh_input_known_count INTEGER NOT NULL DEFAULT 0,
            cache_read_sum          INTEGER NOT NULL DEFAULT 0,
            cache_read_known_count  INTEGER NOT NULL DEFAULT 0,
            cache_write_sum         INTEGER NOT NULL DEFAULT 0,
            cache_write_known_count INTEGER NOT NULL DEFAULT 0,
            output_sum              INTEGER NOT NULL DEFAULT 0,
            output_known_count      INTEGER NOT NULL DEFAULT 0,
            null_conn_count         INTEGER NOT NULL DEFAULT 0,
            min_conn                TEXT,
            max_conn                TEXT,
            zcode_native_count      INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (platform, session_id)
        );
        CREATE INDEX IF NOT EXISTS idx_session_summary_last_ts ON session_summary(last_ts DESC);
        CREATE INDEX IF NOT EXISTS idx_session_summary_platform_last ON session_summary(platform, last_ts DESC);
        "#,
    )
}

fn ensure_v2_rollup_triggers(conn: &Connection) -> rusqlite::Result<()> {
    let req_ins = rollup_upsert_from_row("NEW.", "", true);
    let req_del = rollup_subtract_from_row("OLD.");
    let met_ins = metrics_delta_sql("NEW.", 1);
    let met_del = metrics_delta_sql("OLD.", -1);

    let triggers_sql = format!(
        "DROP TRIGGER IF EXISTS trg_requests_rollup_insert;
         DROP TRIGGER IF EXISTS trg_requests_rollup_delete;
         DROP TRIGGER IF EXISTS trg_requests_rollup_update;
         DROP TRIGGER IF EXISTS trg_metrics_rollup_insert;
         DROP TRIGGER IF EXISTS trg_metrics_rollup_delete;
         DROP TRIGGER IF EXISTS trg_metrics_rollup_update;

         CREATE TRIGGER trg_requests_rollup_insert AFTER INSERT ON requests
         BEGIN
             {req_ins}
         END;

         CREATE TRIGGER trg_requests_rollup_delete AFTER DELETE ON requests
         BEGIN
             {req_del}
         END;

         CREATE TRIGGER trg_requests_rollup_update AFTER UPDATE OF
             platform, model, upstream_model, served_model, connection_id,
             attribution_source, provider_key, input_semantics, native_outcome,
             status_code, ts, input_tokens, output_tokens, cache_read_tokens,
             cache_write_tokens, cache_write_1h_tokens, total_tokens,
             input_known, output_known, cache_read_known, cache_write_known,
             total_known, duration_ms, source
         ON requests
         BEGIN
             {req_del}
             {req_ins}
         END;

         CREATE TRIGGER trg_metrics_rollup_insert AFTER INSERT ON request_metrics
         BEGIN
             {met_ins}
         END;

         CREATE TRIGGER trg_metrics_rollup_delete AFTER DELETE ON request_metrics
         BEGIN
             {met_del}
         END;

         CREATE TRIGGER trg_metrics_rollup_update AFTER UPDATE OF credits, reasoning, tool ON request_metrics
         BEGIN
             {met_del}
             {met_ins}
         END;"
    );

    conn.execute_batch(&triggers_sql)
}

fn ensure_v2_session_triggers(conn: &Connection) -> rusqlite::Result<()> {
    let ses_ins = session_upsert_sql("NEW.");
    let ses_del = session_subtract_sql("OLD.");

    let triggers_sql = format!(
        "DROP TRIGGER IF EXISTS trg_requests_session_insert;
         DROP TRIGGER IF EXISTS trg_requests_session_delete;
         DROP TRIGGER IF EXISTS trg_requests_session_update;

         CREATE TRIGGER trg_requests_session_insert AFTER INSERT ON requests
         WHEN NEW.session_id IS NOT NULL AND NEW.session_id <> ''
         BEGIN
             {ses_ins}
         END;

         CREATE TRIGGER trg_requests_session_delete AFTER DELETE ON requests
         WHEN OLD.session_id IS NOT NULL AND OLD.session_id <> ''
         BEGIN
             {ses_del}
         END;

         CREATE TRIGGER trg_requests_session_update AFTER UPDATE OF
             platform, session_id, ts, input_tokens, cache_read_tokens,
             cache_write_tokens, output_tokens, input_known, cache_read_known,
             cache_write_known, output_known, input_semantics, connection_id, source
         ON requests
         BEGIN
             -- 先减旧归属（若旧 session_id 非空）
             UPDATE session_summary SET
                 req_count = req_count - 1,
                 fresh_input_sum = fresh_input_sum - (CASE OLD.input_semantics WHEN 'includes_cache' THEN MAX(OLD.input_tokens - OLD.cache_read_tokens, 0) WHEN 'excludes_cache' THEN OLD.input_tokens ELSE 0 END),
                 fresh_input_known_count = fresh_input_known_count - (CASE OLD.input_semantics WHEN 'includes_cache' THEN OLD.input_known * OLD.cache_read_known WHEN 'excludes_cache' THEN OLD.input_known ELSE 0 END),
                 cache_read_sum = cache_read_sum - OLD.cache_read_tokens,
                 cache_read_known_count = cache_read_known_count - (CASE WHEN OLD.cache_read_known != 0 THEN 1 ELSE 0 END),
                 cache_write_sum = cache_write_sum - OLD.cache_write_tokens,
                 cache_write_known_count = cache_write_known_count - (CASE WHEN OLD.cache_write_known != 0 THEN 1 ELSE 0 END),
                 output_sum = output_sum - OLD.output_tokens,
                 output_known_count = output_known_count - (CASE WHEN OLD.output_known != 0 THEN 1 ELSE 0 END),
                 null_conn_count = null_conn_count - (CASE WHEN OLD.connection_id IS NULL THEN 1 ELSE 0 END),
                 zcode_native_count = zcode_native_count - (CASE WHEN OLD.source LIKE 'native:zcode:%' THEN 1 ELSE 0 END)
             WHERE OLD.session_id IS NOT NULL AND OLD.session_id <> ''
               AND platform = OLD.platform AND session_id = OLD.session_id;
             DELETE FROM session_summary
             WHERE OLD.session_id IS NOT NULL AND OLD.session_id <> ''
               AND platform = OLD.platform AND session_id = OLD.session_id AND req_count <= 0;
             UPDATE session_summary SET
                 first_ts = (SELECT MIN(ts) FROM requests r WHERE r.platform = OLD.platform AND r.session_id = OLD.session_id),
                 last_ts = (SELECT MAX(ts) FROM requests r WHERE r.platform = OLD.platform AND r.session_id = OLD.session_id),
                 min_conn = (SELECT MIN(connection_id) FROM requests r WHERE r.platform = OLD.platform AND r.session_id = OLD.session_id),
                 max_conn = (SELECT MAX(connection_id) FROM requests r WHERE r.platform = OLD.platform AND r.session_id = OLD.session_id)
             WHERE OLD.session_id IS NOT NULL AND OLD.session_id <> ''
               AND platform = OLD.platform AND session_id = OLD.session_id
               AND (first_ts = OLD.ts OR last_ts = OLD.ts
                    OR (OLD.connection_id IS NOT NULL AND (min_conn = OLD.connection_id OR max_conn = OLD.connection_id)));
             -- 再并入新归属（若新 session_id 非空）
             INSERT INTO session_summary(
                 platform, session_id, first_ts, last_ts, req_count,
                 fresh_input_sum, fresh_input_known_count,
                 cache_read_sum, cache_read_known_count,
                 cache_write_sum, cache_write_known_count,
                 output_sum, output_known_count,
                 null_conn_count, min_conn, max_conn, zcode_native_count
             )
             SELECT
                 NEW.platform, NEW.session_id, NEW.ts, NEW.ts, 1,
                 CASE NEW.input_semantics WHEN 'includes_cache' THEN MAX(NEW.input_tokens - NEW.cache_read_tokens, 0) WHEN 'excludes_cache' THEN NEW.input_tokens ELSE 0 END,
                 CASE NEW.input_semantics WHEN 'includes_cache' THEN NEW.input_known * NEW.cache_read_known WHEN 'excludes_cache' THEN NEW.input_known ELSE 0 END,
                 NEW.cache_read_tokens, CASE WHEN NEW.cache_read_known != 0 THEN 1 ELSE 0 END,
                 NEW.cache_write_tokens, CASE WHEN NEW.cache_write_known != 0 THEN 1 ELSE 0 END,
                 NEW.output_tokens, CASE WHEN NEW.output_known != 0 THEN 1 ELSE 0 END,
                 CASE WHEN NEW.connection_id IS NULL THEN 1 ELSE 0 END,
                 NEW.connection_id, NEW.connection_id,
                 CASE WHEN NEW.source LIKE 'native:zcode:%' THEN 1 ELSE 0 END
             WHERE NEW.session_id IS NOT NULL AND NEW.session_id <> ''
             ON CONFLICT(platform, session_id) DO UPDATE SET
                 first_ts = MIN(session_summary.first_ts, excluded.first_ts),
                 last_ts = MAX(session_summary.last_ts, excluded.last_ts),
                 req_count = session_summary.req_count + 1,
                 fresh_input_sum = session_summary.fresh_input_sum + excluded.fresh_input_sum,
                 fresh_input_known_count = session_summary.fresh_input_known_count + excluded.fresh_input_known_count,
                 cache_read_sum = session_summary.cache_read_sum + excluded.cache_read_sum,
                 cache_read_known_count = session_summary.cache_read_known_count + excluded.cache_read_known_count,
                 cache_write_sum = session_summary.cache_write_sum + excluded.cache_write_sum,
                 cache_write_known_count = session_summary.cache_write_known_count + excluded.cache_write_known_count,
                 output_sum = session_summary.output_sum + excluded.output_sum,
                 output_known_count = session_summary.output_known_count + excluded.output_known_count,
                 null_conn_count = session_summary.null_conn_count + excluded.null_conn_count,
                 min_conn = CASE
                     WHEN session_summary.min_conn IS NULL THEN excluded.min_conn
                     WHEN excluded.min_conn IS NULL THEN session_summary.min_conn
                     WHEN excluded.min_conn < session_summary.min_conn THEN excluded.min_conn
                     ELSE session_summary.min_conn
                 END,
                 max_conn = CASE
                     WHEN session_summary.max_conn IS NULL THEN excluded.max_conn
                     WHEN excluded.max_conn IS NULL THEN session_summary.max_conn
                     WHEN excluded.max_conn > session_summary.max_conn THEN excluded.max_conn
                     ELSE session_summary.max_conn
                 END,
                 zcode_native_count = session_summary.zcode_native_count + excluded.zcode_native_count;
         END;"
    );

    conn.execute_batch(&triggers_sql)
}

pub(crate) fn backfill_v2_materializations(conn: &Connection) -> rusqlite::Result<()> {
    let hour = prefix_sql(HOUR_EXPR, "r.");
    let km = prefix_sql(KEY_MODEL, "r.");
    let ku = prefix_sql(KEY_UPSTREAM, "r.");
    let ks = prefix_sql(KEY_SERVED, "r.");
    let kc = prefix_sql(KEY_CONN, "r.");
    let ka = prefix_sql(KEY_ATTR_SRC, "r.");
    let kp = prefix_sql(KEY_PROV, "r.");
    let st = prefix_sql(STATUS_EXPR, "r.");
    let dg = prefix_sql(DEGEN_EXPR, "r.");
    let mk = prefix_sql(MASK_EXPR, "r.");
    let cb = ctx_bucket_sql("r.");
    let fi = prefix_sql(FRESH_IN_EXPR, "r.");
    let hr = prefix_sql(HIT_READ_EXPR, "r.");
    let hd = prefix_sql(HIT_DENOM_EXPR, "r.");
    let cw_pos = prefix_sql(CW_POS_EXPR, "r.");
    let cr_pos = prefix_sql(CR_POS_EXPR, "r.");
    let cw_1h = prefix_sql(CW_1H_EXPR, "r.");
    let pf = p_fresh_sql("r.");
    let pt = prompt_tokens_sql("r.");

    let sql = format!(
        "DELETE FROM usage_utc_hourly_rollup;
         INSERT INTO usage_utc_hourly_rollup(
             hour_utc, platform, model, upstream_model, served_model,
             connection_id, attribution_source, provider_key, input_semantics,
             status_kind, is_degenerate, usage_mask, ctx_bucket,
             requests, gateway_requests,
             fresh_input_sum, output_sum, cache_read_sum, cache_write_sum, total_sum,
             cache_hit_read_sum, cache_hit_denom_sum,
             duration_sum, duration_count,
             p_fresh_input_sum, p_output_sum, p_cache_read_sum, p_cache_write_5m_sum, p_cache_write_1h_sum,
             reasoning_sum, tool_sum, credits_sum, credited_requests, extra_usage_count,
             min_prompt_tokens, max_prompt_tokens, max_ts
         )
         SELECT
             ({hour}) AS h, r.platform, ({km}) AS km, ({ku}) AS ku, ({ks}) AS ks,
             ({kc}) AS kc, ({ka}) AS ka, ({kp}) AS kp, r.input_semantics,
             ({st}) AS st, ({dg}) AS dg, ({mk}) AS mk, ({cb}) AS cb,
             COUNT(*),
             SUM(CASE WHEN r.source LIKE 'gateway%' THEN 1 ELSE 0 END),
             SUM({fi}),
             SUM(CASE WHEN r.output_known != 0 THEN r.output_tokens ELSE 0 END),
             SUM(CASE WHEN r.cache_read_known != 0 THEN r.cache_read_tokens ELSE 0 END),
             SUM(CASE WHEN r.cache_write_known != 0 THEN r.cache_write_tokens ELSE 0 END),
             SUM(CASE WHEN r.total_known != 0 THEN r.total_tokens ELSE 0 END),
             SUM({hr}),
             SUM({hd}),
             SUM(COALESCE(r.duration_ms, 0)),
             SUM(CASE WHEN r.duration_ms IS NOT NULL THEN 1 ELSE 0 END),
             SUM({pf}),
             SUM(CASE WHEN r.input_known != 0 AND r.output_known != 0 THEN MAX(r.output_tokens, 0) ELSE 0 END),
             SUM(CASE WHEN r.input_known != 0 AND r.output_known != 0 THEN ({cr_pos}) ELSE 0 END),
             SUM(CASE WHEN r.input_known != 0 AND r.output_known != 0 THEN (({cw_pos}) - ({cw_1h})) ELSE 0 END),
             SUM(CASE WHEN r.input_known != 0 AND r.output_known != 0 THEN ({cw_1h}) ELSE 0 END),
             SUM(CASE WHEN r.input_known != 0 AND r.output_known != 0 THEN MAX(COALESCE(m.reasoning, 0), 0) ELSE 0 END),
             SUM(CASE WHEN r.input_known != 0 AND r.output_known != 0 THEN MAX(COALESCE(m.tool, 0), 0) ELSE 0 END),
             SUM(CASE WHEN typeof(m.credits) IN ('real','integer') AND m.credits > 0.0 AND m.credits < 1e308 THEN m.credits ELSE 0.0 END),
             SUM(CASE WHEN typeof(m.credits) IN ('real','integer') AND m.credits > 0.0 AND m.credits < 1e308 THEN 1 ELSE 0 END),
             SUM(CASE WHEN r.input_known = 0 AND r.output_known = 0 AND r.cache_read_known = 0 AND r.cache_write_known = 0 AND r.total_known = 0 AND (m.reasoning IS NOT NULL OR m.tool IS NOT NULL) THEN 1 ELSE 0 END),
             MIN({pt}),
             MAX({pt}),
             MAX(r.ts)
         FROM requests r
         LEFT JOIN request_metrics m ON m.request_id = r.id
         GROUP BY h, r.platform, km, ku, ks, kc, ka, kp, r.input_semantics, st, dg, mk, cb;

         DELETE FROM session_summary;
         INSERT INTO session_summary(
             platform, session_id, first_ts, last_ts, req_count,
             fresh_input_sum, fresh_input_known_count,
             cache_read_sum, cache_read_known_count,
             cache_write_sum, cache_write_known_count,
             output_sum, output_known_count,
             null_conn_count, min_conn, max_conn, zcode_native_count
         )
         SELECT
             platform, session_id, MIN(ts), MAX(ts), COUNT(*),
             SUM(CASE input_semantics WHEN 'includes_cache' THEN MAX(input_tokens - cache_read_tokens, 0) WHEN 'excludes_cache' THEN input_tokens ELSE 0 END),
             SUM(CASE input_semantics WHEN 'includes_cache' THEN input_known * cache_read_known WHEN 'excludes_cache' THEN input_known ELSE 0 END),
             SUM(cache_read_tokens),
             SUM(CASE WHEN cache_read_known != 0 THEN 1 ELSE 0 END),
             SUM(cache_write_tokens),
             SUM(CASE WHEN cache_write_known != 0 THEN 1 ELSE 0 END),
             SUM(output_tokens),
             SUM(CASE WHEN output_known != 0 THEN 1 ELSE 0 END),
             SUM(CASE WHEN connection_id IS NULL THEN 1 ELSE 0 END),
             MIN(connection_id),
             MAX(connection_id),
             SUM(CASE WHEN source LIKE 'native:zcode:%' THEN 1 ELSE 0 END)
         FROM requests
         WHERE session_id IS NOT NULL AND session_id <> ''
         GROUP BY platform, session_id;"
    );

    conn.execute_batch(&sql)
}
