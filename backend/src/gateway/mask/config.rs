//! 隐私脱敏配置、规则校验、分类定义与本机/局域网地址判定。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use regex::{Regex, RegexBuilder};

use crate::settings::{PrivacyCustomRule, Settings};

pub(crate) const MAX_CUSTOM_RULES: usize = 32;
pub(crate) const MAX_RULE_KIND_LEN: usize = 24;
pub(crate) const MIN_PREFIX_LEN: usize = 3;
pub(crate) const MAX_PREFIX_LEN: usize = 64;
pub(crate) const MAX_REGEX_LEN: usize = 300;
pub(crate) const MAX_ALLOW_ITEMS: usize = 200;
pub(crate) const MAX_ALLOW_LEN: usize = 256;
pub(crate) const MAX_WORDS: usize = 500;
pub(crate) const MIN_CUSTOM_MATCH_LEN: usize = 4;
const REGEX_SIZE_LIMIT: usize = 2 * 1024 * 1024;

/// 一类敏感值的处理方式（与 magpie `RedactActions` 一致）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    /// 换成占位符（默认）
    Mask,
    /// 原样发出，只留记录
    Warn,
    /// 整条请求不发，返回 400
    Block,
}

impl Action {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "" | "mask" => Some(Self::Mask),
            "warn" => Some(Self::Warn),
            "block" => Some(Self::Block),
            _ => None,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Mask => "mask",
            Self::Warn => "warn",
            Self::Block => "block",
        }
    }
}

/// 10 个可单独开关的个人数据子分类（需开启 `personal` 后生效）。
#[derive(Clone, Copy, Debug)]
pub(crate) struct PersonalCategory {
    pub id: &'static str,
    pub default_on: bool,
}

pub(crate) const PERSONAL_CATEGORIES: [PersonalCategory; 10] = [
    PersonalCategory { id: "ssn", default_on: true },
    PersonalCategory { id: "passport", default_on: true },
    PersonalCategory { id: "iban", default_on: true },
    PersonalCategory { id: "birthday", default_on: true },
    PersonalCategory { id: "mac", default_on: true },
    PersonalCategory { id: "serial", default_on: true },
    PersonalCategory { id: "home", default_on: false },
    PersonalCategory { id: "userhost", default_on: false },
    PersonalCategory { id: "ip", default_on: false },
    PersonalCategory { id: "bucket", default_on: false },
];

pub(crate) const BUILTIN_KINDS: [&str; 20] = [
    "API_KEY",
    "PRIVATE_KEY",
    "TOKEN",
    "PASSWORD",
    "SECRET",
    "EMAIL",
    "PHONE",
    "ID_CARD",
    "BANK_CARD",
    "SSN",
    "PASSPORT",
    "IBAN",
    "BIRTHDAY",
    "MAC",
    "SERIAL",
    "USERNAME",
    "HOSTNAME",
    "IP",
    "BUCKET",
    "TERM",
];

/// 旧版 Kind 名称平滑归一化为新版标准名。
pub(crate) fn normalize_kind(kind: &str) -> String {
    match kind.trim().to_ascii_uppercase().as_str() {
        "APIKEY" => "API_KEY".into(),
        "PRIVATEKEY" => "PRIVATE_KEY".into(),
        "CARD" => "BANK_CARD".into(),
        "IDCARD" => "ID_CARD".into(),
        other => other.into(),
    }
}

