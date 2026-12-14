//! 直连单一供应商（Direct Mode）与自定义 Gemini 协议全链路隔离单测。

use std::path::PathBuf;

use rusqlite::Connection;

use super::diff::redact_line;
use super::direct::direct_candidates;
use super::files::{backup_encrypted, decrypt_snapshot_value, encrypt_snapshot_value, write_group_expected, ExpectedWrite};
use super::gemini_opencode::{
    gemini_plan_direct, gemini_restore_direct, normalize_gemini_direct_base, normalize_opencode_direct_base,
    opencode_restore_direct, opencode_wire_direct,
};
use super::specs::spec;
use super::store::{
    clear_direct_reference, direct_agents_for_connection, mark_idle, mark_pending, mark_wired, set_owner_for_relay,
    token_fingerprint, update_applied, Applied, TierModels, WiringMode, WiringRecord,
};
use super::{claude, codex};

fn open_test_db() -> (Connection, PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "jolu-direct-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("jolu.db");
    let conn = crate::db::open(&db_path).unwrap();
    (conn, dir)
}

fn insert_conn(
    conn: &Connection,
    id: &str,
    name: &str,
    platform: &str,
    kind: &str,
    secret: Option<&str>,
    base_url: Option<&str>,
    protocol: Option<&str>,
    status: &str,
    model: Option<&str>,
    models_json: Option<&str>,
) {
    conn.execute(
        "INSERT INTO connections (id, platform, kind, name, label, secret, masked, base_url, model, protocol, status, created_ms, models_json)
         VALUES (?1, ?2, ?3, ?4, ?4, ?5, 'sk-****', ?6, ?7, ?8, ?9, 1000, ?10)",
        rusqlite::params![id, platform, kind, name, secret, base_url, model, protocol, status, models_json],
    )
    .unwrap();
}

#[test]
fn direct_specs_cover_ccs_9_and_reject_ide_wrappers() {
    for direct_agent in ["claude-code", "codex", "gemini", "opencode", "openclaw", "kimi", "pi", "dsh", "qwen"] {
        assert!(spec(direct_agent).and_then(|s| s.direct).is_some(), "{direct_agent} 应支持直连");
    }
    for relay_only in ["zcode", "workbuddy", "qoder", "qoder-cn", "pencil", "antigravity"] {
        assert!(spec(relay_only).and_then(|s| s.direct).is_none(), "{relay_only} 不应开放直连");
    }
}

