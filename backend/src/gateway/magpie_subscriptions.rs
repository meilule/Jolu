//! Magpie 二期迁入解析与身份去重：读取 Codex / Claude 订阅与 WorkBuddy / Qoder / ZCode 白名单插件条目，
//! 仅向前端暴露脱敏账号摘要，接管刷新与落库见 `magpie_handover`。

use crate::gateway::magpie_import::SkippedItem;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::collections::HashSet;

const HANDOVER_WARNING_ROTATING: &str =
    "接管式迁入：导入时将刷新并轮换 Refresh Token；导入后请在 Magpie 停用或退出该账号，避免双开互踢。";
const HANDOVER_WARNING_SESSION: &str =
    "接管式迁入：将验证或刷新当前订阅会话；导入后建议在 Magpie 停用对应账号，避免双开失效。";

#[derive(Clone)]
pub(crate) enum SubPayload {
    Codex {
        tokens: Value,
        last_refresh: Option<String>,
        email: Option<String>,
    },
    Claude {
        claude_ai_oauth: Value,
        oauth_account: Value,
        email: Option<String>,
        plan: Option<String>,
    },
    Workbuddy {
        edition: String,
        session: crate::workbuddy_browser_auth::Session,
    },
    Qoder {
        edition: String,
        session: crate::qoder_desktop::Session,
    },
    Codearts {
        edition: String,
        session: crate::codearts_browser_auth::Session,
    },
    ZcodeCodingPlan {
        base_url: String,
        key: String,
    },
    ZcodeNative {
        account: Option<String>,
        fallback_coding_plan: Option<(String, String)>,
    },
}

#[derive(Clone)]
pub(crate) struct SubDraft {
    pub(crate) reference: String,
    pub(crate) from: String,
    pub(crate) name: String,
    pub(crate) kind: &'static str,
    pub(crate) platform: &'static str,
    pub(crate) edition: Option<String>,
    pub(crate) base_url: String,
    pub(crate) protocol: &'static str,
    pub(crate) account: Option<String>,
    pub(crate) key_masked: String,
    pub(crate) handover_warning: Option<&'static str>,
    pub(crate) payload: SubPayload,
}

struct StoredAuthId {
    platform: String,
    edition: Option<String>,
    primary: String,
    secondary: Option<String>,
}

pub(crate) struct ExistingIdentities {
    api_keys: HashSet<(String, String)>,
    auths: Vec<StoredAuthId>,
    has_zcode_native: bool,
}

impl ExistingIdentities {
    /// 一次性读取已登记的 API Key 与订阅身份，扫描阶段用于精确标记 `alreadyExists`。
    pub(crate) fn load(conn: &Connection, api_keys: HashSet<(String, String)>) -> Self {
        let mut auths = Vec::new();
        let has_zcode_native = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM connections WHERE id = 'monitor:native:zcode:account' AND status != 'paused')",
                [],
                |r| r.get::<_, bool>(0),
            )
            .unwrap_or(false);
        let Ok(mut stmt) = conn.prepare(
            "SELECT id, platform, secret FROM connections WHERE kind='auth' AND platform IN ('codex','claude','workbuddy','qoder','codearts')",
        ) else {
            return Self { api_keys, auths, has_zcode_native };
        };
        let Ok(rows) = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        }) else {
            return Self { api_keys, auths, has_zcode_native };
        };
        for row in rows.flatten() {
            let (id, platform, Some(secret)) = row else { continue };
            if crate::provider_browser_auth::is_browser(Some(&secret)) {
                if let Ok(cred) = crate::provider_browser_auth::load(&id, &platform, &secret) {
                    if let Some((primary, secondary)) = cred.identity() {
                        auths.push(StoredAuthId {
                            platform: cred.platform().to_string(),
                            edition: cred.edition().map(str::to_string),
                            primary: primary.to_string(),
                            secondary: secondary.map(str::to_string),
                        });
                    }
                }
                continue;
            }
            if platform == "codex" {
                if let Ok(Some(bundle)) = crate::auth_snapshot::load(conn, &id, &secret) {
                    if let Some(aid) = text_ptr(&bundle, "/tokens/account_id") {
                        let email = text_ptr(&bundle, "/tokens/id_token").and_then(|t| decode_jwt_email(&t));
                        auths.push(StoredAuthId {
                            platform,
                            edition: None,
                            primary: aid,
                            secondary: email,
                        });
                    }
                }
            } else if platform == "claude" {
                if let Ok(Some(bundle)) = crate::auth_snapshot::load(conn, &id, &secret) {
                    if let Some((account_uuid, org_uuid)) = crate::claude_auth::identity(&bundle) {
                        auths.push(StoredAuthId {
                            platform,
                            edition: None,
                            primary: account_uuid.to_string(),
                            secondary: Some(org_uuid.to_string()),
                        });
                    }
                }
            }
        }
        Self { api_keys, auths, has_zcode_native }
    }

    pub(crate) fn contains(&self, draft: &SubDraft) -> bool {
        match &draft.payload {
            SubPayload::ZcodeCodingPlan { base_url, key } => {
                self.api_keys
                    .contains(&(key.trim().to_string(), normalize_url_key(base_url)))
            }
            SubPayload::ZcodeNative { .. } => self.has_zcode_native,
            SubPayload::Codex { tokens, email, .. } => {
                let account_id = text(tokens, "account_id");
                let candidate_email = email
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                self.auths.iter().any(|stored| {
                    if stored.platform != "codex" {
                        return false;
                    }
                    if let Some(aid) = account_id.as_deref() {
                        if stored.primary == aid {
                            return match (stored.secondary.as_deref(), candidate_email) {
                                (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                                _ => true,
                            };
                        }
                    }
                    false
                })
            }
            SubPayload::Claude { oauth_account, .. } => {
                let Some(acct) = text(oauth_account, "accountUuid") else {
                    return false;
                };
                let org = text(oauth_account, "organizationUuid");
                self.auths.iter().any(|stored| {
                    stored.platform == "claude"
                        && stored.primary == acct
                        && stored.secondary == org
                })
            }
            SubPayload::Workbuddy { edition, session } => self.auths.iter().any(|stored| {
                stored.platform == "workbuddy"
                    && stored.edition.as_deref() == Some(edition.as_str())
                    && stored.primary == session.user_id
                    && stored.secondary == session.enterprise_id
            }),
            SubPayload::Qoder { edition, session } => {
                let Some(uid) = session.user_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
                    return false;
                };
                self.auths.iter().any(|stored| {
                    stored.platform == "qoder"
                        && stored.edition.as_deref() == Some(edition.as_str())
                        && stored.primary == uid
                })
            }
            SubPayload::Codearts { edition, session } => self.auths.iter().any(|stored| {
                stored.platform == "codearts"
                    && stored.edition.as_deref() == Some(edition.as_str())
                    && stored.primary == session.account_id
            }),
        }
    }
}