pub(crate) fn valid_kind_name(kind: &str) -> bool {
    if kind.is_empty() || kind.len() > MAX_RULE_KIND_LEN {
        return false;
    }
    let bytes = kind.as_bytes();
    bytes[0].is_ascii_uppercase()
        && bytes
            .iter()
            .all(|&b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

/// 将用户输入的自定义规则 Kind 规整为 `[A-Z][A-Z0-9_]*`（空值默认 `CUSTOM`）。
pub(crate) fn sanitize_rule_kind(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_under = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_uppercase());
            prev_under = false;
        } else if !out.is_empty() && !prev_under {
            out.push('_');
            prev_under = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() {
        return "CUSTOM".into();
    }
    if !out.as_bytes()[0].is_ascii_uppercase() {
        out = format!("CUSTOM_{out}");
    }
    if out.len() > MAX_RULE_KIND_LEN {
        out.truncate(MAX_RULE_KIND_LEN);
        while out.ends_with('_') {
            out.pop();
        }
    }
    if out.is_empty() { "CUSTOM".into() } else { out }
}

pub(crate) fn is_personal_kind(kind: &str) -> bool {
    matches!(
        kind,
        "EMAIL"
            | "PHONE"
            | "ID_CARD"
            | "BANK_CARD"
            | "SSN"
            | "PASSPORT"
            | "IBAN"
            | "BIRTHDAY"
            | "MAC"
            | "SERIAL"
            | "USERNAME"
            | "HOSTNAME"
            | "IP"
            | "BUCKET"
            | "PERSON"
            | "ADDRESS"
            | "ACCOUNT"
    )
}

pub(crate) fn kind_label(kind: &str) -> String {
    match normalize_kind(kind).as_str() {
        "API_KEY" => "API Key".into(),
        "PRIVATE_KEY" => "私钥".into(),
        "TOKEN" => "令牌".into(),
        "PASSWORD" => "密码".into(),
        "SECRET" => "凭证密钥".into(),
        "EMAIL" => "邮箱".into(),
        "PHONE" => "手机号".into(),
        "ID_CARD" => "身份证号".into(),
        "BANK_CARD" => "银行卡号".into(),
        "SSN" => "美国社安号".into(),
        "PASSPORT" => "护照号".into(),
        "IBAN" => "IBAN 账号".into(),
        "BIRTHDAY" => "生日".into(),
        "MAC" => "MAC 地址".into(),
        "SERIAL" => "序列号".into(),
        "USERNAME" => "用户名".into(),
        "HOSTNAME" => "主机名".into(),
        "IP" => "公网 IP".into(),
        "BUCKET" => "云存储桶".into(),
        "TERM" => "自定义脱敏词".into(),
        other => other.into(),
    }
}

#[derive(Clone, Debug)]
pub(crate) struct CompiledRule {
    pub kind: String,
    pub prefix: Option<String>,
    pub regex: Arc<Regex>,
    pub has_group1: bool,
}

/// 生效的脱敏配置（经校验与预编译，供并发请求只读共享）。
#[derive(Clone, Debug, Default)]
pub(crate) struct MaskConfig {
    pub secrets: bool,
    pub shape: bool,
    pub personal: bool,
    pub kinds: BTreeMap<String, bool>,
    pub words: Vec<String>,
    pub words_any_case: bool,
    pub words_whole: bool,
    pub rules: Vec<CompiledRule>,
    pub actions: HashMap<String, Action>,
    pub allow: HashSet<String>,
    pub(crate) explicit_gen: u64,
    pub(crate) compiled_words: Option<Arc<super::custom::CompiledWords>>,
}

/// 前端/命令提交的完整脱敏配置载荷。
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct PrivacyConfigInput {
    #[serde(default)]
    pub secrets: bool,
    #[serde(default)]
    pub shape: bool,
    #[serde(default)]
    pub personal: bool,
    #[serde(default)]
    pub kinds: BTreeMap<String, bool>,
    #[serde(default)]
    pub words: Vec<String>,
    #[serde(default)]
    pub words_any_case: bool,
    #[serde(default)]
    pub words_whole: bool,
    #[serde(default)]
    pub rules: Vec<PrivacyCustomRule>,
    #[serde(default)]
    pub actions: BTreeMap<String, String>,
    #[serde(default)]
    pub allow: Vec<String>,
}

impl MaskConfig {
    /// 任一维度打开即启用网关脱敏（与 magpie `masking.Wanted` 一致）。
    pub(crate) fn wanted(&self) -> bool {
        self.secrets || self.personal || !self.words.is_empty()
    }

    pub(crate) fn category_on(&self, id: &str) -> bool {
        if !self.personal {
            return false;
        }
        if let Some(&override_val) = self.kinds.get(id) {
            return override_val;
        }
        PERSONAL_CATEGORIES
            .iter()
            .find(|c| c.id == id)
            .is_some_and(|c| c.default_on)
    }

    /// 供 `known` 记忆层判断：某个历史脱敏种类在当前配置下是否仍处于启用状态。
    pub(crate) fn kind_enabled(&self, kind: &str) -> bool {
        match kind {
            "TERM" => !self.words.is_empty(),
            "EMAIL" | "PHONE" | "ID_CARD" | "BANK_CARD" | "PERSON" | "ADDRESS" | "ACCOUNT" => self.personal,
            "SSN" => self.category_on("ssn"),
            "PASSPORT" => self.category_on("passport"),
            "IBAN" => self.category_on("iban"),
            "BIRTHDAY" => self.category_on("birthday"),
            "MAC" => self.category_on("mac"),
            "SERIAL" => self.category_on("serial"),
            "USERNAME" => self.category_on("home") || self.category_on("userhost"),
            "HOSTNAME" => self.category_on("userhost"),
            "IP" => self.category_on("ip"),
            "BUCKET" => self.category_on("bucket"),
            _ => self.secrets,
        }
    }

    pub(crate) fn action(&self, kind: &str) -> Action {
        self.actions.get(kind).copied().unwrap_or(Action::Mask)
    }

    pub(crate) fn allows(&self, value: &str) -> bool {
        !self.allow.is_empty() && self.allow.contains(&value.trim().to_lowercase())
    }

    /// 结合全局版本号与各字段内容计算确定性配置代次，兼顾热重载变更与测试内联配置隔离。
    pub(crate) fn config_gen(&self) -> u64 {
        fn fnv_bytes(h: &mut u64, bytes: &[u8]) {
            for &b in bytes {
                *h ^= u64::from(b);
                *h = h.wrapping_mul(0x100000001b3);
            }
            *h ^= 0xff;
            *h = h.wrapping_mul(0x100000001b3);
        }
        fn fnv_item(parts: &[&[u8]]) -> u64 {
            let mut ih: u64 = 0xcbf29ce484222325;
            for p in parts {
                fnv_bytes(&mut ih, p);
            }
            ih
        }
        let mut h: u64 = 0xcbf29ce484222325;
        fnv_bytes(&mut h, &self.explicit_gen.to_le_bytes());
        fnv_bytes(
            &mut h,
            &[
                self.secrets as u8,
                self.shape as u8,
                self.personal as u8,
                self.words_any_case as u8,
                self.words_whole as u8,
            ],
        );
        for (k, v) in &self.kinds {
            fnv_bytes(&mut h, k.as_bytes());
            fnv_bytes(&mut h, &[*v as u8]);
        }
        fnv_bytes(&mut h, &(self.words.len() as u64).to_le_bytes());
        for w in &self.words {
            fnv_bytes(&mut h, w.as_bytes());
        }
        fnv_bytes(&mut h, &(self.rules.len() as u64).to_le_bytes());
        for r in &self.rules {
            fnv_bytes(&mut h, r.kind.as_bytes());
            fnv_bytes(&mut h, r.prefix.as_deref().unwrap_or("").as_bytes());
            fnv_bytes(&mut h, r.regex.as_str().as_bytes());
        }
        let (mut act_sum, mut act_xor) = (0u64, 0u64);
        for (k, a) in &self.actions {
            let ih = fnv_item(&[k.as_bytes(), a.as_str().as_bytes()]);
            act_sum = act_sum.wrapping_add(ih);
            act_xor ^= ih.rotate_left(13);
        }
        fnv_bytes(&mut h, &(self.actions.len() as u64).to_le_bytes());
        fnv_bytes(&mut h, &(act_sum ^ act_xor).to_le_bytes());
        let (mut allow_sum, mut allow_xor) = (0u64, 0u64);
        for item in &self.allow {
            let ih = fnv_item(&[item.as_bytes()]);
            allow_sum = allow_sum.wrapping_add(ih);
            allow_xor ^= ih.rotate_left(17);
        }
        fnv_bytes(&mut h, &(self.allow.len() as u64).to_le_bytes());
        fnv_bytes(&mut h, &(allow_sum ^ allow_xor).to_le_bytes());
        h
    }

    pub(crate) fn recompile_words(&mut self) {
        self.compiled_words = if self.words.is_empty() {
            None
        } else {
            Some(Arc::new(super::custom::compile_words(&self.words, self.words_any_case)))
        };
    }

    #[cfg(test)]
    pub(crate) fn compile_words_for_test(&mut self) {
        self.recompile_words();
    }

    /// 供旧单测使用：把现有 `Policy` 叠进配置。
    #[cfg(test)]
    pub(crate) fn with_policy(&self, policy: &Policy) -> Self {
        let mut next = self.clone();
        next.actions = policy.actions.clone();
        next.allow = policy.allow.clone();
        next
    }

    /// 供 `sent_known` 做 Prompt Cache 维度签名。
    pub(crate) fn cache_signature(&self) -> String {
        let mut sig = format!("s={},p={}", self.secrets as u8, self.personal as u8);
        if self.personal {
            for cat in PERSONAL_CATEGORIES {
                sig.push(',');
                sig.push_str(cat.id);
                sig.push('=');
                sig.push(if self.category_on(cat.id) { '1' } else { '0' });
            }
        }
        sig
    }

    pub(crate) fn from_input(input: &PrivacyConfigInput) -> Result<(Self, PrivacyConfigInput), String> {
        let mut clean_kinds = BTreeMap::new();
        for (k, &v) in &input.kinds {
            let id = k.trim().to_ascii_lowercase();
            let Some(cat) = PERSONAL_CATEGORIES.iter().find(|c| c.id == id) else {
                return Err(format!("未知的个人数据子项「{k}」"));
            };
            if v != cat.default_on {
                clean_kinds.insert(id, v);
            }
        }

        let mut seen_words = HashSet::new();
        let mut clean_words = Vec::new();
        for raw in &input.words {
            let trimmed = raw.trim();
            if trimmed.chars().count() < 2 {
                continue;
            }
            if trimmed.len() > MAX_ALLOW_LEN {
                return Err(format!("脱敏词不能超过 {MAX_ALLOW_LEN} 字节"));
            }
            let dedup_key = if input.words_any_case {
                trimmed.to_lowercase()
            } else {
                trimmed.to_string()
            };
            if seen_words.insert(dedup_key) {
                clean_words.push(trimmed.to_string());
                if clean_words.len() >= MAX_WORDS {
                    break;
                }
            }
        }

        let (compiled_rules, clean_rules) = validate_and_compile_rules(&input.rules)?;

        let mut actions_map = HashMap::new();
        let mut clean_actions = BTreeMap::new();
        for (raw_kind, raw_action) in &input.actions {
            let kind = normalize_kind(raw_kind);
            if !valid_kind_name(&kind) {
                return Err(format!("无效的脱敏种类「{raw_kind}」"));
            }
            let Some(action) = Action::parse(raw_action) else {
                return Err(format!("未知的处理方式「{raw_action}」，只能是 mask / warn / block"));
            };
            if action != Action::Mask {
                actions_map.insert(kind.clone(), action);
                clean_actions.insert(kind, action.as_str().to_string());
            }
        }

        let mut seen_allow = HashSet::new();
        let mut clean_allow = Vec::new();
        let mut allow_set = HashSet::new();
        for raw in &input.allow {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            if trimmed.len() > MAX_ALLOW_LEN {
                return Err(format!("从不脱敏条目不能超过 {MAX_ALLOW_LEN} 字节"));
            }
            let lower = trimmed.to_lowercase();
            if seen_allow.insert(lower.clone()) {
                if clean_allow.len() >= MAX_ALLOW_ITEMS {
                    return Err(format!("从不脱敏清单最多保存 {MAX_ALLOW_ITEMS} 条"));
                }
                clean_allow.push(trimmed.to_string());
                allow_set.insert(lower);
            }
        }

        let mut cfg = MaskConfig {
            secrets: input.secrets,
            shape: input.shape && input.secrets,
            personal: input.personal,
            kinds: clean_kinds.clone(),
            words: clean_words.clone(),
            words_any_case: input.words_any_case,
            words_whole: input.words_whole,
            rules: compiled_rules,
            actions: actions_map,
            allow: allow_set,
            explicit_gen: 0,
            compiled_words: None,
        };
        cfg.recompile_words();
        let normalized = PrivacyConfigInput {
            secrets: cfg.secrets,
            shape: cfg.shape,
            personal: cfg.personal,
            kinds: clean_kinds,
            words: clean_words,
            words_any_case: cfg.words_any_case,
            words_whole: cfg.words_whole,
            rules: clean_rules,
            actions: clean_actions,
            allow: clean_allow,
        };
        Ok((cfg, normalized))
    }

    /// 从持久化 `Settings` 构建生效配置：兼容旧版只保存了 `privacy_masking: true` 的配置。
    pub(crate) fn from_settings(s: &Settings) -> Self {
        let legacy_on = s.privacy_masking
            && !s.privacy_secrets
            && !s.privacy_personal
            && s.privacy_words.is_empty();
        let input = PrivacyConfigInput {
            secrets: s.privacy_secrets || legacy_on,
            shape: s.privacy_shape,
            personal: s.privacy_personal || legacy_on,
            kinds: s.privacy_kinds.clone(),
            words: s.privacy_words.clone(),
            words_any_case: s.privacy_words_any_case,
            words_whole: s.privacy_words_whole,
            rules: s.privacy_rules.clone(),
            actions: s.privacy_actions.clone(),
            allow: s.privacy_allow.clone(),
        };
        match Self::from_input(&input) {
            Ok((cfg, _)) => cfg,
            Err(reason) => {
                eprintln!("[隐私脱敏] 已保存配置含无效条目，退回基础脱敏：{reason}");
                Self {
                    secrets: input.secrets,
                    shape: input.shape && input.secrets,
                    personal: input.personal,
                    ..Self::default()
                }
            }
        }
    }
}

pub(crate) fn validate_and_compile_rules(
    rules: &[PrivacyCustomRule],
) -> Result<(Vec<CompiledRule>, Vec<PrivacyCustomRule>), String> {
    if rules.len() > MAX_CUSTOM_RULES {
        return Err(format!("自定义脱敏规则最多 {MAX_CUSTOM_RULES} 条"));
    }
    let mut compiled = Vec::with_capacity(rules.len());
    let mut cleaned = Vec::with_capacity(rules.len());
    for (idx, rule) in rules.iter().enumerate() {
        let kind = sanitize_rule_kind(&rule.kind);
        let prefix = rule.prefix.trim();
        let regex_str = rule.regex.trim();
        if !prefix.is_empty() && !regex_str.is_empty() {
            return Err(format!("第 {} 条自定义规则不能同时填写前缀与正则", idx + 1));
        }
        if prefix.is_empty() && regex_str.is_empty() {
            return Err(format!("第 {} 条自定义规则请填写前缀或正则表达式", idx + 1));
        }
        if !prefix.is_empty() {
            let len = prefix.chars().count();
            if !(MIN_PREFIX_LEN..=MAX_PREFIX_LEN).contains(&len) {
                return Err(format!(
                    "第 {} 条规则的前缀长度须在 {MIN_PREFIX_LEN}–{MAX_PREFIX_LEN} 个字符之间",
                    idx + 1
                ));
            }
            let pattern = format!("{}{}", regex::escape(prefix), r"[A-Za-z0-9_\-]{8,}");
            let re = RegexBuilder::new(&pattern)
                .size_limit(REGEX_SIZE_LIMIT)
                .build()
                .map_err(|e| format!("第 {} 条规则编译失败：{e}", idx + 1))?;
            compiled.push(CompiledRule {
                kind: kind.clone(),
                prefix: Some(prefix.to_string()),
                regex: Arc::new(re),
                has_group1: false,
            });
            cleaned.push(PrivacyCustomRule {
                kind,
                prefix: prefix.to_string(),
                regex: String::new(),
            });
        } else {
            if regex_str.len() > MAX_REGEX_LEN {
                return Err(format!("第 {} 条规则的正则表达式不能超过 {MAX_REGEX_LEN} 字符", idx + 1));
            }
            let re = RegexBuilder::new(regex_str)
                .size_limit(REGEX_SIZE_LIMIT)
                .build()
                .map_err(|e| format!("第 {} 条规则正则无效：{e}", idx + 1))?;
            if re.is_match("") {
                return Err(format!("第 {} 条规则的正则表达式不能匹配空字符串", idx + 1));
            }
            let has_group1 = re.captures_len() > 1;
            compiled.push(CompiledRule {
                kind: kind.clone(),
                prefix: None,
                regex: Arc::new(re),
                has_group1,
            });
            cleaned.push(PrivacyCustomRule {
                kind,
                prefix: String::new(),
                regex: regex_str.to_string(),
            });
        }
    }
    Ok((compiled, cleaned))
}

/// 兼容旧接口的策略结构（`privacy_policy_set` 与测试沿用）。
#[derive(Clone, Debug, Default)]
pub(crate) struct Policy {
    pub(crate) actions: HashMap<String, Action>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) allow: HashSet<String>,
}

