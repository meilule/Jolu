//! Croli 桌面端里跑的 Claude Code / Codex 会话，归到对应的 Croli 账号。
//!
//! Croli 用自己的环境变量把内置 Claude Code / Codex 指到 `ds.croli.net`，会话日志照常写进
//! `~/.claude` / `~/.codex`，采集器按工具平台入库，却看不出这些请求走的是哪个账号。
//! Croli 的 `croli.db` 记着每个会话的原工具会话 ID（`conversation.external_id`）和逐轮用量时间
//! （`token_usage_turn.occurred_at`），这里只读它：落在该会话用量时间窗内、尚未归属、模型名
//! 不是 Jolu 网关写法（`来源/模型`）的请求，标记到唯一匹配的 Croli 连接上。
//!
//! 只认现在的设置：Croli 里某个工具当前指向非 Croli 的服务时不归；登录的 Croli 账号在 Jolu
//! 里没有对应连接、或匹配到多条时也不归（误归因比漏归因代价大）。不读写 Croli 的凭据文件内容以外的任何东西，
//! 凭据只在内存里比对、不记录。

use std::path::Path;
use std::sync::Mutex;

use rusqlite::{params, Connection, OpenFlags, OptionalExtension};

/// 写进 `requests.attribution_source` 的来源标记，归因时按「推断」档展示。
pub(crate) const SOURCE: &str = "croli_client";
const CROLI_HOST: &str = "ds.croli.net";
/// 会话时间窗两端放宽的毫秒数：Croli 的轮次时间与日志行时间来自同一份记录，留一点余量即可
const SLACK_MS: i64 = 2_000;
/// Croli 数据没变时最多每 2 分钟复查一次（本机日志可能晚于 Croli 入库）
const RECHECK_MS: i64 = 120_000;
/// 任何情况下两次同步至少相隔 15 秒
const MIN_GAP_MS: i64 = 15_000;

static LAST: Mutex<Option<(String, i64)>> = Mutex::new(None);

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ClientSession {
    pub platform: &'static str,
    pub session_id: String,
    pub start_ms: i64,
    pub end_ms: i64,
}

/// 采集扫描之后调用。返回本次新归属的请求数。
pub(crate) fn sync(conn: &Connection) -> usize {
    if crate::validation::isolated() {
        return 0;
    }
    let Some((auth, auth_path)) = crate::croli_quota::read_desktop_auth() else { return 0 };
    let Some(dir) = auth_path.parent() else { return 0 };
    let db_path = dir.join("croli.db");
    let Some(signature) = signature(&db_path) else { return 0 };
    let now = chrono::Utc::now().timestamp_millis();
    if let Ok(mut last) = LAST.lock() {
        if let Some((seen, at)) = last.as_ref() {
            if now - at < MIN_GAP_MS || (seen == &signature && now - at < RECHECK_MS) {
                return 0;
            }
        }
        *last = Some((signature, now));
    }
    let Ok(client) = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX) else {
        return 0;
    };
    let _ = client.busy_timeout(std::time::Duration::from_millis(200));
    let Ok(setup) = read_setup(&client) else { return 0 };
    let Some(connection_id) = matching_connection(conn, &auth.user_id, &setup.tokens) else { return 0 };
    let Ok(sessions) = read_sessions(&client, &setup.agents_via_croli) else { return 0 };
    attribute(conn, &connection_id, &sessions).unwrap_or(0)
}

fn signature(db_path: &Path) -> Option<String> {
    let stamp = |path: &Path| {
        std::fs::metadata(path).ok().map(|m| {
            let modified = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis());
            format!("{}:{modified}", m.len())
        })
    };
    let main = stamp(db_path)?;
    let wal = stamp(&db_path.with_extension("db-wal")).unwrap_or_default();
    Some(format!("{main}|{wal}"))
}