pub(crate) fn draft_to_json(draft: &SubDraft, existing: &ExistingIdentities) -> Value {
    json!({
        "reference": draft.reference,
        "source": "magpie",
        "from": draft.from,
        "name": draft.name,
        "baseUrl": draft.base_url,
        "protocol": draft.protocol,
        "keyMasked": draft.key_masked,
        "alreadyExists": existing.contains(draft),
        "kind": draft.kind,
        "platform": draft.platform,
        "edition": draft.edition,
        "account": draft.account,
        "handoverWarning": draft.handover_warning,
    })
}

/// 解析 Magpie 的 `logins.json` 数组，拆出可接管订阅（Codex / Claude）与不可迁移项。
pub(crate) fn parse_logins_value(
    items: &[Value],
    ref_prefix: &str,
    from: &str,
    drafts: &mut Vec<SubDraft>,
    skipped: &mut Vec<SkippedItem>,
) {
    let now_ms = chrono::Utc::now().timestamp_millis();
    for (idx, item) in items.iter().enumerate() {
        if item
            .get("hidden")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty())
        {
            continue;
        }
        let agent = item.get("agent").and_then(Value::as_str).unwrap_or("").trim();
        let user = text(item, "user");
        let plan = text(item, "plan");
        if agent.is_empty() || agent.starts_with("plugin:") {
            continue;
        }
        let reference = format!("{ref_prefix}:login:{idx}");
        let label = skipped_login_label(agent, user.as_deref());
        if item.get("accessOnly").and_then(Value::as_bool) == Some(true) {
            skipped.push(SkippedItem {
                source: "magpie",
                name: label,
                reason: "仅为访问配置条目，不包含可迁移的订阅令牌".into(),
            });
            continue;
        }
        match agent {
            "codex" => match parse_codex_login(item, user, plan, reference, from) {
                Ok(draft) => drafts.push(draft),
                Err(reason) => skipped.push(SkippedItem {
                    source: "magpie",
                    name: label,
                    reason,
                }),
            },
            "claude" => match parse_claude_login(item, user, plan, reference, from, now_ms) {
                Ok(draft) => drafts.push(draft),
                Err(reason) => skipped.push(SkippedItem {
                    source: "magpie",
                    name: label,
                    reason,
                }),
            },
            _ => skipped.push(SkippedItem {
                source: "magpie",
                name: label,
                reason: "暂仅支持 Codex / Claude 订阅接管迁入".into(),
            }),
        }
    }
}

