//! 概览查询（`overview`）的增量累加器与混合桶/原始行归集辅助模块。

use std::collections::{BTreeMap, BTreeSet, HashMap};
use crate::db::rollup::HOUR_MS;
use super::{hybrid, trend, CostSummary, Req};

#[derive(Default, Clone)]
pub(super) struct CostAccum {
    pub amount: f64,
    pub api_amount: f64,
    pub subscription_amount: f64,
    pub free_requests: i64,
    pub priced_requests: i64,
    pub requests: i64,
    pub credits: f64,
    pub credited_requests: i64,
    pub unpriced_no_price: BTreeSet<String>,
    pub unpriced_no_usage: i64,
    pub unpriced_partial: i64,
}

impl CostAccum {
    pub fn add_credits(&mut self, credits_sum: f64, credited_requests: i64) {
        if credited_requests > 0 {
            self.credits += credits_sum;
            self.credited_requests += credited_requests;
        }
    }

    pub fn add_priced(&mut self, count: i64, amount: f64, mode: crate::pricing::BillingMode) {
        self.amount += amount;
        self.priced_requests += count;
        match mode {
            crate::pricing::BillingMode::Api => self.api_amount += amount,
            crate::pricing::BillingMode::Subscription => self.subscription_amount += amount,
            crate::pricing::BillingMode::Free => self.free_requests += count,
        }
    }

    pub fn add_unpriced(&mut self, count: i64, reason: Option<&'static str>, platform: &str, model: Option<&str>) {
        match reason {
            Some("no_price") => {
                if let Some(m) = model {
                    self.unpriced_no_price.insert(format!("{platform}:{m}"));
                } else {
                    self.unpriced_partial += count;
                }
            }
            Some("no_usage") => self.unpriced_no_usage += count,
            _ => self.unpriced_partial += count,
        }
    }

    pub fn into_summary(self) -> CostSummary {
        CostSummary {
            amount: self.amount,
            api_amount: self.api_amount,
            subscription_amount: self.subscription_amount,
            free_requests: self.free_requests,
            priced_requests: self.priced_requests,
            requests: self.requests,
            credits: self.credits,
            credited_requests: self.credited_requests,
            official_cost_usd: None,
            official_synced_ms: None,
            subscription_ref_amount: None,
            subscription_ref_credits: None,
            unpriced_no_price: self.unpriced_no_price.into_iter().collect(),
            unpriced_no_usage: self.unpriced_no_usage,
            unpriced_partial: self.unpriced_partial,
        }
    }
}

#[derive(Default)]
pub(super) struct GlobalAccum {
    pub requests: i64,
    pub failed: i64,
    pub cancelled: i64,
    pub unknown: i64,
    pub fresh_input_sum: i64,
    pub fresh_input_known_count: i64,
    pub output_sum: i64,
    pub output_known_count: i64,
    pub cache_read_sum: i64,
    pub cache_read_known_count: i64,
    pub cache_write_sum: i64,
    pub cache_write_known_count: i64,
    pub total_sum: i64,
    pub total_known_count: i64,
    pub cache_hit_requests: i64,
    pub cache_hit_read_sum: i64,
    pub cache_hit_denom_sum: i64,
    pub cost: CostAccum,
}

#[derive(Default)]
pub(super) struct ModelAccum {
    pub requests: i64,
    pub total_sum: i64,
    pub total_known_count: i64,
    pub cache_hit_requests: i64,
    pub cache_hit_read_sum: i64,
    pub cache_hit_denom_sum: i64,
    pub duration_sum: i64,
    pub duration_count: i64,
    pub cost: CostAccum,
    pub newest_priced: Option<(i64, i64, String, String)>,
    pub mult_hint: Option<f64>,
    pub mult_conflict: bool,
}

impl ModelAccum {
    pub fn record_price_meta(&mut self, ts: i64, tie_id: i64, source: &str, source_kind: &str, multiplier: f64) {
        let key = (ts, tie_id);
        let replace = match &self.newest_priced {
            None => true,
            Some((prev_ts, prev_id, _, _)) => key > (*prev_ts, *prev_id),
        };
        if replace {
            self.newest_priced = Some((ts, tie_id, source.to_string(), source_kind.to_string()));
        }
        if (multiplier - 1.0).abs() > 1e-6 {
            match self.mult_hint {
                None => self.mult_hint = Some(multiplier),
                Some(first) if (multiplier - first).abs() >= 1e-6 => self.mult_conflict = true,
                _ => {}
            }
        }
    }
}

