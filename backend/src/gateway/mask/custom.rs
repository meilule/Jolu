//! 用户自定义脱敏词（含大小写不敏感、CJK 感知整词匹配与日期多格式扩展）及自定义规则。

use std::collections::VecDeque;
use std::sync::{Arc, LazyLock, Mutex};

use regex::{Regex, RegexBuilder, RegexSet, RegexSetBuilder};

use super::config::{MaskConfig, MIN_CUSTOM_MATCH_LEN};

pub(crate) const BY_WORD: &str = "word";
pub(crate) const BY_YOURS: &str = "yours";
pub(crate) const BY_RULE: &str = "rule";
pub(crate) const BY_KNOWN: &str = "known";

#[derive(Clone, Debug)]
pub(crate) struct Span {
    pub start: usize,
    pub end: usize,
    pub kind: String,
    pub by: &'static str,
}

/// 非中日韩字母/数字/下划线算词字符：拉丁词紧挨汉字（如「用Nightjar做」）仍视作整词。
fn is_latin_word_char(ch: char) -> bool {
    if ch == '_' || ch.is_ascii_alphanumeric() {
        return true;
    }
    if ch.is_alphabetic() || ch.is_numeric() {
        return !is_cjk_char(ch);
    }
    false
}

fn is_cjk_char(ch: char) -> bool {
    let cp = ch as u32;
    (0x4E00..=0x9FFF).contains(&cp)
        || (0x3400..=0x4DBF).contains(&cp)
        || (0x3040..=0x30FF).contains(&cp)
        || (0xAC00..=0xD7AF).contains(&cp)
}

fn whole_word_ok(text: &str, start: usize, end: usize) -> bool {
    let slice = &text[start..end];
    let first = slice.chars().next();
    let last = slice.chars().next_back();
    let prev = text[..start].chars().next_back();
    let next = text[end..].chars().next();

    if first.is_some_and(is_latin_word_char) && prev.is_some_and(is_latin_word_char) {
        return false;
    }
    if last.is_some_and(is_latin_word_char) && next.is_some_and(is_latin_word_char) {
        return false;
    }
    // 纯数字词不匹配小数一部分（如 `123456` 不匹配 `0.123456` 或 `123456.78`）
    if slice.chars().all(|c| c.is_ascii_digit()) {
        if prev == Some('.') || next == Some('.') {
            return false;
        }
    }
    true
}

#[derive(Debug)]
enum WordMatcherKind {
    Date { regex: Regex },
    AnyCase { regex: Regex },
    Literal { word: String },
}

#[derive(Debug)]
pub(crate) struct CompiledWords {
    set: Option<RegexSet>,
    entries: Vec<WordMatcherKind>,
}

const COMPILED_WORDS_CACHE_CAP: usize = 32;
static COMPILED_WORDS_CACHE: LazyLock<Mutex<VecDeque<(u64, Arc<CompiledWords>)>>> =
    LazyLock::new(Default::default);

fn hash_words_key(words: &[String], words_any_case: bool) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    let mix = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x100000001b3);
        }
        *h ^= 0xff;
        *h = h.wrapping_mul(0x100000001b3);
    };
    mix(&mut h, &[words_any_case as u8]);
    for w in words {
        mix(&mut h, w.as_bytes());
    }
    h
}

pub(crate) fn compile_words(words: &[String], words_any_case: bool) -> CompiledWords {
    let mut entries = Vec::new();
    let mut set_patterns = Vec::new();
    for raw in words {
        let word = raw.trim();
        if word.chars().count() < 2 {
            continue;
        }
        if let Some((y, m, d)) = parse_unambiguous_date(word) {
            if let Some((pattern, regex)) = build_date_matcher(y, m, d) {
                set_patterns.push(pattern);
                entries.push(WordMatcherKind::Date { regex });
                continue;
            }
        }
        if words_any_case {
            let pattern = format!("(?i){}", regex::escape(word));
            if let Ok(regex) = RegexBuilder::new(&pattern).size_limit(256 * 1024).build() {
                set_patterns.push(pattern);
                entries.push(WordMatcherKind::AnyCase { regex });
            }
        } else {
            set_patterns.push(regex::escape(word));
            entries.push(WordMatcherKind::Literal { word: word.to_string() });
        }
    }
    let set = if set_patterns.is_empty() {
        None
    } else {
        RegexSetBuilder::new(&set_patterns)
            .size_limit(2 * 1024 * 1024)
            .build()
            .ok()
    };
    CompiledWords { set, entries }
}

fn compiled_words_for(cfg: &MaskConfig) -> Arc<CompiledWords> {
    if let Some(cw) = cfg.compiled_words.as_ref() {
        return Arc::clone(cw);
    }
    let sig = hash_words_key(&cfg.words, cfg.words_any_case);
    if let Ok(guard) = COMPILED_WORDS_CACHE.lock() {
        if let Some((_, cached)) = guard.iter().find(|(k, _)| *k == sig) {
            return Arc::clone(cached);
        }
    }
    let built = Arc::new(compile_words(&cfg.words, cfg.words_any_case));
    if let Ok(mut guard) = COMPILED_WORDS_CACHE.lock() {
        if guard.iter().all(|(k, _)| *k != sig) {
            if guard.len() >= COMPILED_WORDS_CACHE_CAP {
                guard.pop_front();
            }
            guard.push_back((sig, Arc::clone(&built)));
        }
    }
    built
}

