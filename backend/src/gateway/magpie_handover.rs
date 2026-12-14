//! Magpie 二期订阅接管执行器：在数据库锁之外完成刷新 / 验证 / 模型清单拉取，
//! 再把单条已就绪凭证独立提交到数据库，确保已轮换的 Refresh Token 不会因后续条目失败而丢失。

use crate::gateway::magpie_subscriptions::{
    decode_jwt_email, normalize_timestamp_ms, parse_expiry_rfc3339, text, text_ptr, SubDraft,
    SubPayload,
};
use crate::login_detect::LoginDetection;
use crate::provider_browser_auth::Credential;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const CLAUDE_REFRESH_TIMEOUT: Duration = Duration::from_secs(25);
const CLAUDE_BODY_LIMIT: usize = 2 * 1024 * 1024;
const OAUTH_BODY_LIMIT: usize = 256 * 1024;

pub(crate) enum HandoverReady {
    Browser {
        credential: Credential,
        detection: LoginDetection,
    },
    Api {
        name: String,
        slug_base: String,
        platform: &'static str,
        base_url: String,
        protocol: &'static str,
        key: String,
        fetched_models: Option<Vec<String>>,
    },
    ZcodeNative {
        account: Option<String>,
    },
}

/// 在不持数据库连接的前提下完成单条目的接管刷新、线上验证或模型清单拉取。
pub(crate) fn handover(draft: &SubDraft) -> Result<HandoverReady, String> {
    match &draft.payload {
        SubPayload::ZcodeCodingPlan { base_url, key } => {
            Ok(build_zcode_api_ready(&draft.name, base_url, key))
        }
        SubPayload::ZcodeNative { account, fallback_coding_plan } => {
            handover_zcode_native(&draft.name, account.as_deref(), fallback_coding_plan.as_ref())
        }
        SubPayload::Workbuddy { edition, session } => {
            if crate::validation::isolated() {
                return Err("隔离验收环境不执行 WorkBuddy 会话验证".into());
            }
            crate::workbuddy_browser_auth::verify_session(edition, session)?;
            let account = session
                .email
                .clone()
                .or_else(|| draft.account.clone())
                .or_else(|| Some(session.user_id.clone()));
            Ok(HandoverReady::Browser {
                credential: Credential::Workbuddy {
                    edition: edition.clone(),
                    session: session.clone(),
                },
                detection: LoginDetection {
                    found: true,
                    account,
                    ..Default::default()
                },
            })
        }
        SubPayload::Qoder { edition, session } => {
            if crate::validation::isolated() {
                return Err("隔离验收环境不执行 Qoder 订阅接管验证".into());
            }
            let openapi = match edition.as_str() {
                "cn" => "https://openapi.qoder.com.cn",
                "global" => "https://openapi.qoder.sh",
                _ => return Err("未知 Qoder 版本".into()),
            };
            handover_qoder(openapi, edition, session, draft.account.as_deref())
        }
        SubPayload::Codearts { edition, session } => {
            if crate::validation::isolated() {
                return Err("隔离验收环境不执行华为云码道订阅接管验证".into());
            }
            handover_codearts(edition, session, draft.account.as_deref())
        }
        SubPayload::Codex { tokens, last_refresh, email } => {
            if crate::validation::isolated() {
                return Err("隔离验收环境不执行 Codex 订阅接管刷新".into());
            }
            handover_codex(
                crate::gateway::adapter::codex::OAUTH_TOKEN_URL,
                tokens,
                last_refresh.as_deref(),
                email.as_deref(),
            )
        }
        SubPayload::Claude { claude_ai_oauth, oauth_account, email, plan } => {
            if crate::validation::isolated() {
                return Err("隔离验收环境不执行 Claude 订阅接管验证".into());
            }
            handover_claude(claude_ai_oauth, oauth_account, email.as_deref(), plan.as_deref())
        }
    }
}

fn build_zcode_api_ready(draft_name: &str, base_url: &str, key: &str) -> HandoverReady {
    let fetched_models = if crate::validation::isolated() {
        None
    } else {
        crate::connections::fetch_models("zcode", Some("anthropic"), base_url, key)
            .ok()
            .filter(|list| !list.is_empty())
    };
    HandoverReady::Api {
        name: format!("Magpie · {draft_name}"),
        slug_base: draft_name.to_string(),
        platform: "zcode",
        base_url: base_url.to_string(),
        protocol: "anthropic",
        key: key.to_string(),
        fetched_models,
    }
}

