//! 密钥类内置规则（PRIVATE_KEY / API_KEY / TOKEN / PASSWORD / SECRET）及全局防误报过滤（no_ids / no_numbers）。

use std::sync::LazyLock;

use regex::Regex;

use crate::infra::redact::{PREFIX_KEYS, PREFIX_MIN};

use super::config::{is_personal_kind, MaskConfig};
use super::custom::{Span, BY_RULE, BY_WORD, BY_YOURS};

pub(crate) const VALUE_MAX: usize = 4_096;
pub(crate) const PEM_MAX: usize = 8_192;
pub(crate) const BEARER_MIN: usize = 16;
pub(crate) const SECRET_MIN: usize = 8;

/// 常见中转站自定义前缀密钥（如 `oc_sk_...`、`cr_sk_...`）。
static RELAY_SK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b[a-z]{2,4}_sk_[A-Za-z0-9_\-]{12,}").unwrap());

/// JWT 三段式（`eyJ...eyJ...`）。
static JWT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\beyJ[A-Za-z0-9_\-]{8,}\.eyJ[A-Za-z0-9_\-]{8,}\.[A-Za-z0-9_\-]{8,}").unwrap()
});

/// URL / 连接串密码：`scheme://user:password@host`。
static URL_PASS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"[A-Za-z][A-Za-z0-9+.\-]{1,15}://[^/\s:@]+:([^\s@/'"`]{4,256})@"#).unwrap()
});

/// 中日韩口语密码（如「密码：Abc12345」「口令是 xxx」「パスワード: xxx」）。
static CJK_PASS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:密码|口令|PIN码|パスワード|비밀번호)\s*(?:[:：=是为]|为|是)\s*['\x22`]?([^\s,'\x22`，。；;）)\]}]{6,128})").unwrap()
});

/// 中日韩口语密钥/令牌及中文系词连接英文凭证字段（如 `apikey 为 xxx`、`密钥是 xxx`）。
static CJK_SECRET_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:密钥|秘钥|令牌|憑證|凭证|api[_\-]?key|access[_\-]?token|secret[_\-]?key|token)\s*(?:为|是|[:：=]\s*)\s*['\x22`]?([A-Za-z0-9_\-./+]{8,256})").unwrap()
});

/// UUID（8-4-4-4-12）与 >=32 位纯十六进制 ID 与 computer-use `element_token`（如 `s0000002a:14`）。
static UUID_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b").unwrap()
});
static HEX32_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b[0-9a-f]{32,}\b").unwrap());
static ELEMENT_TOKEN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bs[0-9a-f]{6,16}:\d{1,6}\b").unwrap());

pub(crate) fn is_value_char(c: u8) -> bool {
    !c.is_ascii_whitespace()
        && !matches!(
            c,
            b'"' | b'\'' | b'`' | b',' | b';' | b'(' | b')' | b'[' | b']' | b'{' | b'}' | b'<' | b'>'
        )
}

pub(crate) fn is_ident_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'-'
}

pub(crate) fn find_from(hay: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    (from..=hay.len() - needle.len()).find(|&i| &hay[i..i + needle.len()] == needle)
}

pub(crate) fn floor_boundary(text: &str, mut at: usize) -> usize {
    while at > 0 && !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// 收集全部内置密钥类命中（`PRIVATE_KEY` / `API_KEY` / `TOKEN` / `PASSWORD` / `SECRET`）。
pub(crate) fn collect_secret_spans(text: &str, cfg: &MaskConfig, out: &mut Vec<Span>) {
    if !cfg.secrets {
        return;
    }
    let bytes = text.as_bytes();
    pem_spans(bytes, out);
    prefix_key_spans(bytes, out);
    relay_sk_spans(text, out);
    jwt_spans(text, out);
    bearer_spans(bytes, out);
    url_password_spans(text, out);
    kv_spans(bytes, out);
    cjk_secret_spans(text, out);
}

/// 排除新闻/文章 slug（如 `sk-hynix-third-quarter-profit`）：要求含大写、或连续 ≥16 无连字符、或纯 hex/UUID。
fn not_a_slug(full: &str, prefix: &str) -> bool {
    if prefix != "sk-" {
        return true;
    }
    let rest = &full[prefix.len()..];
    if rest.bytes().any(|b| b.is_ascii_uppercase()) {
        return true;
    }
    if rest.split('-').any(|seg| seg.len() >= 16) {
        return true;
    }
    // 纯 hex（含可选连字符）且包含数字，视为密钥/UUID
    let has_digit = rest.bytes().any(|b| b.is_ascii_digit());
    let all_hex = rest.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-' || b == b'_');
    has_digit && all_hex
}

static PREFIX_KEY_RE: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    let mut sorted: Vec<&str> = PREFIX_KEYS.to_vec();
    sorted.sort_by(|a, b| b.len().cmp(&a.len()));
    let alts: Vec<String> = sorted.into_iter().map(regex::escape).collect();
    let pat = format!("(?:{})", alts.join("|"));
    regex::bytes::RegexBuilder::new(&pat)
        .unicode(false)
        .build()
        .unwrap()
});