fn match_word_entry(text: &str, entry: &WordMatcherKind, words_whole: bool, out: &mut Vec<Span>) {
    match entry {
        WordMatcherKind::Date { regex } => {
            for mat in regex.find_iter(text) {
                if date_boundary_ok(text, mat.start(), mat.end()) {
                    out.push(Span {
                        start: mat.start(),
                        end: mat.end(),
                        kind: "TERM".into(),
                        by: BY_WORD,
                    });
                }
            }
        }
        WordMatcherKind::AnyCase { regex } => {
            let mut offset = 0usize;
            while offset < text.len() {
                let Some(mat) = regex.find(&text[offset..]) else { break };
                let s = offset + mat.start();
                let e = offset + mat.end();
                if !words_whole || whole_word_ok(text, s, e) {
                    out.push(Span { start: s, end: e, kind: "TERM".into(), by: BY_WORD });
                    offset = e.max(next_char_boundary(text, s));
                } else {
                    offset = next_char_boundary(text, s);
                }
            }
        }
        WordMatcherKind::Literal { word } => {
            let mut offset = 0usize;
            while offset < text.len() {
                let Some(rel) = text[offset..].find(word.as_str()) else { break };
                let s = offset + rel;
                let e = s + word.len();
                if !words_whole || whole_word_ok(text, s, e) {
                    out.push(Span { start: s, end: e, kind: "TERM".into(), by: BY_WORD });
                    offset = e;
                } else {
                    offset = next_char_boundary(text, s);
                }
            }
        }
    }
}

/// 收集自定义脱敏词命中（`TERM`）：经预编译 `RegexSet` 单次筛查后再抽取位置，支持日期多格式、大小写无关与整词边界。
pub(crate) fn collect_word_spans(text: &str, cfg: &MaskConfig, out: &mut Vec<Span>) {
    if cfg.words.is_empty() {
        return;
    }
    let compiled = compiled_words_for(cfg);
    if compiled.entries.is_empty() {
        return;
    }
    if let Some(set) = compiled.set.as_ref() {
        let hits = set.matches(text);
        if !hits.matched_any() {
            return;
        }
        for idx in hits.iter() {
            if let Some(entry) = compiled.entries.get(idx) {
                match_word_entry(text, entry, cfg.words_whole, out);
            }
        }
    } else {
        for entry in &compiled.entries {
            match_word_entry(text, entry, cfg.words_whole, out);
        }
    }
}

/// 收集自定义规则命中（仅 `cfg.secrets == true` 时运行，优先于内置规则）。
pub(crate) fn collect_custom_rule_spans(text: &str, cfg: &MaskConfig, out: &mut Vec<Span>) {
    if !cfg.secrets || cfg.rules.is_empty() {
        return;
    }
    for rule in &cfg.rules {
        if let Some(prefix) = rule.prefix.as_deref() {
            if !text.contains(prefix) {
                continue;
            }
        }
        if rule.has_group1 {
            for caps in rule.regex.captures_iter(text) {
                let Some(mat) = caps.get(1) else { continue };
                if mat.as_str().len() >= MIN_CUSTOM_MATCH_LEN {
                    out.push(Span {
                        start: mat.start(),
                        end: mat.end(),
                        kind: rule.kind.clone(),
                        by: BY_YOURS,
                    });
                }
            }
        } else {
            for mat in rule.regex.find_iter(text) {
                if mat.as_str().len() >= MIN_CUSTOM_MATCH_LEN {
                    out.push(Span {
                        start: mat.start(),
                        end: mat.end(),
                        kind: rule.kind.clone(),
                        by: BY_YOURS,
                    });
                }
            }
        }
    }
}

fn next_char_boundary(text: &str, idx: usize) -> usize {
    let mut i = idx + 1;
    while i < text.len() && !text.is_char_boundary(i) {
        i += 1;
    }
    i
}

/* ───────────────────── 日期词自动变体（与 magpie dateword.go 一致） ───────────────────── */

const MONTH_FULL: [&str; 12] = [
    "January", "February", "March", "April", "May", "June",
    "July", "August", "September", "October", "November", "December",
];
const MONTH_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun",
    "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            let leap = (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0);
            if leap { 29 } else { 28 }
        }
        _ => 0,
    }
}

fn valid_ymd(y: u32, m: u32, d: u32) -> Option<(u32, u32, u32)> {
    if !(1900..=2099).contains(&y) || !(1..=12).contains(&m) {
        return None;
    }
    if d >= 1 && d <= days_in_month(y, m) {
        Some((y, m, d))
    } else {
        None
    }
}

