import test from "node:test"
import assert from "node:assert/strict"
import { buildIslandConnectionOptions } from "./islandConnections.ts"

const conn = (overrides) => ({
  id: "c1",
  platformId: "claude",
  kind: "auth",
  name: "主力账号",
  status: "connected",
  ...overrides,
})

test("覆盖全部平台且不生成写死的未配置占位行", () => {
  const options = buildIslandConnectionOptions([
    conn({ id: "z1", platformId: "zcode", kind: "auth", name: "主力账号" }),
    conn({ id: "g1", platformId: "gemini", kind: "api", name: "API Key" }),
  ])
  assert.equal(options.length, 2)
  assert.equal(options.some((o) => o.title.includes("未配置")), false)
  assert.equal(options.some((o) => o.platformId === "zcode"), true)
  assert.equal(options.some((o) => o.platformId === "gemini"), true)
})

test("空连接列表返回空数组而非假未配置项", () => {
  assert.deepEqual(buildIslandConnectionOptions([]), [])
})

test("可用连接优先，并保留过期或异常状态标记", () => {
  const options = buildIslandConnectionOptions([
    conn({ id: "bad", platformId: "claude", name: "旧号", status: "expired" }),
    conn({ id: "ok", platformId: "zcode", name: "新号", status: "connected" }),
  ])
  assert.equal(options[0].id, "ok")
  assert.equal(options[0].connected, true)
  assert.equal(options[0].statusLabel, null)
  assert.equal(options[1].id, "bad")
  assert.equal(options[1].connected, false)
  assert.equal(options[1].statusLabel, "已过期")
})

test("账号名已包含平台名时不重复拼接", () => {
  const options = buildIslandConnectionOptions([
    conn({ id: "c1", platformId: "claude", name: "Claude Pro" }),
    conn({ id: "c2", platformId: "zcode", name: "主力账号" }),
  ])
  assert.equal(options[0].title, "Claude Pro")
  assert.equal(options[0].logoId, "claude")
  assert.equal(options[1].title, "Zcode · 主力账号")
  assert.equal(options[1].logoId, "zcode")
})

test("custom 底层的已知生态自动同步品牌图标与名称，未知第三方中转不硬拼「自定义供应商 ·」", () => {
  const options = buildIslandConnectionOptions([
    conn({
      id: "ollama-local",
      platformId: "custom",
      kind: "api",
      name: "本机服务",
      baseUrl: "http://127.0.0.1:11434/v1",
    }),
    conn({
      id: "ollama-cloud",
      platformId: "custom",
      kind: "api",
      name: "ollama拼车 · 3f22****N3Ku",
      baseUrl: "https://ollama.com/v1",
    }),
    conn({
      id: "sf",
      platformId: "custom",
      kind: "api",
      name: "SiliconFlow 主力",
      baseUrl: "https://api.siliconflow.cn/v1",
    }),
    conn({
      id: "unknown-relay",
      platformId: "custom",
      kind: "api",
      name: "ollama拼车 · 3f22****N3Ku",
      baseUrl: "https://my-proxy.example.com/v1",
    }),
    conn({
      id: "empty-custom",
      platformId: "custom",
      kind: "api",
      name: "  ",
      baseUrl: "https://my-proxy.example.com/v1",
    }),
    conn({
      id: "ollama-native",
      platformId: "ollama",
      kind: "api",
      name: "云端代理",
      baseUrl: "https://my-proxy.example.com/v1",
    }),
  ])

  const byId = new Map(options.map((o) => [o.id, o]))
  assert.equal(byId.get("ollama-local").logoId, "ollama")
  assert.equal(byId.get("ollama-local").title, "Ollama · 本机服务")

  assert.equal(byId.get("ollama-cloud").logoId, "ollama")
  assert.equal(byId.get("ollama-cloud").title, "ollama拼车 · 3f22****N3Ku")

  assert.equal(byId.get("sf").logoId, "siliconflow")
  assert.equal(byId.get("sf").title, "SiliconFlow 主力")

  assert.equal(byId.get("unknown-relay").logoId, "custom")
  assert.equal(byId.get("unknown-relay").title, "ollama拼车 · 3f22****N3Ku")

  assert.equal(byId.get("empty-custom").logoId, "custom")
  assert.equal(byId.get("empty-custom").title, "自定义供应商")

  assert.equal(byId.get("ollama-native").logoId, "ollama")
  assert.equal(byId.get("ollama-native").title, "Ollama · 云端代理")
})