/// 解析 Magpie 的 `plugin-auth.json` 对象，白名单接管 WorkBuddy 与 ZCode Coding Plan Key。
pub(crate) fn parse_plugin_auth_value(
    map: &serde_json::Map<String, Value>,
    ref_prefix: &str,
    from: &str,
    drafts: &mut Vec<SubDraft>,
    skipped: &mut Vec<SkippedItem>,
) {
    let now_ms = chrono::Utc::now().timestamp_millis();
    for (key, val) in map {
        let provider = key.split('#').next().unwrap_or(key).trim();
        if provider.is_empty() {
            continue;
        }
        let reference = format!("{ref_prefix}:plugin:{key}");
        let account_hint = text(val, "email")
            .or_else(|| text_ptr(val, "/metadata/email"))
            .or_else(|| text(val, "accountId"));
        let label = match account_hint.as_deref() {
            Some(a) => format!("插件账号 · {provider}（{a}）"),
            None => format!("插件账号 · {provider}"),
        };
        match provider {
            "workbuddy" | "workbuddy-ai" => {
                let edition = if provider == "workbuddy-ai" { "ai" } else { "cn" };
                match parse_workbuddy_plugin(edition, val, reference, from, now_ms) {
                    Ok(draft) => drafts.push(draft),
                    Err(reason) => skipped.push(SkippedItem {
                        source: "magpie",
                        name: label,
                        reason,
                    }),
                }
            }
            "zcode" => match parse_zcode_plugin(val, reference, from) {
                Ok(draft) => drafts.push(draft),
                Err(reason) => skipped.push(SkippedItem {
                    source: "magpie",
                    name: label,
                    reason,
                }),
            },
            "trae" | "trae-cn" => skipped.push(SkippedItem {
                source: "magpie",
                name: label,
                reason: "Trae 登录态绑定本机设备指纹，无法跨工具复用，请在 Jolu 供应商页一键授权".into(),
            }),
            "qoder" | "qoder-cn" => {
                let edition = if provider == "qoder-cn" { "cn" } else { "global" };
                match parse_qoder_plugin(edition, val, reference, from, now_ms) {
                    Ok(draft) => drafts.push(draft),
                    Err(reason) => skipped.push(SkippedItem {
                        source: "magpie",
                        name: label,
                        reason,
                    }),
                }
            }
            "codearts" => match parse_codearts_plugin(val, reference, from, now_ms) {
                Ok(draft) => drafts.push(draft),
                Err(reason) => skipped.push(SkippedItem {
                    source: "magpie",
                    name: label,
                    reason,
                }),
            },
            "croli" => skipped.push(SkippedItem {
                source: "magpie",
                name: label,
                reason: "Croli 凭证使用本机 P-256 设备私钥签名，请通过 Jolu 本机导入或重新授权".into(),
            }),
            _ => skipped.push(SkippedItem {
                source: "magpie",
                name: label,
                reason: "Magpie 社区插件格式不统一或绑定设备，请在 Jolu 供应商页一键授权".into(),
            }),
        }
    }
}

fn parse_codex_login(
    item: &Value,
    user: Option<String>,
    plan: Option<String>,
    reference: String,
    from: &str,
) -> Result<SubDraft, String> {
    let Some(auth) = item.get("auth").filter(|v| v.is_object()) else {
        return Err("未保存独立的 OAuth 令牌（可能仅关联本机 CLI 登录）".into());
    };
    let Some(tokens) = auth.get("tokens").filter(|v| v.is_object()) else {
        return Err("Codex 登录条目缺少 tokens 对象".into());
    };
    let Some(refresh_token) = text(tokens, "refresh_token") else {
        return Err("缺少 Refresh Token，无法接管迁入，请在 Jolu 供应商页重新授权".into());
    };
    let account_id = text(tokens, "account_id");
    let jwt_email = text(tokens, "id_token").and_then(|t| decode_jwt_email(&t));
    let account = user
        .filter(|u| u.contains('@'))
        .or(jwt_email)
        .or_else(|| text(item, "user"))
        .or(account_id);
    if text(tokens, "access_token").is_none() && account.is_none() {
        return Err("Codex 登录条目缺少有效身份标识".into());
    }
    let name = format_draft_name("Codex", account.as_deref(), plan.as_deref());
    Ok(SubDraft {
        reference,
        from: from.to_string(),
        name,
        kind: "auth",
        platform: "codex",
        edition: plan,
        base_url: String::new(),
        protocol: "openai",
        account: account.clone(),
        key_masked: mask_secret(&refresh_token),
        handover_warning: Some(HANDOVER_WARNING_ROTATING),
        payload: SubPayload::Codex {
            tokens: tokens.clone(),
            last_refresh: text(auth, "last_refresh"),
            email: account,
        },
    })
}

fn parse_claude_login(
    item: &Value,
    user: Option<String>,
    plan: Option<String>,
    reference: String,
    from: &str,
    _now_ms: i64,
) -> Result<SubDraft, String> {
    let Some(auth) = item.get("auth") else {
        return Err("未保存独立的 OAuth 令牌（可能仅关联本机 CLI 登录）".into());
    };
    if auth.is_string() {
        return Err("setup-token 凭证不包含完整订阅信息与 Refresh Token，请在 Jolu 供应商页重新授权".into());
    }
    let Some(oauth) = auth.get("claudeAiOauth").filter(|v| v.is_object()) else {
        return Err("Claude 登录条目缺少 claudeAiOauth 对象".into());
    };
    if text(oauth, "accessToken").is_none() {
        return Err("Claude 登录条目缺少 accessToken".into());
    }
    let Some(refresh_token) = text(oauth, "refreshToken") else {
        return Err("缺少 Refresh Token，无法接管迁入，请在 Jolu 供应商页重新授权".into());
    };
    let has_profile_scope = oauth
        .get("scopes")
        .and_then(Value::as_array)
        .is_some_and(|list| list.iter().any(|v| v.as_str() == Some("user:profile")));
    if !has_profile_scope {
        return Err("Claude 令牌缺少 user:profile 权限，无法完成订阅验证与额度查询".into());
    }
    let Some(oauth_account) = extract_oauth_account(item) else {
        return Err("缺少 accountUuid 或 organizationUuid，无法完成安全去重与绑定".into());
    };
    let account = text(&oauth_account, "emailAddress").or(user);
    let plan = plan.or_else(|| text(oauth, "subscriptionType"));
    let name = format_draft_name("Claude", account.as_deref(), plan.as_deref());
    Ok(SubDraft {
        reference,
        from: from.to_string(),
        name,
        kind: "auth",
        platform: "claude",
        edition: plan.clone(),
        base_url: String::new(),
        protocol: "anthropic",
        account: account.clone(),
        key_masked: mask_secret(&refresh_token),
        handover_warning: Some(HANDOVER_WARNING_SESSION),
        payload: SubPayload::Claude {
            claude_ai_oauth: oauth.clone(),
            oauth_account,
            email: account,
            plan,
        },
    })
}