/// 把会话时间窗内、尚未归属的本机请求标到 Croli 连接上。
pub(crate) fn attribute(conn: &Connection, connection_id: &str, sessions: &[ClientSession]) -> rusqlite::Result<usize> {
    let mut stmt = conn.prepare_cached(
        // `active_config` 是按本机当前登录推的：Croli 用自己的环境变量启动工具，那个推断对这些会话不成立，
        // 会话级的 Croli 记录更具体，可以改写它；网关 / 本地代理写的确证归属不动
        "UPDATE requests SET connection_id = ?1, attribution_source = ?2
          WHERE platform = ?3 AND session_id = ?4
            AND (connection_id IS NULL OR attribution_source = 'active_config')
            AND ts >= ?5 AND ts <= ?6 AND instr(COALESCE(model, ''), '/') = 0",
    )?;
    let mut changed = 0;
    for s in sessions {
        changed += stmt.execute(params![connection_id, SOURCE, s.platform, s.session_id, s.start_ms - SLACK_MS, s.end_ms + SLACK_MS])?;
    }
    Ok(changed)
}

struct Setup {
    /// 当前经 Croli 服务的工具（`claude_code` / `codex`）
    agents_via_croli: Vec<String>,
    /// Croli 给内置工具配的密钥（只用于和 Jolu 连接比对）
    tokens: Vec<String>,
}

fn host_of(url: &str) -> Option<String> {
    reqwest::Url::parse(url.trim()).ok()?.host_str().map(str::to_ascii_lowercase)
}

fn table_exists(conn: &Connection, name: &str) -> bool {
    conn.query_row("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1", [name], |_| Ok(()))
        .optional()
        .ok()
        .flatten()
        .is_some()
}

fn read_setup(client: &Connection) -> rusqlite::Result<Setup> {
    let mut providers: Vec<(i64, Option<String>, String)> = Vec::new();
    if table_exists(client, "model_provider") {
        let mut stmt = client.prepare("SELECT id, api_url, api_key FROM model_provider")?;
        for row in stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))? {
            let (id, url, key) = row?;
            providers.push((id, host_of(&url), key));
        }
    }
    let mut tokens: Vec<String> = providers
        .iter()
        .filter(|(_, host, _)| host.as_deref() == Some(CROLI_HOST))
        .map(|(_, _, key)| key.trim().to_string())
        .filter(|key| !key.is_empty())
        .collect();
    let mut settings: Vec<(String, Option<i64>, Option<String>)> = Vec::new();
    if table_exists(client, "agent_setting") {
        let mut stmt = client.prepare("SELECT agent_type, model_provider_id, env_json FROM agent_setting")?;
        for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, Option<String>>(2)?)))? {
            settings.push(row?);
        }
    }
    let mut agents_via_croli = Vec::new();
    for agent in ["claude_code", "codex"] {
        let setting = settings.iter().find(|(kind, _, _)| kind.trim().trim_matches('"') == agent);
        let mut hosts: Vec<Option<String>> = Vec::new();
        if let Some((_, provider, env)) = setting {
            if let Some(provider) = provider {
                hosts.push(providers.iter().find(|(id, _, _)| id == provider).and_then(|(_, host, _)| host.clone()));
            }
            if let Some(env) = env.as_deref().and_then(|e| serde_json::from_str::<serde_json::Value>(e).ok()) {
                if let Some(map) = env.as_object() {
                    for (key, value) in map {
                        let Some(text) = value.as_str() else { continue };
                        let upper = key.to_ascii_uppercase();
                        if upper.ends_with("_BASE_URL") {
                            hosts.push(host_of(text));
                        } else if upper.contains("TOKEN") || upper.ends_with("API_KEY") {
                            let token = text.trim();
                            if !token.is_empty() {
                                tokens.push(token.to_string());
                            }
                        }
                    }
                }
            }
        }
        // 没单独设服务时用的是 Croli 自己的登录；设了就必须全部指向 Croli
        if hosts.iter().all(|host| host.as_deref() == Some(CROLI_HOST)) {
            agents_via_croli.push(agent.to_string());
        }
    }
    tokens.sort();
    tokens.dedup();
    Ok(Setup { agents_via_croli, tokens })
}

