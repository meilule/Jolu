use std::collections::{BTreeMap, HashMap};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};

use super::format::is_valid_var_name;
use super::types::{McpServerRecord, McpToolInfo};

const PROTOCOL_VERSION: &str = "2024-11-05";

pub fn resolve_env_template(raw: &str) -> Result<String, String> {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(pos) = rest.find("${") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 2..];
        if let Some(end) = after.find('}') {
            let var = &after[..end];
            if is_valid_var_name(var) {
                let val = std::env::var(var)
                    .map_err(|_| format!("环境变量 {var} 未在系统中设置，无法连接该 MCP"))?;
                out.push_str(&val);
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push_str("${");
        rest = after;
    }
    out.push_str(rest);
    Ok(out)
}

pub fn resolve_string_map(map: &BTreeMap<String, String>) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    for (k, v) in map {
        out.insert(k.clone(), resolve_env_template(v)?);
    }
    Ok(out)
}

pub fn parse_tools_result(result: &Value) -> Vec<McpToolInfo> {
    let Some(items) = result.get("tools").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let name = item.get("name").and_then(Value::as_str)?.trim().to_string();
            if name.is_empty() {
                return None;
            }
            let description = item
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let input_schema = item.get("inputSchema").cloned();
            Some(McpToolInfo {
                name,
                description,
                input_schema,
            })
        })
        .collect()
}

pub struct StdioClient {
    pub config_hash: String,
    pub pid: Option<u32>,
    child: tokio::sync::Mutex<Child>,
    stdin: tokio::sync::Mutex<ChildStdin>,
    pending: Arc<Mutex<HashMap<u64, tokio::sync::oneshot::Sender<Result<Value, String>>>>>,
    next_id: AtomicU64,
    alive: Arc<AtomicBool>,
    last_stderr: Arc<Mutex<String>>,
    reader_task: tokio::task::JoinHandle<()>,
}

fn stdio_exit_error(last_stderr: &Arc<Mutex<String>>) -> String {
    let detail = last_stderr
        .lock()
        .ok()
        .map(|g| g.clone())
        .filter(|s| !s.is_empty());
    match detail {
        Some(stderr) => format!("MCP 进程已提前退出：{stderr}"),
        None => "MCP 进程已提前退出（未返回响应）".into(),
    }
}

fn drain_pending(
    pending: &Arc<Mutex<HashMap<u64, tokio::sync::oneshot::Sender<Result<Value, String>>>>>,
    reason: &str,
) {
    let waiters: Vec<_> = match pending.lock() {
        Ok(mut map) => map.drain().map(|(_, tx)| tx).collect(),
        Err(p) => p.into_inner().drain().map(|(_, tx)| tx).collect(),
    };
    for tx in waiters {
        let _ = tx.send(Err(reason.to_string()));
    }
}

