//! 第三期：网关汇聚的按需发现（find_tools / call_tool）。
//!
//! 汇聚给一个 Agent 的工具超过 [`ON_DEMAND_OVER`] 个、而它自己不会按需搜索工具时，
//! `tools/list` 只给两个入口：`find_tools {query, server?}` 按关键词找工具并带回参数格式，
//! `call_tool {name, arguments}` 调用找到的工具。上下文里只放两个工具定义，而不是几十个。
//! 参照 magpie 路由器的 Tools on demand（`hubOnDemandOver = 10`，调查时的固定版本 488e20a）。
//!
//! 自己会按需搜索的 Agent 始终拿完整列表，否则等于让模型多搜一层：
//! - Claude Code：MCP 工具多时自动启用 tool search（`ENABLE_TOOL_SEARCH`）；
//! - Codex：`tool_search`；
//! - Pi：自带 MCP 默认 `codemode`，工具不直接声明，靠 `searchTools()` 找（pi-mono docs/mcp.md）；
//! - Antigravity：默认懒加载，经内置 `call_mcp_tool` 调用（antigravity.google/docs/mcp）。
//!
//! 对外名形如 `<server>__<tool>`，一定带 `__`，所以不会和这两个入口重名。

use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::runtime::HubTool;

pub const ON_DEMAND_OVER: usize = 10;
pub const FIND_TOOLS: &str = "find_tools";
pub const CALL_TOOL: &str = "call_tool";
/// 一次查找最多带回几个工具的完整参数格式
const FIND_LIMIT: usize = 8;
/// 留空查询时最多列出多少个工具名
const LIST_LIMIT: usize = 60;

pub fn native_tool_search(agent: &str) -> bool {
    matches!(agent, "claude-code" | "codex" | "pi" | "antigravity")
}

pub fn applies(agent: &str, tool_count: usize) -> bool {
    !native_tool_search(agent) && tool_count > ON_DEMAND_OVER
}

/// 界面用：all = 完整列表；on_demand = 只给两个入口；native = Agent 自己搜索。
pub fn discovery_mode(agent: &str, tool_count: usize) -> &'static str {
    if native_tool_search(agent) {
        "native"
    } else if tool_count > ON_DEMAND_OVER {
        "on_demand"
    } else {
        "all"
    }
}

fn server_names(catalog: &[HubTool]) -> Vec<String> {
    catalog
        .iter()
        .map(|t| t.server.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// 按需发现时 `tools/list` 返回的两个工具定义。
pub fn entry_tools(catalog: &[HubTool]) -> Vec<Value> {
    let servers = server_names(catalog);
    let shown = if servers.len() > 12 {
        format!("{} 等 {} 个", servers[..12].join("、"), servers.len())
    } else {
        servers.join("、")
    };
    let mut server_prop = json!({ "type": "string", "description": "可选：只在这个 MCP 里查找" });
    if !servers.is_empty() {
        server_prop["enum"] = json!(servers);
    }
    vec![
        json!({
            "name": FIND_TOOLS,
            "description": format!(
                "在 Jolu 汇聚的 {} 个 MCP 工具里按关键词查找（来自 {shown}），返回工具名、说明和参数格式。先用它找到工具，再用 call_tool 调用。",
                catalog.len()
            ),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "要做的事或工具名关键词，例如“查询 issue”“read_file”；留空列出全部工具名",
                    },
                    "server": server_prop,
                },
                "required": ["query"],
            },
        }),
        json!({
            "name": CALL_TOOL,
            "description": "调用 find_tools 找到的工具：name 填它返回的 name，arguments 按该工具的 inputSchema 填写。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "find_tools 返回的工具名，形如 server__tool" },
                    "arguments": { "type": "object", "description": "传给该工具的参数" },
                },
                "required": ["name"],
            },
        }),
    ]
}

fn query_terms(query: &str) -> Vec<String> {
    let lower = query.trim().to_lowercase();
    if lower.is_empty() || lower == "*" {
        return Vec::new();
    }
    let mut terms: Vec<String> = Vec::new();
    for term in lower.split(|c: char| c.is_whitespace() || matches!(c, ',' | '，' | ';' | '；' | '/' | '|')) {
        if !term.is_empty() && !terms.iter().any(|t| t == term) {
            terms.push(term.to_string());
        }
    }
    terms
}