fn parse_ms(text: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(text.trim()).ok().map(|t| t.timestamp_millis())
}

fn read_sessions(client: &Connection, agents: &[String]) -> rusqlite::Result<Vec<ClientSession>> {
    if !table_exists(client, "conversation") || !table_exists(client, "token_usage_turn") {
        return Ok(Vec::new());
    }
    let mut stmt = client.prepare(
        "SELECT c.agent_type, c.external_id, c.created_at, MIN(t.occurred_at), MAX(t.occurred_at)
           FROM conversation c JOIN token_usage_turn t ON t.conversation_id = c.id
          WHERE c.deleted_at IS NULL AND c.external_id IS NOT NULL AND c.external_id <> ''
          GROUP BY c.id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (agent, session_id, created, first, last) = row?;
        let agent = agent.trim().trim_matches('"');
        if !agents.iter().any(|a| a == agent) {
            continue;
        }
        let platform = match agent {
            "claude_code" => "claude",
            "codex" => "codex",
            _ => continue,
        };
        let (Some(first), Some(last)) = (parse_ms(&first), parse_ms(&last)) else { continue };
        let start = created.as_deref().and_then(parse_ms).map_or(first, |c| c.min(first));
        out.push(ClientSession { platform, session_id: session_id.trim().to_string(), start_ms: start, end_ms: last });
    }
    Ok(out)
}

