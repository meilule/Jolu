//! `DirectBridge` 快照：从 `agent_wiring` 与 `connections` 一次性装载已接线的单连接桥接目标。

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::agents::wiring::store::TierModels;

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub(crate) struct DirectBridgeTarget {
    pub agent: String,
    pub connection_id: String,
    pub connection_name: String,
    pub connection_slug: String,
    pub platform: String,
    pub kind: String,
    pub slug: Option<String>,
    /// 仅驻留后端内存，绝不写入 DTO / 日志 / 错误响应。
    pub secret: String,
    pub upstream_protocol: String,
    pub caller_protocol: String,
    pub upstream_base_url: String,
    pub default_model: Option<String>,
    pub tier_models: Option<TierModels>,
    pub unredacted: bool,
    pub blocking_budget: bool,
    pub bridge_token_sha256: [u8; 32],
    pub paused: bool,
    pub status: String,
    pub connection_exists: bool,
    pub models_json: Vec<String>,
}

impl DirectBridgeTarget {
    pub(crate) fn skips_redaction(&self) -> bool {
        self.kind == "api"
            && self.unredacted
            && !self.upstream_base_url.is_empty()
            && crate::gateway::mask::is_local_or_lan_url(&self.upstream_base_url)
    }

    pub(crate) fn as_pool_entry(&self) -> crate::gateway::route::PoolEntry {
        crate::gateway::route::PoolEntry {
            connection_id: self.connection_id.clone(),
            slug: self.connection_slug.clone(),
            name: self.connection_name.clone(),
            platform: self.platform.clone(),
            kind: self.kind.clone(),
            protocol: self.upstream_protocol.clone(),
            supported_protocols: vec![self.upstream_protocol.clone()],
            protocol_urls: HashMap::new(),
            base_url: (!self.upstream_base_url.is_empty()).then(|| self.upstream_base_url.clone()),
            secret: (!self.secret.is_empty()).then(|| self.secret.clone()),
            account_fp: None,
            model: self.default_model.clone(),
            status: self.status.clone(),
            unredacted: self.unredacted,
        }
    }
}

