//! 从本机既有配置导入供应商连接（P4.3，对齐 magpie 的 import apps + 第一期 Magpie 迁移）。
//!
//! 四个自动来源：Magpie（`~/.config/magpie/providers.json`，并支持手动选择便携目录或 `.magpie-backup` 备份）、
//! CC Switch（`~/.cc-switch/cc-switch.db` 或旧版 config.json）、
//! Claude Code（`~/.claude/settings.json` 的 env）、Codex（`~/.codex/config.toml` + auth.json）。
//!
//! 纪律（AGENTS.md §4 + magpie 同款）：
//! - **键不出后端**：`scan` 给前端的草稿只带掩码；`apply` 由后端重读原文（或从后端内存暂存）建连接，前端只回传 ref；
//! - **自己的接线不算**：指向本机回环网关（127.0.0.1 / localhost）或 `jolu-` 令牌的地址跳过；
//! - **只读原文**：导入绝不改写来源文件；落库由 `apply` 走既有连接创建路径；
//! - **后端去重提示**：按已存 API 连接的 `secret + base_url` 标记 `alreadyExists`，避免重复导入。

use rusqlite::Connection;
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use super::magpie_import::{self, SkippedItem};

fn home() -> Option<PathBuf> {
    crate::creds::home()
}

fn mask_key(key: &str) -> String {
    let key = key.trim();
    if key.len() <= 8 {
        "••••".into()
    } else {
        format!("••••••••{}", &key[key.len() - 4..])
    }
}

/// 网关地址判定：Jolu/Magpie 接线写进去的本机回环地址不是用户上游，跳过。
pub(crate) fn points_at_local_gateway(base: &str) -> bool {
    let lower = base.to_ascii_lowercase();
    lower.contains("127.0.0.1") || lower.contains("localhost")
}

fn normalize_url_key(url: &str) -> String {
    url.trim().trim_end_matches('/').to_ascii_lowercase()
}

/// 收集当前已落库的 API Key 连接 `(secret, normalized_base_url)`，仅供后端标记 `alreadyExists`，绝不外传。
pub(crate) fn existing_api_keys(conn: &Connection) -> HashSet<(String, String)> {
    let mut set = HashSet::new();
    let Ok(mut stmt) = conn.prepare(
        "SELECT secret, COALESCE(base_url, '') FROM connections WHERE kind = 'api' AND secret IS NOT NULL AND secret != ''",
    ) else {
        return set;
    };
    let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) else {
        return set;
    };
    for row in rows.flatten() {
        set.insert((row.0.trim().to_string(), normalize_url_key(&row.1)));
    }
    set
}

fn draft_to_json(d: &Draft, existing: &HashSet<(String, String)>) -> Value {
    let already_exists = existing.contains(&(d.key.trim().to_string(), normalize_url_key(&d.base_url)));
    json!({
        "reference": d.reference,
        "source": d.source,
        "from": d.from,
        "name": d.name,
        "baseUrl": d.base_url,
        "protocol": d.protocol,
        "keyMasked": mask_key(&d.key),
        "alreadyExists": already_exists,
        "kind": "api",
    })
}

fn draft(
    source: &'static str,
    from: String,
    reference: String,
    name: String,
    base_url: String,
    key: String,
    protocol: &'static str,
) -> Draft {
    Draft {
        reference,
        from,
        source,
        name,
        base_url,
        key,
        protocol,
    }
}

/// 扫描全部默认来源。单个来源失败不拖垮其它（错误进该来源的条目，UI 能展示原因）。
pub(crate) fn scan(conn: &Connection) -> Result<Value, String> {
    let existing = existing_api_keys(conn);
    let existing_sub = super::magpie_subscriptions::ExistingIdentities::load(conn, existing.clone());
    let mut out: Vec<Value> = Vec::new();
    let mut skipped: Vec<SkippedItem> = Vec::new();

    match magpie_import::scan_default() {
        Ok(magpie) => {
            for d in &magpie.drafts {
                out.push(draft_to_json(d, &existing));
            }
            for s in &magpie.sub_drafts {
                out.push(super::magpie_subscriptions::draft_to_json(s, &existing_sub));
            }
            skipped.extend(magpie.skipped);
        }
        Err(error) => out.push(json!({ "source": "magpie", "error": error })),
    }

    for (source, result) in [
        ("claude-code", scan_claude_code()),
        ("codex", scan_codex()),
        ("cc-switch", scan_cc_switch()),
    ] {
        match result {
            Ok(drafts) => {
                for d in &drafts {
                    out.push(draft_to_json(d, &existing));
                }
            }
            Err(error) => out.push(json!({ "source": source, "error": error })),
        }
    }
    Ok(json!({ "drafts": out, "skipped": skipped }))
}

