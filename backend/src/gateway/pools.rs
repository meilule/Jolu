//! 厂商模型池（同厂商多账号 / 多 Key 自动合并、先后顺序与模型启停）。

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PoolModelConfig {
    pub disabled_models: HashSet<String>,
    pub manual_models: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PoolChannelView {
    pub connection_id: String,
    pub slug: String,
    pub name: String,
    pub kind: String,
    pub masked: String,
    pub account_email: Option<String>,
    pub status: String,
    pub cred_key: String,
    pub rank: i64,
    pub cooldown_remaining_ms: u64,
    pub is_default: bool,
    pub active_sessions: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct PoolModelView {
    pub id: String,
    pub model: String,
    pub label: Option<String>,
    pub context_window: Option<i64>,
    pub enabled: bool,
    pub manual: bool,
    pub avg_duration_ms: Option<i64>,
    pub channel_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct VendorPoolView {
    pub pool_slug: String,
    pub vendor_name: String,
    pub platform: String,
    pub kind: String,
    pub is_default: bool,
    pub primary_connection_id: String,
    pub channels: Vec<PoolChannelView>,
    pub models: Vec<PoolModelView>,
}

pub fn load_configs(conn: &Connection) -> HashMap<String, PoolModelConfig> {
    let mut out = HashMap::new();
    let Ok(mut stmt) = conn.prepare(
        "SELECT pool_slug, disabled_models_json, manual_models_json FROM vendor_pools",
    ) else {
        return out;
    };
    let Ok(rows) = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    }) else {
        return out;
    };
    for row in rows.flatten() {
        let disabled: Vec<String> = serde_json::from_str(&row.1).unwrap_or_default();
        let manual: Vec<String> = serde_json::from_str(&row.2).unwrap_or_default();
        out.insert(
            row.0,
            PoolModelConfig {
                disabled_models: disabled.into_iter().collect(),
                manual_models: manual,
            },
        );
    }
    out
}

pub fn set_models(
    conn: &Connection,
    pool_slug: &str,
    disabled_models: &[String],
    manual_models: &[String],
) -> Result<(), String> {
    let pool_slug = pool_slug.trim().to_ascii_lowercase();
    if !crate::gateway::identity::valid_slug(&pool_slug) {
        return Err("厂商池标识无效".into());
    }
    let mut clean_disabled: Vec<String> = Vec::new();
    for item in disabled_models {
        let trimmed = item.trim();
        if !trimmed.is_empty() && !clean_disabled.iter().any(|x| x == trimmed) {
            clean_disabled.push(trimmed.to_string());
        }
    }
    let mut clean_manual: Vec<String> = Vec::new();
    for item in manual_models {
        let trimmed = crate::gateway::model_name::validate_manual_pool_model(&pool_slug, item)?;
        if !clean_manual.iter().any(|x| x == &trimmed) {
            clean_manual.push(trimmed);
        }
    }
    let disabled_json = serde_json::to_string(&clean_disabled).map_err(|e| e.to_string())?;
    let manual_json = serde_json::to_string(&clean_manual).map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO vendor_pools(pool_slug, disabled_models_json, manual_models_json)
         VALUES(?1, ?2, ?3)
         ON CONFLICT(pool_slug) DO UPDATE SET
           disabled_models_json = excluded.disabled_models_json,
           manual_models_json = excluded.manual_models_json",
        params![pool_slug, disabled_json, manual_json],
    )
    .map_err(|e| e.to_string())?;
    crate::gateway::runtime_state::invalidate_global();
    Ok(())
}

