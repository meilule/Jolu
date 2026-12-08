/* ------------------------------ 敏感信息遮蔽 ------------------------------ */
//
// 结构：几遍互相独立的线性扫描直接在原 UTF-8 字节切片上推进（仅极少数 Unicode 字符路径解码单字），
// 消除双份 `Vec<char>` 与字节-字符映射，保持严格线性时间（病态输入不退化成 O(n²)）。

pub(crate) const MASK: &str = "***";
pub(crate) use crate::infra::redact::{PREFIX_KEYS, PREFIX_MIN};
/// 键名最长这么多字，更长的标识符不当作键名（同时保证扫描线性）
pub(crate) const IDENT_MAX: usize = 128;
/// 单个值最多向前取这么多字
pub(crate) const VALUE_MAX: usize = 4_096;
/// 键值形式的最短值：一般凭证 8 位，密码类 6 位
pub(crate) const SECRET_MIN: usize = 8;
pub(crate) const PASSWORD_MIN: usize = 6;
/// 长串兜底：总长 ≥ 32，且最长的连续字母数字段 ≥ 20
pub(crate) const LONG_MIN: usize = 32;
pub(crate) const LONG_SEGMENT_MIN: usize = 20;
/// 值是这些类型名时不遮（`password: string`）
pub(crate) const TYPE_WORDS: [&str; 20] = [
    "string", "number", "boolean", "bool", "str", "null", "none", "undefined", "true", "false", "optional", "option", "object", "any", "bytes", "text", "required", "varchar", "secretstring", "securestring",
];
/// `…_key` 前面是这些词时不是凭证（`primary_key`、`sort_key`）
pub(crate) const KEY_DENY_BEFORE: [&str; 18] = ["primary", "foreign", "sort", "partition", "cache", "unique", "composite", "lookup", "hash", "map", "dict", "index", "row", "sequence", "hot", "shortcut", "group", "route"];
/// 不带分隔符的复合键名（小写后以它们结尾即算）
pub(crate) const COMPOUND_KEYS: [&str; 15] = ["apikey", "secretkey", "privatekey", "accesskey", "authkey", "signingkey", "masterkey", "licensekey", "clientsecret", "accesstoken", "refreshtoken", "idtoken", "authtoken", "sessiontoken", "apitoken"];
pub(crate) const SCHEMES: [&str; 3] = ["bearer ", "basic ", "token "];

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum KeyKind {
    /// password / passwd / pass / pwd：值 ≥ 6 位即遮，纯数字也遮
    Password,
    /// api key、token、secret、credential、auth / authoriz*、`…_key`
    Secret,
    /// Cookie / Set-Cookie：取到行尾
    Cookie,
}

#[inline]
pub(crate) fn ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')
}

#[inline]
pub(crate) fn value_char(c: char) -> bool {
    !c.is_whitespace() && !matches!(c, '"' | '\'' | '`' | ',' | ';' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>')
}

/// 长串兜底的字符集（`=` 只作为结尾的 base64 填充，避免把 `KEY=值` 连成一段）
#[inline]
pub(crate) fn long_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'_' | b'-')
}

#[inline]
pub(crate) fn is_quote(c: char) -> bool {
    matches!(c, '"' | '\'')
}

#[inline]
pub(crate) fn is_quote_byte(b: u8) -> bool {
    matches!(b, b'"' | b'\'')
}