fn score(tool: &HubTool, terms: &[String]) -> usize {
    let name = tool.tool.to_lowercase();
    let exposed = tool.exposed.to_lowercase();
    let spaced = name.replace(['_', '-'], " ");
    let server = tool.server.to_lowercase();
    let desc = tool.description.to_lowercase();
    let schema = tool.input_schema.to_string().to_lowercase();
    terms
        .iter()
        .map(|t| {
            let t = t.as_str();
            let mut s = 0;
            if name == t || exposed == t {
                s += 12;
            } else if name.contains(t) || exposed.contains(t) {
                s += 6;
            } else if spaced.contains(t) {
                s += 4;
            }
            if server.contains(t) {
                s += 3;
            }
            if desc.contains(t) {
                s += 2;
            }
            if schema.contains(t) {
                s += 1;
            }
            s
        })
        .sum()
}

fn text_result(payload: &Value) -> Value {
    json!({ "content": [{ "type": "text", "text": payload.to_string() }] })
}

/// `find_tools` 的结果（MCP CallToolResult，正文是紧凑 JSON）。
pub fn find(catalog: &[HubTool], query: &str, server: Option<&str>) -> Value {
    let server = server.map(str::trim).filter(|s| !s.is_empty());
    let pool: Vec<&HubTool> = catalog
        .iter()
        .filter(|t| server.is_none_or(|s| t.server == s))
        .collect();
    if pool.is_empty() {
        return text_result(&json!({
            "matches": [],
            "servers": server_names(catalog),
            "hint": "没有可用的工具；server 只能填 servers 里的名字，或去掉 server 再查",
        }));
    }
    let terms = query_terms(query);
    if terms.is_empty() {
        let tools: Vec<Value> = pool
            .iter()
            .take(LIST_LIMIT)
            .map(|t| json!({ "name": t.exposed, "description": t.description }))
            .collect();
        return text_result(&json!({
            "total": pool.len(),
            "tools": tools,
            "truncated": pool.len() > LIST_LIMIT,
            "hint": "用关键词再查一次可拿到参数格式（inputSchema），然后用 call_tool 调用",
        }));
    }
    let mut scored: Vec<(usize, &HubTool)> = pool
        .iter()
        .map(|t| (score(t, &terms), *t))
        .filter(|(s, _)| *s > 0)
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.exposed.cmp(&b.1.exposed)));
    if scored.is_empty() {
        let names: Vec<&str> = pool.iter().take(LIST_LIMIT).map(|t| t.exposed.as_str()).collect();
        return text_result(&json!({
            "matches": [],
            "total": pool.len(),
            "available": names,
            "hint": "没有匹配的工具，换个关键词，或把 query 留空查看全部工具",
        }));
    }
    let matches: Vec<Value> = scored
        .iter()
        .take(FIND_LIMIT)
        .map(|(_, t)| {
            json!({
                "name": t.exposed,
                "server": t.server,
                "description": t.description,
                "inputSchema": t.input_schema,
            })
        })
        .collect();
    text_result(&json!({
        "matches": matches,
        "total": pool.len(),
        "hint": "用 call_tool 调用：name 填上面的 name，arguments 按 inputSchema 填写",
    }))
}