fn parse_workbuddy_plugin(
    edition: &str,
    val: &Value,
    reference: String,
    from: &str,
    now_ms: i64,
) -> Result<SubDraft, String> {
    let source = val.get("source").and_then(Value::as_str).unwrap_or("");
    let auth_type = val.get("type").and_then(Value::as_str).unwrap_or("");
    if source == "desktop" {
        return Err("跟随本机 WorkBuddy 桌面客户端登录，请在供应商页使用「检测本机登录」".into());
    }
    if auth_type == "api" || source == "key" {
        return Err("WorkBuddy API Key 请直接在供应商页按需配置".into());
    }
    let Some(token) = text(val, "access") else {
        return Err("WorkBuddy 插件条目缺少访问令牌".into());
    };
    if token.len() > 32768
        || !token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._~+/-=".contains(&b))
    {
        return Err("WorkBuddy 访问令牌格式无效".into());
    }
    let Some(user_id) = text(val, "uid") else {
        return Err("WorkBuddy 插件条目缺少用户标识（uid）".into());
    };
    if user_id.len() > 1024 {
        return Err("WorkBuddy 用户标识超出长度限制".into());
    }
    let expires_at = val
        .get("expires")
        .and_then(Value::as_i64)
        .filter(|&v| v > 0)
        .map(normalize_timestamp_ms);
    if expires_at.is_some_and(|exp| exp <= now_ms) {
        return Err("WorkBuddy 会话已过期，请在 Jolu 供应商页重新登录".into());
    }
    let default_dom = crate::workbuddy_browser_auth::default_domain(edition)
        .unwrap_or("www.workbuddy.cn")
        .to_string();
    let domain = text(val, "domain").unwrap_or(default_dom);
    if !crate::workbuddy_browser_auth::domain_allowed(edition, &domain) {
        return Err(format!("企业私有域名或不受支持的 WorkBuddy 区域（{domain}），请在 Jolu 重新登录"));
    }
    let enterprise_id = text(val, "enterpriseId").filter(|id| id.len() <= 1024);
    let email = text(val, "email")
        .or_else(|| text_ptr(val, "/metadata/email"))
        .or_else(|| text(val, "accountId"));
    let display_edition = if edition == "ai" { "AI" } else { "国内版" };
    let account = email.clone().or_else(|| Some(user_id.clone()));
    let name = format_draft_name(
        &format!("WorkBuddy {display_edition}"),
        account.as_deref(),
        None,
    );
    let key_masked = mask_secret(&token);
    Ok(SubDraft {
        reference,
        from: from.to_string(),
        name,
        kind: "auth",
        platform: "workbuddy",
        edition: Some(edition.into()),
        base_url: String::new(),
        protocol: "openai",
        account,
        key_masked,
        handover_warning: Some(HANDOVER_WARNING_SESSION),
        payload: SubPayload::Workbuddy {
            edition: edition.into(),
            session: crate::workbuddy_browser_auth::Session {
                token,
                domain,
                user_id,
                enterprise_id,
                email,
                expires_at,
            },
        },
    })
}

fn parse_qoder_plugin(
    edition: &str,
    val: &Value,
    reference: String,
    from: &str,
    now_ms: i64,
) -> Result<SubDraft, String> {
    if val.get("patAuth").and_then(Value::as_bool) == Some(true) {
        return Err("Qoder PAT 凭证暂不支持直接迁入，请在 Jolu 供应商页一键授权".into());
    }
    if val.get("lingma").and_then(Value::as_bool) == Some(true) {
        return Err("Lingma 1.0 专属账号暂不支持直接迁入，请在 Jolu 供应商页重新授权".into());
    }
    if text(val, "enterpriseHost").is_some()
        || text(val, "dedicated").is_some()
        || text(val, "vpc").is_some()
    {
        return Err("Qoder 企业专有云 / 自定义站点账号暂不支持直接迁入".into());
    }
    let device_chat = val.get("deviceChat").and_then(Value::as_bool) == Some(true);
    let device_token = text(val, "deviceToken")
        .or_else(|| if device_chat { text(val, "access") } else { None })
        .filter(|s| s.len() <= 65536);
    let device_refresh = text(val, "deviceRefresh").filter(|s| s.len() <= 65536);
    if device_token.is_none() && device_refresh.is_none() {
        return Err("Qoder 插件条目缺少设备令牌与刷新令牌，请在 Jolu 供应商页一键授权".into());
    }
    let uid = text(val, "uid")
        .or_else(|| val.get("uid").and_then(Value::as_u64).map(|n| n.to_string()))
        .filter(|s| s.len() <= 320);
    let machine_id = text(val, "machineId").filter(|s| s.len() <= 256);
    let expires_at = parse_expiry_rfc3339(val.get("expires"));
    let needs_refresh = device_token.is_none()
        || expires_at
            .as_deref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .is_none_or(|dt| dt.timestamp_millis() <= now_ms + 60_000);
    let account = text(val, "email")
        .or_else(|| text(val, "cardName"))
        .or_else(|| text(val, "phoneLabel"))
        .or_else(|| text(val, "name"))
        .or_else(|| text(val, "accountId"))
        .or_else(|| uid.clone());
    let display_edition = if edition == "cn" { "国内版" } else { "国际版" };
    let name = format_draft_name(
        &format!("Qoder {display_edition}"),
        account.as_deref(),
        None,
    );
    let key_masked = device_refresh
        .as_deref()
        .or(device_token.as_deref())
        .map(mask_secret)
        .unwrap_or_default();
    Ok(SubDraft {
        reference,
        from: from.to_string(),
        name,
        kind: "auth",
        platform: "qoder",
        edition: Some(edition.into()),
        base_url: String::new(),
        protocol: "openai",
        account: account.clone(),
        key_masked,
        handover_warning: Some(if needs_refresh {
            HANDOVER_WARNING_ROTATING
        } else {
            HANDOVER_WARNING_SESSION
        }),
        payload: SubPayload::Qoder {
            edition: edition.into(),
            session: crate::qoder_desktop::Session {
                token: device_token.unwrap_or_default(),
                refresh_token: device_refresh,
                expires_at,
                account,
                user_id: uid,
                machine_id,
            },
        },
    })
}