pub fn set_model_enabled(
    conn: &Connection,
    pool_slug: &str,
    model: &str,
    enabled: bool,
) -> Result<(), String> {
    let trimmed = model.trim();
    if trimmed.is_empty() {
        return Err("模型名不能为空".into());
    }
    let cfg = load_configs(conn).remove(&pool_slug.trim().to_ascii_lowercase()).unwrap_or_default();
    let mut disabled: Vec<String> = cfg.disabled_models.into_iter().collect();
    disabled.sort();
    if enabled {
        disabled.retain(|m| m != trimmed);
    } else if !disabled.iter().any(|m| m == trimmed) {
        disabled.push(trimmed.to_string());
    }
    set_models(conn, pool_slug, &disabled, &cfg.manual_models)
}

pub fn set_all_models(
    conn: &Connection,
    pool_slug: &str,
    enabled: bool,
) -> Result<(), String> {
    let normalized = pool_slug.trim().to_ascii_lowercase();
    let cfg = load_configs(conn).remove(&normalized).unwrap_or_default();
    if enabled {
        return set_models(conn, &normalized, &[], &cfg.manual_models);
    }
    let mut all_models: Vec<String> = cfg.manual_models.clone();
    let pools = overview(conn, None, &|_| 0, &|_| 0, &|_| None)?;
    if let Some(pool) = pools.into_iter().find(|p| p.pool_slug == normalized) {
        for m in pool.models {
            if !all_models.contains(&m.model) {
                all_models.push(m.model);
            }
        }
    }
    set_models(conn, &normalized, &all_models, &cfg.manual_models)
}

pub fn add_manual_model(
    conn: &Connection,
    pool_slug: &str,
    model: &str,
) -> Result<(), String> {
    let normalized = pool_slug.trim().to_ascii_lowercase();
    let trimmed = crate::gateway::model_name::validate_manual_pool_model(&normalized, model)?;
    let mut cfg = load_configs(conn).remove(&normalized).unwrap_or_default();
    cfg.disabled_models.remove(&trimmed);
    if !cfg.manual_models.iter().any(|m| m == &trimmed) {
        cfg.manual_models.push(trimmed);
    }
    let mut disabled: Vec<String> = cfg.disabled_models.into_iter().collect();
    disabled.sort();
    set_models(conn, &normalized, &disabled, &cfg.manual_models)
}