impl StdioClient {
    pub async fn spawn(
        server: &McpServerRecord,
        config_hash: String,
        init_timeout: Duration,
    ) -> Result<Self, String> {
        let resolved_args: Vec<String> = server
            .args
            .iter()
            .map(|a| resolve_env_template(a))
            .collect::<Result<_, _>>()?;
        let resolved_env = resolve_string_map(&server.env)?;

        let mut cmd = build_stdio_command(&server.command, &resolved_args);
        if !server.cwd.trim().is_empty() {
            cmd.current_dir(server.cwd.trim());
        }
        for (k, v) in resolved_env {
            cmd.env(k, v);
        }
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("启动 MCP 进程「{}」失败：{e}", server.command))?;
        let pid = child.id();
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "无法打开 MCP 子进程 stdin".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "无法打开 MCP 子进程 stdout".to_string())?;
        let last_stderr = Arc::new(Mutex::new(String::new()));
        if let Some(stderr) = child.stderr.take() {
            let sink = Arc::clone(&last_stderr);
            tokio::spawn(async move {
                let mut reader = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        if let Ok(mut guard) = sink.lock() {
                            *guard = trimmed.chars().take(240).collect();
                        }
                    }
                }
            });
        }

        let pending: Arc<Mutex<HashMap<u64, tokio::sync::oneshot::Sender<Result<Value, String>>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let alive = Arc::new(AtomicBool::new(true));
        let reader_pending = Arc::clone(&pending);
        let reader_alive = Arc::clone(&alive);
        let reader_stderr = Arc::clone(&last_stderr);
        let reader_task = tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            loop {
                match lines.next_line().await {
                    Ok(Some(line)) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() || !trimmed.starts_with('{') {
                            continue;
                        }
                        let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
                            continue;
                        };
                        let Some(id) = msg.get("id").and_then(Value::as_u64) else {
                            continue;
                        };
                        let tx = match reader_pending.lock() {
                            Ok(mut map) => map.remove(&id),
                            Err(p) => p.into_inner().remove(&id),
                        };
                        let Some(tx) = tx else {
                            continue;
                        };
                        let res = if let Some(err) = msg.get("error") {
                            let message = err
                                .get("message")
                                .and_then(Value::as_str)
                                .unwrap_or("MCP 返回协议错误");
                            Err(message.to_string())
                        } else {
                            Ok(msg.get("result").cloned().unwrap_or_else(|| json!({})))
                        };
                        let _ = tx.send(res);
                    }
                    Ok(None) => {
                        reader_alive.store(false, Ordering::Release);
                        let reason = stdio_exit_error(&reader_stderr);
                        drain_pending(&reader_pending, &reason);
                        break;
                    }
                    Err(e) => {
                        reader_alive.store(false, Ordering::Release);
                        drain_pending(&reader_pending, &format!("读取 MCP 进程响应失败：{e}"));
                        break;
                    }
                }
            }
        });

        let client = Self {
            config_hash,
            pid,
            child: tokio::sync::Mutex::new(child),
            stdin: tokio::sync::Mutex::new(stdin),
            pending,
            next_id: AtomicU64::new(1),
            alive,
            last_stderr,
            reader_task,
        };
        if let Err(err) = client.initialize(init_timeout).await {
            client.terminate().await;
            return Err(err);
        }
        Ok(client)
    }

    pub fn is_alive(&self) -> bool {
        if !self.alive.load(Ordering::Acquire) {
            return false;
        }
        if let Ok(mut child) = self.child.try_lock() {
            match child.try_wait() {
                Ok(None) => true,
                Ok(Some(_)) => {
                    self.alive.store(false, Ordering::Release);
                    false
                }
                Err(_) => self.alive.load(Ordering::Acquire),
            }
        } else {
            self.alive.load(Ordering::Acquire)
        }
    }

    async fn initialize(&self, timeout: Duration) -> Result<(), String> {
        let params = json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": {
                "name": "jolu-mcp-hub",
                "version": env!("CARGO_PKG_VERSION"),
            }
        });
        let _ = self.request("initialize", params, timeout).await?;
        let note = json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        });
        self.write_json_line(&note).await?;
        Ok(())
    }

    pub async fn list_tools(&self, timeout: Duration) -> Result<Vec<McpToolInfo>, String> {
        let result = self.request("tools/list", json!({}), timeout).await?;
        Ok(parse_tools_result(&result))
    }

    pub async fn call_tool(
        &self,
        tool_name: &str,
        arguments: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        let params = json!({
            "name": tool_name,
            "arguments": arguments,
        });
        self.request("tools/call", params, timeout).await
    }

    async fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let (tx, rx) = tokio::sync::oneshot::channel();
        {
            let mut map = self
                .pending
                .lock()
                .map_err(|_| "MCP 请求调度锁已不可用".to_string())?;
            if !self.alive.load(Ordering::Acquire) {
                return Err(stdio_exit_error(&self.last_stderr));
            }
            map.insert(id, tx);
        }
        if let Err(err) = self.write_json_line(&payload).await {
            if let Ok(mut map) = self.pending.lock() {
                map.remove(&id);
            }
            return Err(err);
        }

        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_closed)) => Err(stdio_exit_error(&self.last_stderr)),
            Err(_) => {
                if let Ok(mut map) = self.pending.lock() {
                    map.remove(&id);
                }
                Err(format!("MCP 请求 {method} 超时（{} 秒）", timeout.as_secs()))
            }
        }
    }

    async fn write_json_line(&self, payload: &Value) -> Result<(), String> {
        let mut line = serde_json::to_string(payload).map_err(|e| e.to_string())?;
        line.push('\n');
        let mut stdin = self.stdin.lock().await;
        stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| format!("写入 MCP 进程 stdin 失败：{e}"))?;
        stdin
            .flush()
            .await
            .map_err(|e| format!("刷新 MCP 进程 stdin 失败：{e}"))?;
        Ok(())
    }

    pub async fn terminate(&self) {
        self.alive.store(false, Ordering::Release);
        self.reader_task.abort();
        drain_pending(&self.pending, "MCP 进程已终止");
        if let Some(pid) = self.pid {
            kill_process_tree(pid);
        }
        let _ = self.child.lock().await.kill().await;
    }
}

