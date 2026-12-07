import type { McpTransport } from "./mcpApi.ts"
import { looksLikePlaintextSecret, parseArgsInput, suggestEnvVarName } from "./mcpManager.ts"
import { t } from "../i18n/core.ts"

export interface ParsedMcpDraft {
  name: string
  transport: McpTransport
  command: string
  args: string[]
  cwd: string
  env: Record<string, string>
  url: string
  headers: Record<string, string>
  plaintextKeys: string[]
}

export type McpPasteResult =
  | { ok: true; drafts: ParsedMcpDraft[]; sourceKind: "json" | "command" }
  | { ok: false; error: string }

function stripJsonc(raw: string): string {
  let out = ""
  let inStr = false
  let esc = false
  for (let i = 0; i < raw.length; i++) {
    const ch = raw[i]
    const next = raw[i + 1]
    if (inStr) {
      out += ch
      if (esc) esc = false
      else if (ch === "\\") esc = true
      else if (ch === '"') inStr = false
      continue
    }
    if (ch === '"') {
      inStr = true
      out += ch
    } else if (ch === "/" && next === "/") {
      while (i < raw.length && raw[i] !== "\n") i++
      if (i < raw.length) out += "\n"
    } else if (ch === "/" && next === "*") {
      i += 2
      while (i < raw.length && !(raw[i] === "*" && raw[i + 1] === "/")) i++
      i++
    } else {
      out += ch
    }
  }
  return out.replace(/,\s*([}\]])/g, "$1")
}

function normalizeOpenCodeRefs(text: string): string {
  return text.replace(/\{env:([A-Za-z_][A-Za-z0-9_]*)\}/g, "${$1}")
}

function isPlainObject(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v)
}

function looksLikeServerObj(obj: Record<string, unknown>): boolean {
  return (
    "command" in obj ||
    "url" in obj ||
    "httpUrl" in obj ||
    "serverUrl" in obj ||
    ("args" in obj && Array.isArray(obj.args))
  )
}

function sanitizeSlug(raw: string): string {
  return raw
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9_.-]+/g, "-")
    .replace(/^[^a-z0-9]+/, "")
    .replace(/-+$/, "")
    .slice(0, 64)
}

function inferNameFromDraft(command: string, args: string[], url: string): string {
  if (url) {
    try {
      const host = new URL(url).hostname.replace(/^mcp\./, "").split(".")[0]
      const slug = sanitizeSlug(host)
      if (slug) return slug
    } catch {
      // ignore invalid url
    }
  }
  const pkg = args.find((a) => !a.startsWith("-") && (a.includes("/") || a.includes("mcp") || a.includes("server")))
    ?? args.find((a) => !a.startsWith("-"))
  if (pkg) {
    const tail = pkg.split("/").pop()?.replace(/@[^@]+$/, "") ?? pkg
    const cleaned = tail.replace(/^server-/, "").replace(/-mcp$/, "").replace(/^mcp-/, "")
    const slug = sanitizeSlug(cleaned || tail)
    if (slug) return slug
  }
  if (command) {
    const base = command.split(/[\\/]/).pop()?.replace(/\.(exe|cmd|bat|js|mjs|py)$/i, "") ?? ""
    if (base && !["npx", "uvx", "node", "python", "python3", "docker", "bunx", "pnpm"].includes(base.toLowerCase())) {
      return sanitizeSlug(base)
    }
  }
  return ""
}

function extractStringRecord(raw: unknown): Record<string, string> {
  if (!isPlainObject(raw)) return {}
  const out: Record<string, string> = {}
  for (const [k, v] of Object.entries(raw)) {
    const key = k.trim()
    if (!key || v === null || v === undefined) continue
    out[key] = normalizeOpenCodeRefs(typeof v === "string" ? v.trim() : String(v))
  }
  return out
}

