//! 模型清单（只读）：把模型池里每个来源展开成 `<slug>/<model>`。
//! 只读数据库缓存，不打上游；拉取新清单仍由 `/v1/models` 负责。

use rusqlite::Connection;

#[derive(Debug, Clone, serde::Serialize)]
pub struct CatalogModel {
    pub id: String,
    pub source: String,
    pub slug: String,
    pub model: String,
    pub kind: String,
    /// 所属平台；来源级上限覆盖（model_overrides）按它 + model 匹配。
    /// 目录页不展示，序列化省略；旧消费方不受影响。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    pub status: String,
    /// models.dev 元数据（P4.2）：缓存缺失时为 None，前端不展示该列
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_window: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_output: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// 提供该模型的同厂商通道数（单通道为 1）。
    #[serde(default)]
    pub channel_count: usize,
}

pub(crate) fn connection_models(
    conn: &Connection,
    id: &str,
    platform: &str,
    kind: &str,
    default_model: Option<String>,
    models_json: Option<&str>,
) -> Vec<String> {
    if kind == "api" {
        let cached = models_json
            .and_then(|text| serde_json::from_str::<Vec<String>>(text).ok())
            .unwrap_or_default();
        if cached.is_empty() {
            default_model.into_iter().collect()
        } else {
            cached
        }
    } else if platform == "workbuddy" {
        crate::gateway::adapter::workbuddy::cached_models(conn, id).unwrap_or_default()
    } else if platform == "qoder" {
        crate::gateway::adapter::qoder::cached_models(conn, id).unwrap_or_default()
    } else if platform == "trae" {
        crate::gateway::adapter::trae_models::cached_models(conn, id).unwrap_or_default()
    } else if matches!(platform, "zcode" | "grok" | "gemini" | "croli" | "mimo" | "minimax" | "codearts" | "antigravity") {
        models_json
            .and_then(|text| serde_json::from_str::<Vec<String>>(text).ok())
            .unwrap_or_default()
    } else if platform == "codex" {
        let cached = models_json
            .and_then(|text| serde_json::from_str::<Vec<String>>(text).ok())
            .unwrap_or_default();
        if cached.is_empty() {
            crate::gateway::server::builtin_subscription_models(platform)
                .iter()
                .map(|model| model.to_string())
                .collect()
        } else {
            cached
        }
    } else {
        crate::gateway::server::builtin_subscription_models(platform)
            .iter()
            .map(|model| model.to_string())
            .collect()
    }
}

/// 指回本机网关自身的 API 连接 id（见 `wiring::is_self_upstream`）。
fn self_referencing_ids(conn: &Connection) -> rusqlite::Result<std::collections::HashSet<String>> {
    let mut stmt = conn.prepare("SELECT id, COALESCE(base_url, ''), COALESCE(secret, '') FROM connections WHERE kind = 'api' AND serve_enabled = 1")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
    let mut out = std::collections::HashSet::new();
    for (id, base, secret) in rows.flatten() {
        if crate::gateway::wiring::is_self_upstream(&base, &secret) {
            out.insert(id);
        }
    }
    Ok(out)
}