fn handover_zcode_native(
    draft_name: &str,
    account: Option<&str>,
    fallback_coding_plan: Option<&(String, String)>,
) -> Result<HandoverReady, String> {
    if crate::validation::isolated() {
        return Err("隔离验收环境不读取本机 ZCode 客户端登录".into());
    }
    let home = crate::creds::home().ok_or_else(|| "无法定位用户目录".to_string())?;
    if crate::zcode_quota::validate_local_account_at(&home).is_ok() {
        return Ok(HandoverReady::ZcodeNative {
            account: account.map(str::to_string),
        });
    }
    if let Some((base_url, key)) = fallback_coding_plan {
        return Ok(build_zcode_api_ready(draft_name, base_url, key));
    }
    Err("本机未检测到有效的 ZCode 客户端登录，请先打开 ZCode 桌面端登录，或在 Jolu 供应商页使用浏览器授权".into())
}

/// 将已完成接管验证的条目立即写入数据库（每个成功条目独立提交，避免同批失败弄丢已轮换令牌）。
pub(crate) fn commit(conn: &Connection, ready: HandoverReady, serve: bool) -> Result<String, String> {
    match ready {
        HandoverReady::Browser { credential, detection } => {
            let prefix = match &credential {
                Credential::Workbuddy { .. } => "browser-workbuddy",
                Credential::Qoder { .. } => "browser-qoder",
                Credential::Codearts { .. } => "browser-codearts",
                Credential::Cli { session } if session.platform == "codex" => "browser-codex",
                Credential::Cli { session } if session.platform == "claude" => "browser-claude",
                _ => "browser-magpie",
            };
            let (id, _, name) = crate::provider_browser_auth::save_imported_browser(
                conn,
                prefix,
                credential,
                &detection,
                "Magpie 导入",
                &[],
                serve,
            )?;
            Ok(format!("{name}（{id}）"))
        }
        HandoverReady::Api { name, slug_base, platform, base_url, protocol, key, fetched_models } => {
            let prepared = crate::connections::prepare_new(crate::connections::NewConnection {
                service: None,
                platform: platform.into(),
                kind: "api".into(),
                name: name.clone(),
                secret: Some(key),
                base_url: Some(base_url),
                model: None,
                effort: None,
                context_1m: None,
                protocol: Some(protocol.into()),
                supported_protocols: None,
                protocol_urls: None,
                slug_base: Some(slug_base),
                edition: None,
            })?;
            let id = crate::connections::add_with_options(conn, prepared, serve, fetched_models.as_deref())?;
            Ok(format!("{name}（{id}）"))
        }
        HandoverReady::ZcodeNative { account } => {
            let id = "monitor:native:zcode:account";
            let display = account
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
                .unwrap_or("ZCode 账号");
            let saved_name =
                crate::connections::validate_name(&display.chars().take(80).collect::<String>())?;
            let slug = crate::gateway::identity::allocate_slug(conn, id, "zcode", &saved_name, None)
                .map_err(|e| e.to_string())?;
            let pool_slug = crate::gateway::identity::pool_slug_for("zcode", None, Some(&slug));
            let now_ms = chrono::Utc::now().timestamp_millis();
            conn.execute(
                "INSERT INTO connections(id, platform, kind, name, label, masked, status, created_ms, account_email, slug, pool_slug)
                 VALUES(?1, 'zcode', 'auth', ?2, '本机登录', '', 'connected', ?3, ?4, ?5, ?6)
                 ON CONFLICT(id) DO UPDATE SET
                   status = 'connected',
                   pool_slug = COALESCE(connections.pool_slug, excluded.pool_slug),
                   account_email = COALESCE(excluded.account_email, connections.account_email)",
                rusqlite::params![id, saved_name, now_ms, account.as_deref(), slug, pool_slug],
            )
            .map_err(|e| format!("保存 ZCode 本机账号失败：{e}"))?;
            if serve {
                let _ = crate::connections::set_serve(conn, id, true);
            }
            let final_name: String = conn
                .query_row("SELECT name FROM connections WHERE id = ?1", [id], |r| r.get(0))
                .unwrap_or(saved_name);
            Ok(format!("{final_name}（{id}）"))
        }
    }
}

enum QoderUserInfoErr {
    Unauthorized,
    Other(String),
}

impl QoderUserInfoErr {
    fn into_message(self) -> String {
        match self {
            Self::Unauthorized => "Qoder 授权令牌无效或已过期，请在 Jolu 供应商页重新授权".into(),
            Self::Other(msg) => msg,
        }
    }
}