impl Drop for StdioClient {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
        self.reader_task.abort();
        if let Some(pid) = self.pid {
            kill_process_tree(pid);
        }
    }
}

fn build_stdio_command(program: &str, args: &[String]) -> Command {
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let lower = program.trim().to_ascii_lowercase();
        let needs_cmd = lower.ends_with(".cmd")
            || lower.ends_with(".bat")
            || matches!(lower.as_str(), "npx" | "npm" | "pnpm" | "yarn" | "uvx");
        if needs_cmd {
            let mut cmd = Command::new("cmd.exe");
            cmd.arg("/D").arg("/S").arg("/C").arg(program).args(args);
            cmd.creation_flags(CREATE_NO_WINDOW);
            return cmd;
        }
        let mut cmd = Command::new(program);
        cmd.args(args);
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd
    }
    #[cfg(not(windows))]
    {
        let mut cmd = Command::new(program);
        cmd.args(args);
        cmd
    }
}

pub fn kill_process_tree(pid: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
    }
}

static HTTP_CLIENT: LazyLock<Mutex<Option<(u64, reqwest::Client)>>> =
    LazyLock::new(|| Mutex::new(None));
static HTTP_SESSIONS: LazyLock<Mutex<HashMap<String, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static NEXT_HTTP_RPC_ID: AtomicU64 = AtomicU64::new(2);

const HTTP_SESSION_CACHE_CAP: usize = 256;

fn pooled_http_client() -> Result<reqwest::Client, String> {
    let gen = crate::net::generation();
    let mut guard = match HTTP_CLIENT.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    if let Some((cached_gen, client)) = guard.as_ref() {
        if *cached_gen == gen {
            return Ok(client.clone());
        }
    }
    let client = crate::net::async_builder()
        .connect_timeout(Duration::from_secs(15))
        .pool_idle_timeout(Duration::from_secs(90))
        .pool_max_idle_per_host(16)
        .tcp_nodelay(true)
        .build()
        .map_err(|e| format!("初始化 HTTP 客户端失败：{e}"))?;
    *guard = Some((gen, client.clone()));
    Ok(client)
}