/// 键名切成小写的段：按 `_ - .` 与驼峰边界（`XApiKey` → x / api / key）；键名本身均为 ASCII。
pub(crate) fn key_segments(ident: &str) -> Vec<String> {
    let bytes = ident.as_bytes();
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for (k, &b) in bytes.iter().enumerate() {
        if matches!(b, b'_' | b'-' | b'.') {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            continue;
        }
        let prev = k.checked_sub(1).map(|p| bytes[p]);
        let next = bytes.get(k + 1).copied();
        let lower_to_upper = b.is_ascii_uppercase() && prev.is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit());
        let upper_run_end = b.is_ascii_uppercase() && prev.is_some_and(|p| p.is_ascii_uppercase()) && next.is_some_and(|n| n.is_ascii_lowercase());
        if (lower_to_upper || upper_run_end) && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        cur.push((b as char).to_ascii_lowercase());
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// 键名是不是凭证键：`auth` 只认独立成段的 `auth` 与 `authoriz*`（`author`、`oauth_callback`、`authority` 不算）；
/// `token` 只认独立的 token 段（`tokenizer`、`max_tokens` 不算）
pub(crate) fn key_kind(ident: &str) -> Option<KeyKind> {
    let segs = key_segments(ident);
    let last = segs.last()?;
    let joined: String = segs.concat();
    // 不带分隔符的全大写键名不会被切开（`PGPASSWORD`、`REDISPASSWORD`），所以段内包含 password / passwd 即算
    if segs.iter().any(|s| matches!(s.as_str(), "pass" | "pwd" | "passphrase") || s.contains("password") || s.contains("passwd")) {
        return Some(KeyKind::Password);
    }
    if segs.iter().any(|s| s == "cookie") {
        return Some(KeyKind::Cookie);
    }
    // 同理 `GITHUBTOKEN`、`CLIENTSECRET`：段比关键词长、并以它结尾也算（`tokenizer`、`max_tokens` 不以 token 结尾）
    let glued = |s: &str, word: &str| s.len() > word.len() && s.ends_with(word);
    if segs.iter().any(|s| {
        matches!(s.as_str(), "secret" | "secrets" | "token" | "credential" | "credentials" | "auth" | "apikey" | "bearer")
            || s.starts_with("authoriz")
            || glued(s, "token")
            || glued(s, "secret")
    }) {
        return Some(KeyKind::Secret);
    }
    let deny = segs.len() >= 2 && KEY_DENY_BEFORE.contains(&segs[segs.len() - 2].as_str());
    if (last == "key" && !deny) || COMPOUND_KEYS.iter().any(|k| joined.ends_with(k)) {
        return Some(KeyKind::Secret);
    }
    None
}

/// 值要不要遮：长度够；一般凭证另外放过纯数字（`"input_tokens": 12345678`）与纯字母的驼峰标识符
/// （`CancellationToken`、`HeaderValue`、`process.env.OPENAI_API_KEY`）。带 `Bearer` / `Basic` 前缀的值只看长度
pub(crate) fn should_mask(kind: KeyKind, value: &str, schemed: bool) -> bool {
    let trimmed = value.trim();
    if trimmed.contains(MASK) {
        return false;
    }
    let len = trimmed.chars().count();
    if schemed {
        return len >= PASSWORD_MIN;
    }
    if TYPE_WORDS.iter().any(|w| trimmed.eq_ignore_ascii_case(w)) {
        return false;
    }
    match kind {
        KeyKind::Password => len >= PASSWORD_MIN,
        KeyKind::Secret | KeyKind::Cookie => {
            let numeric = trimmed.bytes().all(|b| b.is_ascii_digit());
            let identifier = trimmed.bytes().all(|b| b.is_ascii_alphabetic() || matches!(b, b'.' | b'_'))
                && trimmed.bytes().any(|b| b.is_ascii_uppercase())
                && trimmed.bytes().any(|b| b.is_ascii_lowercase());
            len >= SECRET_MIN && !numeric && !identifier
        }
    }
}

pub(crate) struct Scan<'a> {
    pub(crate) text: &'a str,
    pub(crate) bytes: &'a [u8],
}

