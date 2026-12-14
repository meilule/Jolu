//! 深测组 3（Agent 接线）回归：F6 漂移后重新快照、F9 断开不覆盖用户接线期间的改动、
//! D6/F10 备份文件名唯一。
//!
//! 需要走 `config_path` / `status_with` 的用例（F6）必须在子进程里把 home 指到临时目录，
//! 理由同 `tests.rs` 的 `every_agent_round_trips_through_production_plan`：不碰真实工具配置，
//! 也不在多线程测试进程里 `set_var`。

use super::*;
use serde_json::{json, Value};

const BASE: &str = "http://127.0.0.1:12731";

fn catalog() -> Vec<ZcodeModel> {
    vec![ZcodeModel { id: "zcode/glm-5.3".into(), name: "GLM-5.3".into(), context: 200_000, output: 32_768, image: false }]
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "jolu-g3-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn no_choice() -> ModelChoice<'static> {
    ModelChoice { model: None, label: None, description: None, prior_model: None, prior_label: None, prior_values: &[], subagent_model: None, tiers: None }
}

/* ───────────────────────────── F6：漂移后重新接入 ───────────────────────────── */

/// 父进程：起子进程，把 home 与 Claude 配置目录都指进临时目录。
#[test]
fn rewire_after_external_change_takes_a_fresh_snapshot() {
    if std::env::var_os("JOLU_G3_F6_HOME").is_some() {
        return;
    }
    let root = scratch("f6");
    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("{}::rewire_after_external_change_child", module_path!().trim_start_matches("jolu_lib::")),
            "--nocapture",
        ])
        .env("JOLU_G3_F6_HOME", &home)
        .env("USERPROFILE", &home)
        .env("HOME", &home)
        .env("CLAUDE_CONFIG_DIR", home.join(".claude"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let _ = std::fs::remove_dir_all(&root);
    assert!(output.status.success(), "子进程失败：\n{stdout}\n{stderr}");
    assert!(stdout.contains("1 passed"), "子进程没有真正跑到用例：\n{stdout}");
}

/// 子进程：接入 → 正常重复接入沿用旧快照 → 外部换上游（漂移）→ 再接入 → 断开回到外部换的上游。
#[test]
fn rewire_after_external_change_child() {
    let Some(home) = std::env::var_os("JOLU_G3_F6_HOME").map(PathBuf::from) else { return };
    let agent = "claude-code";
    let port = 12731u16;
    let instance = "abcd1234";
    let path = config_path(agent).unwrap();
    assert!(path.starts_with(&home), "配置路径必须在临时 home 里：{}", path.display());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, r#"{"env":{"ANTHROPIC_BASE_URL":"https://old.example","ANTHROPIC_AUTH_TOKEN":"sk-old"}}"#).unwrap();
    let conn = crate::db::open(Path::new(":memory:")).unwrap();
    let backup_dir = home.join("gateway-backups");
    let catalog = catalog();
    let wire_once = |record: Option<&WiringRecord>| {
        let ctx = WireContext {
            agent,
            base: BASE.into(),
            token: token_for(agent, instance),
            instance_short: instance,
            catalog: &catalog,
            prior_snapshot: reusable_snapshot(agent, port, record),
            chosen: no_choice(),
            claude: None,
        };
        let plan = plan_wire(&ctx).unwrap();
        commit_plan(plan, &backup_dir, |snapshot, applied| {
            store::mark_pending(&conn, agent, instance, "relay", snapshot, applied, applied.token.as_deref()).map_err(|e| e.to_string())
        })
        .unwrap();
        store::mark_wired(&conn, agent, 42).unwrap();
        store::load(&conn, agent).unwrap()
    };

    let first = wire_once(None);
    assert!(first.original_json.as_deref().is_some_and(|s| s.contains("https://old.example")));
    // 正常重复接入：文件仍是我们写的 → 沿用旧快照（不能把网关值当原值重新快照）
    assert_eq!(reusable_snapshot(agent, port, Some(&first)), first.original_json.as_deref(), "文件仍是我们的，应沿用旧快照");

    // 用户在接线期间整体换成了新的上游（UI 显示漂移 changed）
    std::fs::write(&path, r#"{"env":{"ANTHROPIC_BASE_URL":"https://new.example","ANTHROPIC_AUTH_TOKEN":"sk-new"}}"#).unwrap();
    assert_eq!(reusable_snapshot(agent, port, Some(&first)), None, "文件已被外部改走，不能沿用旧快照");

    let second = wire_once(Some(&first));
    assert!(unwire(agent, port, Some(&second)).unwrap());
    let restored: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(restored["env"]["ANTHROPIC_BASE_URL"], "https://new.example", "断开应回到重新接入前用户的上游");
    assert_eq!(restored["env"]["ANTHROPIC_AUTH_TOKEN"], "sk-new");
}

/* ───────────────────────────── F9：断开不覆盖用户的改动 ───────────────────────────── */

/// Claude：只接地址与令牌时，接线期间用户改 / 加的 env 键断开后保留。
#[test]
fn claude_unwire_keeps_env_keys_the_user_edited_while_wired() {
    let original = r#"{"env":{"ANTHROPIC_BASE_URL":"https://api.example.com","ANTHROPIC_AUTH_TOKEN":"sk-1","ANTHROPIC_MODEL":"claude-sonnet-4-5"}}"#;
    let snap = claude_snapshot(original, None, None, &[]);
    let wired = claude_wire(original, BASE, "jolu-claude-code.abcd1234", None, None, None, None, None, &|_| (None, None), &ClaudeExtras::default()).unwrap();
    let mut root: Value = serde_json::from_str(&wired).unwrap();
    root["env"]["ANTHROPIC_MODEL"] = json!("claude-opus-4-6");
    root["env"]["CLAUDE_CODE_MAX_OUTPUT_TOKENS"] = json!("64000");
    let edited = serde_json::to_string_pretty(&root).unwrap();
    let restored: Value = serde_json::from_str(&claude_restore(&edited, snap.as_ref(), None, None, &[]).unwrap()).unwrap();
    assert_eq!(restored["env"]["ANTHROPIC_MODEL"], "claude-opus-4-6", "接线期间用户改的值不能被改回");
    assert_eq!(restored["env"]["CLAUDE_CODE_MAX_OUTPUT_TOKENS"], "64000", "接线期间用户加的键不能被删");
    assert_eq!(restored["env"]["ANTHROPIC_BASE_URL"], "https://api.example.com", "我们写的地址照常还原");
    assert_eq!(restored["env"]["ANTHROPIC_AUTH_TOKEN"], "sk-1");
}

/// Claude：写了主模型时，接线期间用户自己改的档位保留；我们写的档位、派生值清掉，被我们删掉的键还原。
#[test]
fn claude_unwire_with_model_keeps_user_tier_edits_and_clears_ours() {
    let original = r#"{"env":{"ANTHROPIC_BASE_URL":"https://api.example.com","ANTHROPIC_AUTH_TOKEN":"sk-1","ANTHROPIC_MODEL":"claude-sonnet-4-5","CLAUDE_CODE_USE_BEDROCK":"1"}}"#;
    let extras = ClaudeExtras { max_output: Some(32_768), context_window: Some(200_000), ..Default::default() };
    let model = "zcode/glm-5.3";
    let snap = claude_snapshot(original, None, None, &[]);
    let wired = claude_wire(original, BASE, "jolu-claude-code.abcd1234", Some(model), Some("GLM-5.3"), None, None, None, &|_| (None, None), &extras).unwrap();
    let mut root: Value = serde_json::from_str(&wired).unwrap();
    assert!(root["env"].get("CLAUDE_CODE_USE_BEDROCK").is_none(), "接线期间云开关被移除");
    root["env"]["ANTHROPIC_DEFAULT_OPUS_MODEL"] = json!("claude-opus-4-6");
    let edited = serde_json::to_string_pretty(&root).unwrap();
    let applied = store::Applied {
        base: BASE.into(),
        token: Some("jolu-claude-code.abcd1234".into()),
        model: Some(model.into()),
        label: Some("GLM-5.3".into()),
        extra_env: claude_extra_env(model, &extras),
        ..Default::default()
    };
    let record = WiringRecord {
        agent: "claude-code".into(),
        instance_id: "abcd1234-0000".into(),
        owner: "relay".into(),
        state: "wired".into(),
        original_json: snap.as_ref().map(Value::to_string),
        applied_json: Some(serde_json::to_string(&applied).unwrap()),
        token: applied.token.clone(),
        wired_ms: Some(1),
    };
    let input = adapters::UnwireInput { path: PathBuf::from("settings.json"), original: edited, saved: snap.clone(), port: 12731, record: Some(&record) };
    let files = adapters::unwire_claude("claude-code", &input).unwrap().unwrap();
    let restored: Value = serde_json::from_slice(&files[0].1).unwrap();
    let env = &restored["env"];
    assert_eq!(env["ANTHROPIC_DEFAULT_OPUS_MODEL"], "claude-opus-4-6", "用户在接线期间自己改的档位要保留");
    assert!(env.get("ANTHROPIC_DEFAULT_SONNET_MODEL").is_none(), "我们写的档位要清掉：{env}");
    assert!(env.get("ANTHROPIC_SMALL_FAST_MODEL").is_none(), "{env}");
    assert!(env.get("ANTHROPIC_DEFAULT_SONNET_MODEL_NAME").is_none(), "{env}");
    assert!(env.get("CLAUDE_CODE_MAX_OUTPUT_TOKENS").is_none(), "我们写的派生值要清掉：{env}");
    assert!(env.get("CLAUDE_CODE_MAX_CONTEXT_TOKENS").is_none(), "{env}");
    assert!(env.get("CLAUDE_CODE_AUTO_MODE_SERVER").is_none(), "{env}");
    assert_eq!(env["ANTHROPIC_MODEL"], "claude-sonnet-4-5", "接线时被我们移除的键要还原");
    assert_eq!(env["CLAUDE_CODE_USE_BEDROCK"], "1", "云开关要还原");
    assert_eq!(env["ANTHROPIC_BASE_URL"], "https://api.example.com");
    assert!(restored.get("model").is_none(), "顶层 model 是我们写的，原来没有，删掉");
}

/// Qwen：接线期间用户在 /model 改选了自己的另一个模型——断开不改回去。
#[test]
fn qwen_unwire_keeps_model_switched_while_wired() {
    let original = r#"{"modelProviders":{"openai":[{"baseUrl":"https://a","envKey":"K","id":"my-model","name":"M"},{"baseUrl":"https://b","envKey":"K","id":"my-other","name":"O"}]},"model":{"name":"my-model","baseUrl":"https://a"},"env":{"K":"sk"}}"#;
    let snap = qwen::snapshot(original);
    let wired = qwen::wire(original, BASE, "jolu-qwen.abcd1234", None, &catalog()).unwrap();
    let mut root: Value = serde_json::from_str(&wired).unwrap();
    root["model"] = json!({"name": "my-other", "baseUrl": "https://b"});
    let switched = serde_json::to_string_pretty(&root).unwrap();
    let restored: Value = serde_json::from_str(&qwen::restore(&switched, snap.as_ref()).unwrap()).unwrap();
    assert_eq!(restored["model"]["name"], "my-other", "接线期间用户改选的模型不能被覆盖");
    assert_eq!(restored["model"]["baseUrl"], "https://b");
    // 没改选时照常还原
    let restored: Value = serde_json::from_str(&qwen::restore(&wired, snap.as_ref()).unwrap()).unwrap();
    assert_eq!(restored["model"]["name"], "my-model");
    assert_eq!(restored["model"]["baseUrl"], "https://a");
}

/// Qwen：用户自己的条目恰好和网关模型同 id 时，按 baseUrl 区分——选的是用户自己那条就不动。
#[test]
fn qwen_unwire_tells_same_id_apart_by_base_url() {
    let original = r#"{"modelProviders":{"openai":[{"baseUrl":"https://a","envKey":"K","id":"mine","name":"M"},{"baseUrl":"https://z","envKey":"K","id":"zcode/glm-5.3","name":"Z"}]},"model":{"name":"mine","baseUrl":"https://a"},"env":{"K":"sk"}}"#;
    let snap = qwen::snapshot(original);
    let wired = qwen::wire(original, BASE, "jolu-qwen.abcd1234", None, &catalog()).unwrap();
    let mut root: Value = serde_json::from_str(&wired).unwrap();
    root["model"] = json!({"name": "zcode/glm-5.3", "baseUrl": "https://z"});
    let switched = serde_json::to_string_pretty(&root).unwrap();
    let restored: Value = serde_json::from_str(&qwen::restore(&switched, snap.as_ref()).unwrap()).unwrap();
    assert_eq!(restored["model"]["baseUrl"], "https://z", "用户选的是自己那条同 id 模型，不能改回");
}

/// Antigravity：断开只删 `jolu/` 条目——接线期间用户新加的自定义模型保留。
#[test]
fn antigravity_unwire_keeps_models_added_while_wired() {
    let original = r#"{"model":"mine","modelProvider":"vertex","customModelsConfig":{"customModels":{"mine":{"apiProvider":"API_PROVIDER_GOOGLE_GEMINI","modelName":"gemini-3-pro"}}}}"#;
    let cat = catalog();
    let ctx = WireContext {
        agent: "antigravity",
        base: BASE.into(),
        token: "jolu-antigravity.abcd1234".into(),
        instance_short: "abcd1234",
        catalog: &cat,
        prior_snapshot: None,
        chosen: no_choice(),
        claude: None,
    };
    let edits = antigravity::wire(&ctx, original).unwrap();
    let mut root: Value = serde_json::from_str(&edits.next).unwrap();
    root["customModelsConfig"]["customModels"]["mine2"] = json!({"apiProvider":"API_PROVIDER_GOOGLE_GEMINI","modelName":"gemini-3-flash"});
    let edited = serde_json::to_string_pretty(&root).unwrap();
    let input = adapters::UnwireInput { path: PathBuf::from("settings.json"), original: edited, saved: edits.snapshot.clone(), port: 12731, record: None };
    let restored: Value = serde_json::from_slice(&antigravity::unwire("antigravity", &input).unwrap().unwrap()[0].1).unwrap();
    let models = &restored["customModelsConfig"]["customModels"];
    assert!(models.get("mine2").is_some(), "接线期间用户新加的自定义模型不能丢：{restored}");
    assert!(models.get("mine").is_some());
    assert!(models.as_object().unwrap().keys().all(|k| !k.starts_with("jolu/")), "我们的条目要删干净");
    assert_eq!(restored["model"], "mine");
    assert_eq!(restored["modelProvider"], "vertex");
}

/// Antigravity：接线期间用户把 modelProvider 改成了别的——断开不改回。
#[test]
fn antigravity_unwire_keeps_provider_the_user_changed() {
    let original = r#"{"model":"mine","modelProvider":"vertex"}"#;
    let cat = catalog();
    let ctx = WireContext {
        agent: "antigravity",
        base: BASE.into(),
        token: "jolu-antigravity.abcd1234".into(),
        instance_short: "abcd1234",
        catalog: &cat,
        prior_snapshot: None,
        chosen: no_choice(),
        claude: None,
    };
    let edits = antigravity::wire(&ctx, original).unwrap();
    let mut root: Value = serde_json::from_str(&edits.next).unwrap();
    root["modelProvider"] = json!("anthropic");
    let input = adapters::UnwireInput { path: PathBuf::from("settings.json"), original: root.to_string(), saved: edits.snapshot.clone(), port: 12731, record: None };
    let restored: Value = serde_json::from_slice(&antigravity::unwire("antigravity", &input).unwrap().unwrap()[0].1).unwrap();
    assert_eq!(restored["modelProvider"], "anthropic");
    assert!(restored.get("customModelsConfig").is_none(), "原来没有的 customModelsConfig 断开后不留空壳：{restored}");
}

/// WorkBuddy：断开只从 availableModels 里拿掉我们追加的 id——接线期间用户加的保留。
#[test]
fn workbuddy_unwire_keeps_available_models_added_while_wired() {
    let original = r#"{"models":[{"id":"mine","name":"Mine","vendor":"Custom","apiKey":"sk-1","url":"https://a/v1/chat/completions"}],"availableModels":["mine"]}"#;
    let snap = workbuddy::snapshot(original);
    let token = "jolu-workbuddy.abcd1234";
    let wired = workbuddy::wire(original, BASE, token, &catalog()).unwrap();
    let mut root: Value = serde_json::from_str(&wired).unwrap();
    root["models"].as_array_mut().unwrap().push(json!({"id":"mine2","name":"Mine2","vendor":"Custom","apiKey":"sk-2","url":"https://b/v1/chat/completions"}));
    root["availableModels"].as_array_mut().unwrap().push(json!("mine2"));
    let edited = serde_json::to_string_pretty(&root).unwrap();
    let restored: Value = serde_json::from_str(&workbuddy::restore(&edited, token, snap.as_ref()).unwrap()).unwrap();
    assert_eq!(restored["availableModels"], json!(["mine", "mine2"]), "只拿掉我们追加的 id：{restored}");
    // 没改动时照常还原成原值
    let restored: Value = serde_json::from_str(&workbuddy::restore(&wired, token, snap.as_ref()).unwrap()).unwrap();
    assert_eq!(restored["availableModels"], json!(["mine"]));
}

/* ───────────────────────────── D6/F10：备份文件名唯一 ───────────────────────────── */

#[test]
fn backups_of_same_named_files_do_not_overwrite_each_other() {
    let dir = scratch("f10");
    let a = dir.join("a").join("settings.json");
    let b = dir.join("b").join("settings.json");
    std::fs::create_dir_all(a.parent().unwrap()).unwrap();
    std::fs::create_dir_all(b.parent().unwrap()).unwrap();
    std::fs::write(&a, "{\"claude\":1}").unwrap();
    std::fs::write(&b, "{\"qwen\":1}").unwrap();
    let backups = dir.join("gateway-backups");
    backup(&a, &backups).unwrap();
    backup(&b, &backups).unwrap();
    // 同一个文件同一毫秒内连备两次也不能互相覆盖
    backup(&a, &backups).unwrap();
    let mut texts: Vec<String> = std::fs::read_dir(&backups).unwrap().flatten().map(|e| std::fs::read_to_string(e.path()).unwrap()).collect();
    texts.sort();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(texts, vec!["{\"claude\":1}", "{\"claude\":1}", "{\"qwen\":1}"], "每次备份都应各留一份");
}

/* ───────────────────────────── F8：Gemini 接入前提示 ───────────────────────────── */

/// Gemini 接入前必须给出 .env 优先级与登录方式切换的提醒，且前端 `translateDynamic` 有对应英文。
#[test]
fn gemini_preflight_explains_dotenv_and_auth_switch() {
    let notices = preflight_notices("gemini");
    assert_eq!(notices.len(), 1);
    assert!(notices[0].contains(".env") && notices[0].contains("不生效"), "要说清项目 .env 会让接线不生效");
    assert!(notices[0].contains("API Key") && notices[0].contains("Google 登录"), "要说清登录方式会被改为 API Key");
    let dynamic = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../frontend/src/i18n/locales/en/dynamic.ts"),
    )
    .unwrap();
    assert!(dynamic.contains(&format!("\"{}\":", notices[0])), "dynamic.ts 缺少这条提醒的英文译文（两边文字必须逐字一致）");
    assert!(preflight_notices("codex").is_empty(), "其它工具不受影响");
}

/// 旧版接线记录没有 applied（分不出哪些值是我们写的）：沿用原来的「按快照逐键还原」，
/// 保证网关写下的模型名不会因为认不出而留在用户配置里。
#[test]
fn claude_unwire_without_applied_record_keeps_legacy_snapshot_restore() {
    let original = r#"{"env":{"ANTHROPIC_BASE_URL":"https://api.example.com","ANTHROPIC_AUTH_TOKEN":"sk-1"}}"#;
    let snap = claude_snapshot(original, None, None, &[]);
    let wired = claude_wire(original, BASE, "jolu-claude-code.abcd1234", Some("zcode/glm-5.3"), None, None, None, None, &|_| (None, None), &ClaudeExtras::default()).unwrap();
    let restored: Value = serde_json::from_str(&claude_restore_with_effort(&wired, snap.as_ref(), None, None, &[], None, None).unwrap()).unwrap();
    let env = restored["env"].as_object().unwrap();
    assert_eq!(env.len(), 2, "只剩用户原来的两个键：{env:?}");
    assert_eq!(env["ANTHROPIC_BASE_URL"], "https://api.example.com");
    assert!(restored.get("model").is_none());
}