#[test]
fn direct_candidates_filter_by_platform_protocol_and_paused_status() {
    let (conn, dir) = open_test_db();
    insert_conn(&conn, "c-claude-auth", "Claude 主号", "claude", "auth", Some("tok-claude"), None, None, "connected", None, None);
    insert_conn(&conn, "c-claude-api", "Claude 官方", "claude", "api", Some("sk-ant-1"), None, None, "connected", Some("claude-sonnet-4-6"), Some(r#"["claude-sonnet-4-6","claude-opus-4-6"]"#));
    insert_conn(&conn, "c-custom-anth", "自建 Anthropic", "custom", "api", Some("sk-anth-proxy"), Some("https://anth.test"), Some("anthropic"), "paused", Some("glm-5"), None);
    insert_conn(&conn, "c-custom-oai", "自建 OpenAI", "custom", "api", Some("sk-oai-proxy"), Some("https://oai.test/v1"), Some("openai"), "connected", Some("gpt-5.2"), None);
    insert_conn(&conn, "c-custom-gem", "自建 Gemini", "custom", "api", Some("AIza-custom"), Some("https://gem.test/v1beta"), Some("gemini"), "connected", Some("gemini-2.5-pro"), None);
    insert_conn(&conn, "c-gemini-off", "Gemini 官方", "gemini", "api", Some("AIza-off"), Some("https://generativelanguage.googleapis.com/v1beta/openai"), None, "connected", Some("gemini-2.5-flash"), None);
    insert_conn(&conn, "c-wb", "WorkBuddy", "workbuddy", "auth", Some("wb-tok"), None, None, "connected", None, None);

    let claude_list = direct_candidates(&conn, "claude-code");
    let ids: Vec<&str> = claude_list.iter().map(|c| c.connection_id.as_str()).collect();
    // R3：列出所有有效 API 供应商与自身官方订阅（不隐藏不兼容协议，仅排除 6 个客户端独占订阅平台）
    assert!(
        ids.contains(&"c-claude-auth")
            && ids.contains(&"c-claude-api")
            && ids.contains(&"c-custom-oai")
            && ids.contains(&"c-custom-gem")
            && ids.contains(&"c-gemini-off")
            && ids.contains(&"c-custom-anth")
    );
    assert!(!ids.contains(&"c-wb"));
    assert_eq!(
        claude_list.iter().find(|c| c.connection_id == "c-claude-api").unwrap().transport,
        "native"
    );
    let oai_on_claude = claude_list.iter().find(|c| c.connection_id == "c-custom-oai").unwrap();
    assert!(oai_on_claude.compatible);
    assert_eq!(oai_on_claude.transport, "bridge");
    assert_eq!(oai_on_claude.bridge_upstream_protocol.as_deref(), Some("openai"));
    assert_eq!(oai_on_claude.bridge_caller_protocol.as_deref(), Some("anthropic"));
    let gem_on_claude = claude_list.iter().find(|c| c.connection_id == "c-custom-gem").unwrap();
    assert!(!gem_on_claude.compatible);
    assert_eq!(gem_on_claude.transport, "none");
    assert!(
        gem_on_claude
            .bridge_reason
            .as_deref()
            .unwrap_or("")
            .contains("暂不支持从 Anthropic 协议转换到 Gemini"),
        "应给出明确中文不兼容原因：{:?}",
        gem_on_claude.bridge_reason
    );
    let paused_on_claude = claude_list.iter().find(|c| c.connection_id == "c-custom-anth").unwrap();
    assert!(!paused_on_claude.compatible, "已暂停应标记不可选并附原因");
    assert_eq!(paused_on_claude.transport, "native");

    let gemini_list = direct_candidates(&conn, "gemini");
    let gem_off = gemini_list.iter().find(|c| c.connection_id == "c-gemini-off").unwrap();
    assert!(gem_off.compatible);
    assert_eq!(gem_off.transport, "native");
    let oai_on_gem = gemini_list.iter().find(|c| c.connection_id == "c-custom-oai").unwrap();
    assert!(oai_on_gem.compatible);
    assert_eq!(oai_on_gem.transport, "bridge");
    let ant_on_gem = gemini_list.iter().find(|c| c.connection_id == "c-claude-api").unwrap();
    assert!(!ant_on_gem.compatible);
    assert_eq!(ant_on_gem.transport, "none");

    let oc_list = direct_candidates(&conn, "opencode");
    assert_eq!(
        oc_list.iter().find(|c| c.connection_id == "c-custom-oai").unwrap().transport,
        "native"
    );
    assert_eq!(
        oc_list.iter().find(|c| c.connection_id == "c-custom-gem").unwrap().transport,
        "none"
    );
    assert!(!oc_list.iter().any(|c| c.connection_id == "c-claude-auth"));

    for tri in ["openclaw", "pi"] {
        let list = direct_candidates(&conn, tri);
        let cids: Vec<&str> = list.iter().map(|c| c.connection_id.as_str()).collect();
        assert!(cids.contains(&"c-claude-api") && cids.contains(&"c-custom-oai") && cids.contains(&"c-custom-gem"));
        assert!(!cids.contains(&"c-claude-auth") && !cids.contains(&"c-wb"));
        assert_eq!(list.iter().find(|c| c.connection_id == "c-custom-gem").unwrap().transport, "native");
    }
    for dual in ["kimi", "dsh"] {
        let list = direct_candidates(&conn, dual);
        assert_eq!(list.iter().find(|c| c.connection_id == "c-custom-oai").unwrap().transport, "native");
        let gem = list.iter().find(|c| c.connection_id == "c-custom-gem").unwrap();
        assert_eq!(gem.transport, "none");
        assert!(!gem.compatible);
    }
    let qwen_list = direct_candidates(&conn, "qwen");
    assert_eq!(qwen_list.iter().find(|c| c.connection_id == "c-custom-oai").unwrap().transport, "native");
    assert_eq!(qwen_list.iter().find(|c| c.connection_id == "c-claude-api").unwrap().transport, "bridge");
    assert_eq!(qwen_list.iter().find(|c| c.connection_id == "c-custom-gem").unwrap().transport, "none");

    assert!(direct_candidates(&conn, "zcode").is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn claude_direct_wire_omits_official_base_clears_api_key_and_sanitizes_models() {
    let orig = r#"{"env":{"ANTHROPIC_API_KEY":"legacy-key","ANTHROPIC_BASE_URL":"https://old.relay","KEEP":"yes"}}"#;
    let snap = claude::claude_snapshot_direct(orig, None, None, &[], None, None).unwrap();
    let tiers = TierModels {
        opus: Some("glm-5[1m]:high".into()),
        sonnet: Some("claude-sonnet-4-6[1m]:medium".into()),
        haiku: None,
        fable: None,
        auto_mode: None,
    };
    let wired = claude::claude_wire_direct(
        orig,
        None,
        "sk-ant-direct",
        Some("glm-5[1m]:high"),
        None,
        None,
        Some("deepseek-chat[1m]:low"),
        Some(&tiers),
        &|_| (None, None),
        &claude::ClaudeExtras::default(),
    )
    .unwrap();
    let v: serde_json::Value = serde_json::from_str(&wired).unwrap();
    assert!(v["env"].get("ANTHROPIC_BASE_URL").is_none(), "官方直连应移除 ANTHROPIC_BASE_URL");
    assert!(v["env"].get("ANTHROPIC_API_KEY").is_none(), "应移除 ANTHROPIC_API_KEY 避免冲突");
    assert_eq!(v["env"]["ANTHROPIC_AUTH_TOKEN"], "sk-ant-direct");
    assert_eq!(v["model"], "glm-5", "非 Claude 模型不应带 [1m] 或 :effort");
    assert_eq!(v["env"]["ANTHROPIC_DEFAULT_OPUS_MODEL"], "glm-5");
    assert_eq!(v["env"]["ANTHROPIC_DEFAULT_SONNET_MODEL"], "claude-sonnet-4-6[1m]", "Claude 家族剥离 :effort 后可保留 [1m]");
    assert_eq!(v["env"]["CLAUDE_CODE_SUBAGENT_MODEL"], "deepseek-chat");

    // token_hash 匹配的正常还原
    let hash = token_fingerprint("sk-ant-direct");
    let restored = claude::claude_restore_direct(
        &wired,
        Some(&snap),
        Some("glm-5"),
        None,
        &["glm-5".into(), "claude-sonnet-4-6[1m]".into(), "deepseek-chat".into()],
        None,
        Some(&Default::default()),
        Some(""),
        Some(&hash),
    )
    .unwrap();
    let rv: serde_json::Value = serde_json::from_str(&restored).unwrap();
    assert_eq!(rv["env"]["ANTHROPIC_API_KEY"], "legacy-key");
    assert_eq!(rv["env"]["ANTHROPIC_BASE_URL"], "https://old.relay");
    assert!(rv["env"].get("ANTHROPIC_AUTH_TOKEN").is_none());

    // F9：用户在配置中手动更换了 ANTHROPIC_AUTH_TOKEN，断开时不得覆盖用户手动值
    let user_edited = wired.replace("sk-ant-direct", "sk-manual-override");
    let f9 = claude::claude_restore_direct(
        &user_edited,
        Some(&snap),
        Some("glm-5"),
        None,
        &[],
        None,
        Some(&Default::default()),
        Some(""),
        Some(&hash),
    )
    .unwrap();
    let f9v: serde_json::Value = serde_json::from_str(&f9).unwrap();
    assert_eq!(f9v["env"]["ANTHROPIC_AUTH_TOKEN"], "sk-manual-override");
}

#[test]
fn codex_direct_preserves_profile_top_model_and_rejects_unsafe_configs() {
    let orig_toml = r#"
model = "gpt-5-codex"
model_provider = "openai"
profile = "work"

[profiles.work]
model_provider = "openai"
model = "o3"

[model_providers.jolu-gateway]
name = "jolu-gateway"
base_url = "http://127.0.0.1:12731"
"#;
    let snap = codex::codex_direct_snapshot(orig_toml, Some(r#"{"tokens":{"access_token":"old"}}"#), None, None).unwrap();
    assert_eq!(snap["auth_existed"], true);
    assert_eq!(snap["profile_model_provider"], "openai");

    let wired = codex::codex_direct_api_wire(orig_toml, Some("https://relay.example.com/v1"), Some("gpt-5.2")).unwrap();
    let doc: toml_edit::DocumentMut = wired.parse().unwrap();
    assert_eq!(doc["model_provider"].as_str(), Some("jolu"));
    assert_eq!(doc["profiles"]["work"]["model_provider"].as_str(), Some("jolu"));
    assert_eq!(doc["model"].as_str(), Some("gpt-5.2"));
    assert!(doc["model_providers"].get("jolu-gateway").is_none(), "应清理网关残留 provider");
    assert_eq!(doc["model_providers"]["jolu"]["wire_api"].as_str(), Some("responses"));

    let restored = codex::codex_direct_api_restore(&wired, Some(&snap), Some("jolu"), Some("gpt-5.2")).unwrap();
    let rdoc: toml_edit::DocumentMut = restored.parse().unwrap();
    assert_eq!(rdoc["model_provider"].as_str(), Some("openai"));
    assert_eq!(rdoc["profiles"]["work"]["model_provider"].as_str(), Some("openai"));
    assert_eq!(rdoc["model"].as_str(), Some("gpt-5-codex"));
    assert!(rdoc.get("model_providers").is_none(), "清理后空 model_providers 表也应移除");

    let bad_store = "cli_auth_credentials_store = \"keyring\"\n";
    assert!(codex::codex_direct_api_wire(bad_store, None, None).is_err(), "非文件存储应拒绝直连修改");
    let bad_prof = "profile = \"p\"\n[profiles.p]\nmodel_providers = {}\n";
    assert!(codex::codex_direct_api_wire(bad_prof, None, None).is_err(), "含局部 model_providers 的 profile 应拒绝");
}

#[test]
fn gemini_and_opencode_direct_round_trip_and_normalization() {
    assert_eq!(normalize_gemini_direct_base(Some("https://generativelanguage.googleapis.com/v1beta/openai")), None);
    assert_eq!(
        normalize_gemini_direct_base(Some("https://proxy.example.com/v1beta")),
        Some("https://proxy.example.com".into())
    );

    let env_orig = "GOOGLE_GEMINI_BASE_URL=https://old.gem\nGEMINI_MODEL=gemini-2.0-flash\n";
    let settings_orig = r#"{"security":{"auth":{"selectedType":"oauth-personal"}}}"#;
    let plan = gemini_plan_direct(
        env_orig,
        settings_orig,
        Some("https://generativelanguage.googleapis.com/v1beta/openai"),
        "AIza-real",
        Some("gemini-2.5-pro"),
        None,
        None,
        None,
    )
    .unwrap();
    assert!(!plan.env.contains("GOOGLE_GEMINI_BASE_URL="), "官方 Gemini 直连应移除 BASE_URL");
    assert!(plan.env.contains("GEMINI_API_KEY=AIza-real"));
    assert!(plan.env.contains("GEMINI_MODEL=gemini-2.5-pro"));
    assert_eq!(super::gemini_opencode::gemini_selected_type(&plan.settings).as_deref(), Some("gemini-api-key"));

    let (restored_env, restored_settings) = gemini_restore_direct(
        &plan.env,
        &plan.settings,
        Some(&plan.snapshot),
        None,
        Some(&token_fingerprint("AIza-real")),
        Some("gemini-2.5-pro"),
    );
    assert!(restored_env.contains("GOOGLE_GEMINI_BASE_URL=https://old.gem"));
    assert!(restored_env.contains("GEMINI_MODEL=gemini-2.0-flash"));
    assert!(!restored_env.contains("GEMINI_API_KEY="));
    assert_eq!(super::gemini_opencode::gemini_selected_type(&restored_settings).as_deref(), Some("oauth-personal"));

    assert_eq!(normalize_opencode_direct_base("anthropic", None), "https://api.anthropic.com/v1");
    assert_eq!(normalize_opencode_direct_base("anthropic", Some("https://gw.test/anthropic")), "https://gw.test/anthropic/v1");
    assert_eq!(normalize_opencode_direct_base("openai", Some("https://ark.cn-beijing.volces.com/api/v3")), "https://ark.cn-beijing.volces.com/api/v3");

    let oc_orig = r#"{"model":"other/gpt-4o","provider":{"other":{"npm":"@ai-sdk/openai"}}}"#;
    let (oc_wired, oc_snap, written_m) = opencode_wire_direct(
        oc_orig,
        "anthropic",
        None,
        "sk-ant-oc",
        "MyClaude",
        &[],
        Some("claude-sonnet-4-6"),
        None,
    )
    .unwrap();
    assert_eq!(written_m.as_deref(), Some("jolu/claude-sonnet-4-6"));
    let ov: serde_json::Value = serde_json::from_str(&oc_wired).unwrap();
    assert_eq!(ov["provider"]["jolu"]["npm"], "@ai-sdk/anthropic");
    assert_eq!(ov["provider"]["jolu"]["options"]["baseURL"], "https://api.anthropic.com/v1");
    assert!(ov["provider"]["jolu"]["models"].as_object().is_some_and(|m| !m.is_empty()));
    assert!(ov["provider"].get("other").is_some(), "OpenCode 应叠加而非覆盖已有 provider");

    let oc_restored = opencode_restore_direct(&oc_wired, oc_snap.as_ref(), written_m.as_deref()).unwrap();
    let orv: serde_json::Value = serde_json::from_str(&oc_restored).unwrap();
    assert_eq!(orv["model"], "other/gpt-4o");
    assert!(orv["provider"].get("jolu").is_none());
    assert!(orv["provider"].get("other").is_some());
}

#[test]
fn snapshot_encryption_redaction_and_toctou_write_guard() {
    let raw = serde_json::json!({"auth_json": "{\"OPENAI_API_KEY\":\"sk-secret-123\"}"});
    let enc = encrypt_snapshot_value(&raw).unwrap();
    assert!(enc.as_str().unwrap().starts_with("enc:v1:"));
    assert!(!enc.to_string().contains("sk-secret-123"));
    assert_eq!(decrypt_snapshot_value(&enc).unwrap(), raw);
    // 兼容未加密旧快照
    let legacy = serde_json::json!({"env": {"ANTHROPIC_BASE_URL": "https://a.test"}});
    assert_eq!(decrypt_snapshot_value(&legacy).unwrap(), legacy);

    // Diff 脱敏：保留非敏感布尔/类型键，遮罩真实凭证
    assert!(!redact_line("requires_openai_auth = true").contains('•'));
    assert!(!redact_line(r#"  "auth_mode": "chatgpt","#).contains('•'));
    assert!(!redact_line(r#"  "selectedType": "gemini-api-key""#).contains('•'));
    assert!(redact_line(r#"  "ANTHROPIC_AUTH_TOKEN": "sk-ant-api03-abcdef123456""#).contains('•'));

    // 加密备份 + TOCTOU 校验
    let dir = std::env::temp_dir().join(format!("jolu-bak-{}", std::process::id()));
    let backup_dir = dir.join("backups");
    std::fs::create_dir_all(&dir).unwrap();
    let target = dir.join("settings.json");
    std::fs::write(&target, b"{\"secret\":\"sk-live-secret\"}").unwrap();
    backup_encrypted(&target, &backup_dir).unwrap();
    let mut entries = std::fs::read_dir(&backup_dir).unwrap().map(|e| e.unwrap().path()).collect::<Vec<_>>();
    assert_eq!(entries.len(), 1);
    let enc_file = std::fs::read(entries.pop().unwrap()).unwrap();
    assert!(!String::from_utf8_lossy(&enc_file).contains("sk-live-secret"), "加密备份绝不含明文");

    // 外部抢先改写后 write_group_expected 必须拒绝
    let mismatch = write_group_expected(&[ExpectedWrite {
        path: target.clone(),
        expected_before: Some(b"{\"secret\":\"stale\"}".to_vec()),
        next: b"{}".to_vec(),
    }]);
    assert!(mismatch.is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn store_and_sync_guard_protect_direct_records_across_relay_switches() {
    let (conn, dir) = open_test_db();
    insert_conn(&conn, "conn-claude", "Claude", "claude", "api", Some("sk-claude-old"), None, None, "connected", None, None);
    insert_conn(&conn, "conn-custom", "Custom", "custom", "api", Some("sk-custom-active"), Some("https://c.test"), Some("anthropic"), "connected", Some("glm-5"), None);

    let applied = Applied {
        base: "https://c.test".into(),
        token: None,
        wiring_mode: Some(WiringMode::Direct),
        connection_id: Some("conn-custom".into()),
        connection_name: Some("Custom".into()),
        direct_kind: Some("api".into()),
        token_hash: Some(token_fingerprint("sk-custom-active")),
        ..Default::default()
    };
    mark_pending(&conn, "claude-code", "inst-1", "direct", None, &applied, None).unwrap();
    mark_wired(&conn, "claude-code", 100).unwrap();

    // Relay 切 owner 不应覆盖 direct 工具
    set_owner_for_relay(&conn, "none").unwrap();
    assert_eq!(super::store::load(&conn, "claude-code").unwrap().owner, "direct");
    assert_eq!(direct_agents_for_connection(&conn, "conn-custom").len(), 1);

    // sync_from_local_with 遇到正在 Direct 接管的 claude-code，不得用本地 custom 密钥覆写官方 claude 连接
    let changed = crate::connections::sync::sync_from_local_with(&conn, &|plat, kind| {
        (plat == "claude" && kind == "api").then(|| crate::connections::LocalPair {
            secret: "sk-custom-active".into(),
            base_url: Some("https://c.test".into()),
        })
    })
    .unwrap();
    assert!(!changed);
    let claude_creds = crate::connections::creds_of(&conn, "conn-claude").unwrap().unwrap();
    assert_eq!(claude_creds.secret.as_deref(), Some("sk-claude-old"));

    let mut updated = applied.clone();
    updated.token_hash = Some(token_fingerprint("sk-custom-v2"));
    update_applied(&conn, "claude-code", &updated).unwrap();
    clear_direct_reference(&conn, "claude-code").unwrap();
    assert!(direct_agents_for_connection(&conn, "conn-custom").is_empty());

    mark_idle(&conn, "claude-code").unwrap();
    assert_eq!(super::store::load(&conn, "claude-code").unwrap().owner, "none");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn custom_gemini_protocol_validation_and_endpoint_building() {
    assert!(crate::connections::valid_protocol("custom", Some("gemini".into())).is_ok());
    assert_eq!(crate::connections::auth_protocol("custom", Some("gemini")), "gemini");
    assert_eq!(crate::connections::auth_protocol("gemini", None), "openai", "既有官方 gemini 默认走 /openai 兼容查列表");

    assert_eq!(
        crate::connections::api_endpoint("https://generativelanguage.googleapis.com", "gemini", "/models").unwrap(),
        "https://generativelanguage.googleapis.com/v1beta/models"
    );
    assert_eq!(
        crate::connections::api_endpoint("https://generativelanguage.googleapis.com/v1beta", "gemini", "/models").unwrap(),
        "https://generativelanguage.googleapis.com/v1beta/models"
    );
    let ids = crate::connections::extract_model_ids(&serde_json::json!({
        "models": [
            {"name": "models/gemini-2.5-pro"},
            {"name": "models/gemini-2.5-flash"}
        ]
    }));
    assert_eq!(ids, vec!["gemini-2.5-pro", "gemini-2.5-flash"]);
}

#[test]
fn extra_direct_agents_wire_drift_and_unwire_round_trip() {
    let root = match std::env::var_os("JOLU_DIRECT_EXTRA_ROOT") {
        Some(v) => PathBuf::from(v),
        None => {
            let root = std::env::temp_dir().join(format!(
                "jolu-direct-extra-{}-{}",
                std::process::id(),
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
            ));
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    &format!("{}::extra_direct_agents_wire_drift_and_unwire_round_trip", module_path!().trim_start_matches("jolu_lib::")),
                    "--nocapture",
                ])
                .env("JOLU_DIRECT_EXTRA_ROOT", &root)
                .env("USERPROFILE", &root)
                .env("HOME", &root)
                .env("KIMI_CODE_HOME", root.join("kimi-code"))
                .env("PI_CODING_AGENT_DIR", root.join("pi-agent"))
                .env("DSH_HOME", root.join("dsh-home"))
                .env("QWEN_HOME", root.join("qwen-home"))
                .env("OPENCLAW_STATE_DIR", root.join("openclaw-state"))
                .env_remove("OPENCLAW_CONFIG_PATH")
                .output()
                .unwrap();
            let _ = std::fs::remove_dir_all(&root);
            assert!(
                output.status.success(),
                "子进程直连往返测试失败：\n{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
    };

    std::fs::create_dir_all(root.join("kimi-code")).unwrap();
    std::fs::write(
        root.join("kimi-code").join("config.toml"),
        "default_model = \"user/orig\"\n[providers.user]\ntype = \"kimi\"\nbase_url = \"https://api.user.test/v1\"\napi_key = \"sk-u\"\n[models.\"user/orig\"]\nprovider = \"user\"\nmodel = \"orig\"\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.join("pi-agent")).unwrap();
    std::fs::write(root.join("pi-agent").join("settings.json"), r#"{"defaultProvider":"hualong","defaultModel":"h-1"}"#).unwrap();
    std::fs::create_dir_all(root.join("dsh-home").join("profiles").join("web")).unwrap();
    std::fs::write(root.join("dsh-home").join(".env"), "KEEP_VAR=1\n").unwrap();
    std::fs::create_dir_all(root.join("qwen-home")).unwrap();
    std::fs::write(root.join("qwen-home").join("settings.json"), r#"{"model":{"name":"orig-qwen","baseUrl":"https://orig.qwen/v1"}}"#).unwrap();
    std::fs::create_dir_all(root.join("openclaw-state")).unwrap();
    std::fs::write(
        root.join("openclaw-state").join("openclaw.json"),
        r#"{"models":{"providers":{"mine":{"baseUrl":"https://mine.test/v1","apiKey":"sk-mine"}}},"agents":{"defaults":{"model":{"primary":"mine/m1"}}}}"#,
    )
    .unwrap();

    let db_path = root.join("jolu.db");
    let conn = crate::db::open(&db_path).unwrap();
    insert_conn(
        &conn,
        "c-oai",
        "Custom OAI",
        "custom",
        "api",
        Some("sk-live-oai"),
        Some("https://api.example.com"),
        Some("openai"),
        "connected",
        Some("gpt-5.2"),
        Some(r#"["gpt-5.2","gpt-5-mini"]"#),
    );
    insert_conn(
        &conn,
        "c-anth",
        "Custom Anth",
        "custom",
        "api",
        Some("sk-live-anth"),
        Some("https://anth.example.com"),
        Some("anthropic"),
        "connected",
        Some("claude-opus-4-6"),
        None,
    );

    let no_meta = |_: &str| None;
    let cases = [
        ("kimi", "c-anth", "https://anth.example.com"),
        ("pi", "c-anth", "https://anth.example.com"),
        ("dsh", "c-oai", "https://api.example.com/v1"),
        ("qwen", "c-oai", "https://api.example.com/v1"),
        ("openclaw", "c-oai", "https://api.example.com/v1"),
    ];

    for (agent, cid, expected_base) in cases {
        let plan = super::direct::plan_wire_direct(&conn, agent, cid, None, None, None, None, None, None, &no_meta, false).unwrap();
        assert_eq!(plan.applied.base, expected_base, "{agent} 规范化地址不匹配");
        assert!(plan.applied.token.is_none(), "{agent} Applied 不得存明文密钥");
        assert!(plan.applied.token_hash.is_some(), "{agent} 应写 token_hash");

        write_group_expected(&plan.files).unwrap();
        let main_path = super::files::config_path(agent).unwrap();
        let wired_text = std::fs::read_to_string(&main_path).unwrap();
        let enc_snap = plan.snapshot.as_ref().map(|v| encrypt_snapshot_value(v).unwrap().to_string());
        let rec = WiringRecord {
            agent: agent.into(),
            state: "wired".into(),
            instance_id: "inst-1".into(),
            original_json: enc_snap,
            applied_json: serde_json::to_string(&plan.applied).ok(),
            token: None,
            owner: "direct".into(),
            wired_ms: Some(1000),
        };
        assert!(super::direct::is_wired_direct(agent, &wired_text, &rec), "{agent} 写入后应判定为已直连");

        let drifted = wired_text.replace(expected_base, "https://hijacked.invalid");
        assert!(!super::direct::is_wired_direct(agent, &drifted, &rec), "{agent} 篡改地址后应检测漂移");

        let saved = rec
            .original_json
            .as_deref()
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
            .map(|v| decrypt_snapshot_value(&v).unwrap());
        let unwire_actions = super::direct::plan_unwire_direct_actions(agent, &main_path, &wired_text, saved, &rec)
            .unwrap()
            .expect("未漂移时应返回还原动作");
        for action in unwire_actions {
            match action.next {
                Some(bytes) => std::fs::write(&action.path, bytes).unwrap(),
                None => {
                    let _ = std::fs::remove_file(&action.path);
                }
            }
        }
        let restored = std::fs::read_to_string(&main_path).unwrap_or_default();
        assert!(!super::direct::is_wired_direct(agent, &restored, &rec), "{agent} 还原后不得再判为直连");
    }

    let kimi_after: toml_edit::DocumentMut = std::fs::read_to_string(root.join("kimi-code").join("config.toml")).unwrap().parse().unwrap();
    assert_eq!(kimi_after.get("default_model").and_then(|v| v.as_str()), Some("user/orig"));
    assert_eq!(kimi_after.get("providers").and_then(|v| v.get("user")).and_then(|v| v.get("api_key")).and_then(|v| v.as_str()), Some("sk-u"));
    let pi_after: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("pi-agent").join("settings.json")).unwrap()).unwrap();
    assert_eq!(pi_after["defaultProvider"], "hualong");
    let qwen_after: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("qwen-home").join("settings.json")).unwrap()).unwrap();
    assert_eq!(qwen_after["model"]["name"], "orig-qwen");
    let claw_after: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("openclaw-state").join("openclaw.json")).unwrap()).unwrap();
    assert_eq!(claw_after["agents"]["defaults"]["model"]["primary"], "mine/m1");
    assert_eq!(std::fs::read_to_string(root.join("dsh-home").join(".env")).unwrap().trim(), "KEEP_VAR=1");
}

#[test]
fn installed_direct_cli_without_config_file_is_unblocked_and_creates_config() {
    const ROOT: &str = "JOLU_DIRECT_NOCFG_ROOT";
    let root = match std::env::var_os(ROOT) {
        Some(v) => PathBuf::from(v),
        None => {
            let root = std::env::temp_dir().join(format!(
                "jolu-direct-nocfg-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let bins = root.join("bins");
            std::fs::create_dir_all(&bins).unwrap();
            let bin_name = if cfg!(windows) { "kimi.exe" } else { "kimi" };
            std::fs::write(bins.join(bin_name), b"MZ").unwrap();

            let test_name = format!(
                "{}::installed_direct_cli_without_config_file_is_unblocked_and_creates_config",
                module_path!().trim_start_matches("jolu_lib::")
            );
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &test_name, "--nocapture"])
                .env(ROOT, &root)
                .env("USERPROFILE", &root)
                .env("HOME", &root)
                .env("APPDATA", root.join("appdata"))
                .env("LOCALAPPDATA", root.join("localappdata"))
                .env("PATH", &bins)
                .env("KIMI_CODE_HOME", root.join("kimi-code"))
                .env("WORKBUDDY_CONFIG_DIR", root.join("workbuddy-home"))
                .env_remove("KIMI_SHARE_DIR")
                .output()
                .unwrap();
            let _ = std::fs::remove_dir_all(&root);
            assert!(
                output.status.success(),
                "无配置文件的已安装 CLI 直连测试失败：\n{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
    };

    crate::agent_discovery::forget_bin_lookups();
    let cfg_path = super::files::config_path("kimi").unwrap();
    assert!(!cfg_path.exists(), "前置条件：kimi 配置文件尚未生成");
    assert!(crate::agent_discovery::has_cli("kimi"), "PATH 上应检测到 kimi CLI");

    let st = super::status_with("kimi", 12731, None);
    assert!(!st.wired);
    assert!(st.supports_direct);
    assert_eq!(st.reason, None, "已检测到 CLI 时不应因缺少配置文件被阻塞");
    assert_eq!(st.config_path.as_deref(), Some(cfg_path.to_string_lossy().as_ref()));

    // 非直连 / 无 CLI 工具仍保持缺少配置阻塞
    let wb_st = super::status_with("workbuddy", 12731, None);
    assert!(!wb_st.supports_direct);
    assert_eq!(wb_st.reason.as_deref(), Some("尚未安装或未生成配置文件"));

    // 曾经接线但配置文件被删（record.state != idle）仍报 removed
    let removed_rec = WiringRecord {
        agent: "kimi".into(),
        instance_id: "inst-1".into(),
        owner: "direct".into(),
        state: "wired".into(),
        original_json: None,
        applied_json: Some(serde_json::to_string(&Applied {
            base: "https://api.example.com/v1".into(),
            wiring_mode: Some(WiringMode::Direct),
            connection_id: Some("c-oai".into()),
            direct_kind: Some("api".into()),
            ..Default::default()
        }).unwrap()),
        token: None,
        wired_ms: Some(1000),
    };
    let removed_st = super::status_with("kimi", 12731, Some(&removed_rec));
    assert_eq!(removed_st.reason.as_deref(), Some("尚未安装或未生成配置文件"));
    assert_eq!(removed_st.drift.as_deref(), Some("removed"));

    // 执行直连规划并落盘，应自动创建父目录与配置文件
    let conn = crate::db::open(&root.join("jolu.db")).unwrap();
    insert_conn(
        &conn,
        "c-oai",
        "Custom OAI",
        "custom",
        "api",
        Some("sk-live-oai"),
        Some("https://api.example.com"),
        Some("openai"),
        "connected",
        Some("gpt-5.2"),
        None,
    );
    let plan = super::direct::plan_wire_direct(
        &conn,
        "kimi",
        "c-oai",
        Some("gpt-5.2"),
        None,
        None,
        None,
        None,
        None,
        &|_| None,
        false,
    )
    .unwrap();
    write_group_expected(&plan.files).unwrap();
    assert!(cfg_path.is_file(), "直连落盘应自动生成父目录和配置文件");

    mark_pending(&conn, "kimi", "inst-1", "direct", None, &plan.applied, None).unwrap();
    mark_wired(&conn, "kimi", 1000).unwrap();
    let rec = super::store::load(&conn, "kimi").unwrap();
    let wired_st = super::status_with("kimi", 12731, Some(&rec));
    assert!(wired_st.wired);
    assert!(wired_st.is_direct_wired);
    assert_eq!(wired_st.drift, None);
    assert_eq!(wired_st.reason, None);
}

#[test]
fn m3_candidate_ordering_active_first_and_protocol_urls_preference() {
    let (conn, dir) = open_test_db();
    insert_conn(&conn, "c-oai", "仅 OpenAI", "custom", "api", Some("sk-oai"), Some("https://oai.test/v1"), Some("openai"), "connected", Some("gpt-5"), None);
    insert_conn(&conn, "c-gem", "仅 Gemini", "custom", "api", Some("AIza-gem"), Some("https://gem.test/v1beta"), Some("gemini"), "connected", Some("gemini-2.5-pro"), None);
    insert_conn(&conn, "c-ant", "仅 Anthropic", "custom", "api", Some("sk-ant"), Some("https://ant.test"), Some("anthropic"), "connected", Some("claude-sonnet-4-6"), None);
    conn.execute(
        "INSERT INTO connections (id, platform, kind, name, label, secret, masked, base_url, model, protocol, supported_protocols_json, protocol_urls_json, status, created_ms)
         VALUES ('c-multi', 'custom', 'api', '多协议供应商', '多协议供应商', 'sk-multi', 'sk-****', 'https://default.test/v1', 'gpt-5', 'openai', '[\"openai\",\"anthropic\"]', '{\"anthropic\":\"https://anth-override.test\",\"openai\":\"https://oai-override.test/v1\"}', 'connected', 1001)",
        [],
    )
    .unwrap();
    // 排除的客户端独占平台（trae/workbuddy/qoder/qoder-cn/antigravity/croli）不进任何直连候选
    for excluded in ["trae", "workbuddy", "qoder", "qoder-cn", "antigravity", "croli"] {
        insert_conn(&conn, &format!("ex-{excluded}"), excluded, excluded, "auth", Some("tok"), None, None, "connected", None, None);
    }

    // 把 bridge 连接 c-oai 设为当前激活，验证激活置顶，其次 native -> bridge -> incompatible
    let applied = Applied {
        base: "http://127.0.0.1:18080/direct/claude-code".into(),
        wiring_mode: Some(WiringMode::DirectBridge),
        connection_id: Some("c-oai".into()),
        direct_kind: Some("api".into()),
        ..Default::default()
    };
    mark_pending(&conn, "claude-code", "inst-1", "direct", None, &applied, None).unwrap();
    mark_wired(&conn, "claude-code", 2000).unwrap();

    let list = direct_candidates(&conn, "claude-code");
    assert_eq!(list.len(), 4, "应仅包含 4 个 API 连接，排除 6 个独占订阅平台");
    assert_eq!(list[0].connection_id, "c-oai");
    assert!(list[0].active);
    assert_eq!(list[0].transport, "bridge");
    // 接下来应是两个 native（c-ant 与 c-multi），最后才是 incompatible 的 c-gem
    assert_eq!(list[1].transport, "native");
    assert_eq!(list[2].transport, "native");
    assert_eq!(list[3].connection_id, "c-gem");
    assert_eq!(list[3].transport, "none");

    // 验证 protocol_urls 覆盖在规划原生直连时生效
    let plan = super::direct::plan_wire_direct(
        &conn,
        "claude-code",
        "c-multi",
        Some("claude-sonnet-4-6"),
        None,
        None,
        None,
        None,
        None,
        &|_| None,
        false,
    )
    .unwrap();
    assert_eq!(plan.applied.wiring_mode, Some(WiringMode::Direct));
    assert_eq!(plan.applied.direct_upstream_protocol.as_deref(), Some("anthropic"));
    assert_eq!(plan.applied.base, "https://anth-override.test");

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn m3_direct_bridge_all_9_clis_plan_port_rewrite_and_external_edit_guard() {
    let dir = match std::env::var_os("JOLU_M3_9CLI_ROOT") {
        Some(v) => PathBuf::from(v),
        None => {
            let root = std::env::temp_dir().join(format!(
                "jolu-m3-9cli-{}-{}",
                std::process::id(),
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
            ));
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    &format!("{}::m3_direct_bridge_all_9_clis_plan_port_rewrite_and_external_edit_guard", module_path!().trim_start_matches("jolu_lib::")),
                    "--nocapture",
                ])
                .env("JOLU_M3_9CLI_ROOT", &root)
                .env("USERPROFILE", &root)
                .env("HOME", &root)
                .env("APPDATA", root.join("appdata"))
                .env("LOCALAPPDATA", root.join("localappdata"))
                .env("KIMI_CODE_HOME", root.join("kimi-code"))
                .env("PI_CODING_AGENT_DIR", root.join("pi-agent"))
                .env("DSH_HOME", root.join("dsh-home"))
                .env("QWEN_HOME", root.join("qwen-home"))
                .env("OPENCLAW_STATE_DIR", root.join("openclaw-state"))
                .env_remove("OPENCLAW_CONFIG_PATH")
                .env_remove("KIMI_SHARE_DIR")
                .output()
                .unwrap();
            let _ = std::fs::remove_dir_all(&root);
            assert!(
                output.status.success(),
                "9-CLI DirectBridge 子进程测试失败：\n{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
    };

    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("jolu.db");
    let conn = crate::db::open(&db_path).unwrap();

    insert_conn(&conn, "c-oai", "Bridge OAI", "custom", "api", Some("sk-upstream-secret-oai"), Some("https://oai.upstream/v1"), Some("openai"), "connected", Some("gpt-5"), None);
    insert_conn(&conn, "c-ant", "Bridge Ant", "custom", "api", Some("sk-upstream-secret-ant"), Some("https://ant.upstream"), Some("anthropic"), "connected", Some("claude-sonnet-4-6"), None);
    insert_conn(&conn, "c-gem", "Bridge Gem", "custom", "api", Some("AIza-upstream-secret-gem"), Some("https://gem.upstream/v1beta"), Some("gemini"), "connected", Some("gemini-2.5-pro"), None);

    let agents_9 = [
        ("claude-code", "c-oai", "openai", "anthropic", "https://oai.upstream/v1"),
        ("codex", "c-ant", "anthropic", "openai_responses", "https://ant.upstream"),
        ("gemini", "c-oai", "openai", "gemini", "https://oai.upstream/v1"),
        ("opencode", "c-gem", "gemini", "openai", "https://gem.upstream/v1beta"),
        ("openclaw", "c-gem", "gemini", "openai", "https://gem.upstream/v1beta"),
        ("kimi", "c-gem", "gemini", "openai", "https://gem.upstream/v1beta"),
        ("pi", "c-gem", "gemini", "openai", "https://gem.upstream/v1beta"),
        ("dsh", "c-gem", "gemini", "openai", "https://gem.upstream/v1beta"),
        ("qwen", "c-ant", "anthropic", "openai", "https://ant.upstream"),
    ];

    // 为 claude-code 预置初始用户配置，验证跨端口迁移时完整保留初始快照（A4）
    let claude_cfg = super::files::config_path("claude-code").unwrap();
    std::fs::create_dir_all(claude_cfg.parent().unwrap()).unwrap();
    std::fs::write(&claude_cfg, r#"{"env":{"KEEP":"1"},"model":"sonnet"}"#).unwrap();

    for (agent, conn_id, up_proto, caller_proto, up_base) in agents_9 {
        let flavor = spec(agent).and_then(|s| s.direct).unwrap().flavor;
        let src = super::direct::load_source_by_id(&conn, conn_id).unwrap();
        let token = super::direct_bridge::generate_bridge_token(agent);
        assert!(token.starts_with(&format!("jolu-bridge-{agent}-")));
        let plan = super::direct_bridge::plan_wire_bridge_with_context(
            flavor,
            agent,
            &src,
            up_proto,
            caller_proto,
            Some(up_base.to_string()),
            18080,
            &token,
            src.model.clone(),
            None,
            None,
            "",
            None,
            None,
            None,
            &|_| None,
            false,
        )
        .unwrap_or_else(|e| panic!("{agent} DirectBridge 规划失败：{e}"));

        assert_eq!(plan.applied.wiring_mode, Some(WiringMode::DirectBridge));
        assert_eq!(plan.applied.token.as_deref(), Some(token.as_str()));
        assert!(
            plan.applied.base.contains("127.0.0.1:18080/direct/"),
            "{agent} Applied.base 应指向本地桥接路径：{}",
            plan.applied.base
        );
        let applied_json = serde_json::to_string(&plan.applied).unwrap();
        assert!(!applied_json.contains("sk-upstream-secret-"), "{agent} Applied 不得含上游密钥");
        assert!(!applied_json.contains("AIza-upstream-secret-"), "{agent} Applied 不得含上游密钥");

        write_group_expected(&plan.files).unwrap();
        let mut saw_token = false;
        for item in &plan.files {
            let text = String::from_utf8_lossy(&item.next);
            assert!(!text.contains("sk-upstream-secret-"), "{agent} 落盘文件不得含上游明文密钥");
            assert!(!text.contains("AIza-upstream-secret-"), "{agent} 落盘文件不得含上游明文密钥");
            if text.contains(&token) {
                saw_token = true;
            }
        }
        assert!(saw_token, "{agent} 落盘文件组应至少有一个文件写入桥接令牌 {token}");

        let snap_enc = plan
            .snapshot
            .as_ref()
            .map(|v| serde_json::to_string(&encrypt_snapshot_value(v).unwrap()).unwrap());
        mark_pending(&conn, agent, "inst-1", "direct", snap_enc.as_deref(), &plan.applied, None).unwrap();
        mark_wired(&conn, agent, 1000).unwrap();
        let rec = super::store::load(&conn, agent).unwrap();
        let cfg_path = super::files::config_path(agent).unwrap();
        let disk_text_18080 = std::fs::read_to_string(&cfg_path).unwrap();
        assert!(
            super::direct_bridge::is_wired_bridge(agent, &disk_text_18080, &rec),
            "{agent} 落盘后应识别为 DirectBridge 已接线"
        );
        assert!(super::direct_bridge::is_bridge_ours_any_port(agent, &disk_text_18080, &rec));

        let st = super::status_with(agent, 18080, Some(&rec));
        assert!(st.wired && st.is_direct_wired && st.is_direct_bridge && !st.is_native_direct);
        assert_eq!(st.direct_transport.as_deref(), Some("bridge"));

        // 端口迁移 18080 -> 19090（保留初始快照）
        let plan_new_port = super::direct_bridge::plan_wire_bridge_with_context(
            flavor,
            agent,
            &src,
            up_proto,
            caller_proto,
            Some(up_base.to_string()),
            19090,
            &token,
            src.model.clone(),
            None,
            None,
            "",
            None,
            plan.snapshot.clone(),
            Some(&plan.applied),
            &|_| None,
            false,
        )
        .unwrap();
        assert!(plan_new_port.applied.base.contains("127.0.0.1:19090/direct/"));
        assert_eq!(plan_new_port.snapshot, plan.snapshot, "{agent} 换端口必须保留初始快照");
        write_group_expected(&plan_new_port.files).unwrap();
        update_applied(&conn, agent, &plan_new_port.applied).unwrap();
        let rec_new = super::store::load(&conn, agent).unwrap();
        let disk_text_19090 = std::fs::read_to_string(&cfg_path).unwrap();
        assert!(super::direct_bridge::is_wired_bridge(agent, &disk_text_19090, &rec_new));
        assert!(!super::direct_bridge::is_wired_bridge(agent, &disk_text_18080, &rec_new));
        assert!(super::direct_bridge::is_bridge_ours_any_port(agent, &disk_text_18080, &rec_new));

        // 外部改写保护：修改桥接令牌后 is_bridge_ours_any_port 必须返回 false
        if let Some(first_file) = plan_new_port
            .files
            .iter()
            .find(|f| String::from_utf8_lossy(&f.next).contains(&token))
        {
            let saved = std::fs::read(&first_file.path).unwrap();
            let modified = String::from_utf8_lossy(&saved).replace(&token, "external-manual-token");
            std::fs::write(&first_file.path, modified.as_bytes()).unwrap();
            let modified_disk = std::fs::read_to_string(&cfg_path).unwrap();
            assert!(
                !super::direct_bridge::is_bridge_ours_any_port(agent, &modified_disk, &rec_new),
                "{agent} 外部篡改后不得再判为 ours"
            );
            assert!(
                super::reusable_snapshot(agent, 19090, Some(&rec_new)).is_none(),
                "{agent} 外部篡改后不得再复用旧快照（防止覆盖用户意图）"
            );
            if agent == "claude-code" {
                let _ = super::unwire(agent, 19090, Some(&rec_new)).unwrap();
                let after_unwire = std::fs::read_to_string(&first_file.path).unwrap();
                assert!(
                    after_unwire.contains("external-manual-token"),
                    "F9：外部手动修改的令牌在断开时不得被覆盖"
                );
            }
            // 恢复回来再测无损断开
            std::fs::write(&first_file.path, &saved).unwrap();
            let restored_disk = std::fs::read_to_string(&cfg_path).unwrap();
            assert!(super::direct_bridge::is_bridge_ours_any_port(agent, &restored_disk, &rec_new));
        }

        assert!(super::unwire(agent, 19090, Some(&rec_new)).unwrap(), "{agent} 未被外部修改时断开应成功返回 true");
        mark_idle(&conn, agent).unwrap();
    }
}

#[test]
fn m3_three_state_lossless_snapshot_round_trip() {
    let initial_claude = r#"{"env":{"ANTHROPIC_BASE_URL":"https://user.original/v1","KEEP":"yes"},"model":"sonnet"}"#;
    let dir = std::env::temp_dir().join(format!(
        "jolu-a4-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let orig_snap = claude::claude_snapshot_direct(initial_claude, None, None, &[], None, None).unwrap();
    let orig_snap_json = orig_snap.to_string();
    let encrypted = encrypt_snapshot_value(&orig_snap).unwrap();
    assert_eq!(decrypt_snapshot_value(&encrypted).unwrap(), orig_snap);

    let rec_bridge = WiringRecord {
        agent: "claude-code".into(),
        instance_id: "inst-1".into(),
        owner: "direct".into(),
        state: "wired".into(),
        original_json: Some(orig_snap_json.clone()),
        applied_json: Some(
            serde_json::to_string(&Applied {
                base: "http://127.0.0.1:18080/direct/claude-code".into(),
                token: Some("jolu-bridge-claude-code-0011223344556677".into()),
                token_hash: Some(token_fingerprint("jolu-bridge-claude-code-0011223344556677")),
                wiring_mode: Some(WiringMode::DirectBridge),
                connection_id: Some("c1".into()),
                direct_kind: Some("api".into()),
                ..Default::default()
            })
            .unwrap(),
        ),
        token: None,
        wired_ms: Some(1000),
    };
    assert!(rec_bridge.is_direct());
    assert!(rec_bridge.is_direct_bridge());
    assert!(!rec_bridge.is_native_direct());

    let db = crate::db::open(&dir.join("jolu.db")).unwrap();
    mark_pending(&db, "claude-code", "inst-1", "direct", Some(&orig_snap_json), &rec_bridge.applied().unwrap(), None).unwrap();
    mark_wired(&db, "claude-code", 1000).unwrap();
    set_owner_for_relay(&db, "none").unwrap();
    let loaded = super::store::load(&db, "claude-code").unwrap();
    assert_eq!(loaded.owner, "direct", "Relay 还原不得清除 DirectBridge 的 owner=direct 记录");
    assert!(loaded.is_direct_bridge());
    assert_eq!(loaded.original_json.as_deref(), Some(orig_snap_json.as_str()));

    let restored = claude::claude_restore_direct(
        r#"{"env":{"ANTHROPIC_BASE_URL":"http://127.0.0.1:18080/direct/claude-code","ANTHROPIC_AUTH_TOKEN":"jolu-bridge-claude-code-0011223344556677","KEEP":"yes"},"model":"glm-5"}"#,
        Some(&orig_snap),
        Some("glm-5"),
        None,
        &[],
        None,
        Some(&Default::default()),
        Some(""),
        Some(&token_fingerprint("jolu-bridge-claude-code-0011223344556677")),
    )
    .unwrap();
    let rv: serde_json::Value = serde_json::from_str(&restored).unwrap();
    assert_eq!(rv["env"]["ANTHROPIC_BASE_URL"], "https://user.original/v1");
    assert_eq!(rv["model"], "sonnet");
    assert!(rv["env"].get("ANTHROPIC_AUTH_TOKEN").is_none());
    mark_idle(&db, "claude-code").unwrap();
    let after_idle = super::store::load(&db, "claude-code").unwrap();
    assert!(!after_idle.is_direct());
    assert!(!after_idle.is_direct_bridge());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn m3_sync_direct_smooth_upgrade_downgrade_and_unwire_preserving_snapshot() {
    const ROOT: &str = "JOLU_SYNC_DIRECT_ROOT";
    let root = match std::env::var_os(ROOT) {
        Some(v) => PathBuf::from(v),
        None => {
            let root = std::env::temp_dir().join(format!(
                "jolu-sync-direct-{}-{}",
                std::process::id(),
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
            ));
            let test_name = format!(
                "{}::m3_sync_direct_smooth_upgrade_downgrade_and_unwire_preserving_snapshot",
                module_path!().trim_start_matches("jolu_lib::")
            );
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &test_name, "--nocapture"])
                .env(ROOT, &root)
                .env("USERPROFILE", &root)
                .env("HOME", &root)
                .output()
                .unwrap();
            let _ = std::fs::remove_dir_all(&root);
            assert!(
                output.status.success(),
                "sync_direct 升降级往返测试失败：\n{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
    };

    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let cfg_path = super::files::config_path("claude-code").unwrap();
    std::fs::create_dir_all(cfg_path.parent().unwrap()).unwrap();
    std::fs::write(&cfg_path, r#"{"env":{"ANTHROPIC_BASE_URL":"https://user.original/v1","KEEP":"yes"},"model":"sonnet"}"#).unwrap();

    let conn = crate::db::open(&root.join("jolu.db")).unwrap();
    insert_conn(
        &conn,
        "c-sync",
        "Sync Relay",
        "custom",
        "api",
        Some("sk-sync-secret"),
        Some("https://oai.relay.test/v1"),
        Some("openai"),
        "connected",
        Some("gpt-5"),
        None,
    );

    // 1. 初始只有 openai -> Claude Code 走 DirectBridge
    let init_plan = super::direct::plan_wire_direct_with_bridge(
        &conn, "claude-code", "c-sync", Some("gpt-5"), None, None, None, None, None, &|_| None, false, 18080, None,
    ).unwrap();
    assert_eq!(init_plan.applied.wiring_mode, Some(WiringMode::DirectBridge));
    let enc_snap = init_plan.snapshot.as_ref().map(|v| encrypt_snapshot_value(v).unwrap().to_string());
    write_group_expected(&init_plan.files).unwrap();
    mark_pending(&conn, "claude-code", "inst-1", "direct", enc_snap.as_deref(), &init_plan.applied, init_plan.applied.token.as_deref()).unwrap();
    mark_wired(&conn, "claude-code", 1000).unwrap();

    // 2. 不换 secret 补勾 anthropic + 分协议覆盖地址 -> 候选升级为 native，平滑升为 Direct 并保留最初快照
    let mut urls = std::collections::HashMap::new();
    urls.insert("anthropic".to_string(), "https://anth.override.test".to_string());
    crate::connections::update_protocol_and_params(
        &conn,
        "c-sync",
        Some("https://oai.relay.test/v1"),
        Some("claude-sonnet-4-6"),
        None,
        None,
        Some("anthropic"),
        Some(&["openai".into(), "anthropic".into()]),
        Some(&urls),
        None,
    ).unwrap();
    assert_eq!(crate::connections::creds_of(&conn, "c-sync").unwrap().unwrap().secret.as_deref(), Some("sk-sync-secret"));
    let cand_up = direct_candidates(&conn, "claude-code").into_iter().find(|c| c.connection_id == "c-sync").unwrap();
    assert_eq!(cand_up.transport, "native");
    assert_eq!(cand_up.base_url.as_deref(), Some("https://anth.override.test"));

    let rec_bridge = super::store::load(&conn, "claude-code").unwrap();
    let reusable = super::reusable_snapshot("claude-code", 18080, Some(&rec_bridge)).map(str::to_string);
    assert!(reusable.is_some());
    let up_plan = super::direct::plan_wire_direct_with_bridge(
        &conn, "claude-code", "c-sync", Some("claude-sonnet-4-6"), None, None, None, reusable.as_deref(), Some(&rec_bridge), &|_| None, false, 18080, None,
    ).unwrap();
    assert_eq!(up_plan.applied.wiring_mode, Some(WiringMode::Direct));
    assert_eq!(up_plan.applied.base, "https://anth.override.test");
    assert_eq!(up_plan.snapshot, init_plan.snapshot, "升级必须保留最初 Idle 原值快照");
    write_group_expected(&up_plan.files).unwrap();
    let up_snap = up_plan.snapshot.as_ref().map(|v| encrypt_snapshot_value(v).unwrap().to_string());
    mark_pending(&conn, "claude-code", "inst-1", "direct", up_snap.as_deref(), &up_plan.applied, None).unwrap();
    mark_wired(&conn, "claude-code", 2000).unwrap();
    let disk_native: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg_path).unwrap()).unwrap();
    assert_eq!(disk_native["env"]["ANTHROPIC_BASE_URL"], "https://anth.override.test");
    assert_eq!(disk_native["env"]["ANTHROPIC_AUTH_TOKEN"], "sk-sync-secret");

    // 3. 取消勾选 anthropic（回到 openai）-> 平滑降级回 DirectBridge 并继续保留最初快照
    crate::connections::update_protocol_and_params(
        &conn,
        "c-sync",
        Some("https://oai.relay.test/v1"),
        Some("gpt-5"),
        None,
        None,
        Some("openai"),
        Some(&["openai".into()]),
        Some(&std::collections::HashMap::new()),
        None,
    ).unwrap();
    let cand_down = direct_candidates(&conn, "claude-code").into_iter().find(|c| c.connection_id == "c-sync").unwrap();
    assert_eq!(cand_down.transport, "bridge");
    let rec_native = super::store::load(&conn, "claude-code").unwrap();
    let reusable_down = super::reusable_snapshot("claude-code", 18080, Some(&rec_native)).map(str::to_string);
    let down_plan = super::direct::plan_wire_direct_with_bridge(
        &conn, "claude-code", "c-sync", Some("gpt-5"), None, None, None, reusable_down.as_deref(), Some(&rec_native), &|_| None, false, 18080, None,
    ).unwrap();
    assert_eq!(down_plan.applied.wiring_mode, Some(WiringMode::DirectBridge));
    assert_eq!(down_plan.applied.base, "http://127.0.0.1:18080/direct/claude-code");
    assert_eq!(down_plan.snapshot, init_plan.snapshot);
    write_group_expected(&down_plan.files).unwrap();
    let down_snap = down_plan.snapshot.as_ref().map(|v| encrypt_snapshot_value(v).unwrap().to_string());
    mark_pending(&conn, "claude-code", "inst-1", "direct", down_snap.as_deref(), &down_plan.applied, down_plan.applied.token.as_deref()).unwrap();
    mark_wired(&conn, "claude-code", 3000).unwrap();
    let disk_bridge = std::fs::read_to_string(&cfg_path).unwrap();
    assert!(!disk_bridge.contains("sk-sync-secret"), "降级为 DirectBridge 后磁盘绝不能留上游明文密钥");
    assert!(disk_bridge.contains("jolu-bridge-claude-code-"));

    // 4. 改为不支持转换的 gemini -> 候选不可用，安全断开还原最初配置
    crate::connections::update_protocol_and_params(
        &conn, "c-sync", Some("https://gem.test/v1beta"), Some("gemini-2.5-pro"), None, None, Some("gemini"), Some(&["gemini".into()]), None, None,
    ).unwrap();
    let cand_bad = direct_candidates(&conn, "claude-code").into_iter().find(|c| c.connection_id == "c-sync").unwrap();
    assert!(!cand_bad.compatible);
    let rec_final = super::store::load(&conn, "claude-code").unwrap();
    assert!(super::unwire("claude-code", 18080, Some(&rec_final)).unwrap());
    let restored: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg_path).unwrap()).unwrap();
    assert_eq!(restored["env"]["ANTHROPIC_BASE_URL"], "https://user.original/v1");
    assert_eq!(restored["env"]["KEEP"], "yes");
    assert_eq!(restored["model"], "sonnet");
}

#[test]
fn r5_9_claude_direct_bridge_preserves_mode_and_effort_and_tiers() {
    const ROOT: &str = "JOLU_R59_BRIDGE_ROOT";
    let root = match std::env::var_os(ROOT) {
        Some(v) => PathBuf::from(v),
        None => {
            let root = std::env::temp_dir().join(format!(
                "jolu-r59-bridge-{}-{}",
                std::process::id(),
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
            ));
            let test_name = format!(
                "{}::r5_9_claude_direct_bridge_preserves_mode_and_effort_and_tiers",
                module_path!().trim_start_matches("jolu_lib::")
            );
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &test_name, "--nocapture"])
                .env(ROOT, &root)
                .env("USERPROFILE", &root)
                .env("HOME", &root)
                .output()
                .unwrap();
            let _ = std::fs::remove_dir_all(&root);
            assert!(
                output.status.success(),
                "R5.9 Claude DirectBridge 思考强度/档位测试失败：\n{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
    };

    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let cfg_path = super::files::config_path("claude-code").unwrap();
    std::fs::create_dir_all(cfg_path.parent().unwrap()).unwrap();
    std::fs::write(&cfg_path, r#"{"env":{}}"#).unwrap();

    let conn = crate::db::open(&root.join("jolu.db")).unwrap();
    insert_conn(
        &conn, "c-oai", "Bridge OAI", "custom", "api", Some("sk-oai-secret"),
        Some("https://oai.test/v1"), Some("openai"), "connected", Some("gpt-5"), None,
    );
    let tiers = TierModels {
        opus: Some("gpt-5".into()),
        sonnet: None,
        haiku: Some("gpt-5-mini".into()),
        fable: None,
        auto_mode: None,
    };
    let plan = super::direct::plan_wire_direct_with_bridge(
        &conn,
        "claude-code",
        "c-oai",
        Some("gpt-5"),
        Some("gpt-5-mini"),
        Some(&tiers),
        Some("high".into()),
        None,
        None,
        &|_| None,
        false,
        18080,
        None,
    ).unwrap();
    assert_eq!(plan.applied.wiring_mode, Some(WiringMode::DirectBridge));
    assert_eq!(plan.applied.effort_level.as_deref(), Some("high"));
    write_group_expected(&plan.files).unwrap();
    mark_pending(&conn, "claude-code", "inst-1", "direct", None, &plan.applied, plan.applied.token.as_deref()).unwrap();
    mark_wired(&conn, "claude-code", 1000).unwrap();

    let disk_v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg_path).unwrap()).unwrap();
    assert_eq!(disk_v["effortLevel"], "high");
    assert_eq!(disk_v["env"]["ANTHROPIC_BASE_URL"], "http://127.0.0.1:18080/direct/claude-code");
    assert_eq!(disk_v["env"]["CLAUDE_CODE_SUBAGENT_MODEL"], "gpt-5-mini");
    assert_eq!(disk_v["env"]["ANTHROPIC_DEFAULT_OPUS_MODEL"], "gpt-5");

    // 模拟 gateway_effort_level_set 更新 effort -> max：保留 DirectBridge 模式与原有档位/子代理
    let rec = super::store::load(&conn, "claude-code").unwrap();
    let app_old = rec.applied().unwrap();
    let plan2 = super::direct::plan_wire_direct_with_bridge(
        &conn,
        "claude-code",
        "c-oai",
        app_old.model.as_deref(),
        app_old.subagent_model.as_deref(),
        app_old.tiers.as_ref(),
        Some("max".into()),
        None,
        Some(&rec),
        &|_| None,
        false,
        18080,
        app_old.token.as_deref(),
    ).unwrap();
    assert_eq!(plan2.applied.wiring_mode, Some(WiringMode::DirectBridge));
    assert_eq!(plan2.applied.token, app_old.token);
    assert_eq!(plan2.applied.effort_level.as_deref(), Some("max"));
    write_group_expected(&plan2.files).unwrap();
    let disk_v2: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg_path).unwrap()).unwrap();
    assert_eq!(disk_v2["effortLevel"], "max");
    assert_eq!(disk_v2["env"]["ANTHROPIC_AUTH_TOKEN"], app_old.token.unwrap());
}

#[test]
fn clear_direct_reference_deactivates_bridge_host_active_check() {
    let (conn, dir) = open_test_db();
    let applied = Applied {
        base: "http://127.0.0.1:18080/direct/claude-code".into(),
        token: Some("jolu-bridge-claude-code-deadbeef".into()),
        token_hash: Some(token_fingerprint("jolu-bridge-claude-code-deadbeef")),
        wiring_mode: Some(WiringMode::DirectBridge),
        connection_id: Some("c-deleted".into()),
        direct_kind: Some("api".into()),
        ..Default::default()
    };
    mark_pending(&conn, "claude-code", "inst-1", "direct", None, &applied, applied.token.as_deref()).unwrap();
    mark_wired(&conn, "claude-code", 1000).unwrap();
    assert!(crate::proxy::bridge_host::has_active_bridges(&conn));

    clear_direct_reference(&conn, "claude-code").unwrap();
    assert!(
        !crate::proxy::bridge_host::has_active_bridges(&conn),
        "after connection removal clears direct reference, Bridge-Only listener must not stay considered active"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn opencode_resync_with_applied_model_does_not_double_prefix_jolu() {
    let (conn, dir) = open_test_db();
    let opencode_path = dir.join("opencode.json");
    std::fs::write(&opencode_path, "{}").unwrap();
    insert_conn(
        &conn,
        "c-oc",
        "OC",
        "custom",
        "api",
        Some("sk-oc"),
        Some("https://oc.test/v1"),
        Some("openai"),
        "connected",
        Some("gpt-4o"),
        Some(r#"["gpt-4o"]"#),
    );
    let src = super::direct::load_source_by_id(&conn, "c-oc").unwrap();
    let (first_text, _snap, first_applied_model) = super::gemini_opencode::opencode_wire_direct(
        "{}",
        "openai",
        src.base_url.as_deref(),
        "sk-oc",
        &src.name,
        &src.models,
        src.model.as_deref(),
        None,
    )
    .unwrap();
    assert_eq!(first_applied_model.as_deref(), Some("jolu/gpt-4o"));

    // Simulate sync_direct_for_connection passing applied.model back into opencode_wire_direct
    let (second_text, _, second_applied_model) = super::gemini_opencode::opencode_wire_direct(
        &first_text,
        "openai",
        src.base_url.as_deref(),
        "sk-oc",
        &src.name,
        &src.models,
        first_applied_model.as_deref(),
        first_applied_model.as_deref(),
    )
    .unwrap();
    assert_ne!(
        second_applied_model.as_deref(),
        Some("jolu/jolu/gpt-4o"),
        "re-wiring opencode with applied.model must not produce jolu/jolu/...: {second_text}"
    );
    assert_eq!(second_applied_model.as_deref(), Some("jolu/gpt-4o"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn r5_9_claude_direct_and_bridge_apply_compact_window() {
    const ROOT: &str = "JOLU_R59_COMPACT_ROOT";
    let root = match std::env::var_os(ROOT) {
        Some(v) => PathBuf::from(v),
        None => {
            let root = std::env::temp_dir().join(format!(
                "jolu-r59-compact-{}-{}",
                std::process::id(),
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
            ));
            let test_name = format!(
                "{}::r5_9_claude_direct_and_bridge_apply_compact_window",
                module_path!().trim_start_matches("jolu_lib::")
            );
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &test_name, "--nocapture"])
                .env(ROOT, &root)
                .env("USERPROFILE", &root)
                .env("HOME", &root)
                .output()
                .unwrap();
            let _ = std::fs::remove_dir_all(&root);
            assert!(
                output.status.success(),
                "R5.9 compact_window 直连/桥接测试失败：\n{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
    };

    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let cfg_path = super::files::config_path("claude-code").unwrap();
    std::fs::create_dir_all(cfg_path.parent().unwrap()).unwrap();
    std::fs::write(&cfg_path, r#"{"env":{}}"#).unwrap();

    let conn = crate::db::open(&root.join("jolu.db")).unwrap();
    insert_conn(
        &conn, "c-oai", "Bridge OAI", "custom", "api", Some("sk-oai"),
        Some("https://oai.test/v1"), Some("openai"), "connected", Some("gpt-5"), None,
    );
    insert_conn(
        &conn, "c-ant", "Direct Ant", "custom", "api", Some("sk-ant"),
        Some("https://ant.test"), Some("anthropic"), "connected", Some("claude-sonnet-4-6"), None,
    );
    let meta = |_: &str| Some((Some(1_000_000_i64), Some(64_000_i64)));

    // 1. DirectBridge 模式 + long_context = "400k" -> 写入 CLAUDE_CODE_AUTO_COMPACT_WINDOW = "400000"
    let bridge_plan = super::direct::plan_wire_direct_with_context(
        &conn, "claude-code", "c-oai", Some("gpt-5"), None, None, "400k", None, None, None, &meta, false, 18080, None,
    ).unwrap();
    assert_eq!(bridge_plan.applied.wiring_mode, Some(WiringMode::DirectBridge));
    assert_eq!(
        bridge_plan.applied.extra_env.get("CLAUDE_CODE_AUTO_COMPACT_WINDOW").map(String::as_str),
        Some("400000")
    );
    write_group_expected(&bridge_plan.files).unwrap();
    let bridge_disk: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg_path).unwrap()).unwrap();
    assert_eq!(bridge_disk["env"]["CLAUDE_CODE_AUTO_COMPACT_WINDOW"], "400000");

    // 2. Native Direct 模式 + long_context = "full" -> 更新 CLAUDE_CODE_AUTO_COMPACT_WINDOW = "1000000"
    let direct_plan = super::direct::plan_wire_direct_with_context(
        &conn, "claude-code", "c-ant", Some("claude-sonnet-4-6"), None, None, "full", None, None, None, &meta, false, 18080, None,
    ).unwrap();
    assert_eq!(direct_plan.applied.wiring_mode, Some(WiringMode::Direct));
    assert_eq!(
        direct_plan.applied.extra_env.get("CLAUDE_CODE_AUTO_COMPACT_WINDOW").map(String::as_str),
        Some("1000000")
    );
    write_group_expected(&direct_plan.files).unwrap();
    let direct_disk: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg_path).unwrap()).unwrap();
    assert_eq!(direct_disk["env"]["CLAUDE_CODE_AUTO_COMPACT_WINDOW"], "1000000");
}

#[test]
fn cross_mode_switch_without_original_snapshot_cleans_stale_disk_keys() {
    const ROOT: &str = "JOLU_CROSS_SWITCH_NOSNAP_ROOT";
    let root = match std::env::var_os(ROOT) {
        Some(v) => PathBuf::from(v),
        None => {
            let root = std::env::temp_dir().join(format!(
                "jolu-cross-nosnap-{}-{}",
                std::process::id(),
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
            ));
            let test_name = format!(
                "{}::cross_mode_switch_without_original_snapshot_cleans_stale_disk_keys",
                module_path!().trim_start_matches("jolu_lib::")
            );
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &test_name, "--nocapture"])
                .env(ROOT, &root)
                .env("USERPROFILE", &root)
                .env("HOME", &root)
                .output()
                .unwrap();
            let _ = std::fs::remove_dir_all(&root);
            assert!(
                output.status.success(),
                "无原始快照跨模式切换清理测试失败：\n{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
    };

    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();

    // 1. 验证 should_restore_disk_on_switch 即使在 original_json == None 时也会触发（Relay -> Auth, DirectBridge -> Auth, Direct(api) -> Auth）
    let relay_no_snap = WiringRecord {
        agent: "claude-code".into(),
        instance_id: "inst-1".into(),
        owner: "relay".into(),
        state: "wired".into(),
        original_json: None,
        applied_json: Some(
            serde_json::to_string(&Applied {
                base: "http://127.0.0.1:12731".into(),
                token: Some("jolu-claude-code.inst-1".into()),
                ..Default::default()
            })
            .unwrap(),
        ),
        token: Some("jolu-claude-code.inst-1".into()),
        wired_ms: Some(1000),
    };
    assert!(crate::gateway::direct_ops::should_restore_disk_on_switch(
        Some(&relay_no_snap),
        false,
        true
    ));

    let bridge_no_snap = WiringRecord {
        agent: "claude-code".into(),
        instance_id: "inst-1".into(),
        owner: "direct".into(),
        state: "wired".into(),
        original_json: None,
        applied_json: Some(
            serde_json::to_string(&Applied {
                base: "http://127.0.0.1:18080/direct/claude-code".into(),
                token: Some("jolu-bridge-claude-code-deadbeef".into()),
                token_hash: Some(token_fingerprint("jolu-bridge-claude-code-deadbeef")),
                wiring_mode: Some(WiringMode::DirectBridge),
                direct_kind: Some("api".into()),
                ..Default::default()
            })
            .unwrap(),
        ),
        token: Some("jolu-bridge-claude-code-deadbeef".into()),
        wired_ms: Some(1000),
    };
    assert!(crate::gateway::direct_ops::should_restore_disk_on_switch(
        Some(&bridge_no_snap),
        false,
        true
    ));

    // 2. 验证 original_json == None 的 Relay 与 DirectBridge 在清理时均能彻底移除 Claude 的 ANTHROPIC_BASE_URL/AUTH_TOKEN 及 Codex 的 jolu-gateway
    let claude_path = super::files::config_path("claude-code").unwrap();
    std::fs::create_dir_all(claude_path.parent().unwrap()).unwrap();
    std::fs::write(
        &claude_path,
        r#"{"env":{"ANTHROPIC_BASE_URL":"http://127.0.0.1:12731","ANTHROPIC_AUTH_TOKEN":"jolu-claude-code.inst-1"}}"#,
    )
    .unwrap();
    assert!(super::unwire("claude-code", 12731, Some(&relay_no_snap)).unwrap());
    let cleaned_claude: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&claude_path).unwrap()).unwrap();
    assert!(cleaned_claude.get("env").and_then(|e| e.get("ANTHROPIC_BASE_URL")).is_none());
    assert!(cleaned_claude.get("env").and_then(|e| e.get("ANTHROPIC_AUTH_TOKEN")).is_none());

    std::fs::write(
        &claude_path,
        r#"{"env":{"ANTHROPIC_BASE_URL":"http://127.0.0.1:18080/direct/claude-code","ANTHROPIC_AUTH_TOKEN":"jolu-bridge-claude-code-deadbeef"}}"#,
    )
    .unwrap();
    let bridge_actions = super::direct::plan_unwire_direct_actions(
        "claude-code",
        &claude_path,
        &std::fs::read_to_string(&claude_path).unwrap(),
        None,
        &bridge_no_snap,
    )
    .unwrap()
    .unwrap();
    let cleaned_bridge: serde_json::Value = serde_json::from_slice(bridge_actions[0].next.as_deref().unwrap()).unwrap();
    assert!(cleaned_bridge.get("env").and_then(|e| e.get("ANTHROPIC_BASE_URL")).is_none());
    assert!(cleaned_bridge.get("env").and_then(|e| e.get("ANTHROPIC_AUTH_TOKEN")).is_none());

    let codex_toml_path = super::files::config_path("codex").unwrap();
    std::fs::create_dir_all(codex_toml_path.parent().unwrap()).unwrap();
    std::fs::write(
        &codex_toml_path,
        "model_provider = \"jolu-gateway\"\n\n[model_providers.jolu-gateway]\nname = \"jolu-gateway\"\nbase_url = \"http://127.0.0.1:12731\"\n",
    )
    .unwrap();
    let codex_relay_no_snap = WiringRecord {
        agent: "codex".into(),
        instance_id: "inst-1".into(),
        owner: "relay".into(),
        state: "wired".into(),
        original_json: None,
        applied_json: Some(
            serde_json::to_string(&Applied {
                base: "http://127.0.0.1:12731".into(),
                token: Some("jolu-codex.inst-1".into()),
                ..Default::default()
            })
            .unwrap(),
        ),
        token: Some("jolu-codex.inst-1".into()),
        wired_ms: Some(1000),
    };
    let codex_auth_path = codex_toml_path.parent().unwrap().join("auth.json");
    std::fs::write(&codex_auth_path, r#"{"OPENAI_API_KEY":"jolu-codex.inst-1"}"#).unwrap();
    assert!(super::unwire("codex", 12731, Some(&codex_relay_no_snap)).unwrap());
    let cleaned_codex = std::fs::read_to_string(&codex_toml_path).unwrap();
    assert!(!cleaned_codex.contains("jolu-gateway"), "残留的 jolu-gateway 必须被清除：{cleaned_codex}");
}
