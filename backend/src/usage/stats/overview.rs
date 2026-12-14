use std::collections::{BTreeMap, HashMap, HashSet};
use chrono::{Local, TimeZone};
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use crate::db::rollup::HOUR_MS;
use crate::db::EXCLUDE_DEGENERATE_SQL;
use super::overview_acc::{ConnAccum, CostAccum, GlobalAccum, ModelAccum, OverviewAccums, ProviderAccum};
use super::*;

#[derive(Debug, Serialize)]
pub struct ModelRow {
    pub platform: String,
    pub model: Option<String>,
    pub requests: i64,
    /// 组内**全部**记录都有 Token 时的合计；任何一条未知就是 None（未知不当零）
    pub tokens: Option<i64>,
    /// 已知部分的合计：即使 `tokens` 为 None 也有值。取消/失败的请求常常没有 Token，
    /// 一条未知就让整组变成破折号，会把这个模型的真实用量藏起来。
    /// 全部未知时为 0，界面须配合 `known_requests` 判断，不能直接当 0 显示。
    pub known_tokens: i64,
    /// 有 Token 的请求数（`known_tokens` 覆盖了多少条）
    pub known_requests: i64,
    pub cache_hit_rate: Option<f64>,
    /// 只统计带耗时的请求（经本地代理转发）；没有则为 None
    pub avg_duration_ms: Option<f64>,
    /// 已知可计价部分的估算小计；0 条可计价时为 None
    pub cost: Option<f64>,
    /// 该模型已计价请求条数，配合 `requests` 表达部分覆盖
    pub priced_requests: i64,
    /// 价目出处与核对日期；本模型未收录价目时为 None（4.4）
    pub price_source: Option<String>,
    pub price_checked: Option<String>,
    /// 该模型命中的统一非 1.0 连接倍率（如中转 0.2×），用于分析表微标提示
    #[serde(skip_serializing_if = "Option::is_none")]
    pub multiplier_hint: Option<f64>,
}

/// 按归因连接（账号）维度的费用与积分汇总（R1-48）。
#[derive(Debug, Serialize)]
pub struct ConnectionCostRow {
    pub connection_id: Option<String>,
    pub name: String,
    pub platform: String,
    pub billing_mode: String,
    pub price_multiplier: f64,
    pub requests: i64,
    pub priced_requests: i64,
    pub known_tokens: i64,
    pub cost: f64,
    pub credits: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub official_cost_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub official_synced_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget_daily_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget_monthly_usd: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct ProviderRow {
    pub platform: String,
    pub requests: i64,
    /// 组内**全部**记录都有 Token 时的合计；任何一条未知就是 None（未知不当零）
    pub tokens: Option<i64>,
    /// 已知部分的合计：即使 `tokens` 为 None 也有值，供界面显示已知小计。
    /// 全部未知时为 0，但配套的 `known_requests` 也是 0，界面必须据此显示「—」而不是 0。
    pub known_tokens: i64,
    /// 有 Token 的请求数（`known_tokens` 覆盖了多少条）
    pub known_requests: i64,
    pub cost: CostSummary,
}

/// 按已存连接分解的一行（4.2 灵动岛「今日按来源」）。
#[derive(Debug, Serialize, PartialEq)]
pub struct SourceRow {
    pub connection_id: String,
    /// 连接名；连接已删除时为 None（界面显示「已删除的连接」）
    pub name: Option<String>,
    pub requests: i64,
    /// 已知 Token 之和；该连接的记录全部未知时为 None，不当作 0
    pub tokens: Option<i64>,
}

/// 区间内按连接分解：只认网关 / 本地代理写入的精确归属（`requests.connection_id`），
/// 没有归属的记录单独计数，不并进任何一行。
#[derive(Debug, Serialize, PartialEq)]
pub struct SourceBreakdown {
    pub rows: Vec<SourceRow>,
    pub total_requests: i64,
    pub unattributed_requests: i64,
}

///
/// Token 用**新鲜口径**并排除退化行（[`crate::db::FRESH_TOKENS_SQL`]），与同一张灵动岛卡片上的
/// 「本地今日 Token」（`today_fresh_tokens`）一致；以前用含缓存的总量，各来源相加远大于底部
/// 合计，用户无法对账（P4 审计 D6）。只有灵动岛用这个查询。
pub fn source_breakdown(conn: &Connection, platform: Option<&str>, start_ms: i64, end_ms: i64) -> rusqlite::Result<SourceBreakdown> {
    let fresh = crate::db::FRESH_TOKENS_SQL;
    let mut stmt = conn.prepare(&format!(
        "SELECT r.connection_id, c.name, r.n, r.fresh
         FROM (SELECT connection_id, COUNT(*) AS n,
                      SUM(CASE WHEN total_known = 1 THEN {fresh} END) AS fresh
               FROM requests
               WHERE ts >= ?1 AND ts < ?2 AND (?3 IS NULL OR platform = ?3){EXCLUDE_DEGENERATE_SQL}
               GROUP BY connection_id) r
         LEFT JOIN connections c ON c.id = r.connection_id"
    ))?;
    let mut rows = Vec::new();
    let (mut total, mut unattributed) = (0, 0);
    let mapped = stmt.query_map(rusqlite::params![start_ms, end_ms, platform], |r| {
        Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, i64>(2)?, r.get::<_, Option<i64>>(3)?))
    })?;
    for row in mapped {
        let (id, name, requests, tokens) = row?;
        total += requests;
        match id {
            Some(connection_id) => rows.push(SourceRow { connection_id, name, requests, tokens }),
            None => unattributed += requests,
        }
    }
    rows.sort_by(|a, b| b.tokens.unwrap_or(-1).cmp(&a.tokens.unwrap_or(-1)).then(b.requests.cmp(&a.requests)));
    Ok(SourceBreakdown { rows, total_requests: total, unattributed_requests: unattributed })
}