fn parse_codearts_plugin(
    val: &Value,
    reference: String,
    from: &str,
    _now_ms: i64,
) -> Result<SubDraft, String> {
    use crate::codearts_browser_auth::{
        display_name_of, edition_from_station_str, jwk_to_pkcs8_b64, parse_expiry_ms,
        profile_from_refresh_token, sha256_hex, Session, SOURCE_DESKTOP, SOURCE_IDE, SOURCE_OAUTH,
    };
    let access_raw = val
        .get("access")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("CodeArts 插件条目缺少 access 凭据")?;
    let cred: Value = serde_json::from_str(access_raw)
        .map_err(|_| "CodeArts 插件凭据 JSON 无法解析".to_string())?;
    let ak = text(&cred, "access_key_id").ok_or("CodeArts 凭据缺少 access_key_id")?;
    let sk = text(&cred, "secret_access_key").ok_or("CodeArts 凭据缺少 secret_access_key")?;
    let st = text(&cred, "security_token").ok_or("CodeArts 凭据缺少 security_token")?;
    let raw_station = text(&cred, "station").unwrap_or_default();
    let edition = edition_from_station_str(&raw_station)
        .ok_or_else(|| format!("不支持的 CodeArts 站点：{raw_station}"))?
        .to_string();
    let raw_source = text(&cred, "source").unwrap_or_else(|| SOURCE_OAUTH.to_string());
    let is_local = raw_source == SOURCE_IDE || raw_source == SOURCE_DESKTOP;
    let source = if is_local { raw_source } else { SOURCE_OAUTH.to_string() };

    let refresh_token = if is_local {
        None
    } else {
        text(&cred, "refresh_token").or_else(|| text(val, "refresh"))
    };
    let code_verifier = if is_local { None } else { text(&cred, "code_verifier") };
    let dpop_pkcs8_b64 = if is_local {
        None
    } else {
        match cred.get("dpop_private_key_jwk") {
            Some(jwk) if jwk.is_object() => Some(jwk_to_pkcs8_b64(jwk)?),
            _ => None,
        }
    };
    if !is_local && (refresh_token.is_none() || code_verifier.is_none() || dpop_pkcs8_b64.is_none()) {
        return Err("CodeArts OAuth 凭据缺少续期参数（refresh_token / code_verifier / DPoP 密钥），请在 Jolu 重新授权".into());
    }
    let expires_raw = cred.get("expires_at").and_then(Value::as_str).map(str::to_string).or_else(|| {
        val.get("expires").and_then(Value::as_i64).map(|n| n.to_string())
    });
    let expires_at_ms = parse_expiry_ms(expires_raw.as_deref());
    let profile = refresh_token.as_deref().and_then(profile_from_refresh_token);
    let domain_id = text(&cred, "domain_id")
        .or_else(|| profile.as_ref().and_then(|p| text(p, "domain_id").or_else(|| text(p, "account_id"))));
    let user_id = text(&cred, "user_id")
        .or_else(|| profile.as_ref().and_then(|p| text(p, "principal_id").or_else(|| text(p, "user_id"))));
    let account_id = if is_local {
        domain_id.clone().or_else(|| text(val, "accountId"))
    } else {
        text(val, "accountId")
            .or_else(|| profile.as_ref().and_then(|p| text(p, "principal_urn").or_else(|| text(p, "account_name"))))
            .or_else(|| domain_id.clone())
    }
    .unwrap_or_else(|| sha256_hex(ak.as_bytes())[..24].to_string());
    let session_id = text(&cred, "session_id")
        .unwrap_or_else(|| sha256_hex(account_id.as_bytes())[..32].to_string());
    let phone = text(&cred, "user_phone");
    let uname = text(&cred, "user_name");
    let p_user = profile.as_ref().and_then(|p| text(p, "user_name"));
    let p_acct = profile.as_ref().and_then(|p| text(p, "account_name"));
    let account = display_name_of(&[phone.as_deref(), uname.as_deref(), p_user.as_deref(), p_acct.as_deref()]);
    let display_edition = if edition == "global" { "国际版" } else { "国内版" };
    let name = format_draft_name(&format!("华为云码道 {display_edition}"), account.as_deref(), None);
    let key_masked = mask_secret(refresh_token.as_deref().unwrap_or(&ak));

    Ok(SubDraft {
        reference,
        from: from.to_string(),
        name,
        kind: "auth",
        platform: "codearts",
        edition: Some(edition.clone()),
        base_url: String::new(),
        protocol: "openai",
        account: account.clone(),
        key_masked,
        handover_warning: Some(if is_local { HANDOVER_WARNING_SESSION } else { HANDOVER_WARNING_ROTATING }),
        payload: SubPayload::Codearts {
            edition: edition.clone(),
            session: Session {
                edition,
                access_key_id: ak,
                secret_access_key: sk,
                security_token: st,
                expires_at_ms,
                refresh_token,
                code_verifier,
                dpop_pkcs8_b64,
                session_id,
                account_id,
                domain_id,
                user_id,
                account,
                source,
            },
        },
    })
}

