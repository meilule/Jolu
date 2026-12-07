use std::collections::BTreeMap;
use std::path::PathBuf;

use rusqlite::Connection;
use serde_json::Value;

use super::format::{
    entry_hash_from_value, is_secret_key, looks_like_plaintext_secret, normalize_opencode_refs,
    normalize_project_dir, project_config_path, suggested_var_name, validate_server_name,
};
use super::store;
use super::types::{
    McpImportCandidate, McpImportChoice, McpImportOutcome, McpImportPreview, McpImportSource,
    McpServerRecord, McpTransport, MCP_AGENTS, MCP_HUB_ENTRY_NAME,
};
use crate::gateway::wiring_diff::display_path;
use crate::library::{agent_key, agents};

#[derive(Debug, Clone)]
struct ParsedExternal {
    agent: String,
    path: String,
    scope: String,
    project_dir: Option<String>,
    name: String,
    ownership: String,
    transport: McpTransport,
    command: String,
    args: Vec<String>,
    cwd: String,
    url: String,
    env_refs: BTreeMap<String, String>,
    header_refs: BTreeMap<String, String>,
    plaintext_env_keys: Vec<String>,
    plaintext_header_keys: Vec<String>,
}

impl ParsedExternal {
    fn fingerprint(&self) -> (McpTransport, &str, &[String], &str, &str, &str, Option<&str>) {
        (
            self.transport,
            &self.command,
            &self.args,
            &self.cwd,
            &self.url,
            &self.scope,
            self.project_dir.as_deref(),
        )
    }
}

pub fn import_scan_at(
    path_of: &impl Fn(&str) -> Option<PathBuf>,
    conn: &Connection,
) -> McpImportPreview {
    import_scan_with_projects(path_of, conn, &[])
}