#[derive(Debug, Serialize)]
pub struct SessionRow {
    pub platform: String,
    pub session_id: String,
    pub title: Option<String>,
    /// 范围内已知 Token 之和（只算有 Token 的记录）
    pub tokens: i64,
    /// 范围内没有提供 Token 的记录数；大于 0 时 `tokens` 只是已知部分（P4 审计 D11）
    pub unknown_requests: i64,
    /// 项目目录：从会话来源文件读取（D-30，不改用量表）；来源文件缺失或没写 cwd 时为 None
    pub cwd: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct TokenCoverage {
    /// 仅汇总有真实 Token 总量的记录；全部未知时为 None，不将未知记为零。
    pub known_total: Option<i64>,
    pub known_requests: i64,
    /// 命中率仅使用同时提供缓存读取与完整输入口径的请求。
    pub cache_hit_rate: Option<f64>,
    pub cache_requests: i64,
}

#[derive(Debug, Serialize)]
pub struct Overview {
    pub tokens: TokenSplit,
    pub token_coverage: TokenCoverage,
    /// 来源元数据（P1-4）：本机记录 / 网关记录 / 混合、数据最新时间、现存最早记录。
    /// 本机采集只能说明「已采到的部分」，覆盖程度恒为 `as_recorded`。
    pub provenance: crate::data_contract::Provenance,
    pub requests: i64,
    /// 上游错误数。**不含取消**：取消单独计在 `cancelled`。
    pub failed: i64,
    /// 原生来源明确标记的取消数。与 `failed` 互斥，两者都不算进成功率分子。
    pub cancelled: i64,
    pub unknown: i64,
    pub cache_hit_rate: Option<f64>,
    pub cost: CostSummary,
    /// 紧邻的上一段同长度区间的总 Token；没有记录或总量未知时为 None
    pub previous_total: Option<i64>,
    pub trend: Trend,
    pub models: Vec<ModelRow>,
    pub providers: Vec<ProviderRow>,
    pub connections: Vec<ConnectionCostRow>,
    /// 能归属到某个连接的请求数
    pub attributed: i64,
    pub sessions: Vec<SessionRow>,
}


#[cfg(test)]
pub fn models(reqs: &[Req]) -> Vec<ModelRow> {
    let mut groups: BTreeMap<(String, Option<String>), Vec<&Req>> = BTreeMap::new();
    for r in reqs {
        groups.entry((r.platform.clone(), r.model.clone())).or_default().push(r);
    }
    let mut rows: Vec<ModelRow> = groups
        .into_iter()
        .map(|((platform, model), group)| {
            let durations: Vec<i64> = group.iter().filter_map(|r| r.duration_ms).collect();
            let priced = cost(group.iter().copied());
            let sample_price = group.iter().find_map(|r| r.price.as_ref());
            let (price_source, price_checked) = match sample_price {
                Some(p) => (
                    Some(p.source.clone()),
                    (p.source_kind == "builtin").then(|| crate::pricing::verified_on().to_string()),
                ),
                None => match model.as_deref().and_then(|name| crate::pricing::price_source(Some(platform.as_str()), name)) {
                    Some((src, date)) => (Some(src), (!date.is_empty()).then(|| date.to_string())),
                    None => (None, None),
                },
            };
            let (known_tokens, unknown) = known_subtotal(group.iter().copied(), |r| r.total);
            let mut mults = group
                .iter()
                .filter_map(|r| r.price.as_ref().map(|p| p.multiplier))
                .filter(|m| (*m - 1.0).abs() > 1e-6);
            let multiplier_hint = mults.next().filter(|first| mults.all(|m| (m - *first).abs() < 1e-6));
            let cache_known: Vec<&Req> = group
                .iter()
                .copied()
                .filter(|r| r.cache_read.is_some() && r.hit_denominator.is_some())
                .collect();
            ModelRow {
                price_source,
                price_checked,
                multiplier_hint,
                platform,
                model,
                requests: group.len() as i64,
                tokens: sum_known(group.iter().copied(), |r| r.total, Some(0)),
                known_tokens: known_tokens.unwrap_or(0),
                known_requests: group.len() as i64 - unknown,
                cache_hit_rate: hit_rate(cache_known.iter().copied()),
                avg_duration_ms: (!durations.is_empty()).then(|| durations.iter().sum::<i64>() as f64 / durations.len() as f64),
                cost: (priced.priced_requests > 0).then_some(priced.amount),
                priced_requests: priced.priced_requests,
            }
        })
        .collect();
    rows.sort_by(|a, b| b.known_tokens.cmp(&a.known_tokens).then(b.requests.cmp(&a.requests)));
    rows
}

#[cfg(test)]
pub fn providers(reqs: &[Req]) -> Vec<ProviderRow> {
    let mut groups: HashMap<&str, Vec<&Req>> = HashMap::new();
    for r in reqs {
        groups.entry(r.platform.as_str()).or_default().push(r);
    }
    let mut rows: Vec<ProviderRow> = groups
        .into_iter()
        .map(|(platform, group)| {
            // 组里只要有任意一条 Token 未知，`sum_known` 就是 None（未知不能当零）。
            // 但已知那部分仍然是真实的：`known_tokens` / `known_requests` 让界面显示
            // 「已知 754,323,790，覆盖 1594 / 1599」，而不是只给一个破折号。
            let (known_tokens, unknown) = known_subtotal(group.iter().copied(), |r| r.total);
            ProviderRow {
                platform: platform.to_string(),
                requests: group.len() as i64,
                tokens: sum_known(group.iter().copied(), |r| r.total, Some(0)),
                known_tokens: known_tokens.unwrap_or(0),
                known_requests: group.len() as i64 - unknown,
                cost: cost(group.iter().copied()),
            }
        })
        .collect();
    rows.sort_by(|a, b| b.known_tokens.cmp(&a.known_tokens).then(b.requests.cmp(&a.requests)).then(a.platform.cmp(&b.platform)));
    rows
}

#[cfg(test)]
pub fn top_sessions(conn: &Connection, reqs: &[Req], limit: usize) -> rusqlite::Result<Vec<SessionRow>> {
    // 按共享契约累加：未知不当 0 混进合计，而是单独计数；只能按已知部分排名，
    // 一条已知都没有的会话无从比较消耗，不进榜（不是因为它是 0）
    let mut groups: HashMap<(&str, &str), Vec<Option<i64>>> = HashMap::new();
    for r in reqs {
        if let Some(id) = r.session_id.as_deref() {
            groups.entry((r.platform.as_str(), id)).or_default().push(r.total);
        }
    }
    let mut ranked: Vec<_> = groups
        .into_iter()
        .map(|(key, values)| (key, crate::data_contract::Coverage::of(values)))
        .filter(|(_, coverage)| coverage.total().is_some_and(|t| t > 0))
        .map(|(key, coverage)| (key, (coverage.total().unwrap_or(0), coverage.unknown())))
        .collect();
    ranked.sort_by(|a, b| b.1 .0.cmp(&a.1 .0).then(a.0.cmp(&b.0)));
    ranked.truncate(limit);
    hydrate_top_sessions(
        conn,
        ranked
            .into_iter()
            .map(|((p, s), (t, u))| (p.to_string(), s.to_string(), t, u))
            .collect(),
    )
}

fn hydrate_top_sessions(
    conn: &Connection,
    ranked: Vec<(String, String, i64, i64)>,
) -> rusqlite::Result<Vec<SessionRow>> {
    if ranked.is_empty() {
        return Ok(Vec::new());
    }
    let mut meta = conn.prepare("SELECT title, cwd FROM sessions WHERE platform = ?1 AND session_id = ?2")?;
    // 只对排名后的几行读 cwd；read_cwd 按文件修改时间缓存，不会每次重读源文件
    let files = crate::sessions::source::source_files(conn)?;
    ranked
        .into_iter()
        .map(|(platform, session_id, tokens, unknown_requests)| {
            let found: Option<(Option<String>, Option<String>)> = meta
                .query_row(rusqlite::params![platform, session_id], |r| Ok((r.get(0)?, r.get(1)?)))
                .map(Some)
                .or_else(|e| if e == rusqlite::Error::QueryReturnedNoRows { Ok(None) } else { Err(e) })?;
            let (title, stored_cwd) = found.unwrap_or((None, None));
            let cwd = stored_cwd
                .filter(|c| !c.trim().is_empty())
                .or_else(|| files.get(&(platform.clone(), session_id.clone())).and_then(|p| crate::sessions::source::read_cwd(p)));
            Ok(SessionRow {
                platform,
                session_id,
                title: title.filter(|t| !t.trim().is_empty()),
                tokens,
                unknown_requests,
                cwd,
            })
        })
        .collect()
}

/// 原生来源（ZCode / Qoder / WorkBuddy 等）覆盖不完整，没有记录不等于真实的 0
pub fn empty_value(f: &StatsFilter) -> Option<i64> {
    if f.platform.as_deref().is_some_and(crate::platforms::native) { None } else { Some(0) }
}

#[cfg(test)]
pub fn connection_costs(
    conn: &Connection,
    reqs: &[Req],
    official: &HashMap<String, crate::pricing::budget::OfficialCostSum>,
) -> Vec<ConnectionCostRow> {
    let meta = load_connection_meta(conn);
    let mut groups: HashMap<Option<String>, Vec<&Req>> = HashMap::new();
    for r in reqs {
        let key = r
            .attribution
            .is_connection()
            .then(|| r.attribution.connection_id.clone())
            .flatten();
        groups.entry(key).or_default().push(r);
    }

    let mut rows: Vec<ConnectionCostRow> = groups
        .into_iter()
        .map(|(cid, group)| {
            let priced = cost(group.iter().copied());
            let (known_tokens, _) = known_subtotal(group.iter().copied(), |r| r.total);
            let first = group[0];
            let (name, platform, budget_daily_usd, budget_monthly_usd) = match cid.as_deref() {
                Some(id) => match meta.get(id) {
                    Some((n, p, d, m)) => (n.clone(), p.clone(), *d, *m),
                    None => (
                        first.attribution.name.clone().unwrap_or_else(|| "已删除的连接".into()),
                        first.platform.clone(),
                        None,
                        None,
                    ),
                },
                None => ("未归属本机日志".into(), first.platform.clone(), None, None),
            };
            let off = cid.as_deref().and_then(|id| official.get(id));
            ConnectionCostRow {
                connection_id: cid,
                name,
                platform,
                billing_mode: first.billing_mode.as_str().to_string(),
                price_multiplier: first.price_multiplier,
                requests: group.len() as i64,
                priced_requests: priced.priced_requests,
                known_tokens: known_tokens.unwrap_or(0),
                cost: priced.amount,
                credits: priced.credits,
                official_cost_usd: off.map(|o| o.cost_usd),
                official_synced_ms: off.map(|o| o.synced_ms),
                budget_daily_usd,
                budget_monthly_usd,
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        b.cost
            .total_cmp(&a.cost)
            .then_with(|| b.credits.total_cmp(&a.credits))
            .then_with(|| b.requests.cmp(&a.requests))
    });
    rows
}

fn load_connection_meta(conn: &Connection) -> HashMap<String, (String, String, Option<f64>, Option<f64>)> {
    let mut meta: HashMap<String, (String, String, Option<f64>, Option<f64>)> = HashMap::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, name, platform, budget_daily_usd, budget_monthly_usd FROM connections",
    ) {
        if let Ok(rows) = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<f64>>(3)?,
                r.get::<_, Option<f64>>(4)?,
            ))
        }) {
            for row in rows.flatten() {
                meta.insert(row.0, (row.1, row.2, row.3, row.4));
            }
        }
    }
    meta
}

