//! Antigravity（agy CLI）订阅适配器：把 ACP over stdio 的常驻桥当成一个模型来源。
//!
//! 背景：Antigravity 自己的订阅额度只对 `agy` 系客户端开放，没有公开的 HTTP 端点，
//! 令牌也不落明文磁盘（实测 `~/.gemini`、`%LOCALAPPDATA%\agy` 里搜不到 refresh/access token），
//! 所以 Jolu 不碰凭据，只当 ACP 客户端，让 agy 自己带授权跑：
//!
//! - 常驻一个 `agy acp --sandbox` 子进程（JSON-RPC over stdio，NDJSON 一行一条）；
//! - 每个 Jolu 请求开一个 ACP 会话（`session/new`），把 Chat 消息拼成一段文本提示词，`session/prompt` 提交；
//! - 流式文本取 `session/update` 里 `sessionUpdate == "agent_message_chunk"` 的增量；
//! - agy 发来的工具权限请求一律回 `reject`，网关不会代替用户在磁盘上执行任何东西；
//! - 结束时把 ACP 返回的 usage（含 thoughtTokens）折算成 OpenAI 口径回给 `record_usage_on_end`。
//!
//! 代价必须让用户知道：ACP 每轮会固定带上 agy 自己的系统提示词与工具清单，
//! 实测每次请求约 19k~20k 输入 token、`cachedReadTokens` 恒为 0（无缓存减免），
//! 这些 token 计入 Antigravity 自身的额度，而不是 Jolu 的模型账。
//!
//! 模型是两层：`configOptions` 的 `model`（基础模型）与 `thought_level`（low/medium/high/xhigh），
//! 而 `availableModels` 是两者的扁平组合（如 `gemini-4-neon-low`）。所以这里把扁平 id 拆成
//! 基础模型 + 思考档，分别用 `session/set_config_option` 设置。

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::StatusCode;
use axum::response::Response;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot, Mutex};

use crate::gateway::route::PoolEntry;
use crate::gateway::wire::{error_response, CallerProtocol};
use crate::proxy::ProxyDeps;

/// `availableModels` 里没有指定模型时的默认值（实测官方 Ultra 账号的默认档）。
const DEFAULT_MODEL: &str = "gemini-4-neon-high";
/// 思考档后缀，用于把扁平模型 id 拆回「基础模型 + thought_level」。
const THOUGHT_LEVELS: [&str; 4] = ["low", "medium", "high", "xhigh"];
/// 握手（初始化 / 列模型 / 开会话）的超时。
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(60);
/// 单轮对话的超时：agy 冷启动实测 7 秒左右，长回答留足余量。
const PROMPT_TIMEOUT: Duration = Duration::from_secs(600);

/// 会话里出给上层的事件。
#[derive(Debug)]
enum Event {
    /// 一段正文增量。
    Text(String),
    /// 本轮结束：usage 为 ACP 原始 usage 对象。
    Final {
        usage: Option<Value>,
        stop: Option<String>,
    },
    /// 桥或会话出错（已经带好可读原因）。
    Failed(String),
}

/// ACP 桥的共享状态：写入通道 + 待回包 + 各会话的增量通道。
struct Inner {
    write: mpsc::Sender<String>,
    pending: Mutex<HashMap<u64, oneshot::Sender<Value>>>,
    sessions: Mutex<HashMap<String, mpsc::Sender<Event>>>,
    next_id: AtomicU64,
    alive: AtomicBool,
}

static BRIDGE: LazyLock<Mutex<Option<Arc<Inner>>>> = LazyLock::new(|| Mutex::new(None));

/// 取常驻桥；进程已退出时重新拉起。持有锁横跨握手，避免并发重复起进程。
async fn bridge() -> Result<Arc<Inner>, String> {
    let mut slot = BRIDGE.lock().await;
    if let Some(inner) = slot.as_ref() {
        if inner.alive.load(Ordering::Relaxed) {
            return Ok(inner.clone());
        }
    }
    *slot = None;
    let inner = spawn_bridge().await?;
    *slot = Some(inner.clone());
    Ok(inner)
}