pub fn list(conn: &Connection) -> rusqlite::Result<Vec<CatalogModel>> {
    let order = crate::gateway::groups::source_order(conn);
    let pool_configs = crate::gateway::pools::load_configs(conn);
    let mut stmt = conn.prepare(
        "SELECT id, slug, pool_slug, name, platform, kind, model, status, models_json
         FROM connections WHERE serve_enabled = 1 AND slug IS NOT NULL AND slug != ''
         ORDER BY COALESCE(pool_rank, 0) ASC, created_ms ASC",
    )?;
    let mut rows: Vec<(
        String,
        String,
        Option<String>,
        String,
        String,
        String,
        Option<String>,
        String,
        Option<String>,
    )> = stmt
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // 与 `route::load_pool` 一致：指回本机网关自身的 API 连接不进目录（它的模型清单是网关自己的聚合，会层层叠前缀）
    let looping = self_referencing_ids(conn)?;
    rows.retain(|row| !looping.contains(&row.0));
    rows.sort_by_key(|row| order.get(&row.0).copied().unwrap_or((i64::MAX, i64::MAX)));

    let mut pool_counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (_, slug, pool_slug, _, _, _, _, _, _) in &rows {
        let eff = pool_slug.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(slug.as_str());
        *pool_counts.entry(eff.to_string()).or_insert(0) += 1;
    }

    let mut out: Vec<CatalogModel> = Vec::new();
    let mut index_by_id: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut seen_pools: Vec<(String, String, String, String)> = Vec::new();

    for (id, slug, pool_slug, source, platform, kind, default_model, status, models_json) in rows {
        let has_pool = pool_slug.as_deref().is_some_and(|s| !s.trim().is_empty());
        let effective_slug = pool_slug
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(slug.as_str())
            .to_string();
        let multi = pool_counts.get(&effective_slug).copied().unwrap_or(1) > 1;
        let display_source = if has_pool && multi {
            crate::gateway::pools::vendor_display_name(&effective_slug, &platform, &source)
        } else {
            source.clone()
        };
        if !seen_pools.iter().any(|(ps, _, _, _)| ps == &effective_slug) {
            seen_pools.push((effective_slug.clone(), display_source.clone(), platform.clone(), kind.clone()));
        }
        let cfg = pool_configs.get(&effective_slug);
        let models = connection_models(conn, &id, &platform, &kind, default_model, models_json.as_deref());
        for model in models {
            if cfg.is_some_and(|c| c.disabled_models.contains(&model)) {
                continue;
            }
            let full_id = format!("{effective_slug}/{model}");
            if let Some(&idx) = index_by_id.get(&full_id) {
                out[idx].channel_count += 1;
                if out[idx].status != "connected" && status == "connected" {
                    out[idx].status = "connected".into();
                }
                continue;
            }
            index_by_id.insert(full_id.clone(), out.len());
            out.push(CatalogModel {
                id: full_id,
                source: display_source.clone(),
                slug: effective_slug.clone(),
                model,
                kind: kind.clone(),
                platform: Some(platform.clone()),
                status: status.clone(),
                context_window: None,
                max_output: None,
                label: None,
                channel_count: 1,
            });
        }
    }

    for (pslug, display_source, platform, kind) in seen_pools {
        let Some(cfg) = pool_configs.get(&pslug) else { continue };
        let count = pool_counts.get(&pslug).copied().unwrap_or(1);
        for manual in &cfg.manual_models {
            if cfg.disabled_models.contains(manual) {
                continue;
            }
            let full_id = format!("{pslug}/{manual}");
            if index_by_id.contains_key(&full_id) {
                continue;
            }
            index_by_id.insert(full_id.clone(), out.len());
            out.push(CatalogModel {
                id: full_id,
                source: display_source.clone(),
                slug: pslug.clone(),
                model: manual.clone(),
                kind: kind.clone(),
                platform: Some(platform.clone()),
                status: "connected".into(),
                context_window: None,
                max_output: None,
                label: None,
                channel_count: count,
            });
        }
    }
    Ok(out)
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn trae_catalog_reads_fresh_bound_models_without_using_legacy_cache() {
        use sha2::{Digest, Sha256};
        let deps = crate::proxy::test_support::bare_deps();
        let secret = crate::provider_browser_auth::seal("trae-cache", &crate::provider_browser_auth::Credential::Trae {
            edition: "cn".into(), session: crate::trae_browser_auth::Session {
                token: "fixture".into(), host: "https://api.trae.cn".into(), expires_at: "2099-01-01T00:00:00Z".into(), account: None, user_id: "cache-user".into(),
            },
        }).unwrap();
        let cache = serde_json::json!({"credential_hash":format!("{:x}",Sha256::digest(secret.as_bytes())),"edition":"cn","fetched_ms":chrono::Utc::now().timestamp_millis(),"models":["account-model"]}).to_string();
        let conn = deps.db.lock().unwrap();
        conn.execute("INSERT INTO connections(id,platform,kind,name,secret,created_ms,slug,serve_enabled,models_json) VALUES('trae-cache','trae','auth','Trae',?1,1,'trae-cache',1,?2)", rusqlite::params![secret,cache]).unwrap();
        assert_eq!(super::list(&conn).unwrap().iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), vec!["trae-cache/account-model"]);
        conn.execute("UPDATE connections SET models_json='[\"unverified\"]' WHERE id='trae-cache'", []).unwrap();
        assert!(super::list(&conn).unwrap().is_empty());
    }
    #[test]
    fn subscription_catalog_uses_qoder_builtin_but_never_unverified_trae_model() {
        let deps = crate::proxy::test_support::bare_deps();
        let conn = deps.db.lock().unwrap();
        let secret = crate::provider_browser_auth::seal("qoder-source", &crate::provider_browser_auth::Credential::Qoder {
            edition: "cn".into(),
            session: crate::qoder_desktop::Session {
                token: "fixture-token".into(), refresh_token: None,
                expires_at: Some("2099-01-01T00:00:00Z".into()),
                account: None, user_id: Some("fixture-user".into()), machine_id: None,
            },
        }).unwrap();
        conn.execute("INSERT INTO connections(id,platform,kind,name,secret,created_ms,slug,serve_enabled) VALUES('qoder-source','qoder','auth','Qoder',?1,1,'qoder-source',1)", [secret]).unwrap();
        conn.execute("INSERT INTO connections(id,platform,kind,name,created_ms,slug,serve_enabled,models_json) VALUES('trae-source','trae','auth','Trae',2,'trae-source',1,'[\"unverified-cache\"]')", []).unwrap();
        let list = super::list(&conn).unwrap();
        // 从未读到账号列表：Qoder 国内版内置清单（2026-11-14 同步的官方阵容快照）
        let qoder_ids: Vec<String> = list.iter().filter(|v| v.slug == "qoder-source").map(|v| v.id.clone()).collect();
        assert_eq!(qoder_ids, vec![
            "qoder-source/fast", "qoder-source/qmodel_latest", "qoder-source/qmodel_38max", "qoder-source/qfmodel",
            "qoder-source/dmodel", "qoder-source/dfmodel", "qoder-source/gmodel", "qoder-source/gfmodel",
            "qoder-source/kmodel_latest", "qoder-source/kmodel", "qoder-source/jmodel", "qoder-source/mmodel",
        ]);
        conn.execute("UPDATE connections SET model='explicit-model' WHERE id='trae-source'", []).unwrap();
        let list = super::list(&conn).unwrap();
        assert!(!list.iter().any(|v| v.id == "trae-source/explicit-model"), "无授权不能退回手填模型冒充可用来源");
        let trae_secret = crate::provider_browser_auth::seal("trae-source", &crate::provider_browser_auth::Credential::Trae {
            edition: "cn".into(), session: crate::trae_browser_auth::Session {
                token: "fixture".into(), host: "https://api.trae.cn".into(), expires_at: "2099-01-01T00:00:00Z".into(), account: None, user_id: "fixture-user".into(),
            },
        }).unwrap();
        conn.execute("UPDATE connections SET secret=?1 WHERE id='trae-source'", [trae_secret]).unwrap();
        let list = super::list(&conn).unwrap();
        assert!(!list.iter().any(|v| v.id == "trae-source/explicit-model"), "仅有授权和手填 ID 不能替代账号目录路由");
        assert!(!list.iter().any(|v| v.model == "unverified-cache"));
    }

    #[test]
    fn codex_catalog_prefers_cached_models_and_falls_back_to_builtin() {
        let deps = crate::proxy::test_support::bare_deps();
        let conn = deps.db.lock().unwrap();
        conn.execute(
            "INSERT INTO connections(id,platform,kind,name,created_ms,slug,serve_enabled) VALUES('codex-empty','codex','auth','Codex',1,'codex-empty',1)",
            [],
        ).unwrap();
        let fallback_ids: Vec<String> = super::list(&conn)
            .unwrap()
            .into_iter()
            .filter(|v| v.slug == "codex-empty")
            .map(|v| v.model)
            .collect();
        assert_eq!(fallback_ids, vec!["gpt-6.3-astra", "gpt-6.2-sol", "gpt-5.3-codex"]);

        conn.execute(
            "UPDATE connections SET models_json='[\"gpt-6.2-sol\",\"gpt-6.2-astra\"]' WHERE id='codex-empty'",
            [],
        ).unwrap();
        let cached_ids: Vec<String> = super::list(&conn)
            .unwrap()
            .into_iter()
            .filter(|v| v.slug == "codex-empty")
            .map(|v| v.model)
            .collect();
        assert_eq!(cached_ids, vec!["gpt-6.2-sol", "gpt-6.2-astra"]);
    }
}