fn previous_total_fast(
    conn: &Connection,
    f: &StatsFilter,
    prev_start: i64,
    prev_end: i64,
    eval: &mut hybrid::EvalCache,
) -> rusqlite::Result<Option<i64>> {
    if prev_start >= prev_end {
        return Ok(None);
    }
    let bounds = hybrid::HourBoundaries::new(prev_start, prev_end);
    let scope = f.billing_scope.as_deref();
    let (mut reqs, mut known_cnt, mut total_sum) = (0i64, 0i64, 0i64);

    if matches!(scope, None | Some("all")) {
        if let Some((hs, he)) = bounds.rollup_hours {
            let (clause, args) = hybrid::rollup_where_clause(f, hs, he, false);
            let (r, k, s): (i64, i64, i64) = conn.query_row(
                &format!(
                    "SELECT COALESCE(SUM(requests), 0),
                            COALESCE(SUM(CASE WHEN (usage_mask & 16) != 0 THEN requests ELSE 0 END), 0),
                            COALESCE(SUM(CASE WHEN (usage_mask & 16) != 0 THEN total_sum ELSE 0 END), 0)
                     FROM usage_utc_hourly_rollup WHERE {clause}"
                ),
                rusqlite::params_from_iter(args),
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
            reqs += r;
            known_cnt += k;
            total_sum += s;
        }
        for range in [bounds.left_raw, bounds.right_raw].into_iter().flatten() {
            let (clause, args) = where_clause(&f.with_range(range.0, range.1), false);
            let (r, k, s): (i64, i64, i64) = conn.query_row(
                &format!(
                    "SELECT COUNT(*),
                            COALESCE(SUM(CASE WHEN total_known != 0 THEN 1 ELSE 0 END), 0),
                            COALESCE(SUM(CASE WHEN total_known != 0 THEN total_tokens ELSE 0 END), 0)
                     FROM requests r WHERE {clause}"
                ),
                rusqlite::params_from_iter(args),
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
            reqs += r;
            known_cnt += k;
            total_sum += s;
        }
    } else {
        if let Some((hs, he)) = bounds.rollup_hours {
            let (clause, args) = hybrid::rollup_where_clause(f, hs, he, false);
            let mut stmt = conn.prepare(&format!(
                "SELECT platform, model, connection_id, attribution_source, provider_key,
                        ((usage_mask & 16) != 0) AS tk, SUM(requests), SUM(total_sum)
                 FROM usage_utc_hourly_rollup WHERE {clause}
                 GROUP BY platform, model, connection_id, attribution_source, provider_key, tk"
            ))?;
            let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)? != 0,
                    r.get::<_, i64>(6)?,
                    r.get::<_, i64>(7)?,
                ))
            })?;
            for row in rows {
                let (plat, m_enc, c_enc, a_enc, p_enc, tk, r_cnt, t_sum) = row?;
                let eid = eval.resolve_id(
                    &plat,
                    crate::db::rollup::decode_opt_key(&m_enc),
                    None,
                    None,
                    crate::db::rollup::decode_opt_key(&c_enc),
                    crate::db::rollup::decode_opt_key(&a_enc),
                    crate::db::rollup::decode_opt_key(&p_enc),
                );
                let mode = eval.get(eid).spec.billing_mode;
                let keep = match scope {
                    Some("api") => mode == crate::pricing::BillingMode::Api,
                    Some("subscription") => mode == crate::pricing::BillingMode::Subscription,
                    _ => true,
                };
                if !keep {
                    continue;
                }
                reqs += r_cnt;
                if tk {
                    known_cnt += r_cnt;
                    total_sum += t_sum;
                }
            }
        }
        for range in [bounds.left_raw, bounds.right_raw].into_iter().flatten() {
            let (clause, args) = where_clause(&f.with_range(range.0, range.1), false);
            let mut stmt = conn.prepare(&format!(
                "SELECT r.platform, r.model, r.connection_id, r.attribution_source, r.provider_key,
                        (r.total_known != 0) AS tk, COUNT(*), COALESCE(SUM(CASE WHEN r.total_known != 0 THEN r.total_tokens ELSE 0 END), 0)
                 FROM requests r WHERE {clause}
                 GROUP BY r.platform, r.model, r.connection_id, r.attribution_source, r.provider_key, tk"
            ))?;
            let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, i64>(5)? != 0,
                    r.get::<_, i64>(6)?,
                    r.get::<_, i64>(7)?,
                ))
            })?;
            for row in rows {
                let (plat, model, cid, attr_src, prov, tk, r_cnt, t_sum) = row?;
                let eid = eval.resolve_id(&plat, model.as_deref(), None, None, cid.as_deref(), attr_src.as_deref(), prov.as_deref());
                let mode = eval.get(eid).spec.billing_mode;
                let keep = match scope {
                    Some("api") => mode == crate::pricing::BillingMode::Api,
                    Some("subscription") => mode == crate::pricing::BillingMode::Subscription,
                    _ => true,
                };
                if !keep {
                    continue;
                }
                reqs += r_cnt;
                if tk {
                    known_cnt += r_cnt;
                    total_sum += t_sum;
                }
            }
        }
    }

    Ok(if reqs > 0 && known_cnt == reqs { Some(total_sum) } else { None })
}

