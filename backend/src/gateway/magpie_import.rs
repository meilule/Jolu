//! Magpie 账号迁入解析（第一期：API Key / 中转站 / 多 Key + 便携目录 + `.magpie-backup` 口令解密）。
//!
//! 纪律：
//! - **只读原文**：不改写 Magpie 的 `providers.json`、`logins.json`、`plugin-auth.json` 或备份文件；
//! - **键不出后端**：扫描仅向前端返回脱敏掩码与后端引用；手动选择的目录或解密后的备份草稿
//!   暂存于后端内存短生命周期会话表（TTL 10 分钟），`apply` 时在后端按引用取回落库；
//! - **诚实边界**：订阅号、社区插件号、Bedrock SigV4 / Vertex 无 Key 等暂不支持直接迁移的条目
//!   记入 `skipped` 列表如实告知用户，不硬塞不可用凭证。

use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::HashMap,
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use super::import_sources::{points_at_local_gateway, Draft};

const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
const STAGE_TTL: Duration = Duration::from_secs(600);
const MAX_STAGED_SESSIONS: usize = 8;

#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct SkippedItem {
    pub source: &'static str,
    pub name: String,
    pub reason: String,
}

pub(crate) struct MagpieScan {
    pub drafts: Vec<Draft>,
    pub sub_drafts: Vec<super::magpie_subscriptions::SubDraft>,
    pub skipped: Vec<SkippedItem>,
    pub needs_passphrase: bool,
    pub from_label: String,
}

struct StagedSession {
    created: Instant,
    drafts: Vec<Draft>,
    sub_drafts: Vec<super::magpie_subscriptions::SubDraft>,
}

static STAGED: LazyLock<Mutex<HashMap<String, StagedSession>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Magpie 安装版默认配置目录（对照 `yetone/magpie` `internal/appdir/appdir.go::installed`）：
/// 优先 `$XDG_CONFIG_HOME/magpie`，否则 `<home>/.config/magpie`（Windows 同样位于用户目录下）。
pub(crate) fn default_config_dir() -> Option<PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        let s = xdg.to_string_lossy();
        let trimmed = s.trim();
        if !trimmed.is_empty()
            && (Path::new(trimmed).is_absolute()
                || (cfg!(windows) && (trimmed.starts_with('\\') || trimmed.starts_with('/'))))
        {
            return Some(PathBuf::from(trimmed).join("magpie"));
        }
    }
    crate::creds::home().map(|h| h.join(".config").join("magpie"))
}

fn strip_utf8_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes)
}

fn read_limited(path: &Path) -> Result<Vec<u8>, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("无法读取 {}：{e}", path.display()))?;
    if meta.len() > MAX_FILE_BYTES {
        return Err("文件超过 16 MB 上限，拒绝读取".into());
    }
    std::fs::read(path).map_err(|e| format!("无法读取 {}：{e}", path.display()))
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn new_stage_id() -> Result<String, String> {
    let mut buf = [0u8; 16];
    getrandom::getrandom(&mut buf).map_err(|e| format!("生成导入会话标识失败：{e}"))?;
    Ok(hex_lower(&buf))
}

/// 将手动选择的目录或解密后的备份草稿（含二期订阅草稿）暂存在后端内存，改写为一次性引用。
pub(crate) fn stage_scan(scan: &mut MagpieScan) -> Result<(), String> {
    if scan.drafts.is_empty() && scan.sub_drafts.is_empty() {
        return Ok(());
    }
    let sid = new_stage_id()?;
    for (idx, d) in scan.drafts.iter_mut().enumerate() {
        d.reference = format!("magpie-staged:{sid}:{idx}");
    }
    for (idx, d) in scan.sub_drafts.iter_mut().enumerate() {
        d.reference = format!("magpie-sub-staged:{sid}:{idx}");
    }
    let mut guard = STAGED.lock().map_err(|_| "导入暂存区锁定失败".to_string())?;
    let now = Instant::now();
    guard.retain(|_, session| now.duration_since(session.created) < STAGE_TTL);
    while guard.len() >= MAX_STAGED_SESSIONS {
        if let Some(oldest_key) = guard
            .iter()
            .min_by_key(|(_, s)| s.created)
            .map(|(k, _)| k.clone())
        {
            guard.remove(&oldest_key);
        } else {
            break;
        }
    }
    guard.insert(
        sid,
        StagedSession {
            created: now,
            drafts: scan.drafts.clone(),
            sub_drafts: scan.sub_drafts.clone(),
        },
    );
    Ok(())
}