fn prefix_key_spans(text: &[u8], spans: &mut Vec<Span>) {
    let mut scan_at = 0usize;
    while scan_at < text.len() {
        let Some(mat) = PREFIX_KEY_RE.find_at(text, scan_at) else {
            break;
        };
        let i = mat.start();
        let boundary = i == 0 || !(text[i - 1].is_ascii_alphanumeric() || text[i - 1] == b'_');
        if !boundary {
            scan_at = i + 1;
            continue;
        }
        let Some(prefix) = PREFIX_KEYS.iter().find(|p| text[i..].starts_with(p.as_bytes())) else {
            scan_at = i + 1;
            continue;
        };
        let vs = i + prefix.len();
        let mut ve = vs;
        while ve < text.len()
            && ve - vs < VALUE_MAX
            && (text[ve].is_ascii_alphanumeric() || matches!(text[ve], b'-' | b'_' | b'.'))
        {
            ve += 1;
        }
        if ve - vs >= PREFIX_MIN {
            let full = std::str::from_utf8(&text[i..ve]).unwrap_or("");
            if not_a_slug(full, prefix) {
                spans.push(Span { start: i, end: ve, kind: "API_KEY".into(), by: BY_RULE });
            }
            scan_at = ve;
            continue;
        }
        scan_at = i + prefix.len().max(1);
    }
}

fn relay_sk_spans(text: &str, spans: &mut Vec<Span>) {
    if !text.contains("_sk_") {
        return;
    }
    for mat in RELAY_SK_RE.find_iter(text) {
        spans.push(Span {
            start: mat.start(),
            end: mat.end(),
            kind: "API_KEY".into(),
            by: BY_RULE,
        });
    }
}

fn jwt_spans(text: &str, spans: &mut Vec<Span>) {
    if !text.contains("eyJ") {
        return;
    }
    for mat in JWT_RE.find_iter(text) {
        spans.push(Span {
            start: mat.start(),
            end: mat.end(),
            kind: "TOKEN".into(),
            by: BY_RULE,
        });
    }
}

fn pem_spans(text: &[u8], spans: &mut Vec<Span>) {
    let mut i = 0;
    while let Some(at) = find_from(text, i, b"-----BEGIN ") {
        let line_end = text[at..]
            .iter()
            .position(|&b| b == b'\n')
            .map(|p| at + p)
            .unwrap_or(text.len());
        if find_from(&text[at..line_end], 0, b"PRIVATE KEY").is_none() {
            i = at + 1;
            continue;
        }
        let body = (line_end + 1).min(text.len());
        let limit = (body + PEM_MAX).min(text.len());
        let mut j = body;
        while j < limit && !text[j..].starts_with(b"-----END") {
            j += 1;
        }
        if j > body {
            let mut end = j;
            if text[end - 1] == b'\n' {
                end -= 1;
            }
            if end > body {
                spans.push(Span {
                    start: body,
                    end,
                    kind: "PRIVATE_KEY".into(),
                    by: BY_RULE,
                });
            }
        }
        i = j.max(at + 1);
    }
}

fn bearer_spans(text: &[u8], spans: &mut Vec<Span>) {
    let mut i = 0;
    while i + 7 <= text.len() {
        let boundary = i == 0 || !text[i - 1].is_ascii_alphanumeric();
        if boundary
            && text[i].to_ascii_lowercase() == b'b'
            && text[i + 1..].starts_with(b"earer ")
        {
            let vs = i + 7;
            let mut ve = vs;
            while ve < text.len() && ve - vs < VALUE_MAX && is_value_char(text[ve]) {
                ve += 1;
            }
            if ve - vs >= BEARER_MIN && !is_placeholder_or_var(&text[vs..ve]) {
                spans.push(Span { start: vs, end: ve, kind: "TOKEN".into(), by: BY_RULE });
                i = ve;
                continue;
            }
            i += 7;
            continue;
        }
        i += 1;
    }
}

fn url_password_spans(text: &str, spans: &mut Vec<Span>) {
    if !text.contains("://") || !text.contains('@') {
        return;
    }
    for caps in URL_PASS_RE.captures_iter(text) {
        let Some(mat) = caps.get(1) else { continue };
        let val = mat.as_str();
        if !is_placeholder_or_var(val.as_bytes()) {
            spans.push(Span {
                start: mat.start(),
                end: mat.end(),
                kind: "PASSWORD".into(),
                by: BY_RULE,
            });
        }
    }
}

