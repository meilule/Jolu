use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use rusqlite::Connection;
use serde_json::{json, Value};

use super::*;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "jolu-mcp-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn open_db(dir: &PathBuf) -> Connection {
    crate::db::open(&dir.join("jolu.db")).unwrap()
}

fn agent_paths(root: &PathBuf) -> impl Fn(&str) -> Option<PathBuf> {
    let base = root.clone();
    move |agent: &str| {
        Some(match agent {
            "claude-code" => base.join(".claude.json"),
            "codex" => base.join(".codex").join("config.toml"),
            "gemini" => base.join(".gemini").join("settings.json"),
            "opencode" => base.join(".config").join("opencode").join("opencode.json"),
            "zcode" => base.join(".zcode").join("cli").join("config.json"),
            "qoder" => base.join(".qoder").join("settings.json"),
            "qoder-cn" => base.join(".qoder-cn").join("settings.json"),
            "workbuddy" => base.join(".workbuddy").join("mcp.json"),
            "qwen" => base.join(".qwen").join("settings.json"),
            "kimi" => base.join(".kimi-code").join("mcp.json"),
            "pi" => base.join(".pi").join("agent").join("mcp.json"),
            "antigravity" => base.join(".gemini").join("config").join("mcp_config.json"),
            _ => return None,
        })
    }
}

fn builtin_stub() -> Option<(String, Vec<String>)> {
    Some((r"C:\jolu\jolu.exe".into(), vec!["--mcp-search".into()]))
}

fn base_input(name: &str, transport: McpTransport) -> McpServerInput {
    McpServerInput {
        name: name.into(),
        transport,
        command: String::new(),
        args: Vec::new(),
        cwd: String::new(),
        env: BTreeMap::new(),
        url: String::new(),
        headers: BTreeMap::new(),
        enabled: true,
        note: String::new(),
        targets: Vec::new(),
        force_agents: Vec::new(),
        scope: "global".into(),
        project_dirs: Vec::new(),
        hub_mode: "auto".into(),
        disabled_tools: Vec::new(),
    }
}