fn read_staged_session<T: Clone>(
    reference: &str,
    prefix: &str,
    pick: impl FnOnce(&StagedSession, usize) -> Option<T>,
) -> Option<T> {
    let rest = reference.strip_prefix(prefix)?;
    let (sid, idx_str) = rest.split_once(':')?;
    let idx: usize = idx_str.parse().ok()?;
    let mut guard = STAGED.lock().ok()?;
    let now = Instant::now();
    guard.retain(|_, session| now.duration_since(session.created) < STAGE_TTL);
    pick(guard.get(sid)?, idx)
}

pub(crate) fn read_staged_one(reference: &str) -> Option<Draft> {
    read_staged_session(reference, "magpie-staged:", |s, idx| s.drafts.get(idx).cloned())
}

pub(crate) fn read_staged_sub_one(
    reference: &str,
) -> Option<super::magpie_subscriptions::SubDraft> {
    read_staged_session(reference, "magpie-sub-staged:", |s, idx| {
        s.sub_drafts.get(idx).cloned()
    })
}

/// 扫描本机默认 `~/.config/magpie` 目录（供默认「从本机导入」自动汇总）。
pub(crate) fn scan_default() -> Result<MagpieScan, String> {
    let Some(dir) = default_config_dir() else {
        return Err("无法定位用户目录".into());
    };
    if !dir.is_dir() {
        return Err("本机没有 Magpie 默认配置（~/.config/magpie）".into());
    }
    scan_dir(&dir, "magpie:default", "Magpie")
}

fn dir_has_magpie_files(dir: &Path) -> bool {
    dir.join("providers.json").is_file()
        || dir.join("logins.json").is_file()
        || dir.join("plugin-auth.json").is_file()
}

/// 扫描用户手动选择的 Magpie 目录（兼容便携版根目录下 `data/`）或 `.magpie-backup` / `providers.json` 文件。
pub(crate) fn scan_custom(path: &Path, passphrase: Option<&str>) -> Result<MagpieScan, String> {
    if path.is_dir() {
        let resolved = if dir_has_magpie_files(path) {
            path.to_path_buf()
        } else if dir_has_magpie_files(&path.join("data")) {
            path.join("data")
        } else {
            return Err("所选目录中未找到 Magpie 配置文件（providers.json / logins.json / plugin-auth.json）".into());
        };
        let label = format!("Magpie 目录（{}）", resolved.display());
        let mut scan = scan_dir(&resolved, "magpie:custom", &label)?;
        stage_scan(&mut scan)?;
        return Ok(scan);
    }

    if !path.is_file() {
        return Err("所选路径不存在".into());
    }
    let bytes = read_limited(path)?;
    let trimmed = strip_utf8_bom(&bytes);
    let label = format!(
        "Magpie 文件（{}）",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("backup")
    );

    if looks_like_backup_envelope(trimmed) {
        let pass = passphrase.unwrap_or("").trim();
        if pass.is_empty() {
            return Ok(MagpieScan {
                drafts: Vec::new(),
                sub_drafts: Vec::new(),
                skipped: Vec::new(),
                needs_passphrase: true,
                from_label: label,
            });
        }
        let plain = decrypt_backup(trimmed, pass)?;
        let value: Value =
            serde_json::from_slice(&plain).map_err(|e| format!("Magpie 备份内容解析失败：{e}"))?;
        let mut scan = parse_bundle_value(&value, "magpie:backup", &label)?;
        stage_scan(&mut scan)?;
        return Ok(scan);
    }

    let value: Value = serde_json::from_slice(trimmed).map_err(|_| {
        "文件不是明文 providers.json 也不是有效的 .magpie-backup 备份；若启用了本地加密请改用备份导出".to_string()
    })?;
    let mut scan = parse_providers_value(&value, "magpie:file", &label)?;
    stage_scan(&mut scan)?;
    Ok(scan)
}

fn scan_dir(dir: &Path, ref_prefix: &str, from_label: &str) -> Result<MagpieScan, String> {
    let providers_path = dir.join("providers.json");
    let mut scan = if providers_path.is_file() {
        let bytes = read_limited(&providers_path)?;
        let trimmed = strip_utf8_bom(&bytes);
        let value: Value = serde_json::from_slice(trimmed).map_err(|_| {
            "Magpie providers.json 无法按明文 JSON 解析（如已启用加密落盘，请改用 .magpie-backup 导入）".to_string()
        })?;
        parse_providers_value(&value, ref_prefix, from_label)?
    } else {
        MagpieScan {
            drafts: Vec::new(),
            sub_drafts: Vec::new(),
            skipped: Vec::new(),
            needs_passphrase: false,
            from_label: from_label.to_string(),
        }
    };

    let sub_prefix = if ref_prefix == "magpie:default" {
        "magpie-sub:default"
    } else {
        "magpie-sub:custom"
    };
    collect_dir_signins(
        dir,
        sub_prefix,
        from_label,
        &mut scan.sub_drafts,
        &mut scan.skipped,
    );
    if scan.drafts.is_empty() && scan.sub_drafts.is_empty() && scan.skipped.is_empty() {
        return Err("Magpie 目录中没有可导入的供应商或订阅账号".into());
    }
    Ok(scan)
}

