import assert from "node:assert/strict"
import test from "node:test"
import {
  EMPTY_MCP_FILTERS,
  filterMcpServers,
  formatArgsInput,
  hasEnvRef,
  looksLikePlaintextSecret,
  mcpAgentLabel,
  mcpDiscoveryHint,
  mcpRowStatus,
  mcpScopeSummary,
  mcpStats,
  mcpTargetSummary,
  mcpToolsSummary,
  parseArgsInput,
  suggestEnvVarName,
} from "./mcpManager.ts"

const sampleServers = [
  {
    name: "jolu-search",
    transport: "stdio",
    command: "C:\\jolu\\jolu.exe",
    args: ["--mcp-search"],
    cwd: "",
    env: {},
    url: "",
    headers: {},
    enabled: true,
    note: "内置免费搜索",
    source: "builtin",
    updated_ms: 1,
    disabled_tools: [],
    hub_mode: "auto",
    cached_tools: [
      { name: "web_search", description: "搜索" },
      { name: "web_fetch", description: "读取" },
    ],
    tools_probed_ms: 1,
    builtin: true,
    uses_env_refs: false,
    scope: "global",
    project_dirs: [],
    effective_mode: "hub",
    targets: [
      { agent: "claude-code", selected: true, status: "synced", detail: null, path: "~/.claude.json", env_ref_blocked: false, transport_blocked: false, via_hub: true },
      { agent: "codex", selected: true, status: "synced", detail: null, path: "~/.codex/config.toml", env_ref_blocked: false, transport_blocked: false, via_hub: true },
    ],
    synced_count: 2,
    attention_count: 0,
    runtime_running: true,
    runtime_calls_today: 5,
    runtime_error: null,
  },
  {
    name: "postgres-readonly",
    transport: "stdio",
    command: "npx",
    args: ["-y", "pg-mcp"],
    cwd: "",
    env: { PG_URL: "${LOCAL_PG_URL}" },
    url: "",
    headers: {},
    enabled: true,
    note: "只读数据库",
    source: "jolu",
    updated_ms: 2,
    disabled_tools: ["drop_table", "execute_write"],
    hub_mode: "auto",
    cached_tools: [
      { name: "query", description: "查询" },
      { name: "list_tables", description: "列表示" },
      { name: "execute_write", description: "写入" },
      { name: "drop_table", description: "删表" },
    ],
    tools_probed_ms: 2,
    builtin: false,
    uses_env_refs: true,
    scope: "project",
    project_dirs: ["D:/develop/Jolu"],
    effective_mode: "direct",
    targets: [
      { agent: "claude-code", selected: true, status: "synced", detail: null, path: "D:/develop/Jolu/.mcp.json", env_ref_blocked: false, transport_blocked: false, via_hub: false },
      { agent: "codex", selected: true, status: "user_modified", detail: "已手动修改", path: "D:/develop/Jolu/.codex/config.toml", env_ref_blocked: false, transport_blocked: false, via_hub: false },
    ],
    synced_count: 1,
    attention_count: 1,
    runtime_running: false,
    runtime_calls_today: 0,
    runtime_error: null,
  },
  {
    name: "filesystem-docs",
    transport: "stdio",
    command: "npx",
    args: ["-y", "fs-mcp"],
    cwd: "",
    env: {},
    url: "",
    headers: {},
    enabled: false,
    note: "文档目录",
    source: "jolu",
    updated_ms: 3,
    disabled_tools: [],
    hub_mode: "direct",
    cached_tools: [],
    tools_probed_ms: null,
    builtin: false,
    uses_env_refs: false,
    scope: "global",
    project_dirs: [],
    effective_mode: "direct",
    targets: [
      { agent: "claude-code", selected: true, status: "disabled_preserved", detail: null, path: "~/.claude.json", env_ref_blocked: false, transport_blocked: false, via_hub: false },
      { agent: "gemini", selected: true, status: "disabled_preserved", detail: null, path: "~/.gemini/settings.json", env_ref_blocked: false, transport_blocked: false, via_hub: false },
    ],
    synced_count: 0,
    attention_count: 0,
    runtime_running: false,
    runtime_calls_today: 0,
    runtime_error: null,
  },
]