fn parse_zcode_plugin(val: &Value, reference: String, from: &str) -> Result<SubDraft, String> {
    let auth_type = val.get("type").and_then(Value::as_str).unwrap_or("");
    let (key, site, base, plan) = match auth_type {
        "api" => {
            let Some(key) = text(val, "key") else {
                return Err("ZCode API 条目缺少密钥".into());
            };
            (
                key,
                text_ptr(val, "/metadata/site"),
                text_ptr(val, "/metadata/base"),
                text_ptr(val, "/metadata/plan"),
            )
        }
        "oauth" => {
            let Some(refresh_raw) = text(val, "refresh") else {
                return Err("ZCode 插件条目缺少状态信息，请在 Jolu 使用「检测本机登录」".into());
            };
            let Ok(state) = serde_json::from_str::<Value>(&refresh_raw) else {
                return Err("ZCode 插件状态格式无效，无法解析 Coding Plan Key".into());
            };
            let site = text(&state, "site");
            let base = text(&state, "base");
            let plan = text(&state, "plan");
            if state.get("source").and_then(Value::as_str) == Some("zcode") {
                let account = text(val, "email")
                    .or_else(|| text_ptr(val, "/metadata/email"))
                    .or_else(|| text(val, "accountId"));
                let is_intl = matches!(site.as_deref(), Some("zai" | "intl"))
                    || base.as_deref().is_some_and(|b| b.contains("api.z.ai"));
                let region_label = if site.is_some() || base.is_some() {
                    Some(if is_intl { "国际版" } else { "国内版" }.to_string())
                } else {
                    None
                };
                let fallback_coding_plan = text(&state, "key").map(|k| {
                    let fallback_url = if is_intl {
                        "https://api.z.ai/api/anthropic"
                    } else {
                        "https://open.bigmodel.cn/api/anthropic"
                    };
                    (fallback_url.to_string(), k)
                });
                let name = format_draft_name("ZCode · 本机客户端", account.as_deref(), plan.as_deref());
                return Ok(SubDraft {
                    reference,
                    from: from.to_string(),
                    name,
                    kind: "auth",
                    platform: "zcode",
                    edition: region_label,
                    base_url: String::new(),
                    protocol: "anthropic",
                    account: account.clone(),
                    key_masked: "本机钥匙串".into(),
                    handover_warning: None,
                    payload: SubPayload::ZcodeNative {
                        account,
                        fallback_coding_plan,
                    },
                });
            }
            let Some(key) = text(&state, "key") else {
                return Err("仅包含 Start Plan 令牌（无 Coding Plan API Key），请在 Jolu 使用「检测本机登录」".into());
            };
            (key, site, base, plan)
        }
        _ => return Err("该 ZCode 插件条目不包含 Coding Plan API Key".into()),
    };
    let is_intl = matches!(site.as_deref(), Some("zai" | "intl"))
        || base.as_deref().is_some_and(|b| b.contains("api.z.ai"));
    let (base_url, region_label) = if is_intl {
        ("https://api.z.ai/api/anthropic", "国际版")
    } else {
        ("https://open.bigmodel.cn/api/anthropic", "国内版")
    };
    let name = format_draft_name(&format!("ZCode · {region_label}"), None, plan.as_deref());
    Ok(SubDraft {
        reference,
        from: from.to_string(),
        name,
        kind: "api",
        platform: "zcode",
        edition: Some(region_label.into()),
        base_url: base_url.into(),
        protocol: "anthropic",
        account: plan,
        key_masked: mask_secret(&key),
        handover_warning: None,
        payload: SubPayload::ZcodeCodingPlan {
            base_url: base_url.into(),
            key,
        },
    })
}

fn extract_oauth_account(item: &Value) -> Option<Value> {
    let profile = item.get("profile")?;
    let account = profile.get("oauthAccount").unwrap_or(profile);
    if !account.is_object() {
        return None;
    }
    let _ = text(account, "accountUuid")?;
    let _ = text(account, "organizationUuid")?;
    Some(account.clone())
}

fn skipped_login_label(agent: &str, user: Option<&str>) -> String {
    match user {
        Some(u) => format!("{agent} 订阅（{u}）"),
        None => format!("{agent} 订阅账号"),
    }
}

fn format_draft_name(prefix: &str, account: Option<&str>, plan: Option<&str>) -> String {
    let base = match account {
        Some(a) => format!("{prefix} · {a}"),
        None => prefix.to_string(),
    };
    match plan.map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) => format!("{base}（{p}）"),
        None => base,
    }
}

pub(super) fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
        .map(str::to_string)
}