/// 合并用的元数据查询：给模型名，返回可选元数据。
pub type MetaLookup<'a> = dyn Fn(&str) -> Option<crate::gateway::models_dev::ModelMeta> + 'a;

/// 列出模型目录，并并入 `models.dev` 元数据与来源级上限覆盖。
pub fn list_with_meta(conn: &Connection, meta: &MetaLookup<'_>) -> Result<Vec<CatalogModel>, String> {
    let mut out = list(conn).map_err(|error| error.to_string())?;
    if let Ok(groups) = crate::gateway::routing_groups::list(conn) {
        let mut hidden: std::collections::HashSet<String> = std::collections::HashSet::new();
        for group in &groups {
            if !group.hide_members {
                continue;
            }
            for member in &group.members {
                if member.slug != "group" && !member.slug.starts_with("group/") {
                    let (base_model, _) = crate::gateway::member_effort::split(&member.model);
                    hidden.insert(format!("{}/{base_model}", member.slug));
                }
            }
        }
        if !hidden.is_empty() {
            out.retain(|entry| !hidden.contains(&entry.id));
        }
        for group in groups {
            out.push(CatalogModel {
                id: format!("group/{}", group.slug),
                source: group.name,
                slug: "group".into(),
                model: group.slug,
                kind: "group".into(),
                platform: None,
                status: "connected".into(),
                context_window: None,
                max_output: None,
                label: None,
                channel_count: group.members.len(),
            });
        }
    }
    for entry in out.iter_mut() {
        if let Some(meta) = meta(&entry.model) {
            merge_meta(entry, &meta);
        }
        if let Some(platform) = entry.platform.as_deref() {
            if let Some(over) = crate::gateway::model_overrides::lookup(platform, &entry.model) {
                crate::gateway::model_overrides::apply(entry, over);
            }
        }
    }
    Ok(out)
}

