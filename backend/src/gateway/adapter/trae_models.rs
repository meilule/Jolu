//! Trae 账号模型目录；对话转发与目录读取分别验收。
//! 查询形状参考 magpie-community/plugins 的 Trae 插件；不模拟设备或客户端身份。
use crate::{gateway::route::PoolEntry, proxy::ProxyDeps};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Duration};

// 对齐 trae 0.2.63：SOLO 列表优先，末尾追加 Trae IDE 的 Builder 列表（builder_v3 / builder），
// 仅在 IDE 侧提供的模型也能被列出，同时不覆盖 SOLO 既有函数路由。
const FUNCTIONS: &[&str] = &[
    "chat_v3",
    "solo_work_lite",
    "solo_agent",
    "solo_agent_lite",
    "solo_coder",
    "builder_v3",
    "builder",
];
const TTL_MS: i64 = 5 * 60_000;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(super) struct ModelRoute {
    pub function: String,
    pub model_name: Option<String>,
    pub max_tokens: Option<u64>,
    pub images: Option<bool>,
    pub reasoning: Vec<String>,
    /// Max 模式派生模型（`<id>-max`）才有：配置名用的基础模型与 Max 的上下文窗口（3.5）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_base: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_window: Option<u64>,
}

/// Max 派生模型的 id 后缀：`deepseek-v4.1-flash-max` = `deepseek-v4.1-flash` 的 Max 模式。
pub(super) const MAX_SUFFIX: &str = "-max";

/// 条目的显示名（Trae 用量页按它记账）。
fn name_of(value: &Value) -> String {
    ["/display_config/display_name", "/display_name", "/display_model_name", "/config_name"]
        .iter()
        .find_map(|p| value.pointer(p).and_then(Value::as_str).filter(|s| !s.is_empty()))
        .unwrap_or_default()
        .to_string()
}

/// 一组条目里第一个声明了 `__max` 模型、且 Max 窗口比 dev 窗口大的：（函数，__max 名，输出上限，窗口）。
/// 参照 magpie trae 插件 `maxModel`：各列表不必一致，窗口取第一个给出正数的。
fn max_route(entries: &[(&str, &Value)]) -> Option<(String, String, Option<u64>, u64)> {
    let details = |v: &Value| v["model_detail_list"].as_array().cloned().unwrap_or_default();
    let (function, at) = entries.iter().find(|(_, v)| details(v).iter().any(|d| d["model_name"].as_str().is_some_and(|n| n.ends_with("__max"))))?;
    let detail = details(at).into_iter().find(|d| d["model_name"].as_str().is_some_and(|n| n.ends_with("__max")))?;
    let first = |key: &str| {
        std::iter::once(*at).chain(entries.iter().map(|(_, v)| *v)).find_map(|v| v.pointer(&format!("/context_window_tokens/{key}")).and_then(Value::as_u64).filter(|n| *n > 0)).unwrap_or(0)
    };
    let window = first("max");
    (window > first("dev")).then(|| (function.to_string(), detail["model_name"].as_str().unwrap_or_default().to_string(), detail["max_tokens"].as_u64().filter(|n| *n > 0), window))
}