function parseServerObject(nameHint: string, obj: Record<string, unknown>): ParsedMcpDraft | null {
  let command = ""
  let args: string[] = []

  if (Array.isArray(obj.command)) {
    const arr = obj.command.map((v) => normalizeOpenCodeRefs(String(v)))
    command = arr[0] ?? ""
    args = arr.slice(1)
    if (Array.isArray(obj.args)) {
      args.push(...obj.args.map((v) => normalizeOpenCodeRefs(String(v))))
    }
  } else if (typeof obj.command === "string") {
    command = obj.command.trim()
    if (Array.isArray(obj.args)) {
      args = obj.args.map((v) => normalizeOpenCodeRefs(String(v)))
    }
  }

  const httpUrl = typeof obj.httpUrl === "string" ? normalizeOpenCodeRefs(obj.httpUrl.trim()) : ""
  const plainUrl =
    typeof obj.url === "string"
      ? normalizeOpenCodeRefs(obj.url.trim())
      : typeof obj.serverUrl === "string"
        ? normalizeOpenCodeRefs(obj.serverUrl.trim())
        : ""
  const url = httpUrl || plainUrl

  const rawType = String(obj.type ?? obj.transport ?? "").trim().toLowerCase()
  let transport: McpTransport
  if (command) {
    transport = "stdio"
  } else if (url) {
    if (rawType === "sse" || (!httpUrl && /\/sse(\b|\/|\?|$)/i.test(url))) {
      transport = "sse"
    } else {
      transport = "http"
    }
  } else {
    return null
  }

  const cwd = typeof obj.cwd === "string" ? obj.cwd.trim() : ""
  const env = { ...extractStringRecord(obj.env), ...extractStringRecord(obj.environment) }
  if (Array.isArray(obj.env_vars)) {
    for (const v of obj.env_vars) {
      const key = String(v).trim()
      if (key && !(key in env)) env[key] = `\${${key}}`
    }
  }

  const headers = { ...extractStringRecord(obj.headers), ...extractStringRecord(obj.http_headers) }
  if (typeof obj.bearer_token_env_var === "string" && obj.bearer_token_env_var.trim()) {
    headers.Authorization = `Bearer \${${obj.bearer_token_env_var.trim()}}`
  }
  if (isPlainObject(obj.env_http_headers)) {
    for (const [k, v] of Object.entries(obj.env_http_headers)) {
      const varName = String(v).trim()
      if (k.trim() && varName) headers[k.trim()] = `\${${varName}}`
    }
  }

  const plaintextKeys: string[] = []
  for (const [k, v] of Object.entries(env)) {
    if (looksLikePlaintextSecret(k, v)) plaintextKeys.push(k)
  }
  for (const [k, v] of Object.entries(headers)) {
    if (looksLikePlaintextSecret(k, v) && !plaintextKeys.includes(k)) plaintextKeys.push(k)
  }

  const name = sanitizeSlug(nameHint) || inferNameFromDraft(command, args, url)
  return { name, transport, command, args, cwd, env, url, headers, plaintextKeys }
}

function tryParseJsonCandidate(text: string): unknown | null {
  const cleaned = stripJsonc(text).trim()
  if (!cleaned) return null
  try {
    return JSON.parse(cleaned)
  } catch {
    // 兼容只复制了 `"context7": { ... }` 这类缺最外层花括号的片段
    if (/^"[^"]+"\s*:\s*\{/.test(cleaned)) {
      try {
        return JSON.parse(stripJsonc(`{${cleaned}}`))
      } catch {
        return null
      }
    }
    return null
  }
}

function extractDraftsFromJson(value: unknown): ParsedMcpDraft[] {
  if (!isPlainObject(value)) return []

  if (looksLikeServerObj(value)) {
    const single = parseServerObject("", value)
    return single ? [single] : []
  }

  // 1. 标准容器：mcpServers / mcp_servers / mcp.servers / mcp / servers
  const container =
    (isPlainObject(value.mcpServers) && value.mcpServers) ||
    (isPlainObject(value.mcp_servers) && value.mcp_servers) ||
    (isPlainObject(value.mcp) && isPlainObject(value.mcp.servers) && value.mcp.servers) ||
    (isPlainObject(value.mcp) && value.mcp) ||
    (isPlainObject(value.servers) && value.servers) ||
    null

  const mapSource = container ?? value
  const drafts: ParsedMcpDraft[] = []
  for (const [key, entry] of Object.entries(mapSource)) {
    if (!isPlainObject(entry) || !looksLikeServerObj(entry)) continue
    const parsed = parseServerObject(key, entry)
    if (parsed) drafts.push(parsed)
  }
  return drafts
}