/// 解析无歧义日历日期词：支持 `YYYY-MM-DD`、`YYYY/M/D`、`YYYY.M.D`、`YYYY年M月D日`、`Month D, YYYY`、`D Month YYYY`；
/// 故意排除 8 位纯数字及 `05/12/1990` 这类月日歧义写法。
pub(crate) fn parse_unambiguous_date(word: &str) -> Option<(u32, u32, u32)> {
    let w = word.trim();
    // 1. YYYY[-/.]M[-/.]D
    for sep in ['-', '/', '.'] {
        let parts: Vec<&str> = w.split(sep).collect();
        if parts.len() == 3 && parts[0].len() == 4 && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())) {
            let y: u32 = parts[0].parse().ok()?;
            let m: u32 = parts[1].parse().ok()?;
            let d: u32 = parts[2].parse().ok()?;
            return valid_ymd(y, m, d);
        }
    }
    // 2. YYYY年M月D日 / YYYY년 M월 D일
    if let Some((ys, rest)) = w.split_once('年') {
        if let Some((ms, rest2)) = rest.split_once('月') {
            let ds = rest2.trim_end_matches(['日', '号']).trim();
            if ys.len() == 4 && ys.chars().all(|c| c.is_ascii_digit()) {
                let y: u32 = ys.parse().ok()?;
                let m: u32 = ms.trim().parse().ok()?;
                let d: u32 = ds.parse().ok()?;
                return valid_ymd(y, m, d);
            }
        }
    }
    // 3. Month D, YYYY 或 D Month YYYY
    let tokens: Vec<&str> = w
        .split(|c: char| c.is_whitespace() || c == ',' || c == '.')
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.len() == 3 {
        if let Some(m) = parse_month_name(tokens[0]) {
            let d: u32 = tokens[1].trim_end_matches(|c: char| c.is_ascii_alphabetic()).parse().ok()?;
            let y: u32 = tokens[2].parse().ok()?;
            return valid_ymd(y, m, d);
        }
        if let Some(m) = parse_month_name(tokens[1]) {
            let d: u32 = tokens[0].trim_end_matches(|c: char| c.is_ascii_alphabetic()).parse().ok()?;
            let y: u32 = tokens[2].parse().ok()?;
            return valid_ymd(y, m, d);
        }
    }
    None
}

fn parse_month_name(tok: &str) -> Option<u32> {
    let lower = tok.to_ascii_lowercase();
    for (i, (&full, &short)) in MONTH_FULL.iter().zip(MONTH_SHORT.iter()).enumerate() {
        if lower == full.to_ascii_lowercase() || lower == short.to_ascii_lowercase() || (i == 8 && lower == "sept") {
            return Some((i + 1) as u32);
        }
    }
    None
}

fn build_date_matcher(y: u32, m: u32, d: u32) -> Option<(String, Regex)> {
    let mm = format!("{m:02}");
    let dd = format!("{d:02}");
    let m_pat = if m < 10 { format!("0?{m}") } else { mm.clone() };
    let d_pat = if d < 10 { format!("0?{d}") } else { dd.clone() };
    let full = MONTH_FULL[(m - 1) as usize];
    let short = MONTH_SHORT[(m - 1) as usize];
    let mon_pat = if m == 9 {
        "(?:September|Sept\\.?|Sep\\.?)".to_string()
    } else if full == short {
        full.to_string()
    } else {
        format!("(?:{full}|{short}\\.?)")
    };
    let mut alts = vec![
        format!(r"{y}[-/.]{m_pat}[-/.]{d_pat}"),
        format!(r"{y}\s*年\s*{m_pat}\s*月\s*{d_pat}\s*[日号]?"),
        format!(r"{y}\s*년\s*{m_pat}\s*월\s*{d_pat}\s*일?"),
        format!(r"{y}{mm}{dd}"),
        format!(r"{mon_pat}\s+{d_pat}(?:st|nd|rd|th)?,?\s+{y}"),
        format!(r"{d_pat}(?:st|nd|rd|th)?\s+{mon_pat},?\s+{y}"),
    ];
    // 仅当日 > 12（与月不混淆）时额外匹配 DD/MM/YYYY、DD-MM-YYYY、DD.MM.YYYY
    if d > 12 {
        alts.push(format!(r"{d_pat}[-/.]{m_pat}[-/.]{y}"));
    }
    let pattern = format!("(?i)(?:{})", alts.join("|"));
    let re = RegexBuilder::new(&pattern).size_limit(256 * 1024).build().ok()?;
    Some((pattern, re))
}

/// 防止日期词误命中版本号（如 `1990.5.12.1`）或长数字的一部分。
fn date_boundary_ok(text: &str, start: usize, end: usize) -> bool {
    let prev = text[..start].chars().next_back();
    let next = text[end..].chars().next();
    if prev.is_some_and(|c| c.is_ascii_alphanumeric() || c == '.') {
        return false;
    }
    if next.is_some_and(|c| c.is_ascii_alphanumeric() || c == '.') {
        return false;
    }
    true
}