impl<'a> Scan<'a> {
    #[inline]
    pub(crate) fn new(text: &'a str) -> Self {
        Self { text, bytes: text.as_bytes() }
    }
    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.bytes.len()
    }
    /// 获取 UTF-8 字节位置 `i` 处的字符及 UTF-8 字节宽度；调用方保证 `i` 在字符边界。
    #[inline]
    pub(crate) fn char_at(&self, i: usize) -> Option<(char, usize)> {
        let &b = self.bytes.get(i)?;
        if b < 0x80 {
            Some((b as char, 1))
        } else {
            let ch = self.text[i..].chars().next()?;
            Some((ch, ch.len_utf8()))
        }
    }
    #[inline]
    pub(crate) fn at(&self, i: usize) -> Option<char> {
        self.char_at(i).map(|(c, _)| c)
    }
    #[inline]
    pub(crate) fn ascii_at(&self, i: usize) -> Option<u8> {
        self.bytes.get(i).copied().filter(|b| *b < 0x80)
    }
    /// 获取 UTF-8 字节位置 `i` 前一个字符及其起始位置。
    #[inline]
    pub(crate) fn char_before(&self, i: usize) -> Option<(char, usize)> {
        if i == 0 {
            return None;
        }
        let b = self.bytes[i - 1];
        if b < 0x80 {
            Some((b as char, i - 1))
        } else {
            let ch = self.text[..i].chars().next_back()?;
            Some((ch, i - ch.len_utf8()))
        }
    }
    #[inline]
    pub(crate) fn starts(&self, i: usize, word: &str, fold: bool) -> bool {
        let Some(sub) = self.bytes.get(i..i + word.len()) else {
            return false;
        };
        if fold {
            sub.eq_ignore_ascii_case(word.as_bytes())
        } else {
            sub == word.as_bytes()
        }
    }
    /// 从字节偏移 `i` 起按字符判断，最多匹配 `cap` 个字符，返回消耗的**字节数**。
    #[inline]
    pub(crate) fn run(&self, i: usize, cap: usize, mut f: impl FnMut(char) -> bool) -> usize {
        let mut p = i;
        let mut chars_seen = 0usize;
        let n = self.bytes.len();
        while p < n && chars_seen < cap {
            let b = self.bytes[p];
            if b < 0x80 {
                if !f(b as char) {
                    break;
                }
                p += 1;
            } else {
                let Some(ch) = self.text[p..].chars().next() else { break };
                if !f(ch) {
                    break;
                }
                p += ch.len_utf8();
            }
            chars_seen += 1;
        }
        p - i
    }
    /// 纯 ASCII 字节条件快速连续扫描，返回字节数（跳过任何非 ASCII 字节）。
    #[inline]
    pub(crate) fn run_ascii(&self, i: usize, cap: usize, f: impl Fn(u8) -> bool) -> usize {
        let mut p = i;
        let end = (i + cap).min(self.bytes.len());
        while p < end && self.bytes[p] < 0x80 && f(self.bytes[p]) {
            p += 1;
        }
        p - i
    }
    #[inline]
    pub(crate) fn skip(&self, mut i: usize, mut f: impl FnMut(char) -> bool) -> usize {
        let mut count = 0usize;
        while i < self.len() && count < 16 {
            let Some((ch, w)) = self.char_at(i) else { break };
            if !f(ch) {
                break;
            }
            i += w;
            count += 1;
        }
        i
    }
    #[inline]
    pub(crate) fn skip_spaces(&self, mut i: usize) -> usize {
        let start = i;
        let end = (start + 16).min(self.bytes.len());
        while i < end && self.bytes[i] == b' ' {
            i += 1;
        }
        i
    }
    #[inline]
    pub(crate) fn skip_hws(&self, mut i: usize) -> usize {
        let start = i;
        let end = (start + 16).min(self.bytes.len());
        while i < end && matches!(self.bytes[i], b' ' | b'\t') {
            i += 1;
        }
        i
    }
    /// 前一个词（跳过空白）是否为 ASCII 词 `word`（不区分大小写）
    pub(crate) fn preceded_by(&self, i: usize, word: &str) -> bool {
        let mut j = i;
        let mut spaces = 0;
        while spaces < 8 {
            let Some((ch, prev)) = self.char_before(j) else { break };
            if !ch.is_whitespace() {
                break;
            }
            j = prev;
            spaces += 1;
        }
        let n = word.len();
        spaces > 0
            && j >= n
            && self.starts(j - n, word, true)
            && (j == n || !self.bytes[j - n - 1].is_ascii_alphanumeric())
    }
}