#[derive(Default)]
pub(super) struct ProviderAccum {
    pub requests: i64,
    pub total_sum: i64,
    pub total_known_count: i64,
    pub cost: CostAccum,
}

pub(super) struct ConnAccum {
    pub billing_mode: crate::pricing::BillingMode,
    pub price_multiplier: f64,
    pub requests: i64,
    pub total_sum: i64,
    pub total_known_count: i64,
    pub cost: CostAccum,
    pub newest_platform: (i64, i64, String),
    pub fallback_name: Option<String>,
}

pub(super) struct OverviewAccums {
    pub global: GlobalAccum,
    pub per_model: BTreeMap<(String, Option<String>), ModelAccum>,
    pub per_provider: HashMap<String, ProviderAccum>,
    pub per_conn: HashMap<Option<String>, ConnAccum>,
    pub trend: Vec<trend::TrendBucketAccum>,
    pub sub_ref_amount: f64,
    pub sub_ref_credits: f64,
    pub any_sub: bool,
    pub unfiltered_requests: i64,
    pub unfiltered_gateway_requests: i64,
    pub unfiltered_attributed: i64,
}

impl OverviewAccums {
    pub fn new(bucket_count: usize) -> Self {
        Self {
            global: GlobalAccum::default(),
            per_model: BTreeMap::new(),
            per_provider: HashMap::new(),
            per_conn: HashMap::new(),
            trend: vec![trend::TrendBucketAccum::default(); bucket_count],
            sub_ref_amount: 0.0,
            sub_ref_credits: 0.0,
            any_sub: false,
            unfiltered_requests: 0,
            unfiltered_gateway_requests: 0,
            unfiltered_attributed: 0,
        }
    }