/// agy 的可执行文件：先看官方安装器的固定落点，再走通用探测（PATH / 注册表 / 目录戳缓存）。
fn agy_path() -> Option<PathBuf> {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let exe = PathBuf::from(local).join("agy").join("bin").join("agy.exe");
        if exe.is_file() {
            return Some(exe);
        }
    }
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)?;
    crate::agent_discovery::find_bin("agy", &home)
}

/// 优雅停止常驻 `agy acp --sandbox` 桥（供桌面端接入 / 后续官方多账号切号前调用）。
#[allow(dead_code)]
pub(crate) async fn shutdown_bridge() {
    let mut slot = BRIDGE.lock().await;
    if let Some(inner) = slot.take() {
        inner.alive.store(false, Ordering::Relaxed);
    }
}

/// 检测本机 `~/.gemini/config/config.json` 是否已启用指向本机网关的 Enterprise Gateway：
/// 若已启用，`agy acp` 会读取该配置并失去 Google 登录或打回 Jolu 形成回环死循环。
fn desktop_gateway_loopback_active() -> bool {
    let Some(home) = crate::creds::home() else {
        return false;
    };
    let path = crate::agents::wiring::antigravity_desktop::config_path(&home);
    let Ok(Some(text)) = crate::steady::read_optional(&path) else {
        return false;
    };
    crate::agents::wiring::antigravity_desktop::is_gateway_enabled(&text)
        && crate::agents::wiring::antigravity_desktop::current_base(&text)
            .is_some_and(|b| crate::agents::wiring::is_gateway_value(&b))
}

async fn spawn_bridge() -> Result<Arc<Inner>, String> {
    if desktop_gateway_loopback_active() {
        return Err("Antigravity 桌面端当前已接入 Jolu 网关（~/.gemini/config/config.json），期间基于本机登录的 Antigravity 订阅来源不可用，避免自调用死循环；请先断开桌面端接入后重试。".to_string());
    }
    let exe = agy_path().ok_or_else(|| {
        "未找到 Antigravity 命令行工具 agy。请先安装 Antigravity 桌面端或命令行，再重试。".to_string()
    })?;
    let mut cmd = tokio::process::Command::new(&exe);
    cmd.arg("acp")
        .arg("--sandbox")
        .env_remove("AGY_LLM_GATEWAY_URL")
        .env_remove("AGY_LLM_GATEWAY_API_KEY")
        .env_remove("AGY_LLM_GATEWAY_WIRE_PROTOCOL")
        .env_remove("AGY_LLM_GATEWAY_MODELS")
        .env_remove("AGY_LLM_GATEWAY_HEADERS")
        .env_remove("AGY_LLM_GATEWAY_CA_CERT")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW：别给用户弹黑框
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动 Antigravity 失败：{e}"))?;
    let stdout = child.stdout.take().ok_or("Antigravity 没有可读的标准输出")?;
    let mut stdin = child.stdin.take().ok_or("Antigravity 没有可写的标准输入")?;

    let (write_tx, mut write_rx) = mpsc::channel::<String>(64);
    let inner = Arc::new(Inner {
        write: write_tx,
        pending: Mutex::new(HashMap::new()),
        sessions: Mutex::new(HashMap::new()),
        next_id: AtomicU64::new(1),
        alive: AtomicBool::new(true),
    });

    // 写线程：一行一条 JSON-RPC。
    tokio::spawn(async move {
        while let Some(line) = write_rx.recv().await {
            let mut payload = line.into_bytes();
            payload.push(b'\n');
            if stdin.write_all(&payload).await.is_err() {
                break;
            }
            if stdin.flush().await.is_err() {
                break;
            }
        }
    });

    // 读线程：回包按 id 分发，通知按会话分发。
    let reader = inner.clone();
    tokio::spawn(async move {
        let mut lines = BufReader::new(stdout).lines();
        loop {
            match lines.next_line().await {
                Ok(Some(line)) => {
                    if let Ok(value) = serde_json::from_str::<Value>(&line) {
                        handle_message(&reader, value).await;
                    }
                }
                Ok(None) => break,
                Err(_) => break,
            }
        }
        reader.alive.store(false, Ordering::Relaxed);
    });

    // 子进程回收：退出即标记不可用，下次调用重起。
    let guard = inner.clone();
    tokio::spawn(async move {
        let _ = child.wait().await;
        guard.alive.store(false, Ordering::Relaxed);
    });

    // 握手：ACP 初始化。失败就把桥丢掉，别留半死不活的进程。
    let init = request(
        &inner,
        "initialize",
        json!({
            "protocolVersion": 1,
            "clientCapabilities": {
                "fs": { "readTextFile": false, "writeTextFile": false },
                "terminal": false
            }
        }),
        HANDSHAKE_TIMEOUT,
    )
    .await;
    if let Err(reason) = init {
        inner.alive.store(false, Ordering::Relaxed);
        return Err(format!("Antigravity 握手失败：{reason}"));
    }
    Ok(inner)
}

