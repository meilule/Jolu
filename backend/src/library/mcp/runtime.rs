use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::client::{http_call_tool, http_list_tools, StdioClient};
use super::format::hub_tool_name;
use super::types::{McpProcessStatus, McpServerRecord, McpToolInfo, McpTransport};

pub const LIST_TIMEOUT: Duration = Duration::from_secs(40);
pub const CALL_TIMEOUT: Duration = Duration::from_secs(50);
pub const IDLE_TTL: Duration = Duration::from_secs(600);

struct ManagedStdio {
    client: StdioClient,
    config_hash: String,
    last_used: Mutex<Instant>,
}

/// 汇聚出去的一个工具：对外名 `<server>__<tool>`，以及按需发现查找时要用的原始信息。
#[derive(Debug, Clone)]
pub struct HubTool {
    pub server: String,
    pub tool: String,
    pub exposed: String,
    pub description: String,
    pub input_schema: Value,
}

impl HubTool {
    pub fn to_json(&self) -> Value {
        json!({
            "name": self.exposed,
            "description": self.description,
            "inputSchema": self.input_schema,
        })
    }
}

#[derive(Debug, Clone)]
pub struct RuntimeStats {
    pub transport: McpTransport,
    pub running: bool,
    pub pid: Option<u32>,
    pub tools: Vec<McpToolInfo>,
    pub calls_today: u64,
    pub calls_day: String,
    pub last_used_ms: Option<i64>,
    pub last_error: Option<String>,
}

pub struct McpRuntime {
    procs: tokio::sync::Mutex<HashMap<String, Arc<ManagedStdio>>>,
    start_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    stats: Mutex<HashMap<String, RuntimeStats>>,
    reaper_started: std::sync::atomic::AtomicBool,
    idle_ttl: Duration,
}

static GLOBAL_RUNTIME: OnceLock<Arc<McpRuntime>> = OnceLock::new();

pub fn global_runtime() -> Arc<McpRuntime> {
    Arc::clone(GLOBAL_RUNTIME.get_or_init(|| Arc::new(McpRuntime::new(IDLE_TTL))))
}

impl McpRuntime {
    pub fn new(idle_ttl: Duration) -> Self {
        Self {
            procs: tokio::sync::Mutex::new(HashMap::new()),
            start_locks: Mutex::new(HashMap::new()),
            stats: Mutex::new(HashMap::new()),
            reaper_started: std::sync::atomic::AtomicBool::new(false),
            idle_ttl,
        }
    }