/// 扫描用户手动选择的 Magpie 目录（便携版）或 `.magpie-backup` / `providers.json` 文件。
pub(crate) fn scan_magpie_custom(
    conn: &Connection,
    path: &Path,
    passphrase: Option<&str>,
) -> Result<Value, String> {
    let existing = existing_api_keys(conn);
    let existing_sub = super::magpie_subscriptions::ExistingIdentities::load(conn, existing.clone());
    let scan = magpie_import::scan_custom(path, passphrase)?;
    let mut drafts: Vec<Value> = scan.drafts.iter().map(|d| draft_to_json(d, &existing)).collect();
    drafts.extend(
        scan.sub_drafts
            .iter()
            .map(|s| super::magpie_subscriptions::draft_to_json(s, &existing_sub)),
    );
    Ok(json!({
        "drafts": drafts,
        "skipped": scan.skipped,
        "needsPassphrase": scan.needs_passphrase,
        "fromLabel": scan.from_label,
    }))
}

pub(crate) enum ApplyTarget {
    Api(Draft),
    Sub(super::magpie_subscriptions::SubDraft),
}

impl ApplyTarget {
    pub(crate) fn reference(&self) -> &str {
        match self {
            Self::Api(d) => &d.reference,
            Self::Sub(s) => &s.reference,
        }
    }