fn provenance_fast(
    conn: &Connection,
    f: &StatsFilter,
    has_local: bool,
    has_gateway: bool,
) -> rusqlite::Result<crate::data_contract::Provenance> {
    let (range, range_args) = where_clause(f, false);
    let (scope, scope_args) = where_clause(&f.with_range(i64::MIN, i64::MAX), false);
    let data_at: Option<i64> = conn
        .query_row(
            &format!("SELECT r.ts FROM requests r WHERE {range} ORDER BY r.ts DESC LIMIT 1"),
            rusqlite::params_from_iter(range_args.iter()),
            |r| r.get(0),
        )
        .optional()?;
    let earliest_available: Option<i64> = conn
        .query_row(
            &format!("SELECT r.ts FROM requests r WHERE {scope} ORDER BY r.ts ASC LIMIT 1"),
            rusqlite::params_from_iter(scope_args.iter()),
            |r| r.get(0),
        )
        .optional()?;
    Ok(crate::data_contract::Provenance {
        origin: crate::data_contract::Provenance::origin_of(
            has_local,
            has_gateway,
            crate::data_contract::Origin::LocalRecord,
        ),
        unit: crate::data_contract::Unit::Tokens,
        collected_at: Local::now().timestamp_millis(),
        data_at,
        window_start: f.start,
        window_end: f.end,
        earliest_available,
        completeness: crate::data_contract::Provenance::recorded_completeness(false),
    })
}