/// 从各函数的列表里挑每个模型的路由并派生 Max 模型（3.5）。
///
/// 选哪个函数的条目（参照 magpie trae 插件 `liveModels` 的 `worth`）：有 `__dev` 路由的优先，
/// 其次不是「错名」的（一个函数把 A 模型叫成同列表里 B 模型的名字——Trae 用量页会把请求记到 B 名下，
/// yetone/magpie#681），再其次显示名与多数列表一致的；以上三项权重翻倍，最后才看是否声明思考档位。
pub(super) fn pick_routes(lists: &[(&str, Vec<Value>)], edition: &str) -> (Vec<String>, std::collections::BTreeMap<String, ModelRoute>) {
    use std::collections::{BTreeMap, HashMap};
    let mut names: HashMap<String, HashMap<String, usize>> = HashMap::new();
    for (_, list) in lists {
        for value in list {
            if let Some(id) = chat_model(value, edition) {
                *names.entry(id).or_default().entry(name_of(value)).or_default() += 1;
            }
        }
    }
    let agreed: HashMap<&String, Option<&String>> = names
        .iter()
        .map(|(id, by)| {
            let top = by.values().copied().max().unwrap_or(0);
            let most: Vec<&String> = by.iter().filter(|(_, n)| **n == top).map(|(name, _)| name).collect();
            (id, (most.len() == 1).then(|| most[0]))
        })
        .collect();
    let misnamed = |list: &[Value], id: &str, value: &Value| {
        let name = name_of(value);
        names.get(id).is_some_and(|by| by.len() > 1)
            && list.iter().any(|other| chat_model(other, edition).is_some_and(|other_id| other_id != id) && name_of(other) == name)
    };
    let worth = |list: &[Value], id: &str, value: &Value, route: &ModelRoute| -> u32 {
        let dev = route.model_name.is_some() as u32 * 2;
        let named = (!misnamed(list, id, value)) as u32;
        let agrees = agreed.get(&id.to_string()).copied().flatten().is_some_and(|name| *name == name_of(value)) as u32;
        (dev + named + agrees) * 2 + (!route.reasoning.is_empty()) as u32
    };
    let mut models = Vec::new();
    let mut routes: BTreeMap<String, ModelRoute> = BTreeMap::new();
    let mut best: HashMap<String, u32> = HashMap::new();
    let mut entries: HashMap<String, Vec<(&str, &Value)>> = HashMap::new();
    for (function, list) in lists {
        for value in list {
            let Some(id) = chat_model(value, edition) else { continue };
            if !models.contains(&id) {
                models.push(id.clone());
            }
            entries.entry(id.clone()).or_default().push((function, value));
            let route = model_route(function, value);
            let score = worth(list, &id, value, &route);
            if best.get(&id).is_none_or(|old| score > *old) {
                best.insert(id.clone(), score);
                routes.insert(id, route);
            }
        }
    }
    // Max 派生：显示名与多数一致的条目排前（Trae 也按那个名字记 Max 的账）
    for id in models.clone() {
        let derived = format!("{id}{MAX_SUFFIX}");
        if routes.contains_key(&derived) {
            continue;
        }
        let mut list = entries.get(&id).cloned().unwrap_or_default();
        let agreed_name = agreed.get(&id).copied().flatten().cloned();
        list.sort_by_key(|(_, v)| (Some(name_of(v)) != agreed_name) as u8);
        if let Some((function, name, most, window)) = max_route(&list) {
            let base = routes.get(&id).cloned();
            routes.insert(derived.clone(), ModelRoute {
                function,
                model_name: Some(name),
                max_tokens: most,
                images: base.as_ref().and_then(|r| r.images),
                reasoning: base.map(|r| r.reasoning).unwrap_or_default(),
                max_base: Some(id.clone()),
                max_window: Some(window),
            });
            models.push(derived);
        }
    }
    (models, routes)
}

fn identifier(id: &str) -> bool {
    !id.trim().is_empty() && id.len() <= 512 && !id.chars().any(char::is_control)
}

/// 目录只保留调用所需的白名单字段，不缓存整个上游条目。
fn model_route(function: &str, value: &Value) -> ModelRoute {
    let dev = value["model_detail_list"].as_array().and_then(|entries| {
        entries.iter().find(|d| {
            d["model_name"]
                .as_str()
                .is_some_and(|s| identifier(s) && s.ends_with("__dev"))
        })
    });
    ModelRoute {
        function: function.into(),
        model_name: dev
            .and_then(|d| d["model_name"].as_str())
            .map(str::to_owned),
        max_tokens: dev
            .and_then(|d| d["max_tokens"].as_u64())
            .filter(|n| *n > 0),
        images: value["multimodal"].as_bool().or_else(|| {
            value
                .pointer("/display_config/multimodal")
                .and_then(Value::as_bool)
        }),
        reasoning: value
            .pointer("/reasoning_effort_config/options")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|s| ["light", "medium", "high", "extra_high", "max"].contains(s))
            .map(str::to_owned)
            .collect(),
        max_base: None,
        max_window: None,
    }
}

pub(super) fn cached_route(
    conn: &rusqlite::Connection,
    id: &str,
    model: &str,
) -> Option<ModelRoute> {
    if !cached_models(conn, id)?.iter().any(|m| m == model) {
        return None;
    }
    let text: String = conn
        .query_row(
            "SELECT models_json FROM connections WHERE id=?1",
            [id],
            |r| r.get(0),
        )
        .ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let route: ModelRoute = serde_json::from_value(value["routes"].get(model)?.clone()).ok()?;
    if !FUNCTIONS.contains(&route.function.as_str())
        || route.model_name.as_deref().is_some_and(|s| {
            !identifier(s)
                || !(s.ends_with("__dev") || (route.max_base.is_some() && s.ends_with("__max")))
        })
        || route.max_tokens == Some(0)
        || route
            .reasoning
            .iter()
            .any(|s| !["light", "medium", "high", "extra_high", "max"].contains(&s.as_str()))
    {
        return None;
    }
    Some(route)
}

