//! 连接管理（§6.3）
//!
//! 连接只有两种：官方订阅（`auth`）与 API Key（`api`）。
//! **本地会话记录不是连接**——它是统计来源，由后台自动发现，不入此表。
//!
//! ## 凭证纪律
//!
//! `secret` 只在后端查额度/余额时读取；所有跨进程边界的结构体（`ConnectionDto`）
//! 只带 `masked`，前端拿不到原值，日志也不打印原值。
//! 脱敏格式保留前缀与末 4 位，足以区分多个 Key 又不泄露内容。

use std::collections::HashMap;

use rusqlite::{params, Connection as Sql, OptionalExtension};
use serde::{Deserialize, Serialize};

/// 连接允许的 4 种接口协议（M1）。
pub const VALID_PROTOCOLS: &[&str] = &["openai", "openai_responses", "anthropic", "gemini"];


pub mod store;
pub mod sync;
pub mod validate;
#[cfg(test)]
mod tests;

pub use store::*;
pub use sync::*;
pub use validate::*;

/// 返回给前端的连接。**不含** secret 字段——这是刻意的，不要加。
#[derive(Debug, Serialize)]
pub struct ConnectionDto {
    /// 仅返回供应商版本；本机来源 ID 或自身封存授权是唯一依据。
    pub edition: Option<String>,
    /// 已核对凭证的账号邮箱；未知为 None，绝不由连接名称或 Key 推断。
    pub account_email: Option<String>,
    pub service: Option<String>,
    pub id: String,
    pub platform: String,
    pub kind: String,
    pub name: String,
    pub label: String,
    /// ZCode 订阅通道手动锁定：start-plan / coding-plan；NULL = 自动双通道
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_channel: Option<String>,
    /// 脱敏标识，如 `sk-ant-****3f9a`；Auth 连接为套餐名或空
    pub masked: String,
    pub status: String,
    /// 相对时间文案，如「刚刚」「12 秒前」；从未同步过为 None
    pub last_sync_text: Option<String>,
    /// 自建网关（sub2api）的部署地址；官方直连为 None。
    /// 地址不是凭证，可以回显，便于用户核对填错没有
    pub base_url: Option<String>,
    /// 手动添加时保存的默认参数：模型 / 思考强度 / 1M 上下文。
    /// 本机读取的连接与历史连接为 None；参数随连接保存，供请求与成本估算使用
    pub model: Option<String>,
    pub effort: Option<String>,
    pub context_1m: Option<bool>,
    /// 自定义供应商的接口协议：openai / openai_responses / anthropic / gemini；其他平台为 None
    pub protocol: Option<String>,
    /// 连接显式支持的多协议列表（至少 1 项；旧数据 NULL 回退 `[auth_protocol]`）
    #[serde(default)]
    pub supported_protocols: Vec<String>,
    /// 可选分协议端点覆盖（协议 -> Base URL；留空继承主 `base_url`）
    #[serde(default)]
    pub protocol_urls: HashMap<String, String>,
    /// 账号汇聚网关：是否进入模型池对外服务。旧连接默认 false，不改变观测行为。
    #[serde(default)]
    pub serve_enabled: bool,
    /// 模型入口的持久化菜单 id 前缀（`<slug>/<model>`）；改名不变。
    #[serde(default)]
    pub slug: Option<String>,
    /// 同厂商自动合并池前缀（如 `deepseek`、`claude`）。
    #[serde(default)]
    pub pool_slug: Option<String>,
    /// 厂商池内的先后顺序（越小越优先）。
    #[serde(default)]
    pub pool_rank: i64,
    /// 单账号自动签到开关（默认 true）。
    pub auto_checkin: bool,
    /// 本机/局域网 API 连接免脱敏开关（默认 false；公网与订阅永远不生效）。
    #[serde(default)]
    pub unredacted: bool,
    /// 连接级计费口径：`auto` / `api` / `subscription` / `free`
    #[serde(default = "default_billing_mode")]
    pub billing_mode: String,
    /// 连接级价格倍率（缩放目录与全局基准价，不影响该连接专属单模型覆盖）
    pub price_multiplier: f64,
    /// 连接级日/月预算上限（USD）与超限动作（`alert` 仅提醒 | `block` 网关硬限额 429）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget_daily_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget_monthly_usd: Option<f64>,
    #[serde(default = "default_budget_action")]
    pub budget_action: String,
    /// 是否已保存套餐额度辅助凭据（火山 AK/SK、腾讯云 SecretId/Key、StepFun 网页会话）；原值绝不返回前端。
    #[serde(default)]
    pub has_quota_extras: bool,
    /// 套餐额度辅助凭据的脱敏摘要（例如 `AK AKLT****1234`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quota_extras_hint: Option<String>,
}

pub fn default_billing_mode() -> String { "auto".into() }
pub fn default_budget_action() -> String { "alert".into() }