test("汇总统计、作用域、子工具与行状态计算准确", () => {
  const stats = mcpStats(sampleServers)
  assert.equal(stats.total, 3)
  assert.equal(stats.globalCount, 2)
  assert.equal(stats.projectCount, 1)
  assert.equal(stats.enabledCount, 2)
  assert.equal(stats.hubCount, 1)
  assert.equal(stats.directCount, 1)
  assert.equal(stats.availableToolsCount, 4)
  assert.equal(stats.blockedToolsCount, 2)
  assert.equal(stats.attentionCount, 1)

  assert.equal(mcpRowStatus(sampleServers[0]).label, "运行中")
  assert.equal(mcpRowStatus(sampleServers[1]).label, "有手动改动")
  assert.equal(mcpRowStatus(sampleServers[1]).actionLabel, "处理")
  assert.equal(mcpRowStatus(sampleServers[2]).label, "已停用")
  assert.equal(mcpScopeSummary(sampleServers[1]).label, "项目 · Jolu")
  assert.equal(mcpToolsSummary(sampleServers[1]).text, "2 / 4（2 屏蔽）")
  assert.equal(mcpTargetSummary(sampleServers[2]).text, "已记住 2 个目标")
})

test("筛选支持作用域、Agent、方式与子工具关键词组合", () => {
  assert.equal(filterMcpServers(sampleServers, { ...EMPTY_MCP_FILTERS, scope: "D:/develop/Jolu" }).length, 1)
  assert.equal(filterMcpServers(sampleServers, { ...EMPTY_MCP_FILTERS, scope: "global" }).length, 2)
  assert.equal(filterMcpServers(sampleServers, { ...EMPTY_MCP_FILTERS, transport: "builtin" }).length, 1)
  assert.equal(filterMcpServers(sampleServers, { ...EMPTY_MCP_FILTERS, agent: "gemini" }).length, 1)
  assert.equal(filterMcpServers(sampleServers, { ...EMPTY_MCP_FILTERS, search: "web_fetch" }).length, 1)
})

test("明文密钥与环境变量引用校验一致", () => {
  assert.equal(hasEnvRef("Bearer ${CONTEXT7_API_KEY}"), true)
  assert.equal(looksLikePlaintextSecret("Authorization", "Bearer ${CONTEXT7_API_KEY}"), false)
  assert.equal(looksLikePlaintextSecret("Authorization", "Bearer sk-1234567890"), true)
  assert.equal(looksLikePlaintextSecret("GITHUB_TOKEN", "ghp_secret123"), true)
  assert.equal(looksLikePlaintextSecret("NODE_ENV", "production"), false)
  assert.equal(suggestEnvVarName("Authorization"), "MCP_API_KEY")
  assert.equal(suggestEnvVarName("github-token"), "GITHUB_TOKEN")
})

test("汇聚弹窗标出每个 Agent 的工具出现方式", () => {
  assert.equal(mcpDiscoveryHint({ discovery: "native", tool_count: 18 }), "自带工具搜索")
  assert.equal(mcpDiscoveryHint({ discovery: "on_demand", tool_count: 18 }), "18 个工具 · 按需发现")
  assert.equal(mcpDiscoveryHint({ discovery: "all", tool_count: 4 }), "4 个工具")
  assert.equal(mcpDiscoveryHint({ discovery: "all", tool_count: 0 }), null)
  assert.equal(mcpAgentLabel("antigravity"), "Antigravity")
  assert.equal(mcpAgentLabel("kimi"), "Kimi Code")
})

test("命令行参数解析与格式化支持含空格引号", () => {
  const parsed = parseArgsInput('-y "@modelcontextprotocol/server" "D:/My Docs/docs"')
  assert.deepEqual(parsed, ["-y", "@modelcontextprotocol/server", "D:/My Docs/docs"])
  assert.equal(formatArgsInput(parsed), '-y @modelcontextprotocol/server "D:/My Docs/docs"')
})
