//! HMAC-SHA256 持久化密钥与进程内占位符/保形/已知值映射表。
//!
//! - 32 字节密钥持久化在 `<data_dir>/redact.key`，跨重启同一原值占位符稳定；
//! - 原值映射表只在进程内存，绝不落盘；上限 `MAX_VALUES`（200,000），超限淘汰一半并重建索引；
//! - `sent_known` 双代冻结表保护 Prompt Cache 前缀，防止新学到的秘密回溯改写历史消息。

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock};

use regex::{RegexSet, RegexSetBuilder};
use sha2::{Digest, Sha256};

use super::records::Hit;
use super::shape::{is_shape_eligible_kind, shaped_for};

pub(crate) const MAX_VALUES: usize = 200_000;
pub(crate) const SENT_GEN_LIMIT: usize = 65_536;
pub(crate) const MIN_KNOWN_LEN: usize = 8;
pub(crate) const BLOCK_CACHE_MIN_BYTES: usize = 512;
pub(crate) const BLOCK_LRU_CAP: usize = 2048;

const BASE32_LOWER: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

static SECRET_KEY: LazyLock<RwLock<[u8; 32]>> = LazyLock::new(|| RwLock::new(random_key()));
static SECRET_KEY_GEN: AtomicU64 = AtomicU64::new(1);