/// 键名之后的值：返回 UTF-8 字节偏移 `(遮蔽起点, 值起点, 值终点)`。
pub(crate) fn find_value(s: &Scan, ks: usize, ke: usize, kind: KeyKind) -> Option<(usize, usize, usize)> {
    let quoted_key = ks > 0 && is_quote_byte(s.bytes[ks - 1]);
    // XML 元素：<apiKey>值</apiKey>
    if ks > 0 && s.bytes[ks - 1] == b'<' && s.ascii_at(ke) == Some(b'>') {
        let vs = ke + 1;
        let ve = vs + s.run(vs, VALUE_MAX, |c| c != '<');
        return Some((vs, vs, ve));
    }
    let mut j = s.skip(ke, |c| is_quote(c) || c == '\\');
    let after_key = j;
    j = s.skip_hws(j);
    let mut separated = false;
    match s.ascii_at(j) {
        Some(b'=' | b':') => {
            j += 1;
            if matches!(s.ascii_at(j), Some(b'=' | b'>' | b':')) {
                j += 1;
            }
            separated = true;
        }
        Some(b']') if quoted_key => {
            j = s.skip_hws(j + 1);
            if s.ascii_at(j) != Some(b'=') {
                return None;
            }
            j += 1;
            separated = true;
        }
        // `("KEY", "值")` 只认函数调用的第一个参数，避免把 JSON 里相邻的下一个字符串当成值（`"token_type": "Bearer", "expires_in"`）
        Some(b',') if quoted_key && opens_call(s, ks - 1) => {
            j = s.skip_hws(j + 1);
            if !s.ascii_at(j).is_some_and(is_quote_byte) {
                return None;
            }
            separated = true;
        }
        _ => {}
    }
    let mut bare_password = false;
    if !separated {
        let flag = s.bytes[ks] == b'-';
        let kslice = &s.text[ks..ke];
        let bare = kind == KeyKind::Password
            && !quoted_key
            && (kslice.eq_ignore_ascii_case("password")
                || kslice.eq_ignore_ascii_case("passwd")
                || kslice.eq_ignore_ascii_case("pass"));
        if j == after_key
            || !(flag || bare || s.preceded_by(ks, "setx") || s.preceded_by(ks, "set"))
            || s.at(j).is_none_or(|c| c == '-' || c == '\n')
        {
            return None;
        }
        bare_password = bare && !flag;
    }
    j = s.skip_hws(j);
    // 值的引号：普通引号或转义引号 `\"`
    let (quote, escaped) = match (s.ascii_at(j), s.ascii_at(j + 1)) {
        (Some(b'\\'), Some(q)) if is_quote_byte(q) => (Some(q as char), true),
        (Some(q), _) if is_quote_byte(q) => (Some(q as char), false),
        _ => (None, false),
    };
    if quote.is_some() {
        j += if escaped { 2 } else { 1 };
    }
    let mask_from = j;
    if let Some(scheme) = SCHEMES.iter().find(|w| s.starts(j, w, true)) {
        j += scheme.len();
    }
    let vs = j;
    let ve = match (kind, quote) {
        (_, Some(q)) => {
            let n = s.run(vs, VALUE_MAX, |c| c != q && c != '\n');
            // 转义引号的值以 `\"` 结束
            if escaped && n > 0 && s.bytes[vs + n - 1] == b'\\' { vs + n - 1 } else { vs + n }
        }
        (KeyKind::Cookie, None) => vs + s.run(vs, VALUE_MAX, |c| c != '\n' && !is_quote(c)),
        (_, None) => {
            let n = s.run(vs, VALUE_MAX, value_char);
            if s.ascii_at(vs + n) == Some(b'(') {
                return None;
            }
            vs + n
        }
    };
    if bare_password && !s.text[vs..ve].chars().any(|c| !c.is_alphabetic()) {
        return None;
    }
    Some((mask_from, vs, ve))
}

/// 引号键名前（跳过空白）是不是 `(`：`SetEnvironmentVariable("KEY", "值")`
pub(crate) fn opens_call(s: &Scan, quote: usize) -> bool {
    let mut j = quote;
    let mut spaces = 0;
    while spaces < 8 {
        let Some((ch, prev)) = s.char_before(j) else { break };
        if !ch.is_whitespace() {
            break;
        }
        j = prev;
        spaces += 1;
    }
    j > 0 && s.bytes[j - 1] == b'('
}

/// `<add key="ApiKey" value="…"/>` 与 `name="password" value="…"`：属性值本身是凭证键名时，遮后面的 value 属性
pub(crate) fn attr_value(s: &Scan, ke: usize) -> Option<(usize, usize, KeyKind)> {
    let mut j = s.skip_spaces(ke);
    if s.ascii_at(j) != Some(b'=') {
        return None;
    }
    j = s.skip_spaces(j + 1);
    let q = s.ascii_at(j).filter(|b| is_quote_byte(*b))?;
    let ns = j + 1;
    let ne = ns + s.run(ns, IDENT_MAX, |c| c as u32 != q as u32);
    let kind = key_kind(&s.text[ns..ne])?;
    let quote_end = (ne < s.len() && s.bytes[ne] == q).then_some(ne + 1)?;
    j = s.skip(quote_end, |c| c.is_whitespace());
    if !s.starts(j, "value", true) {
        return None;
    }
    j = s.skip_spaces(j + 5);
    if s.ascii_at(j) != Some(b'=') {
        return None;
    }
    j = s.skip_spaces(j + 1);
    let q2 = s.ascii_at(j).filter(|b| is_quote_byte(*b))?;
    let vs = j + 1;
    let ve = vs + s.run(vs, VALUE_MAX, |c| c as u32 != q2 as u32);
    Some((vs, ve, kind))
}

