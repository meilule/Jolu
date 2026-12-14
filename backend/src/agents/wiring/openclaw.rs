//! OpenClaw（`~/.openclaw/openclaw.json`）配置读写与直连/中转适配器。
//!
//! 写入 `models.mode = "merge"`（未设时）、`models.providers.jolu` 与
//! `agents.defaults.model.primary = "jolu/<model>"`，保留用户自有的其它 providers。

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use super::ZcodeModel;

const PROVIDER_ID: &str = "jolu";
const PRIMARY_PREFIX: &str = "jolu/";

/// OpenClaw 配置文件路径：`OPENCLAW_CONFIG_PATH` → `OPENCLAW_STATE_DIR/openclaw.json` → `~/.openclaw/openclaw.json`。
pub(crate) fn config_path(home: &Path) -> PathBuf {
    if let Some(cfg) = std::env::var_os("OPENCLAW_CONFIG_PATH").filter(|v| !v.is_empty()) {
        return PathBuf::from(cfg);
    }
    if let Some(state_dir) = std::env::var_os("OPENCLAW_STATE_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(state_dir).join("openclaw.json");
    }
    home.join(".openclaw").join("openclaw.json")
}

/// 剥离 JSONC/JSON5 的行注释、块注释以及对象/数组末尾的尾逗号（保留字符串字面量原样）。
fn strip_comments_and_trailing_commas(input: &str) -> String {
    let without_bom = input.trim_start_matches('\u{feff}');
    let bytes = without_bom.as_bytes();
    let mut no_comments = String::with_capacity(without_bom.len());
    let mut i = 0;
    let mut in_string = false;
    let mut escaped = false;
    while i < bytes.len() {
        let ch = without_bom[i..].chars().next().unwrap();
        let len = ch.len_utf8();
        if in_string {
            no_comments.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            i += len;
            continue;
        }
        if ch == '"' {
            in_string = true;
            no_comments.push(ch);
            i += len;
            continue;
        }
        if without_bom[i..].starts_with("//") {
            i += 2;
            while i < bytes.len() {
                let c = without_bom[i..].chars().next().unwrap();
                i += c.len_utf8();
                if c == '\n' {
                    no_comments.push('\n');
                    break;
                }
            }
            continue;
        }
        if without_bom[i..].starts_with("/*") {
            i += 2;
            while i < bytes.len() {
                if without_bom[i..].starts_with("*/") {
                    i += 2;
                    break;
                }
                let c = without_bom[i..].chars().next().unwrap();
                if c == '\n' {
                    no_comments.push('\n');
                }
                i += c.len_utf8();
            }
            continue;
        }
        no_comments.push(ch);
        i += len;
    }

    let mut out = String::with_capacity(no_comments.len());
    let nbytes = no_comments.as_bytes();
    let mut j = 0;
    in_string = false;
    escaped = false;
    while j < nbytes.len() {
        let ch = no_comments[j..].chars().next().unwrap();
        let len = ch.len_utf8();
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            j += len;
            continue;
        }
        if ch == '"' {
            in_string = true;
            out.push(ch);
            j += len;
            continue;
        }
        if ch == ',' {
            let mut k = j + len;
            let mut is_trailing = false;
            while k < nbytes.len() {
                let next_c = no_comments[k..].chars().next().unwrap();
                if !next_c.is_whitespace() {
                    is_trailing = matches!(next_c, '}' | ']');
                    break;
                }
                k += next_c.len_utf8();
            }
            if is_trailing {
                j += len;
                continue;
            }
        }
        out.push(ch);
        j += len;
    }
    out
}

pub(crate) fn parse_object(text: &str) -> Result<Value, String> {
    let cleaned = strip_comments_and_trailing_commas(text);
    if cleaned.trim().is_empty() {
        return Ok(json!({}));
    }
    let value: Value = serde_json::from_str(&cleaned)
        .map_err(|error| format!("openclaw.json 不是有效 JSON：{error}"))?;
    if !value.is_object() {
        return Err("openclaw.json 顶层不是对象".into());
    }
    Ok(value)
}

fn render(root: &Value) -> Result<String, String> {
    let mut text = serde_json::to_string_pretty(root)
        .map_err(|error| format!("openclaw.json 序列化失败：{error}"))?;
    text.push('\n');
    Ok(text)
}