#[derive(Debug, Deserialize)]
pub struct NewConnection {
    #[serde(default)]
    pub service: Option<String>,
    pub platform: String,
    pub kind: String,
    pub name: String,
    /// 仅 kind = "api" 时有值。落库后前端不再回读
    pub secret: Option<String>,
    /// sub2api 等自建网关的部署地址；官方直连留空
    pub base_url: Option<String>,
    /// 手动添加的可选默认参数；缺失时为 None
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub context_1m: Option<bool>,
    /// 接口协议：openai / openai_responses / anthropic / gemini；自定义供应商必填
    #[serde(default)]
    pub protocol: Option<String>,
    /// 支持的多协议列表（可选；缺失时按 `[auth_protocol]` 回退）
    #[serde(default)]
    pub supported_protocols: Option<Vec<String>>,
    /// 分协议端点覆盖（可选；留空继承主 `base_url`）
    #[serde(default)]
    pub protocol_urls: Option<HashMap<String, String>>,
    /// 菜单前缀（slug）的基名；None 时用 `name`。
    ///
    /// 给「显示名要拼来源标签、前缀不能跟着拼」的调用方用：从本机导入把来源标签拼进了
    /// 显示名（「Claude Code · Claude Code 上游」），拿它当前缀会得到 `claude-code-claude-code`
    /// 这种重复词。只影响新建时分配，已有连接的 slug 永不改写。
    #[serde(default)]
    pub slug_base: Option<String>,
    /// 供应商版本 / 账号家族（如 `cn` / `global` / `bigmodel` / `zai`），仅部分多版本平台使用。
    #[serde(default)]
    pub edition: Option<String>,
}

/// 脱敏：保留可识别的前缀与末 4 位，中间固定 4 个星号。
/// 太短的 Key（异常输入）整体打码，避免反而暴露大部分内容。
pub fn mask(secret: &str) -> String {
    let s = secret.trim();
    if s.len() <= 8 {
        return "****".into();
    }
    // 常见前缀 sk-ant- / sk- 保留，便于用户辨认是哪一类 Key
    let prefix_len = if s.starts_with("sk-ant-") {
        7
    } else if s.starts_with("sk-") {
        3
    } else {
        4
    };
    let head: String = s.chars().take(prefix_len).collect();
    let tail: String = s.chars().skip(s.chars().count().saturating_sub(4)).collect();
    format!("{head}****{tail}")
}

/// 毫秒时间戳 → 相对时间文案（§6.3 的「最近同步」列）
pub fn relative(ms: i64, now: i64) -> String {
    let d = (now - ms).max(0) / 1000;
    match d {
        0..=4 => "刚刚".into(),
        5..=59 => format!("{d} 秒前"),
        60..=3599 => format!("{} 分钟前", d / 60),
        3600..=86399 => format!("{} 小时前", d / 3600),
        _ => format!("{} 天前", d / 86400),
    }
}

pub fn infer_api_edition(platform: &str, base_url: Option<&str>) -> Option<&'static str> {
    let raw = base_url.map(str::trim).filter(|s| !s.is_empty())?;
    let host = reqwest::Url::parse(raw)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))?;
    match platform {
        "zcode" => match host.as_str() {
            "open.bigmodel.cn" | "bigmodel.cn" => Some("bigmodel"),
            "api.z.ai" => Some("zai"),
            _ => None,
        },
        "minimax" => match host.as_str() {
            "api.minimaxi.com" | "api.minimax.cn" | "api.minimax.chat" => Some("cn"),
            "api.minimax.io" => Some("global"),
            _ => None,
        },
        "codearts" => {
            if host == "api.modelarts-maas.com" {
                Some("cn")
            } else if host.starts_with("api-") && host.ends_with(".modelarts-maas.com") {
                Some("global")
            } else {
                None
            }
        }
        _ => None,
    }
}

fn normalize_connection_edition(
    platform: &str,
    kind: &str,
    edition: Option<String>,
    base_url: Option<&str>,
) -> Result<Option<String>, String> {
    let cleaned = edition
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s != "default");
    if kind == "api" {
        if let Some(inferred) = infer_api_edition(platform, base_url) {
            return Ok(Some(inferred.to_string()));
        }
        if let Some(ed) = cleaned {
            let valid = matches!(
                (platform, ed.as_str()),
                ("codearts" | "minimax", "cn" | "global") | ("zcode", "bigmodel" | "zai")
            );
            if valid {
                return Ok(Some(ed));
            }
            if matches!(platform, "codearts" | "minimax" | "zcode") {
                return Err("不支持的供应商版本".into());
            }
        }
        return Ok(None);
    }
    if kind == "auth" {
        if let Some(ed) = cleaned {
            let valid = matches!(
                (platform, ed.as_str()),
                ("codearts" | "minimax" | "qoder" | "trae", "cn" | "global")
                    | ("workbuddy", "cn" | "ai")
                    | ("zcode", "bigmodel" | "zai")
            );
            if valid {
                return Ok(Some(ed));
            }
            if matches!(platform, "codearts" | "minimax" | "qoder" | "trae" | "workbuddy" | "zcode") {
                return Err("不支持的供应商版本".into());
            }
        }
    }
    Ok(None)
}