fn handover_codearts(
    edition: &str,
    session: &crate::codearts_browser_auth::Session,
    draft_account: Option<&str>,
) -> Result<HandoverReady, String> {
    let mut active = session.clone();
    if active.source == crate::codearts_browser_auth::SOURCE_OAUTH {
        match crate::codearts_browser_auth::refresh_session(&active) {
            Ok(next) => active = next,
            Err(crate::codearts_browser_auth::RefreshErr::Permanent(msg)) => return Err(msg),
            Err(crate::codearts_browser_auth::RefreshErr::Transient(_)) => {
                crate::codearts_browser_auth::verify_session(&active)?;
            }
        }
    } else if crate::codearts_browser_auth::verify_session(&active).is_err() {
        active = crate::codearts_local_auth::renew_from_local(&active)?;
        crate::codearts_browser_auth::verify_session(&active)?;
    }
    if active.account.is_none() && edition == "cn" {
        if let Some(phone) = crate::codearts_browser_auth::fetch_account_phone(&active) {
            active.account = Some(phone);
        }
    }
    let account = active
        .account
        .clone()
        .or_else(|| draft_account.map(str::to_string));
    Ok(HandoverReady::Browser {
        credential: Credential::Codearts {
            edition: edition.to_string(),
            session: active,
        },
        detection: LoginDetection {
            found: true,
            account,
            ..Default::default()
        },
    })
}

fn qoder_http_client(openapi_base: &str) -> Result<reqwest::blocking::Client, String> {
    let builder = if cfg!(test) && openapi_base.starts_with("http://127.0.0.1") {
        reqwest::blocking::Client::builder().no_proxy()
    } else {
        crate::net::blocking_builder()
    };
    builder
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| "无法创建 Qoder 接管验证客户端".to_string())
}

fn read_oauth_json(response: reqwest::blocking::Response, what: &str) -> Result<(u16, Option<Value>), String> {
    let status = response.status().as_u16();
    let mut bytes = Vec::new();
    response
        .take(OAUTH_BODY_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| format!("{what}响应读取失败"))?;
    if bytes.len() > OAUTH_BODY_LIMIT {
        return Err(format!("{what}响应体积异常"));
    }
    Ok((status, serde_json::from_slice::<Value>(&bytes).ok()))
}

fn fetch_qoder_userinfo(
    client: &reqwest::blocking::Client,
    openapi_base: &str,
    token: &str,
    expected_uid: Option<&str>,
) -> Result<(String, Option<String>), QoderUserInfoErr> {
    let response = client
        .get(format!("{openapi_base}/api/v1/userinfo"))
        .header("Accept", "application/json")
        .bearer_auth(token)
        .send()
        .map_err(|e| QoderUserInfoErr::Other(format!("Qoder 身份验证连接失败：{e}")))?;
    let (status, body) = read_oauth_json(response, "Qoder 身份校验")
        .map_err(QoderUserInfoErr::Other)?;
    if matches!(status, 401 | 403) {
        return Err(QoderUserInfoErr::Unauthorized);
    }
    if !(200..300).contains(&status) {
        return Err(QoderUserInfoErr::Other(format!("Qoder 身份校验失败（HTTP {status}）")));
    }
    let value = body.ok_or_else(|| QoderUserInfoErr::Other("Qoder 身份响应格式无效".into()))?;
    let uid = ["id", "user_id", "uid"]
        .into_iter()
        .find_map(|k| {
            text(&value, k).or_else(|| value.get(k).and_then(Value::as_u64).map(|n| n.to_string()))
        })
        .filter(|s| s.len() <= 320)
        .ok_or_else(|| QoderUserInfoErr::Other("Qoder 授权账号缺少用户标识".into()))?;
    if expected_uid.is_some_and(|exp| !exp.is_empty() && exp != uid) {
        return Err(QoderUserInfoErr::Other(
            "Qoder 返回的账号身份与原条目不一致，请在 Jolu 供应商页重新授权".into(),
        ));
    }
    let account = text(&value, "email").or_else(|| text(&value, "name"));
    Ok((uid, account))
}