pub(crate) fn current_base(text: &str) -> Option<String> {
    let root = parse_object(text).ok()?;
    root.pointer("/models/providers/jolu/baseUrl")?
        .as_str()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub(crate) fn current_token(text: &str) -> Option<String> {
    let root = parse_object(text).ok()?;
    root.pointer("/models/providers/jolu/apiKey")?
        .as_str()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub(crate) fn current_api(text: &str) -> Option<String> {
    let root = parse_object(text).ok()?;
    root.pointer("/models/providers/jolu/api")?
        .as_str()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub(crate) fn selected_ours(text: &str) -> bool {
    let Ok(root) = parse_object(text) else { return false };
    root.pointer("/agents/defaults/model/primary")
        .and_then(Value::as_str)
        .is_some_and(|p| p.trim().starts_with(PRIMARY_PREFIX))
}

/// 接线前的原值快照（保存非 Jolu 的主模型选择与 `models.mode` 状态）。
pub(crate) fn snapshot(text: &str) -> Option<Value> {
    let root = parse_object(text).ok()?;
    let mut saved = Map::new();
    let has_ours = root.pointer("/models/providers/jolu").is_some();
    if let Some(primary) = root.pointer("/agents/defaults/model/primary").and_then(Value::as_str) {
        if !primary.trim().starts_with(PRIMARY_PREFIX) {
            saved.insert("primary".into(), json!(primary));
        }
    }
    if let Some(mode) = root.pointer("/models/mode") {
        saved.insert("had_mode".into(), json!(true));
        saved.insert("mode".into(), mode.clone());
    } else if !has_ours {
        saved.insert("had_mode".into(), json!(false));
    }
    (!saved.is_empty()).then_some(Value::Object(saved))
}

fn ensure_object<'a>(parent: &'a mut Map<String, Value>, key: &str, label: &str) -> Result<&'a mut Map<String, Value>, String> {
    let slot = parent.entry(key).or_insert_with(|| json!({}));
    slot.as_object_mut()
        .ok_or_else(|| format!("openclaw.json 的 {label} 不是对象，Jolu 不改写它"))
}

fn provider_entry(base_url: &str, api: &str, token: &str, catalog: &[ZcodeModel]) -> Value {
    let models: Vec<Value> = catalog
        .iter()
        .map(|m| {
            let mut item = Map::new();
            item.insert("id".into(), json!(m.id));
            let display = if m.name.trim().is_empty() { m.id.as_str() } else { m.name.as_str() };
            item.insert("name".into(), json!(display));
            item.insert("reasoning".into(), json!(false));
            if m.image {
                item.insert("input".into(), json!(["text", "image"]));
            }
            if m.context > 0 {
                item.insert("contextWindow".into(), json!(m.context));
            }
            if m.output > 0 {
                item.insert("maxTokens".into(), json!(m.output));
            }
            Value::Object(item)
        })
        .collect();
    json!({
        "baseUrl": base_url.trim_end_matches('/'),
        "apiKey": token,
        "api": api,
        "models": models,
    })
}

/// 写入 `models.mode`（未设时）、`models.providers.jolu` 与 `agents.defaults.model.primary`。
pub(crate) fn wire(
    text: &str,
    base_url: &str,
    api: &str,
    token: &str,
    model: Option<&str>,
    catalog: &[ZcodeModel],
) -> Result<String, String> {
    if catalog.is_empty() {
        return Err("模型清单为空；先在「模型池」启用模型或为当前连接添加模型".into());
    }
    let selected = model
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| catalog[0].id.clone());

    let mut root = parse_object(text)?;
    {
        let root_obj = root.as_object_mut().ok_or("openclaw.json 顶层不是对象")?;
        let models_obj = ensure_object(root_obj, "models", "models")?;
        if !models_obj.contains_key("mode") {
            models_obj.insert("mode".into(), json!("merge"));
        }
        let providers_obj = ensure_object(models_obj, "providers", "models.providers")?;
        providers_obj.insert(PROVIDER_ID.into(), provider_entry(base_url, api, token, catalog));
    }
    {
        let root_obj = root.as_object_mut().ok_or("openclaw.json 顶层不是对象")?;
        let agents_obj = ensure_object(root_obj, "agents", "agents")?;
        let defaults_obj = ensure_object(agents_obj, "defaults", "agents.defaults")?;
        let model_obj = ensure_object(defaults_obj, "model", "agents.defaults.model")?;
        model_obj.insert("primary".into(), json!(format!("{PRIMARY_PREFIX}{selected}")));
    }
    render(&root)
}

fn prune_empty_object(root: &mut Value, path: &[&str]) {
    let Some((last, parents)) = path.split_last() else { return };
    let Some(parent) = parents.iter().try_fold(root, |node, key| node.get_mut(*key)) else { return };
    if parent.get(*last).and_then(Value::as_object).is_some_and(Map::is_empty) {
        if let Some(obj) = parent.as_object_mut() {
            obj.remove(*last);
        }
    }
}