pub fn row_to_dto(r: &rusqlite::Row, now: i64) -> rusqlite::Result<ConnectionDto> {
    let last: Option<i64> = r.get("last_sync_ms")?;
    let platform: String = r.get("platform")?;
    let kind: String = r.get("kind")?;
    let base_url = normalized_base(&platform, &kind, r.get("base_url")?);
    let id: String = r.get("id")?;
    let stored_edition: Option<String> = r
        .get::<_, Option<String>>("edition")
        .ok()
        .flatten()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let edition = match id.as_str() {
        "monitor:native:qoder:cn" | "monitor:native:workbuddy:main" | "monitor:native:trae:cn" => Some("cn".into()),
        "monitor:native:qoder:global" | "monitor:native:trae:ide" => Some("global".into()),
        "monitor:native:workbuddy:ai" => Some("ai".into()),
        _ if kind == "auth" => crate::provider_browser_auth::edition_for(
            &id,
            &platform,
            r.get::<_, Option<String>>("secret")?.as_deref(),
        )
        .or(stored_edition),
        _ if kind == "api" => infer_api_edition(&platform, base_url.as_deref())
            .map(str::to_string)
            .or(stored_edition),
        _ => None,
    };
    let protocol: Option<String> = r.get("protocol")?;
    let supported_protocols = parse_supported_protocols(
        &platform,
        protocol.as_deref(),
        r.get::<_, Option<String>>("supported_protocols_json")
            .ok()
            .flatten()
            .as_deref(),
    );
    let protocol_urls = parse_protocol_urls(
        r.get::<_, Option<String>>("protocol_urls_json")
            .ok()
            .flatten()
            .as_deref(),
    );
    Ok(ConnectionDto {
        edition,
        account_email: r.get("account_email")?,
        id: r.get("id")?,
        platform: r.get("platform")?,
        kind: r.get("kind")?,
        name: r.get("name")?,
        label: r.get("label")?,
        masked: r.get("masked")?,
        status: r.get("status")?,
        last_sync_text: last.map(|m| relative(m, now)),
        base_url,
        model: r.get("model")?,
        effort: r.get("effort")?,
        context_1m: r.get("context_1m")?,
        protocol,
        supported_protocols,
        protocol_urls,
        service: r.get("service")?,
        serve_enabled: r.get::<_, Option<i64>>("serve_enabled")?.unwrap_or(0) != 0,
        slug: r.get("slug")?,
        pool_slug: r.get::<_, Option<String>>("pool_slug").ok().flatten(),
        pool_rank: r.get::<_, Option<i64>>("pool_rank").ok().flatten().unwrap_or(0),
        auto_checkin: r.get::<_, Option<i64>>("auto_checkin").ok().flatten().unwrap_or(1) != 0,
        unredacted: r.get::<_, Option<i64>>("unredacted").ok().flatten().unwrap_or(0) != 0,
        start_channel: r.get("start_channel")?,
        billing_mode: r.get::<_, Option<String>>("billing_mode").ok().flatten().unwrap_or_else(default_billing_mode),
        price_multiplier: r.get::<_, Option<f64>>("price_multiplier").ok().flatten().unwrap_or(1.0),
        budget_daily_usd: r.get::<_, Option<f64>>("budget_daily_usd").ok().flatten(),
        budget_monthly_usd: r.get::<_, Option<f64>>("budget_monthly_usd").ok().flatten(),
        budget_action: r.get::<_, Option<String>>("budget_action").ok().flatten().unwrap_or_else(default_budget_action),
        has_quota_extras: r.get::<_, Option<String>>("quota_extras").ok().flatten().is_some_and(|s| !s.trim().is_empty()),
        quota_extras_hint: crate::quota::plan_extras::hint_for(
            &id,
            r.get::<_, Option<String>>("quota_extras").ok().flatten().as_deref(),
        ),
    })
}

pub fn validate_billing(mode: &str, multiplier: f64) -> Result<(&'static str, f64), String> {
    let normalized = match mode.trim() {
        "auto" => "auto",
        "api" => "api",
        "subscription" => "subscription",
        "free" => "free",
        other => return Err(format!("未知的计费口径：{other}")),
    };
    if !multiplier.is_finite() || !(0.0..=1000.0).contains(&multiplier) {
        return Err("价格倍率须在 0 到 1000 之间".into());
    }
    Ok((normalized, multiplier))
}

pub fn set_billing(conn: &Sql, id: &str, billing_mode: &str, price_multiplier: f64) -> Result<(), String> {
    let (mode, mult) = validate_billing(billing_mode, price_multiplier)?;
    let changed = conn
        .execute(
            "UPDATE connections SET billing_mode = ?2, price_multiplier = ?3 WHERE id = ?1",
            rusqlite::params![id, mode, mult],
        )
        .map_err(|e| e.to_string())?;
    if changed == 0 {
        return Err("连接不存在".into());
    }
    Ok(())
}