impl Policy {
    pub(crate) fn new(actions: &BTreeMap<String, String>, allow: &[String]) -> Result<Self, String> {
        let mut map = HashMap::new();
        for (raw_kind, raw_action) in actions {
            let kind = normalize_kind(raw_kind);
            if !BUILTIN_KINDS.contains(&kind.as_str()) && !valid_kind_name(&kind) {
                return Err(format!("未知的脱敏种类「{raw_kind}」"));
            }
            // 旧单测期望未登记的内置名（如 "NAME"）报错
            if !BUILTIN_KINDS.contains(&kind.as_str()) {
                return Err(format!("未知的脱敏种类「{raw_kind}」"));
            }
            let action = Action::parse(raw_action)
                .ok_or_else(|| format!("未知的处理方式「{raw_action}」，只能是 mask / warn / block"))?;
            if action != Action::Mask {
                map.insert(kind, action);
            }
        }
        let allow = allow
            .iter()
            .map(|v| v.trim().to_lowercase())
            .filter(|v| !v.is_empty())
            .collect();
        Ok(Self { actions: map, allow })
    }
}

/// 判断地址是否指向本机或局域网（复用基础层实现，打破 `auth ↔ gateway` 依赖）。
pub(crate) use crate::infra::redact::is_local_or_lan_url;