    pub fn ingest_raw_req(
        &mut self,
        r: &Req,
        scope_mode: Option<&str>,
        ranges: &[(i64, i64, String)],
    ) {
        self.unfiltered_requests += 1;
        if r.source.starts_with("gateway") {
            self.unfiltered_gateway_requests += 1;
        }
        if scope_mode == Some("api") && r.billing_mode != crate::pricing::BillingMode::Api {
            if r.billing_mode == crate::pricing::BillingMode::Subscription {
                if let Some(c) = r.cost {
                    self.sub_ref_amount += c;
                    self.any_sub = true;
                }
            }
            if let Some(cr) = r.credits.filter(|v| v.is_finite() && *v > 0.0) {
                self.sub_ref_credits += cr;
                self.any_sub = true;
            }
            return;
        }
        if scope_mode == Some("subscription") && r.billing_mode != crate::pricing::BillingMode::Subscription {
            return;
        }

        self.global.requests += 1;
        if r.failed { self.global.failed += 1; }
        if r.cancelled { self.global.cancelled += 1; }
        if r.unknown { self.global.unknown += 1; }
        if let Some(v) = r.fresh_input {
            self.global.fresh_input_sum += v;
            self.global.fresh_input_known_count += 1;
        }
        if let Some(v) = r.output {
            self.global.output_sum += v;
            self.global.output_known_count += 1;
        }
        if let Some(v) = r.cache_read {
            self.global.cache_read_sum += v;
            self.global.cache_read_known_count += 1;
        }
        if let Some(v) = r.cache_write {
            self.global.cache_write_sum += v;
            self.global.cache_write_known_count += 1;
        }
        if let Some(v) = r.total {
            self.global.total_sum += v;
            self.global.total_known_count += 1;
        }
        if let (Some(cr), Some(den)) = (r.cache_read, r.hit_denominator) {
            self.global.cache_hit_requests += 1;
            self.global.cache_hit_read_sum += cr;
            self.global.cache_hit_denom_sum += den;
        }

        let cr_val = r.credits.filter(|v| v.is_finite() && *v > 0.0);
        let cr_cnt = i64::from(cr_val.is_some());
        let cr_sum = cr_val.unwrap_or(0.0);
        let eff_model = r.effective_model.as_deref().or(r.model.as_deref());

        let m_entry = self.per_model.entry((r.platform.clone(), r.model.clone())).or_default();
        m_entry.requests += 1;
        if let Some(v) = r.total {
            m_entry.total_sum += v;
            m_entry.total_known_count += 1;
        }
        if let (Some(cr), Some(den)) = (r.cache_read, r.hit_denominator) {
            m_entry.cache_hit_requests += 1;
            m_entry.cache_hit_read_sum += cr;
            m_entry.cache_hit_denom_sum += den;
        }
        if let Some(d) = r.duration_ms {
            m_entry.duration_sum += d;
            m_entry.duration_count += 1;
        }

        let p_entry = self.per_provider.entry(r.platform.clone()).or_default();
        p_entry.requests += 1;
        if let Some(v) = r.total {
            p_entry.total_sum += v;
            p_entry.total_known_count += 1;
        }

        let cid = r.attribution.is_connection().then(|| r.attribution.connection_id.clone()).flatten();
        let c_entry = self.per_conn.entry(cid).or_insert_with(|| ConnAccum {
            billing_mode: r.billing_mode,
            price_multiplier: r.price_multiplier,
            requests: 0,
            total_sum: 0,
            total_known_count: 0,
            cost: CostAccum::default(),
            newest_platform: (r.ts, r.id, r.platform.clone()),
            fallback_name: r.attribution.name.clone(),
        });
        c_entry.requests += 1;
        if let Some(v) = r.total {
            c_entry.total_sum += v;
            c_entry.total_known_count += 1;
        }
        if (r.ts, r.id) > (c_entry.newest_platform.0, c_entry.newest_platform.1) {
            c_entry.newest_platform = (r.ts, r.id, r.platform.clone());
        }

        self.global.cost.requests += 1;
        self.global.cost.add_credits(cr_sum, cr_cnt);
        m_entry.cost.requests += 1;
        m_entry.cost.add_credits(cr_sum, cr_cnt);
        p_entry.cost.requests += 1;
        p_entry.cost.add_credits(cr_sum, cr_cnt);
        c_entry.cost.requests += 1;
        c_entry.cost.add_credits(cr_sum, cr_cnt);

        if let Some(c) = r.cost {
            self.global.cost.add_priced(1, c, r.billing_mode);
            m_entry.cost.add_priced(1, c, r.billing_mode);
            p_entry.cost.add_priced(1, c, r.billing_mode);
            c_entry.cost.add_priced(1, c, r.billing_mode);
            if let Some(p) = &r.price {
                m_entry.record_price_meta(r.ts, r.id, &p.source, &p.source_kind, p.multiplier);
            }
        } else {
            self.global.cost.add_unpriced(1, r.unpriced_reason, &r.platform, eff_model);
            m_entry.cost.add_unpriced(1, r.unpriced_reason, &r.platform, eff_model);
            p_entry.cost.add_unpriced(1, r.unpriced_reason, &r.platform, eff_model);
            c_entry.cost.add_unpriced(1, r.unpriced_reason, &r.platform, eff_model);
        }

        if let Some(bi) = trend::find_bucket_idx(ranges, r.ts) {
            self.trend[bi].add_req(r);
        }
    }