fn refresh_qoder_device_token(
    client: &reqwest::blocking::Client,
    openapi_base: &str,
    refresh_token: &str,
) -> Result<(String, String, String), String> {
    let response = client
        .post(format!("{openapi_base}/api/v1/deviceToken/refresh"))
        .header("Accept", "application/json")
        .json(&json!({ "refresh_token": refresh_token }))
        .send()
        .map_err(|e| format!("Qoder 设备令牌刷新连接失败：{e}"))?;
    let (status, body) = read_oauth_json(response, "Qoder 设备令牌刷新")?;
    if matches!(status, 400 | 401 | 403) {
        return Err("Qoder 刷新令牌已失效或已被原客户端轮换，请在 Jolu 供应商页重新授权".into());
    }
    if !(200..300).contains(&status) {
        return Err(format!("Qoder 设备令牌刷新失败（HTTP {status}）"));
    }
    let val = body.ok_or_else(|| "Qoder 刷新响应格式无效".to_string())?;
    let new_token = text(&val, "device_token")
        .or_else(|| text(&val, "token"))
        .filter(|s| s.len() <= 65536)
        .ok_or_else(|| "Qoder 刷新未返回有效设备令牌".to_string())?;
    let new_refresh = text(&val, "refresh_token")
        .filter(|s| s.len() <= 65536)
        .unwrap_or_else(|| refresh_token.to_string());
    let new_expires = parse_expiry_rfc3339(val.get("expires_at")).or_else(|| {
        val.get("expires_in")
            .and_then(Value::as_i64)
            .filter(|&s| s > 0 && s <= 365 * 86400)
            .map(|seconds| (chrono::Utc::now() + chrono::Duration::seconds(seconds)).to_rfc3339())
    });
    let Some(expires_at) = new_expires.filter(|raw| {
        chrono::DateTime::parse_from_rfc3339(raw)
            .is_ok_and(|dt| dt > chrono::Utc::now())
    }) else {
        return Err("Qoder 刷新缺少有效过期时间，请在 Jolu 供应商页重新授权".into());
    };
    Ok((new_token, new_refresh, expires_at))
}

fn handover_qoder(
    openapi_base: &str,
    edition: &str,
    session: &crate::qoder_desktop::Session,
    account_hint: Option<&str>,
) -> Result<HandoverReady, String> {
    let client = qoder_http_client(openapi_base)?;
    let mut sess = session.clone();
    let expected_uid = sess.user_id.clone();
    let now_ms = chrono::Utc::now().timestamp_millis();
    let has_live_expiry = sess
        .expires_at
        .as_deref()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .is_some_and(|dt| dt.timestamp_millis() > now_ms + 60_000);

    let verified = if !sess.token.is_empty() && has_live_expiry {
        match fetch_qoder_userinfo(&client, openapi_base, &sess.token, expected_uid.as_deref()) {
            Ok(info) => Some(info),
            Err(QoderUserInfoErr::Unauthorized) => None,
            Err(QoderUserInfoErr::Other(msg)) => return Err(msg),
        }
    } else {
        None
    };

    let (uid, verified_account) = match verified {
        Some(info) => info,
        None => {
            let rt = sess
                .refresh_token
                .as_deref()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Qoder 设备令牌已过期且缺少刷新令牌，请在 Jolu 供应商页重新授权".to_string())?;
            let (new_token, new_refresh, new_expires) =
                refresh_qoder_device_token(&client, openapi_base, rt)?;
            let info = fetch_qoder_userinfo(&client, openapi_base, &new_token, expected_uid.as_deref())
                .map_err(QoderUserInfoErr::into_message)?;
            sess.token = new_token;
            sess.refresh_token = Some(new_refresh);
            sess.expires_at = Some(new_expires);
            info
        }
    };

    sess.user_id = Some(uid);
    sess.account = verified_account
        .or_else(|| sess.account.clone())
        .or_else(|| account_hint.map(str::to_string));
    let account = sess.account.clone();
    Ok(HandoverReady::Browser {
        credential: Credential::Qoder {
            edition: edition.to_string(),
            session: sess,
        },
        detection: LoginDetection {
            found: true,
            account,
            ..Default::default()
        },
    })
}