/// 设置本机/局域网 API 连接的免脱敏开关（订阅连接与公网地址拒绝开启）。
pub fn set_unredacted(conn: &Sql, id: &str, unredacted: bool) -> Result<(), String> {
    let row: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT kind, base_url FROM connections WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let Some((kind, base_url)) = row else {
        return Err("连接不存在".into());
    };
    if unredacted {
        if kind != "api" {
            return Err("只有本机或局域网的 API 连接才允许关闭脱敏".into());
        }
        let local = base_url
            .as_deref()
            .is_some_and(crate::infra::redact::is_local_or_lan_url);
        if !local {
            return Err("仅支持地址在本机或局域网（localhost / 私有网段）的供应商跳过脱敏".into());
        }
    }
    conn.execute(
        "UPDATE connections SET unredacted = ?2 WHERE id = ?1",
        rusqlite::params![id, unredacted as i64],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// 保存或清除连接的套餐额度辅助凭据（DPAPI 加密串，绝不返回前端）。
pub fn set_quota_extras(conn: &Sql, id: &str, sealed: Option<&str>) -> Result<(), String> {
    let changed = conn
        .execute(
            "UPDATE connections SET quota_extras = ?2 WHERE id = ?1",
            rusqlite::params![id, sealed],
        )
        .map_err(|e| e.to_string())?;
    if changed == 0 {
        return Err("连接不存在".into());
    }
    Ok(())
}


/// ZCode 订阅通道手动锁定：`Some("start-plan" | "coding-plan")` 锁定单通道，
/// `None` 回到自动双通道。只对 zcode 来源生效，其他平台原样返回（不报错，卡片不显示）。
pub fn set_start_channel(conn: &Sql, id: &str, channel: Option<&str>) -> Result<(), String> {
    let matched = match channel {
        None | Some("auto") => None,
        Some(c @ ("start-plan" | "coding-plan")) => Some(c),
        Some(other) => return Err(format!("未知的订阅通道：{other}")),
    };
    let platform: String = conn
        .query_row("SELECT platform FROM connections WHERE id = ?1", [id], |r| r.get(0))
        .map_err(|_| "来源不存在".to_string())?;
    if platform != "zcode" {
        return Err("只有 ZCode 连接有订阅通道".into());
    }
    conn.execute("UPDATE connections SET start_channel = ?2 WHERE id = ?1", rusqlite::params![id, matched])
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn list(conn: &Sql) -> rusqlite::Result<Vec<ConnectionDto>> {
    list_with_account_lookup(conn, crate::login_detect::account_for_secret)
}

pub fn list_with_account_lookup(
    conn: &Sql,
    mut account_lookup: impl FnMut(&str, &str) -> Option<String>,
) -> rusqlite::Result<Vec<ConnectionDto>> {
    let now = chrono::Local::now().timestamp_millis();
    let mut stmt = conn.prepare(
        "SELECT id, platform, kind, name, label, masked, status, last_sync_ms, base_url, model, effort, context_1m, protocol, supported_protocols_json, protocol_urls_json, service, account_email, serve_enabled, secret, slug, pool_slug, pool_rank, auto_checkin, unredacted, start_channel, billing_mode, price_multiplier, budget_daily_usd, budget_monthly_usd, budget_action, quota_extras, edition
         FROM connections ORDER BY created_ms ASC",
    )?;
    let rows = stmt
        .query_map([], |r| {
            let mut dto = row_to_dto(r, now)?;
            // 列表走只读连接：旧账号的未知邮箱仅补到返回值，不在查询时写库。
            // 凭证必须与本机登录完全匹配；已保存的身份不能被当前账号覆盖。
            if dto.account_email.is_none()
                && dto.kind == "auth"
                && matches!(dto.platform.as_str(), "claude" | "codex")
            {
                let secret: Option<String> = r.get("secret")?;
                dto.account_email = secret
                    .as_deref()
                    .filter(|secret|!crate::provider_browser_auth::is_browser(Some(secret)))
                    .and_then(|s| account_lookup(&dto.platform, s));
            }
            Ok(dto)
        })?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

/// 连接名称校验：新增与改名共用同一口径（去首尾空白，1–80 个字符）。
pub fn validate_name(name: &str) -> Result<String, String> {
    let name = name.trim().to_string();
    if name.is_empty() || name.chars().count() > 80 {
        return Err("连接名称应为 1 到 80 个字符".into());
    }
    Ok(name)
}

/// 校验连接输入，显式凭证不触发本机读取。
pub fn prepare_new(mut c: NewConnection) -> Result<NewConnection, String> {
    if !crate::platforms::known(&c.platform) {
        return Err("不支持的平台标识".into());
    }
    // 自定义供应商（D-11）：只接受用户显式填写的地址与 Key，不读取本机凭证
    if c.platform == "custom" {
        if c.kind != "api" { return Err("自定义供应商只支持 API Key 连接".into()); }
        if c.secret.as_deref().map_or(true, |s| s.trim().is_empty()) { return Err("请填写 API Key".into()); }
        if c.base_url.as_deref().map_or(true, |s| s.trim().is_empty()) { return Err("请填写 Base URL".into()); }
    }
    if c.platform=="opencode" {
        if c.kind!="api" {return Err("OpenAI 订阅请从 OpenCode 本机登录获取".into())}
        if !matches!(c.service.as_deref(),Some("opencode-go"|"openai-compatible")){return Err("请选择 OpenCode 模型服务".into())}
        if c.service.as_deref()==Some("opencode-go") && !matches!(c.base_url.as_deref(), Some("https://opencode.ai/zen/go/v1" | "https://opencode.ai/inference/go/openai/v1" | "https://opencode.ai/inference/go/v1")){return Err("OpenCode Go 必须使用所选服务的官方地址".into())}
        if c.secret.as_deref().is_none_or(|s|s.trim().is_empty()){return Err("请填写 API Key".into())}
    } else { c.service=None; }
    if let Some(ref raw_supported) = c.supported_protocols {
        let normalized = normalize_supported_protocols(&c.platform, c.protocol.as_deref(), Some(raw_supported))?;
        let current_primary = c.protocol.as_deref().map(str::trim).filter(|p| !p.is_empty());
        if current_primary.is_none_or(|p| !normalized.iter().any(|item| item == p)) {
            c.protocol = Some(normalized[0].clone());
        }
        c.supported_protocols = Some(normalized);
    }
    c.protocol = valid_protocol(&c.platform, c.protocol.take())?;
    if c.platform=="zcode" && c.kind=="api" {
        let base=c.base_url.as_deref().unwrap_or("").trim_end_matches('/');
        let valid=[
            "https://open.bigmodel.cn/api/anthropic",
            "https://open.bigmodel.cn/api/coding/paas/v4",
            "https://open.bigmodel.cn/api/paas/v4",
            "https://api.z.ai/api/anthropic",
            "https://api.z.ai/api/coding/paas/v4",
            "https://api.z.ai/api/paas/v4",
        ];
        if !valid.contains(&base){return Err("请选择 ZCode 官方服务地址".into())}
        let proto = if base.ends_with("/anthropic"){"anthropic"}else{"openai"};
        c.protocol=Some(proto.into());
        c.supported_protocols = Some(vec![proto.to_string()]);
    }
    if crate::platforms::native(&c.platform) && !(c.kind == "api" && (crate::provider_key::supported(&c.platform) || matches!(c.platform.as_str(),"zcode"|"opencode"|"ollama"))) { return Err("该平台请通过本机来源获取，不保存猜测的登录凭证".into()); }
    // 仅获取型平台（画布 18 后续）：凭证只能来自本机读取
    if crate::creds::is_fetch_only_platform(&c.platform) && c.kind != "auth" && !crate::provider_key::supported(&c.platform) && !matches!(c.platform.as_str(),"zcode"|"opencode"|"ollama") {
        return Err("该平台只支持从本机获取凭证，不支持手动填写".into());
    }
    if !matches!(c.kind.as_str(), "auth" | "api") {
        return Err("接入方式必须是 auth 或 api".into());
    }
    c.name = validate_name(&c.name)?;
    let using_local = c.secret.as_deref().map_or(true, |s| s.trim().is_empty());
    let local = using_local.then(|| crate::creds::read_local_pair(&c.platform, &c.kind)).flatten();
    if using_local && c.base_url.as_deref().map_or(true, |s| s.trim().is_empty()) {
        c.base_url = local.as_ref().and_then(|pair| pair.1.clone());
    }
    c.secret = c.secret
        .take()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .or_else(|| local.map(|pair| pair.0));
    if c.secret.is_none() {
        return Err("未找到可保存的凭证；请粘贴 API Key，或先在对应 CLI 中登录".into());
    }
    c.base_url = c.base_url
        .take()
        .map(|value| value.trim().trim_end_matches('/').to_string())
        .filter(|value| !value.is_empty());
    if let Some(base) = c.base_url.as_deref() {
        let url = reqwest::Url::parse(base).map_err(|_| "网关地址格式无效".to_string())?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err("网关地址必须使用 HTTP 或 HTTPS".into());
        }
        if c.kind == "api" && crate::gateway::wiring::is_self_upstream(base, c.secret.as_deref().unwrap_or("")) {
            return Err(SELF_UPSTREAM_ERROR.into());
        }
    }
    if crate::provider_key::supported(&c.platform) {
        crate::provider_key::check_base(&c.platform, c.base_url.as_deref())?;
        c.model = None; c.effort = None; c.context_1m = None;
    }
    let normalized_urls = normalize_protocol_urls(c.protocol_urls.as_ref())?;
    if c.kind == "api" {
        let secret_val = c.secret.as_deref().unwrap_or("");
        for url in normalized_urls.values() {
            if crate::gateway::wiring::is_self_upstream(url, secret_val) {
                return Err(SELF_UPSTREAM_ERROR.into());
            }
        }
    }
    c.protocol_urls = (!normalized_urls.is_empty()).then_some(normalized_urls);
    c.base_url = normalized_base(&c.platform, &c.kind, c.base_url);
    c.edition = normalize_connection_edition(&c.platform, &c.kind, c.edition.take(), c.base_url.as_deref())?;
    Ok(c)
}

/// 判断协议名是否属于允许的 4 种协议。
pub fn is_valid_protocol(protocol: &str) -> bool {
    VALID_PROTOCOLS.contains(&protocol.trim())
}

/// 协议认 openai / openai_responses / anthropic / gemini；自定义供应商必须选择其一。
pub fn valid_protocol(platform: &str, protocol: Option<String>) -> Result<Option<String>, String> {
    match protocol.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) if is_valid_protocol(p) => Ok(Some(p.to_string())),
        Some(_) => Err("协议只能是 OpenAI 兼容、OpenAI Responses、Anthropic 兼容或 Gemini 兼容".into()),
        None if platform == "custom" => Err("请选择接口协议".into()),
        None => Ok(None),
    }
}

/// 校验并去重保序多协议列表；未提供时回退 `[auth_protocol(platform, primary)]`。
pub fn normalize_supported_protocols(
    platform: &str,
    primary: Option<&str>,
    supported: Option<&[String]>,
) -> Result<Vec<String>, String> {
    let Some(list) = supported else {
        return Ok(vec![auth_protocol(platform, primary).to_string()]);
    };
    let mut out = Vec::new();
    for item in list {
        let trimmed = item.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !is_valid_protocol(trimmed) {
            return Err(format!("不支持的接口协议：{trimmed}"));
        }
        if !out.iter().any(|existing| existing == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    if out.is_empty() {
        return Err("请至少选择一种接口协议".into());
    }
    Ok(out)
}

/// 校验并归一分协议端点覆盖映射：键须属于 4 协议，值 trim 去尾斜杠且必须为 HTTP(S) URL；空串忽略。
pub fn normalize_protocol_urls(
    urls: Option<&HashMap<String, String>>,
) -> Result<HashMap<String, String>, String> {
    let mut out = HashMap::new();
    let Some(map) = urls else {
        return Ok(out);
    };
    for (raw_key, raw_val) in map {
        let key = raw_key.trim();
        if !is_valid_protocol(key) {
            return Err(format!("分协议地址包含不支持的协议：{key}"));
        }
        let val = raw_val.trim().trim_end_matches('/');
        if val.is_empty() {
            continue;
        }
        let parsed = reqwest::Url::parse(val).map_err(|_| "分协议网关地址格式无效".to_string())?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err("分协议网关地址必须使用 HTTP 或 HTTPS".into());
        }
        out.insert(key.to_string(), val.to_string());
    }
    Ok(out)
}

/// 解析某协议实际使用的上游地址：优先 `protocol_urls[protocol]`，其次主 `base_url`；
/// `openai_responses` 仅在无自身覆盖且无主 `base_url` 时才回退 `protocol_urls["openai"]`。
pub fn resolve_protocol_url(
    protocol: &str,
    base_url: Option<&str>,
    protocol_urls: &HashMap<String, String>,
) -> Option<String> {
    if let Some(specific) = protocol_urls
        .get(protocol)
        .map(|s| s.trim().trim_end_matches('/'))
        .filter(|s| !s.is_empty())
    {
        return Some(specific.to_string());
    }
    if let Some(main) = base_url
        .map(|s| s.trim().trim_end_matches('/'))
        .filter(|s| !s.is_empty())
    {
        return Some(main.to_string());
    }
    if protocol == "openai_responses" {
        return protocol_urls
            .get("openai")
            .map(|s| s.trim().trim_end_matches('/'))
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    }
    None
}

/// 从数据库 `supported_protocols_json` 解析支持协议列表；NULL 或空时回退 `[auth_protocol]`。
pub fn parse_supported_protocols(
    platform: &str,
    primary: Option<&str>,
    raw_json: Option<&str>,
) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(raw) = raw_json.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(list) = serde_json::from_str::<Vec<String>>(raw) {
            for item in list {
                let trimmed = item.trim();
                if is_valid_protocol(trimmed) && !out.iter().any(|e| e == trimmed) {
                    out.push(trimmed.to_string());
                }
            }
        }
    }
    if out.is_empty() {
        out.push(auth_protocol(platform, primary).to_string());
    }
    out
}