pub(crate) fn sha256_bytes(s: &str) -> [u8; 32] {
    let digest = Sha256::digest(s.as_bytes());
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

pub(crate) fn sha256_equal(expected: &[u8; 32], supplied: &str) -> bool {
    let actual = Sha256::digest(supplied.as_bytes());
    expected
        .iter()
        .zip(actual.iter())
        .fold(0u8, |diff, (a, b)| diff | (a ^ b))
        == 0
}

fn non_empty_str(val: Option<&Value>) -> Option<String> {
    val.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn default_official_base(platform: &str, upstream_protocol: &str) -> &'static str {
    match (platform, upstream_protocol) {
        ("claude", "anthropic") => "https://api.anthropic.com",
        ("gemini", "gemini") => "https://generativelanguage.googleapis.com",
        ("codex", "openai" | "openai_responses") => "https://api.openai.com/v1",
        _ => "",
    }
}

struct ConnRow {
    id: String,
    name: String,
    platform: String,
    kind: String,
    slug: Option<String>,
    base_url: Option<String>,
    protocol: Option<String>,
    protocol_urls_json: Option<String>,
    secret: Option<String>,
    status: String,
    unredacted: bool,
    budget_action: String,
    budget_daily_usd: Option<f64>,
    budget_monthly_usd: Option<f64>,
    billing_mode: String,
    models_json: Option<String>,
}

fn query_connection(conn: &Connection, id: &str) -> Option<ConnRow> {
    conn.query_row(
        "SELECT id, name, platform, kind, slug, base_url, protocol, protocol_urls_json, secret, status,
                COALESCE(unredacted, 0), COALESCE(budget_action, 'alert'),
                budget_daily_usd, budget_monthly_usd, COALESCE(billing_mode, 'auto'), models_json
         FROM connections WHERE id = ?1",
        [id],
        |r| {
            Ok(ConnRow {
                id: r.get(0)?,
                name: r.get(1)?,
                platform: r.get(2)?,
                kind: r.get(3)?,
                slug: r.get(4)?,
                base_url: r.get(5)?,
                protocol: r.get(6)?,
                protocol_urls_json: r.get(7)?,
                secret: r.get(8)?,
                status: r.get(9)?,
                unredacted: r.get::<_, i64>(10)? != 0,
                budget_action: r.get(11)?,
                budget_daily_usd: r.get(12)?,
                budget_monthly_usd: r.get(13)?,
                billing_mode: r.get(14)?,
                models_json: r.get(15)?,
            })
        },
    )
    .optional()
    .ok()
    .flatten()
}

pub(crate) fn load_targets(conn: &Connection) -> HashMap<String, DirectBridgeTarget> {
    let mut out = HashMap::new();
    let Ok(mut stmt) = conn.prepare(
        "SELECT agent_id, applied_json, token FROM agent_wiring WHERE state = 'wired'",
    ) else {
        return out;
    };
    let Ok(rows) = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, Option<String>>(2)?,
        ))
    }) else {
        return out;
    };

    for (agent, applied_json, col_token) in rows.flatten() {
        let Some(applied_raw) = applied_json.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let Ok(applied) = serde_json::from_str::<Value>(applied_raw) else {
            continue;
        };
        let is_bridge = serde_json::from_str::<crate::agents::wiring::store::Applied>(applied_raw)
            .is_ok_and(|a| a.is_direct_bridge())
            || applied.get("wiring_mode").and_then(Value::as_str) == Some("direct_bridge")
            || applied.get("mode").and_then(Value::as_str) == Some("direct_bridge");
        if !is_bridge {
            continue;
        }
        let Some(token) = non_empty_str(applied.get("token"))
            .or_else(|| col_token.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
        else {
            continue;
        };
        let connection_id = non_empty_str(applied.get("connection_id"))
            .or_else(|| non_empty_str(applied.get("direct_connection_id")))
            .unwrap_or_default();
        let default_model = non_empty_str(applied.get("model"));
        let tier_models: Option<TierModels> = applied
            .get("tiers")
            .and_then(|v| serde_json::from_value(v.clone()).ok());
        let caller_protocol = non_empty_str(applied.get("direct_caller_protocol"))
            .unwrap_or_else(|| super::caller_protocol_str_for_agent(&agent).to_string());
        let bridge_token_sha256 = sha256_bytes(&token);

        let Some(row) = (!connection_id.is_empty())
            .then(|| query_connection(conn, &connection_id))
            .flatten()
        else {
            let connection_name = non_empty_str(applied.get("connection_name")).unwrap_or_default();
            out.insert(
                agent.clone(),
                DirectBridgeTarget {
                    agent,
                    connection_id,
                    connection_name,
                    connection_slug: String::new(),
                    platform: String::new(),
                    kind: "api".to_string(),
                    slug: None,
                    secret: String::new(),
                    upstream_protocol: non_empty_str(applied.get("direct_upstream_protocol"))
                        .unwrap_or_default(),
                    caller_protocol,
                    upstream_base_url: non_empty_str(applied.get("direct_base_url"))
                        .unwrap_or_default(),
                    default_model,
                    tier_models,
                    unredacted: false,
                    blocking_budget: false,
                    bridge_token_sha256,
                    paused: false,
                    status: "missing".to_string(),
                    connection_exists: false,
                    models_json: Vec::new(),
                },
            );
            continue;
        };

        let upstream_protocol = non_empty_str(applied.get("direct_upstream_protocol"))
            .unwrap_or_else(|| {
                crate::connections::auth_protocol(&row.platform, row.protocol.as_deref()).to_string()
            });
        let conn_base = crate::connections::normalized_base(
            &row.platform,
            &row.kind,
            row.base_url.clone(),
        );
        let protocol_urls = crate::connections::parse_protocol_urls(row.protocol_urls_json.as_deref());
        let resolved_conn_base = crate::connections::resolve_protocol_url(
            &upstream_protocol,
            conn_base.as_deref(),
            &protocol_urls,
        );
        let upstream_base_url = resolved_conn_base
            .or_else(|| non_empty_str(applied.get("direct_base_url")))
            .map(|b| b.trim_end_matches('/').to_string())
            .filter(|b| !b.is_empty())
            .unwrap_or_else(|| default_official_base(&row.platform, &upstream_protocol).to_string());
        let blocking_budget = row.budget_action == "block"
            && (row.budget_daily_usd.is_some() || row.budget_monthly_usd.is_some())
            && crate::pricing::BillingMode::resolve(&row.billing_mode, &row.kind)
                != crate::pricing::BillingMode::Free;
        let models_json = row
            .models_json
            .as_deref()
            .and_then(|raw| serde_json::from_str::<Vec<String>>(raw).ok())
            .unwrap_or_default();
        let connection_slug = row
            .slug
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| row.name.clone());
        let paused = row.status == "paused";
        let secret = row.secret.unwrap_or_default();

        out.insert(
            agent.clone(),
            DirectBridgeTarget {
                agent,
                connection_id: row.id,
                connection_name: row.name,
                connection_slug,
                platform: row.platform,
                kind: row.kind,
                slug: row.slug,
                secret,
                upstream_protocol,
                caller_protocol,
                upstream_base_url,
                default_model,
                tier_models,
                unredacted: row.unredacted,
                blocking_budget,
                bridge_token_sha256,
                paused,
                status: row.status,
                connection_exists: true,
                models_json,
            },
        );
    }
    out
}