fn handover_codex(
    oauth_url: &str,
    tokens: &Value,
    last_refresh: Option<&str>,
    email_hint: Option<&str>,
) -> Result<HandoverReady, String> {
    let refresh_token = text(tokens, "refresh_token")
        .ok_or_else(|| "Codex 登录缺少 Refresh Token".to_string())?;
    let client = crate::net::blocking_builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| "无法创建 Codex 接管验证客户端".to_string())?;
    let response = client
        .post(oauth_url)
        .json(&json!({
            "grant_type": "refresh_token",
            "refresh_token": refresh_token,
            "client_id": crate::gateway::adapter::codex::CODEX_CLIENT_ID,
        }))
        .send()
        .map_err(|e| format!("Codex 订阅接管连接失败：{e}"))?;
    let status = response.status();
    let mut bytes = Vec::new();
    response
        .take(OAUTH_BODY_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Codex 刷新响应读取失败".to_string())?;
    if bytes.len() > OAUTH_BODY_LIMIT {
        return Err("Codex 刷新响应体积异常".into());
    }
    let body_json = serde_json::from_slice::<Value>(&bytes).ok();
    if matches!(status.as_u16(), 400 | 401 | 403) {
        let code = body_json
            .as_ref()
            .and_then(|v| v.get("error"))
            .and_then(|e| e.get("code").or(Some(e)))
            .and_then(Value::as_str)
            .unwrap_or("");
        if status.as_u16() == 401
            || status.as_u16() == 403
            || matches!(code, "invalid_grant" | "refresh_token_reused")
        {
            return Err("Codex 刷新令牌已被 Magpie 占用或已失效，请在 Jolu 供应商页重新授权登录".into());
        }
    }
    if !status.is_success() {
        return Err(format!("Codex 订阅接管失败（HTTP {}）", status.as_u16()));
    }
    let fresh = body_json.ok_or_else(|| "Codex 刷新响应格式无效".to_string())?;
    let new_access = text(&fresh, "access_token")
        .ok_or_else(|| "Codex 刷新未返回有效 access_token".to_string())?;
    let mut merged_tokens = tokens.clone();
    for key in ["access_token", "refresh_token", "id_token", "account_id"] {
        if let Some(val) = fresh.get(key).filter(|v| !v.is_null()) {
            merged_tokens[key] = val.clone();
        }
    }
    if text(&merged_tokens, "account_id").is_none() {
        if let Some(aid) = text(&merged_tokens, "id_token")
            .and_then(|t| decode_chatgpt_account_id(&t))
        {
            merged_tokens["account_id"] = Value::String(aid);
        }
    }
    let old_bundle = json!({ "tokens": tokens, "last_refresh": last_refresh.unwrap_or_default() });
    let new_bundle = json!({ "tokens": merged_tokens, "last_refresh": chrono::Utc::now().to_rfc3339() });
    let valid_bundle = crate::auth_snapshot::complete_codex(&new_bundle, &new_access)
        .ok_or_else(|| "刷新后的 Codex 令牌结构不完整".to_string())?;
    let has_full_old_identity = text(tokens, "access_token")
        .is_some_and(|old_at| crate::auth_snapshot::complete_codex(&old_bundle, &old_at).is_some());
    if has_full_old_identity
        && !crate::auth_snapshot::same_codex_identity(&old_bundle, &valid_bundle, &new_access)
    {
        return Err("Codex 刷新返回的账号身份与原条目不一致，请重新登录确认".into());
    }
    if !has_full_old_identity {
        if let (Some(old_aid), Some(new_aid)) = (text(tokens, "account_id"), text_ptr(&valid_bundle, "/tokens/account_id")) {
            if old_aid != new_aid {
                return Err("Codex 刷新返回的账号身份与原条目不一致，请重新登录确认".into());
            }
        }
    }
    let account = text_ptr(&valid_bundle, "/tokens/id_token")
        .and_then(|t| decode_jwt_email(&t))
        .or_else(|| email_hint.map(str::to_string));
    Ok(HandoverReady::Browser {
        credential: Credential::Cli {
            session: crate::cli_browser_auth::Session {
                platform: "codex".into(),
                credentials: valid_bundle,
                account: account.clone(),
            },
        },
        detection: LoginDetection { found: true, account, ..Default::default() },
    })
}

fn handover_claude(
    claude_ai_oauth: &Value,
    oauth_account: &Value,
    email_hint: Option<&str>,
    plan: Option<&str>,
) -> Result<HandoverReady, String> {
    let creds = json!({ "claudeAiOauth": claude_ai_oauth });
    let cfg = json!({ "oauthAccount": oauth_account, "hasCompletedOnboarding": true });
    let now_ms = chrono::Utc::now().timestamp_millis();
    let expires_at = claude_ai_oauth
        .get("expiresAt")
        .and_then(Value::as_i64)
        .map(normalize_timestamp_ms);
    let is_fresh = expires_at.is_some_and(|exp| exp > now_ms + 30_000);
    let (bundle, final_account) = if is_fresh {
        match crate::claude_auth::prepare_browser(&creds, &cfg) {
            Ok(bundle) => (bundle, cfg),
            Err(_) => refresh_claude_and_prepare(&creds, &cfg)?,
        }
    } else {
        refresh_claude_and_prepare(&creds, &cfg)?
    };
    let account = text_ptr(&final_account, "/oauthAccount/emailAddress")
        .or_else(|| email_hint.map(str::to_string));
    Ok(HandoverReady::Browser {
        credential: Credential::Cli {
            session: crate::cli_browser_auth::Session {
                platform: "claude".into(),
                credentials: bundle,
                account: account.clone(),
            },
        },
        detection: LoginDetection {
            found: true,
            account,
            plan: plan.map(str::to_string),
            ..Default::default()
        },
    })
}