pub(super) async fn prepare_route(
    deps: &Arc<ProxyDeps>,
    entry: &PoolEntry,
    model: &str,
    test_base: Option<&str>,
) -> Result<(), String> {
    load_models(deps, entry, test_base, true).await?;
    let conn = deps.db.lock().map_err(|_| "无法读取 Trae 模型路由")?;
    cached_route(&conn, &entry.connection_id, model)
        .ok_or_else(|| "Trae 所选账号目录没有此模型的有效路由，请刷新模型列表".into())
        .map(|_| ())
}

fn credential_hash(secret: &str) -> String {
    format!("{:x}", Sha256::digest(secret.as_bytes()))
}

/// 仅接受当前授权绑定且未过期的目录；不读其他适配器遗留的裸数组。
pub(crate) fn cached_models(conn: &rusqlite::Connection, id: &str) -> Option<Vec<String>> {
    let (secret, edition, _) = super::trae::bound(conn, id).ok()?;
    let text: String = conn
        .query_row(
            "SELECT models_json FROM connections WHERE id=?1",
            [id],
            |r| r.get(0),
        )
        .ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    if value["credential_hash"].as_str()? != credential_hash(&secret)
        || value["edition"].as_str()? != edition
        || !chrono::Utc::now()
            .timestamp_millis()
            .checked_sub(value["fetched_ms"].as_i64()?)
            .is_some_and(|age| (0..TTL_MS).contains(&age))
    {
        return None;
    }
    serde_json::from_value(value["models"].clone()).ok()
}

fn client(test: bool) -> Result<reqwest::Client, String> {
    static CACHE: std::sync::LazyLock<std::sync::Mutex<Option<(String, reqwest::Client)>>> =
        std::sync::LazyLock::new(Default::default);
    let (key, proxy_url) = if test {
        ("test".to_string(), None)
    } else {
        match crate::net::current_mode() {
            crate::net::NetMode::Direct => ("direct".to_string(), None),
            crate::net::NetMode::Manual(url) => (format!("manual:{url}"), Some(url)),
            crate::net::NetMode::System => match crate::net::system_proxy_url() {
                Some(url) => (format!("system:{url}"), Some(url)),
                None => ("system:none".to_string(), None),
            },
        }
    };
    if let Ok(guard) = CACHE.lock() {
        if let Some((cached_key, client)) = guard.as_ref() {
            if cached_key == &key {
                return Ok(client.clone());
            }
        }
    }
    let builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(15));
    let builder = match proxy_url {
        Some(url) => builder.proxy(reqwest::Proxy::all(url).map_err(|_| "Trae 代理配置无效")?),
        None if test || key == "direct" => builder.no_proxy(),
        None => builder,
    };
    let built = builder.build().map_err(|_| "无法创建 Trae 目录连接".to_string())?;
    if let Ok(mut guard) = CACHE.lock() {
        *guard = Some((key, built.clone()));
    }
    Ok(built)
}

struct QueryError {
    message: String,
    auth: bool,
}
impl QueryError {
    fn other(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            auth: false,
        }
    }
    fn auth() -> Self {
        Self {
            message: "Trae 模型目录授权被拒绝，请重新登录所选账号".into(),
            auth: true,
        }
    }
}

async fn query(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    path: &str,
    body: Value,
) -> Result<Value, QueryError> {
    let response = client
        .post(format!("{base}{path}"))
        .header("authorization", format!("Cloud-IDE-JWT {token}"))
        .json(&body)
        .send()
        .await
        .map_err(|_| QueryError::other("Trae 模型目录请求失败"))?;
    if matches!(response.status().as_u16(), 401 | 403) {
        return Err(QueryError::auth());
    }
    if !response.status().is_success() {
        return Err(QueryError::other(format!(
            "Trae 模型目录被拒绝（HTTP {}）",
            response.status().as_u16()
        )));
    }
    let value = super::trae::read_json(response, 2 * 1024 * 1024)
        .await
        .map_err(QueryError::other)?;
    let error = value
        .pointer("/ResponseMetadata/Error")
        .filter(|v| !v.is_null())
        .or_else(|| value.get("error").filter(|v| !v.is_null() && **v != false));
    let code = error
        .and_then(|v| v.get("code").or_else(|| v.get("Code")))
        .or_else(|| value.get("code"))
        .or_else(|| value.get("Code"));
    let code = code.map(|v| {
        v.as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| v.to_string())
    });
    if code
        .as_deref()
        .is_some_and(|c| ["401", "403", "1001", "20101"].contains(&c))
    {
        return Err(QueryError::auth());
    }
    if error.is_some()
        || code
            .as_deref()
            .is_some_and(|c| c != "0" && c != "null" && !c.is_empty())
    {
        return Err(QueryError::other("Trae 返回模型目录业务错误，未更新缓存"));
    }
    Ok(value)
}