// ── .magpie-backup 解密（PBKDF2-HMAC-SHA256 + AES-256-GCM，对照 internal/backup/backup.go） ──

#[derive(Deserialize)]
struct BackupEnvelope {
    format: String,
    version: u32,
    kdf: String,
    iterations: u32,
    salt: String,
    nonce: String,
    data: String,
}

fn looks_like_backup_envelope(bytes: &[u8]) -> bool {
    let Ok(val) = serde_json::from_slice::<Value>(bytes) else {
        return false;
    };
    val.get("format").and_then(Value::as_str) == Some("magpie-backup")
}

pub(crate) fn decrypt_backup(bytes: &[u8], passphrase: &str) -> Result<Vec<u8>, String> {
    let env: BackupEnvelope =
        serde_json::from_slice(bytes).map_err(|_| "不是有效的 Magpie 备份文件".to_string())?;
    if env.format != "magpie-backup" {
        return Err("不是有效的 Magpie 备份文件".into());
    }
    if env.version != 1 || env.kdf != "pbkdf2-sha256" {
        return Err("该备份由更高版本 Magpie 生成，暂不支持解密".into());
    }
    if !(100_000..=10_000_000).contains(&env.iterations) {
        return Err("备份文件的密钥派生参数异常".into());
    }
    let salt = STANDARD
        .decode(env.salt.trim())
        .map_err(|_| "备份文件 salt 解码失败".to_string())?;
    let nonce_bytes = STANDARD
        .decode(env.nonce.trim())
        .map_err(|_| "备份文件 nonce 解码失败".to_string())?;
    let ciphertext = STANDARD
        .decode(env.data.trim())
        .map_err(|_| "备份文件密文解码失败".to_string())?;
    if salt.len() < 16 || nonce_bytes.len() != 12 {
        return Err("备份文件加密头长度无效".into());
    }

    let mut key = [0u8; 32];
    let iters = NonZeroU32::new(env.iterations).ok_or("无效迭代次数")?;
    ring::pbkdf2::derive(
        ring::pbkdf2::PBKDF2_HMAC_SHA256,
        iters,
        &salt,
        passphrase.as_bytes(),
        &mut key,
    );

    let aad = format!(
        "{}/{}/{}/{}/{}",
        env.format,
        env.version,
        env.kdf,
        env.iterations,
        hex_lower(&salt)
    );
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| "初始化解密器失败".to_string())?;
    let nonce = Nonce::from_slice(&nonce_bytes);
    cipher
        .decrypt(
            nonce,
            Payload {
                msg: &ciphertext,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| "备份口令错误，或备份文件已被损坏".to_string())
}