    pub(crate) fn display_name(&self) -> String {
        match self {
            Self::Api(d) => format!("{} · {}", source_label(d.source), d.name),
            Self::Sub(s) => s.name.clone(),
        }
    }
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ApplyFailure {
    pub reference: String,
    pub name: String,
    pub reason: String,
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ApplyResult {
    pub created: Vec<String>,
    pub failed: Vec<ApplyFailure>,
}

/// 在不持数据库连接的前提下，按引用重读原文或取出后端暂存条目。
pub(crate) fn resolve_apply_targets(references: &[String]) -> Result<Vec<ApplyTarget>, String> {
    let mut targets = Vec::with_capacity(references.len());
    let mut default_magpie: Option<magpie_import::MagpieScan> = None;
    for reference in references {
        let target = match reference.as_str() {
            r if r.starts_with("claude-code:") => ApplyTarget::Api(
                read_claude_code_one().ok_or("Claude Code 的来源已不可读")?,
            ),
            r if r.starts_with("codex:") => {
                ApplyTarget::Api(read_codex_one().ok_or("Codex 的来源已不可读")?)
            }
            r if r.starts_with("cc-switch:") => ApplyTarget::Api(
                read_cc_switch_one(&r["cc-switch:".len()..]).ok_or("CC Switch 的该条目已不存在")?,
            ),
            r if r.starts_with("magpie:default:") => {
                if default_magpie.is_none() {
                    default_magpie = magpie_import::scan_default().ok();
                }
                let draft = default_magpie
                    .as_ref()
                    .and_then(|s| s.drafts.iter().find(|d| d.reference == r).cloned())
                    .ok_or("Magpie 的该条目已不存在，请重新扫描")?;
                ApplyTarget::Api(draft)
            }
            r if r.starts_with("magpie-sub:default:") => {
                if default_magpie.is_none() {
                    default_magpie = magpie_import::scan_default().ok();
                }
                let sub = default_magpie
                    .as_ref()
                    .and_then(|s| s.sub_drafts.iter().find(|d| d.reference == r).cloned())
                    .ok_or("Magpie 的该订阅条目已不存在，请重新扫描")?;
                ApplyTarget::Sub(sub)
            }
            r if r.starts_with("magpie-staged:") => ApplyTarget::Api(
                magpie_import::read_staged_one(r)
                    .ok_or("Magpie 导入草稿已过期，请重新选择目录或备份文件")?,
            ),
            r if r.starts_with("magpie-sub-staged:") => ApplyTarget::Sub(
                magpie_import::read_staged_sub_one(r)
                    .ok_or("Magpie 订阅草稿已过期，请重新选择目录或备份文件")?,
            ),
            other => return Err(format!("不认识的导入引用：{other}")),
        };
        targets.push(target);
    }
    Ok(targets)
}

pub(crate) fn fetch_api_draft_models(draft: &Draft) -> Option<Vec<String>> {
    if crate::validation::isolated() {
        return None;
    }
    crate::connections::fetch_models("custom", Some(draft.protocol), &draft.base_url, &draft.key)
        .ok()
        .filter(|list| !list.is_empty())
}

pub(crate) fn commit_api_draft(
    conn: &Connection,
    draft: &Draft,
    fetched_models: Option<&[String]>,
    auto_serve: bool,
) -> Result<String, String> {
    let name = format!("{} · {}", source_label(draft.source), draft.name);
    let id = crate::connections::add_with_options(
        conn,
        crate::connections::NewConnection {
            service: None,
            platform: "custom".into(),
            kind: "api".into(),
            name: name.clone(),
            secret: Some(draft.key.clone()),
            base_url: Some(draft.base_url.clone()),
            model: None,
            effort: None,
            context_1m: None,
            protocol: Some(draft.protocol.into()),
            supported_protocols: None,
            protocol_urls: None,
            slug_base: Some(draft.name.clone()),
            edition: None,
        },
        auto_serve,
        fetched_models,
    )?;
    Ok(format!("{name}（{id}）"))
}

/// 同步兼容入口（供单元测试复用）：按引用落库。
#[cfg(test)]
pub(crate) fn apply(conn: &Connection, references: &[String], auto_serve: bool) -> Result<Vec<String>, String> {
    let targets = resolve_apply_targets(references)?;
    let mut created = Vec::new();
    for target in targets {
        match target {
            ApplyTarget::Api(draft) => {
                let models = fetch_api_draft_models(&draft);
                created.push(commit_api_draft(conn, &draft, models.as_deref(), auto_serve)?);
            }
            ApplyTarget::Sub(sub) => {
                let ready = super::magpie_handover::handover(&sub)?;
                created.push(super::magpie_handover::commit(conn, ready, auto_serve)?);
            }
        }
    }
    Ok(created)
}

fn source_label(source: &str) -> String {
    match source {
        "magpie" => "Magpie".into(),
        "claude-code" => "Claude Code".into(),
        "codex" => "Codex".into(),
        "cc-switch" => "CC Switch".into(),
        other => other.into(),
    }
}

// ── 通用草稿结构 ──

#[derive(Clone)]
pub(crate) struct Draft {
    pub(crate) reference: String,
    pub(crate) from: String,
    pub(crate) source: &'static str,
    pub(crate) name: String,
    pub(crate) base_url: String,
    pub(crate) key: String,
    pub(crate) protocol: &'static str,
}

// ── Claude Code ──

fn read_claude_code_one() -> Option<Draft> {
    scan_claude_code().ok().and_then(|mut drafts| drafts.pop())
}

fn scan_claude_code() -> Result<Vec<Draft>, String> {
    let path = home().map(|h| h.join(".claude").join("settings.json")).ok_or("无法定位用户目录")?;
    let text = std::fs::read_to_string(&path).map_err(|error| format!("Claude Code settings.json：{error}"))?;
    let value: Value = serde_json::from_str(&text).map_err(|error| format!("Claude Code settings.json 解析失败：{error}"))?;
    let base = value["env"]["ANTHROPIC_BASE_URL"].as_str().unwrap_or("").trim().to_string();
    let key = value["env"]["ANTHROPIC_AUTH_TOKEN"].as_str().unwrap_or("").trim().to_string();
    if base.is_empty() || key.is_empty() {
        return Err("Claude Code 的 env 里没有可导入的地址与令牌".into());
    }
    if points_at_local_gateway(&base) || key.starts_with("jolu-") {
        return Err("Claude Code 当前由 Jolu 接线，没有可导入的用户上游".into());
    }
    let protocol = if base.contains("/api/anthropic") || base.contains("anthropic.com") { "anthropic" } else { "openai" };
    Ok(vec![draft("claude-code", "Claude Code".into(), "claude-code:main".into(), "Claude Code 上游".into(), base, key, protocol)])
}

// ── Codex ──

fn read_codex_one() -> Option<Draft> {
    scan_codex().ok().and_then(|mut drafts| drafts.pop())
}

fn scan_codex() -> Result<Vec<Draft>, String> {
    let dir = home().map(|h| h.join(".codex")).ok_or("无法定位用户目录")?;
    let config = std::fs::read_to_string(dir.join("config.toml")).map_err(|error| format!("Codex config.toml：{error}"))?;
    let mut provider_id = String::new();
    for line in config.lines() {
        if let Some(rest) = line.trim().strip_prefix("model_provider") {
            if let Some(value) = rest.trim_start_matches(|c: char| c == ' ' || c == '=').trim().strip_prefix('"') {
                provider_id = value.trim_end_matches('"').to_string();
            }
        }
    }
    let mut base = String::new();
    if !provider_id.is_empty() {
        let needle = format!("[model_providers.{provider_id}]");
        if let Some(pos) = config.find(&needle) {
            for line in config[pos..].lines().skip(1) {
                if line.starts_with('[') { break; }
                if let Some(value) = line.trim().strip_prefix("base_url") {
                    base = value.trim_start_matches(|c: char| c == ' ' || c == '=').trim().trim_matches('"').to_string();
                    break;
                }
            }
        }
    }
    if base.is_empty() || points_at_local_gateway(&base) {
        return Err("Codex 当前没有可导入的用户上游（由 Jolu 接线或未配置）".into());
    }
    let key = std::fs::read_to_string(dir.join("auth.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|v| v.get("OPENAI_API_KEY").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default();
    if key.is_empty() {
        return Err("Codex auth.json 没有 OPENAI_API_KEY（可能是 ChatGPT 登录，不可导出）".into());
    }
    Ok(vec![draft("codex", "Codex".into(), "codex:main".into(), "Codex 上游".into(), base, key, "openai")])
}

// ── CC Switch ──

fn cc_switch_path() -> Option<PathBuf> {
    let dir = home()?.join(".cc-switch");
    let db = dir.join("cc-switch.db");
    if db.exists() { return Some(db); }
    let js = dir.join("config.json");
    if js.exists() { return Some(js); }
    None
}

fn scan_cc_switch() -> Result<Vec<Draft>, String> {
    let Some(path) = cc_switch_path() else { return Err("本机没有 CC Switch（~/.cc-switch）".into()) };
    let mut out = Vec::new();
    if path.extension().is_some_and(|e| e == "db") {
        out = scan_cc_switch_db(&path)?;
    } else {
        let text = std::fs::read_to_string(&path).map_err(|error| format!("CC Switch config.json：{error}"))?;
        let value: Value = serde_json::from_str(&text).map_err(|error| format!("CC Switch config.json 解析失败：{error}"))?;
        collect_cc_switch_json(&value, &mut out);
    }
    if out.is_empty() {
        return Err("CC Switch 里没有可导入的条目".into());
    }
    Ok(out)
}

fn scan_cc_switch_db(path: &PathBuf) -> Result<Vec<Draft>, String> {
    let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|error| format!("CC Switch 数据库只读打开失败：{error}"))?;
    let mut stmt = conn
        .prepare("SELECT id, app_type, name, settings_config FROM providers ORDER BY app_type, name")
        .map_err(|error| format!("CC Switch 数据库查询失败：{error}"))?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })
        .map_err(|error| error.to_string())?;
    let mut out = Vec::new();
    for row in rows {
        let (id, app_type, name, settings_config) = row.map_err(|error| error.to_string())?;
        let Ok(value) = serde_json::from_str::<Value>(&settings_config) else { continue };
        let base = value["env"]["ANTHROPIC_BASE_URL"].as_str().unwrap_or("").to_string();
        let key = value["env"]["ANTHROPIC_AUTH_TOKEN"].as_str().unwrap_or("").to_string();
        if base.is_empty() || key.is_empty() || points_at_local_gateway(&base) {
            continue;
        }
        let protocol = if base.contains("anthropic") { "anthropic" } else { "openai" };
        out.push(draft("cc-switch", format!("CC Switch · {app_type}"), format!("cc-switch:{id}"), name, base, key, protocol));
    }
    Ok(out)
}

fn collect_cc_switch_json(value: &Value, out: &mut Vec<Draft>) {
    if let Some(object) = value.as_object() {
        let base = object.get("ANTHROPIC_BASE_URL").and_then(Value::as_str).unwrap_or("");
        let key = object.get("ANTHROPIC_AUTH_TOKEN").and_then(Value::as_str).unwrap_or("");
        if !base.is_empty() && !key.is_empty() && !points_at_local_gateway(base) {
            let name = object
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("CC Switch 条目")
                .to_string();
            let protocol = if base.contains("anthropic") { "anthropic" } else { "openai" };
            out.push(draft("cc-switch", "CC Switch".into(), format!("cc-switch:json:{}", out.len()), name, base.to_string(), key.to_string(), protocol));
            return;
        }
        for child in object.values() {
            collect_cc_switch_json(child, out);
        }
    } else if let Some(array) = value.as_array() {
        for child in array {
            collect_cc_switch_json(child, out);
        }
    }
}

fn read_cc_switch_one(entry: &str) -> Option<Draft> {
    scan_cc_switch().ok()?.into_iter().find(|d| d.reference == format!("cc-switch:{entry}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_magpie_dir_marks_existing_connections_and_applies_staged_draft() {
        let deps = crate::proxy::test_support::bare_deps();
        {
            let conn = deps.db.lock().unwrap();
            conn.execute(
                "INSERT INTO connections(id,platform,kind,name,secret,masked,base_url,protocol,serve_enabled,created_ms,slug)
                 VALUES('c-1','custom','api','已有','sk-dup-12345678','****','https://api.deepseek.com/v1/','openai',1,1,'ds')",
                [],
            )
            .unwrap();
        }
        let dir = std::env::temp_dir().join(format!("jolu-magpie-dir-{}", std::process::id()));
        let data_dir = dir.join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::write(
            data_dir.join("providers.json"),
            r#"{"providers":[
                {"id":"deepseek","name":"DeepSeek","preset":"deepseek","key":"sk-dup-12345678"},
                {"id":"relay","name":"新中转","key":"sk-new-99998888","chat":"https://relay.invalid/v1"}
            ]}"#,
        )
        .unwrap();

        let conn = deps.db.lock().unwrap();
        let scanned = scan_magpie_custom(&conn, &dir, None).unwrap();
        let drafts = scanned["drafts"].as_array().unwrap();
        assert_eq!(drafts.len(), 2);
        assert_eq!(drafts[0]["alreadyExists"], true);
        assert_eq!(drafts[1]["alreadyExists"], false);
        assert!(drafts[1]["keyMasked"].as_str().unwrap().ends_with("8888"));
        assert!(!scanned.to_string().contains("sk-new-99998888"), "明文密钥绝不出现在扫描返回中");

        let new_ref = drafts[1]["reference"].as_str().unwrap().to_string();
        let created = apply(&conn, &[new_ref], true).unwrap();
        assert_eq!(created.len(), 1);
        assert!(created[0].starts_with("Magpie · 新中转（"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scans_phase2_subscriptions_without_providers_json_and_commits_zcode_plan() {
        let deps = crate::proxy::test_support::bare_deps();
        let conn = deps.db.lock().unwrap();
        let dir = std::env::temp_dir().join(format!("jolu-magpie-phase2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let future_ms = chrono::Utc::now().timestamp_millis() + 3_600_000;
        std::fs::write(
            dir.join("logins.json"),
            serde_json::json!([
                {
                    "agent": "codex",
                    "user": "codex@example.com",
                    "plan": "plus",
                    "auth": { "tokens": { "access_token": "at-codex-secret", "refresh_token": "rt-codex-secret-1111", "account_id": "acc-p2" } }
                },
                {
                    "agent": "claude",
                    "user": "claude@example.com",
                    "auth": { "claudeAiOauth": { "accessToken": "at-claude-secret", "refreshToken": "rt-claude-secret-2222", "expiresAt": future_ms, "scopes": ["user:profile"] } },
                    "profile": { "accountUuid": "uuid-p2", "organizationUuid": "org-p2", "emailAddress": "claude@example.com" }
                }
            ])
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            dir.join("plugin-auth.json"),
            serde_json::json!({
                "workbuddy": { "type": "oauth", "access": "wb-token-secret-3333", "uid": "uid-p2", "domain": "www.workbuddy.cn", "expires": future_ms },
                "zcode": { "type": "oauth", "refresh": serde_json::json!({ "site": "bigmodel", "key": "zk-plan-secret-4444", "plan": "pro" }).to_string() },
                "trae": { "type": "oauth", "access": "trae-skip" }
            })
            .to_string(),
        )
        .unwrap();

        let scanned = scan_magpie_custom(&conn, &dir, None).unwrap();
        let raw_json = scanned.to_string();
        for secret in ["rt-codex-secret-1111", "rt-claude-secret-2222", "wb-token-secret-3333", "zk-plan-secret-4444"] {
            assert!(!raw_json.contains(secret), "扫描结果绝不能泄露明文凭证：{secret}");
        }
        let drafts = scanned["drafts"].as_array().unwrap();
        assert_eq!(drafts.len(), 4);
        assert_eq!(scanned["skipped"].as_array().unwrap().len(), 1);
        let zcode_item = drafts.iter().find(|d| d["platform"] == "zcode").unwrap();
        assert_eq!(zcode_item["kind"], "api");
        assert_eq!(zcode_item["alreadyExists"], false);

        let zcode_ref = zcode_item["reference"].as_str().unwrap().to_string();
        let created = apply(&conn, &[zcode_ref], true).unwrap();
        assert_eq!(created.len(), 1);
        assert!(created[0].starts_with("Magpie · ZCode · 国内版"));

        let rescan = scan_magpie_custom(&conn, &dir, None).unwrap();
        let zcode_after = rescan["drafts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["platform"] == "zcode")
            .unwrap();
        assert_eq!(zcode_after["alreadyExists"], true);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