async fn handle_message(inner: &Arc<Inner>, value: Value) {
    if let Some(method) = value.get("method").and_then(Value::as_str) {
        let id = value.get("id").cloned();
        match method {
            "session/update" => {
                let sid = value
                    .pointer("/params/sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let update = value.pointer("/params/update").cloned().unwrap_or(Value::Null);
                if let Some(text) = chunk_text(&update) {
                    let sender = inner.sessions.lock().await.get(&sid).cloned();
                    if let Some(tx) = sender {
                        let _ = tx.send(Event::Text(text)).await;
                    }
                }
            }
            // agy 想调用工具时一律拒绝：网关不代替用户在磁盘上干事。
            "session/request_permission" => {
                if let Some(id) = id {
                    let reply = reject_reply(&value, &id);
                    let _ = inner.write.send(reply).await;
                }
            }
            // 其它客户端侧请求（读写文件、终端等）我们没声明能力，如实回不支持。
            other => {
                if let Some(id) = id {
                    let reply = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32601, "message": format!("jolu 网关不支持 {other}") }
                    });
                    let _ = inner.write.send(reply.to_string()).await;
                }
            }
        }
        return;
    }
    if let Some(id) = value.get("id").and_then(Value::as_u64) {
        let waiter = inner.pending.lock().await.remove(&id);
        if let Some(tx) = waiter {
            let _ = tx.send(value);
        }
    }
}