pub(super) fn text_ptr(value: &Value, ptr: &str) -> Option<String> {
    value
        .pointer(ptr)?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
        .map(str::to_string)
}

pub(super) fn decode_jwt_email(token: &str) -> Option<String> {
    let claims = crate::login_detect::jwt_payload(token)?;
    text(&claims, "email").filter(|s| s.len() <= 320)
}

pub(super) fn normalize_timestamp_ms(raw: i64) -> i64 {
    if raw > 0 && raw < 10_000_000_000 {
        raw.saturating_mul(1000)
    } else {
        raw
    }
}

pub(super) fn parse_expiry_rfc3339(raw: Option<&Value>) -> Option<String> {
    let val = raw?;
    if let Some(s) = val.as_str().map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
            return Some(dt.to_rfc3339());
        }
        if let Ok(num) = s.parse::<i64>() {
            if num > 0 {
                return chrono::DateTime::from_timestamp_millis(normalize_timestamp_ms(num))
                    .map(|dt| dt.to_rfc3339());
            }
        }
        return None;
    }
    let ts = val
        .as_i64()
        .or_else(|| val.as_f64().filter(|f| f.is_finite() && *f > 0.0).map(|f| f as i64))
        .filter(|&n| n > 0)?;
    chrono::DateTime::from_timestamp_millis(normalize_timestamp_ms(ts)).map(|dt| dt.to_rfc3339())
}

fn normalize_url_key(url: &str) -> String {
    url.trim().trim_end_matches('/').to_ascii_lowercase()
}