fn random_key() -> [u8; 32] {
    let mut key = [0u8; 32];
    #[cfg(windows)]
    {
        use windows_sys::Win32::Security::Cryptography::{
            BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        };
        let status = unsafe {
            BCryptGenRandom(
                std::ptr::null_mut(),
                key.as_mut_ptr(),
                key.len() as u32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        if status >= 0 {
            return key;
        }
    }
    #[cfg(unix)]
    {
        use std::io::Read as _;
        if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
            if f.read_exact(&mut key).is_ok() {
                return key;
            }
        }
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let digest = Sha256::digest(format!("jolu-redact-{nanos}-{}", std::process::id()).as_bytes());
    key.copy_from_slice(&digest);
    key
}

/// 启动时加载或创建 `<data_dir>/redact.key`（32 字节原始密钥）。
pub(crate) fn init_key(data_dir: &Path) {
    let path = data_dir.join("redact.key");
    if let Ok(bytes) = std::fs::read(&path) {
        if bytes.len() == 32 {
            let mut key = [0u8; 32];
            key.copy_from_slice(&bytes);
            if let Ok(mut guard) = SECRET_KEY.write() {
                *guard = key;
            }
            SECRET_KEY_GEN.fetch_add(1, Ordering::AcqRel);
            return;
        }
    }
    let key = random_key();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&path, key);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    if let Ok(mut guard) = SECRET_KEY.write() {
        *guard = key;
    }
    SECRET_KEY_GEN.fetch_add(1, Ordering::AcqRel);
}

pub(crate) fn current_key() -> [u8; 32] {
    SECRET_KEY.read().map(|g| *g).unwrap_or_else(|_| random_key())
}

/// RFC 2104 HMAC-SHA256（无额外依赖）。
pub(crate) fn hmac_sha256(key: &[u8; 32], parts: &[&[u8]]) -> [u8; 32] {
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..32 {
        ipad[i] ^= key[i];
        opad[i] ^= key[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    for p in parts {
        inner.update(p);
    }
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    let mut out = [0u8; 32];
    out.copy_from_slice(&outer.finalize());
    out
}

/// 取 5 字节（40 bits）编码为 8 位小写 RFC 4648 Base32（与 magpie `tag()` 同格式）。
pub(crate) fn base32_lower_8(bytes: &[u8]) -> String {
    let v: u64 = ((bytes[0] as u64) << 32)
        | ((bytes[1] as u64) << 24)
        | ((bytes[2] as u64) << 16)
        | ((bytes[3] as u64) << 8)
        | (bytes[4] as u64);
    let mut out = String::with_capacity(8);
    for shift in (0..8).rev() {
        let idx = ((v >> (shift * 5)) & 0x1f) as usize;
        out.push(BASE32_LOWER[idx] as char);
    }
    out
}

/// 计算标准占位符 `{{<KIND>_<8位小写base32>}}`（不写内存表）。
pub(crate) fn tag_with_key(key: &[u8; 32], kind: &str, value: &str) -> String {
    let mac = hmac_sha256(key, &[kind.as_bytes(), b"\x00", value.as_bytes()]);
    let hash = base32_lower_8(&mac[..5]);
    format!("{{{{{kind}_{hash}}}}}")
}

#[derive(Clone, Debug)]
pub(crate) struct KnownEntry {
    pub kind: String,
    pub placeholder: String,
}

/// 已脱敏已知字面量的预编译单次多模式匹配器（`known_gen` 脏标记失效重建）。
pub(crate) struct KnownMatcher {
    pub set: Option<RegexSet>,
    pub entries: Vec<(String, String, bool)>,
}

#[derive(Default)]
pub(crate) struct StoreInner {
    /// 占位符或保形假值 -> 原值
    pub values: HashMap<String, String>,
    /// 已生成的保形假值 -> 原值（用于高效扫描还原与防二次脱敏）
    pub shapes: HashMap<String, String>,
    /// 本进程生成过的占位符种类集合（供 SSE `word_tail` 识别无花括号截断）
    pub kinds: HashSet<String>,
    /// 原值（长度 >= MIN_KNOWN_LEN 且非 TERM）-> (kind, 占位符)
    pub known: HashMap<String, KnownEntry>,
    pub known_matcher: Option<Arc<KnownMatcher>>,
    pub known_dirty: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct BlockCacheKey {
    pub config_gen: u64,
    pub key_gen: u64,
    pub text_hash: [u8; 32],
    pub len: usize,
    pub escaped: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct CachedBlock {
    pub masked_text: Option<String>,
    pub hits: Vec<Hit>,
    pub masked: usize,
    pub warned: usize,
    pub blocked: Vec<String>,
    pub seen: Vec<(String, String)>,
}

/// 基于访问时间戳的有界 LRU 缓存（供 `freeze == true` 且 >= 512 B 历史块复用脱敏文本与命中摘要）。
#[derive(Default)]
struct BlockLru {
    map: HashMap<BlockCacheKey, (u64, CachedBlock)>,
    order: VecDeque<(BlockCacheKey, u64)>,
    next_stamp: u64,
}

impl BlockLru {
    fn compact(&mut self) {
        let mut live: Vec<(u64, BlockCacheKey)> = self
            .map
            .iter()
            .map(|(k, (s, _))| (*s, k.clone()))
            .collect();
        live.sort_unstable_by_key(|(s, _)| *s);
        self.order.clear();
        for (s, k) in live {
            self.order.push_back((k, s));
        }
    }

    fn get(&mut self, key: &BlockCacheKey) -> Option<CachedBlock> {
        let (out, stamp) = {
            let (stamp, val) = self.map.get_mut(key)?;
            self.next_stamp = self.next_stamp.wrapping_add(1);
            *stamp = self.next_stamp;
            (val.clone(), *stamp)
        };
        self.order.push_back((key.clone(), stamp));
        if self.order.len() > BLOCK_LRU_CAP * 4 {
            self.compact();
        }
        Some(out)
    }

    fn put(&mut self, key: BlockCacheKey, val: CachedBlock) {
        if !self.map.contains_key(&key) {
            while self.map.len() >= BLOCK_LRU_CAP {
                let Some((old_key, old_stamp)) = self.order.pop_front() else {
                    break;
                };
                if self.map.get(&old_key).is_some_and(|(s, _)| *s == old_stamp) {
                    self.map.remove(&old_key);
                }
            }
        }
        self.next_stamp = self.next_stamp.wrapping_add(1);
        let stamp = self.next_stamp;
        self.order.push_back((key.clone(), stamp));
        self.map.insert(key, (stamp, val));
        if self.order.len() > BLOCK_LRU_CAP * 4 {
            self.compact();
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.map.len()
    }
}

/// Prompt Cache 冻结表：记录某段文本首次发送时命中的 `known` 区间（仅存区间与种类，不存原值）。
#[derive(Default)]
struct SentKnown {
    cur: HashMap<[u8; 32], Vec<(usize, usize, String)>>,
    old: HashMap<[u8; 32], Vec<(usize, usize, String)>>,
}

impl SentKnown {
    fn get(&mut self, hash: &[u8; 32]) -> Option<Vec<(usize, usize, String)>> {
        if let Some(spans) = self.cur.get(hash) {
            return Some(spans.clone());
        }
        if let Some(spans) = self.old.remove(hash) {
            self.insert(*hash, spans.clone());
            return Some(spans);
        }
        None
    }

    fn insert(&mut self, hash: [u8; 32], spans: Vec<(usize, usize, String)>) {
        if self.cur.len() >= SENT_GEN_LIMIT {
            self.old = std::mem::take(&mut self.cur);
        }
        self.cur.insert(hash, spans);
    }
}

pub(crate) struct MaskStore {
    key: Option<[u8; 32]>,
    local_key_gen: AtomicU64,
    pub(crate) inner: Mutex<StoreInner>,
    sent_known: Mutex<SentKnown>,
    block_cache: Mutex<BlockLru>,
}

impl MaskStore {
    pub(crate) fn new() -> Self {
        Self {
            key: None,
            local_key_gen: AtomicU64::new(1),
            inner: Mutex::new(StoreInner::default()),
            sent_known: Mutex::new(SentKnown::default()),
            block_cache: Mutex::new(BlockLru::default()),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_key(key: [u8; 32]) -> Self {
        Self {
            key: Some(key),
            local_key_gen: AtomicU64::new(1),
            inner: Mutex::new(StoreInner::default()),
            sent_known: Mutex::new(SentKnown::default()),
            block_cache: Mutex::new(BlockLru::default()),
        }
    }

    pub(crate) fn key_gen(&self) -> u64 {
        let global = if self.key.is_some() {
            0
        } else {
            SECRET_KEY_GEN.load(Ordering::Acquire)
        };
        let fixed = self
            .key
            .as_ref()
            .map(|k| u64::from_le_bytes([k[0], k[1], k[2], k[3], k[4], k[5], k[6], k[7]]))
            .unwrap_or(0);
        (global << 32) ^ fixed ^ self.local_key_gen.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(crate) fn bump_key_gen(&self) {
        self.local_key_gen.fetch_add(1, Ordering::AcqRel);
    }

    #[cfg(test)]
    pub(crate) fn block_cache_len(&self) -> usize {
        self.block_cache.lock().map(|g| g.len()).unwrap_or(0)
    }

    pub(crate) fn get_cached_block(&self, key: &BlockCacheKey) -> Option<CachedBlock> {
        self.block_cache.lock().ok()?.get(key)
    }

    pub(crate) fn put_cached_block(&self, key: BlockCacheKey, val: CachedBlock) {
        if let Ok(mut guard) = self.block_cache.lock() {
            guard.put(key, val);
        }
    }

    pub(crate) fn key(&self) -> [u8; 32] {
        self.key.unwrap_or_else(current_key)
    }

    pub(crate) fn available(&self) -> bool {
        !self.inner.is_poisoned()
    }

    pub(crate) fn hit_count(&self) -> usize {
        self.inner
            .lock()
            .map(|g| g.values.len())
            .unwrap_or_else(|p| p.into_inner().values.len())
    }

    /// 预览专用：只生成占位符/保形假值，绝不写内存表。
    pub(crate) fn preview_token(&self, kind: &str, value: &str, shape: bool) -> String {
        let key = self.key();
        if shape && is_shape_eligible_kind(kind) {
            if let Some(fake) = shaped_for(&key, kind, value) {
                return fake;
            }
        }
        tag_with_key(&key, kind, value)
    }

    /// 登记并返回占位符或保形假值；表锁被毒化返回 `Err(())`（调用方必须 503 拒发）。
    pub(crate) fn register(&self, kind: &str, value: &str, shape: bool) -> Result<String, ()> {
        let key = self.key();
        let mut inner = self.inner.lock().map_err(|_| ())?;
        if inner.values.len() >= MAX_VALUES {
            evict_half(&mut inner);
            self.local_key_gen.fetch_add(1, Ordering::AcqRel);
        }
        let token = if shape && is_shape_eligible_kind(kind) {
            match shaped_for(&key, kind, value) {
                Some(fake) => match inner.values.get(&fake) {
                    Some(existing) if existing != value => tag_with_key(&key, kind, value),
                    _ => {
                        inner.shapes.entry(fake.clone()).or_insert_with(|| value.to_string());
                        fake
                    }
                },
                None => tag_with_key(&key, kind, value),
            }
        } else {
            tag_with_key(&key, kind, value)
        };

        inner.values.entry(token.clone()).or_insert_with(|| value.to_string());
        inner.kinds.insert(kind.to_string());
        if kind != "TERM" && value.len() >= MIN_KNOWN_LEN {
            if insert_known(&mut inner.known, value, kind, &token) {
                inner.known_dirty = true;
            }
        }
        Ok(token)
    }

    pub(crate) fn lookup(&self, token: &str) -> Option<String> {
        let guard = match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.values.get(token).cloned()
    }

    pub(crate) fn has_shapes(&self) -> bool {
        let guard = match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        !guard.shapes.is_empty()
    }

    pub(crate) fn snapshot_shapes(&self) -> Vec<(String, String)> {
        let guard = match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let mut list: Vec<(String, String)> = guard
            .shapes
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        // 长假值优先，避免短前缀抢先替换
        list.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
        list
    }

    pub(crate) fn snapshot_kinds(&self) -> Vec<String> {
        let guard = match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.kinds.iter().cloned().collect()
    }

    pub(crate) fn known_matcher(&self) -> Option<Arc<KnownMatcher>> {
        let mut guard = match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if guard.known.is_empty() {
            return None;
        }
        if !guard.known_dirty {
            if let Some(cached) = guard.known_matcher.as_ref() {
                return Some(Arc::clone(cached));
            }
        }
        let entries: Vec<(String, String, bool)> = guard
            .known
            .iter()
            .map(|(val, entry)| {
                let personal = super::config::is_personal_kind(&entry.kind);
                (val.clone(), entry.kind.clone(), personal)
            })
            .collect();
        let set = if entries.is_empty() {
            None
        } else {
            let escaped: Vec<String> = entries.iter().map(|(val, _, _)| regex::escape(val)).collect();
            RegexSetBuilder::new(&escaped)
                .size_limit(8 * 1024 * 1024)
                .build()
                .ok()
        };
        let matcher = Arc::new(KnownMatcher { set, entries });
        guard.known_matcher = Some(Arc::clone(&matcher));
        guard.known_dirty = false;
        Some(matcher)
    }

    pub(crate) fn get_sent_known(&self, hash: &[u8; 32]) -> Option<Vec<(usize, usize, String)>> {
        self.sent_known.lock().ok()?.get(hash)
    }

    pub(crate) fn put_sent_known(&self, hash: [u8; 32], spans: Vec<(usize, usize, String)>) {
        if let Ok(mut guard) = self.sent_known.lock() {
            guard.insert(hash, spans);
        }
    }
}

fn insert_known(known: &mut HashMap<String, KnownEntry>, value: &str, kind: &str, token: &str) -> bool {
    match known.get(value) {
        Some(existing) if existing.placeholder.as_str() <= token => false,
        _ => {
            known.insert(
                value.to_string(),
                KnownEntry { kind: kind.to_string(), placeholder: token.to_string() },
            );
            true
        }
    }
}

/// 淘汰一半条目并重建 `known` 索引（与 magpie `makeRoom` + `reindexKnown` 一致）。
fn evict_half(inner: &mut StoreInner) {
    let drop_count = MAX_VALUES / 2;
    let to_drop: Vec<String> = inner.values.keys().take(drop_count).cloned().collect();
    for key in to_drop {
        inner.values.remove(&key);
        inner.shapes.remove(&key);
    }
    inner.known.clear();
    let pairs: Vec<(String, String)> = inner
        .values
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    for (token, original) in pairs {
        if original.len() < MIN_KNOWN_LEN {
            continue;
        }
        let Some(kind) = kind_from_token(&token) else { continue };
        if kind != "TERM" {
            insert_known(&mut inner.known, &original, kind, &token);
        }
    }
    inner.known_dirty = true;
}

fn kind_from_token(token: &str) -> Option<&str> {
    let body = token.strip_prefix("{{")?.strip_suffix("}}")?;
    let (kind, _) = body.rsplit_once('_')?;
    (!kind.is_empty()).then_some(kind)
}