/// 发一条 JSON-RPC 请求并等回包（超时后清理挂起项，避免泄漏）。
async fn request(
    inner: &Arc<Inner>,
    method: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value, String> {
    let id = inner.next_id.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = oneshot::channel();
    inner.pending.lock().await.insert(id, tx);
    let line = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
        .to_string();
    if inner.write.send(line).await.is_err() {
        inner.pending.lock().await.remove(&id);
        return Err("Antigravity 桥已断开，请重试".into());
    }
    match tokio::time::timeout(timeout, rx).await {
        Ok(Ok(value)) => {
            if let Some(err) = value.get("error") {
                let message = err
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("Antigravity 返回了错误");
                return Err(message.to_string());
            }
            Ok(value.get("result").cloned().unwrap_or(Value::Null))
        }
        Ok(Err(_)) => Err("Antigravity 桥关闭了这次请求".into()),
        Err(_) => {
            inner.pending.lock().await.remove(&id);
            Err(format!("Antigravity 响应超时（{method}）"))
        }
    }
}

/// 开一个新会话，返回会话 id 与可用模型 id 列表。
async fn new_session(inner: &Arc<Inner>) -> Result<(String, Vec<String>), String> {
    let cwd = session_cwd();
    let result = request(
        inner,
        "session/new",
        json!({ "cwd": cwd, "mcpServers": [] }),
        HANDSHAKE_TIMEOUT,
    )
    .await?;
    let sid = result
        .get("sessionId")
        .and_then(Value::as_str)
        .ok_or("Antigravity 没有返回会话 id")?
        .to_string();
    let models = result
        .pointer("/models/availableModels")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.get("modelId").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Ok((sid, models))
}

/// 会话工作目录：ACP 要求一个真实目录，用临时目录避免读用户项目。
fn session_cwd() -> String {
    std::env::temp_dir()
        .join("jolu-antigravity")
        .to_string_lossy()
        .to_string()
}

/// 关会话（尽力而为，失败不影响本轮结果）。
async fn close_session(inner: &Arc<Inner>, sid: &str) {
    let _ = request(
        inner,
        "session/close",
        json!({ "sessionId": sid }),
        Duration::from_secs(10),
    )
    .await;
}

/// 按扁平模型 id 拆出「基础模型 + 思考档」。
fn split_model(model: &str) -> (String, Option<&'static str>) {
    let model = model.rsplit('/').next().unwrap_or(model).trim();
    for level in THOUGHT_LEVELS {
        let suffix = format!("-{level}");
        if let Some(base) = model.strip_suffix(&suffix) {
            if !base.is_empty() {
                return (base.to_string(), Some(level));
            }
        }
    }
    (model.to_string(), None)
}

/// 设置会话的模型与思考档；`set_config_option` 不被接受时退回旧的 `set_model`。
async fn configure(inner: &Arc<Inner>, sid: &str, base: &str, level: Option<&str>) {
    let model_ok = set_config(inner, sid, "model", base).await;
    if !model_ok {
        let _ = request(
            inner,
            "session/set_model",
            json!({ "sessionId": sid, "modelId": base }),
            HANDSHAKE_TIMEOUT,
        )
        .await;
    }
    if let Some(level) = level {
        let _ = set_config(inner, sid, "thought_level", level).await;
    }
}

async fn set_config(inner: &Arc<Inner>, sid: &str, config_id: &str, value: &str) -> bool {
    request(
        inner,
        "session/set_config_option",
        json!({ "sessionId": sid, "configId": config_id, "value": value }),
        HANDSHAKE_TIMEOUT,
    )
    .await
    .is_ok()
}

/// 把 Chat 消息拼成一段纯文本提示词（agy 侧没有 Chat 角色结构）。
fn build_prompt(chat: &Value) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut images = 0usize;
    if let Some(items) = chat.get("messages").and_then(Value::as_array) {
        for item in items {
            let role = item.get("role").and_then(Value::as_str).unwrap_or("user");
            let (text, imgs) = message_text(item.get("content"));
            images += imgs;
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            let label = match role {
                "system" | "developer" => "系统指令",
                "assistant" => "助手",
                "tool" => "工具结果",
                _ => "用户",
            };
            parts.push(format!("【{label}】\n{text}"));
        }
    }
    if images > 0 {
        parts.push(format!(
            "（本次附带 {images} 张图片，当前 Antigravity 桥接只转发文本，图片未传给模型。）"
        ));
    }
    if parts.is_empty() {
        return "你好".to_string();
    }
    parts.join("\n\n")
}

/// 单条消息取文本；返回（文本, 图片数量）。
fn message_text(content: Option<&Value>) -> (String, usize) {
    match content {
        Some(Value::String(text)) => (text.clone(), 0),
        Some(Value::Array(items)) => {
            let mut text = String::new();
            let mut images = 0usize;
            for item in items {
                match item.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if let Some(chunk) = item.get("text").and_then(Value::as_str) {
                            if !text.is_empty() {
                                text.push('\n');
                            }
                            text.push_str(chunk);
                        }
                    }
                    Some("image_url") | Some("image") | Some("input_image") => images += 1,
                    _ => {}
                }
            }
            (text, images)
        }
        _ => (String::new(), 0),
    }
}

