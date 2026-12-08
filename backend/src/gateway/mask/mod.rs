//! 网关隐私脱敏（P0 + P1，对齐 magpie 规则引擎、协议保护、保形假密钥与全链路回填）。
//!
//! 分层模块：
//! - `config`：双主开关、10 项个人数据细分、自定义规则校验与本地/局域网地址判定；
//! - `store`：HMAC-SHA256 持久化密钥（`redact.key`）、20 万上限内存表与 Prompt Cache 冻结表；
//! - `shape`：保形假密钥（保留前缀/分隔符/长度/字符类）；
//! - `custom`：自定义脱敏词（含大小写不敏感、CJK 整词、日期自动变体）与自定义前缀/正则规则；
//! - `rules` & `personal`：密钥与个人信息内置检测与防误报过滤器；
//! - `json`：协议字段/ID/签名思考块两阶段保护与嵌套 JSON 参数转义感知；
//! - `restore`：JSON 语义双层转义还原、模型改写容错与 SSE 帧级流式回填（含 `: keepalive` 透传）；
//! - `records` & `response`：零明文内存记录、试跑预览与网关接入。

use std::sync::{LazyLock, RwLock};

use crate::infra::redact::set_allow_list;
use crate::settings::Settings;

pub(crate) mod config;
pub(crate) mod custom;
pub(crate) mod json;
pub(crate) mod known;
pub(crate) mod personal;
pub(crate) mod records;
pub(crate) mod response;
pub(crate) mod restore;
pub(crate) mod rules;
pub(crate) mod shape;
pub(crate) mod store;

#[cfg(test)]
mod tests;

pub use config::PrivacyConfigInput;
pub use records::{Hit, MaskRecord, PreviewHit, PreviewResult};

pub(crate) use config::{is_local_or_lan_url, normalize_kind, MaskConfig, Policy};
pub(crate) use records::{clear_records, on_first_mask, records, remember, settle_route, Report};
pub(crate) use response::{
    mask_search_query, needs_response_restore, prepare_outcome, prepare_outcome_parsed,
    restore_middleware, restore_response_with_record, restore_search_text,
};
#[cfg(test)]
pub(crate) use restore::SseRestorer;
pub(crate) use store::init_key;

/// 预览接口最大输入字节数（64 KiB，对齐 magpie `previewMax`）。
pub(crate) const PREVIEW_MAX_BYTES: usize = 64 * 1024;

pub(crate) static CONFIG: LazyLock<RwLock<MaskConfig>> =
    LazyLock::new(|| RwLock::new(MaskConfig::default()));
pub(crate) static MASKER: LazyLock<Masker> = LazyLock::new(Masker::new);
static CONFIG_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_config_gen() -> u64 {
    CONFIG_GEN.fetch_add(1, std::sync::atomic::Ordering::AcqRel) + 1
}

/// 应用完整脱敏配置（启动、设置保存与外部文件热重载时调用）。
pub(crate) fn set_config(mut cfg: MaskConfig) {
    set_allow_list(cfg.allow.clone());
    cfg.explicit_gen = next_config_gen();
    cfg.recompile_words();
    if let Ok(mut guard) = CONFIG.write() {
        *guard = cfg;
    }
}

pub(crate) fn apply_settings(settings: &Settings) {
    set_config(MaskConfig::from_settings(settings));
}

pub(crate) fn config() -> MaskConfig {
    CONFIG.read().map(|c| c.clone()).unwrap_or_default()
}

pub(crate) fn is_active() -> bool {
    CONFIG.read().is_ok_and(|c| c.wanted())
}

/// 兼容旧开关：开启时至少打开 secrets + personal，关闭时关闭 secrets + personal。
#[cfg(test)]
pub(crate) fn set_enabled(on: bool) {
    if let Ok(mut guard) = CONFIG.write() {
        guard.secrets = on;
        guard.personal = on;
        if !on {
            guard.words.clear();
        }
        guard.explicit_gen = next_config_gen();
        guard.recompile_words();
    }
}

/// 兼容旧接口：仅更新动作表与豁免清单。
#[cfg(test)]
pub(crate) fn set_policy(policy: Policy) {
    set_allow_list(policy.allow.clone());
    if let Ok(mut guard) = CONFIG.write() {
        guard.actions = policy.actions;
        guard.allow = policy.allow;
        guard.explicit_gen = next_config_gen();
    }
}

/// 脱敏处于激活态时返回引擎，否则返回 None。
pub(crate) fn request_masker() -> Option<&'static Masker> {
    if is_active() { Some(&MASKER) } else { None }
}

/// 交接摘要与接线预览等非网关模块复用：返回属于 `kinds` 的字节区间并遵守同一份豁免清单。
pub(crate) fn sensitive_spans(text: &str, kinds: &[&str]) -> Vec<(usize, usize)> {
    let cfg = config();
    let wanted: Vec<String> = kinds.iter().map(|k| normalize_kind(k)).collect();
    let scan_cfg = MaskConfig { secrets: true, personal: true, ..cfg.clone() };
    let mut spans = Vec::new();
    rules::collect_secret_spans(text, &scan_cfg, &mut spans);
    personal::collect_personal_spans(text, &scan_cfg, &mut spans);
    let spans = rules::apply_false_positive_filters(text, spans);

    let mut filtered: Vec<(usize, usize)> = spans
        .into_iter()
        .filter(|s| {
            wanted.iter().any(|w| {
                w == &s.kind
                    || (w == "TOKEN" && matches!(s.kind.as_str(), "SECRET" | "PASSWORD"))
            })
        })
        .filter_map(|s| {
            let start = rules::floor_boundary(text, s.start.min(text.len()));
            let end = rules::floor_boundary(text, s.end.min(text.len()));
            (end > start && !cfg.allows(&text[start..end])).then_some((start, end))
        })
        .collect();
    filtered.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    let mut kept = Vec::with_capacity(filtered.len());
    let mut cursor = 0usize;
    for (s, e) in filtered {
        if s < cursor {
            continue;
        }
        cursor = e;
        kept.push((s, e));
    }
    kept
}