/// 断开：删掉 `models.providers.jolu`，若 `agents.defaults.model.primary` 仍指向 `jolu/` 则按快照还原或删除。
pub(crate) fn restore(text: &str, saved: Option<&Value>) -> Result<String, String> {
    let mut root = parse_object(text)?;
    let mut had_ours = false;
    if let Some(providers) = root.pointer_mut("/models/providers").and_then(Value::as_object_mut) {
        had_ours = providers.remove(PROVIDER_ID).is_some();
    }
    prune_empty_object(&mut root, &["models", "providers"]);

    let providers_absent = root.pointer("/models/providers").is_none();
    if let Some(models_obj) = root.get_mut("models").and_then(Value::as_object_mut) {
        let had_mode = saved.and_then(|s| s.get("had_mode")).and_then(Value::as_bool);
        match had_mode {
            Some(true) => {
                if let Some(orig_mode) = saved.and_then(|s| s.get("mode")) {
                    models_obj.insert("mode".into(), orig_mode.clone());
                }
            }
            Some(false) => {
                if models_obj.get("mode").and_then(Value::as_str) == Some("merge") {
                    models_obj.remove("mode");
                }
            }
            None if providers_absent && had_ours && models_obj.get("mode").and_then(Value::as_str) == Some("merge") => {
                models_obj.remove("mode");
            }
            None => {}
        }
    }
    prune_empty_object(&mut root, &["models"]);

    let primary_ours = selected_ours(text);
    if primary_ours {
        if let Some(model_obj) = root.pointer_mut("/agents/defaults/model").and_then(Value::as_object_mut) {
            match saved.and_then(|s| s.get("primary")).and_then(Value::as_str) {
                Some(orig) => {
                    model_obj.insert("primary".into(), json!(orig));
                }
                None => {
                    model_obj.remove("primary");
                }
            }
        }
        prune_empty_object(&mut root, &["agents", "defaults", "model"]);
        prune_empty_object(&mut root, &["agents", "defaults"]);
        prune_empty_object(&mut root, &["agents"]);
    }
    render(&root)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> Vec<ZcodeModel> {
        vec![
            ZcodeModel { id: "claude-opus-4-6".into(), name: "Claude Opus 4.6".into(), context: 200_000, output: 16_384, image: true },
            ZcodeModel { id: "gpt-5.2".into(), name: "gpt-5.2".into(), context: 0, output: 0, image: false },
        ]
    }

    #[test]
    fn parses_jsonc_comments_and_trailing_commas_while_preserving_urls() {
        let raw = r#"{
          // line comment with https://ignored.comment
          "models": {
            "providers": {
              "mine": { "baseUrl": "https://example.com/v1", "apiKey": "sk-1", },
            },
          },
          /* block comment */
          "agents": { "defaults": { "model": { "primary": "mine/model-a", }, }, },
        }"#;
        let parsed = parse_object(raw).unwrap();
        assert_eq!(parsed.pointer("/models/providers/mine/baseUrl").and_then(Value::as_str), Some("https://example.com/v1"));
        assert_eq!(parsed.pointer("/agents/defaults/model/primary").and_then(Value::as_str), Some("mine/model-a"));
    }

    #[test]
    fn wire_and_restore_preserve_user_providers_and_mode() {
        let orig = r#"{
          "models": {
            "providers": {
              "mine": { "baseUrl": "https://mine.test/v1", "apiKey": "sk-mine" }
            }
          },
          "agents": { "defaults": { "model": { "primary": "mine/fast" } } }
        }"#;
        let snap = snapshot(orig).unwrap();
        let wired = wire(orig, "https://upstream.test/v1", "anthropic-messages", "sk-direct", Some("claude-opus-4-6"), &catalog()).unwrap();
        assert_eq!(current_base(&wired).as_deref(), Some("https://upstream.test/v1"));
        assert_eq!(current_token(&wired).as_deref(), Some("sk-direct"));
        assert_eq!(current_api(&wired).as_deref(), Some("anthropic-messages"));
        assert!(selected_ours(&wired));

        let root: Value = serde_json::from_str(&wired).unwrap();
        assert_eq!(root.pointer("/models/mode").and_then(Value::as_str), Some("merge"));
        assert_eq!(root.pointer("/models/providers/mine/apiKey").and_then(Value::as_str), Some("sk-mine"));
        assert_eq!(root.pointer("/agents/defaults/model/primary").and_then(Value::as_str), Some("jolu/claude-opus-4-6"));

        let restored = restore(&wired, Some(&snap)).unwrap();
        let after: Value = serde_json::from_str(&restored).unwrap();
        assert!(after.pointer("/models/providers/jolu").is_none());
        assert!(after.pointer("/models/mode").is_none());
        assert_eq!(after.pointer("/models/providers/mine/apiKey").and_then(Value::as_str), Some("sk-mine"));
        assert_eq!(after.pointer("/agents/defaults/model/primary").and_then(Value::as_str), Some("mine/fast"));
    }

    #[test]
    fn restore_does_not_overwrite_user_changed_primary_model() {
        let wired = wire("{}", "http://127.0.0.1:12731/v1", "openai-completions", "jolu-openclaw.abc", None, &catalog()).unwrap();
        let user_changed = wired.replace("jolu/claude-opus-4-6", "user/custom-model");
        let restored = restore(&user_changed, None).unwrap();
        let after: Value = serde_json::from_str(&restored).unwrap();
        assert!(after.get("models").is_none());
        assert_eq!(after.pointer("/agents/defaults/model/primary").and_then(Value::as_str), Some("user/custom-model"));
    }
}