pub fn import_scan_with_projects(
    path_of: &impl Fn(&str) -> Option<PathBuf>,
    conn: &Connection,
    project_dirs: &[String],
) -> McpImportPreview {
    let mut parsed_list = Vec::new();
    let mut failures = Vec::new();
    let mut scanned_agents = 0usize;

    for agent in MCP_AGENTS {
        let Some(key) = agent_key(agent) else { continue };
        if let Some(path) = path_of(agent) {
            scanned_agents += 1;
            scan_single_file(
                conn,
                agent,
                key,
                &path,
                "global",
                None,
                &mut parsed_list,
                &mut failures,
            );
        }
        for proj in project_dirs {
            let norm = normalize_project_dir(proj);
            if norm.is_empty() {
                continue;
            }
            let Some(path) = project_config_path(agent, &norm) else {
                continue;
            };
            if !crate::steady::exists(&path) {
                continue;
            }
            scan_single_file(
                conn,
                agent,
                key,
                &path,
                "project",
                Some(norm),
                &mut parsed_list,
                &mut failures,
            );
        }
    }

    let mut by_name: BTreeMap<String, Vec<ParsedExternal>> = BTreeMap::new();
    for item in parsed_list {
        by_name.entry(item.name.clone()).or_default().push(item);
    }

    let mut candidates = Vec::new();
    for (name, group) in by_name {
        let in_lib = store::get_server(conn, &name).ok().flatten();
        let clusters = cluster_by_content(group);
        let multi_variant = clusters.len() > 1;

        for (idx, cluster) in clusters.into_iter().enumerate() {
            let first = &cluster[0];
            let mut merged_env = BTreeMap::new();
            let mut merged_headers = BTreeMap::new();
            let mut pt_env = Vec::new();
            let mut pt_headers = Vec::new();
            let mut sources = Vec::new();

            for item in &cluster {
                for (k, v) in &item.env_refs {
                    merged_env.entry(k.clone()).or_insert_with(|| v.clone());
                }
                for (k, v) in &item.header_refs {
                    merged_headers.entry(k.clone()).or_insert_with(|| v.clone());
                }
                for k in &item.plaintext_env_keys {
                    if !pt_env.contains(k) {
                        pt_env.push(k.clone());
                    }
                }
                for k in &item.plaintext_header_keys {
                    if !pt_headers.contains(k) {
                        pt_headers.push(k.clone());
                    }
                }
                sources.push(McpImportSource {
                    agent: item.agent.clone(),
                    path: item.path.clone(),
                    ownership: item.ownership.clone(),
                    scope: item.scope.clone(),
                    project_dir: item.project_dir.clone(),
                });
            }

            let has_plaintext = !pt_env.is_empty() || !pt_headers.is_empty();
            let lib_differs = in_lib.as_ref().is_some_and(|existing| {
                existing.transport != first.transport
                    || existing.command != first.command
                    || existing.args != first.args
                    || existing.url != first.url
            });
            let lib_same = in_lib.is_some() && !lib_differs;

            let (status, conflict_reason) = if multi_variant || lib_differs {
                let reason = if multi_variant && has_plaintext {
                    "多个工具中存在同名但配置不同的条目，且检测到明文密钥"
                } else if multi_variant {
                    "多个工具中存在同名但配置不同的条目，导入时需改名区分"
                } else if has_plaintext {
                    "库内已存在同名不同配置的条目，且检测到明文密钥"
                } else {
                    "库内已存在同名但配置不同的条目，导入时需改名"
                };
                ("conflict".into(), Some(reason.into()))
            } else if has_plaintext {
                (
                    "plaintext".into(),
                    Some("检测到明文密钥，需转为 ${ENV_VAR} 环境变量引用后再导入".into()),
                )
            } else if lib_same {
                ("exists_same".into(), None)
            } else if sources.len() > 1 {
                ("merged".into(), None)
            } else {
                ("new".into(), None)
            };

            let id = if multi_variant {
                format!("{name}#{}", idx + 1)
            } else {
                name.clone()
            };

            candidates.push(McpImportCandidate {
                id,
                name: name.clone(),
                transport: first.transport,
                command: first.command.clone(),
                args: first.args.clone(),
                cwd: first.cwd.clone(),
                url: first.url.clone(),
                env_refs: merged_env,
                header_refs: merged_headers,
                plaintext_env_keys: pt_env,
                plaintext_header_keys: pt_headers,
                sources,
                status,
                conflict_reason,
                already_in_library: in_lib.is_some(),
                scope: first.scope.clone(),
                project_dir: first.project_dir.clone(),
            });
        }
    }

    McpImportPreview {
        candidates,
        failures,
        scanned_agents,
    }
}

#[allow(clippy::too_many_arguments)]
fn scan_single_file(
    conn: &Connection,
    agent: &str,
    key: &str,
    path: &std::path::Path,
    scope: &str,
    project_dir: Option<String>,
    parsed_list: &mut Vec<ParsedExternal>,
    failures: &mut Vec<(String, String)>,
) {
    let entries = match agents::read_entries(path, agent, key) {
        Ok(list) => list,
        Err(reason) => {
            failures.push((agent.to_string(), reason));
            return;
        }
    };
    let shown = display_path(path);
    for (name, raw) in entries {
        if name == MCP_HUB_ENTRY_NAME {
            continue;
        }
        let ownership = classify_ownership(conn, agent, path, &name, &raw);
        if ownership == "jolu" {
            continue;
        }
        if let Some(parsed) = parse_external_entry(
            agent,
            &shown,
            scope,
            project_dir.clone(),
            &name,
            ownership,
            &raw,
        ) {
            parsed_list.push(parsed);
        }
    }
}

fn classify_ownership(
    conn: &Connection,
    agent: &str,
    path: &std::path::Path,
    name: &str,
    raw: &Value,
) -> String {
    if let Some(app) = store::get_applied(conn, agent, path, name) {
        if entry_hash_from_value(raw) == app.entry_hash {
            return "jolu".into();
        }
        return "jolu_modified".into();
    }
    "external".into()
}

fn cluster_by_content(items: Vec<ParsedExternal>) -> Vec<Vec<ParsedExternal>> {
    let mut clusters: Vec<Vec<ParsedExternal>> = Vec::new();
    for item in items {
        if let Some(cluster) = clusters.iter_mut().find(|c| c[0].fingerprint() == item.fingerprint()) {
            cluster.push(item);
        } else {
            clusters.push(vec![item]);
        }
    }
    clusters
}