fn top_sessions_fast(
    conn: &Connection,
    f: &StatsFilter,
    eval: &mut hybrid::EvalCache,
    limit: usize,
) -> rusqlite::Result<Vec<SessionRow>> {
    let (clause, args) = where_clause(f, false);
    let scope = f.billing_scope.as_deref();
    let ranked = if matches!(scope, None | Some("all")) {
        let mut stmt = conn.prepare(&format!(
            "SELECT r.platform, r.session_id,
                    SUM(CASE WHEN r.total_known = 1 THEN r.total_tokens ELSE 0 END) AS known_total,
                    SUM(CASE WHEN r.total_known = 0 THEN 1 ELSE 0 END) AS unknown_reqs
             FROM requests r
             WHERE {clause} AND r.session_id IS NOT NULL
             GROUP BY r.platform, r.session_id
             HAVING SUM(CASE WHEN r.total_known = 1 THEN 1 ELSE 0 END) > 0
                AND known_total > 0
             ORDER BY known_total DESC, r.platform ASC, r.session_id ASC
             LIMIT ?{}",
            args.len() + 1
        ))?;
        let mut q_args = args;
        q_args.push(rusqlite::types::Value::Integer(limit as i64));
        let rows = stmt.query_map(rusqlite::params_from_iter(q_args), |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    } else {
        let mut stmt = conn.prepare(&format!(
            "SELECT r.platform, r.session_id, r.connection_id, r.attribution_source, r.provider_key, r.model,
                    SUM(CASE WHEN r.total_known = 1 THEN r.total_tokens ELSE 0 END),
                    SUM(CASE WHEN r.total_known = 1 THEN 1 ELSE 0 END),
                    SUM(CASE WHEN r.total_known = 0 THEN 1 ELSE 0 END)
             FROM requests r
             WHERE {clause} AND r.session_id IS NOT NULL
             GROUP BY r.platform, r.session_id, r.connection_id, r.attribution_source, r.provider_key, r.model"
        ))?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, i64>(7)?,
                r.get::<_, i64>(8)?,
            ))
        })?;
        let mut groups: HashMap<(String, String), (i64, i64, i64)> = HashMap::new();
        for row in rows {
            let (plat, sid, cid, attr_src, prov, model, kt, kc, uc) = row?;
            let eid = eval.resolve_id(&plat, model.as_deref(), None, None, cid.as_deref(), attr_src.as_deref(), prov.as_deref());
            let mode = eval.get(eid).spec.billing_mode;
            let keep = match scope {
                Some("api") => mode == crate::pricing::BillingMode::Api,
                Some("subscription") => mode == crate::pricing::BillingMode::Subscription,
                _ => true,
            };
            if !keep {
                continue;
            }
            let e = groups.entry((plat, sid)).or_default();
            e.0 += kt;
            e.1 += kc;
            e.2 += uc;
        }
        let mut list: Vec<(String, String, i64, i64)> = groups
            .into_iter()
            .filter(|(_, (kt, kc, _))| *kc > 0 && *kt > 0)
            .map(|((p, s), (kt, _, uc))| (p, s, kt, uc))
            .collect();
        list.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)).then_with(|| a.1.cmp(&b.1)));
        list.truncate(limit);
        list
    };
    hydrate_top_sessions(conn, ranked)
}

fn collect_straddling_hours(ranges: &[(i64, i64, String)], start: i64, end: i64) -> HashSet<i64> {
    let mut hours = HashSet::new();
    for &(s, e, _) in ranges {
        if s > start && s.rem_euclid(HOUR_MS) != 0 {
            hours.insert(s.div_euclid(HOUR_MS));
        }
        if e < end && e.rem_euclid(HOUR_MS) != 0 {
            hours.insert(e.div_euclid(HOUR_MS));
        }
    }
    hours
}

#[allow(clippy::too_many_arguments)]
fn ingest_hybrid_sources(
    conn: &Connection,
    f: &StatsFilter,
    bounds: hybrid::HourBoundaries,
    straddling_hours: &HashSet<i64>,
    pass_scope: Option<&str>,
    ranges: &[(i64, i64, String)],
    eval: &mut hybrid::EvalCache,
    acc: &mut OverviewAccums,
) -> rusqlite::Result<()> {
    if let Some((hs, he)) = bounds.rollup_hours {
        let rows = hybrid::query_rollup_rows(conn, f, hs, he, false)?;
        let mut loaded_straddling = HashSet::new();
        for row in rows {
            if straddling_hours.contains(&row.hour_utc) {
                if loaded_straddling.insert(row.hour_utc) {
                    let h_start = row.hour_utc.saturating_mul(HOUR_MS);
                    let raw = hybrid::load_boundary_reqs(
                        conn,
                        &StatsFilter { billing_scope: None, ..f.clone() },
                        h_start,
                        h_start.saturating_add(HOUR_MS),
                        false,
                        true,
                        eval,
                    )?;
                    for r in &raw {
                        acc.ingest_raw_req(r, pass_scope, ranges);
                    }
                    let (c, args) = where_clause(&f.with_range(h_start, h_start.saturating_add(HOUR_MS)), false);
                    let attr_cnt: i64 = conn.query_row(
                        &format!("SELECT COUNT(*) FROM requests r WHERE {c} AND r.connection_id IS NOT NULL"),
                        rusqlite::params_from_iter(args),
                        |r| r.get(0),
                    )?;
                    acc.unfiltered_attributed += attr_cnt;
                }
                continue;
            }
            let eid = eval.resolve_id(
                &row.platform,
                row.model(),
                row.upstream_model(),
                row.served_model(),
                row.connection_id(),
                row.attribution_source(),
                row.provider_key(),
            );
            let uniform = eval.get(eid).spec.is_uniform_for_prompts(row.min_prompt_tokens, row.max_prompt_tokens);
            if !uniform {
                let raw = hybrid::load_rollup_slice_raw(conn, &row, eval, false, true)?;
                for r in &raw {
                    acc.ingest_raw_req(r, pass_scope, ranges);
                }
                if row.connection_id().is_some() {
                    acc.unfiltered_attributed += raw.len() as i64;
                }
                continue;
            }
            let entry = eval.get(eid);
            acc.ingest_rollup_row(&row, entry, pass_scope, ranges);
        }
    }

    for range in [bounds.left_raw, bounds.right_raw].into_iter().flatten() {
        let raw = hybrid::load_boundary_reqs(
            conn,
            &StatsFilter { billing_scope: None, ..f.clone() },
            range.0,
            range.1,
            false,
            true,
            eval,
        )?;
        for r in &raw {
            acc.ingest_raw_req(r, pass_scope, ranges);
        }
        let (c, args) = where_clause(&f.with_range(range.0, range.1), false);
        let attr_cnt: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM requests r WHERE {c} AND r.connection_id IS NOT NULL"),
            rusqlite::params_from_iter(args),
            |r| r.get(0),
        )?;
        acc.unfiltered_attributed += attr_cnt;
    }
    Ok(())
}