/// 将指定账号调到所属厂商池的第 1 顺位，其余同池连接顺延编号。
pub fn prioritize_connection(conn: &Connection, connection_id: &str) -> Result<String, String> {
    let target: Option<(String, Option<String>, Option<String>, Option<String>)> = conn
        .query_row(
            "SELECT platform, base_url, slug, pool_slug FROM connections WHERE id = ?1",
            [connection_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let Some((platform, base_url, slug, pool_slug)) = target else {
        return Err("账号不存在".into());
    };
    let effective = effective_pool_slug(&platform, base_url.as_deref(), slug.as_deref(), pool_slug.as_deref());
    let peers: Vec<String> = {
        let mut stmt = conn
            .prepare(
                "SELECT id, platform, base_url, slug, pool_slug FROM connections
                 ORDER BY COALESCE(pool_rank, 0) ASC, created_ms ASC, id ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        rows.flatten()
            .filter(|(_, p, b, s, ps)| {
                effective_pool_slug(p, b.as_deref(), s.as_deref(), ps.as_deref()) == effective
            })
            .map(|(id, _, _, _, _)| id)
            .collect()
    };
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "UPDATE connections SET pool_rank = 0, pool_slug = ?2 WHERE id = ?1",
        params![connection_id, effective],
    )
    .map_err(|e| e.to_string())?;
    let mut rank = 1_i64;
    for peer_id in peers {
        if peer_id == connection_id {
            continue;
        }
        tx.execute(
            "UPDATE connections SET pool_rank = ?2, pool_slug = COALESCE(NULLIF(pool_slug, ''), ?3) WHERE id = ?1",
            params![peer_id, rank, effective],
        )
        .map_err(|e| e.to_string())?;
        rank += 1;
    }
    tx.commit().map_err(|e| e.to_string())?;
    crate::gateway::runtime_state::invalidate_global();
    Ok(effective)
}

pub fn effective_pool_slug(
    platform: &str,
    base_url: Option<&str>,
    slug: Option<&str>,
    pool_slug: Option<&str>,
) -> String {
    if let Some(ps) = pool_slug.map(str::trim).filter(|s| !s.is_empty()) {
        return ps.to_string();
    }
    if let Some(s) = slug.map(str::trim).filter(|s| !s.is_empty()) {
        return s.to_string();
    }
    crate::gateway::identity::pool_slug_for(platform, base_url, slug)
}

pub fn vendor_display_name(pool_slug: &str, platform: &str, fallback_name: &str) -> String {
    match pool_slug {
        "claude" => "Claude".into(),
        "codex" => "Codex".into(),
        "gemini" => "Gemini".into(),
        "grok" => "Grok".into(),
        "opencode" => "OpenCode".into(),
        "zcode" => "ZCode".into(),
        "qoder" => "Qoder".into(),
        "workbuddy" => "WorkBuddy".into(),
        "trae" => "Trae".into(),
        "deepseek" => "DeepSeek".into(),
        "kimi" => "Kimi".into(),
        "minimax" => "MiniMax".into(),
        "codearts" => "华为云码道 / MaaS".into(),
        "antigravity" => "Antigravity".into(),
        "stepfun" => "StepFun".into(),
        "qwen" => "Qwen".into(),
        "openrouter" => "OpenRouter".into(),
        "together" => "Together".into(),
        "fireworks" => "Fireworks".into(),
        "siliconflow" => "SiliconFlow".into(),
        "groq" => "Groq".into(),
        "ollama" => "Ollama".into(),
        "croli" => "Croli".into(),
        "mimo" => "小米 MiMo".into(),
        "lmstudio" => "LM Studio".into(),
        _ if platform != "custom" => platform.to_string(),
        _ => fallback_name.to_string(),
    }
}

pub fn overview(
    conn: &Connection,
    default_connection: Option<&str>,
    cooldown_ms_of: &dyn Fn(&str) -> u64,
    sessions_of: &dyn Fn(&str) -> usize,
    meta_lookup: &crate::gateway::catalog::MetaLookup<'_>,
) -> Result<Vec<VendorPoolView>, String> {
    let configs = load_configs(conn);
    let latencies = recent_model_latencies(conn);
    let mut stmt = conn
        .prepare(
            "SELECT id, slug, pool_slug, COALESCE(pool_rank, 0), name, platform, kind, masked, account_email, base_url, model, status, account_fp, models_json
             FROM connections
             WHERE serve_enabled = 1 AND slug IS NOT NULL AND slug != ''
             ORDER BY COALESCE(pool_rank, 0) ASC, created_ms ASC, id ASC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, Option<String>>(8)?,
                r.get::<_, Option<String>>(9)?,
                r.get::<_, Option<String>>(10)?,
                r.get::<_, String>(11)?,
                r.get::<_, Option<String>>(12)?,
                r.get::<_, Option<String>>(13)?,
            ))
        })
        .map_err(|e| e.to_string())?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|e| e.to_string())?;

    let mut order: Vec<String> = Vec::new();
    let mut grouped: BTreeMap<String, (String, String, Vec<PoolChannelView>, Vec<(String, Vec<String>)>)> = BTreeMap::new();

    for (id, slug, pool_slug, pool_rank, name, platform, kind, masked, account_email, base_url, default_model, status, account_fp, models_json) in rows {
        let pslug = effective_pool_slug(&platform, base_url.as_deref(), Some(&slug), pool_slug.as_deref());
        if !order.contains(&pslug) {
            order.push(pslug.clone());
        }
        let cred_key = account_fp.unwrap_or_else(|| format!("id:{id}"));
        let cooldown_remaining_ms = cooldown_ms_of(&cred_key);
        let active_sessions = sessions_of(&id);
        let conn_models = crate::gateway::catalog::connection_models(
            conn,
            &id,
            &platform,
            &kind,
            default_model,
            models_json.as_deref(),
        );
        let bucket = grouped
            .entry(pslug.clone())
            .or_insert_with(|| (platform.clone(), name.clone(), Vec::new(), Vec::new()));
        let rank = if pool_rank > 0 { pool_rank } else { bucket.2.len() as i64 };
        let is_default = default_connection == Some(id.as_str());
        bucket.2.push(PoolChannelView {
            connection_id: id.clone(),
            slug,
            name,
            kind,
            masked,
            account_email,
            status,
            cred_key,
            rank,
            cooldown_remaining_ms,
            is_default,
            active_sessions,
        });
        bucket.3.push((id, conn_models));
    }

    let mut out = Vec::new();
    for pslug in order {
        let Some((platform, first_name, channels, model_sets)) = grouped.remove(&pslug) else {
            continue;
        };
        let cfg = configs.get(&pslug).cloned().unwrap_or_default();
        let models = build_pool_models(
            &pslug,
            &platform,
            channels.len(),
            &model_sets,
            &cfg,
            &latencies,
            meta_lookup,
        );
        let is_default = channels.iter().any(|ch| ch.is_default);
        let primary_connection_id = channels
            .first()
            .map(|ch| ch.connection_id.clone())
            .unwrap_or_default();
        let kind = if channels.iter().any(|ch| ch.kind == "auth") {
            "auth".into()
        } else {
            channels.first().map(|ch| ch.kind.clone()).unwrap_or_else(|| "api".into())
        };
        let vendor_name = vendor_display_name(&pslug, &platform, &first_name);
        out.push(VendorPoolView {
            pool_slug: pslug,
            vendor_name,
            platform,
            kind,
            is_default,
            primary_connection_id,
            channels,
            models,
        });
    }
    Ok(out)
}