fn parse_external_entry(
    agent: &str,
    shown_path: &str,
    scope: &str,
    project_dir: Option<String>,
    name: &str,
    ownership: String,
    raw: &Value,
) -> Option<ParsedExternal> {
    let obj = raw.as_object()?;
    let (command, args) = match obj.get("command") {
        Some(Value::Array(arr)) => {
            let mut list: Vec<String> = arr
                .iter()
                .filter_map(|v| v.as_str().map(normalize_opencode_refs))
                .collect();
            let cmd = if list.is_empty() { String::new() } else { list.remove(0) };
            if let Some(extra) = obj.get("args").and_then(Value::as_array) {
                list.extend(extra.iter().filter_map(|v| v.as_str().map(normalize_opencode_refs)));
            }
            (cmd, list)
        }
        Some(Value::String(cmd)) => {
            let list = obj
                .get("args")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(|v| v.as_str().map(normalize_opencode_refs)).collect())
                .unwrap_or_default();
            (cmd.clone(), list)
        }
        _ => (String::new(), Vec::new()),
    };

    let http_url = obj.get("httpUrl").and_then(Value::as_str).map(normalize_opencode_refs);
    let plain_url = obj.get("url").and_then(Value::as_str).map(normalize_opencode_refs);
    // Antigravity 写 serverUrl（url 它也认）
    let server_url = obj.get("serverUrl").and_then(Value::as_str).map(normalize_opencode_refs);
    let url = http_url.clone().or(server_url).or(plain_url).unwrap_or_default();

    let raw_type = obj
        .get("type")
        .or_else(|| obj.get("transport"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();

    let transport = if !command.is_empty() {
        McpTransport::Stdio
    } else if !url.is_empty() {
        // Gemini CLI 与 Qwen Code：httpUrl 是 Streamable HTTP，只写 url 的是 SSE（除非标了 type: http）
        let gemini_style = matches!(agent, "gemini" | "qwen");
        if raw_type == "sse" || (gemini_style && http_url.is_none() && raw_type != "http") {
            McpTransport::Sse
        } else {
            McpTransport::Http
        }
    } else {
        return None;
    };

    let cwd = obj
        .get("cwd")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    let mut env_refs = BTreeMap::new();
    let mut plaintext_env_keys = Vec::new();
    if let Some(vars) = obj.get("env_vars").and_then(Value::as_array) {
        for var in vars.iter().filter_map(Value::as_str) {
            env_refs.insert(var.to_string(), format!("${{{var}}}"));
        }
    }
    for env_key in ["env", "environment"] {
        if let Some(map) = obj.get(env_key).and_then(Value::as_object) {
            for (k, v) in map {
                let val = normalize_opencode_refs(v.as_str().unwrap_or(""));
                if looks_like_plaintext_secret(k, &val) {
                    plaintext_env_keys.push(k.clone());
                } else {
                    env_refs.insert(k.clone(), val);
                }
            }
        }
    }

    let mut header_refs = BTreeMap::new();
    let mut plaintext_header_keys = Vec::new();
    // Codex 的 bearer_token_env_var 与 Kimi Code 的 bearerTokenEnvVar 都是「从这个变量取 Bearer 令牌」
    let bearer_var = obj
        .get("bearer_token_env_var")
        .or_else(|| obj.get("bearerTokenEnvVar"))
        .and_then(Value::as_str);
    if let Some(var) = bearer_var {
        header_refs.insert("Authorization".into(), format!("Bearer ${{{var}}}"));
    }
    if let Some(map) = obj.get("env_http_headers").and_then(Value::as_object) {
        for (k, v) in map {
            if let Some(var) = v.as_str() {
                header_refs.insert(k.clone(), format!("${{{var}}}"));
            }
        }
    }
    for hdr_key in ["headers", "http_headers"] {
        if let Some(map) = obj.get(hdr_key).and_then(Value::as_object) {
            for (k, v) in map {
                let val = normalize_opencode_refs(v.as_str().unwrap_or(""));
                if looks_like_plaintext_secret(k, &val) {
                    plaintext_header_keys.push(k.clone());
                } else {
                    header_refs.insert(k.clone(), val);
                }
            }
        }
    }

    Some(ParsedExternal {
        agent: agent.to_string(),
        path: shown_path.to_string(),
        scope: scope.to_string(),
        project_dir,
        name: name.to_string(),
        ownership,
        transport,
        command,
        args,
        cwd,
        url,
        env_refs,
        header_refs,
        plaintext_env_keys,
        plaintext_header_keys,
    })
}

pub fn import_apply_at(
    path_of: &impl Fn(&str) -> Option<PathBuf>,
    conn: &Connection,
    choices: &[McpImportChoice],
) -> Result<McpImportOutcome, String> {
    import_apply_with_projects(path_of, conn, &[], choices)
}

pub fn import_apply_with_projects(
    path_of: &impl Fn(&str) -> Option<PathBuf>,
    conn: &Connection,
    project_dirs: &[String],
    choices: &[McpImportChoice],
) -> Result<McpImportOutcome, String> {
    let preview = import_scan_with_projects(path_of, conn, project_dirs);
    let mut imported = Vec::new();
    let mut skipped = Vec::new();
    let now = chrono::Utc::now().timestamp_millis();

    for choice in choices {
        let Some(cand) = preview.candidates.iter().find(|c| c.id == choice.candidate_id) else {
            skipped.push((choice.candidate_id.clone(), "未找到对应候选项".into()));
            continue;
        };
        let target_raw = choice
            .target_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&cand.name);
        let target_name = match validate_server_name(target_raw) {
            Ok(n) => n,
            Err(err) => {
                skipped.push((cand.name.clone(), err));
                continue;
            }
        };
        if store::get_server(conn, &target_name)?.is_some() {
            skipped.push((target_name, "库中已存在同名条目，请先改名".into()));
            continue;
        }
        let has_plaintext = !cand.plaintext_env_keys.is_empty() || !cand.plaintext_header_keys.is_empty();
        if has_plaintext && !choice.convert_secrets_to_env_refs {
            skipped.push((target_name, "含明文密钥，需勾选转为环境变量引用后才能导入".into()));
            continue;
        }

        let mut env = cand.env_refs.clone();
        let mut headers = cand.header_refs.clone();
        if choice.convert_secrets_to_env_refs {
            for k in &cand.plaintext_env_keys {
                env.insert(k.clone(), format!("${{{}}}", suggested_var_name(k)));
            }
            for k in &cand.plaintext_header_keys {
                let var = suggested_var_name(k);
                let val = if k.eq_ignore_ascii_case("authorization") {
                    format!("Bearer ${{{var}}}")
                } else if is_secret_key(k) {
                    format!("${{{var}}}")
                } else {
                    format!("${{{var}}}")
                };
                headers.insert(k.clone(), val);
            }
        }

        let source_agents: Vec<&str> = cand.sources.iter().map(|s| s.agent.as_str()).collect();
        let scope_note = match cand.project_dir.as_deref() {
            Some(dir) => format!("从 {}（项目 {dir}）导入", source_agents.join(" / ")),
            None => format!("从 {} 导入", source_agents.join(" / ")),
        };
        let record = McpServerRecord {
            name: target_name.clone(),
            transport: cand.transport,
            command: cand.command.clone(),
            args: cand.args.clone(),
            cwd: cand.cwd.clone(),
            env,
            url: cand.url.clone(),
            headers,
            enabled: true,
            note: scope_note,
            source: format!("imported:{}", source_agents.join(",")),
            updated_ms: now,
            disabled_tools: Vec::new(),
            hub_mode: if cand.cwd.is_empty() { "auto".into() } else { "direct".into() },
            cached_tools: Vec::new(),
            tools_probed_ms: None,
        };
        store::upsert_server(conn, &record)?;
        imported.push(target_name);
    }

    Ok(McpImportOutcome { imported, skipped })
}