pub fn overview(conn: &Connection, f: &StatsFilter) -> rusqlite::Result<Overview> {
    let bounds = hybrid::HourBoundaries::new(f.start, f.end);
    let (bucket_kind, ranges) = trend::buckets(f.start, f.end);
    let straddling_hours = collect_straddling_hours(&ranges, f.start, f.end);

    let mut eval = hybrid::EvalCache::load(conn);
    let mut acc = OverviewAccums::new(ranges.len());
    let pass_scope = match f.billing_scope.as_deref() {
        Some("api") => Some("api"),
        Some("subscription") => Some("subscription"),
        _ => None,
    };
    ingest_hybrid_sources(conn, f, bounds, &straddling_hours, pass_scope, &ranges, &mut eval, &mut acc)?;

    let reqs_total = acc.global.requests;
    let failed = acc.global.failed;
    let cancelled = acc.global.cancelled;
    let unknown = acc.global.unknown;
    let (tokens, token_coverage, overall_hit_rate) = build_token_parts(&acc.global, empty_value(f));

    let official = crate::pricing::budget::load_official_costs_in_range(conn, f.start, f.end).unwrap_or_default();
    let connection_rows = build_connection_rows(conn, acc.per_conn, &official);

    let summary = finalize_cost_summary(
        acc.global.cost,
        acc.any_sub,
        acc.sub_ref_amount,
        acc.sub_ref_credits,
        &connection_rows,
    );
    let model_rows = build_model_rows(acc.per_model);

    let provider_rows = build_provider_rows(acc.per_provider);

    let (previous_start, previous_end) = previous_window(f.start, f.end);
    let previous_total = previous_total_fast(conn, f, previous_start, previous_end, &mut eval)?;
    let has_local = acc.unfiltered_requests > acc.unfiltered_gateway_requests;
    let has_gateway = acc.unfiltered_gateway_requests > 0;
    let provenance_val = provenance_fast(conn, f, has_local, has_gateway)?;
    let sessions = top_sessions_fast(conn, f, &mut eval, 5)?;

    Ok(Overview {
        provenance: provenance_val,
        tokens,
        token_coverage,
        requests: reqs_total,
        failed,
        cancelled,
        unknown,
        cache_hit_rate: overall_hit_rate,
        cost: summary,
        previous_total,
        trend: trend::build_trend(bucket_kind, ranges, acc.trend),
        models: model_rows,
        providers: provider_rows,
        connections: connection_rows,
        attributed: acc.unfiltered_attributed,
        sessions,
    })
}

fn build_token_parts(g: &GlobalAccum, empty: Option<i64>) -> (TokenSplit, TokenCoverage, Option<f64>) {
    let split_field = |sum: i64, known_cnt: i64| -> (Option<i64>, Option<i64>, i64) {
        let unknown = g.requests - known_cnt;
        let val = if g.requests == 0 { empty } else if unknown == 0 { Some(sum) } else { None };
        let known_part = (unknown > 0 && known_cnt > 0).then_some(sum);
        (val, known_part, unknown)
    };
    let (fresh_input, fresh_input_known, fresh_input_unknown) = split_field(g.fresh_input_sum, g.fresh_input_known_count);
    let (output, output_known, output_unknown) = split_field(g.output_sum, g.output_known_count);
    let (cache_read, cache_read_known, cache_read_unknown) = split_field(g.cache_read_sum, g.cache_read_known_count);
    let (cache_write, cache_write_known, cache_write_unknown) = split_field(g.cache_write_sum, g.cache_write_known_count);
    let (total, _, _) = split_field(g.total_sum, g.total_known_count);
    let tokens = TokenSplit {
        fresh_input,
        output,
        cache_read,
        cache_write,
        total,
        fresh_input_known,
        fresh_input_unknown,
        output_known,
        output_unknown,
        cache_read_known,
        cache_read_unknown,
        cache_write_known,
        cache_write_unknown,
    };

    let cov_hit_rate = if g.cache_hit_requests > 0
        && g.cache_hit_denom_sum > 0
        && g.cache_hit_read_sum <= g.cache_hit_denom_sum
    {
        Some(g.cache_hit_read_sum as f64 / g.cache_hit_denom_sum as f64)
    } else {
        None
    };
    let overall_hit_rate = (g.requests > 0 && g.cache_hit_requests == g.requests)
        .then_some(cov_hit_rate)
        .flatten();
    let token_coverage = TokenCoverage {
        known_total: (g.total_known_count > 0).then_some(g.total_sum),
        known_requests: g.total_known_count,
        cache_hit_rate: cov_hit_rate,
        cache_requests: g.cache_hit_requests,
    };
    (tokens, token_coverage, overall_hit_rate)
}

fn build_connection_rows(
    conn: &Connection,
    per_conn: HashMap<Option<String>, ConnAccum>,
    official: &HashMap<String, crate::pricing::budget::OfficialCostSum>,
) -> Vec<ConnectionCostRow> {
    let conn_meta = load_connection_meta(conn);
    let mut connection_rows: Vec<ConnectionCostRow> = per_conn
        .into_iter()
        .map(|(cid, c)| {
            let priced_requests = c.cost.priced_requests;
            let cost_val = c.cost.amount;
            let credits_val = c.cost.credits;
            let (name, platform, budget_daily_usd, budget_monthly_usd) = match cid.as_deref() {
                Some(id) => match conn_meta.get(id) {
                    Some((n, p, d, m)) => (n.clone(), p.clone(), *d, *m),
                    None => (
                        c.fallback_name.unwrap_or_else(|| "已删除的连接".into()),
                        c.newest_platform.2,
                        None,
                        None,
                    ),
                },
                None => ("未归属本机日志".into(), c.newest_platform.2, None, None),
            };
            let off = cid.as_deref().and_then(|id| official.get(id));
            ConnectionCostRow {
                connection_id: cid,
                name,
                platform,
                billing_mode: c.billing_mode.as_str().to_string(),
                price_multiplier: c.price_multiplier,
                requests: c.requests,
                priced_requests,
                known_tokens: c.total_sum,
                cost: cost_val,
                credits: credits_val,
                official_cost_usd: off.map(|o| o.cost_usd),
                official_synced_ms: off.map(|o| o.synced_ms),
                budget_daily_usd,
                budget_monthly_usd,
            }
        })
        .collect();
    connection_rows.sort_by(|a, b| {
        b.cost
            .total_cmp(&a.cost)
            .then_with(|| b.credits.total_cmp(&a.credits))
            .then_with(|| b.requests.cmp(&a.requests))
    });
    connection_rows
}