// ── providers.json / Bundle 解析 ──

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct MagpieProvider {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    preset: String,
    #[serde(default)]
    key: String,
    #[serde(default)]
    key_name: String,
    #[serde(default)]
    key_protocol: String,
    #[serde(default)]
    key_plan: String,
    #[serde(default)]
    keys: Vec<MagpieKeyAccount>,
    #[serde(default)]
    chat: String,
    #[serde(default)]
    responses: String,
    #[serde(default)]
    anthropic: String,
    #[serde(default, rename = "baseAPI")]
    base_api: String,
    #[serde(default)]
    hidden: bool,
    #[serde(default, rename = "accessKeyID")]
    access_key_id: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct MagpieKeyAccount {
    #[serde(default)]
    name: String,
    #[serde(default)]
    key: String,
    #[serde(default)]
    off: bool,
    #[serde(default)]
    protocol: String,
    #[serde(default)]
    plan: String,
}

fn parse_bundle_value(value: &Value, ref_prefix: &str, from_label: &str) -> Result<MagpieScan, String> {
    let mut scan = if value.get("providers").and_then(Value::as_array).is_some() {
        parse_providers_value(value, ref_prefix, from_label)?
    } else {
        MagpieScan {
            drafts: Vec::new(),
            sub_drafts: Vec::new(),
            skipped: Vec::new(),
            needs_passphrase: false,
            from_label: from_label.to_string(),
        }
    };
    let sub_prefix = "magpie-sub:backup";
    if let Some(logins) = value.get("logins").and_then(Value::as_array) {
        super::magpie_subscriptions::parse_logins_value(
            logins,
            sub_prefix,
            from_label,
            &mut scan.sub_drafts,
            &mut scan.skipped,
        );
    }
    if let Some(obj) = value.get("pluginAuth").and_then(Value::as_object) {
        super::magpie_subscriptions::parse_plugin_auth_value(
            obj,
            sub_prefix,
            from_label,
            &mut scan.sub_drafts,
            &mut scan.skipped,
        );
    }
    let has_keys_flag = value.get("keys").and_then(Value::as_bool).unwrap_or(true);
    let prov_keys_flag = value.get("providersKeys").and_then(Value::as_bool);
    if scan.drafts.is_empty() && scan.sub_drafts.is_empty() && (prov_keys_flag == Some(false) || !has_keys_flag) {
        return Err("该 Magpie 备份未包含 API 密钥或订阅令牌（导出时排除了密钥）".into());
    }
    Ok(scan)
}

fn parse_providers_value(value: &Value, ref_prefix: &str, from_label: &str) -> Result<MagpieScan, String> {
    let raw_list = value
        .get("providers")
        .and_then(Value::as_array)
        .ok_or("文件缺少 providers 列表")?;

    let mut drafts = Vec::new();
    let mut skipped = Vec::new();

    for (p_idx, item) in raw_list.iter().enumerate() {
        let Ok(prov) = serde_json::from_value::<MagpieProvider>(item.clone()) else {
            continue;
        };
        if prov.hidden {
            continue;
        }
        let base_label = non_empty(&prov.name)
            .or_else(|| non_empty(&prov.id))
            .unwrap_or("Magpie 供应商");
        let prov_id = non_empty(&prov.id).unwrap_or("provider");

        if matches!(prov.preset.as_str(), "bedrock" | "bedrock-mantle" | "vertex")
            && non_empty(&prov.key).is_none()
            && prov.keys.iter().all(|k| non_empty(&k.key).is_none())
        {
            skipped.push(SkippedItem {
                source: "magpie",
                name: base_label.to_string(),
                reason: if !prov.access_key_id.trim().is_empty() {
                    "使用 AWS SigV4 / 云端无 Key 鉴权，暂不支持直接迁移".into()
                } else {
                    "未配置可用 API Key，已跳过".into()
                },
            });
            continue;
        }

        // 收集该供应商下的主 Key + 附加 Keys
        let mut key_entries: Vec<(String, String, String, String, bool)> = Vec::new();
        if let Some(primary) = non_empty(&prov.key) {
            key_entries.push((
                prov.key_name.trim().to_string(),
                primary.to_string(),
                prov.key_protocol.trim().to_string(),
                prov.key_plan.trim().to_string(),
                false,
            ));
        }
        for extra in &prov.keys {
            if let Some(k) = non_empty(&extra.key) {
                key_entries.push((
                    extra.name.trim().to_string(),
                    k.to_string(),
                    extra.protocol.trim().to_string(),
                    extra.plan.trim().to_string(),
                    extra.off,
                ));
            }
        }
        if key_entries.is_empty() {
            continue;
        }

        let multi = key_entries.len() > 1;
        for (k_idx, (k_name, k_secret, k_proto, k_plan, is_off)) in key_entries.into_iter().enumerate() {
            let Some((base_url, protocol)) = resolve_endpoint(&prov, &k_proto, &k_plan) else {
                skipped.push(SkippedItem {
                    source: "magpie",
                    name: format_draft_name(base_label, &k_name, k_idx, multi, is_off),
                    reason: "缺少兼容的 OpenAI / Anthropic 接口地址，无法自动迁移".into(),
                });
                continue;
            };
            if points_at_local_gateway(&base_url) {
                continue;
            }
            let name = format_draft_name(base_label, &k_name, k_idx, multi, is_off);
            let reference = format!("{ref_prefix}:{prov_id}:{p_idx}:{k_idx}");
            drafts.push(Draft {
                reference,
                from: from_label.to_string(),
                source: "magpie",
                name,
                base_url,
                key: k_secret,
                protocol,
            });
        }
    }

    Ok(MagpieScan {
        drafts,
        sub_drafts: Vec::new(),
        skipped,
        needs_passphrase: false,
        from_label: from_label.to_string(),
    })
}

fn non_empty(s: &str) -> Option<&str> {
    let trimmed = s.trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

fn format_draft_name(base: &str, key_name: &str, idx: usize, multi: bool, off: bool) -> String {
    let mut name = if !key_name.is_empty() && !key_name.eq_ignore_ascii_case(base) {
        format!("{base} · {key_name}")
    } else if multi {
        format!("{base} · Key {}", idx + 1)
    } else {
        base.to_string()
    };
    if off {
        name.push_str("（已停用）");
    }
    name
}

fn resolve_endpoint(prov: &MagpieProvider, key_proto: &str, key_plan: &str) -> Option<(String, &'static str)> {
    let (preset_chat, preset_anthropic) = preset_urls(prov.preset.trim(), key_plan.trim());
    let chat = if !key_plan.trim().is_empty() && preset_chat.is_some() {
        preset_chat
    } else {
        non_empty(&prov.chat)
            .or_else(|| non_empty(&prov.responses))
            .or(preset_chat)
    };
    let anthropic = if !key_plan.trim().is_empty() && preset_anthropic.is_some() {
        preset_anthropic
    } else {
        non_empty(&prov.anthropic).or(preset_anthropic)
    };

    let prefer_anthropic = key_proto.eq_ignore_ascii_case("anthropic")
        || (key_proto.is_empty() && prov.base_api.eq_ignore_ascii_case("anthropic"));

    if prefer_anthropic {
        if let Some(url) = anthropic {
            return Some((url.to_string(), "anthropic"));
        }
    }
    if key_proto.eq_ignore_ascii_case("chat") || key_proto.eq_ignore_ascii_case("responses") {
        if let Some(url) = chat {
            return Some((url.to_string(), "openai"));
        }
    }
    if let Some(url) = chat {
        return Some((url.to_string(), "openai"));
    }
    anthropic.map(|url| (url.to_string(), "anthropic"))
}

/// 常见 Magpie 预设对应的默认 OpenAI / Anthropic 端点（对照 `yetone/magpie` `internal/provider/presets.go`）。
fn preset_urls(preset: &str, plan: &str) -> (Option<&'static str>, Option<&'static str>) {
    match (preset, plan) {
        ("anthropic", _) => (None, Some("https://api.anthropic.com")),
        ("openai", _) => (Some("https://api.openai.com/v1"), None),
        ("google", _) => (Some("https://generativelanguage.googleapis.com/v1beta/openai"), None),
        ("deepseek", _) => (Some("https://api.deepseek.com/v1"), Some("https://api.deepseek.com/anthropic")),
        ("xai", _) => (Some("https://api.x.ai/v1"), Some("https://api.x.ai")),
        ("moonshot", _) => (Some("https://api.moonshot.ai/v1"), Some("https://api.moonshot.ai/anthropic")),
        ("moonshot-cn", _) => (Some("https://api.moonshot.cn/v1"), Some("https://api.moonshot.cn/anthropic")),
        ("kimi-code", _) => (Some("https://api.kimi.ai/coding/v1"), Some("https://api.kimi.ai/coding")),
        ("kimi-code-cn", _) => (Some("https://api.kimi.com/coding/v1"), Some("https://api.kimi.com/coding")),
        ("zhipu", "coding") => (Some("https://open.bigmodel.cn/api/coding/paas/v4"), Some("https://open.bigmodel.cn/api/anthropic")),
        ("zhipu", _) => (Some("https://open.bigmodel.cn/api/paas/v4"), Some("https://open.bigmodel.cn/api/anthropic")),
        ("zai", "coding") => (Some("https://api.z.ai/api/coding/paas/v4"), Some("https://api.z.ai/api/anthropic")),
        ("zai", _) => (Some("https://api.z.ai/api/paas/v4"), Some("https://api.z.ai/api/anthropic")),
        ("minimax", _) => (Some("https://api.minimax.io/v1"), Some("https://api.minimax.io/anthropic")),
        ("minimax-cn", _) => (Some("https://api.minimaxi.com/v1"), Some("https://api.minimaxi.com/anthropic")),
        ("stepfun", "api") => (Some("https://api.stepfun.ai/v1"), Some("https://api.stepfun.ai")),
        ("stepfun", _) => (Some("https://api.stepfun.ai/step_plan/v1"), Some("https://api.stepfun.ai/step_plan")),
        ("stepfun-cn", "api") => (Some("https://api.stepfun.com/v1"), Some("https://api.stepfun.com")),
        ("stepfun-cn", _) => (Some("https://api.stepfun.com/step_plan/v1"), Some("https://api.stepfun.com/step_plan")),
        ("xiaomi", "plan-sgp") => (Some("https://token-plan-sgp.xiaomimimo.com/v1"), Some("https://token-plan-sgp.xiaomimimo.com/anthropic")),
        ("xiaomi", "plan-ams") => (Some("https://token-plan-ams.xiaomimimo.com/v1"), Some("https://token-plan-ams.xiaomimimo.com/anthropic")),
        ("xiaomi", "api") => (Some("https://api.xiaomimimo.com/v1"), Some("https://api.xiaomimimo.com/anthropic")),
        ("xiaomi", _) => (Some("https://token-plan-cn.xiaomimimo.com/v1"), Some("https://token-plan-cn.xiaomimimo.com/anthropic")),
        ("baidu-qianfan" | "qianfan-token-plan", "team") => (Some("https://qianfan.baidubce.com/v2/tokenplan/team"), Some("https://qianfan.baidubce.com/anthropic/tokenplan/team")),
        ("baidu-qianfan" | "qianfan-token-plan", "api") => (Some("https://qianfan.baidubce.com/v2"), Some("https://qianfan.baidubce.com/anthropic")),
        ("baidu-qianfan" | "qianfan-token-plan", _) => (Some("https://qianfan.baidubce.com/v2/tokenplan/personal"), Some("https://qianfan.baidubce.com/anthropic/tokenplan/personal")),
        ("tencent-cloud", "cn") | ("tencent-tokenhub-cn", _) => (Some("https://tokenhub.tencentmaas.com/v1"), Some("https://tokenhub.tencentmaas.com")),
        ("tencent-cloud", "intl") | ("tencent-tokenhub", _) => (Some("https://tokenhub-intl.tencentmaas.com/v1"), Some("https://tokenhub-intl.tencentmaas.com")),
        ("tencent-cloud", "enterprise") => (Some("https://tokenhub.tencentmaas.com/plan/v3"), Some("https://tokenhub.tencentmaas.com/plan/anthropic")),
        ("tencent-cloud", "enterprise-intl") => (Some("https://tokenhub-intl.tencentmaas.com/plan/v3"), Some("https://tokenhub-intl.tencentmaas.com/plan/anthropic")),
        ("tencent-cloud" | "tencent-token-plan", _) => (Some("https://tokenhub.tencentmaas.com/plan/v3"), Some("https://tokenhub.tencentmaas.com/plan/anthropic")),
        ("huaweicloud", "api") => (Some("https://api.modelarts-maas.com/openai/v1"), Some("https://api.modelarts-maas.com/anthropic")),
        ("huaweicloud", _) => (Some("https://api.modelarts-maas.com/plan/v2"), Some("https://api.modelarts-maas.com/plan/anthropic")),
        ("volcengine", "api") => (Some("https://ark.cn-beijing.volces.com/api/v3"), None),
        ("volcengine", "agent") => (Some("https://ark.cn-beijing.volces.com/api/plan/v3"), Some("https://ark.cn-beijing.volces.com/api/plan")),
        ("volcengine", _) => (Some("https://ark.cn-beijing.volces.com/api/coding/v3"), Some("https://ark.cn-beijing.volces.com/api/coding")),
        ("qwen", _) => (Some("https://dashscope-intl.aliyuncs.com/compatible-mode/v1"), Some("https://dashscope-intl.aliyuncs.com/apps/anthropic")),
        ("qwen-cn", _) => (Some("https://dashscope.aliyuncs.com/compatible-mode/v1"), Some("https://dashscope.aliyuncs.com/apps/anthropic")),
        ("qwen-token-plan", _) => (Some("https://token-plan.maas.qianwenaiapi.com/compatible-mode/v1"), Some("https://token-plan.maas.qianwenaiapi.com/apps/anthropic")),
        ("bailian-token-plan", _) => (Some("https://token-plan.cn-beijing.maas.aliyuncs.com/compatible-mode/v1"), Some("https://token-plan.cn-beijing.maas.aliyuncs.com/apps/anthropic")),
        ("alibaba-token-plan", _) => (Some("https://token-plan.ap-southeast-1.maas.aliyuncs.com/compatible-mode/v1"), Some("https://token-plan.ap-southeast-1.maas.aliyuncs.com/apps/anthropic")),
        ("qwencloud-token-plan", _) => (Some("https://token-plan.maas.qwencloudapi.com/compatible-mode/v1"), Some("https://token-plan.maas.qwencloudapi.com/apps/anthropic")),
        ("mistral", _) => (Some("https://api.mistral.ai/v1"), None),
        ("groq", _) => (Some("https://api.groq.com/openai/v1"), None),
        ("ollama-cloud", _) => (Some("https://ollama.com/v1"), Some("https://ollama.com")),
        ("nous", _) => (Some("https://inference-api.nousresearch.com/v1"), None),
        ("openrouter", _) => (Some("https://openrouter.ai/api/v1"), Some("https://openrouter.ai/api")),
        ("vercel", _) => (Some("https://ai-gateway.vercel.sh/v1"), Some("https://ai-gateway.vercel.sh")),
        ("gmicloud", _) => (Some("https://api.gmi-serving.com/v1"), None),
        ("nebius", _) => (Some("https://api.tokenfactory.nebius.com/v1"), None),
        ("synthetic", _) => (Some("https://api.synthetic.new/openai/v1"), Some("https://api.synthetic.new/anthropic")),
        ("clinepass", _) => (Some("https://api.cline.bot/api/v1"), None),
        ("opencode-zen", _) => (Some("https://opencode.ai/zen/v1"), Some("https://opencode.ai/zen")),
        ("opencode-go", _) => (Some("https://opencode.ai/inference/go/openai/v1"), Some("https://opencode.ai/inference/go/anthropic")),
        ("kilo", _) => (Some("https://api.kilo.ai/api/openrouter"), None),
        ("commandcode", _) => (Some("https://api.commandcode.ai/provider/v1"), Some("https://api.commandcode.ai/provider")),
        ("together", _) => (Some("https://api.together.xyz/v1"), None),
        ("fireworks" | "fireworks-nexus", _) => (Some("https://api.fireworks.ai/inference/v1"), Some("https://api.fireworks.ai/inference")),
        ("siliconflow", "intl") => (Some("https://api.siliconflow.com/v1"), None),
        ("siliconflow", _) => (Some("https://api.siliconflow.cn/v1"), None),
        ("modelscope", _) => (Some("https://api-inference.modelscope.cn/v1"), None),
        ("nvidia", _) => (Some("https://integrate.api.nvidia.com/v1"), None),
        ("aihubmix", _) => (Some("https://aihubmix.com/v1"), Some("https://aihubmix.com")),
        ("302ai", _) => (Some("https://api.302.ai/v1"), Some("https://api.302.ai")),
        ("cherryin", _) => (Some("https://open.cherryin.ai/v1"), Some("https://open.cherryin.ai")),
        ("pipellm", _) => (Some("https://api.pipellm.ai/openai/v1"), Some("https://api.pipellm.ai")),
        _ => (None, None),
    }
}

// ── 解析 logins.json / plugin-auth.json（二期白名单入 sub_drafts，其余仅给出迁移边界说明） ──

fn collect_dir_signins(
    dir: &Path,
    ref_prefix: &str,
    from_label: &str,
    sub_drafts: &mut Vec<super::magpie_subscriptions::SubDraft>,
    skipped: &mut Vec<SkippedItem>,
) {
    let logins_path = dir.join("logins.json");
    if let Ok(bytes) = read_limited(&logins_path) {
        if let Ok(Value::Array(items)) = serde_json::from_slice::<Value>(strip_utf8_bom(&bytes)) {
            super::magpie_subscriptions::parse_logins_value(
                &items,
                ref_prefix,
                from_label,
                sub_drafts,
                skipped,
            );
        }
    }
    let plugin_auth_path = dir.join("plugin-auth.json");
    if let Ok(bytes) = read_limited(&plugin_auth_path) {
        if let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(strip_utf8_bom(&bytes)) {
            super::magpie_subscriptions::parse_plugin_auth_value(
                &map,
                ref_prefix,
                from_label,
                sub_drafts,
                skipped,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn seal_test_backup(bundle: &Value, pass: &str) -> Vec<u8> {
        let salt = [0x11u8; 16];
        let nonce = [0x22u8; 12];
        let iterations: u32 = 100_000;
        let mut key = [0u8; 32];
        ring::pbkdf2::derive(
            ring::pbkdf2::PBKDF2_HMAC_SHA256,
            NonZeroU32::new(iterations).unwrap(),
            &salt,
            pass.as_bytes(),
            &mut key,
        );
        let aad = format!("magpie-backup/1/pbkdf2-sha256/{iterations}/{}", hex_lower(&salt));
        let cipher = Aes256Gcm::new_from_slice(&key).unwrap();
        let plain = serde_json::to_vec(bundle).unwrap();
        let ct = cipher
            .encrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: &plain,
                    aad: aad.as_bytes(),
                },
            )
            .unwrap();
        serde_json::to_vec(&json!({
            "format": "magpie-backup",
            "version": 1,
            "kdf": "pbkdf2-sha256",
            "iterations": iterations,
            "salt": STANDARD.encode(salt),
            "nonce": STANDARD.encode(nonce),
            "data": STANDARD.encode(ct),
        }))
        .unwrap()
    }

    #[test]
    fn parses_multi_key_presets_plans_and_skips_loopback_and_bedrock() {
        let payload = json!({
            "providers": [
                {
                    "id": "zhipu",
                    "name": "Zhipu GLM",
                    "preset": "zhipu",
                    "key": "zk-main-12345678",
                    "keyName": "主号",
                    "keyPlan": "coding",
                    "keys": [
                        { "name": "按量", "key": "zk-payg-87654321", "plan": "api", "protocol": "anthropic" },
                        { "name": "备用", "key": "zk-off-99999999", "off": true }
                    ]
                },
                {
                    "id": "my-relay",
                    "name": "自建中转",
                    "key": "sk-relay-abcdef12",
                    "anthropic": "https://relay.example.com/anthropic",
                    "baseAPI": "anthropic"
                },
                {
                    "id": "self-loop",
                    "name": "本机回环",
                    "key": "sk-local-12345678",
                    "chat": "http://127.0.0.1:3425/v1"
                },
                {
                    "id": "aws-bedrock",
                    "name": "Bedrock",
                    "preset": "bedrock",
                    "accessKeyID": "AKIAEXAMPLE"
                }
            ]
        });

        let scan = parse_providers_value(&payload, "magpie:default", "Magpie").unwrap();
        assert_eq!(scan.drafts.len(), 4);
        assert_eq!(scan.drafts[0].name, "Zhipu GLM · 主号");
        assert_eq!(scan.drafts[0].base_url, "https://open.bigmodel.cn/api/coding/paas/v4");
        assert_eq!(scan.drafts[0].protocol, "openai");
        assert_eq!(scan.drafts[1].name, "Zhipu GLM · 按量");
        assert_eq!(scan.drafts[1].base_url, "https://open.bigmodel.cn/api/anthropic");
        assert_eq!(scan.drafts[1].protocol, "anthropic");
        assert_eq!(scan.drafts[2].name, "Zhipu GLM · 备用（已停用）");
        assert_eq!(scan.drafts[3].name, "自建中转");
        assert_eq!(scan.drafts[3].protocol, "anthropic");
        assert_eq!(scan.skipped.len(), 1);
        assert_eq!(scan.skipped[0].name, "Bedrock");
    }

    #[test]
    fn decrypts_magpie_backup_and_rejects_wrong_passphrase_or_keyless() {
        let bundle = json!({
            "version": 2,
            "keys": true,
            "providers": [
                { "id": "deepseek", "name": "DeepSeek", "preset": "deepseek", "key": "sk-ds-1234567890" }
            ],
            "logins": [
                { "agent": "claude", "user": "alice@example.com" }
            ],
            "pluginAuth": {
                "trae#1": { "type": "oauth", "email": "bob@example.com" }
            }
        });
        let sealed = seal_test_backup(&bundle, "correct-horse");

        assert!(decrypt_backup(&sealed, "wrong-pass").is_err());

        let tmp = std::env::temp_dir().join(format!("jolu-magpie-bk-{}.magpie-backup", std::process::id()));
        std::fs::write(&tmp, &sealed).unwrap();

        let prompt = scan_custom(&tmp, None).unwrap();
        assert!(prompt.needs_passphrase);
        assert!(prompt.drafts.is_empty());

        let opened = scan_custom(&tmp, Some("correct-horse")).unwrap();
        assert!(!opened.needs_passphrase);
        assert_eq!(opened.drafts.len(), 1);
        assert_eq!(opened.drafts[0].base_url, "https://api.deepseek.com/v1");
        assert!(opened.drafts[0].reference.starts_with("magpie-staged:"));
        assert!(read_staged_one(&opened.drafts[0].reference).is_some());
        assert_eq!(opened.skipped.len(), 2);

        let keyless = seal_test_backup(&json!({ "version": 2, "keys": false, "providers": [] }), "p");
        std::fs::write(&tmp, &keyless).unwrap();
        let err = scan_custom(&tmp, Some("p")).err().expect("无密钥备份应报错");
        assert!(err.contains("未包含 API 密钥"));
        let _ = std::fs::remove_file(&tmp);
    }
}