/// 从 `session/update` 里抽正文增量。
fn chunk_text(update: &Value) -> Option<String> {
    if update.get("sessionUpdate").and_then(Value::as_str) != Some("agent_message_chunk") {
        return None;
    }
    let content = update.get("content")?;
    match content {
        Value::String(text) => (!text.is_empty()).then(|| text.clone()),
        Value::Object(_) => content
            .get("text")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_string),
        Value::Array(items) => {
            let mut out = String::new();
            for item in items {
                if let Some(text) = item.get("text").and_then(Value::as_str) {
                    out.push_str(text);
                }
            }
            (!out.is_empty()).then_some(out)
        }
        _ => None,
    }
}

/// 工具权限请求：优先选 reject 类选项，实在没有就回 cancelled。
fn reject_reply(value: &Value, id: &Value) -> String {
    let options = value
        .pointer("/params/options")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let chosen = options
        .iter()
        .filter_map(|item| item.get("optionId").and_then(Value::as_str))
        .find(|option| option.to_ascii_lowercase().contains("reject"))
        .map(str::to_string)
        .or_else(|| {
            options
                .first()
                .and_then(|item| item.get("optionId"))
                .and_then(Value::as_str)
                .map(str::to_string)
        });
    let result = match chosen {
        Some(option) => json!({ "outcome": { "outcome": "selected", "optionId": option } }),
        None => json!({ "outcome": { "outcome": "cancelled" } }),
    };
    json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string()
}

/// ACP usage（inputTokens / cachedReadTokens / outputTokens / thoughtTokens …）折算成 OpenAI 口径。
///
/// ACP 的 `inputTokens` 不含缓存命中部分，`totalTokens = cachedRead + input + output`
/// （真机样本：16384 + 2835 + 25 = 19244）。OpenAI 的 `prompt_tokens` 含缓存命中，所以这里要加回来，
/// 否则走网关的计费会少算掉八成输入。
fn openai_usage(usage: &Value) -> Option<Value> {
    let input = usage.get("inputTokens").and_then(Value::as_i64)?;
    let cached = usage
        .get("cachedReadTokens")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let output = usage.get("outputTokens").and_then(Value::as_i64).unwrap_or(0);
    let prompt = input + cached;
    let mut mapped = json!({
        "prompt_tokens": prompt,
        "completion_tokens": output,
        "total_tokens": prompt + output
    });
    if cached > 0 {
        mapped["prompt_tokens_details"] = json!({ "cached_tokens": cached });
    }
    Some(mapped)
}

/// 开启一轮提问：注册会话增量通道，并起一个任务等最终回包。
async fn prompt_stream(
    inner: &Arc<Inner>,
    sid: &str,
    prompt: String,
) -> mpsc::Receiver<Event> {
    let (tx, rx) = mpsc::channel::<Event>(256);
    inner.sessions.lock().await.insert(sid.to_string(), tx.clone());
    let worker = inner.clone();
    let session = sid.to_string();
    tokio::spawn(async move {
        let result = request(
            &worker,
            "session/prompt",
            json!({
                "sessionId": session,
                "prompt": [{ "type": "text", "text": prompt }]
            }),
            PROMPT_TIMEOUT,
        )
        .await;
        worker.sessions.lock().await.remove(&session);
        let event = match result {
            Ok(value) => Event::Final {
                usage: value.get("usage").cloned(),
                stop: value
                    .get("stopReason")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            },
            Err(reason) => Event::Failed(reason),
        };
        let _ = tx.send(event).await;
        close_session(&worker, &session).await;
    });
    rx
}