fn refresh_claude_and_prepare(creds: &Value, cfg: &Value) -> Result<(Value, Value), String> {
    let exe = crate::gateway::adapter::claude::executable();
    let profile = crate::cli_browser_auth::Profile::new()?;
    let creds_path = profile.path.join(".credentials.json");
    let cfg_path = profile.path.join(".claude.json");
    std::fs::write(&creds_path, creds.to_string()).map_err(|_| "无法写入隔离授权配置")?;
    std::fs::write(&cfg_path, cfg.to_string()).map_err(|_| "无法写入隔离账号配置")?;

    let mut command = Command::new(&exe);
    crate::cli_browser_auth::configure_environment(&mut command, &profile);
    command.env("CLAUDE_CODE_MAX_OUTPUT_TOKENS", "1");
    command.args([
        "-p",
        "--no-session-persistence",
        "--tools",
        "",
        "--strict-mcp-config",
        "--mcp-config",
        "{\"mcpServers\":{}}",
        "--setting-sources",
        "user",
        "--output-format",
        "json",
        "--model",
        "haiku",
    ]);
    command.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = command.spawn().map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            "Claude 令牌已过期且本机未检测到可用 Claude Code CLI 刷新，请在 Jolu 供应商页重新授权".into()
        } else {
            format!("启动 Claude Code CLI 刷新令牌失败：{err}")
        }
    })?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(b"ok");
    }
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < CLAUDE_REFRESH_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Ok(None) | Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Claude 令牌刷新超时，请在 Jolu 供应商页重新授权登录".into());
            }
        }
    }
    let new_creds = read_bounded_json(&creds_path)
        .ok()
        .filter(|v| v.pointer("/claudeAiOauth/accessToken").and_then(Value::as_str).is_some())
        .ok_or_else(|| "Claude 刷新后未生成有效授权文件，请在 Jolu 供应商页重新授权".to_string())?;
    let new_cfg = read_bounded_json(&cfg_path).unwrap_or_else(|_| cfg.clone());
    let old_access = text_ptr(creds, "/claudeAiOauth/accessToken");
    let new_access = text_ptr(&new_creds, "/claudeAiOauth/accessToken");
    let new_expires = new_creds
        .pointer("/claudeAiOauth/expiresAt")
        .and_then(Value::as_i64)
        .map(normalize_timestamp_ms);
    let now_ms = chrono::Utc::now().timestamp_millis();
    if new_access == old_access && new_expires.is_none_or(|exp| exp <= now_ms + 30_000) {
        return Err("Claude 令牌已过期或已在 Magpie 侧失效，请在 Jolu 供应商页重新授权登录".into());
    }
    let bundle = crate::claude_auth::prepare_browser(&new_creds, &new_cfg)
        .map_err(|_| "Claude 刷新后的授权无法通过官方验证，请在 Jolu 供应商页重新授权登录".to_string())?;
    Ok((bundle, new_cfg))
}

fn read_bounded_json(path: &std::path::Path) -> Result<Value, String> {
    let file = std::fs::File::open(path).map_err(|_| "无法读取授权文件".to_string())?;
    if file.metadata().map_err(|_| "无法检查文件大小".to_string())?.len() > CLAUDE_BODY_LIMIT as u64 {
        return Err("授权文件体积超出限制".into());
    }
    let mut data = Vec::new();
    file.take(CLAUDE_BODY_LIMIT as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| "读取授权文件失败".to_string())?;
    if data.len() > CLAUDE_BODY_LIMIT {
        return Err("授权文件体积超出限制".into());
    }
    serde_json::from_slice(&data).map_err(|_| "授权文件格式无效".into())
}