fn chat_model(value: &Value, edition: &str) -> Option<String> {
    let id = value["config_name"].as_str()?;
    if id.trim().is_empty()
        || id.len() > 512
        || id.chars().any(char::is_control)
        || id.to_ascii_lowercase().starts_with("custom_model")
        || value
            .get("usage")
            .is_some_and(|v| !v.is_null() && v != "" && v != "chat_completion")
        || value["config_switch"] == false
        || value["is_custom_model"] == true
        || value.pointer("/display_config/is_custom_model") == Some(&Value::Bool(true))
        || (edition == "global" && value["is_invisible_to_user"] == true)
    {
        return None;
    }
    Some(id.into())
}

fn current(deps: &Arc<ProxyDeps>, entry: &PoolEntry, secret: &str) -> Result<(), String> {
    if !crate::gateway::route::source_is_current(deps, entry) || entry.status != "connected" {
        return Err("Trae 来源已关闭或配置已变化，请刷新后重试".into());
    }
    let conn = deps.db.lock().map_err(|_| "无法复查 Trae 授权")?;
    if !super::trae::bound(&conn, &entry.connection_id).is_ok_and(|v| v.0 == secret) {
        return Err("Trae 授权已变化，已丢弃旧账号目录".into());
    }
    Ok(())
}

pub(crate) async fn models(
    deps: &Arc<ProxyDeps>,
    entry: &PoolEntry,
) -> Result<Vec<String>, String> {
    models_at(deps, entry, None).await
}

async fn models_at(
    deps: &Arc<ProxyDeps>,
    entry: &PoolEntry,
    test_base: Option<&str>,
) -> Result<Vec<String>, String> {
    load_models(deps, entry, test_base, false).await
}

async fn load_models(
    deps: &Arc<ProxyDeps>,
    entry: &PoolEntry,
    test_base: Option<&str>,
    require_routes: bool,
) -> Result<Vec<String>, String> {
    let _guard = crate::gateway::subscription::lock(&entry.connection_id).await;
    let (secret, edition, session) = {
        let conn = deps.db.lock().map_err(|_| "无法读取 Trae 授权")?;
        super::trae::bound(&conn, &entry.connection_id)?
    };
    current(deps, entry, &secret)?;
    let cached = {
        let conn = deps.db.lock().map_err(|_| "无法读取 Trae 模型目录")?;
        cached_models(&conn, &entry.connection_id).filter(|models| {
            !require_routes
                || models
                    .iter()
                    .all(|model| cached_route(&conn, &entry.connection_id, model).is_some())
        })
    };
    if let Some(models) = cached {
        current(deps, entry, &secret)?;
        return Ok(models);
    }
    let test_base = if cfg!(test) { test_base } else { None };
    let client = client(test_base.is_some())?;
    let base = test_base.unwrap_or(super::trae::model_host(&edition, &session.host)?);
    let read = async {
        let batch = query(&client, base, &session.token, "/api/ide/v1/batch_get_detail_param", json!({
            "functions":FUNCTIONS,"agent_type":"","current_config_info":{"config_name":"","is_custom_model":false},
            "mode_type":0,"access_type":0,"ab_force_vids":"","ab_autotest_advanced_mode":0,"show_custom_model":true,
        })).await;
        current(deps, entry, &secret)?;
        let mut lists = std::collections::BTreeMap::<String, Vec<Value>>::new();
        match batch {
            Err(e) if e.auth => return Err(e.message),
            Ok(value) => {
                if let Some(groups) = value
                    .get("function_configs")
                    .or_else(|| value.pointer("/data/function_configs"))
                    .and_then(Value::as_array)
                {
                    for group in groups {
                        if let (Some(function), Some(entries)) = (
                            group["function"].as_str().filter(|f| FUNCTIONS.contains(f)),
                            group["config_info_list"].as_array(),
                        ) {
                            lists
                                .entry(function.into())
                                .or_default()
                                .extend(entries.iter().cloned());
                        }
                    }
                }
            }
            Err(_) => {}
        }
        if lists.is_empty() {
            let mut successes = 0;
            let mut last_error = "Trae 未返回可识别的模型目录".to_string();
            use futures_util::{stream::FuturesUnordered, StreamExt};
            // 最多五个固定目录并发读取；一个慢接口不阻塞其他函数。
            // 不 spawn，授权错误或取消时，剩余请求随集合一起丢弃。
            let mut pending = FuturesUnordered::new();
            for function in FUNCTIONS {
                let client = &client;
                let token = &session.token;
                pending.push(async move {
                    let result = query(client, base, token, "/api/ide/v1/get_detail_param", json!({
                        "function":function,"config_names":null,"need_prompt":false,"current_config_info":null,
                        "poly_prompt":true,"mode_type":null,"agent_type":null,
                    })).await;
                    (function, result)
                });
            }
            while let Some((function, result)) = pending.next().await {
                current(deps, entry, &secret)?;
                match result {
                    Ok(value) => {
                        if let Some(entries) = value
                            .get("config_info_list")
                            .or_else(|| value.pointer("/data/config_info_list"))
                            .and_then(Value::as_array)
                        {
                            successes += 1;
                            lists.insert((*function).into(), entries.clone());
                        }
                    }
                    Err(e) if e.auth => return Err(e.message),
                    Err(e) => last_error = e.message,
                }
            }
            if successes == 0 {
                return Err(last_error);
            }
        }
        let ordered: Vec<(&str, Vec<Value>)> = FUNCTIONS
            .iter()
            .map(|function| (*function, lists.get(*function).cloned().unwrap_or_default()))
            .collect();
        let (models, routes) = pick_routes(&ordered, &edition);
        if models.is_empty() {
            return Err("Trae 所选账号未返回可选择的对话模型，未更新缓存".into());
        }
        Ok((models, routes))
    };
    let (models, routes) = tokio::time::timeout(Duration::from_secs(45), read)
        .await
        .map_err(|_| "Trae 模型目录查询超时，未更新缓存")??;
    current(deps, entry, &secret)?;
    // 缓存公共模型与白名单路由，不保存原始条目、上游错误或任何认证字段。
    let text = json!({"credential_hash":credential_hash(&secret),"edition":edition,
        "fetched_ms":chrono::Utc::now().timestamp_millis(),"models":models,"routes":routes})
    .to_string();
    let conn = deps.db.lock().map_err(|_| "无法保存 Trae 模型目录")?;
    let changed = conn.execute(
        "UPDATE connections SET models_json=?1 WHERE id=?2 AND secret=?3 AND serve_enabled=1 AND status='connected' AND slug=?4 AND account_fp IS ?5",
        rusqlite::params![text,entry.connection_id,secret,entry.slug,entry.account_fp],
    ).map_err(|_| "无法保存 Trae 模型目录")?;
    if changed != 1 {
        return Err("Trae 授权或来源已变化，已丢弃旧账号目录".into());
    }
    Ok(models)
}