/// 连接可用性判定：连接行必须是 antigravity，并且本机能找到 agy。
pub(crate) fn bound(conn: &rusqlite::Connection, id: &str) -> Result<(), String> {
    let platform: Option<String> = conn
        .query_row(
            "SELECT platform FROM connections WHERE id = ?1",
            [id],
            |row| row.get(0),
        )
        .ok();
    match platform.as_deref() {
        Some("antigravity") => {}
        Some(other) => return Err(format!("这条连接属于 {other}，不是 Antigravity")),
        None => return Err("连接不存在，请刷新后重试".into()),
    }
    agy_path().ok_or_else(|| {
        "未找到 Antigravity 命令行工具 agy，请先安装 Antigravity 桌面端或命令行".to_string()
    })?;
    Ok(())
}

/// 模型目录：直接问 agy（`session/new` 返回的 `availableModels`）。
pub(crate) async fn models(_deps: &Arc<ProxyDeps>, _connection_id: &str) -> Result<Vec<String>, String> {
    let inner = bridge().await?;
    let (sid, list) = new_session(&inner).await?;
    close_session(&inner, &sid).await;
    if list.is_empty() {
        return Err("Antigravity 没有返回可用模型，请确认 agy 已登录".into());
    }
    Ok(list)
}

pub(crate) async fn forward(
    _deps: Arc<ProxyDeps>,
    _entry: &PoolEntry,
    _protocol: CallerProtocol,
    body: Bytes,
) -> Response {
    let chat: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(_) => return error_response(StatusCode::BAD_REQUEST, "请求格式无效"),
    };
    let requested = chat
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or(DEFAULT_MODEL);
    let (base, level) = split_model(requested);
    let streaming = chat.get("stream").and_then(Value::as_bool).unwrap_or(false);
    let prompt = build_prompt(&chat);
    let model = requested.to_string();

    let inner = match bridge().await {
        Ok(inner) => inner,
        Err(reason) => return error_response(StatusCode::BAD_GATEWAY, &reason),
    };
    let (sid, _) = match new_session(&inner).await {
        Ok(pair) => pair,
        Err(reason) => return error_response(StatusCode::BAD_GATEWAY, &reason),
    };
    configure(&inner, &sid, &base, level).await;
    let rx = prompt_stream(&inner, &sid, prompt).await;

    let created = chrono::Utc::now().timestamp();
    let id = format!("chatcmpl-agy-{}", created);
    if streaming {
        return sse_response(id, created, model, rx);
    }
    collect_response(&inner, sid, id, created, model, rx).await
}

fn sse_response(
    id: String,
    created: i64,
    model: String,
    rx: mpsc::Receiver<Event>,
) -> Response {
    let stream = futures_util::stream::unfold(
        (rx, false),
        move |(mut rx, done)| {
            let id = id.clone();
            let model = model.clone();
            async move {
                if done {
                    return None;
                }
                match rx.recv().await {
                    Some(Event::Text(text)) => {
                        let frame = delta_frame(&id, created, &model, &text);
                        Some((Ok::<_, std::io::Error>(Bytes::from(frame)), (rx, false)))
                    }
                    Some(Event::Final { usage, stop }) => {
                        let mut out = finish_frame(&id, created, &model, finish_reason(stop.as_deref()));
                        if let Some(usage) = usage.as_ref().and_then(openai_usage) {
                            out.push_str(&usage_frame(usage));
                        }
                        out.push_str("data: [DONE]\n\n");
                        Some((Ok(Bytes::from(out)), (rx, true)))
                    }
                    Some(Event::Failed(reason)) => {
                        let mut out = error_frame(&reason);
                        out.push_str("data: [DONE]\n\n");
                        Some((Ok(Bytes::from(out)), (rx, true)))
                    }
                    None => None,
                }
            }
        },
    );
    Response::builder()
        .status(StatusCode::OK)
        .header("content-type", "text/event-stream; charset=utf-8")
        .header("cache-control", "no-cache")
        .body(Body::from_stream(stream))
        .unwrap_or_else(|error| {
            error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("构造 Antigravity 响应失败：{error}"),
            )
        })
}