fn decode_chatgpt_account_id(id_token: &str) -> Option<String> {
    crate::login_detect::jwt_payload(id_token)?
        .pointer("/https:~1~1api.openai.com~1auth/chatgpt_account_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::magpie_subscriptions::ExistingIdentities;
    use std::collections::HashSet;

    fn read_test_request(stream: &mut std::net::TcpStream) -> String {
        use std::io::{BufRead, BufReader};

        stream.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
        let mut reader = BufReader::new(stream);
        let mut headers = String::new();
        let mut content_length = 0;
        loop {
            let mut line = String::new();
            assert!(reader.read_line(&mut line).unwrap() > 0, "request ended before headers");
            headers.push_str(&line);
            if line == "\r\n" {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                if name.eq_ignore_ascii_case("content-length") {
                    content_length = value.trim().parse::<usize>().unwrap();
                }
            }
        }
        let mut body = vec![0; content_length];
        reader.read_exact(&mut body).unwrap();
        headers.push_str(std::str::from_utf8(&body).unwrap());
        headers
    }

    #[test]
    fn dedups_against_existing_zcode_and_browser_connections() {
        let deps = crate::proxy::test_support::bare_deps();
        let conn = deps.db.lock().unwrap();
        let draft_zcode = SubDraft {
            reference: "magpie-sub:default:plugin:zcode".into(),
            from: "Magpie".into(),
            name: "ZCode · 国内版".into(),
            kind: "api",
            platform: "zcode",
            edition: Some("国内版".into()),
            base_url: "https://open.bigmodel.cn/api/anthropic".into(),
            protocol: "anthropic",
            account: None,
            key_masked: "••••••••4444".into(),
            handover_warning: None,
            payload: SubPayload::ZcodeCodingPlan {
                base_url: "https://open.bigmodel.cn/api/anthropic".into(),
                key: "zk-secret-4444".into(),
            },
        };
        let empty = ExistingIdentities::load(&conn, HashSet::new());
        assert!(!empty.contains(&draft_zcode));

        let ready = HandoverReady::Api {
            name: "Magpie · ZCode · 国内版".into(),
            slug_base: "ZCode · 国内版".into(),
            platform: "zcode",
            base_url: "https://open.bigmodel.cn/api/anthropic".into(),
            protocol: "anthropic",
            key: "zk-secret-4444".into(),
            fetched_models: None,
        };
        let saved = commit(&conn, ready, true).unwrap();
        assert!(saved.contains("Magpie · ZCode"));

        let api_keys = crate::gateway::import_sources::existing_api_keys(&conn);
        let reloaded = ExistingIdentities::load(&conn, api_keys);
        assert!(reloaded.contains(&draft_zcode));

        let wb_draft = SubDraft {
            reference: "magpie-sub:default:plugin:workbuddy".into(),
            from: "Magpie".into(),
            name: "WorkBuddy 国内版".into(),
            kind: "auth",
            platform: "workbuddy",
            edition: Some("cn".into()),
            base_url: String::new(),
            protocol: "openai",
            account: Some("wb@example.com".into()),
            key_masked: "••••••••9999".into(),
            handover_warning: Some("session"),
            payload: SubPayload::Workbuddy {
                edition: "cn".into(),
                session: crate::workbuddy_browser_auth::Session {
                    token: "wb-tok-9999".into(),
                    domain: "www.workbuddy.cn".into(),
                    user_id: "uid-dedup".into(),
                    enterprise_id: None,
                    email: Some("wb@example.com".into()),
                    expires_at: None,
                },
            },
        };
        commit(
            &conn,
            HandoverReady::Browser {
                credential: Credential::Workbuddy {
                    edition: "cn".into(),
                    session: crate::workbuddy_browser_auth::Session {
                        token: "wb-tok-9999".into(),
                        domain: "www.workbuddy.cn".into(),
                        user_id: "uid-dedup".into(),
                        enterprise_id: None,
                        email: Some("wb@example.com".into()),
                        expires_at: None,
                    },
                },
                detection: LoginDetection { found: true, account: Some("wb@example.com".into()), ..Default::default() },
            },
            true,
        )
        .unwrap();
        let reloaded = ExistingIdentities::load(&conn, HashSet::new());
        assert!(reloaded.contains(&wb_draft));
    }

    #[test]
    fn codex_handover_refreshes_over_http_and_verifies_identity() {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
        let payload = URL_SAFE_NO_PAD.encode(
            json!({
                "email": "user@example.com",
                "https://api.openai.com/auth": {
                    "chatgpt_user_id": "user-handover",
                    "chatgpt_account_id": "acc-handover"
                }
            })
            .to_string(),
        );
        let id_token = format!("h.{payload}.s");
        let id_token_resp = id_token.clone();
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let req = read_test_request(&mut stream);
            assert!(req.contains("refresh_token"));
            let body = json!({
                "access_token": "at-new-codex",
                "refresh_token": "rt-new-codex",
                "id_token": id_token_resp,
                "account_id": "acc-handover"
            })
            .to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = std::io::Write::write_all(&mut stream, resp.as_bytes());
        });
        let tokens = json!({
            "access_token": "at-old",
            "refresh_token": "rt-old",
            "id_token": id_token,
            "account_id": "acc-handover"
        });
        let ready = handover_codex(&format!("http://{addr}/oauth/token"), &tokens, None, Some("user@example.com")).unwrap();
        handle.join().unwrap();
        match ready {
            HandoverReady::Browser { credential, .. } => {
                assert_eq!(credential.platform(), "codex");
                assert_eq!(credential.identity(), Some(("acc-handover", Some("user@example.com"))));
            }
            HandoverReady::Api { .. } | HandoverReady::ZcodeNative { .. } => {
                panic!("expected browser credential")
            }
        }
    }

    #[test]
    fn qoder_handover_verifies_live_and_refreshes_expired_and_dedups() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                let req = read_test_request(&mut stream);
                let (status, body) = if req.starts_with("POST /api/v1/deviceToken/refresh") {
                    (
                        "200 OK",
                        json!({
                            "token": "qd-dev-refreshed",
                            "refresh_token": "qd-rt-refreshed",
                            "expires_in": 7200
                        })
                        .to_string(),
                    )
                } else if req.contains("Bearer qd-dev-live") {
                    (
                        "200 OK",
                        json!({ "id": "qd-uid-1", "email": "live@qoder.test" }).to_string(),
                    )
                } else if req.contains("Bearer qd-dev-refreshed") {
                    (
                        "200 OK",
                        json!({ "uid": "qd-uid-2", "name": "cn-user" }).to_string(),
                    )
                } else {
                    ("401 Unauthorized", "{}".to_string())
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = std::io::Write::write_all(&mut stream, resp.as_bytes());
            }
        });

        let base = format!("http://{addr}");
        let future = (chrono::Utc::now() + chrono::Duration::hours(2)).to_rfc3339();
        let live_session = crate::qoder_desktop::Session {
            token: "qd-dev-live".into(),
            refresh_token: Some("qd-rt-1".into()),
            expires_at: Some(future),
            account: Some("live@qoder.test".into()),
            user_id: Some("qd-uid-1".into()),
            machine_id: Some("11111111-2222-4333-8444-555555555555".into()),
        };
        let ready_live = handover_qoder(&base, "global", &live_session, None).unwrap();
        let deps = crate::proxy::test_support::bare_deps();
        let conn = deps.db.lock().unwrap();
        let saved_live = commit(&conn, ready_live, true).unwrap();
        assert!(saved_live.contains("live@qoder.test"));

        let qoder_draft = SubDraft {
            reference: "magpie-sub:default:plugin:qoder".into(),
            from: "Magpie".into(),
            name: "Qoder 国际版 · live@qoder.test".into(),
            kind: "auth",
            platform: "qoder",
            edition: Some("global".into()),
            base_url: String::new(),
            protocol: "openai",
            account: Some("live@qoder.test".into()),
            key_masked: "••••••••rt-1".into(),
            handover_warning: Some("session"),
            payload: SubPayload::Qoder {
                edition: "global".into(),
                session: live_session,
            },
        };
        assert!(ExistingIdentities::load(&conn, HashSet::new()).contains(&qoder_draft));

        let expired_session = crate::qoder_desktop::Session {
            token: "qd-dev-old".into(),
            refresh_token: Some("qd-rt-2".into()),
            expires_at: Some("2020-01-01T00:00:00Z".into()),
            account: None,
            user_id: Some("qd-uid-2".into()),
            machine_id: Some("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".into()),
        };
        let ready_refreshed = handover_qoder(&base, "cn", &expired_session, None).unwrap();
        handle.join().unwrap();
        match ready_refreshed {
            HandoverReady::Browser { credential: Credential::Qoder { edition, session }, .. } => {
                assert_eq!(edition, "cn");
                assert_eq!(session.token, "qd-dev-refreshed");
                assert_eq!(session.refresh_token.as_deref(), Some("qd-rt-refreshed"));
                assert_eq!(session.machine_id.as_deref(), Some("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"));
                assert_eq!(session.user_id.as_deref(), Some("qd-uid-2"));
                assert_eq!(session.account.as_deref(), Some("cn-user"));
            }
            _ => panic!("expected qoder browser credential"),
        }
    }

    #[test]
    fn zcode_native_commit_is_idempotent_and_marks_already_exists() {
        let deps = crate::proxy::test_support::bare_deps();
        let conn = deps.db.lock().unwrap();
        let draft = SubDraft {
            reference: "magpie-sub:default:plugin:zcode".into(),
            from: "Magpie".into(),
            name: "ZCode · 本机客户端 · alice@example.com".into(),
            kind: "auth",
            platform: "zcode",
            edition: Some("国际版".into()),
            base_url: String::new(),
            protocol: "anthropic",
            account: Some("alice@example.com".into()),
            key_masked: "本机钥匙串".into(),
            handover_warning: None,
            payload: SubPayload::ZcodeNative {
                account: Some("alice@example.com".into()),
                fallback_coding_plan: None,
            },
        };
        assert!(!ExistingIdentities::load(&conn, HashSet::new()).contains(&draft));
        let first = commit(
            &conn,
            HandoverReady::ZcodeNative { account: Some("alice@example.com".into()) },
            true,
        )
        .unwrap();
        assert!(first.contains("monitor:native:zcode:account"));
        assert!(ExistingIdentities::load(&conn, HashSet::new()).contains(&draft));
        // 再次提交保持幂等
        let second = commit(
            &conn,
            HandoverReady::ZcodeNative { account: Some("alice@example.com".into()) },
            true,
        )
        .unwrap();
        assert!(second.contains("monitor:native:zcode:account"));
    }
}