#[test]
fn all_verified_agents_round_trip_stdio() {
    let dir = temp_dir("all-agents");
    let conn = open_db(&dir);
    let paths = agent_paths(&dir);
    let backup = dir.join("backups");

    let mut input = base_input("playwright", McpTransport::Stdio);
    input.command = "npx".into();
    input.args = vec!["-y".into(), "@playwright/mcp@latest".into()];
    input.note = "浏览器自动化".into();
    input.targets = MCP_AGENTS.iter().map(|s| s.to_string()).collect();

    let outcome = save_server_at(&conn, &paths, Some(&backup), &input, builtin_stub()).unwrap();
    assert_eq!(
        outcome.server.synced_count,
        MCP_AGENTS.len(),
        "全部已验证 Agent 应同步成功：{:?}",
        outcome.outcomes
    );
    assert_eq!(outcome.server.attention_count, 0);

    let paused = set_enabled_at(&conn, &paths, Some(&backup), "playwright", false, builtin_stub()).unwrap();
    assert!(!paused.server.server.enabled);
    assert_eq!(paused.server.synced_count, 0);
    assert!(paused.server.targets.iter().all(|t| t.selected && t.status == "disabled_preserved"));
    for agent in MCP_AGENTS {
        let p = paths(agent).unwrap();
        let text = std::fs::read_to_string(&p).unwrap_or_default();
        assert!(!text.contains("playwright"), "{agent} 停用后应移除条目：{text}");
    }

    assert!(backup.exists() && std::fs::read_dir(&backup).unwrap().next().is_some());

    let resumed = set_enabled_at(&conn, &paths, Some(&backup), "playwright", true, builtin_stub()).unwrap();
    assert_eq!(resumed.server.synced_count, MCP_AGENTS.len());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn remote_http_env_refs_map_correctly_and_block_zcode_and_plaintext() {
    let dir = temp_dir("remote-http");
    let conn = open_db(&dir);
    let paths = agent_paths(&dir);
    let backup = dir.join("backups");

    let mut bad = base_input("context7", McpTransport::Http);
    bad.url = "https://mcp.context7.com/mcp".into();
    bad.headers.insert("Authorization".into(), "Bearer sk-real-plaintext-secret-123456".into());
    bad.targets = vec!["claude-code".into()];
    let err = save_server_at(&conn, &paths, Some(&backup), &bad, builtin_stub()).unwrap_err();
    assert!(err.contains("明文"), "{err}");

    let mut good = base_input("context7", McpTransport::Http);
    good.url = "https://mcp.context7.com/mcp".into();
    good.headers.insert("Authorization".into(), "Bearer ${CONTEXT7_API_KEY}".into());
    good.note = "最新文档".into();
    good.targets = vec![
        "claude-code".into(),
        "codex".into(),
        "opencode".into(),
        "gemini".into(),
        "zcode".into(),
    ];

    let plan = preview_save_at(&conn, &paths, &good, builtin_stub()).unwrap();
    assert_eq!(plan.write_count, 4);
    assert!(plan.skipped.iter().any(|s| s.agent == "zcode" && s.action == "incompatible"));

    let res = save_server_at(&conn, &paths, Some(&backup), &good, builtin_stub()).unwrap();
    assert_eq!(res.server.synced_count, 4);
    let zcode_target = res.server.targets.iter().find(|t| t.agent == "zcode").unwrap();
    assert!(zcode_target.env_ref_blocked);
    assert_eq!(zcode_target.status, "incompatible");
    assert!(!paths("zcode").unwrap().exists());

    let codex_text = std::fs::read_to_string(paths("codex").unwrap()).unwrap();
    assert!(codex_text.contains(r#"bearer_token_env_var = "CONTEXT7_API_KEY""#), "{codex_text}");
    let opencode_text = std::fs::read_to_string(paths("opencode").unwrap()).unwrap();
    assert!(opencode_text.contains("Bearer {env:CONTEXT7_API_KEY}"), "{opencode_text}");
    let gemini_text = std::fs::read_to_string(paths("gemini").unwrap()).unwrap();
    assert!(gemini_text.contains(r#""httpUrl": "https://mcp.context7.com/mcp""#), "{gemini_text}");

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn user_modified_entry_is_protected_until_explicit_resolve() {
    let dir = temp_dir("hash-protect");
    let conn = open_db(&dir);
    let paths = agent_paths(&dir);
    let backup = dir.join("backups");

    let mut input = base_input("pg-ro", McpTransport::Stdio);
    input.command = "npx".into();
    input.args = vec!["-y".into(), "pg-mcp".into()];
    input.targets = vec!["codex".into(), "claude-code".into()];
    save_server_at(&conn, &paths, Some(&backup), &input, builtin_stub()).unwrap();

    let codex_path = paths("codex").unwrap();
    let edited = std::fs::read_to_string(&codex_path)
        .unwrap()
        .replace("pg-mcp", "pg-mcp-custom");
    std::fs::write(&codex_path, &edited).unwrap();

    let ov = overview_at(&conn, &paths, &backup, builtin_stub()).unwrap();
    let pg = ov.servers.iter().find(|s| s.server.name == "pg-ro").unwrap();
    assert_eq!(pg.attention_count, 1);
    assert_eq!(
        pg.targets.iter().find(|t| t.agent == "codex").unwrap().status,
        "user_modified"
    );

    let mut updated = input.clone();
    updated.args = vec!["-y".into(), "pg-mcp@2".into()];
    save_server_at(&conn, &paths, Some(&backup), &updated, builtin_stub()).unwrap();
    assert!(std::fs::read_to_string(&codex_path).unwrap().contains("pg-mcp-custom"));

    let forced = resolve_target_at(&conn, &paths, Some(&backup), "pg-ro", "codex", "overwrite", builtin_stub()).unwrap();
    assert_eq!(forced.server.attention_count, 0);
    assert!(std::fs::read_to_string(&codex_path).unwrap().contains("pg-mcp@2"));

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn import_merges_identical_flags_conflicts_and_hides_plaintext_secrets() {
    let dir = temp_dir("import");
    let conn = open_db(&dir);
    let paths = agent_paths(&dir);

    std::fs::create_dir_all(paths("claude-code").unwrap().parent().unwrap()).unwrap();
    std::fs::create_dir_all(paths("codex").unwrap().parent().unwrap()).unwrap();
    std::fs::create_dir_all(paths("gemini").unwrap().parent().unwrap()).unwrap();

    std::fs::write(
        paths("claude-code").unwrap(),
        r#"{
          "mcpServers": {
            "context7": { "type": "http", "url": "https://mcp.context7.com/mcp", "headers": { "Authorization": "Bearer ${CONTEXT7_API_KEY}" } },
            "github": { "command": "npx", "args": ["-y", "gh-mcp"], "env": { "GITHUB_TOKEN": "ghp_supersecretvalue123456" } }
          }
        }"#,
    )
    .unwrap();
    std::fs::write(
        paths("codex").unwrap(),
        "[mcp_servers.context7]\nurl = \"https://mcp.context7.com/mcp\"\nbearer_token_env_var = \"CONTEXT7_API_KEY\"\n",
    )
    .unwrap();
    std::fs::write(
        paths("gemini").unwrap(),
        r#"{"mcpServers":{"github":{"command":"npx","args":["-y","gh-other"]}}}"#,
    )
    .unwrap();

    let preview = import::import_scan_at(&paths, &conn);
    let serialized = serde_json::to_string(&preview).unwrap();
    assert!(!serialized.contains("ghp_supersecretvalue123456"));

    let c7 = preview.candidates.iter().find(|c| c.name == "context7").unwrap();
    assert_eq!(c7.status, "merged");
    assert_eq!(c7.sources.len(), 2);

    let gh_list: Vec<_> = preview.candidates.iter().filter(|c| c.name == "github").collect();
    assert_eq!(gh_list.len(), 2);
    assert!(gh_list.iter().all(|c| c.status == "conflict"));

    let out = import::import_apply_at(
        &paths,
        &conn,
        &[McpImportChoice {
            candidate_id: c7.id.clone(),
            target_name: None,
            convert_secrets_to_env_refs: false,
        }],
    )
    .unwrap();
    assert_eq!(out.imported, vec!["context7"]);
    assert!(store::list_targets(&conn, "context7").is_empty());

    let gh_with_pt = gh_list.iter().find(|c| !c.plaintext_env_keys.is_empty()).unwrap();
    let refused = import::import_apply_at(
        &paths,
        &conn,
        &[McpImportChoice {
            candidate_id: gh_with_pt.id.clone(),
            target_name: Some("github-claude".into()),
            convert_secrets_to_env_refs: false,
        }],
    )
    .unwrap();
    assert!(refused.imported.is_empty());
    assert_eq!(refused.skipped.len(), 1);

    let converted = import::import_apply_at(
        &paths,
        &conn,
        &[McpImportChoice {
            candidate_id: gh_with_pt.id.clone(),
            target_name: Some("github-claude".into()),
            convert_secrets_to_env_refs: true,
        }],
    )
    .unwrap();
    assert_eq!(converted.imported, vec!["github-claude"]);
    let rec = store::get_server(&conn, "github-claude").unwrap().unwrap();
    assert_eq!(rec.env.get("GITHUB_TOKEN").map(String::as_str), Some("${GITHUB_TOKEN}"));

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn legacy_library_applied_migrates_without_deleting_old_table() {
    let dir = temp_dir("migrate-legacy");
    let conn = open_db(&dir);
    let paths = agent_paths(&dir);
    let backup = dir.join("backups");

    let claude = paths("claude-code").unwrap();
    let item = crate::library::search_item_with(std::path::Path::new(r"C:\jolu\jolu.exe"));
    crate::library::install_at(&claude, &conn, "claude-code", &item).unwrap();

    let ov = overview_at(&conn, &paths, &backup, builtin_stub()).unwrap();
    let js = ov.servers.iter().find(|s| s.server.name == "jolu-search").unwrap();
    assert!(js.builtin);
    assert_eq!(js.synced_count, 1);
    assert_eq!(
        js.targets.iter().find(|t| t.agent == "claude-code").unwrap().status,
        "synced"
    );
    assert_eq!(crate::library::applied_names(&conn, "claude-code"), vec!["jolu-search"]);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn project_scope_and_native_tool_disable_and_project_import() {
    let dir = temp_dir("project-scope");
    let conn = open_db(&dir);
    let paths = agent_paths(&dir);
    let backup = dir.join("backups");
    let proj_a = dir.join("proj-a");
    let proj_b = dir.join("proj-b");
    std::fs::create_dir_all(&proj_a).unwrap();
    std::fs::create_dir_all(&proj_b).unwrap();

    let mut input = base_input("pg-ro", McpTransport::Stdio);
    input.command = "npx".into();
    input.args = vec!["-y".into(), "@mcp/postgres".into()];
    input.scope = "project".into();
    input.project_dirs = vec![
        proj_a.to_string_lossy().to_string(),
        proj_b.to_string_lossy().to_string(),
    ];
    input.disabled_tools = vec!["drop_table".into(), "execute_write".into()];
    input.targets = vec!["claude-code".into(), "codex".into(), "gemini".into(), "opencode".into()];

    let res = save_server_at(&conn, &paths, Some(&backup), &input, builtin_stub()).unwrap();
    assert_eq!(res.server.scope, "project");
    assert_eq!(res.server.project_dirs.len(), 2);
    assert_eq!(res.server.synced_count, 4);

    // 验证各家项目级路径与原生单工具停用字段
    assert!(proj_a.join(".mcp.json").exists());
    assert!(proj_b.join(".mcp.json").exists());
    assert!(!paths("claude-code").unwrap().exists(), "项目级配置不应污染全局 .claude.json");

    let codex_toml = std::fs::read_to_string(proj_a.join(".codex").join("config.toml")).unwrap();
    assert!(codex_toml.contains("disabled_tools"), "{codex_toml}");
    assert!(codex_toml.contains("drop_table"), "{codex_toml}");

    let gemini_json = std::fs::read_to_string(proj_a.join(".gemini").join("settings.json")).unwrap();
    assert!(gemini_json.contains("excludeTools"), "{gemini_json}");

    let opencode_json: Value =
        serde_json::from_str(&std::fs::read_to_string(proj_a.join("opencode.json")).unwrap()).unwrap();
    assert_eq!(opencode_json["tools"]["pg-ro_drop_table"], Value::Bool(false));
    assert_eq!(opencode_json["tools"]["pg-ro_execute_write"], Value::Bool(false));

    // 项目级导入扫描应能发现外部项目级 MCP 条目并标注 scope = project
    let ext_proj = dir.join("proj-ext");
    std::fs::create_dir_all(&ext_proj).unwrap();
    std::fs::write(
        ext_proj.join(".mcp.json"),
        r#"{"mcpServers":{"local-docs":{"command":"npx","args":["-y","docs-mcp"]}}}"#,
    )
    .unwrap();
    let preview = import::import_scan_with_projects(
        &paths,
        &conn,
        &[ext_proj.to_string_lossy().to_string()],
    );
    let cand = preview.candidates.iter().find(|c| c.name == "local-docs").unwrap();
    assert_eq!(cand.scope, "project");
    assert!(cand.project_dir.as_deref().unwrap().ends_with("proj-ext"));

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn qwen_kimi_pi_antigravity_write_their_documented_shapes() {
    let dir = temp_dir("new-agents");
    let conn = open_db(&dir);
    let paths = agent_paths(&dir);
    let backup = dir.join("backups");
    let new_agents: Vec<String> = ["qwen", "kimi", "pi", "antigravity"].iter().map(|s| s.to_string()).collect();
    let read = |agent: &str| -> Value {
        serde_json::from_str(&std::fs::read_to_string(paths(agent).unwrap()).unwrap()).unwrap()
    };

    // 远程 HTTP + 屏蔽子工具：四家各用自己的字段
    let mut remote = base_input("docs", McpTransport::Http);
    remote.url = "https://example.com/mcp".into();
    remote.headers.insert("X-Team".into(), "jolu".into());
    remote.disabled_tools = vec!["delete_page".into()];
    remote.targets = new_agents.clone();
    let res = save_server_at(&conn, &paths, Some(&backup), &remote, builtin_stub()).unwrap();
    assert_eq!(res.server.synced_count, 4, "{:?}", res.outcomes);

    let entry = |agent: &str| read(agent)["mcpServers"]["docs"].clone();
    let qwen = entry("qwen");
    assert_eq!(qwen["httpUrl"], "https://example.com/mcp");
    assert_eq!(qwen["excludeTools"], json!(["delete_page"]));
    let kimi = entry("kimi");
    assert_eq!(kimi["url"], "https://example.com/mcp");
    assert!(kimi.get("transport").is_none(), "Kimi Code：有 url 没有 transport 就是 HTTP");
    assert_eq!(kimi["disabledTools"], json!(["delete_page"]));
    let pi = entry("pi");
    assert_eq!(pi["url"], "https://example.com/mcp");
    assert!(pi.get("type").is_none());
    assert_eq!(pi["toolExposure"]["delete_page"], "hidden");
    let agy = entry("antigravity");
    assert_eq!(agy["serverUrl"], "https://example.com/mcp");
    assert_eq!(agy["headers"]["X-Team"], "jolu");
    assert_eq!(agy["disabledTools"], json!(["delete_page"]));

    // SSE：Kimi 写 transport: sse，Qwen 写 url；Pi 与 Antigravity 不接受 SSE
    let mut sse = base_input("legacy-events", McpTransport::Sse);
    sse.url = "https://example.com/sse".into();
    sse.targets = new_agents.clone();
    let plan = preview_save_at(&conn, &paths, &sse, builtin_stub()).unwrap();
    let refused: Vec<&str> = plan
        .skipped
        .iter()
        .filter(|s| s.action == "incompatible")
        .map(|s| s.agent.as_str())
        .collect();
    assert_eq!(refused, vec!["pi", "antigravity"]);
    save_server_at(&conn, &paths, Some(&backup), &sse, builtin_stub()).unwrap();
    assert_eq!(read("kimi")["mcpServers"]["legacy-events"]["transport"], "sse");
    assert_eq!(read("qwen")["mcpServers"]["legacy-events"]["url"], "https://example.com/sse");

    // 变量引用：Kimi 与 Antigravity 没有变量语法，不下发；Qwen 与 Pi 原样写 ${VAR}
    let mut with_ref = base_input("context7", McpTransport::Http);
    with_ref.url = "https://mcp.context7.com/mcp".into();
    with_ref.headers.insert("Authorization".into(), "Bearer ${CONTEXT7_API_KEY}".into());
    with_ref.targets = new_agents.clone();
    let res = save_server_at(&conn, &paths, Some(&backup), &with_ref, builtin_stub()).unwrap();
    let blocked: Vec<&str> = res
        .server
        .targets
        .iter()
        .filter(|t| t.selected && t.env_ref_blocked)
        .map(|t| t.agent.as_str())
        .collect();
    assert_eq!(blocked, vec!["kimi", "antigravity"]);
    assert_eq!(read("pi")["mcpServers"]["context7"]["headers"]["Authorization"], "Bearer ${CONTEXT7_API_KEY}");
    assert_eq!(read("qwen")["mcpServers"]["context7"]["headers"]["Authorization"], "Bearer ${CONTEXT7_API_KEY}");
    assert!(read("kimi")["mcpServers"].get("context7").is_none());

    // Pi 的 server 名只认字母、数字、_ 和 -
    let mut dotted = base_input("docs.v2", McpTransport::Stdio);
    dotted.command = "npx".into();
    dotted.targets = vec!["pi".into(), "qwen".into()];
    let plan = preview_save_at(&conn, &paths, &dotted, builtin_stub()).unwrap();
    assert!(plan.skipped.iter().any(|s| s.agent == "pi" && s.action == "incompatible"));
    assert_eq!(plan.write_count, 1);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn project_files_follow_each_agents_docs_and_unsupported_agents_are_refused() {
    let dir = temp_dir("project-new-agents");
    let conn = open_db(&dir);
    let paths = agent_paths(&dir);
    let backup = dir.join("backups");
    let proj = dir.join("proj");
    std::fs::create_dir_all(&proj).unwrap();

    let mut input = base_input("repo-tools", McpTransport::Stdio);
    input.command = "uvx".into();
    input.args = vec!["repo-tools-mcp".into()];
    input.scope = "project".into();
    input.project_dirs = vec![proj.to_string_lossy().to_string()];
    input.targets = ["qwen", "kimi", "pi", "antigravity", "qoder", "qoder-cn", "workbuddy"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let res = save_server_at(&conn, &paths, Some(&backup), &input, builtin_stub()).unwrap();
    assert_eq!(res.server.synced_count, 5, "{:?}", res.outcomes);
    for rel in [".qwen/settings.json", ".kimi-code/mcp.json", ".pi/mcp.json", ".agents/mcp_config.json", ".qoder/settings.json"] {
        let text = std::fs::read_to_string(proj.join(rel)).unwrap();
        assert!(text.contains("repo-tools"), "{rel}：{text}");
    }
    assert!(!proj.join(".qoder-cn").exists(), "Qoder CN 与 Qoder 共用 .qoder/settings.json，不另建目录");
    assert!(!proj.join(".workbuddy").exists(), "WorkBuddy 没有项目级 MCP 文件");
    for agent in ["qoder-cn", "workbuddy"] {
        let target = res.server.targets.iter().find(|t| t.agent == agent).unwrap();
        assert_eq!(target.status, "incompatible", "{agent}：{target:?}");
        assert!(target.detail.is_some());
    }

    let meta = format::agent_meta_list(&paths);
    let find = |id: &str| meta.iter().find(|m| m.id == id).unwrap();
    assert!(!find("workbuddy").supports_project && find("workbuddy").project_note.is_some());
    assert!(find("kimi").supports_project && !find("kimi").supports_env_refs);
    assert!(find("pi").native_tool_search && find("antigravity").native_tool_search);
    assert!(!find("qwen").native_tool_search);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn hub_reconcile_on_direct_override_and_off_restore_all_agents() {
    let dir = temp_dir("hub-reconcile");
    let conn = open_db(&dir);
    let paths = agent_paths(&dir);
    let backup = dir.join("backups");

    // 先在直连模式放 2 个条目：context7（跟随汇聚）+ fs-docs（保持直连例外）
    let mut c7 = base_input("context7", McpTransport::Http);
    c7.url = "https://mcp.context7.com/mcp".into();
    c7.headers.insert("Authorization".into(), "Bearer ${CONTEXT7_API_KEY}".into());
    c7.targets = vec!["claude-code".into(), "codex".into(), "zcode".into()];
    save_server_at(&conn, &paths, Some(&backup), &c7, builtin_stub()).unwrap();

    let mut fs_docs = base_input("fs-docs", McpTransport::Stdio);
    fs_docs.command = "npx".into();
    fs_docs.args = vec!["-y".into(), "fs-mcp".into()];
    fs_docs.hub_mode = "direct".into();
    fs_docs.targets = vec!["claude-code".into()];
    save_server_at(&conn, &paths, Some(&backup), &fs_docs, builtin_stub()).unwrap();

    // 开启网关汇聚（全部 Agent，包括 ZCode）
    let hub_on = McpHubConfig {
        enabled: true,
        gateway_running: true,
        gateway_port: 12731,
        lan_shared: false,
        hub_agents: MCP_AGENTS.iter().map(|s| s.to_string()).collect(),
    };
    hub_sync::apply_hub_reconcile(&conn, &paths, Some(&backup), &hub_on).unwrap();

    let ov = overview_at_full(&conn, &paths, &backup, builtin_stub(), &hub_on, &[], None).unwrap();
    assert_eq!(
        ov.hub.connected_agents,
        MCP_AGENTS.len(),
        "全部 Agent（含 ZCode）均应接入汇聚：{:?}",
        ov.hub.agents
    );
    // 四家新接入的汇聚入口按各自字段写本机回环地址
    let read = |agent: &str| -> Value {
        serde_json::from_str(&std::fs::read_to_string(paths(agent).unwrap()).unwrap()).unwrap()
    };
    let hub_url = |agent: &str| format!("http://127.0.0.1:12731/mcp/jolu/hub/{agent}");
    assert_eq!(read("qwen")["mcpServers"][MCP_HUB_ENTRY_NAME]["httpUrl"], hub_url("qwen"));
    assert_eq!(read("kimi")["mcpServers"][MCP_HUB_ENTRY_NAME]["url"], hub_url("kimi"));
    assert_eq!(read("pi")["mcpServers"][MCP_HUB_ENTRY_NAME]["url"], hub_url("pi"));
    assert_eq!(read("antigravity")["mcpServers"][MCP_HUB_ENTRY_NAME]["serverUrl"], hub_url("antigravity"));

    // Claude Code 里：jolu-hub 已写入，context7 旧直连已清理，fs-docs 保持直连共存
    let claude_text = std::fs::read_to_string(paths("claude-code").unwrap()).unwrap();
    assert!(claude_text.contains(MCP_HUB_ENTRY_NAME), "{claude_text}");
    assert!(!claude_text.contains("context7"), "跟随汇聚的条目不应再残留直连项：{claude_text}");
    assert!(claude_text.contains("fs-docs"), "直连例外条目必须保留：{claude_text}");

    // ZCode 里：jolu-hub 指向本地回环 HTTP，且在汇聚模式下 context7 的 ZCode 目标变为 synced
    let zcode_text = std::fs::read_to_string(paths("zcode").unwrap()).unwrap();
    assert!(zcode_text.contains("http://127.0.0.1:12731/mcp/jolu/hub/zcode"), "{zcode_text}");
    let c7_view = ov.servers.iter().find(|s| s.server.name == "context7").unwrap();
    let z_target = c7_view.targets.iter().find(|t| t.agent == "zcode").unwrap();
    assert!(z_target.via_hub && z_target.status == "synced", "{z_target:?}");

    // 关闭汇聚：移除所有 jolu-hub 并自动恢复直连条目
    let hub_off = McpHubConfig { enabled: false, ..hub_on };
    hub_sync::apply_hub_reconcile(&conn, &paths, Some(&backup), &hub_off).unwrap();
    let claude_after = std::fs::read_to_string(paths("claude-code").unwrap()).unwrap();
    assert!(!claude_after.contains(MCP_HUB_ENTRY_NAME), "关闭汇聚应移除 jolu-hub：{claude_after}");
    assert!(claude_after.contains("context7"), "关闭汇聚应自动恢复 context7 直连：{claude_after}");
    assert!(claude_after.contains("fs-docs"), "{claude_after}");

    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn hub_router_e2e_http_mock_disabled_tools_64char_and_lan_isolation() {
    use axum::routing::post;
    use axum::Router;

    let long_tool = "very_long_tool_name_exceeding_sixty_four_characters_for_router_truncation_test";
    let long_tool_copy = long_tool.to_string();

    let app = Router::new().route(
        "/mcp",
        post(move |body: axum::body::Bytes| {
            let long_name = long_tool_copy.clone();
            async move {
                let req: Value = serde_json::from_slice(&body).unwrap_or_else(|_| json!({}));
                let method = req["method"].as_str().unwrap_or("");
                let id = req.get("id").cloned();
                if id.is_none() || method.starts_with("notifications/") {
                    return (axum::http::StatusCode::ACCEPTED, "").into_response();
                }
                let id = id.unwrap();
                let res = match method {
                    "initialize" => json!({"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"mock-http","version":"1.0"}}),
                    "tools/list" => json!({"tools":[
                        {"name":"query","description":"只读查询","inputSchema":{"type":"object"}},
                        {"name":"drop_table","description":"危险删表","inputSchema":{"type":"object"}},
                        {"name":long_name,"description":"超长工具名","inputSchema":{"type":"object"}}
                    ]}),
                    "tools/call" => {
                        let name = req["params"]["name"].as_str().unwrap_or("");
                        json!({"content":[{"type":"text","text":format!("mock-ok:{name}")}],"isError":false})
                    }
                    _ => json!({}),
                };
                use axum::response::IntoResponse;
                (
                    axum::http::StatusCode::OK,
                    [(axum::http::header::CONTENT_TYPE, "application/json")],
                    json!({"jsonrpc":"2.0","id":id,"result":res}).to_string(),
                )
                    .into_response()
            }
        }),
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let srv_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let deps = crate::proxy::test_support::bare_deps();
    {
        let conn = deps.db.lock().unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        // 1. 远程 HTTP MCP（屏蔽 drop_table）
        store::upsert_server(
            &conn,
            &McpServerRecord {
                name: "remote-db".into(),
                transport: McpTransport::Http,
                command: String::new(),
                args: Vec::new(),
                cwd: String::new(),
                env: BTreeMap::new(),
                url: format!("http://{addr}/mcp"),
                headers: BTreeMap::new(),
                enabled: true,
                note: String::new(),
                source: "jolu".into(),
                updated_ms: now,
                disabled_tools: vec!["drop_table".into()],
                hub_mode: "auto".into(),
                cached_tools: Vec::new(),
                tools_probed_ms: None,
            },
        )
        .unwrap();
        store::add_target(&conn, "remote-db", "claude-code").unwrap();

        // 2. 本机 stdio MCP（仅允许本机回环调用，局域网远端必须隐藏并拦截）
        store::upsert_server(
            &conn,
            &McpServerRecord {
                name: "local-shell".into(),
                transport: McpTransport::Stdio,
                command: "echo".into(),
                args: Vec::new(),
                cwd: String::new(),
                env: BTreeMap::new(),
                url: String::new(),
                headers: BTreeMap::new(),
                enabled: true,
                note: String::new(),
                source: "jolu".into(),
                updated_ms: now,
                disabled_tools: Vec::new(),
                hub_mode: "auto".into(),
                cached_tools: vec![McpToolInfo {
                    name: "run".into(),
                    description: "local".into(),
                    input_schema: None,
                }],
                tools_probed_ms: Some(now),
            },
        )
        .unwrap();
        store::add_target(&conn, "local-shell", "claude-code").unwrap();
    }

    let rt = Arc::new(runtime::McpRuntime::new(Duration::from_secs(60)));

    // 1. tools/list：过滤掉 drop_table、超长工具名 <= 64 字符
    let list_resp = crate::gateway::mcp_hub::handle_post_with_runtime(
        deps.clone(),
        rt.clone(),
        "claude-code",
        false,
        axum::body::Bytes::from(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#),
    )
    .await;
    let list_body = axum::body::to_bytes(list_resp.into_body(), 1024 * 1024).await.unwrap();
    let list_json: Value = serde_json::from_slice(&list_body).unwrap();
    let tools = list_json["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    assert!(names.contains(&"remote-db__query"), "{names:?}");
    assert!(!names.iter().any(|n| n.contains("drop_table")), "屏蔽工具不得出现在 tools/list：{names:?}");
    let truncated = format::hub_tool_name("remote-db", long_tool);
    assert!(truncated.len() <= 64, "截断后长度必须 <= 64：{truncated}");
    assert!(names.contains(&truncated.as_str()), "{names:?}");

    // 2. tools/call 正常调用放行工具与截断工具名
    let call_resp = crate::gateway::mcp_hub::handle_post_with_runtime(
        deps.clone(),
        rt.clone(),
        "claude-code",
        false,
        axum::body::Bytes::from(
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":truncated,"arguments":{}}})
                .to_string(),
        ),
    )
    .await;
    let call_body = axum::body::to_bytes(call_resp.into_body(), 1024 * 1024).await.unwrap();
    let call_json: Value = serde_json::from_slice(&call_body).unwrap();
    assert_eq!(call_json["result"]["isError"], Value::Bool(false));
    assert!(
        call_json["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains(long_tool),
        "{call_json}"
    );

    // 3. 尝试直接调用被屏蔽的 drop_table 必须被拦截
    let blocked_resp = crate::gateway::mcp_hub::handle_post_with_runtime(
        deps.clone(),
        rt.clone(),
        "claude-code",
        false,
        axum::body::Bytes::from(
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"remote-db__drop_table","arguments":{}}}"#,
        ),
    )
    .await;
    let blocked_body = axum::body::to_bytes(blocked_resp.into_body(), 1024 * 1024).await.unwrap();
    let blocked_json: Value = serde_json::from_slice(&blocked_body).unwrap();
    assert_eq!(blocked_json["result"]["isError"], Value::Bool(true));

    // 4. 局域网远端调用（remote_caller = true）：禁止调 local-shell stdio，但允许 remote-db HTTP
    let lan_block = crate::gateway::mcp_hub::handle_post_with_runtime(
        deps.clone(),
        rt.clone(),
        "claude-code",
        true,
        axum::body::Bytes::from(
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"local-shell__run","arguments":{}}}"#,
        ),
    )
    .await;
    let lan_body = axum::body::to_bytes(lan_block.into_body(), 1024 * 1024).await.unwrap();
    let lan_json: Value = serde_json::from_slice(&lan_body).unwrap();
    assert_eq!(lan_json["result"]["isError"], Value::Bool(true));
    assert!(
        lan_json["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("局域网"),
        "{lan_json}"
    );

    srv_handle.abort();
}

#[tokio::test]
async fn stdio_shared_process_reuses_pid_and_restarts_cleanly() {
    let has_node = std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !has_node {
        return;
    }

    let script = r#"
const rl = require('readline').createInterface({ input: process.stdin });
rl.on('line', (line) => {
  if (!line.trim()) return;
  const req = JSON.parse(line);
  if (req.id === undefined) return;
  let result = {};
  if (req.method === 'initialize') {
    result = { protocolVersion: '2024-11-05', capabilities: { tools: {} }, serverInfo: { name: 'fake-stdio', version: '1.0' } };
  } else if (req.method === 'tools/list') {
    result = { tools: [{ name: 'whoami', description: 'return pid', inputSchema: { type: 'object' } }] };
  } else if (req.method === 'tools/call') {
    result = { content: [{ type: 'text', text: String(process.pid) }], isError: false };
  }
  process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: req.id, result }) + '\n');
});
"#;

    let server = McpServerRecord {
        name: "fake-stdio".into(),
        transport: McpTransport::Stdio,
        command: "node".into(),
        args: vec!["-e".into(), script.into()],
        cwd: String::new(),
        env: BTreeMap::new(),
        url: String::new(),
        headers: BTreeMap::new(),
        enabled: true,
        note: String::new(),
        source: "jolu".into(),
        updated_ms: 0,
        disabled_tools: Vec::new(),
        hub_mode: "auto".into(),
        cached_tools: Vec::new(),
        tools_probed_ms: None,
    };

    let rt = Arc::new(runtime::McpRuntime::new(Duration::from_secs(60)));
    let tools = rt.probe_server(&server).await.unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, "whoami");

    let r1 = rt
        .hub_call_tool(&[server.clone()], false, "fake-stdio__whoami", json!({}))
        .await
        .unwrap();
    let r2 = rt
        .hub_call_tool(&[server.clone()], false, "fake-stdio__whoami", json!({}))
        .await
        .unwrap();
    let pid1 = r1["content"][0]["text"].as_str().unwrap();
    let pid2 = r2["content"][0]["text"].as_str().unwrap();
    assert_eq!(pid1, pid2, "两次调用必须复用同一个共享后台进程 PID");

    rt.restart_server("fake-stdio").await;
    let r3 = rt
        .hub_call_tool(&[server.clone()], false, "fake-stdio__whoami", json!({}))
        .await
        .unwrap();
    let pid3 = r3["content"][0]["text"].as_str().unwrap();
    assert_ne!(pid1, pid3, "重启后应拉起新进程");
    rt.stop_all().await;
}

/// 本机假 HTTP MCP：tools/list 返回给定工具，tools/call 回显工具名与参数。
async fn spawn_mock_mcp(tools: Vec<Value>) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    use axum::response::IntoResponse;
    use axum::routing::post;

    let tools = Arc::new(tools);
    let app = axum::Router::new().route(
        "/mcp",
        post(move |body: axum::body::Bytes| {
            let tools = Arc::clone(&tools);
            async move {
                let req: Value = serde_json::from_slice(&body).unwrap_or_else(|_| json!({}));
                let method = req["method"].as_str().unwrap_or("");
                let Some(id) = req.get("id").cloned().filter(|_| !method.starts_with("notifications/")) else {
                    return (axum::http::StatusCode::ACCEPTED, "").into_response();
                };
                let result = match method {
                    "initialize" => json!({"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"mock-http","version":"1.0"}}),
                    "tools/list" => json!({ "tools": tools.as_ref() }),
                    "tools/call" => {
                        let name = req["params"]["name"].as_str().unwrap_or("");
                        let text = format!("mock-ok:{name}:{}", req["params"]["arguments"]);
                        json!({"content":[{"type":"text","text":text}],"isError":false})
                    }
                    _ => json!({}),
                };
                (
                    axum::http::StatusCode::OK,
                    [(axum::http::header::CONTENT_TYPE, "application/json")],
                    json!({"jsonrpc":"2.0","id":id,"result":result}).to_string(),
                )
                    .into_response()
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (addr, handle)
}

async fn hub_rpc(
    deps: &Arc<crate::proxy::ProxyDeps>,
    rt: &Arc<runtime::McpRuntime>,
    target: &str,
    body: Value,
) -> Value {
    let resp = crate::gateway::mcp_hub::handle_post_with_runtime(
        deps.clone(),
        rt.clone(),
        target,
        false,
        axum::body::Bytes::from(body.to_string()),
    )
    .await;
    let bytes = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn hub_on_demand_gives_two_entries_to_agents_without_tool_search() {
    let mut tools = vec![json!({
        "name": "create_issue",
        "description": "新建 issue",
        "inputSchema": {"type": "object", "properties": {"title": {"type": "string"}}},
    })];
    for i in 0..11 {
        tools.push(json!({"name": format!("op_{i:02}"), "description": "杂项操作", "inputSchema": {"type": "object"}}));
    }
    let (addr, handle) = spawn_mock_mcp(tools).await;

    let deps = crate::proxy::test_support::bare_deps();
    {
        let conn = deps.db.lock().unwrap();
        store::upsert_server(
            &conn,
            &McpServerRecord {
                name: "tracker".into(),
                transport: McpTransport::Http,
                command: String::new(),
                args: Vec::new(),
                cwd: String::new(),
                env: BTreeMap::new(),
                url: format!("http://{addr}/mcp"),
                headers: BTreeMap::new(),
                enabled: true,
                note: String::new(),
                source: "jolu".into(),
                updated_ms: chrono::Utc::now().timestamp_millis(),
                disabled_tools: Vec::new(),
                hub_mode: "auto".into(),
                cached_tools: Vec::new(),
                tools_probed_ms: None,
            },
        )
        .unwrap();
        for agent in ["gemini", "claude-code", "kimi"] {
            store::add_target(&conn, "tracker", agent).unwrap();
        }
    }
    let rt = Arc::new(runtime::McpRuntime::new(Duration::from_secs(60)));
    let names = |resp: &Value| -> Vec<String> {
        resp["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect()
    };
    let list_req = json!({"jsonrpc":"2.0","id":1,"method":"tools/list"});

    // 12 个工具 > 10：Gemini 只拿到两个入口，Claude Code 自己会搜索，拿完整列表
    let gemini = hub_rpc(&deps, &rt, "gemini", list_req.clone()).await;
    assert_eq!(names(&gemini), vec!["find_tools", "call_tool"]);
    let claude = hub_rpc(&deps, &rt, "claude-code", list_req).await;
    assert_eq!(names(&claude).len(), 12);

    // find_tools 带回工具名与参数格式
    let found = hub_rpc(
        &deps,
        &rt,
        "gemini",
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"find_tools","arguments":{"query":"issue"}}}),
    )
    .await;
    let payload: Value = serde_json::from_str(found["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(payload["matches"][0]["name"], "tracker__create_issue");
    assert_eq!(payload["matches"][0]["inputSchema"]["properties"]["title"]["type"], "string");

    // call_tool 转给真正的 server
    let called = hub_rpc(
        &deps,
        &rt,
        "gemini",
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"call_tool","arguments":{"name":"tracker__create_issue","arguments":{"title":"bug"}}}}),
    )
    .await;
    assert_eq!(called["result"]["isError"], Value::Bool(false), "{called}");
    let text = called["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.starts_with("mock-ok:create_issue") && text.contains("bug"), "{text}");

    // 记住了对外名的模型直接调用也行；写错名字按工具失败返回
    let direct = hub_rpc(
        &deps,
        &rt,
        "gemini",
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"tracker__op_03","arguments":{}}}),
    )
    .await;
    assert_eq!(direct["result"]["isError"], Value::Bool(false), "{direct}");
    let wrong = hub_rpc(
        &deps,
        &rt,
        "gemini",
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"call_tool","arguments":{"name":"tracker__missing"}}}),
    )
    .await;
    assert_eq!(wrong["result"]["isError"], Value::Bool(true), "{wrong}");

    // 界面状态：Gemini / Kimi 按需发现，Claude Code 自己搜索
    let root = temp_dir("on-demand-state");
    let state = {
        let conn = deps.db.lock().unwrap();
        let servers = store::list_servers(&conn).unwrap();
        let cfg = McpHubConfig { enabled: true, gateway_running: true, ..McpHubConfig::default() };
        hub_sync::inspect_hub_state(&conn, &agent_paths(&root), &cfg, &servers, Some(&rt))
    };
    let mode = |agent: &str| {
        let item = state.agents.iter().find(|a| a.agent == agent).unwrap();
        (item.discovery.clone(), item.tool_count)
    };
    assert_eq!(mode("gemini"), ("on_demand".to_string(), 12));
    assert_eq!(mode("kimi").0, "on_demand");
    assert_eq!(mode("claude-code").0, "native");
    assert_eq!(mode("codex"), ("native".to_string(), 0));
    assert_eq!(state.on_demand_threshold, on_demand::ON_DEMAND_OVER);

    handle.abort();
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn http_session_cache_reuses_session_and_retries_once_on_expired_404() {
    use axum::response::IntoResponse;
    use axum::routing::post;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    let init_count = Arc::new(AtomicUsize::new(0));
    let expire_first = Arc::new(AtomicBool::new(false));
    let cur_sid = Arc::new(std::sync::Mutex::new(String::from("sess-1")));

    let ic = Arc::clone(&init_count);
    let ef = Arc::clone(&expire_first);
    let cs = Arc::clone(&cur_sid);

    let app = axum::Router::new().route(
        "/mcp",
        post(move |headers: axum::http::HeaderMap, body: axum::body::Bytes| {
            let ic = Arc::clone(&ic);
            let ef = Arc::clone(&ef);
            let cs = Arc::clone(&cs);
            async move {
                let req: Value = serde_json::from_slice(&body).unwrap_or_else(|_| json!({}));
                let method = req["method"].as_str().unwrap_or("");
                if method.starts_with("notifications/") {
                    return (axum::http::StatusCode::ACCEPTED, "").into_response();
                }
                let id = req.get("id").cloned().unwrap_or(json!(1));
                if method == "initialize" {
                    let n = ic.fetch_add(1, Ordering::SeqCst) + 1;
                    let sid = format!("sess-{n}");
                    *cs.lock().unwrap() = sid.clone();
                    return axum::response::Response::builder()
                        .status(axum::http::StatusCode::OK)
                        .header("content-type", "application/json")
                        .header("Mcp-Session-Id", sid)
                        .body(axum::body::Body::from(
                            json!({"jsonrpc":"2.0","id":id,"result":{"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"sess-mock","version":"1.0"}}}).to_string(),
                        ))
                        .unwrap();
                }
                let sent_sid = headers
                    .get("mcp-session-id")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                let active = cs.lock().unwrap().clone();
                if ef.load(Ordering::SeqCst) && sent_sid == "sess-1" {
                    return (axum::http::StatusCode::NOT_FOUND, "session expired").into_response();
                }
                assert_eq!(sent_sid, active, "调用应携带当前有效 Mcp-Session-Id");
                let result = match method {
                    "tools/list" => json!({"tools":[{"name":"echo","description":"d","inputSchema":{"type":"object"}}]}),
                    "tools/call" => json!({"content":[{"type":"text","text":format!("sid:{sent_sid}")}],"isError":false}),
                    _ => json!({}),
                };
                (
                    axum::http::StatusCode::OK,
                    [(axum::http::header::CONTENT_TYPE, "application/json")],
                    json!({"jsonrpc":"2.0","id":id,"result":result}).to_string(),
                )
                    .into_response()
            }
        }),
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let server = McpServerRecord {
        name: "sess-srv".into(),
        transport: McpTransport::Http,
        command: String::new(),
        args: Vec::new(),
        cwd: String::new(),
        env: BTreeMap::new(),
        url: format!("http://{addr}/mcp"),
        headers: BTreeMap::new(),
        enabled: true,
        note: String::new(),
        source: "jolu".into(),
        updated_ms: 0,
        disabled_tools: Vec::new(),
        hub_mode: "auto".into(),
        cached_tools: Vec::new(),
        tools_probed_ms: None,
    };

    let tools = client::http_list_tools(&server, Duration::from_secs(5)).await.unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(init_count.load(Ordering::SeqCst), 1);

    // 复用缓存会话，不触发二次 initialize
    let r1 = client::http_call_tool(&server, "echo", json!({}), Duration::from_secs(5)).await.unwrap();
    assert_eq!(r1["content"][0]["text"], "sid:sess-1");
    assert_eq!(init_count.load(Ordering::SeqCst), 1);

    // 服务端过期 sess-1 -> 自动单次重新握手拿 sess-2 并重试成功
    expire_first.store(true, Ordering::SeqCst);
    let r2 = client::http_call_tool(&server, "echo", json!({}), Duration::from_secs(5)).await.unwrap();
    assert_eq!(r2["content"][0]["text"], "sid:sess-2");
    assert_eq!(init_count.load(Ordering::SeqCst), 2);

    // 新会话继续复用
    let r3 = client::http_call_tool(&server, "echo", json!({}), Duration::from_secs(5)).await.unwrap();
    assert_eq!(r3["content"][0]["text"], "sid:sess-2");
    assert_eq!(init_count.load(Ordering::SeqCst), 2);

    handle.abort();
}

#[tokio::test]
async fn hub_catalog_probes_multiple_servers_in_parallel() {
    use axum::response::IntoResponse;
    use axum::routing::post;

    let mut handles = Vec::new();
    let mut servers = Vec::new();
    for idx in 0..3 {
        let tool_name = format!("t_{idx}");
        let tn = tool_name.clone();
        let app = axum::Router::new().route(
            "/mcp",
            post(move |body: axum::body::Bytes| {
                let tn = tn.clone();
                async move {
                    let req: Value = serde_json::from_slice(&body).unwrap_or_else(|_| json!({}));
                    let method = req["method"].as_str().unwrap_or("");
                    if method.starts_with("notifications/") {
                        return (axum::http::StatusCode::ACCEPTED, "").into_response();
                    }
                    if method == "tools/list" {
                        tokio::time::sleep(Duration::from_millis(160)).await;
                    }
                    let id = req.get("id").cloned().unwrap_or(json!(1));
                    let result = match method {
                        "initialize" => json!({"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"slow-mock","version":"1.0"}}),
                        "tools/list" => json!({"tools":[{"name":tn,"description":"d","inputSchema":{"type":"object"}}]}),
                        _ => json!({}),
                    };
                    (
                        axum::http::StatusCode::OK,
                        [(axum::http::header::CONTENT_TYPE, "application/json")],
                        json!({"jsonrpc":"2.0","id":id,"result":result}).to_string(),
                    )
                        .into_response()
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        handles.push(tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        }));
        servers.push(McpServerRecord {
            name: format!("srv-{idx}"),
            transport: McpTransport::Http,
            command: String::new(),
            args: Vec::new(),
            cwd: String::new(),
            env: BTreeMap::new(),
            url: format!("http://{addr}/mcp"),
            headers: BTreeMap::new(),
            enabled: true,
            note: String::new(),
            source: "jolu".into(),
            updated_ms: 0,
            disabled_tools: Vec::new(),
            hub_mode: "auto".into(),
            cached_tools: Vec::new(),
            tools_probed_ms: None,
        });
    }

    let rt = Arc::new(runtime::McpRuntime::new(Duration::from_secs(60)));
    let started = std::time::Instant::now();
    let catalog = rt.hub_catalog(&servers, false).await;
    let elapsed = started.elapsed();

    let exposed: Vec<String> = catalog.into_iter().map(|t| t.exposed).collect();
    assert_eq!(exposed, vec!["srv-0__t_0", "srv-1__t_1", "srv-2__t_2"]);
    assert!(
        elapsed < Duration::from_millis(420),
        "3 个 160ms 服务应并行探测，实测耗时 {:?}ms",
        elapsed.as_millis()
    );

    for h in handles {
        h.abort();
    }
}

#[tokio::test]
async fn stdio_id_multiplexing_and_single_flight_startup() {
    let has_node = std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !has_node {
        return;
    }

    let script = r#"
const rl = require('readline').createInterface({ input: process.stdin });
rl.on('line', (line) => {
  if (!line.trim()) return;
  const req = JSON.parse(line);
  if (req.id === undefined) return;
  if (req.method === 'initialize') {
    const result = { protocolVersion: '2024-11-05', capabilities: { tools: {} }, serverInfo: { name: 'mux', version: '1.0' } };
    process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: req.id, result }) + '\n');
    return;
  }
  if (req.method === 'tools/list') {
    const result = { tools: [
      { name: 'slow', description: 'slow', inputSchema: { type: 'object' } },
      { name: 'fast', description: 'fast', inputSchema: { type: 'object' } },
      { name: 'pid', description: 'pid', inputSchema: { type: 'object' } },
    ] };
    process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: req.id, result }) + '\n');
    return;
  }
  if (req.method === 'tools/call') {
    const name = req.params.name;
    const delay = name === 'slow' ? 280 : 0;
    setTimeout(() => {
      const result = { content: [{ type: 'text', text: name + ':' + process.pid }], isError: false };
      process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: req.id, result }) + '\n');
    }, delay);
  }
});
"#;

    let server = McpServerRecord {
        name: "mux-stdio".into(),
        transport: McpTransport::Stdio,
        command: "node".into(),
        args: vec!["-e".into(), script.into()],
        cwd: String::new(),
        env: BTreeMap::new(),
        url: String::new(),
        headers: BTreeMap::new(),
        enabled: true,
        note: String::new(),
        source: "jolu".into(),
        updated_ms: 0,
        disabled_tools: Vec::new(),
        hub_mode: "auto".into(),
        cached_tools: vec![
            McpToolInfo { name: "slow".into(), description: "".into(), input_schema: None },
            McpToolInfo { name: "fast".into(), description: "".into(), input_schema: None },
            McpToolInfo { name: "pid".into(), description: "".into(), input_schema: None },
        ],
        tools_probed_ms: None,
    };

    let rt = Arc::new(runtime::McpRuntime::new(Duration::from_secs(60)));
    let servers = vec![server];

    // 1. 并发冷启动触发单飞守卫：两次调用必须落到同一 PID
    let (a, b) = tokio::join!(
        rt.hub_call_tool(&servers, false, "mux-stdio__pid", json!({})),
        rt.hub_call_tool(&servers, false, "mux-stdio__pid", json!({})),
    );
    let pa = a.unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    let pb = b.unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert_eq!(pa, pb, "单飞启动守卫下并发冷启动必须复用同一个进程");

    // 2. JSON-RPC id 多路复用：slow 阻塞 280ms 期间，fast 必须乱序先返回
    let slow_fut = rt.hub_call_tool(&servers, false, "mux-stdio__slow", json!({}));
    tokio::time::sleep(Duration::from_millis(25)).await;
    let fast_started = std::time::Instant::now();
    let fast_fut = rt.hub_call_tool(&servers, false, "mux-stdio__fast", json!({}));
    let ((slow_res, slow_done_at), (fast_res, fast_done_at, fast_elapsed)) = tokio::join!(
        async { (slow_fut.await, std::time::Instant::now()) },
        async { (fast_fut.await, std::time::Instant::now(), fast_started.elapsed()) },
    );
    let fast_text = fast_res.unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    let slow_text = slow_res.unwrap()["content"][0]["text"].as_str().unwrap().to_string();
    assert!(fast_text.starts_with("fast:"));
    assert!(slow_text.starts_with("slow:"));
    assert!(
        fast_done_at < slow_done_at && fast_elapsed < Duration::from_millis(220),
        "fast 应在 slow 完成前乱序返回（fast_elapsed={:?}ms）",
        fast_elapsed.as_millis()
    );

    rt.stop_all().await;
}