function tryParseCommandLine(text: string): ParsedMcpDraft | null {
  const singleLine = text.replace(/\\\r?\n/g, " ").trim()
  if (!singleLine || singleLine.includes("\n")) return null
  const tokens = parseArgsInput(singleLine)
  if (tokens.length === 0) return null

  // claude mcp add [--transport http|sse|stdio] [-e K=V] [-H "K: V"] <name> [--] <cmdOrUrl> [...args]
  if (tokens[0] === "claude" && tokens[1] === "mcp" && tokens[2] === "add") {
    let transport: McpTransport | null = null
    const env: Record<string, string> = {}
    const headers: Record<string, string> = {}
    const positional: string[] = []
    let afterDash = false

    for (let i = 3; i < tokens.length; i++) {
      const tok = tokens[i]
      if (afterDash) {
        positional.push(tok)
        continue
      }
      if (tok === "--") {
        afterDash = true
        continue
      }
      if ((tok === "--transport" || tok === "-t") && tokens[i + 1]) {
        const val = tokens[++i].toLowerCase()
        if (val === "http" || val === "sse" || val === "stdio") transport = val
        continue
      }
      if ((tok === "--scope" || tok === "-s") && tokens[i + 1]) {
        i++
        continue
      }
      if ((tok === "--env" || tok === "-e") && tokens[i + 1]) {
        const kv = tokens[++i]
        const eq = kv.indexOf("=")
        if (eq > 0) env[kv.slice(0, eq).trim()] = kv.slice(eq + 1).trim()
        continue
      }
      if ((tok === "--header" || tok === "-H") && tokens[i + 1]) {
        const hv = tokens[++i]
        const colon = hv.indexOf(":")
        if (colon > 0) headers[hv.slice(0, colon).trim()] = hv.slice(colon + 1).trim()
        continue
      }
      if (tok.startsWith("-")) continue
      positional.push(tok)
    }

    if (positional.length < 2) return null
    const [rawName, second, ...rest] = positional
    const isRemote = /^https?:\/\//i.test(second) || transport === "http" || transport === "sse"
    const finalTransport: McpTransport = isRemote ? (transport === "sse" ? "sse" : "http") : "stdio"
    const plaintextKeys: string[] = []
    for (const [k, v] of Object.entries(env)) {
      if (looksLikePlaintextSecret(k, v)) plaintextKeys.push(k)
    }
    for (const [k, v] of Object.entries(headers)) {
      if (looksLikePlaintextSecret(k, v) && !plaintextKeys.includes(k)) plaintextKeys.push(k)
    }
    return {
      name: sanitizeSlug(rawName),
      transport: finalTransport,
      command: isRemote ? "" : second,
      args: isRemote ? [] : rest,
      cwd: "",
      env: isRemote ? {} : env,
      url: isRemote ? second : "",
      headers: isRemote ? headers : {},
      plaintextKeys,
    }
  }

  // 直接贴一条启动命令：npx -y @playwright/mcp@latest / uvx ...
  if (/^(npx|uvx|node|python|python3|bunx|pnpm|docker)$/i.test(tokens[0]) && tokens.length >= 2) {
    const command = tokens[0]
    const args = tokens.slice(1)
    return {
      name: inferNameFromDraft(command, args, ""),
      transport: "stdio",
      command,
      args,
      cwd: "",
      env: {},
      url: "",
      headers: {},
      plaintextKeys: [],
    }
  }

  return null
}

/** 将粘贴的 JSON / JSONC / claude mcp add 命令解析为标准 MCP 表单草稿。 */
export function parseMcpPaste(raw: string): McpPasteResult {
  const trimmed = raw.trim()
  if (!trimmed) return { ok: false, error: t("请先粘贴 MCP 的 JSON 配置或安装命令") }

  const fenced = trimmed.match(/^```(?:jsonc?|bash|sh|shell)?\s*\r?\n([\s\S]*?)\r?\n```$/i)
  const content = (fenced ? fenced[1] : trimmed).trim()

  const jsonVal = tryParseJsonCandidate(content)
  if (jsonVal !== null) {
    const drafts = extractDraftsFromJson(jsonVal)
    if (drafts.length > 0) return { ok: true, drafts, sourceKind: "json" }
    return { ok: false, error: t("JSON 格式有效，但未找到含 command 或 url 的 MCP 条目") }
  }

  const cmdDraft = tryParseCommandLine(content)
  if (cmdDraft) {
    return { ok: true, drafts: [cmdDraft], sourceKind: "command" }
  }

  return { ok: false, error: t("未能识别格式：支持粘贴官方 mcpServers JSON、单条配置对象或 claude mcp add 命令") }
}

/** 将草稿中的明文密钥键批量转为 ${ENV_VAR} 引用，方便粘贴官方示例后一键合规。 */
export function convertDraftSecretsToEnvRefs(draft: ParsedMcpDraft): ParsedMcpDraft {
  const env = { ...draft.env }
  for (const [k, v] of Object.entries(env)) {
    if (looksLikePlaintextSecret(k, v)) env[k] = `\${${suggestEnvVarName(k)}}`
  }
  const headers = { ...draft.headers }
  for (const [k, v] of Object.entries(headers)) {
    if (looksLikePlaintextSecret(k, v)) {
      const varName = suggestEnvVarName(k)
      headers[k] = k.toLowerCase() === "authorization" ? `Bearer \${${varName}}` : `\${${varName}}`
    }
  }
  return { ...draft, env, headers, plaintextKeys: [] }
}
