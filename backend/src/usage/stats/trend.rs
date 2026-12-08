use chrono::{Duration, Local, NaiveDate, TimeZone, Timelike};
use serde::Serialize;
use super::*;

#[derive(Debug, Serialize)]
pub struct TrendBucket {
    pub start: i64,
    pub end: i64,
    pub label: String,
    pub fresh_input: Option<i64>,
    pub output: Option<i64>,
    pub cache_read: Option<i64>,
    pub cache_write: Option<i64>,
    pub total: Option<i64>,
    pub requests: i64,
    /// 分桶内未提供完整 Token 分项或总量的请求数；大于 0 时分项按已知小计汇总，不抹零整根柱子。
    pub unknown_requests: i64,
    /// 分桶内可计算请求的输入缓存命中率（0.0..=1.0）；无可计算请求时为 None。
    pub cache_hit_rate: Option<f64>,
    /// 已计价部分的估算费用
    pub cost: f64,
}

#[derive(Debug, Serialize)]
pub struct Trend {
    /// "1h" | "2h" | "day" | "week"，界面据此写「每小时 / 每 2 小时 / 每天 / 每周」
    pub bucket: &'static str,
    pub points: Vec<TrendBucket>,
}


pub fn local_ms(date: NaiveDate) -> i64 {
    let naive = date.and_hms_opt(0, 0, 0).expect("零点总是有效");
    Local.from_local_datetime(&naive).earliest().map(|d| d.timestamp_millis()).unwrap_or_else(|| naive.and_utc().timestamp_millis())
}

pub fn local_date(ms: i64) -> NaiveDate {
    Local.timestamp_millis_opt(ms).single().map(|d| d.date_naive()).unwrap_or_default()
}

/// 趋势分桶：单日内按 1 小时，两天内按 2 小时，62 天内按天，更长按周；边界跟随本地时区
pub fn buckets(start: i64, end: i64) -> (&'static str, Vec<(i64, i64, String)>) {
    let span = end - start;
    let mut out = Vec::new();
    if span <= 86_400_000 {
        let first = Local.timestamp_millis_opt(start).single();
        // 对齐到整点，保证单日刻度落在 00:00 / 01:00 …
        let mut at = first
            .and_then(|d| d.with_minute(0)?.with_second(0)?.with_nanosecond(0))
            .map(|d| d.timestamp_millis())
            .unwrap_or(start);
        while at < end {
            let next = at + 3_600_000;
            let label = Local.timestamp_millis_opt(at).single().map(|d| d.format("%H:%M").to_string()).unwrap_or_default();
            out.push((at.max(start), next.min(end), label));
            at = next;
        }
        return ("1h", out);
    }
    if span <= 2 * 86_400_000 {
        let first = Local.timestamp_millis_opt(start).single();
        // 对齐到偶数整点，保证刻度落在 00:00 / 02:00 …
        let mut at = first
            .and_then(|d| d.with_minute(0)?.with_second(0)?.with_nanosecond(0))
            .map(|d| d - Duration::hours(i64::from(d.hour() % 2)))
            .map(|d| d.timestamp_millis())
            .unwrap_or(start);
        while at < end {
            let next = at + 2 * 3_600_000;
            let label = Local.timestamp_millis_opt(at).single().map(|d| d.format("%H:%M").to_string()).unwrap_or_default();
            out.push((at.max(start), next.min(end), label));
            at = next;
        }
        return ("2h", out);
    }
    let step = if span <= 62 * 86_400_000 { 1 } else { 7 };
    let mut day = local_date(start);
    loop {
        let at = local_ms(day);
        if at >= end {
            break;
        }
        let next_day = day + Duration::days(step);
        out.push((at.max(start), local_ms(next_day).min(end), day.format("%m/%d").to_string()));
        day = next_day;
    }
    (if step == 1 { "day" } else { "week" }, out)
}

#[inline]
pub(crate) fn find_bucket_idx(ranges: &[(i64, i64, String)], ts: i64) -> Option<usize> {
    let pos = ranges.partition_point(|(s, _, _)| *s <= ts);
    if pos > 0 {
        let i = pos - 1;
        if ts >= ranges[i].0 && ts < ranges[i].1 {
            return Some(i);
        }
    }
    None
}

#[derive(Default, Clone)]
pub(crate) struct TrendBucketAccum {
    pub requests: i64,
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
    pub unknown_requests: i64,
    pub cache_hit_requests: i64,
    pub cache_hit_read_sum: i64,
    pub cache_hit_denom_sum: i64,
    pub cost: f64,
}

impl TrendBucketAccum {
    pub fn add_req(&mut self, r: &Req) {
        self.requests += 1;
        if let Some(v) = r.fresh_input {
            self.fresh_input_sum += v;
            self.fresh_input_known_count += 1;
        }
        if let Some(v) = r.output {
            self.output_sum += v;
            self.output_known_count += 1;
        }
        if let Some(v) = r.cache_read {
            self.cache_read_sum += v;
            self.cache_read_known_count += 1;
        }
        if let Some(v) = r.cache_write {
            self.cache_write_sum += v;
            self.cache_write_known_count += 1;
        }
        if let Some(v) = r.total {
            self.total_sum += v;
            self.total_known_count += 1;
        }
        if r.total.is_none() || r.fresh_input.is_none() {
            self.unknown_requests += 1;
        }
        if let (Some(cr), Some(den)) = (r.cache_read, r.hit_denominator) {
            self.cache_hit_requests += 1;
            self.cache_hit_read_sum += cr;
            self.cache_hit_denom_sum += den;
        }
        if let Some(c) = r.cost {
            self.cost += c;
        }
    }

    pub fn into_bucket(self, start: i64, end: i64, label: String) -> TrendBucket {
        let known_or_none = |sum: i64, known: i64| -> Option<i64> {
            if self.requests == 0 {
                Some(0)
            } else if known > 0 {
                Some(sum)
            } else {
                None
            }
        };
        let cache_hit_rate = if self.cache_hit_requests > 0
            && self.cache_hit_denom_sum > 0
            && self.cache_hit_read_sum <= self.cache_hit_denom_sum
        {
            Some(self.cache_hit_read_sum as f64 / self.cache_hit_denom_sum as f64)
        } else {
            None
        };
        TrendBucket {
            start,
            end,
            label,
            fresh_input: known_or_none(self.fresh_input_sum, self.fresh_input_known_count),
            output: known_or_none(self.output_sum, self.output_known_count),
            cache_read: known_or_none(self.cache_read_sum, self.cache_read_known_count),
            cache_write: known_or_none(self.cache_write_sum, self.cache_write_known_count),
            total: known_or_none(self.total_sum, self.total_known_count),
            requests: self.requests,
            unknown_requests: self.unknown_requests,
            cache_hit_rate,
            cost: self.cost,
        }
    }
}

pub(crate) fn build_trend(
    bucket: &'static str,
    ranges: Vec<(i64, i64, String)>,
    accums: Vec<TrendBucketAccum>,
) -> Trend {
    let points = ranges
        .into_iter()
        .zip(accums)
        .map(|((start, end, label), acc)| acc.into_bucket(start, end, label))
        .collect();
    Trend { bucket, points }
}

#[cfg(test)]
pub fn trend(reqs: &[Req], start: i64, end: i64) -> Trend {
    let (bucket, ranges) = buckets(start, end);
    let mut accums = vec![TrendBucketAccum::default(); ranges.len()];
    for r in reqs {
        if let Some(i) = find_bucket_idx(&ranges, r.ts) {
            accums[i].add_req(r);
        }
    }
    build_trend(bucket, ranges, accums)
}