/// 键值：逐个最长 ASCII 标识符看一次，命中后跳过整个值
pub(crate) fn kv_spans(s: &Scan, spans: &mut Vec<(usize, usize)>) {
    let n = s.len();
    let mut i = 0;
    while i < n {
        let b = s.bytes[i];
        if b >= 0x80 || !ident_byte(b) {
            i += if b < 0x80 {
                1
            } else {
                s.char_at(i).map_or(1, |(_, w)| w)
            };
            continue;
        }
        let ks = i;
        let mut ke = i + 1;
        while ke < n && s.bytes[ke] < 0x80 && ident_byte(s.bytes[ke]) {
            ke += 1;
        }
        i = ke;
        if ke - ks > IDENT_MAX {
            continue;
        }
        let ident = &s.text[ks..ke];
        if let Some(kind) = key_kind(ident) {
            if let Some((from, vs, ve)) = find_value(s, ks, ke, kind) {
                if should_mask(kind, &s.text[vs..ve], vs > from) {
                    spans.push((from, ve));
                    i = i.max(ve);
                    continue;
                }
                i = i.max(ve);
            }
        }
        if ident.eq_ignore_ascii_case("key") || ident.eq_ignore_ascii_case("name") {
            if let Some((vs, ve, kind)) = attr_value(s, ke).or_else(|| yaml_env_value(s, ke)) {
                if should_mask(kind, &s.text[vs..ve], false) {
                    spans.push((vs, ve));
                }
                i = i.max(ve);
            }
        }
    }
}

/// k8s / GitHub Actions 的环境变量项：`- name: DB_PASSWORD` 下一行 `value: "…"`
pub(crate) fn yaml_env_value(s: &Scan, ke: usize) -> Option<(usize, usize, KeyKind)> {
    let mut j = s.skip_spaces(ke);
    if s.ascii_at(j) != Some(b':') {
        return None;
    }
    j = s.skip_spaces(j + 1);
    if s.ascii_at(j).is_some_and(is_quote_byte) {
        j += 1;
    }
    let ns = j;
    let ne = ns + s.run_ascii(ns, IDENT_MAX, ident_byte);
    let kind = key_kind(&s.text[ns..ne])?;
    // 只看紧接着的下一行：缩进 + 可选的 `- ` + `value:`
    let j = ne + s.run(ne, IDENT_MAX, |c| c != '\n');
    if s.ascii_at(j) != Some(b'\n') {
        return None;
    }
    let mut j = s.skip(j + 1, |c| c == ' ' || c == '\t' || c == '-');
    if !s.starts(j, "value", true) {
        return None;
    }
    j = s.skip_spaces(j + 5);
    if s.ascii_at(j) != Some(b':') {
        return None;
    }
    j = s.skip_spaces(j + 1);
    let (vs, ve) = match s.ascii_at(j).filter(|b| is_quote_byte(*b)) {
        Some(q) => (j + 1, j + 1 + s.run(j + 1, VALUE_MAX, |c| c as u32 != q as u32 && c != '\n')),
        None => (j, j + s.run(j, VALUE_MAX, |c| c != '\n' && !c.is_whitespace())),
    };
    Some((vs, ve, kind))
}

