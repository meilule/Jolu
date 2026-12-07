import assert from "node:assert/strict"
import test from "node:test"
import {
  buildReleaseNotes,
  buildUpdaterNotes,
  cleanSubject,
  findPreviousTag,
  parseCommitLog,
} from "./release-notes.mjs"

test("findPreviousTag：从已有版本标签中挑选严格早于当前版本的最近一版", () => {
  const tags = ["v0.1.9", "v0.1.15", "v0.1.14", "v0.1.16", "continuous"]
  assert.equal(findPreviousTag(tags, "v0.1.16"), "v0.1.15")
  assert.equal(findPreviousTag(tags, "v0.1.15"), "v0.1.14")
  assert.equal(findPreviousTag(["v0.1.15"], "v0.1.15"), null)
})

test("parseCommitLog：分组 Conventional Commits、剔除 [skip ci] 与合并提交", () => {
  const raw = [
    "aaaa111122223333\x1ffix(ui): 修复客户端 Key 列表交互 [skip ci]\x1e",
    "bbbb111122223333\x1ffeat: 增加 MCP 按需工具发现 [skip ci]\x1e",
    "cccc111122223333\x1fMerge branch 'main' of https://github.com/meilule/Jolu\x1e",
    "dddd111122223333\x1fdocs: 更新发行模板\x1e",
  ].join("\n")

  const parsed = parseCommitLog(raw)
  assert.equal(parsed.length, 3)
  assert.deepEqual(parsed[0], {
    hash: "aaaa111122223333",
    shortHash: "aaaa111",
    type: "fix",
    scope: "ui",
    breaking: false,
    description: "修复客户端 Key 列表交互",
  })
  assert.equal(parsed[1].type, "feat")
  assert.equal(parsed[2].type, "docs")
  assert.equal(cleanSubject("feat: 测试 [ci skip]"), "feat: 测试")
})

test("buildUpdaterNotes：优先取核心功能与修复摘要并控制长度", () => {
  const commits = parseCommitLog([
    "1111111\x1fdocs: 仅调整文档\x1e",
    "2222222\x1ffeat: 支持客户端 Key 展开详情 [skip ci]\x1e",
    "3333333\x1ffix: 修复模型路由右键菜单\x1e",
  ].join("\n"))
  assert.equal(buildUpdaterNotes(commits, "v0.1.16"), "支持客户端 Key 展开详情；修复模型路由右键菜单")
  assert.equal(buildUpdaterNotes([], "v0.1.16"), "Jolu v0.1.16 例行更新与稳定性优化")
})

test("buildReleaseNotes：生成双语分组变更、下载表、SHA-256 校验与对比链接", () => {
  const commits = parseCommitLog([
    "aaaa111122223333\x1ffeat: 增加 MCP 按需工具发现 [skip ci]\x1e",
    "bbbb111122223333\x1ffix(gateway): 完善客户端 Key 撤销交互\x1e",
    "cccc111122223333\x1fdocs: 完善 README 下载说明\x1e",
  ].join("\n"))
  const assets = [
    { name: "Jolu-v0.1.16-Windows-x86_64-Setup.exe", size: 24 * 1024 * 1024, sha256: "abc123" },
    { name: "Jolu-v0.1.16-Windows-x86_64-Portable.zip", size: 18 * 1024 * 1024, sha256: "def456" },
  ]

  const md = buildReleaseNotes({
    version: "0.1.16",
    tag: "v0.1.16",
    prevTag: "v0.1.15",
    date: "2026-12-02",
    commits,
    assets,
  })

  assert.match(md, /## Jolu v0\.1\.16（2026-12-02）/)
  assert.match(md, /### ✨ 新功能 · Features/)
  assert.match(md, /- 增加 MCP 按需工具发现（\[aaaa111\]\(https:\/\/github\.com\/meilule\/Jolu\/commit\/aaaa111122223333\)）/)
  assert.match(md, /### 🐛 问题修复 · Bug Fixes/)
  assert.match(md, /- \*\*gateway\*\*：完善客户端 Key 撤销交互/)
  assert.match(md, /### 📝 文档与工程 · Docs & Chores/)
  assert.match(md, /\| Windows x64（安装版） \| \[Jolu-v0\.1\.16-Windows-x86_64-Setup\.exe\]\(https:\/\/github\.com\/meilule\/Jolu\/releases\/download\/v0\.1\.16\/Jolu-v0\.1\.16-Windows-x86_64-Setup\.exe\) \| 24\.0 MB \|/)
  assert.match(md, /<summary>🔐 SHA-256 校验值 · Checksums<\/summary>/)
  assert.match(md, /abc123  Jolu-v0\.1\.16-Windows-x86_64-Setup\.exe/)
  assert.match(md, /\*\*完整变更记录 · Full Changelog\*\*: https:\/\/github\.com\/meilule\/Jolu\/compare\/v0\.1\.15\.\.\.v0\.1\.16/)
})