    pub fn ingest_rollup_row(
        &mut self,
        row: &hybrid::RollupRow,
        entry: &hybrid::EvalEntry,
        scope_mode: Option<&str>,
        ranges: &[(i64, i64, String)],
    ) {
        self.unfiltered_requests += row.requests;
        self.unfiltered_gateway_requests += row.gateway_requests;
        if row.connection_id().is_some() {
            self.unfiltered_attributed += row.requests;
        }

        let mode = entry.spec.billing_mode;
        let h_start = row.hour_utc.saturating_mul(HOUR_MS);
        let at = chrono::DateTime::from_timestamp_millis(h_start).unwrap_or_else(chrono::Utc::now);

        let priced = if row.io_known() {
            entry.spec.rollup_cost(
                at,
                row.min_prompt_tokens,
                row.p_fresh_input_sum,
                row.p_output_sum,
                row.p_cache_read_sum,
                row.p_cache_write_5m_sum,
                row.p_cache_write_1h_sum,
                row.reasoning_sum,
                row.tool_sum,
            )
        } else {
            None
        };

        if scope_mode == Some("api") && mode != crate::pricing::BillingMode::Api {
            if mode == crate::pricing::BillingMode::Subscription {
                if let Some((c, _)) = &priced {
                    self.sub_ref_amount += *c;
                    self.any_sub = true;
                }
            }
            if row.credited_requests > 0 {
                self.sub_ref_credits += row.credits_sum;
                self.any_sub = true;
            }
            return;
        }
        if scope_mode == Some("subscription") && mode != crate::pricing::BillingMode::Subscription {
            return;
        }

        self.add_rollup_global_tokens(row);
        self.add_rollup_breakdowns_and_costs(row, entry, h_start, priced.as_ref());
        self.add_rollup_trend_bucket(row, h_start, priced.as_ref(), ranges);
    }

    fn add_rollup_global_tokens(&mut self, row: &hybrid::RollupRow) {
        self.global.requests += row.requests;
        match row.status_kind.as_str() {
            "error" => self.global.failed += row.requests,
            "cancelled" => self.global.cancelled += row.requests,
            "unknown" => self.global.unknown += row.requests,
            _ => {}
        }
        if row.fresh_input_known() {
            self.global.fresh_input_sum += row.fresh_input_sum;
            self.global.fresh_input_known_count += row.requests;
        }
        if row.output_known() {
            self.global.output_sum += row.output_sum;
            self.global.output_known_count += row.requests;
        }
        if row.cache_read_known() {
            self.global.cache_read_sum += row.cache_read_sum;
            self.global.cache_read_known_count += row.requests;
        }
        if row.cache_write_known() {
            self.global.cache_write_sum += row.cache_write_sum;
            self.global.cache_write_known_count += row.requests;
        }
        if row.total_known() {
            self.global.total_sum += row.total_sum;
            self.global.total_known_count += row.requests;
        }
        if row.cache_hit_computable() {
            self.global.cache_hit_requests += row.requests;
            self.global.cache_hit_read_sum += row.cache_hit_read_sum;
            self.global.cache_hit_denom_sum += row.cache_hit_denom_sum;
        }
    }