/// 拆出 `call_tool` 要转调的工具名与参数。参数写成 JSON 字符串的也接受（有的模型会这样传）。
pub fn unwrap_call(arguments: &Value) -> Result<(String, Value), String> {
    let name = arguments
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .ok_or("call_tool 需要 name：填 find_tools 返回的工具名")?;
    if name == FIND_TOOLS || name == CALL_TOOL {
        return Err("call_tool 只能调用 find_tools 找到的工具".into());
    }
    let inner = match arguments.get("arguments") {
        None | Some(Value::Null) => json!({}),
        Some(value @ Value::Object(_)) => value.clone(),
        Some(Value::String(text)) => serde_json::from_str::<Value>(text)
            .ok()
            .filter(Value::is_object)
            .ok_or("call_tool 的 arguments 必须是对象")?,
        Some(_) => return Err("call_tool 的 arguments 必须是对象".into()),
    };
    Ok((name.to_string(), inner))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(server: &str, name: &str, desc: &str) -> HubTool {
        HubTool {
            server: server.into(),
            tool: name.into(),
            exposed: super::super::format::hub_tool_name(server, name),
            description: format!("[{server}] {desc}"),
            input_schema: json!({ "type": "object", "properties": { "repo": { "type": "string" } } }),
        }
    }

    fn catalog(n: usize) -> Vec<HubTool> {
        let mut list = vec![
            tool("github", "create_issue", "新建 issue"),
            tool("github", "list_pull_requests", "列出 PR"),
            tool("fs", "read_file", "读取文件内容"),
        ];
        for i in list.len()..n {
            list.push(tool("misc", &format!("op_{i}"), "杂项"));
        }
        list
    }

    fn payload(result: &Value) -> Value {
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
    }

    #[test]
    fn only_agents_without_their_own_search_switch_over_the_threshold() {
        assert!(!applies("gemini", ON_DEMAND_OVER), "正好 10 个不切换");
        assert!(applies("gemini", ON_DEMAND_OVER + 1));
        for agent in ["claude-code", "codex", "pi", "antigravity"] {
            assert!(!applies(agent, 99), "{agent} 自己会搜索工具，必须拿完整列表");
            assert_eq!(discovery_mode(agent, 99), "native");
        }
        assert_eq!(discovery_mode("kimi", 3), "all");
        assert_eq!(discovery_mode("kimi", 11), "on_demand");
    }

    #[test]
    fn entry_tools_name_both_entries_and_the_servers() {
        let tools = entry_tools(&catalog(12));
        let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, vec![FIND_TOOLS, CALL_TOOL]);
        assert!(tools[0]["description"].as_str().unwrap().contains("12 个"));
        assert_eq!(tools[0]["inputSchema"]["properties"]["server"]["enum"], json!(["fs", "github", "misc"]));
    }

    #[test]
    fn find_ranks_name_matches_first_and_carries_schemas() {
        let list = catalog(12);
        let hits = payload(&find(&list, "issue", None));
        assert_eq!(hits["matches"][0]["name"], "github__create_issue");
        assert!(hits["matches"][0]["inputSchema"].is_object(), "查到的工具要带参数格式");
        // 空格写法也能找到下划线名字；按 server 过滤
        let spaced = payload(&find(&list, "read file", None));
        assert_eq!(spaced["matches"][0]["name"], "fs__read_file");
        let scoped = payload(&find(&list, "issue", Some("fs")));
        assert!(scoped["matches"].as_array().unwrap().is_empty());
        assert_eq!(scoped["available"], json!(["fs__read_file"]));
        // 中文说明也能命中
        assert_eq!(payload(&find(&list, "读取", None))["matches"][0]["name"], "fs__read_file");
    }

    #[test]
    fn empty_query_lists_names_and_unknown_server_lists_servers() {
        let list = catalog(12);
        let all = payload(&find(&list, "  ", None));
        assert_eq!(all["total"], 12);
        assert!(all["tools"][0].get("inputSchema").is_none(), "列全部时不带参数格式，省上下文");
        let unknown = payload(&find(&list, "x", Some("nope")));
        assert_eq!(unknown["servers"], json!(["fs", "github", "misc"]));
    }

    #[test]
    fn unwrap_call_validates_name_and_arguments() {
        let (name, args) = unwrap_call(&json!({ "name": "github__create_issue", "arguments": { "repo": "a/b" } })).unwrap();
        assert_eq!((name.as_str(), args["repo"].as_str()), ("github__create_issue", Some("a/b")));
        let (_, from_text) = unwrap_call(&json!({ "name": "x__y", "arguments": "{\"k\":1}" })).unwrap();
        assert_eq!(from_text["k"], 1);
        assert_eq!(unwrap_call(&json!({ "name": "x__y" })).unwrap().1, json!({}));
        assert!(unwrap_call(&json!({ "arguments": {} })).is_err());
        assert!(unwrap_call(&json!({ "name": CALL_TOOL })).is_err());
        assert!(unwrap_call(&json!({ "name": "x__y", "arguments": [1] })).is_err());
    }
}
