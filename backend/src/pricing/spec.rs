//! 同一组合键可复用的计费与定价规格预解析（供 `usage_utc_hourly_rollup` 与 `calls()` 复用）。

use super::{
    compute_tariff_cost, output_excludes_reasoning, AppliedPrice, BillingMode, ModelCostTier,
    PriceResolver, ResolvedTariff, GEMINI_LONG_PROMPT_TOKENS,
};

pub(super) fn free_applied_price(primary: Option<&str>, billing_mode: BillingMode) -> AppliedPrice {
    AppliedPrice {
        input: 0.0,
        cached_input: 0.0,
        output: 0.0,
        cache_write: Some(0.0),
        cache_write_1h: Some(0.0),
        source: "连接设为免费 / 计 $0".into(),
        source_kind: "connection_free".into(),
        pricing_model: primary.unwrap_or("free").to_string(),
        alias_from: None,
        multiplier: 0.0,
        billing_mode: billing_mode.as_str().into(),
        long_context: false,
        off_peak: false,
        reasoning_billed: false,
        tool_billed: false,
    }
}

fn tier_index(tiers: &[ModelCostTier], prompt_tokens: i64) -> Option<usize> {
    let mut matched = None;
    for (idx, tier) in tiers.iter().enumerate() {
        if prompt_tokens > tier.above {
            matched = Some(idx);
        }
    }
    matched
}

/// 同一 `(连接, 平台, 请求模型, 上游模型, 实际模型)` 组合可复用的预解析定价规则，
/// 供 `usage_utc_hourly_rollup` 聚合计算和 `calls()` SQL 下推判定复用，避免万行重复查价表。
#[derive(Debug, Clone)]
pub struct ResolvedSpec {
    pub billing_mode: BillingMode,
    pub price_multiplier: f64,
    pub primary_model: Option<String>,
    tariff: Option<ResolvedTariff>,
    /// 该平台记录的 output 不含思考，聚合的 reasoning 需另行叠加（与逐行计价同一口径）
    reasoning_separate: bool,
}

impl ResolvedSpec {
    pub fn is_priced_when_io_known(&self) -> bool {
        self.billing_mode == BillingMode::Free
            || (self.primary_model.is_some() && self.tariff.is_some())
    }

    pub fn unpriced_reason_when_io_known(&self) -> Option<&'static str> {
        if self.billing_mode == BillingMode::Free {
            return None;
        }
        if self.primary_model.is_none() {
            return Some("no_model");
        }
        if self.tariff.is_none() {
            return Some("no_price");
        }
        None
    }

    pub fn is_uniform_for_prompts(&self, min_prompt: i64, max_prompt: i64) -> bool {
        if self.billing_mode == BillingMode::Free {
            return true;
        }
        let Some(t) = &self.tariff else {
            return true;
        };
        if t.gemini_long_model.is_some() {
            min_prompt >= 0
                && (max_prompt <= GEMINI_LONG_PROMPT_TOKENS
                    || min_prompt > GEMINI_LONG_PROMPT_TOKENS)
        } else if let Some(lc) = t.long_context {
            min_prompt >= 0 && (max_prompt <= lc.threshold || min_prompt > lc.threshold)
        } else if !t.tiers.is_empty() {
            min_prompt >= 0 && tier_index(&t.tiers, min_prompt) == tier_index(&t.tiers, max_prompt)
        } else {
            true
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn rollup_cost(
        &self,
        at: chrono::DateTime<chrono::Utc>,
        min_prompt: i64,
        fresh_input: i64,
        output: i64,
        cache_read: i64,
        cache_write_5m: i64,
        cache_write_1h: i64,
        reasoning: i64,
        tool: i64,
    ) -> Option<(f64, AppliedPrice)> {
        if self.billing_mode == BillingMode::Free {
            return Some((
                0.0,
                free_applied_price(self.primary_model.as_deref(), self.billing_mode),
            ));
        }
        let tariff = self.tariff.as_ref()?;
        let applied_mult = if tariff.scale_by_multiplier {
            self.price_multiplier
        } else {
            1.0
        };
        Some(compute_tariff_cost(
            tariff,
            fresh_input,
            output,
            cache_read,
            cache_write_5m,
            cache_write_1h,
            self.reasoning_separate.then_some(reasoning),
            tool,
            min_prompt.max(0),
            false,
            at,
            applied_mult,
            self.billing_mode,
        ))
    }
}

impl PriceResolver {
    pub fn resolve_spec(
        &mut self,
        connection_id: Option<&str>,
        platform: &str,
        model: Option<&str>,
        upstream_model: Option<&str>,
        served_model: Option<&str>,
    ) -> ResolvedSpec {
        let (billing_mode, price_multiplier) = self.billing_for(connection_id);
        let (primary, fallback) = self.select_models(model, upstream_model, served_model);
        let tariff = if billing_mode == BillingMode::Free {
            None
        } else if let Some(primary_model) = primary {
            self.resolve_tariff_cached(connection_id, platform, primary_model)
                .or_else(|| {
                    fallback.and_then(|fb| self.resolve_tariff_cached(connection_id, platform, fb))
                })
        } else {
            None
        };
        ResolvedSpec {
            billing_mode,
            price_multiplier,
            primary_model: primary.map(str::to_string),
            tariff,
            reasoning_separate: output_excludes_reasoning(platform),
        }
    }
}