/// 从数据库 `protocol_urls_json` 解析分协议端点覆盖映射；NULL 或非法 JSON 返回空映射。
pub fn parse_protocol_urls(raw_json: Option<&str>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(raw) = raw_json.map(str::trim).filter(|s| !s.is_empty()) else {
        return out;
    };
    let Ok(map) = serde_json::from_str::<HashMap<String, String>>(raw) else {
        return out;
    };
    for (k, v) in map {
        let key = k.trim();
        let val = v.trim().trim_end_matches('/');
        if is_valid_protocol(key) && !val.is_empty() {
            out.insert(key.to_string(), val.to_string());
        }
    }
    out
}

/// 判断连接是否显式支持目标协议（`supported` 非空时查列表，否则回退主协议）。
pub fn connection_supports_protocol(
    platform: &str,
    primary: Option<&str>,
    supported: &[String],
    target: &str,
) -> bool {
    if !supported.is_empty() {
        supported.iter().any(|p| p == target)
    } else {
        auth_protocol(platform, primary) == target
    }
}

pub fn normalized_base(platform: &str, kind: &str, base: Option<String>) -> Option<String> {
    if kind == "auth" { return None; }
    base.filter(|value| {
        let Ok(url) = reqwest::Url::parse(value) else { return true };
        let host = match platform { "claude" => "api.anthropic.com", "codex" => "api.openai.com", _ => return true };
        !(url.scheme() == "https" && url.host_str() == Some(host) && url.port_or_known_default() == Some(443)
            && matches!(url.path().trim_end_matches('/'), "" | "/v1") && url.query().is_none() && url.fragment().is_none()
            && url.username().is_empty() && url.password().is_none())
    })
}