async fn collect_response(
    inner: &Arc<Inner>,
    sid: String,
    id: String,
    created: i64,
    model: String,
    mut rx: mpsc::Receiver<Event>,
) -> Response {
    let mut text = String::new();
    let mut usage = None;
    let mut reason = "stop";
    while let Some(event) = rx.recv().await {
        match event {
            Event::Text(chunk) => text.push_str(&chunk),
            Event::Final { usage: u, stop } => {
                usage = u;
                reason = finish_reason(stop.as_deref());
                break;
            }
            Event::Failed(reason) => {
                close_session(inner, &sid).await;
                return error_response(StatusCode::BAD_GATEWAY, &reason);
            }
        }
    }
    close_session(inner, &sid).await;
    let mut payload = json!({
        "id": id,
        "object": "chat.completion",
        "created": created,
        "model": model,
        "choices": [{
            "index": 0,
            "message": { "role": "assistant", "content": text },
            "finish_reason": reason
        }]
    });
    if let Some(usage) = usage.as_ref().and_then(openai_usage) {
        payload["usage"] = usage;
    }
    Response::builder()
        .status(StatusCode::OK)
        .header("content-type", "application/json")
        .body(Body::from(payload.to_string()))
        .unwrap_or_else(|_| error_response(StatusCode::INTERNAL_SERVER_ERROR, "构造响应失败"))
}

fn delta_frame(id: &str, created: i64, model: &str, text: &str) -> String {
    let chunk = json!({
        "id": id,
        "object": "chat.completion.chunk",
        "created": created,
        "model": model,
        "choices": [{ "index": 0, "delta": { "content": text }, "finish_reason": null }]
    });
    format!("data: {chunk}\n\n")
}

fn finish_frame(id: &str, created: i64, model: &str, reason: &str) -> String {
    let chunk = json!({
        "id": id,
        "object": "chat.completion.chunk",
        "created": created,
        "model": model,
        "choices": [{ "index": 0, "delta": {}, "finish_reason": reason }]
    });
    format!("data: {chunk}\n\n")
}

/// ACP 的 stopReason 折成 OpenAI 的 finish_reason。
fn finish_reason(stop: Option<&str>) -> &'static str {
    match stop {
        Some("max_tokens") | Some("max_output_tokens") => "length",
        Some("refusal") => "content_filter",
        _ => "stop",
    }
}

fn usage_frame(usage: Value) -> String {
    let chunk = json!({ "object": "chat.completion.chunk", "choices": [], "usage": usage });
    format!("data: {chunk}\n\n")
}