const VALUE_WORDS: [&str; 16] = [
    "string", "number", "boolean", "bool", "null", "none", "undefined", "true", "false", "object",
    "bytes", "text", "secret", "password", "token", "changeme",
];

fn is_placeholder_or_var(value: &[u8]) -> bool {
    if value.is_empty() {
        return true;
    }
    if matches!(value[0], b'$' | b'%' | b'{' | b'<' | b'[' | b'*') {
        return true;
    }
    if value.iter().all(|&b| matches!(b, b'*' | b'x' | b'X' | b'.' | b'-' | b'_')) {
        return true;
    }
    let lower = value.to_ascii_lowercase();
    if lower.starts_with(b"process.env") || lower.starts_with(b"os.") || lower.starts_with(b"env.") {
        return true;
    }
    VALUE_WORDS.iter().any(|word| lower.as_slice() == word.as_bytes())
}

/// 凭证键分类：`PASSWORD`、`API_KEY`、`TOKEN`、`SECRET`（含 `.env` 复合名如 `DB_PASSWORD` / `OPENAI_API_KEY`）。
fn classify_kv_name(lower: &str) -> Option<(&'static str, usize)> {
    if lower == "password"
        || lower == "passwd"
        || lower.ends_with("_password")
        || lower.ends_with("-password")
        || lower.ends_with("_passwd")
    {
        return Some(("PASSWORD", SECRET_MIN));
    }
    if lower == "api_key"
        || lower == "api-key"
        || lower == "apikey"
        || lower == "x-api-key"
        || lower.ends_with("_api_key")
        || lower.ends_with("-api-key")
    {
        return Some(("API_KEY", SECRET_MIN));
    }
    if lower == "token"
        || lower == "authorization"
        || lower == "proxy-authorization"
        || lower.ends_with("_token")
        || lower.ends_with("-token")
    {
        return Some(("TOKEN", SECRET_MIN));
    }
    if lower == "secret"
        || lower == "credential"
        || lower == "credentials"
        || lower.ends_with("_secret")
        || lower.ends_with("-secret")
        || lower.ends_with("_secret_key")
        || lower.ends_with("_access_key")
        || lower.ends_with("_private_key")
        || lower == "secret_key"
        || lower == "secret-key"
        || lower == "access_key"
        || lower == "private_key"
    {
        return Some(("SECRET", SECRET_MIN));
    }
    if lower == "key" {
        return Some(("SECRET", 16));
    }
    None
}

fn kv_spans(text: &[u8], spans: &mut Vec<Span>) {
    let mut i = 0;
    while i < text.len() {
        if !is_ident_char(text[i]) {
            i += 1;
            continue;
        }
        let ks = i;
        while i < text.len() && is_ident_char(text[i]) {
            i += 1;
        }
        let lower_bytes = text[ks..i].to_ascii_lowercase();
        let Ok(name) = std::str::from_utf8(&lower_bytes) else { continue };
        let Some((kind, min_len)) = classify_kv_name(name) else { continue };
        let Some((vs, ve, quoted)) = kv_value(text, i) else { continue };
        if !kv_value_ok(&text[vs..ve], min_len, quoted, text.get(ve).copied()) {
            continue;
        }
        spans.push(Span { start: vs, end: ve, kind: kind.into(), by: BY_RULE });
        i = i.max(ve);
    }
}

fn kv_value(text: &[u8], mut j: usize) -> Option<(usize, usize, bool)> {
    if text.get(j) == Some(&b'\\') && text.get(j + 1) == Some(&b'"') {
        j += 2;
    } else if text.get(j) == Some(&b'"') {
        j += 1;
    }
    while matches!(text.get(j), Some(b' ') | Some(b'\t')) {
        j += 1;
    }
    match text.get(j) {
        Some(b'=' | b':') => j += 1,
        _ => return None,
    }
    while matches!(text.get(j), Some(b' ') | Some(b'\t')) {
        j += 1;
    }
    let escaped_quote = text.get(j) == Some(&b'\\') && text.get(j + 1) == Some(&b'"');
    let quoted = if escaped_quote {
        j += 2;
        true
    } else if text.get(j) == Some(&b'"') {
        j += 1;
        true
    } else {
        false
    };
    if !quoted {
        for scheme in ["bearer ", "basic ", "token "] {
            if text[j..]
                .get(..scheme.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(scheme.as_bytes()))
            {
                j += scheme.len();
                break;
            }
        }
    }
    let vs = j;
    let mut ve = vs;
    while ve < text.len()
        && ve - vs < VALUE_MAX
        && if quoted {
            text[ve] != b'"' && text[ve] != b'\n'
        } else {
            is_value_char(text[ve])
        }
    {
        ve += 1;
    }
    if escaped_quote && ve > vs && text[ve - 1] == b'\\' && text.get(ve) == Some(&b'"') {
        ve -= 1;
    }
    Some((vs, ve, quoted))
}