/// 编辑命令用：api 连接的地址归一（官方地址返回 None，不落库）。
pub fn normalized_base_for(platform: &str, base: Option<String>) -> Option<String> {
    normalized_base(platform, "api", base)
}

/// 仅写入已经完成凭证解析与网络验证的连接。
pub fn add(conn: &Sql, c: NewConnection) -> Result<String, String> {
    add_with_options(conn, c, false, None)
}

pub fn add_with_options(
    conn: &Sql,
    c: NewConnection,
    auto_serve: bool,
    fetched_models: Option<&[String]>,
) -> Result<String, String> {
    if c.secret.as_deref().map_or(true, |secret| secret.is_empty()) {
        return Err("连接尚未验证".into());
    }
    let now = chrono::Local::now().timestamp_millis();
    let suffix: String = conn.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    let id = format!("{}-{suffix}", c.platform);
    let masked = c.secret.as_deref().map(mask).unwrap_or_default();
    let label = if c.kind == "api" { "API Key" } else { "官方订阅" };
    let base = c.base_url;
    let account_email = if c.kind == "auth" { c.secret.as_deref().and_then(|s| crate::login_detect::account_for_secret(&c.platform, s)) } else { None };
    let account_fp = crate::gateway::identity::account_fingerprint(&c.platform, &c.kind, c.secret.as_deref());
    // 前缀基名可以单独给：显示名里的来源标签不该进 slug
    let slug_name = c.slug_base.as_deref().filter(|base| !base.trim().is_empty()).unwrap_or(&c.name);
    let slug = crate::gateway::identity::allocate_slug(conn, &id, &c.platform, slug_name, account_fp.as_deref())
        .map_err(|error| format!("分配连接标识失败：{error}"))?;
    let pool_slug = crate::gateway::identity::pool_slug_for(&c.platform, base.as_deref(), Some(&slug));
    let models_json = fetched_models
        .filter(|list| !list.is_empty())
        .and_then(|list| serde_json::to_string(list).ok());
    let supported_protocols_json = c
        .supported_protocols
        .as_deref()
        .filter(|list| !list.is_empty())
        .and_then(|list| serde_json::to_string(list).ok());
    let protocol_urls_json = c
        .protocol_urls
        .as_ref()
        .filter(|map| !map.is_empty())
        .and_then(|map| serde_json::to_string(map).ok());

    conn.execute_batch("SAVEPOINT jolu_add_connection").map_err(|e| e.to_string())?;
    let result = (|| -> Result<(), String> {
    conn.execute(
        "INSERT INTO connections
           (id, platform, kind, name, label, secret, masked, base_url, model, effort, context_1m, status, last_sync_ms, created_ms, protocol, supported_protocols_json, protocol_urls_json, service, account_email, slug, pool_slug, models_json, account_fp, edition)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'connected', ?12, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22)",
        params![id, c.platform, c.kind, c.name, label, c.secret, masked, base, c.model, c.effort, c.context_1m, now, c.protocol, supported_protocols_json, protocol_urls_json, c.service, account_email, slug, pool_slug, models_json, account_fp, c.edition],
    ).map_err(|e| e.to_string())?;
    if c.kind == "auth" {
        crate::auth_snapshot::capture(conn, &id, &c.platform, c.secret.as_deref().unwrap_or_default())?;
    }
    if auto_serve {
        let _ = set_serve(conn, &id, true);
    }
        Ok(())
    })();
    if let Err(error) = result {
        conn.execute_batch("ROLLBACK TO jolu_add_connection; RELEASE jolu_add_connection")
            .map_err(|_| "添加连接失败且事务无法回滚，请重新启动后检查连接状态")?;
        return Err(error);
    }
    conn.execute_batch("RELEASE jolu_add_connection").map_err(|e| e.to_string())?;
    Ok(id)
}