/// 前缀 Key 与 JWT：只在词首判断，看过的值整段跳过
pub(crate) fn token_spans(s: &Scan, spans: &mut Vec<(usize, usize)>) {
    let n = s.len();
    let mut i = 0;
    while i < n {
        let b = s.bytes[i];
        let boundary = i == 0 || !(s.bytes[i - 1].is_ascii_alphanumeric() || s.bytes[i - 1] == b'_');
        if b >= 0x80 || !boundary || !b.is_ascii_alphanumeric() {
            i += if b < 0x80 {
                1
            } else {
                s.char_at(i).map_or(1, |(_, w)| w)
            };
            continue;
        }
        if s.starts(i, "eyJ", false) {
            let a = s.run_ascii(i, VALUE_MAX, |c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'));
            if a >= 13 && s.ascii_at(i + a) == Some(b'.') {
                let b_len = s.run_ascii(i + a + 1, VALUE_MAX, |c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'));
                if b_len >= 10 && s.ascii_at(i + a + 1 + b_len) == Some(b'.') {
                    let c_len = s.run_ascii(i + a + b_len + 2, VALUE_MAX, |c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'));
                    spans.push((i + 3, i + a + b_len + 2 + c_len));
                    i += a + b_len + 2 + c_len;
                    continue;
                }
            }
            i += a.max(1);
            continue;
        }
        if let Some(prefix) = PREFIX_KEYS.iter().find(|p| s.starts(i, p, false)) {
            let len = prefix.len();
            let value = s.run_ascii(i + len, VALUE_MAX, ident_byte);
            if value >= PREFIX_MIN {
                spans.push((i + len, i + len + value));
            }
            i += len + value;
            continue;
        }
        if s.starts(i, "bearer ", true) {
            let value = s.run(i + 7, VALUE_MAX, value_char);
            if value >= 16 {
                spans.push((i + 7, i + 7 + value));
            }
            i += 7 + value;
            continue;
        }
        i += s.run_ascii(i, VALUE_MAX, |c| c.is_ascii_alphanumeric() || c == b'_').max(1);
    }
}

/// 长串兜底：每个最长串只判断一次
pub(crate) fn long_spans(s: &Scan, spans: &mut Vec<(usize, usize)>) {
    let n = s.len();
    let mut i = 0;
    while i < n {
        let b = s.bytes[i];
        if b >= 0x80 || !long_byte(b) {
            i += if b < 0x80 {
                1
            } else {
                s.char_at(i).map_or(1, |(_, w)| w)
            };
            continue;
        }
        let start = i;
        while i < n && s.bytes[i] < 0x80 && long_byte(s.bytes[i]) {
            i += 1;
        }
        while i < n && s.bytes[i] == b'=' && i - start < VALUE_MAX {
            i += 1;
        }
        let token = &s.bytes[start..i];
        if token.len() < LONG_MIN {
            continue;
        }
        let mut longest = 0usize;
        let mut cur = 0usize;
        let mut body_len = 0usize;
        let mut all_hex = true;
        let mut up = 0usize;
        let mut low = 0usize;
        let mut dig = 0usize;
        for &c in token {
            if c.is_ascii_alphanumeric() {
                cur += 1;
                longest = longest.max(cur);
            } else {
                cur = 0;
            }
            if c != b'=' {
                body_len += 1;
                if !c.is_ascii_hexdigit() {
                    all_hex = false;
                }
                if c.is_ascii_uppercase() {
                    up += 1;
                } else if c.is_ascii_lowercase() {
                    low += 1;
                } else if c.is_ascii_digit() {
                    dig += 1;
                }
            }
        }
        if longest < LONG_SEGMENT_MIN {
            continue;
        }
        let mixed = up >= 3 && low >= 3 && dig >= 3;
        // `commit <40 位 hex>`：git 提交号放行
        let commit = all_hex && body_len == 40 && start >= 7 && s.starts(start - 7, "commit ", true);
        if !(all_hex || mixed) || commit {
            continue;
        }
        let mut end = i;
        // 智谱：32 位 hex 后接 `.` 与 ≥ 8 位字母数字
        if all_hex && s.ascii_at(end) == Some(b'.') {
            let tail = s.run_ascii(end + 1, VALUE_MAX, |c| c.is_ascii_alphanumeric());
            if tail >= 8 {
                end += 1 + tail;
                i = end;
            }
        }
        spans.push((start, end));
    }
}

/// URL 里的账号密码（`scheme://user:pass@host`）：只遮密码，保留用户名与主机
pub(crate) fn url_spans(s: &Scan, spans: &mut Vec<(usize, usize)>) {
    let n = s.len();
    let mut i = 0;
    while i + 3 <= n {
        if s.bytes[i] != b':' || !s.starts(i, "://", false) {
            let b = s.bytes[i];
            i += if b < 0x80 {
                1
            } else {
                s.char_at(i).map_or(1, |(_, w)| w)
            };
            continue;
        }
        let us = i + 3;
        let len = s.run(us, 256, |c| !c.is_whitespace() && !matches!(c, '/' | '@' | '?' | '#' | '"' | '\''));
        i = us + len;
        if s.ascii_at(i) != Some(b'@') {
            continue;
        }
        if let Some(colon) = s.bytes[us..i].iter().position(|&b| b == b':') {
            if i - (us + colon + 1) >= 1 {
                spans.push((us + colon + 1, i));
            }
        }
    }
}

/// 一行里到当前词为止出现过的命令（只看开关之前的词：`docker run -p 3306:3306 mysql` 里的 mysql 是镜像名）
#[derive(Default)]
pub(crate) struct SeenTools {
    pub(crate) mysql: bool,
    pub(crate) p_flag: bool,
    pub(crate) docker: bool,
    pub(crate) login: bool,
    pub(crate) redis: bool,
    pub(crate) sqlcmd: bool,
    pub(crate) keygen: bool,
    pub(crate) keytool: bool,
    pub(crate) seven_zip: bool,
}

impl SeenTools {
    pub(crate) fn note(&mut self, name: &str) {
        if name.eq_ignore_ascii_case("mysql")
            || name.eq_ignore_ascii_case("mysqldump")
            || name.eq_ignore_ascii_case("mysqladmin")
            || name.eq_ignore_ascii_case("mariadb")
        {
            self.mysql = true;
        } else if name.eq_ignore_ascii_case("sshpass")
            || name.eq_ignore_ascii_case("mongosh")
            || name.eq_ignore_ascii_case("mongo")
        {
            self.p_flag = true;
        } else if name.eq_ignore_ascii_case("docker") || name.eq_ignore_ascii_case("podman") {
            self.docker = true;
        } else if name.eq_ignore_ascii_case("login") {
            self.login = true;
        } else if name.eq_ignore_ascii_case("redis-cli") {
            self.redis = true;
        } else if name.eq_ignore_ascii_case("sqlcmd") {
            self.sqlcmd = true;
        } else if name.eq_ignore_ascii_case("ssh-keygen") {
            self.keygen = true;
        } else if name.eq_ignore_ascii_case("keytool") {
            self.keytool = true;
        } else if name.eq_ignore_ascii_case("7z") || name.eq_ignore_ascii_case("7za") {
            self.seven_zip = true;
        }
    }
    /// 这个词是不是「下一个词是密码」的开关
    pub(crate) fn takes_password(&self, w: &str) -> bool {
        match w {
            "-p" => self.mysql || self.p_flag || (self.docker && self.login),
            "-a" => self.redis,
            "-P" => self.sqlcmd || self.keygen,
            "-N" => self.keygen,
            "-storepass" | "-keypass" | "-srcstorepass" | "-deststorepass" => self.keytool,
            _ => false,
        }
    }
    /// `-p密码` 连写
    pub(crate) fn attached(&self) -> bool {
        self.mysql || self.seven_zip
    }
}

/// 命令行里的账号密码：`curl -u user:pass` / `--user user:pass`；按同一行的命令识别密码开关
pub(crate) fn flag_spans(s: &Scan, spans: &mut Vec<(usize, usize)>) {
    let n = s.len();
    let mut words: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    let flush = |words: &mut Vec<(usize, usize)>, spans: &mut Vec<(usize, usize)>| {
        let mut seen = SeenTools::default();
        for (k, &(ws, we)) in words.iter().enumerate() {
            let w = &s.text[ws..we];
            let next = words.get(k + 1).copied();
            let takes_password = seen.takes_password(w);
            let attached = seen.attached();
            let cmd_head = w.get(..w.char_indices().nth(24).map_or(w.len(), |(idx, _)| idx)).unwrap_or(w);
            let base = if cmd_head.len() >= 4
                && cmd_head.as_bytes()[cmd_head.len() - 4..].eq_ignore_ascii_case(b".exe")
            {
                &cmd_head[..cmd_head.len() - 4]
            } else {
                cmd_head
            };
            seen.note(base.rsplit(['/', '\\']).next().unwrap_or(base));
            if w == "-u" || w == "--user" {
                if let Some((ns, ne)) = next {
                    if let Some(colon) = s.bytes[ns..ne].iter().position(|&b| b == b':') {
                        if ne > ns + colon + 1 {
                            spans.push((ns + colon + 1, ne));
                        }
                    }
                }
            } else if let Some(rest) = w.strip_prefix("--user=") {
                if let Some(colon) = rest.find(':') {
                    let at = ws + "--user=".len() + colon + 1;
                    if we > at {
                        spans.push((at, we));
                    }
                }
            } else if takes_password {
                if let Some((ns, ne)) = next.filter(|(ns, _)| s.bytes[*ns] != b'-') {
                    let (ns, ne) = strip_quotes(s, ns, ne);
                    if ne > ns {
                        spans.push((ns, ne));
                    }
                }
            } else if attached && w.starts_with("-p") && !w.starts_with("--") && w.len() > 2 {
                spans.push((ws + 2, we));
            }
        }
        words.clear();
    };
    while i < n {
        let b = s.bytes[i];
        if b == b'\n' {
            flush(&mut words, spans);
            i += 1;
            continue;
        }
        if b < 0x80 && (b as char).is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let Some((ch, w)) = s.char_at(i) else { break };
        if ch.is_whitespace() {
            i += w;
            continue;
        }
        let ws = i;
        i += w;
        while i < n {
            let nb = s.bytes[i];
            if nb < 0x80 {
                if (nb as char).is_ascii_whitespace() {
                    break;
                }
                i += 1;
            } else {
                let Some((nch, nw)) = s.char_at(i) else { break };
                if nch.is_whitespace() {
                    break;
                }
                i += nw;
            }
        }
        words.push((ws, i));
    }
    flush(&mut words, spans);
}

/// 私钥块最多遮这么多字（找不到结束行时也只遮到这里）
pub(crate) const PEM_MAX: usize = 8_192;
pub(crate) const CN_LABELS: [&str; 6] = ["密码", "密钥", "秘钥", "令牌", "口令", "私钥"];

/// 其余写法：PEM 私钥块、中文标签 `密码:` / `密钥：` 后的值、PowerShell `ConvertTo-SecureString`
pub(crate) fn misc_spans(s: &Scan, spans: &mut Vec<(usize, usize)>) {
    let n = s.len();
    let mut i = 0;
    while i < n {
        let b = s.bytes[i];
        if b == b'-' && s.starts(i, "-----BEGIN ", false) {
            let header = s.run(i, 128, |c| c != '\n');
            if s.text[i..i + header].contains("PRIVATE KEY") {
                let body = i + header;
                let mut j = body;
                let mut chars_seen = 0usize;
                while j < n && chars_seen < PEM_MAX {
                    if s.bytes[j] == b'-' && s.starts(j, "-----END", false) {
                        break;
                    }
                    let Some((_, w)) = s.char_at(j) else { break };
                    j += w;
                    chars_seen += 1;
                }
                spans.push((body, j));
                i = j.max(i + 1);
                continue;
            }
            i += header.max(1);
            continue;
        }
        if b >= 0x80 {
            if let Some(label) = CN_LABELS.iter().find(|w| s.starts(i, w, false)) {
                let mut j = s.skip_spaces(i + label.len());
                let sep_len = if s.ascii_at(j) == Some(b':') {
                    1
                } else if s.starts(j, "：", false) {
                    '：'.len_utf8()
                } else {
                    0
                };
                if sep_len > 0 {
                    j = s.skip_spaces(j + sep_len);
                    let quote = s.ascii_at(j).filter(|b| is_quote_byte(*b));
                    let vs = j + usize::from(quote.is_some());
                    let mut char_len = 0usize;
                    let byte_len = match quote {
                        Some(q) => s.run(vs, VALUE_MAX, |c| {
                            let ok = c as u32 != q as u32 && c != '\n';
                            if ok {
                                char_len += 1;
                            }
                            ok
                        }),
                        None => s.run(vs, VALUE_MAX, |c| {
                            let ok = value_char(c) && !matches!(c, '，' | '。' | '；' | '、' | '）');
                            if ok {
                                char_len += 1;
                            }
                            ok
                        }),
                    };
                    if char_len >= PASSWORD_MIN && s.bytes[vs..vs + byte_len].iter().any(|c| c.is_ascii_alphanumeric()) {
                        spans.push((vs, vs + byte_len));
                    }
                    i = vs + byte_len;
                    continue;
                }
            }
            let w = s.char_at(i).map_or(1, |(_, w)| w);
            i += w;
            continue;
        }
        if (b == b'c' || b == b'C') && s.starts(i, "convertto-securestring", true) {
            let mut j = s.skip_spaces(i + 22);
            if s.starts(j, "-string", true) {
                j = s.skip_spaces(j + 7);
            }
            if let Some(q) = s.ascii_at(j).filter(|b| is_quote_byte(*b)) {
                let vs = j + 1;
                let ve = vs + s.run(vs, VALUE_MAX, |c| c as u32 != q as u32 && c != '\n');
                if ve > vs {
                    spans.push((vs, ve));
                }
                i = ve.max(i + 1);
                continue;
            }
            i += 22;
            continue;
        }
        i += 1;
    }
}

/// 去掉词两端的配对引号（`-p 'pw'` → `pw`）
pub(crate) fn strip_quotes(s: &Scan, ws: usize, we: usize) -> (usize, usize) {
    match (s.ascii_at(ws), we.checked_sub(1).and_then(|e| s.ascii_at(e))) {
        (Some(a), Some(b)) if we - ws >= 2 && is_quote_byte(a) && a == b => (ws + 1, we - 1),
        _ => (ws, we),
    }
}

/// 遮蔽会话来源文字里的凭证
pub fn redact(text: &str) -> String {
    let scan = Scan::new(text);
    let mut spans: Vec<(usize, usize)> = Vec::new();
    kv_spans(&scan, &mut spans);
    token_spans(&scan, &mut spans);
    long_spans(&scan, &mut spans);
    url_spans(&scan, &mut spans);
    flag_spans(&scan, &mut spans);
    misc_spans(&scan, &mut spans);
    spans.extend(crate::infra::redact::card_and_idcard_spans(text));
    spans.retain(|&(a, b)| b > a && !crate::infra::redact::allowed_value(&text[a..b]));
    if spans.is_empty() {
        return text.to_string();
    }
    spans.sort_unstable();
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for (a, b) in spans {
        if b <= cursor {
            continue;
        }
        let a = a.max(cursor);
        out.push_str(&text[cursor..a]);
        if !out.ends_with(MASK) || a > cursor {
            out.push_str(MASK);
        }
        cursor = b;
    }
    out.push_str(&text[cursor..]);
    out
}