    fn ensure_reaper(self: &Arc<Self>) {
        if self
            .reaper_started
            .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            return;
        }
        let runtime = Arc::clone(self);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(60));
            interval.tick().await;
            loop {
                interval.tick().await;
                runtime.reap_idle().await;
            }
        });
    }

    pub async fn reap_idle(&self) {
        let mut expired = Vec::new();
        {
            let mut map = self.procs.lock().await;
            let now = Instant::now();
            let keys: Vec<String> = map
                .iter()
                .filter_map(|(name, proc)| {
                    let idle = proc
                        .last_used
                        .lock()
                        .ok()
                        .map(|t| now.duration_since(*t) >= self.idle_ttl)
                        .unwrap_or(false);
                    idle.then(|| name.clone())
                })
                .collect();
            for key in keys {
                if let Some(proc) = map.remove(&key) {
                    expired.push((key, proc));
                }
            }
        }
        for (name, proc) in expired {
            proc.client.terminate().await;
            self.mark_stopped(&name);
        }
    }

    pub async fn probe_server(
        self: &Arc<Self>,
        server: &McpServerRecord,
    ) -> Result<Vec<McpToolInfo>, String> {
        let res = match server.transport {
            McpTransport::Stdio => {
                let proc = self.acquire_stdio(server).await?;
                let tools = proc.client.list_tools(LIST_TIMEOUT).await;
                touch_last_used(&proc);
                if tools.is_err() && !proc.client.is_alive() {
                    self.drop_proc_if_same(&server.name, &proc).await;
                }
                tools
            }
            McpTransport::Http | McpTransport::Sse => http_list_tools(server, LIST_TIMEOUT).await,
        };

        match &res {
            Ok(tools) => self.record_probe_ok(server, tools),
            Err(err) => self.record_error(server, err),
        }
        res
    }

    /// 汇聚给调用方的全部工具（已去掉屏蔽项；局域网远端看不到本机命令型 server）。
    /// 各服务并行探测，同时保留确定性的原始输出顺序。
    pub async fn hub_catalog(
        self: &Arc<Self>,
        servers: &[McpServerRecord],
        remote_caller: bool,
    ) -> Vec<HubTool> {
        let eligible: Vec<&McpServerRecord> = servers
            .iter()
            .filter(|s| !(remote_caller && s.transport == McpTransport::Stdio))
            .collect();
        let results = futures_util::future::join_all(
            eligible.iter().map(|s| self.probe_or_cached_tools(s)),
        )
        .await;
        let mut out = Vec::new();
        for (server, res) in eligible.into_iter().zip(results) {
            let Ok(tools) = res else {
                continue;
            };
            for tool in tools {
                if server.disabled_tools.iter().any(|d| d == &tool.name) {
                    continue;
                }
                let description = if tool.description.is_empty() {
                    format!("[{}] {}", server.name, tool.name)
                } else {
                    format!("[{}] {}", server.name, tool.description)
                };
                out.push(HubTool {
                    server: server.name.clone(),
                    exposed: hub_tool_name(&server.name, &tool.name),
                    tool: tool.name,
                    description,
                    input_schema: tool
                        .input_schema
                        .unwrap_or_else(|| json!({ "type": "object", "properties": {} })),
                });
            }
        }
        out
    }

    /// 不探测、不拉起进程：按内存里最近一次的工具清单（没有就用库里的缓存）数这个 server
    /// 汇聚出去的工具，供界面估算每个 Agent 拿到多少工具。
    pub fn known_tool_count(&self, server: &McpServerRecord) -> usize {
        let live = self
            .stats
            .lock()
            .ok()
            .and_then(|m| m.get(&server.name).map(|s| s.tools.clone()))
            .unwrap_or_default();
        let list = if live.is_empty() { &server.cached_tools } else { &live };
        list.iter()
            .filter(|t| !server.disabled_tools.contains(&t.name))
            .count()
    }

    pub async fn hub_call_tool(
        self: &Arc<Self>,
        servers: &[McpServerRecord],
        remote_caller: bool,
        exposed_name: &str,
        arguments: Value,
    ) -> Result<Value, String> {
        let Some((server, orig_tool)) = self.resolve_exposed_tool(servers, exposed_name).await else {
            return Err(format!("未找到 MCP 工具「{exposed_name}」或该工具未授权给当前 Agent"));
        };
        if remote_caller && server.transport == McpTransport::Stdio {
            return Err("局域网远端调用方仅允许调用远程 HTTP MCP，禁止调用本机命令型 MCP".into());
        }
        if server.disabled_tools.iter().any(|d| d == &orig_tool) {
            return Err(format!("子工具「{orig_tool}」已被 Jolu 屏蔽"));
        }

        let res = match server.transport {
            McpTransport::Stdio => {
                let proc = self.acquire_stdio(&server).await?;
                let call = proc.client.call_tool(&orig_tool, arguments, CALL_TIMEOUT).await;
                touch_last_used(&proc);
                if call.is_err() && !proc.client.is_alive() {
                    self.drop_proc_if_same(&server.name, &proc).await;
                }
                call
            }
            McpTransport::Http | McpTransport::Sse => {
                http_call_tool(&server, &orig_tool, arguments, CALL_TIMEOUT).await
            }
        };

        match &res {
            Ok(_) => self.record_call_ok(&server),
            Err(err) => self.record_error(&server, err),
        }
        res
    }

    pub async fn restart_server(&self, name: &str) {
        self.drop_proc(name).await;
    }

    pub async fn stop_all(&self) {
        let all: Vec<(String, Arc<ManagedStdio>)> = {
            let mut map = self.procs.lock().await;
            map.drain().collect()
        };
        for (name, proc) in all {
            proc.client.terminate().await;
            self.mark_stopped(&name);
        }
    }

    pub fn snapshot(&self, servers: &[McpServerRecord]) -> Vec<McpProcessStatus> {
        let guard = self.stats.lock().ok();
        let today = today_key();
        servers
            .iter()
            .filter(|s| s.enabled && s.hub_mode == "auto")
            .map(|s| {
                let st = guard.as_ref().and_then(|m| m.get(&s.name));
                let calls = st
                    .filter(|item| item.calls_day == today)
                    .map(|item| item.calls_today)
                    .unwrap_or(0);
                let tool_count = st
                    .map(|item| item.tools.len())
                    .filter(|&n| n > 0)
                    .unwrap_or(s.cached_tools.len());
                McpProcessStatus {
                    server: s.name.clone(),
                    transport: s.transport,
                    running: st.is_some_and(|item| item.running),
                    pid: st.and_then(|item| item.pid),
                    tool_count,
                    calls_today: calls,
                    last_used_ms: st.and_then(|item| item.last_used_ms),
                    last_error: st.and_then(|item| item.last_error.clone()),
                }
            })
            .collect()
    }

    pub fn server_stats(&self, name: &str) -> Option<(bool, u64, Option<String>)> {
        let guard = self.stats.lock().ok()?;
        let st = guard.get(name)?;
        let calls = if st.calls_day == today_key() { st.calls_today } else { 0 };
        Some((st.running, calls, st.last_error.clone()))
    }

    async fn probe_or_cached_tools(
        self: &Arc<Self>,
        server: &McpServerRecord,
    ) -> Result<Vec<McpToolInfo>, String> {
        if let Ok(guard) = self.stats.lock() {
            if let Some(st) = guard.get(&server.name) {
                if !st.tools.is_empty() && st.last_error.is_none() {
                    if server.transport != McpTransport::Stdio || st.running {
                        return Ok(st.tools.clone());
                    }
                }
            }
        }
        self.probe_server(server).await
    }

    async fn resolve_exposed_tool(
        self: &Arc<Self>,
        servers: &[McpServerRecord],
        exposed_name: &str,
    ) -> Option<(McpServerRecord, String)> {
        // 1. 先检查内存缓存与数据库缓存
        for server in servers {
            let cached_live = self
                .stats
                .lock()
                .ok()
                .and_then(|m| m.get(&server.name).map(|s| s.tools.clone()))
                .unwrap_or_default();
            for tool in cached_live.iter().chain(server.cached_tools.iter()) {
                if hub_tool_name(&server.name, &tool.name) == exposed_name {
                    return Some((server.clone(), tool.name.clone()));
                }
            }
        }
        // 2. 缓存未命中时按前缀尝试实时探测对应 server
        for server in servers {
            let prefix = format!("{}_", server.name.replace('.', "_"));
            if !exposed_name.starts_with(&prefix) && !exposed_name.starts_with(&server.name) {
                continue;
            }
            if let Ok(tools) = self.probe_server(server).await {
                for tool in tools {
                    if hub_tool_name(&server.name, &tool.name) == exposed_name {
                        return Some((server.clone(), tool.name));
                    }
                }
            }
        }
        None
    }

    fn start_lock_for(&self, name: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut guard = match self.start_locks.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        Arc::clone(
            guard
                .entry(name.to_string())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
        )
    }

    async fn acquire_stdio(
        self: &Arc<Self>,
        server: &McpServerRecord,
    ) -> Result<Arc<ManagedStdio>, String> {
        self.ensure_reaper();
        let wanted_hash = server_runtime_hash(server);
        if let Some(proc) = self.procs.lock().await.get(&server.name).cloned() {
            if proc.config_hash == wanted_hash && proc.client.is_alive() {
                touch_last_used(&proc);
                return Ok(proc);
            }
        }

        // 单飞启动守卫：同名 stdio 并发冷启动合并为唯一一次 spawn。
        let start_lock = self.start_lock_for(&server.name);
        let _guard = start_lock.lock().await;

        if let Some(proc) = self.procs.lock().await.get(&server.name).cloned() {
            if proc.config_hash == wanted_hash && proc.client.is_alive() {
                touch_last_used(&proc);
                return Ok(proc);
            }
            self.drop_proc_if_same(&server.name, &proc).await;
        }

        let client = StdioClient::spawn(server, wanted_hash.clone(), LIST_TIMEOUT).await?;
        let pid = client.pid;
        let managed = Arc::new(ManagedStdio {
            client,
            config_hash: wanted_hash,
            last_used: Mutex::new(Instant::now()),
        });
        {
            let mut map = self.procs.lock().await;
            map.insert(server.name.clone(), Arc::clone(&managed));
        }
        if let Ok(mut stats) = self.stats.lock() {
            let entry = stats.entry(server.name.clone()).or_insert_with(|| empty_stats(server.transport));
            entry.running = true;
            entry.pid = pid;
            entry.last_used_ms = Some(chrono::Utc::now().timestamp_millis());
            entry.last_error = None;
        }
        Ok(managed)
    }

    async fn drop_proc_if_same(&self, name: &str, target: &Arc<ManagedStdio>) {
        let removed = {
            let mut map = self.procs.lock().await;
            if map.get(name).is_some_and(|cur| Arc::ptr_eq(cur, target)) {
                map.remove(name)
            } else {
                None
            }
        };
        if let Some(proc) = removed {
            proc.client.terminate().await;
            self.mark_stopped(name);
        }
    }

    async fn drop_proc(&self, name: &str) {
        let removed = {
            let mut map = self.procs.lock().await;
            map.remove(name)
        };
        if let Some(proc) = removed {
            proc.client.terminate().await;
        }
        self.mark_stopped(name);
    }

    fn mark_stopped(&self, name: &str) {
        if let Ok(mut stats) = self.stats.lock() {
            if let Some(st) = stats.get_mut(name) {
                st.running = false;
                st.pid = None;
            }
        }
    }

    fn record_probe_ok(&self, server: &McpServerRecord, tools: &[McpToolInfo]) {
        if let Ok(mut stats) = self.stats.lock() {
            let entry = stats
                .entry(server.name.clone())
                .or_insert_with(|| empty_stats(server.transport));
            entry.transport = server.transport;
            entry.tools = tools.to_vec();
            entry.last_used_ms = Some(chrono::Utc::now().timestamp_millis());
            entry.last_error = None;
            if server.transport != McpTransport::Stdio {
                entry.running = true;
            }
        }
    }

    fn record_call_ok(&self, server: &McpServerRecord) {
        let today = today_key();
        if let Ok(mut stats) = self.stats.lock() {
            let entry = stats
                .entry(server.name.clone())
                .or_insert_with(|| empty_stats(server.transport));
            if entry.calls_day != today {
                entry.calls_day = today;
                entry.calls_today = 0;
            }
            entry.calls_today += 1;
            entry.last_used_ms = Some(chrono::Utc::now().timestamp_millis());
            entry.last_error = None;
        }
    }

    fn record_error(&self, server: &McpServerRecord, err: &str) {
        if let Ok(mut stats) = self.stats.lock() {
            let entry = stats
                .entry(server.name.clone())
                .or_insert_with(|| empty_stats(server.transport));
            entry.transport = server.transport;
            entry.last_error = Some(err.to_string());
        }
    }
}

fn empty_stats(transport: McpTransport) -> RuntimeStats {
    RuntimeStats {
        transport,
        running: false,
        pid: None,
        tools: Vec::new(),
        calls_today: 0,
        calls_day: today_key(),
        last_used_ms: None,
        last_error: None,
    }
}

fn touch_last_used(proc: &ManagedStdio) {
    if let Ok(mut t) = proc.last_used.lock() {
        *t = Instant::now();
    }
}

fn today_key() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

fn server_runtime_hash(server: &McpServerRecord) -> String {
    let text = serde_json::json!({
        "transport": server.transport.as_str(),
        "command": server.command,
        "args": server.args,
        "cwd": server.cwd,
        "env": server.env,
        "url": server.url,
        "headers": server.headers,
    })
    .to_string();
    let digest = Sha256::digest(text.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}