fn build_pool_models(
    pslug: &str,
    platform: &str,
    channel_total: usize,
    model_sets: &[(String, Vec<String>)],
    cfg: &PoolModelConfig,
    latencies: &HashMap<(String, String), i64>,
    meta_lookup: &crate::gateway::catalog::MetaLookup<'_>,
) -> Vec<PoolModelView> {
    let mut model_order: Vec<String> = Vec::new();
    let mut counts: HashMap<String, usize> = HashMap::new();
    for (_, list) in model_sets {
        for m in list {
            if !model_order.contains(m) {
                model_order.push(m.clone());
            }
            *counts.entry(m.clone()).or_insert(0) += 1;
        }
    }
    let manual_set: HashSet<String> = cfg.manual_models.iter().cloned().collect();
    for m in &cfg.manual_models {
        if !model_order.contains(m) {
            model_order.push(m.clone());
        }
        counts.entry(m.clone()).or_insert_with(|| channel_total.max(1));
    }
    model_order
        .into_iter()
        .map(|model| {
            let meta = meta_lookup(&model);
            let label = meta
                .as_ref()
                .map(|m| m.label.clone())
                .filter(|s| !s.is_empty());
            let context_window = meta
                .map(|m| m.context_window)
                .filter(|v| *v > 0)
                .or_else(|| {
                    crate::gateway::model_overrides::lookup(platform, &model)
                        .and_then(|o| o.context_window)
                });
            let avg_duration_ms = latencies.get(&(pslug.to_string(), model.clone())).copied();
            PoolModelView {
                id: format!("{pslug}/{model}"),
                label,
                context_window,
                enabled: !cfg.disabled_models.contains(&model),
                manual: manual_set.contains(&model),
                avg_duration_ms,
                channel_count: counts.get(&model).copied().unwrap_or(1),
                model,
            }
        })
        .collect()
}