fn error_frame(reason: &str) -> String {
    let chunk = json!({ "error": { "message": reason, "type": "upstream_error" } });
    format!("data: {chunk}\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_flat_model_id_into_base_and_thought_level() {
        assert_eq!(
            split_model("gemini-4-neon-low"),
            ("gemini-4-neon".to_string(), Some("low"))
        );
        assert_eq!(
            split_model("claude-opus-5-5-xhigh"),
            ("claude-opus-5-5".to_string(), Some("xhigh"))
        );
        assert_eq!(
            split_model("antigravity/gemini-4-neon-high"),
            ("gemini-4-neon".to_string(), Some("high"))
        );
        // 以 -neon 结尾但不是思考档，必须原样保留
        assert_eq!(
            split_model("gemini-pro-orchestrator-neon"),
            ("gemini-pro-orchestrator-neon".to_string(), None)
        );
    }

    #[test]
    fn folds_chat_messages_into_one_prompt() {
        let chat = json!({
            "messages": [
                { "role": "system", "content": "你只回答一句话" },
                { "role": "user", "content": [{ "type": "text", "text": "你好" },
                    { "type": "image_url", "image_url": { "url": "data:image/png;base64,AA" } }] }
            ]
        });
        let prompt = build_prompt(&chat);
        assert!(prompt.contains("【系统指令】\n你只回答一句话"));
        assert!(prompt.contains("【用户】\n你好"));
        assert!(prompt.contains("1 张图片"));
    }

    #[test]
    fn rejects_permission_with_reject_option() {
        let value = json!({
            "params": { "options": [
                { "optionId": "allow_once" },
                { "optionId": "reject_once" }
            ] }
        });
        let reply = reject_reply(&value, &json!(7));
        assert!(reply.contains("reject_once"));
        assert!(reply.contains("\"id\":7"));
    }

    #[test]
    fn picks_only_agent_message_chunks() {
        assert_eq!(
            chunk_text(&json!({
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": "好" }
            })),
            Some("好".to_string())
        );
        assert_eq!(
            chunk_text(&json!({ "sessionUpdate": "usage_update", "used": 1 })),
            None
        );
    }

    #[test]
    fn maps_acp_usage_to_openai_shape() {
        let usage = json!({ "inputTokens": 19310, "outputTokens": 24, "thoughtTokens": 22 });
        let mapped = openai_usage(&usage).unwrap();
        assert_eq!(mapped["prompt_tokens"], 19310);
        assert_eq!(mapped["completion_tokens"], 24);
        assert_eq!(mapped["total_tokens"], 19334);
        assert!(mapped.get("prompt_tokens_details").is_none());

        // 真机带缓存的样本：inputTokens 不含缓存，total = cachedRead + input + output
        let cached = json!({
            "inputTokens": 2835,
            "cachedReadTokens": 16384,
            "outputTokens": 25,
            "totalTokens": 19244
        });
        let mapped = openai_usage(&cached).unwrap();
        assert_eq!(mapped["prompt_tokens"], 19219);
        assert_eq!(mapped["total_tokens"], 19244);
        assert_eq!(mapped["prompt_tokens_details"]["cached_tokens"], 16384);
    }

    #[tokio::test]
    async fn sse_frames_carry_delta_usage_done() {
        let (tx, rx) = mpsc::channel::<Event>(8);
        tx.send(Event::Text("你".into())).await.unwrap();
        tx.send(Event::Text("好".into())).await.unwrap();
        tx.send(Event::Final {
            usage: Some(json!({ "inputTokens": 10, "outputTokens": 2 })),
            stop: Some("end_turn".into()),
        })
        .await
        .unwrap();
        drop(tx);
        let response = sse_response("chatcmpl-t".into(), 1, "gemini-4-neon-low".into(), rx);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(body.starts_with("data: "));
        assert!(body.contains("\"content\":\"你\""));
        assert!(body.contains("\"content\":\"好\""));
        assert!(body.contains("\"finish_reason\":\"stop\""));
        assert!(body.contains("\"prompt_tokens\":10"));
        assert!(body.ends_with("data: [DONE]\n\n"));
    }

    /// 真机联通：需要本机 agy 已登录，会真的消耗一次 Antigravity 额度（约 19k 输入 token）。
    /// 显式运行：`cargo test --lib antigravity::tests::live_acp_roundtrip -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "真机联通测试，会消耗 Antigravity 额度，按需 --ignored 执行"]
    async fn live_acp_roundtrip() {
        assert!(agy_path().is_some(), "本机没找到 agy，先安装 Antigravity");
        let inner = bridge().await.expect("握手失败");
        let (sid, list) = new_session(&inner).await.expect("开新会话失败");
        assert!(!list.is_empty(), "没有可用模型");
        let (base, level) = split_model("gemini-4-neon-low");
        configure(&inner, &sid, &base, level).await;
        let mut rx = prompt_stream(&inner, &sid, "只回复两个字：收到".into()).await;
        let mut text = String::new();
        let mut usage = None;
        while let Some(event) = rx.recv().await {
            match event {
                Event::Text(chunk) => text.push_str(&chunk),
                Event::Final { usage: u, .. } => {
                    usage = u;
                    break;
                }
                Event::Failed(reason) => panic!("对话失败：{reason}"),
            }
        }
        assert!(!text.trim().is_empty(), "没有收到任何正文");
        println!("agy 回复：{text}");
        if let Some(usage) = usage {
            println!("ACP usage：{usage}");
        }
    }
}