/// 过滤代码类型声明（`secretKey: Uint8Array;`）、函数调用（`foo(`）、纯数字和环境变量占位符。
fn kv_value_ok(value: &[u8], min_len: usize, quoted: bool, after: Option<u8>) -> bool {
    if value.len() < min_len || is_placeholder_or_var(value) {
        return false;
    }
    if value.iter().all(|b| b.is_ascii_digit()) {
        return false;
    }
    // 未加引号时：排除函数调用 `foo(` 与 PascalCase 类型名（如 `Uint8Array`）
    if !quoted {
        if after == Some(b'(') {
            return false;
        }
        let has_digit = value.iter().any(|b| b.is_ascii_digit());
        let has_sym = value.iter().any(|b| matches!(b, b'-' | b'_' | b'/' | b'+' | b'='));
        if !has_digit && !has_sym && value.len() < 16 {
            // 纯字母短词（如 `Uint8Array` / `SecretValue` / `BearerToken`）放过
            return false;
        }
    }
    true
}

fn cjk_secret_spans(text: &str, spans: &mut Vec<Span>) {
    for caps in CJK_PASS_RE.captures_iter(text) {
        let Some(mat) = caps.get(1) else { continue };
        let val = mat.as_str();
        if !is_placeholder_or_var(val.as_bytes()) && !followed_by_unit(text, mat.end()) {
            spans.push(Span {
                start: mat.start(),
                end: mat.end(),
                kind: "PASSWORD".into(),
                by: BY_RULE,
            });
        }
    }
    for caps in CJK_SECRET_RE.captures_iter(text) {
        let Some(mat) = caps.get(1) else { continue };
        let val = mat.as_str();
        if val.len() >= SECRET_MIN
            && !is_placeholder_or_var(val.as_bytes())
            && !val.bytes().all(|b| b.is_ascii_digit())
        {
            spans.push(Span {
                start: mat.start(),
                end: mat.end(),
                kind: "SECRET".into(),
                by: BY_RULE,
            });
        }
    }
}

fn followed_by_unit(text: &str, end: usize) -> bool {
    let rest = text[end..].trim_start();
    ["位", "字节", "个", "ms", "秒", "分钟", "小时", "bytes", "chars"]
        .iter()
        .any(|u| rest.starts_with(u))
}

/* ───────────────────── 全局防误报后过滤（no_ids / no_numbers） ───────────────────── */

/// 过滤误命中 UUID / >=32 位 hex ID / `element_token` 及小数/裸 JSON 数值的区间。
/// 用户自定义词（`word`）与自定义规则（`yours`）始终优先，不受此过滤影响。
pub(crate) fn apply_false_positive_filters(text: &str, spans: Vec<Span>) -> Vec<Span> {
    if spans.is_empty() {
        return spans;
    }
    let mut protected: Vec<(usize, usize)> = Vec::new();
    for mat in UUID_RE.find_iter(text) {
        protected.push((mat.start(), mat.end()));
    }
    for mat in HEX32_RE.find_iter(text) {
        protected.push((mat.start(), mat.end()));
    }
    for mat in ELEMENT_TOKEN_RE.find_iter(text) {
        protected.push((mat.start(), mat.end()));
    }

    spans
        .into_iter()
        .filter(|span| {
            if span.by == BY_WORD || span.by == BY_YOURS {
                return true;
            }
            // no_ids：个人数据与通用 SECRET 不切进 UUID / hex ID / element_token
            let exempt_secret = matches!(
                span.kind.as_str(),
                "API_KEY" | "PRIVATE_KEY" | "TOKEN" | "PASSWORD"
            );
            if !exempt_secret
                && protected
                    .iter()
                    .any(|&(ps, pe)| span.start < pe && span.end > ps)
            {
                return false;
            }
            // no_numbers：个人数据不切进小数（如 `3.141592653589793`）
            if is_personal_kind(&span.kind) && in_decimal(text, span.start, span.end) {
                return false;
            }
            true
        })
        .collect()
}

fn in_decimal(text: &str, start: usize, end: usize) -> bool {
    let slice = &text[start..end];
    if !slice.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let bytes = text.as_bytes();
    let left_dot = start >= 2 && bytes[start - 1] == b'.' && bytes[start - 2].is_ascii_digit();
    let right_dot = end + 1 < bytes.len() && bytes[end] == b'.' && bytes[end + 1].is_ascii_digit();
    left_dot || right_dot
}