fn recent_model_latencies(conn: &Connection) -> HashMap<(String, String), i64> {
    let mut out = HashMap::new();
    let Ok(mut stmt) = conn.prepare(
        "SELECT requested_model, duration_ms FROM gateway_route_log
         WHERE result = 'ok' AND duration_ms IS NOT NULL AND duration_ms > 0
         ORDER BY id DESC LIMIT 300",
    ) else {
        return out;
    };
    let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))) else {
        return out;
    };
    for (req_model, dur) in rows.flatten() {
        if let Some((slug, model)) = crate::gateway::route::split_model_id(&req_model) {
            out.entry((slug.to_string(), model.to_string())).or_insert(dur);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prioritize_and_model_toggles_persist_and_merge_same_vendor_keys() {
        let path = std::env::temp_dir().join(format!(
            "jolu-pools-test-{}-{}.db",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let conn = crate::db::open(&path).unwrap();
        conn.execute(
            "INSERT INTO connections(id,platform,kind,name,secret,masked,base_url,protocol,serve_enabled,created_ms,slug,pool_slug,models_json)
             VALUES('k1','custom','api','主用 Key','sk-1','sk-****1','https://api.deepseek.com/v1','openai',1,10,'deepseek-1','deepseek','[\"deepseek-v4-pro\",\"deepseek-chat\"]')",
            [],
        ).unwrap();
        conn.execute(
            "INSERT INTO connections(id,platform,kind,name,secret,masked,base_url,protocol,serve_enabled,created_ms,slug,pool_slug,models_json)
             VALUES('k2','custom','api','备用 Key','sk-2','sk-****2','https://api.deepseek.com/v1','openai',1,20,'deepseek-2','deepseek','[\"deepseek-v4-pro\",\"deepseek-r1\"]')",
            [],
        ).unwrap();

        set_models(&conn, "deepseek", &["deepseek-r1".into()], &["deepseek-v4-lite".into()]).unwrap();
        prioritize_connection(&conn, "k2").unwrap();

        let pools = overview(&conn, Some("k2"), &|_| 4500, &|_| 2, &|_| None).unwrap();
        assert_eq!(pools.len(), 1, "同厂商两把 Key 应合并为 1 个厂商池");
        let ds = &pools[0];
        assert_eq!(ds.pool_slug, "deepseek");
        assert_eq!(ds.kind, "api");
        assert!(ds.is_default);
        assert_eq!(ds.channels[0].connection_id, "k2", "k2 应排到第 1 位");
        assert_eq!(ds.channels[0].cooldown_remaining_ms, 4500);
        assert!(ds.channels[0].is_default);
        assert_eq!(ds.channels[1].connection_id, "k1");
        assert_eq!(ds.models.len(), 4);
        assert!(ds.models.iter().find(|m| m.model == "deepseek-r1").is_some_and(|m| !m.enabled));
        assert!(ds.models.iter().find(|m| m.model == "deepseek-v4-lite").is_some_and(|m| m.manual && m.enabled));

        set_all_models(&conn, "deepseek", false).unwrap();
        let disabled_all = overview(&conn, None, &|_| 0, &|_| 0, &|_| None).unwrap();
        assert!(disabled_all[0].models.iter().all(|m| !m.enabled));

        set_model_enabled(&conn, "deepseek", "deepseek-chat", true).unwrap();
        add_manual_model(&conn, "deepseek", "deepseek-v5-preview").unwrap();
        let partial = overview(&conn, None, &|_| 0, &|_| 0, &|_| None).unwrap();
        assert!(partial[0].models.iter().find(|m| m.model == "deepseek-chat").is_some_and(|m| m.enabled));
        assert!(partial[0].models.iter().find(|m| m.model == "deepseek-v5-preview").is_some_and(|m| m.enabled && m.manual));

        let json = serde_json::to_value(&partial[0]).unwrap();
        assert!(json["channels"][0].get("cooldown_remaining_ms").is_some());
        assert!(json["channels"][0].get("rank").is_some());
        assert!(json["models"][0].get("avg_duration_ms").is_some());

        drop(conn);
        let _ = std::fs::remove_file(path);
    }
}