fn remote_session_key(url: &str, headers: &BTreeMap<String, String>) -> String {
    let mut hasher = Sha256::new();
    hasher.update(url.as_bytes());
    hasher.update(b"\0");
    for (k, v) in headers {
        hasher.update(k.as_bytes());
        hasher.update(b"=");
        hasher.update(v.as_bytes());
        hasher.update(b"\n");
    }
    let digest = hasher.finalize();
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn cached_remote_session(key: &str) -> Option<String> {
    HTTP_SESSIONS.lock().ok()?.get(key).cloned()
}

fn store_remote_session(key: String, session_id: String) {
    if let Ok(mut guard) = HTTP_SESSIONS.lock() {
        if guard.len() >= HTTP_SESSION_CACHE_CAP && !guard.contains_key(&key) {
            if let Some(first_key) = guard.keys().next().cloned() {
                guard.remove(&first_key);
            }
        }
        guard.insert(key, session_id);
    }
}

fn evict_remote_session_if_matches(key: &str, expected: &str) {
    if let Ok(mut guard) = HTTP_SESSIONS.lock() {
        if guard.get(key).is_some_and(|cur| cur == expected) {
            guard.remove(key);
        }
    }
}

#[derive(Debug)]
enum HttpRpcFailure {
    SessionExpired(String),
    Other(String),
}

impl HttpRpcFailure {
    fn into_string(self) -> String {
        match self {
            Self::SessionExpired(msg) | Self::Other(msg) => msg,
        }
    }
}

async fn http_request_with_session(
    server: &McpServerRecord,
    method: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value, String> {
    let url = resolve_env_template(&server.url)?;
    let headers = resolve_string_map(&server.headers)?;
    let client = pooled_http_client()?;
    let cache_key = remote_session_key(&url, &headers);

    if let Some(cached_sid) = cached_remote_session(&cache_key) {
        let id = NEXT_HTTP_RPC_ID.fetch_add(1, Ordering::Relaxed);
        match http_rpc(&client, &url, &headers, Some(&cached_sid), id, method, params.clone(), timeout).await {
            Ok(val) => return Ok(val),
            Err(HttpRpcFailure::SessionExpired(_)) => {
                evict_remote_session_if_matches(&cache_key, &cached_sid);
                let fresh_sid = http_initialize(&client, &url, &headers, timeout).await?;
                if let Some(ref sid) = fresh_sid {
                    store_remote_session(cache_key, sid.clone());
                }
                let retry_id = NEXT_HTTP_RPC_ID.fetch_add(1, Ordering::Relaxed);
                return http_rpc(
                    &client,
                    &url,
                    &headers,
                    fresh_sid.as_deref(),
                    retry_id,
                    method,
                    params,
                    timeout,
                )
                .await
                .map_err(HttpRpcFailure::into_string);
            }
            Err(HttpRpcFailure::Other(msg)) => return Err(msg),
        }
    }

    let session_id = http_initialize(&client, &url, &headers, timeout).await?;
    if let Some(ref sid) = session_id {
        store_remote_session(cache_key, sid.clone());
    }
    let id = NEXT_HTTP_RPC_ID.fetch_add(1, Ordering::Relaxed);
    http_rpc(&client, &url, &headers, session_id.as_deref(), id, method, params, timeout)
        .await
        .map_err(HttpRpcFailure::into_string)
}

pub async fn http_list_tools(
    server: &McpServerRecord,
    timeout: Duration,
) -> Result<Vec<McpToolInfo>, String> {
    let result = http_request_with_session(server, "tools/list", json!({}), timeout).await?;
    Ok(parse_tools_result(&result))
}

pub async fn http_call_tool(
    server: &McpServerRecord,
    tool_name: &str,
    arguments: Value,
    timeout: Duration,
) -> Result<Value, String> {
    http_request_with_session(
        server,
        "tools/call",
        json!({ "name": tool_name, "arguments": arguments }),
        timeout,
    )
    .await
}

async fn http_initialize(
    client: &reqwest::Client,
    url: &str,
    headers: &BTreeMap<String, String>,
    timeout: Duration,
) -> Result<Option<String>, String> {
    let payload = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": { "name": "jolu-mcp-hub", "version": env!("CARGO_PKG_VERSION") }
        }
    });
    let mut req = client
        .post(url)
        .timeout(timeout)
        .header("Accept", "application/json, text/event-stream")
        .header("Content-Type", "application/json");
    for (k, v) in headers {
        req = req.header(k.as_str(), v.as_str());
    }
    let resp = req
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("连接远程 MCP 失败：{e}"))?;
    let status = resp.status();
    let session_id = resp
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let body = resp.text().await.map_err(|e| format!("读取远程响应失败：{e}"))?;
    if !status.is_success() {
        return Err(format!("远程 MCP 握手失败（HTTP {}）：{}", status.as_u16(), preview_err(&body)));
    }
    let _ = parse_rpc_payload(&body).map_err(HttpRpcFailure::into_string)?;

    // notifications/initialized（忽略 202/204）
    let mut notify = client
        .post(url)
        .timeout(timeout)
        .header("Accept", "application/json, text/event-stream")
        .header("Content-Type", "application/json");
    if let Some(sid) = session_id.as_deref() {
        notify = notify.header("Mcp-Session-Id", sid);
    }
    for (k, v) in headers {
        notify = notify.header(k.as_str(), v.as_str());
    }
    let _ = notify
        .json(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
        .send()
        .await;
    Ok(session_id)
}