    fn add_rollup_breakdowns_and_costs(
        &mut self,
        row: &hybrid::RollupRow,
        entry: &hybrid::EvalEntry,
        h_start: i64,
        priced: Option<&(f64, crate::pricing::AppliedPrice)>,
    ) {
        let mode = entry.spec.billing_mode;
        let t_ok = row.total_known();
        let hit_ok = row.cache_hit_computable();

        let m_entry = self.per_model.entry((row.platform.clone(), row.model().map(str::to_string))).or_default();
        m_entry.requests += row.requests;
        if t_ok {
            m_entry.total_sum += row.total_sum;
            m_entry.total_known_count += row.requests;
        }
        if hit_ok {
            m_entry.cache_hit_requests += row.requests;
            m_entry.cache_hit_read_sum += row.cache_hit_read_sum;
            m_entry.cache_hit_denom_sum += row.cache_hit_denom_sum;
        }
        m_entry.duration_sum += row.duration_sum;
        m_entry.duration_count += row.duration_count;

        let p_entry = self.per_provider.entry(row.platform.clone()).or_default();
        p_entry.requests += row.requests;
        if t_ok {
            p_entry.total_sum += row.total_sum;
            p_entry.total_known_count += row.requests;
        }

        let cid = entry.effective_conn_id.clone();
        let eff_ts = if row.max_ts >= 0 { row.max_ts } else { h_start + HOUR_MS - 1 };
        let c_entry = self.per_conn.entry(cid).or_insert_with(|| ConnAccum {
            billing_mode: mode,
            price_multiplier: entry.spec.price_multiplier,
            requests: 0,
            total_sum: 0,
            total_known_count: 0,
            cost: CostAccum::default(),
            newest_platform: (eff_ts, 0, row.platform.clone()),
            fallback_name: entry.attribution.name.clone(),
        });
        c_entry.requests += row.requests;
        if t_ok {
            c_entry.total_sum += row.total_sum;
            c_entry.total_known_count += row.requests;
        }
        if (eff_ts, 0) > (c_entry.newest_platform.0, c_entry.newest_platform.1) {
            c_entry.newest_platform = (eff_ts, 0, row.platform.clone());
        }

        self.global.cost.requests += row.requests;
        self.global.cost.add_credits(row.credits_sum, row.credited_requests);
        m_entry.cost.requests += row.requests;
        m_entry.cost.add_credits(row.credits_sum, row.credited_requests);
        p_entry.cost.requests += row.requests;
        p_entry.cost.add_credits(row.credits_sum, row.credited_requests);
        c_entry.cost.requests += row.requests;
        c_entry.cost.add_credits(row.credits_sum, row.credited_requests);

        if let Some((c, applied)) = priced {
            self.global.cost.add_priced(row.requests, *c, mode);
            m_entry.cost.add_priced(row.requests, *c, mode);
            p_entry.cost.add_priced(row.requests, *c, mode);
            c_entry.cost.add_priced(row.requests, *c, mode);
            m_entry.record_price_meta(eff_ts, 0, &applied.source, &applied.source_kind, applied.multiplier);
        } else if !row.io_known() {
            let partial = row.any_usage_count();
            let no_usage = row.requests - partial;
            if partial > 0 {
                self.global.cost.unpriced_partial += partial;
                m_entry.cost.unpriced_partial += partial;
                p_entry.cost.unpriced_partial += partial;
                c_entry.cost.unpriced_partial += partial;
            }
            if no_usage > 0 {
                self.global.cost.unpriced_no_usage += no_usage;
                m_entry.cost.unpriced_no_usage += no_usage;
                p_entry.cost.unpriced_no_usage += no_usage;
                c_entry.cost.unpriced_no_usage += no_usage;
            }
        } else {
            let reason = entry.spec.unpriced_reason_when_io_known();
            let eff_model = entry.spec.primary_model.as_deref().or_else(|| row.model());
            self.global.cost.add_unpriced(row.requests, reason, &row.platform, eff_model);
            m_entry.cost.add_unpriced(row.requests, reason, &row.platform, eff_model);
            p_entry.cost.add_unpriced(row.requests, reason, &row.platform, eff_model);
            c_entry.cost.add_unpriced(row.requests, reason, &row.platform, eff_model);
        }
    }

    fn add_rollup_trend_bucket(
        &mut self,
        row: &hybrid::RollupRow,
        h_start: i64,
        priced: Option<&(f64, crate::pricing::AppliedPrice)>,
        ranges: &[(i64, i64, String)],
    ) {
        let Some(bi) = trend::find_bucket_idx(ranges, h_start) else {
            return;
        };
        let fi_ok = row.fresh_input_known();
        let o_ok = row.output_known();
        let cr_ok = row.cache_read_known();
        let cw_ok = row.cache_write_known();
        let t_ok = row.total_known();
        let hit_ok = row.cache_hit_computable();

        let b = &mut self.trend[bi];
        b.requests += row.requests;
        if fi_ok {
            b.fresh_input_sum += row.fresh_input_sum;
            b.fresh_input_known_count += row.requests;
        }
        if o_ok {
            b.output_sum += row.output_sum;
            b.output_known_count += row.requests;
        }
        if cr_ok {
            b.cache_read_sum += row.cache_read_sum;
            b.cache_read_known_count += row.requests;
        }
        if cw_ok {
            b.cache_write_sum += row.cache_write_sum;
            b.cache_write_known_count += row.requests;
        }
        if t_ok {
            b.total_sum += row.total_sum;
            b.total_known_count += row.requests;
        }
        if !t_ok || !fi_ok {
            b.unknown_requests += row.requests;
        }
        if hit_ok {
            b.cache_hit_requests += row.requests;
            b.cache_hit_read_sum += row.cache_hit_read_sum;
            b.cache_hit_denom_sum += row.cache_hit_denom_sum;
        }
        if let Some((c, _)) = priced {
            b.cost += *c;
        }
    }
}
