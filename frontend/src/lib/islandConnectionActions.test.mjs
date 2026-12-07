import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import { dirname, resolve } from "node:path"
import test from "node:test"
import { fileURLToPath } from "node:url"
import {
  createIslandConnectionControl,
  enableIslandFollowActive,
  selectIslandConnection,
} from "./islandConnectionActions.ts"

const __dirname = dirname(fileURLToPath(import.meta.url))
const srcRoot = resolve(__dirname, "..")
const readSrc = (relPath) => readFileSync(resolve(srcRoot, relPath), "utf8")

const baseLinkage = (overrides = {}) => ({
  follow_active: true,
  strict_writing: false,
  agent_hooks: true,
  automation_bubble: true,
  signals: true,
  ...overrides,
})

function mockApi() {
  const calls = []
  return {
    calls,
    api: {
      setIslandLinkage: async (next) => {
        calls.push(["setIslandLinkage", next])
      },
      setIslandConnection: async (id, cloneId) => {
        calls.push(["setIslandConnection", id, cloneId])
      },
    },
  }
}

test("本体开启智能跟随时切换连接：先关闭 follow_active，再写入目标连接", async () => {
  const { api, calls } = mockApi()
  await selectIslandConnection({
    id: "conn-ollama",
    cloneId: null,
    linkage: baseLinkage({ follow_active: true }),
    isTauri: true,
    api,
  })

  assert.deepEqual(calls, [
    ["setIslandLinkage", baseLinkage({ follow_active: false })],
    ["setIslandConnection", "conn-ollama", null],
  ])
})

test("本体未开启智能跟随时切换连接：跳过 setIslandLinkage，直接切换连接", async () => {
  const { api, calls } = mockApi()
  await selectIslandConnection({
    id: "conn-claude",
    cloneId: null,
    linkage: baseLinkage({ follow_active: false }),
    isTauri: true,
    api,
  })

  assert.deepEqual(calls, [["setIslandConnection", "conn-claude", null]])
})

test("分身切换连接：即使本体开着智能跟随，也不得关闭本体的 follow_active", async () => {
  const { api, calls } = mockApi()
  await selectIslandConnection({
    id: "conn-codex",
    cloneId: "clone-2",
    linkage: baseLinkage({ follow_active: true }),
    isTauri: true,
    api,
  })

  assert.deepEqual(calls, [["setIslandConnection", "conn-codex", "clone-2"]])
})

test("非 Tauri 预览态切换与跟随：不发 IPC，只触发预览提示回调", async () => {
  const { api, calls } = mockApi()
  const messages = []

  await selectIslandConnection({
    id: "conn-1",
    cloneId: null,
    linkage: baseLinkage({ follow_active: true }),
    isTauri: false,
    api,
    onPreviewFeedback: (msg) => messages.push(msg),
  })
  await enableIslandFollowActive({
    cloneId: null,
    linkage: baseLinkage({ follow_active: false }),
    isTauri: false,
    api,
    onPreviewFeedback: (msg) => messages.push(msg),
  })

  assert.deepEqual(calls, [])
  assert.deepEqual(messages, ["预览：已切换连接", "预览：已开启智能跟随"])
})

test("enableIslandFollowActive：仅本体可开启智能跟随，分身调用为安全空操作", async () => {
  const { api, calls } = mockApi()
  await enableIslandFollowActive({
    cloneId: "clone-1",
    linkage: baseLinkage({ follow_active: false }),
    isTauri: true,
    api,
  })
  assert.deepEqual(calls, [])

  await enableIslandFollowActive({
    cloneId: null,
    linkage: baseLinkage({ follow_active: false }),
    isTauri: true,
    api,
  })
  assert.deepEqual(calls, [["setIslandLinkage", baseLinkage({ follow_active: true })]])
})

test("createIslandConnectionControl 统一构建本体与分身的抽屉控制对象", async () => {
  const { api, calls } = mockApi()
  const primary = createIslandConnectionControl({
    connections: [],
    selectedId: "c1",
    cloneId: null,
    linkage: baseLinkage({ follow_active: true }),
    loading: false,
    isTauri: true,
    api,
  })
  assert.equal(primary.followActive, true)
  assert.equal(typeof primary.onSelectFollowActive, "function")
  await primary.onSelect("c2")
  assert.deepEqual(calls, [
    ["setIslandLinkage", baseLinkage({ follow_active: false })],
    ["setIslandConnection", "c2", null],
  ])

  const clone = createIslandConnectionControl({
    connections: [],
    selectedId: "c1",
    cloneId: "clone-9",
    linkage: baseLinkage({ follow_active: true }),
    loading: false,
    isTauri: true,
    api,
  })
  assert.equal(clone.followActive, false)
  assert.equal(clone.onSelectFollowActive, undefined)
})

test("防复制护栏：胶囊、经典与右键菜单共享 islandConnectionActions，不再各自手写切换顺序", () => {
  for (const relPath of [
    "views/capsule/CapsuleWindow.tsx",
    "views/classic/ClassicIslandWindow.tsx",
    "views/ContextMenuWindow.tsx",
  ]) {
    const src = readSrc(relPath)
    assert.match(src, /islandConnectionActions/, `${relPath} 必须复用共享连接切换模块`)
    assert.doesNotMatch(
      src,
      /setIslandLinkage\(\{\s*\.\.\.linkage,\s*follow_active:\s*false\s*\}\)/,
      `${relPath} 不应再手写关闭 follow_active 的重复逻辑`,
    )
  }
})