fn merge_meta(entry: &mut CatalogModel, meta: &crate::gateway::models_dev::ModelMeta) {
    entry.context_window = Some(meta.context_window).filter(|value| *value > 0);
    entry.max_output = Some(meta.max_output).filter(|value| *value > 0);
    entry.label = Some(meta.label.clone()).filter(|label| !label.is_empty());
}

#[cfg(test)]
mod meta_merge_tests {
    use super::*;
    use crate::gateway::models_dev::ModelMeta;

    fn database() -> (Connection, std::path::PathBuf) {
        let path = std::env::temp_dir().join(format!(
            "jolu-catalog-svc-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        (crate::db::open(&path).unwrap(), path)
    }

    /// 已经膨胀的自引用连接：模型池跳过了它，目录也不能再展示 / 写进工具配置它的模型。
    #[test]
    fn self_referencing_connection_is_left_out_of_the_catalog() {
        let (conn, path) = database();
        for (id, slug, secret, base) in [
            ("self", "claude", "jolu-claude-code.19fcc65e", "http://127.0.0.1:12731"),
            ("real", "deepseek", "sk-real", "https://api.deepseek.com"),
        ] {
            conn.execute(
                "INSERT INTO connections(id,platform,kind,name,secret,masked,base_url,protocol,serve_enabled,created_ms,slug,models_json)
                 VALUES(?1,'custom','api',?1,?2,'k',?3,'openai',1,1,?4,'[\"m1\"]')",
                rusqlite::params![id, secret, base, slug],
            )
            .unwrap();
        }
        let ids: Vec<String> = list(&conn).unwrap().into_iter().map(|m| m.id).collect();
        assert!(ids.iter().all(|id| !id.starts_with("claude/")), "{ids:?}");
        assert!(ids.iter().any(|id| id.starts_with("deepseek/")), "{ids:?}");
        drop(conn);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn no_meta_lookup_leaves_catalog_untouched() {
        let (conn, path) = database();
        let without = list_with_meta(&conn, &|_| None).unwrap();
        assert_eq!(without.len(), 0, "空库没有模型");
        drop(conn);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn meta_merge_skips_zero_and_empty_values() {
        let mut entry = CatalogModel {
            id: "src/glm-5.3".into(),
            source: "来源".into(),
            slug: "src".into(),
            model: "glm-5.3".into(),
            kind: "api".into(),
            platform: Some("workbuddy".into()),
            status: "connected".into(),
            context_window: None,
            max_output: None,
            label: None,
            channel_count: 1,
        };
        let meta = ModelMeta {
            context_window: 0,
            max_output: 0,
            label: String::new(),
            description: String::new(),
            ..Default::default()
        };
        merge_meta(&mut entry, &meta);
        assert_eq!(entry.context_window, None, "0 当作没给");
        assert_eq!(entry.max_output, None);
        assert_eq!(entry.label, None, "空串当作没给");
    }

    #[test]
    fn meta_merge_applies_real_values() {
        let mut entry = CatalogModel {
            id: "src/glm-5.3".into(),
            source: "来源".into(),
            slug: "src".into(),
            model: "glm-5.3".into(),
            kind: "api".into(),
            platform: Some("workbuddy".into()),
            status: "connected".into(),
            context_window: None,
            max_output: None,
            label: None,
            channel_count: 1,
        };
        let meta = ModelMeta {
            context_window: 128_000,
            max_output: 8_192,
            label: "GLM-5.3".into(),
            description: String::new(),
            ..Default::default()
        };
        merge_meta(&mut entry, &meta);
        assert_eq!(entry.context_window, Some(128_000));
        assert_eq!(entry.max_output, Some(8_192));
        assert_eq!(entry.label.as_deref(), Some("GLM-5.3"));
    }
}