#[cfg(test)]
mod pick_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn misnamed_entries_lose_and_max_models_are_derived() {
        // chat_v3 把 flash 叫成 official 的名字（错名）；solo 叫对了，且两边都有 __dev
        let solo = vec![
            json!({"config_name": "flash", "display_name": "DeepSeek-V4.1-Flash", "model_detail_list": [{"model_name": "flash__dev"}, {"model_name": "flash__max", "max_tokens": 64000}], "context_window_tokens": {"dev": 128000, "max": 1000000}}),
        ];
        let chat = vec![
            json!({"config_name": "flash", "display_name": "DeepSeek-V4-Flash 正式版", "model_detail_list": [{"model_name": "flash__dev"}]}),
            json!({"config_name": "official", "display_name": "DeepSeek-V4-Flash 正式版", "model_detail_list": [{"model_name": "official__dev"}]}),
        ];
        let (models, routes) = pick_routes(&[("chat_v3", chat), ("solo_agent", solo)], "global");
        assert_eq!(routes["flash"].function, "solo_agent", "错名的 chat_v3 条目输给叫对的 solo 条目");
        assert!(models.contains(&"flash-max".to_string()));
        let max = &routes["flash-max"];
        assert_eq!((max.model_name.as_deref(), max.max_tokens, max.max_window, max.max_base.as_deref()), (Some("flash__max"), Some(64000), Some(1_000_000), Some("flash")));
        assert!(!models.contains(&"official-max".to_string()), "没有 __max 的不派生");
    }

    #[test]
    fn a_max_window_no_bigger_than_dev_is_not_a_max_mode() {
        let list = vec![json!({"config_name": "m", "model_detail_list": [{"model_name": "m__dev"}, {"model_name": "m__max"}], "context_window_tokens": {"dev": 200000, "max": 200000}})];
        let (models, _) = pick_routes(&[("solo_agent", list)], "global");
        assert_eq!(models, vec!["m".to_string()]);
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use axum::{http::HeaderMap, routing::post, Router};
    use serde_json::{json, Value};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn insert(deps: &Arc<ProxyDeps>, id: &str) -> PoolEntry {
        let session = crate::trae_browser_auth::Session {
            token: format!("fixture-{id}"),
            host: "https://api.trae.cn".into(),
            expires_at: "2099-01-01T00:00:00Z".into(),
            account: None,
            user_id: id.into(),
        };
        let secret = crate::provider_browser_auth::seal(
            id,
            &crate::provider_browser_auth::Credential::Trae {
                edition: "cn".into(),
                session,
            },
        )
        .unwrap();
        deps.db.lock().unwrap().execute("INSERT INTO connections(id,platform,kind,name,secret,created_ms,slug,serve_enabled,status) VALUES(?1,'trae','auth',?1,?2,1,?1,1,'connected')", rusqlite::params![id, secret]).unwrap();
        PoolEntry {
            connection_id: id.into(),
            slug: id.into(),
            name: id.into(),
            platform: "trae".into(),
            kind: "auth".into(),
            protocol: "openai".into(),
            supported_protocols: vec!["openai".into()],
            protocol_urls: std::collections::HashMap::new(),
            base_url: None,
            secret: None,
            account_fp: None,
            model: None,
            status: "connected".into(),
            unredacted: false,
        }
    }
    async fn serve(app: Router) -> (String, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (base, task)
    }
    fn batch() -> Value {
        json!({"data":{"function_configs":[
            {"function":"solo_agent","config_info_list":[{"config_name":"solo-only","usage":"chat_completion"},{"config_name":"shared","model_detail_list":[{"model_name":"shared__dev","max_tokens":8192}],"token":"must-not-cache"}]},
            {"function":"chat_v3","config_info_list":[{"config_name":"shared"},{"config_name":"disabled","config_switch":false},{"config_name":"custom_model_1"},{"config_name":"helper","usage":"summary"},{"config_name":"custom","is_custom_model":true}]},
            {"function":"unknown_function","config_info_list":[{"config_name":"not-chat"}]}
        ]}})
    }
    #[tokio::test]
    async fn batch_models_are_filtered_ordered_and_cached_for_selected_account() {
        let deps = crate::proxy::test_support::bare_deps();
        let selected = insert(&deps, "trae-list-a");
        insert(&deps, "trae-list-b");
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let (base, task) = serve(Router::new().route(
            "/api/ide/v1/batch_get_detail_param",
            post(move |headers: HeaderMap, body: String| {
                let count = count.clone();
                async move {
                    count.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(
                        headers["authorization"],
                        "Cloud-IDE-JWT fixture-trae-list-a"
                    );
                    let body: Value = serde_json::from_str(&body).unwrap();
                    assert_eq!(
                        body["functions"],
                        json!([
                            "chat_v3",
                            "solo_work_lite",
                            "solo_agent",
                            "solo_agent_lite",
                            "solo_coder",
                            "builder_v3",
                            "builder"
                        ])
                    );
                    batch().to_string()
                }
            }),
        ))
        .await;
        assert_eq!(
            models_at(&deps, &selected, Some(&base)).await.unwrap(),
            vec!["shared", "solo-only"]
        );
        assert_eq!(
            models_at(&deps, &selected, Some(&base)).await.unwrap(),
            vec!["shared", "solo-only"]
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let conn = deps.db.lock().unwrap();
        let cached: String = conn
            .query_row(
                "SELECT models_json FROM connections WHERE id='trae-list-a'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let cache: Value = serde_json::from_str(&cached).unwrap();
        // shared 必须选有 __dev 的 SOLO 入口，而非先出现但缺少路由信息的 chat_v3。
        assert_eq!(cache["routes"]["shared"]["function"], "solo_agent");
        assert_eq!(cache["routes"]["shared"]["model_name"], "shared__dev");
        assert_eq!(cache["routes"]["shared"]["max_tokens"], 8192);
        assert_eq!(cache["routes"]["solo-only"]["function"], "solo_agent");
        assert!(!cached.contains("must-not-cache"));
        assert!(!cached.contains("fixture-trae-list-a"));
        let other: Option<String> = conn
            .query_row(
                "SELECT models_json FROM connections WHERE id='trae-list-b'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(other.is_none());
        task.abort();
    }
    #[tokio::test]
    async fn absent_batch_lists_use_each_chat_function_but_auth_failure_stops() {
        for rejected in [false, true] {
            let deps = crate::proxy::test_support::bare_deps();
            let selected = insert(
                &deps,
                if rejected {
                    "trae-denied"
                } else {
                    "trae-fallback"
                },
            );
            let calls = Arc::new(AtomicUsize::new(0));
            let count = calls.clone();
            let (base, task) = serve(Router::new()
                .route("/api/ide/v1/batch_get_detail_param", post(move || async move {
                    (if rejected { axum::http::StatusCode::UNAUTHORIZED } else { axum::http::StatusCode::OK }, "{}")
                }))
                .route("/api/ide/v1/get_detail_param", post(move |body: String| { let count = count.clone(); async move {
                    count.fetch_add(1, Ordering::SeqCst);
                    let body: Value = serde_json::from_str(&body).unwrap();
                    if body["function"] == "solo_agent" { json!({"data":{"config_info_list":[{"config_name":"only-solo"}]}}).to_string() }
                    else { json!({"config_info_list":[]}).to_string() }
                }}))).await;
            let result = models_at(&deps, &selected, Some(&base)).await;
            if rejected {
                assert!(result.is_err());
                assert_eq!(calls.load(Ordering::SeqCst), 0);
            } else {
                assert_eq!(result.unwrap(), vec!["only-solo"]);
                assert_eq!(calls.load(Ordering::SeqCst), 7);
            }
            task.abort();
        }
    }
    #[tokio::test]
    async fn failed_refresh_preserves_cache_but_never_reports_it_as_fresh() {
        let deps = crate::proxy::test_support::bare_deps();
        let selected = insert(&deps, "trae-stale");
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let (base, task) = serve(Router::new().route(
            "/api/ide/v1/batch_get_detail_param",
            post(move || {
                let count = count.clone();
                async move {
                    if count.fetch_add(1, Ordering::SeqCst) == 0 {
                        batch().to_string()
                    } else {
                        json!({"error":{"code":1001,"message":"fixture-private-message"}})
                            .to_string()
                    }
                }
            }),
        ))
        .await;
        assert_eq!(
            models_at(&deps, &selected, Some(&base)).await.unwrap(),
            vec!["shared", "solo-only"]
        );
        {
            let conn = deps.db.lock().unwrap();
            let raw: String = conn
                .query_row(
                    "SELECT models_json FROM connections WHERE id='trae-stale'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            let mut value: Value = serde_json::from_str(&raw).unwrap();
            value["fetched_ms"] = json!(1);
            conn.execute(
                "UPDATE connections SET models_json=?1 WHERE id='trae-stale'",
                [value.to_string()],
            )
            .unwrap();
        }
        let error = models_at(&deps, &selected, Some(&base)).await.unwrap_err();
        assert!(!error.contains("fixture-private-message"));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        let raw: String = deps
            .db
            .lock()
            .unwrap()
            .query_row(
                "SELECT models_json FROM connections WHERE id='trae-stale'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&raw).unwrap()["fetched_ms"],
            1
        );
        deps.db
            .lock()
            .unwrap()
            .execute(
                "UPDATE connections SET serve_enabled=0 WHERE id='trae-stale'",
                [],
            )
            .unwrap();
        assert!(models_at(&deps, &selected, Some(&base)).await.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        task.abort();
    }
    #[test]
    fn global_hidden_models_and_invalid_identifiers_are_not_selectable() {
        assert_eq!(
            chat_model(&json!({"config_name":"visible"}), "global"),
            Some("visible".into())
        );
        assert_eq!(
            chat_model(
                &json!({"config_name":"hidden","is_invisible_to_user":true}),
                "global"
            ),
            None
        );
        assert_eq!(
            chat_model(
                &json!({"config_name":"hidden","is_invisible_to_user":true}),
                "cn"
            ),
            Some("hidden".into())
        );
        for value in [
            json!({"config_name":""}),
            json!({"config_name":"\ninvalid"}),
            json!({"config_name":"Custom_Model_9"}),
            json!({"config_name":"custom","display_config":{"is_custom_model":true}}),
            json!({"config_name":"x","usage":"title"}),
        ] {
            assert_eq!(chat_model(&value, "cn"), None);
        }
    }
    #[tokio::test]
    async fn redirects_are_not_followed_and_empty_lists_do_not_replace_history() {
        for redirect in [true, false] {
            let deps = crate::proxy::test_support::bare_deps();
            let selected = insert(&deps, "trae-empty");
            deps.db
                .lock()
                .unwrap()
                .execute(
                    "UPDATE connections SET models_json='[\"history\"]' WHERE id='trae-empty'",
                    [],
                )
                .unwrap();
            let hits = Arc::new(AtomicUsize::new(0));
            let count = hits.clone();
            let (base, task) = serve(Router::new()
                .route("/api/ide/v1/batch_get_detail_param", post(move || async move {
                    if redirect { axum::response::Response::builder().status(302).header("location", "/credential-sink").body(axum::body::Body::empty()).unwrap() }
                    else { axum::response::Response::new(axum::body::Body::from("{\"function_configs\":[{\"function\":\"chat_v3\",\"config_info_list\":[]}] }")) }
                }))
                .route("/credential-sink", axum::routing::get(move || { let count = count.clone(); async move {
                    count.fetch_add(1, Ordering::SeqCst); "{}"
                }}))).await;
            assert!(models_at(&deps, &selected, Some(&base)).await.is_err());
            assert_eq!(hits.load(Ordering::SeqCst), 0);
            let raw: String = deps
                .db
                .lock()
                .unwrap()
                .query_row(
                    "SELECT models_json FROM connections WHERE id='trae-empty'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(raw, "[\"history\"]");
            task.abort();
        }
    }
    #[tokio::test]
    async fn function_fallbacks_progress_independently_when_an_earlier_one_waits() {
        let deps = crate::proxy::test_support::bare_deps();
        let selected = insert(&deps, "trae-parallel");
        let later_started = Arc::new(tokio::sync::Notify::new());
        let notify = later_started.clone();
        let (base, task) = serve(
            Router::new()
                .route(
                    "/api/ide/v1/batch_get_detail_param",
                    post(|| async { "{}" }),
                )
                .route(
                    "/api/ide/v1/get_detail_param",
                    post(move |body: String| {
                        let notify = notify.clone();
                        async move {
                            let body: Value = serde_json::from_str(&body).unwrap();
                            if body["function"] == "solo_work_lite" {
                                let _ =
                                    tokio::time::timeout(Duration::from_secs(2), notify.notified())
                                        .await;
                                json!({"config_info_list":[]}).to_string()
                            } else if body["function"] == "solo_coder" {
                                notify.notify_one();
                                json!({"config_info_list":[{"config_name":"later-model"}]})
                                    .to_string()
                            } else {
                                json!({"config_info_list":[]}).to_string()
                            }
                        }
                    }),
                ),
        )
        .await;
        let result = tokio::time::timeout(
            Duration::from_secs(1),
            models_at(&deps, &selected, Some(&base)),
        )
        .await;
        task.abort();
        assert_eq!(
            result.expect("慢函数不能阻止其他函数开始查询").unwrap(),
            vec!["later-model"]
        );
    }
    #[tokio::test]
    async fn changed_authorization_cannot_publish_old_catalog() {
        let deps = crate::proxy::test_support::bare_deps();
        let selected = insert(&deps, "trae-race");
        let shared = deps.clone();
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let (base, task) = serve(Router::new().route(
            "/api/ide/v1/batch_get_detail_param",
            post(move || {
                let shared = shared.clone();
                let count = count.clone();
                async move {
                    count.fetch_add(1, Ordering::SeqCst);
                    shared
                        .db
                        .lock()
                        .unwrap()
                        .execute(
                            "UPDATE connections SET secret='replaced' WHERE id='trae-race'",
                            [],
                        )
                        .unwrap();
                    batch().to_string()
                }
            }),
        ))
        .await;
        assert!(models_at(&deps, &selected, Some(&base)).await.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let cached: Option<String> = deps
            .db
            .lock()
            .unwrap()
            .query_row(
                "SELECT models_json FROM connections WHERE id='trae-race'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(cached.is_none());
        task.abort();
    }

    #[test]
    fn cached_route_accepts_max_derived_model_and_rejects_unmarked_max_suffix() {
        let deps = crate::proxy::test_support::bare_deps();
        let _selected = insert(&deps, "trae-max-cache");
        let conn = deps.db.lock().unwrap();
        let (secret, edition, _) = super::super::trae::bound(&conn, "trae-max-cache").unwrap();
        let payload = json!({
            "credential_hash": credential_hash(&secret),
            "edition": edition,
            "fetched_ms": chrono::Utc::now().timestamp_millis(),
            "models": ["claude-sonnet-5-5", "claude-sonnet-5-5-max", "bad-model"],
            "routes": {
                "claude-sonnet-5-5": {
                    "function": "chat_v3",
                    "model_name": "claude-sonnet-5-5__dev",
                    "max_tokens": 64000,
                    "images": true,
                    "reasoning": []
                },
                "claude-sonnet-5-5-max": {
                    "function": "chat_v3",
                    "model_name": "claude-sonnet-5-5__max",
                    "max_tokens": 64000,
                    "images": true,
                    "reasoning": [],
                    "max_base": "claude-sonnet-5-5",
                    "max_window": 1000000
                },
                "bad-model": {
                    "function": "chat_v3",
                    "model_name": "bad-model__max",
                    "max_tokens": 64000,
                    "images": false,
                    "reasoning": []
                }
            }
        });
        conn.execute(
            "UPDATE connections SET models_json=?1 WHERE id='trae-max-cache'",
            [payload.to_string()],
        )
        .unwrap();
        let dev = cached_route(&conn, "trae-max-cache", "claude-sonnet-5-5").expect("dev route valid");
        assert_eq!(dev.model_name.as_deref(), Some("claude-sonnet-5-5__dev"));
        let max = cached_route(&conn, "trae-max-cache", "claude-sonnet-5-5-max").expect("max route valid");
        assert_eq!(max.model_name.as_deref(), Some("claude-sonnet-5-5__max"));
        assert!(cached_route(&conn, "trae-max-cache", "bad-model").is_none(), "非 Max 派生模型不得使用 __max 路由");
    }
}