/// 调用方持有同一个数据库锁，引用检查与删除不能拆到不同 with_database 闭包。
/// 已结束的历史保留原连接标识；仍可执行/续跑的任务和运行必须先解除引用。
pub fn remove(conn: &Sql, id: &str) -> Result<(), String> {
    let table_exists = |name: &str| -> Result<bool, String> {
        conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)", [name], |row| row.get(0))
            .map_err(|error| error.to_string())
    };
    // 运行使用创建时的快照，任务改用另一个账号后，等待/续跑中的旧运行仍依赖原账号。
    if table_exists("automation_runs")? {
        let referenced: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM automation_runs WHERE status IN ('queued','waiting','running','attention')
             AND json_extract(task_snapshot, '$.connection_id')=?1)",
            [id], |row| row.get(0),
        ).map_err(|error| error.to_string())?;
        if referenced {
            return Err("该连接仍被未结束的自动化运行使用，请先取消相关运行，再删除账号".into());
        }
    }
    if table_exists("automation_tasks")? {
        let referenced: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM automation_tasks WHERE connection_id=?1 AND state IN ('active','paused'))",
            [id], |row| row.get(0),
        ).map_err(|error| error.to_string())?;
        if referenced {
            return Err("该连接仍被自动化任务使用，请先调整任务使用的账号或取消任务，再删除账号".into());
        }
    }
    // slug 历史与删除在同一事务：旧模型 id 以后要能回答「现在叫什么 / 已删除」，
    // 同一账号重建时也靠它恢复原来的 id。
    let tx = conn.unchecked_transaction().map_err(|error| error.to_string())?;
    let row: Option<(Option<String>, Option<String>, Option<String>)> = tx
        .query_row("SELECT slug, account_fp, secret FROM connections WHERE id = ?1", [id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()
        .map_err(|error| error.to_string())?;
    if let Some((slug, account_fp, _)) = row {
        if let Some(slug) = slug {
            tx.execute(
                "INSERT OR REPLACE INTO slug_history(slug, connection_id, account_fp, retired_ms) VALUES(?1, ?2, ?3, ?4)",
                params![slug, id, account_fp, chrono::Local::now().timestamp_millis()],
            )
            .map_err(|error| error.to_string())?;
        }
    }
    tx.execute("DELETE FROM connections WHERE id = ?1", params![id]).map_err(|error| error.to_string())?;
    tx.commit().map_err(|error| error.to_string())?;
    Ok(())
}

/// 暂停只改变连接状态，保留凭证、配置与所有本机历史。
pub fn set_paused(conn: &Sql, id: &str, paused: bool) -> Result<(), String> {
    let changed = conn.execute(
        "UPDATE connections SET status = ?2 WHERE id = ?1",
        params![id, if paused { "paused" } else { "connected" }],
    ).map_err(|e| e.to_string())?;
    if changed == 0 { return Err("连接不存在".into()); }
    Ok(())
}

/// 账号汇聚网关：把连接加入 / 移出模型池。
/// 只有具备网关服务能力的平台可开启：API Key 平台按 protocol 直通，
/// 来源选择独立于调用就绪；授权及协议由对应适配器在请求时校验。
/// Tauri 命令 `gateway_set_serve` 在第 11 步接线，先保留公共 API。
#[allow(dead_code)]
pub fn set_serve(conn: &Sql, id: &str, enabled: bool) -> Result<(), String> {
    let row: Option<(String, String, Option<String>, Option<String>)> = conn
        .query_row("SELECT platform, kind, protocol, account_fp FROM connections WHERE id = ?1", [id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .map(Some)
        .or_else(|e| if e == rusqlite::Error::QueryReturnedNoRows { Ok(None) } else { Err(e.to_string()) })
        .map_err(|e: String| e)?;
    let Some((platform, kind, protocol, account_fp)) = row else { return Err("连接不存在".into()); };
    let capable = kind == "api" || (kind == "auth" && matches!(platform.as_str(), "claude" | "codex" | "gemini" | "grok" | "opencode" | "workbuddy" | "qoder" | "trae" | "zcode" | "croli" | "mimo" | "minimax" | "codearts" | "antigravity"));
    if enabled && !capable {
        return Err(format!("{platform} 的订阅连接暂不支持对外服务"));
    }
    if enabled {
        conflict_of_serving(conn, id, &platform, &kind, protocol.as_deref(), account_fp.as_deref())?;
    }
    conn.execute(
        "UPDATE connections SET serve_enabled = ?2 WHERE id = ?1",
        params![id, enabled as i64],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

/// 开启服务前的唯一性检查：同一账号不能重复接入，不限制同平台的不同账号。
/// 与数据库部分唯一索引同口径；这里先给出可读的名字，避免用户只看到一个约束错误。
pub fn conflict_of_serving(
    conn: &Sql,
    id: &str,
    _platform: &str,
    kind: &str,
    protocol: Option<&str>,
    account_fp: Option<&str>,
) -> Result<(), String> {
    if kind == "auth" {
        let Some(fp) = account_fp else { return Ok(()); };
        let conflict: Option<String> = conn
            .query_row(
                "SELECT name FROM connections
                 WHERE serve_enabled = 1 AND kind = 'auth' AND account_fp = ?1 AND id != ?2
                 LIMIT 1",
                params![fp, id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if let Some(name) = conflict {
            return Err(format!("此订阅账号已通过「{name}」接入，请使用已有来源或先关闭它"));
        }
        return Ok(());
    }
    let Some(fp) = account_fp else {
        return Err("该连接没有可用的凭证指纹，无法参与服务".into());
    };
    let conflict: Option<String> = conn
        .query_row(
            "SELECT name FROM connections
             WHERE serve_enabled = 1 AND kind = 'api' AND account_fp = ?1
               AND IFNULL(protocol, '') = ?2 AND id != ?3
             LIMIT 1",
            params![fp, protocol.unwrap_or(""), id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if let Some(name) = conflict {
        return Err(format!("该 Key 与「{name}」重复：同一账号同一协议只能有一个来源参与服务"));
    }
    Ok(())
}

/// 凭证更新后重算 account_fp。新指纹与正在服务的来源重复时，只关闭本连接的服务并记日志，
/// 凭证照常保存（不删数据、不阻断用户改 Key）。
pub fn refresh_account_fp(conn: &Sql, id: &str) -> rusqlite::Result<()> {
    let row: Option<(String, String, Option<String>)> = conn
        .query_row("SELECT platform, kind, secret FROM connections WHERE id = ?1", [id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    let Some((platform, kind, secret)) = row else { return Ok(()); };
    let fp = if kind == "auth" && crate::provider_browser_auth::is_browser(secret.as_deref()) {
        secret.as_deref().and_then(|secret| crate::provider_browser_auth::load(id,&platform,secret).ok()).and_then(|credential| credential.fingerprint())
    } else { crate::gateway::identity::account_fingerprint(&platform, &kind, secret.as_deref()) };
    if let Err(error) = conn.execute("UPDATE connections SET account_fp = ?2 WHERE id = ?1", params![id, fp]) {
        let unique = error.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation);
        if !unique { return Err(error); }
        conn.execute("UPDATE connections SET serve_enabled = 0 WHERE id = ?1", [id])?;
        conn.execute(
            "INSERT INTO migration_log(at_ms, kind, detail) VALUES(?1, 'duplicate_serve', ?2)",
            params![chrono::Local::now().timestamp_millis(), format!("{id}: 凭证更新后与已有来源重复，已关闭本连接的服务")],
        )?;
        conn.execute("UPDATE connections SET account_fp = ?2 WHERE id = ?1", params![id, fp])?;
    }
    Ok(())
}