/// Croli 当前登录账号（或它给工具配的密钥）对应的唯一一条 Jolu 连接。
fn matching_connection(conn: &Connection, user_id: &str, tokens: &[String]) -> Option<String> {
    let mut stmt = conn.prepare("SELECT id, kind, secret FROM connections WHERE platform = 'croli'").ok()?;
    let rows: Vec<(String, String, Option<String>)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .ok()?
        .filter_map(Result::ok)
        .collect();
    let mut by_user = Vec::new();
    let mut by_token = Vec::new();
    for (id, kind, secret) in rows {
        let Some(secret) = secret.filter(|s| !s.trim().is_empty()) else { continue };
        if kind == "auth" && crate::provider_browser_auth::is_browser(Some(&secret)) {
            let Ok(crate::provider_browser_auth::Credential::Croli { session }) = crate::provider_browser_auth::load(&id, "croli", &secret) else {
                continue;
            };
            if !user_id.trim().is_empty() && session.user_id == user_id {
                by_user.push(id.clone());
            }
            if tokens.iter().any(|t| t == &session.gateway_key) {
                by_token.push(id);
            }
        } else if kind == "api" && tokens.iter().any(|t| t == secret.trim()) {
            by_token.push(id);
        }
    }
    match (by_user.as_slice(), by_token.as_slice()) {
        ([only], _) => Some(only.clone()),
        ([], [only]) => Some(only.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client_db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE model_provider(id INTEGER PRIMARY KEY, name TEXT, api_url TEXT, api_key TEXT);
             CREATE TABLE agent_setting(id INTEGER PRIMARY KEY, agent_type TEXT, model_provider_id INTEGER, env_json TEXT);
             CREATE TABLE conversation(id INTEGER PRIMARY KEY, agent_type TEXT, external_id TEXT, created_at TEXT, deleted_at TEXT);
             CREATE TABLE token_usage_turn(id INTEGER PRIMARY KEY, conversation_id INTEGER, occurred_at TEXT);
             INSERT INTO model_provider VALUES(2, 'Croli', 'https://ds.croli.net', 'csk_fixture');
             INSERT INTO model_provider VALUES(3, 'Other', 'https://openrouter.ai/api/v1', 'sk-other');
             INSERT INTO agent_setting VALUES(1, '\"claude_code\"', 2, '{\"ANTHROPIC_BASE_URL\":\"https://ds.croli.net\",\"ANTHROPIC_AUTH_TOKEN\":\"csk_env\"}');
             INSERT INTO agent_setting VALUES(2, '\"codex\"', 3, '{}');
             INSERT INTO conversation VALUES(1, 'claude_code', 'ses-a', '2026-11-28T19:30:58.214834+00:00', NULL);
             INSERT INTO conversation VALUES(2, 'codex', 'ses-b', '2026-11-28T19:32:01.0990100+00:00', NULL);
             INSERT INTO conversation VALUES(3, 'claude_code', 'ses-gone', '2026-11-28T19:30:58+00:00', '2026-11-29T00:00:00+00:00');
             INSERT INTO token_usage_turn VALUES(1, 1, '2026-11-28T19:31:02.846+00:00');
             INSERT INTO token_usage_turn VALUES(2, 1, '2026-11-28T19:42:11.131+00:00');
             INSERT INTO token_usage_turn VALUES(3, 2, '2026-11-28T19:36:29.652+00:00');
             INSERT INTO token_usage_turn VALUES(4, 3, '2026-11-28T19:31:02+00:00');",
        )
        .unwrap();
        c
    }

    #[test]
    fn setup_keeps_only_agents_routed_to_croli_and_collects_tokens() {
        let setup = read_setup(&client_db()).unwrap();
        assert_eq!(setup.agents_via_croli, vec!["claude_code".to_string()], "Codex 当前指向别的服务，不归 Croli");
        assert_eq!(setup.tokens, vec!["csk_env".to_string(), "csk_fixture".to_string()]);
        let sessions = read_sessions(&client_db(), &setup.agents_via_croli).unwrap();
        assert_eq!(sessions.len(), 1, "已删除的会话与非 Croli 工具不参与");
        assert_eq!((sessions[0].platform, sessions[0].session_id.as_str()), ("claude", "ses-a"));
        assert!(sessions[0].start_ms < sessions[0].end_ms);
    }

    #[test]
    fn attribution_only_touches_unattributed_rows_inside_the_window() {
        let conn = crate::db::open(Path::new(":memory:")).unwrap();
        let session = ClientSession { platform: "claude", session_id: "ses-a".into(), start_ms: 1_000, end_ms: 10_000 };
        let insert = |key: &str, ts: i64, model: &str, cid: Option<&str>| {
            conn.execute(
                "INSERT INTO requests(platform, source, dedup_key, session_id, ts, model, connection_id) VALUES('claude', 'local-session', ?1, 'ses-a', ?2, ?3, ?4)",
                params![key, ts, model, cid],
            )
            .unwrap();
        };
        insert("in", 5_000, "gemini-4-neon", None);
        insert("gateway-form", 6_000, "group/auto", None);
        insert("already", 7_000, "gemini-4-neon", Some("other"));
        insert("outside", 60_000, "gemini-4-neon", None);
        insert("guessed", 8_000, "gemini-4-neon", Some("claude-local"));
        conn.execute("UPDATE requests SET attribution_source = 'active_config' WHERE dedup_key = 'guessed'", []).unwrap();
        assert_eq!(attribute(&conn, "croli-1", &[session]).unwrap(), 2);
        let rows: Vec<(String, Option<String>, Option<String>)> = conn
            .prepare("SELECT dedup_key, connection_id, attribution_source FROM requests ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(rows[0], ("in".into(), Some("croli-1".into()), Some(SOURCE.into())));
        assert_eq!(rows[1].1, None, "经 Jolu 网关的请求由网关归账");
        assert_eq!(rows[2].1.as_deref(), Some("other"), "已有归属不覆盖");
        assert_eq!(rows[3].1, None, "会话时间窗外的请求可能是在别处续聊");
        assert_eq!(rows[4], ("guessed".into(), Some("croli-1".into()), Some(SOURCE.into())), "按本机登录推断的归属让位给 Croli 会话记录");
    }
}