fn finalize_cost_summary(
    cost_acc: CostAccum,
    any_sub: bool,
    sub_ref_amount: f64,
    sub_ref_credits: f64,
    connection_rows: &[ConnectionCostRow],
) -> CostSummary {
    let mut summary = cost_acc.into_summary();
    if any_sub {
        summary.subscription_ref_amount = Some(sub_ref_amount);
        summary.subscription_ref_credits = Some(sub_ref_credits);
    }
    let mut off_sum = 0.0;
    let mut off_synced: Option<i64> = None;
    let mut off_any = false;
    for row in connection_rows {
        if let Some(v) = row.official_cost_usd {
            off_sum += v;
            off_any = true;
            if let Some(s) = row.official_synced_ms {
                off_synced = Some(off_synced.map_or(s, |prev| prev.max(s)));
            }
        }
    }
    if off_any {
        summary.official_cost_usd = Some(off_sum);
        summary.official_synced_ms = off_synced;
    }
    summary
}

fn build_model_rows(per_model: BTreeMap<(String, Option<String>), ModelAccum>) -> Vec<ModelRow> {
    let mut model_rows: Vec<ModelRow> = per_model
        .into_iter()
        .map(|((platform, model), m)| {
            let (price_source, price_checked) = match m.newest_priced {
                Some((_, _, src, kind)) => (
                    Some(src),
                    (kind == "builtin").then(|| crate::pricing::verified_on().to_string()),
                ),
                None => match model.as_deref().and_then(|name| crate::pricing::price_source(Some(platform.as_str()), name)) {
                    Some((src, date)) => (Some(src), (!date.is_empty()).then(|| date.to_string())),
                    None => (None, None),
                },
            };
            let cache_hit_rate = if m.cache_hit_requests > 0
                && m.cache_hit_denom_sum > 0
                && m.cache_hit_read_sum <= m.cache_hit_denom_sum
            {
                Some(m.cache_hit_read_sum as f64 / m.cache_hit_denom_sum as f64)
            } else {
                None
            };
            let priced_requests = m.cost.priced_requests;
            let cost_val = (priced_requests > 0).then_some(m.cost.amount);
            ModelRow {
                price_source,
                price_checked,
                multiplier_hint: if m.mult_conflict { None } else { m.mult_hint },
                platform,
                model,
                requests: m.requests,
                tokens: if m.total_known_count == m.requests { Some(m.total_sum) } else { None },
                known_tokens: m.total_sum,
                known_requests: m.total_known_count,
                cache_hit_rate,
                avg_duration_ms: (m.duration_count > 0).then(|| m.duration_sum as f64 / m.duration_count as f64),
                cost: cost_val,
                priced_requests,
            }
        })
        .collect();
    model_rows.sort_by(|a, b| b.known_tokens.cmp(&a.known_tokens).then(b.requests.cmp(&a.requests)));
    model_rows
}

fn build_provider_rows(per_provider: HashMap<String, ProviderAccum>) -> Vec<ProviderRow> {
    let mut provider_rows: Vec<ProviderRow> = per_provider
        .into_iter()
        .map(|(platform, p)| ProviderRow {
            platform,
            requests: p.requests,
            tokens: if p.total_known_count == p.requests { Some(p.total_sum) } else { None },
            known_tokens: p.total_sum,
            known_requests: p.total_known_count,
            cost: p.cost.into_summary(),
        })
        .collect();
    provider_rows.sort_by(|a, b| {
        b.known_tokens
            .cmp(&a.known_tokens)
            .then(b.requests.cmp(&a.requests))
            .then(a.platform.cmp(&b.platform))
    });
    provider_rows
}

#[cfg(test)]
pub(crate) fn overview_legacy(conn: &Connection, f: &StatsFilter) -> rusqlite::Result<Overview> {
    let mut sub_ref_amount: Option<f64> = None;
    let mut sub_ref_credits: Option<f64> = None;
    let reqs = if f.billing_scope.as_deref() == Some("api") {
        let all = load(conn, &StatsFilter { billing_scope: None, ..f.clone() }, false, true)?;
        let (mut sa, mut sc, mut any_sub) = (0.0, 0.0, false);
        let mut kept = Vec::with_capacity(all.len());
        for r in all {
            if r.billing_mode == crate::pricing::BillingMode::Api {
                kept.push(r);
            } else {
                if r.billing_mode == crate::pricing::BillingMode::Subscription {
                    if let Some(c) = r.cost {
                        sa += c;
                        any_sub = true;
                    }
                }
                if let Some(cr) = r.credits.filter(|v| v.is_finite() && *v > 0.0) {
                    sc += cr;
                    any_sub = true;
                }
            }
        }
        if any_sub {
            sub_ref_amount = Some(sa);
            sub_ref_credits = Some(sc);
        }
        kept
    } else {
        load(conn, f, false, true)?
    };
    let empty = empty_value(f);
    let (previous_start, previous_end) = previous_window(f.start, f.end);
    let previous = load(conn, &f.with_range(previous_start, previous_end), false, false)?;
    let cache_known: Vec<&Req> = reqs.iter().filter(|r| r.cache_read.is_some() && r.hit_denominator.is_some()).collect();
    let official = crate::pricing::budget::load_official_costs_in_range(conn, f.start, f.end).unwrap_or_default();
    let connection_rows = connection_costs(conn, &reqs, &official);
    let mut summary = cost(reqs.iter());
    summary.subscription_ref_amount = sub_ref_amount;
    summary.subscription_ref_credits = sub_ref_credits;
    let mut off_sum = 0.0;
    let mut off_synced: Option<i64> = None;
    let mut off_any = false;
    for row in &connection_rows {
        if let Some(v) = row.official_cost_usd {
            off_sum += v;
            off_any = true;
            if let Some(s) = row.official_synced_ms {
                off_synced = Some(off_synced.map_or(s, |prev| prev.max(s)));
            }
        }
    }
    if off_any {
        summary.official_cost_usd = Some(off_sum);
        summary.official_synced_ms = off_synced;
    }
    Ok(Overview {
        provenance: provenance(conn, f)?,
        tokens: split(reqs.iter(), empty),
        token_coverage: {
            let coverage = crate::data_contract::Coverage::of(reqs.iter().map(|r| r.total));
            TokenCoverage {
                known_total: coverage.total(),
                known_requests: coverage.known(),
                cache_hit_rate: hit_rate(cache_known.iter().copied()),
                cache_requests: cache_known.len() as i64,
            }
        },
        requests: reqs.len() as i64,
        failed: reqs.iter().filter(|r| r.failed).count() as i64,
        cancelled: reqs.iter().filter(|r| r.cancelled).count() as i64,
        unknown: reqs.iter().filter(|r| r.unknown).count() as i64,
        cache_hit_rate: hit_rate(reqs.iter()),
        cost: summary,
        previous_total: if previous.is_empty() { None } else { sum_known(previous.iter(), |r| r.total, None) },
        trend: trend(&reqs, f.start, f.end),
        models: models(&reqs),
        providers: providers(&reqs),
        connections: connection_rows,
        attributed: count_attributed(conn, f)?,
        sessions: top_sessions(conn, &reqs, 5)?,
    })
}