fn is_session_expired_message(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("session")
        || lower.contains("not initialized")
        || lower.contains("uninitialized")
        || lower.contains("expired")
}

#[allow(clippy::too_many_arguments)]
async fn http_rpc(
    client: &reqwest::Client,
    url: &str,
    headers: &BTreeMap<String, String>,
    session_id: Option<&str>,
    id: u64,
    method: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value, HttpRpcFailure> {
    let mut req = client
        .post(url)
        .timeout(timeout)
        .header("Accept", "application/json, text/event-stream")
        .header("Content-Type", "application/json");
    if let Some(sid) = session_id {
        req = req.header("Mcp-Session-Id", sid);
    }
    for (k, v) in headers {
        req = req.header(k.as_str(), v.as_str());
    }
    let resp = req
        .json(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
        .send()
        .await
        .map_err(|e| HttpRpcFailure::Other(format!("远程 MCP 调用 {method} 失败：{e}")))?;
    let status = resp.status();
    let body = resp
        .text()
        .await
        .map_err(|e| HttpRpcFailure::Other(format!("读取远程响应失败：{e}")))?;
    if !status.is_success() {
        let msg = format!("远程 MCP 返回 HTTP {}：{}", status.as_u16(), preview_err(&body));
        if session_id.is_some()
            && matches!(status.as_u16(), 400 | 404 | 410)
            && (status.as_u16() == 404 || status.as_u16() == 410 || is_session_expired_message(&body))
        {
            return Err(HttpRpcFailure::SessionExpired(msg));
        }
        return Err(HttpRpcFailure::Other(msg));
    }
    parse_rpc_payload(&body)
}

fn parse_rpc_payload(body: &str) -> Result<Value, HttpRpcFailure> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Ok(json!({}));
    }
    let msg: Value = if trimmed.starts_with('{') {
        serde_json::from_str(trimmed)
            .map_err(|e| HttpRpcFailure::Other(format!("远程 MCP JSON 无效：{e}")))?
    } else {
        let mut found = None;
        for line in trimmed.lines() {
            if let Some(data) = line.strip_prefix("data:").map(str::trim) {
                if data.starts_with('{') {
                    if let Ok(val) = serde_json::from_str::<Value>(data) {
                        if val.get("result").is_some() || val.get("error").is_some() {
                            found = Some(val);
                            break;
                        }
                    }
                }
            }
        }
        found.ok_or_else(|| HttpRpcFailure::Other("远程 MCP 未返回有效的 JSON-RPC 响应".to_string()))?
    };
    if let Some(err) = msg.get("error") {
        let message = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("远程 MCP 返回协议错误");
        if is_session_expired_message(message) {
            return Err(HttpRpcFailure::SessionExpired(message.to_string()));
        }
        return Err(HttpRpcFailure::Other(message.to_string()));
    }
    Ok(msg.get("result").cloned().unwrap_or_else(|| json!({})))
}

fn preview_err(body: &str) -> String {
    let flat: String = body.split_whitespace().collect::<Vec<_>>().join(" ");
    flat.chars().take(160).collect()
}