/// 试跑预览（Try it）：无副作用（不写入内存表、不进 known、不留记录）。
/// 所有开关均关闭时自动以 `secrets=true, personal=true` 演示并返回 `demo_mode=true`。
pub(crate) fn preview_text(
    text: &str,
    draft: Option<&PrivacyConfigInput>,
) -> Result<PreviewResult, String> {
    if text.len() > PREVIEW_MAX_BYTES {
        return Err(format!("试跑文本不能超过 {} KB", PREVIEW_MAX_BYTES / 1024));
    }
    let mut cfg = match draft {
        Some(input) => MaskConfig::from_input(input)?.0,
        None => config(),
    };
    let demo_mode = !cfg.wanted();
    if demo_mode {
        cfg.secrets = true;
        cfg.personal = true;
    }
    let mut report = Report::default();
    let masked = json::mask_text_internal(&MASKER.store, text, &cfg, &mut report, false, true, None)
        .map_err(|_| "脱敏预览失败".to_string())?
        .unwrap_or_else(|| text.to_string());
    let hits = report
        .hits
        .into_iter()
        .map(|h| PreviewHit {
            kind: h.kind,
            by: h.by,
            action: h.action,
            length: h.length,
            preview: h.preview,
            placeholder: h.placeholder,
        })
        .collect();
    Ok(PreviewResult {
        masked_text: masked,
        hits,
        masked: report.masked,
        warned: report.warned,
        blocked: report.blocked,
        demo_mode,
    })
}

/* ───────────────────────────── Masker 门面 ───────────────────────────── */

pub(crate) struct Masker {
    pub(crate) store: store::MaskStore,
}

impl Masker {
    pub(crate) fn new() -> Self {
        Self { store: store::MaskStore::new() }
    }

    #[cfg(test)]
    pub(crate) fn with_key(key: [u8; 32]) -> Self {
        Self { store: store::MaskStore::with_key(key) }
    }

    pub(crate) fn hit_count(&self) -> usize {
        self.store.hit_count()
    }

    pub(crate) fn available(&self) -> bool {
        self.store.available()
    }

    #[cfg(test)]
    pub(crate) fn mask_body(&self, body: &[u8]) -> Result<Option<(axum::body::Bytes, usize)>, ()> {
        let cfg = MaskConfig { secrets: true, personal: true, ..MaskConfig::default() };
        let (masked, report) = self.mask_body_with_config(body, &cfg)?;
        Ok(masked.map(|bytes| (bytes, report.masked)))
    }

    #[cfg(test)]
    pub(crate) fn mask_body_with(
        &self,
        body: &[u8],
        policy: &Policy,
    ) -> Result<(Option<axum::body::Bytes>, Report), ()> {
        let cfg = MaskConfig { secrets: true, personal: true, ..MaskConfig::default() }
            .with_policy(policy);
        self.mask_body_with_config(body, &cfg)
    }

    /// 语义 JSON 脱敏：非 JSON 不强脱放行原文；表锁不可写返回 `Err(())` 触发 503 拒发。
    #[cfg(test)]
    pub(crate) fn mask_body_with_config(
        &self,
        body: &[u8],
        cfg: &MaskConfig,
    ) -> Result<(Option<axum::body::Bytes>, Report), ()> {
        let mut report = Report::default();
        let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(body) else {
            return Ok((None, report));
        };
        json::mask_json_value(&self.store, &mut value, cfg, &mut report, false)?;
        let masked = (report.masked > 0).then(|| axum::body::Bytes::from(value.to_string()));
        Ok((masked, report))
    }

    /// 就地脱敏共享的 `serde_json::Value`，避免重复 JSON 反序列化。
    pub(crate) fn mask_value_with_config(
        &self,
        value: &mut serde_json::Value,
        cfg: &MaskConfig,
    ) -> Result<(bool, Report), ()> {
        let mut report = Report::default();
        json::mask_json_value(&self.store, value, cfg, &mut report, false)?;
        Ok((report.masked > 0, report))
    }

    #[cfg(test)]
    pub(crate) fn unmark_text(&self, text: &str) -> String {
        restore::restore_text_with_count(&self.store, text, false).0
    }
}

/// 兼容旧流式回填接口（测试与调用方共用 `SseRestorer`）。
#[cfg(test)]
pub(crate) struct StreamUnmarker<'a> {
    inner: SseRestorer<'a>,
}

#[cfg(test)]
impl<'a> StreamUnmarker<'a> {
    pub(crate) fn new(masker: &'a Masker) -> Self {
        Self { inner: SseRestorer::new(&masker.store) }
    }

    pub(crate) fn feed(&mut self, chunk: &[u8]) -> Vec<u8> {
        self.inner.feed(chunk)
    }

    pub(crate) fn finish(&mut self) -> Vec<u8> {
        self.inner.finish()
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use std::sync::{LazyLock, Mutex};

    /// 测试串行化进程级配置（CONFIG 是全局状态，改动的测试必须互斥）
    pub(crate) static GATE: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));
}