/// 对比用的上一周期：按**整天**往前平移，长度与本期相同。
///
/// 本期是「今天 00:00 → 此刻」时，上期是「昨天 00:00 → 昨天此刻」，与界面文案「较昨天同时段」一致。
/// 以前取 `[start - span, start)`，今天上午 10 点对比的是昨天 14:00–24:00（P4 审计 D8）。
/// 已结束的整天区间（span 恰为整天）平移结果与旧算法相同。
pub fn previous_window(start: i64, end: i64) -> (i64, i64) {
    const DAY_MS: i64 = 86_400_000;
    let span = (end - start).max(0);
    let days = ((span + DAY_MS - 1) / DAY_MS).max(1) as u64;
    // 按本地日历减天数（夏令时切换日也落在同一钟点）；时区异常时退回固定 24 小时
    let previous_start = Local
        .timestamp_millis_opt(start)
        .single()
        .and_then(|at| at.checked_sub_days(chrono::Days::new(days)))
        .map(|at| at.timestamp_millis())
        .unwrap_or(start - days as i64 * DAY_MS);
    (previous_start, previous_start + span)
}

/// 概览的来源元数据：与统计本身用同一组过滤条件（含退化行排除），只是另取一次「现存最早」。
#[cfg(test)]
pub fn provenance(conn: &Connection, f: &StatsFilter) -> rusqlite::Result<crate::data_contract::Provenance> {
    let (range, range_args) = where_clause(f, false);
    let (scope, scope_args) = where_clause(&f.with_range(i64::MIN, i64::MAX), false);
    crate::data_contract::requests_provenance(
        conn,
        f.start,
        f.end,
        &range,
        &range_args,
        &scope,
        &scope_args,
        Local::now().timestamp_millis(),
    )
}

#[cfg(test)]
pub fn count_attributed(conn: &Connection, f: &StatsFilter) -> rusqlite::Result<i64> {
    let (clause, args) = where_clause(f, false);
    conn.query_row(
        &format!("SELECT COUNT(*) FROM requests r WHERE {clause} AND r.connection_id IS NOT NULL"),
        rusqlite::params_from_iter(args),
        |r| r.get(0),
    )
}

#[cfg(test)]
mod token_split_tests {
    use super::*;

    fn req_record(key: &str, ts: i64, cache_write: Option<i64>) -> crate::db::RequestRecord {
        crate::db::RequestRecord {
            platform: "claude".into(),
            source: "test-claude".into(),
            dedup_key: key.into(),
            session_id: None,
            ts,
            model: Some("claude-sonnet-4-5".into()),
            input_tokens: Some(100),
            output_tokens: Some(50),
            cache_read_tokens: Some(0),
            cache_write_tokens: cache_write,
            total_tokens: Some(150 + cache_write.unwrap_or(0)),
            effort: None,
        }
    }

    #[test]
    fn build_token_parts_distinguishes_all_unknown_from_partial_zero_and_positive() {
        let all_unknown = GlobalAccum {
            requests: 3,
            cache_write_sum: 0,
            cache_write_known_count: 0,
            ..Default::default()
        };
        let (tok, _, _) = build_token_parts(&all_unknown, Some(0));
        assert_eq!((tok.cache_write, tok.cache_write_known, tok.cache_write_unknown), (None, None, 3));

        let partial_zero = GlobalAccum {
            requests: 3,
            cache_write_sum: 0,
            cache_write_known_count: 1,
            ..Default::default()
        };
        let (tok, _, _) = build_token_parts(&partial_zero, Some(0));
        assert_eq!((tok.cache_write, tok.cache_write_known, tok.cache_write_unknown), (None, Some(0), 2));

        let partial_positive = GlobalAccum {
            requests: 4,
            cache_write_sum: 250,
            cache_write_known_count: 2,
            ..Default::default()
        };
        let (tok, _, _) = build_token_parts(&partial_positive, Some(0));
        assert_eq!((tok.cache_write, tok.cache_write_known, tok.cache_write_unknown), (None, Some(250), 2));
    }

    #[test]
    fn overview_and_legacy_agree_on_all_unknown_and_partial_cache_write() {
        let mut conn = crate::db::open(std::path::Path::new(":memory:")).unwrap();
        let f = StatsFilter { start: 0, end: 100_000, ..Default::default() };

        // (a) 全未知：exact=None, known=None, unknown=2
        crate::db::insert_records(&mut conn, &[
            req_record("u1", 1_000, None),
            req_record("u2", 2_000, None),
        ]).unwrap();
        let ov = overview(&conn, &f).unwrap();
        let legacy = overview_legacy(&conn, &f).unwrap();
        assert_eq!((ov.tokens.cache_write, ov.tokens.cache_write_known, ov.tokens.cache_write_unknown), (None, None, 2));
        assert_eq!(ov.tokens, legacy.tokens);

        // (b) 部分已知且和为 0：exact=None, known=Some(0), unknown=2
        crate::db::insert_records(&mut conn, &[req_record("z1", 3_000, Some(0))]).unwrap();
        let ov = overview(&conn, &f).unwrap();
        let legacy = overview_legacy(&conn, &f).unwrap();
        assert_eq!((ov.tokens.cache_write, ov.tokens.cache_write_known, ov.tokens.cache_write_unknown), (None, Some(0), 2));
        assert_eq!(ov.tokens, legacy.tokens);

        // (c) 部分已知且和为正：exact=None, known=Some(400), unknown=2
        crate::db::insert_records(&mut conn, &[req_record("p1", 4_000, Some(400))]).unwrap();
        let ov = overview(&conn, &f).unwrap();
        let legacy = overview_legacy(&conn, &f).unwrap();
        assert_eq!((ov.tokens.cache_write, ov.tokens.cache_write_known, ov.tokens.cache_write_unknown), (None, Some(400), 2));
        assert_eq!(ov.tokens, legacy.tokens);
    }
}