fn mask_secret(secret: &str) -> String {
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return "••••••••".into();
    }
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("••••••••{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_codex_claude_workbuddy_and_zcode_and_skips_unsafe_entries() {
        let now_ms = chrono::Utc::now().timestamp_millis();
        let future_ms = now_ms + 3_600_000;
        let logins = vec![
            json!({
                "agent": "codex",
                "user": "codex@example.com",
                "plan": "plus",
                "auth": { "tokens": { "access_token": "at-codex", "refresh_token": "rt-codex-1234", "account_id": "acc-1" } }
            }),
            json!({
                "agent": "codex",
                "user": "only@example.com",
                "accessOnly": true,
                "auth": { "tokens": { "access_token": "at-only", "refresh_token": "rt-only" } }
            }),
            json!({
                "agent": "codex",
                "user": "hidden@example.com",
                "hidden": "true",
                "auth": { "tokens": { "refresh_token": "rt-hidden" } }
            }),
            json!({
                "agent": "claude",
                "user": "claude@example.com",
                "plan": "max",
                "auth": { "claudeAiOauth": { "accessToken": "at-claude", "refreshToken": "rt-claude-5678", "expiresAt": future_ms, "scopes": ["user:inference", "user:profile"] } },
                "profile": { "accountUuid": "uuid-1", "organizationUuid": "org-1", "emailAddress": "claude@example.com" }
            }),
            json!({
                "agent": "claude",
                "user": "setup@example.com",
                "auth": "sk-ant-oat01-setup-token"
            }),
            json!({
                "agent": "claude",
                "user": "noprofile@example.com",
                "auth": { "claudeAiOauth": { "accessToken": "at-no", "refreshToken": "rt-no", "scopes": ["user:inference"] } }
            }),
            json!({
                "agent": "plugin:qoder",
                "user": "qoder@example.com"
            }),
            json!({
                "agent": "plugin:workbuddy-ai",
                "user": "wb-user"
            }),
            json!({
                "agent": "plugin:zcode",
                "user": "zcode@example.com"
            }),
        ];
        let mut drafts = Vec::new();
        let mut skipped = Vec::new();
        parse_logins_value(&logins, "magpie-sub:default", "Magpie", &mut drafts, &mut skipped);
        assert_eq!(drafts.len(), 2);
        assert_eq!(drafts[0].platform, "codex");
        assert_eq!(drafts[0].kind, "auth");
        assert_eq!(drafts[0].key_masked, "••••••••1234");
        assert!(drafts[0].handover_warning.is_some());
        assert_eq!(drafts[1].platform, "claude");
        assert_eq!(drafts[1].kind, "auth");
        assert_eq!(drafts[1].key_masked, "••••••••5678");
        // hidden & plugin:* shadows ignored completely; accessOnly + setup-token + noprofile -> 3 skipped
        assert_eq!(skipped.len(), 3);

        let plugins = serde_json::json!({
            "workbuddy": { "type": "oauth", "access": "wb-tok-9999", "uid": "uid-cn", "domain": "www.workbuddy.cn", "email": "wb@example.com", "expires": future_ms },
            "workbuddy#desktop": { "type": "oauth", "source": "desktop", "access": "wb-desk", "uid": "uid-d" },
            "workbuddy-ai": { "type": "oauth", "access": "wb-ai-8888", "uid": "uid-ai", "domain": "sso.company.example", "expires": future_ms },
            "qoder": { "type": "oauth", "deviceToken": "qd-dev-1234", "deviceRefresh": "qd-ref-5678", "machineId": "11111111-2222-4333-8444-555555555555", "uid": "qd-u1", "email": "qoder@example.com", "expires": future_ms },
            "qoder-cn": { "type": "oauth", "access": "qd-cn-dev-9999", "deviceRefresh": "qd-cn-ref-8888", "deviceChat": true, "machineId": "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee", "uid": "01a1d7e9-cn", "accountId": "01a1d7e9-cn", "expires": future_ms },
            "qoder#pat": { "type": "oauth", "patAuth": true, "pat": "pat-secret", "uid": "qd-pat" },
            "qoder-cn#ent": { "type": "oauth", "deviceToken": "qd-ent", "enterpriseHost": "qoder.corp.invalid", "uid": "qd-ent" },
            "zcode#1": { "type": "oauth", "refresh": serde_json::json!({ "site": "bigmodel", "key": "zk-cn-1111", "plan": "pro" }).to_string() },
            "zcode#2": { "type": "api", "key": "zk-intl-2222", "metadata": { "site": "zai" } },
            "zcode#3": { "type": "oauth", "refresh": serde_json::json!({ "site": "bigmodel", "jwt": "jwt-only" }).to_string() },
            "zcode#4": { "type": "oauth", "email": "zc@example.com", "refresh": serde_json::json!({ "source": "zcode", "site": "zai", "key": "zk-follow" }).to_string() },
            "trae": { "type": "oauth", "access": "tr-1" }
        });
        let mut plugin_drafts = Vec::new();
        let mut plugin_skipped = Vec::new();
        parse_plugin_auth_value(
            plugins.as_object().unwrap(),
            "magpie-sub:default",
            "Magpie",
            &mut plugin_drafts,
            &mut plugin_skipped,
        );
        assert_eq!(plugin_drafts.len(), 6);
        assert!(plugin_drafts.iter().any(|d| d.platform == "workbuddy" && d.edition.as_deref() == Some("cn")));
        assert!(plugin_drafts.iter().any(|d| d.platform == "qoder" && d.edition.as_deref() == Some("global") && d.key_masked == "••••••••5678"));
        assert!(plugin_drafts.iter().any(|d| d.platform == "qoder" && d.edition.as_deref() == Some("cn") && d.key_masked == "••••••••8888"));
        assert!(plugin_drafts.iter().any(|d| d.platform == "zcode" && d.kind == "api" && d.base_url == "https://open.bigmodel.cn/api/anthropic"));
        assert!(plugin_drafts.iter().any(|d| d.platform == "zcode" && d.kind == "api" && d.base_url == "https://api.z.ai/api/anthropic"));
        assert!(plugin_drafts.iter().any(|d| d.platform == "zcode" && d.kind == "auth" && d.handover_warning.is_none() && d.account.as_deref() == Some("zc@example.com")));
        // desktop, custom SSO domain, qoder pat, qoder enterprise, start-plan-only, trae -> 6 skipped
        assert_eq!(plugin_skipped.len(), 6);
    }

    #[test]
    fn parses_codearts_oauth_and_local_plugin_entries() {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
        let g_x = URL_SAFE_NO_PAD.encode(
            [0x6b,0x17,0xd1,0xf2,0xe1,0x2c,0x42,0x47,0xf8,0xbc,0xe6,0xe5,0x63,0xa4,0x40,0xf2,
             0x77,0x03,0x7d,0x81,0x2d,0xeb,0x33,0xa0,0xf4,0xa1,0x39,0x45,0xd8,0x98,0xc2,0x96]
        );
        let g_y = URL_SAFE_NO_PAD.encode(
            [0x4f,0xe3,0x42,0xe2,0xfe,0x1a,0x7f,0x9b,0x8e,0xe7,0xeb,0x4a,0x7c,0x0f,0x9e,0x16,
             0x2b,0xce,0x33,0x57,0x6b,0x31,0x5e,0xce,0xcb,0xb6,0x40,0x68,0x37,0xbf,0x51,0xf5]
        );
        let mut d_one = [0u8; 32];
        d_one[31] = 1;
        let oauth_access = json!({
            "access_key_id": "AK_OAUTH",
            "secret_access_key": "SK_OAUTH",
            "security_token": "ST_OAUTH",
            "expires_at": "2027-01-01T00:00:00Z",
            "refresh_token": "rt-codearts-1234",
            "code_verifier": "verifier-abc",
            "dpop_private_key_jwk": { "kty": "EC", "crv": "P-256", "x": g_x, "y": g_y, "d": URL_SAFE_NO_PAD.encode(d_one) },
            "user_phone": "138****8000"
        }).to_string();
        let ide_access = json!({
            "access_key_id": "AK_IDE",
            "secret_access_key": "SK_IDE",
            "security_token": "ST_IDE",
            "domain_id": "dom-intl-1",
            "station": "international",
            "source": "codearts-agent-ide"
        }).to_string();
        let plugins = json!({
            "codearts": { "type": "oauth", "access": oauth_access, "accountId": "iam::dom:user:u1" },
            "codearts#intl": { "type": "oauth", "access": ide_access, "accountId": "dom-intl-1" }
        });
        let mut drafts = Vec::new();
        let mut skipped = Vec::new();
        parse_plugin_auth_value(plugins.as_object().unwrap(), "magpie-sub:default", "Magpie", &mut drafts, &mut skipped);
        assert!(skipped.is_empty());
        assert_eq!(drafts.len(), 2);
        assert!(drafts.iter().any(|d| d.platform == "codearts" && d.edition.as_deref() == Some("cn") && d.account.as_deref() == Some("138****8000")));
        assert!(drafts.iter().any(|d| d.platform == "codearts" && d.edition.as_deref() == Some("global") && matches!(&d.payload, SubPayload::Codearts { session, .. } if session.source == "codearts-agent-ide")));
    }
}
