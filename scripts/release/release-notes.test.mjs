import assert from "node:assert/strict"
import test from "node:test"
import {
  buildReleaseNotes,
  buildUpdaterNotes,
  cleanSubject,
  findPreviousTag,
  parseBodyDetails,
  parseCommitLog,
  parseReleaseNoteDirective,
  selectUserFacingCommits,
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
    details: [],
    releaseNotesMode: "default",
    releaseNotes: [],
  })
  assert.equal(parsed[1].type, "feat")
  assert.equal(parsed[2].type, "docs")
  assert.equal(cleanSubject("feat: 测试 [ci skip]"), "feat: 测试")
})

test("buildUpdaterNotes：优先取核心功能与修复摘要并自动忽略纯工程提交", () => {
  const commits = parseCommitLog([
    "1111111\x1fdocs: 仅调整文档\x1e",
    "4444444\x1frefactor: 拆分供应商内部组件\x1e",
    "2222222\x1ffeat: 支持客户端 Key 展开详情 [skip ci]\x1e",
    "3333333\x1ffix: 修复模型路由右键菜单\x1e",
  ].join("\n"))
  assert.equal(buildUpdaterNotes(commits, "v0.1.16"), "支持客户端 Key 展开详情；修复模型路由右键菜单")
  assert.equal(buildUpdaterNotes([], "v0.1.16"), "Jolu v0.1.16 例行维护与稳定性优化")
})

test("buildReleaseNotes：生成用户向变更分组、下载表与校验信息并过滤纯工程提交", () => {
  const commits = parseCommitLog([
    "aaaa111122223333\x1ffeat: 增加 MCP 按需工具发现 [skip ci]\x1e",
    "bbbb111122223333\x1ffix(gateway): 完善客户端 Key 撤销交互\x1e",
    "cccc111122223333\x1fdocs: 完善 README 下载说明\x1e",
    "dddd111122223333\x1fci: 接入质量门禁工作流\x1e",
    "eeee111122223333\x1frefactor: 整理供应商模块文件结构\x1e",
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
  assert.doesNotMatch(md, /文档与工程/)
  assert.doesNotMatch(md, /完善 README 下载说明/)
  assert.doesNotMatch(md, /接入质量门禁工作流/)
  assert.doesNotMatch(md, /整理供应商模块文件结构/)
  assert.match(md, /\| Windows x64（安装版） \| \[Jolu-v0\.1\.16-Windows-x86_64-Setup\.exe\]\(https:\/\/github\.com\/meilule\/Jolu\/releases\/download\/v0\.1\.16\/Jolu-v0\.1\.16-Windows-x86_64-Setup\.exe\) \| 24\.0 MB \|/)
  assert.match(md, /<summary>🔐 SHA-256 校验值 · Checksums<\/summary>/)
  assert.match(md, /abc123  Jolu-v0\.1\.16-Windows-x86_64-Setup\.exe/)
  assert.match(md, /\*\*完整变更记录 · Full Changelog\*\*: https:\/\/github\.com\/meilule\/Jolu\/compare\/v0\.1\.15\.\.\.v0\.1\.16/)
})

test("parseBodyDetails 与详细版发行说明：展开正文要点、过滤 trailer 并写入应用内摘要", () => {
  const body = [
    "- 用量统计：引入小时级预聚合表与混合查询，显著缩短长周期统计加载耗时",
    "- 网关与 MCP：新增内存态快照、融合故障切换与 MCP 单进程多路复用",
    "  支持慢工具阻塞时快工具乱序先行返回",
    "Signed-off-by: Alice <alice@example.com>",
    "",
  ].join("\n")

  assert.deepEqual(parseBodyDetails(body), [
    "用量统计：引入小时级预聚合表与混合查询，显著缩短长周期统计加载耗时",
    "网关与 MCP：新增内存态快照、融合故障切换与 MCP 单进程多路复用 支持慢工具阻塞时快工具乱序先行返回",
  ])

  const commits = parseCommitLog(`11223344556677\x1fperf: 引入小时预聚合与网关内存快照\x1f${body}\x1e`)
  const md = buildReleaseNotes({
    version: "0.1.25",
    tag: "v0.1.25",
    prevTag: "v0.1.24",
    date: "2026-12-08",
    commits,
    assets: [],
  })
  assert.match(md, /- \*\*引入小时预聚合与网关内存快照\*\*（\[1122334\]\(https:\/\/github\.com\/meilule\/Jolu\/commit\/11223344556677\)）/)
  assert.match(md, /\n  - 用量统计：引入小时级预聚合表与混合查询，显著缩短长周期统计加载耗时/)
  assert.match(md, /\n  - 网关与 MCP：新增内存态快照、融合故障切换与 MCP 单进程多路复用/)

  const updater = buildUpdaterNotes(commits, "v0.1.25")
  assert.match(updater, /^引入小时预聚合与网关内存快照\n• 用量统计：/)
  assert.match(updater, /\n• 网关与 MCP：/)
})

test("纯工程提交全部过滤后使用简洁维护兜底，不泄露内部变更给用户", () => {
  const commits = parseCommitLog([
    "1111111\x1fdocs: 补充开发文档\x1e",
    "2222222\x1fchore: 升级门禁基线\x1e",
    "3333333\x1fci: 新增质量流水线\x1e",
    "4444444\x1ftest: 补充契约测试\x1e",
    "5555555\x1frefactor: 拆分供应商卡片组件\x1e",
  ].join("\n"))

  const md = buildReleaseNotes({
    version: "0.1.30",
    tag: "v0.1.30",
    prevTag: "v0.1.29",
    date: "2026-12-13",
    commits,
    assets: [],
  })
  assert.match(md, /### 🔧 维护与优化 · Maintenance/)
  assert.match(md, /例行维护与内部稳定性优化/)
  assert.doesNotMatch(md, /增量架构|质量流水线|契约测试|供应商卡片组件/)
  assert.equal(buildUpdaterNotes(commits, "v0.1.30"), "Jolu v0.1.30 例行维护与稳定性优化")
})

test("Release-Notes: none 与 用户更新：无 可显式排除内部功能或修复提交", () => {
  const commits = parseCommitLog([
    "aaaa111\x1ffeat: 新增内部架构增量门禁\x1f- 仅检查源码目录\n\nRelease-Notes: none\x1e",
    "bbbb222\x1ffix: 修复测试夹具路径解析\x1f用户更新：无\x1e",
  ].join("\n"))

  assert.equal(selectUserFacingCommits(commits).length, 0)
  assert.equal(buildUpdaterNotes(commits, "v0.1.30"), "Jolu v0.1.30 例行维护与稳定性优化")

  const md = buildReleaseNotes({
    version: "0.1.30",
    tag: "v0.1.30",
    date: "2026-12-13",
    commits,
    assets: [],
  })
  assert.doesNotMatch(md, /增量架构/)
  assert.doesNotMatch(md, /夹具路径解析/)
})

test("混合提交支持通过 用户更新：/ Release-Notes: 仅暴露面向用户的说明并隐藏开发细节", () => {
  const body = [
    "- 新增结算执行器与 4096 接纳凭证，重构 37 项契约校验脚本",
    "- 调整 quality.yml 与 baseline.json 门禁基线",
    "",
    "用户更新：",
    "- 提升模型路由高并发排队与额度结算稳定性，修复排队时偶发 503 的问题",
    "- 修复 Gemini 原生入口客户端 Key 计费与多账号切换时的数据隔离问题",
    "  包含子行补充说明",
    "",
    "Signed-off-by: Alice <alice@example.com>",
  ].join("\n")

  assert.deepEqual(parseBodyDetails(body), [
    "新增结算执行器与 4096 接纳凭证，重构 37 项契约校验脚本",
    "调整 quality.yml 与 baseline.json 门禁基线",
  ])
  assert.deepEqual(parseReleaseNoteDirective(body), {
    mode: "custom",
    items: [
      "提升模型路由高并发排队与额度结算稳定性，修复排队时偶发 503 的问题",
      "修复 Gemini 原生入口客户端 Key 计费与多账号切换时的数据隔离问题 包含子行补充说明",
    ],
  })

  const singleLineBody = [
    "- 内部调整",
    "Release-Notes: 缩短页面初次渲染耗时，切页更流畅",
  ].join("\n")
  assert.deepEqual(parseReleaseNoteDirective(singleLineBody), {
    mode: "custom",
    items: ["缩短页面初次渲染耗时，切页更流畅"],
  })

  const commits = parseCommitLog([
    `11223344556677\x1ffeat(gateway): 建立增量架构与质量门禁体系\x1f${body}\x1e`,
    `88990011223344\x1frefactor: 重组查询缓存策略\x1f${singleLineBody}\x1e`,
  ].join("\n"))

  const md = buildReleaseNotes({
    version: "0.1.30",
    tag: "v0.1.30",
    date: "2026-12-13",
    commits,
    assets: [],
  })

  assert.match(md, /### ✨ 新功能 · Features\n\n- 提升模型路由高并发排队与额度结算稳定性，修复排队时偶发 503 的问题（\[1122334\]/)
  assert.match(md, /### ⚡ 性能与优化 · Improvements\n\n- 缩短页面初次渲染耗时，切页更流畅（\[8899001\]/)
  assert.doesNotMatch(md, /建立增量架构与质量门禁体系|4096|quality\.yml|baseline\.json|重组查询缓存策略/)

  const updater = buildUpdaterNotes(commits, "v0.1.30")
  assert.match(updater, /^• 提升模型路由高并发排队与额度结算稳定性/)
  assert.match(updater, /• 修复 Gemini 原生入口客户端 Key 计费/)
  assert.match(updater, /• 缩短页面初次渲染耗时/)
  assert.doesNotMatch(updater, /建立增量架构|门禁|baseline\.json/)
})

test("破坏性变更即使来自 refactor! 也会保留在重要变更分组，feat! 保留徽章", () => {
  const commits = parseCommitLog([
    "aaaa111\x1frefactor!: 移除旧版配置文件字段\x1e",
    "bbbb222\x1ffeat!: 默认开启自动密钥校验\x1e",
  ].join("\n"))

  const md = buildReleaseNotes({
    version: "0.2.0",
    tag: "v0.2.0",
    date: "2026-12-13",
    commits,
    assets: [],
  })

  assert.match(md, /### ⚠️ 重要变更 · Breaking Changes\n\n- ⚠️ \*\*破坏性变更\*\* · 移除旧版配置文件字段/)
  assert.match(md, /### ✨ 新功能 · Features\n\n- ⚠️ \*\*破坏性变更\*\* · 默认开启自动密钥校验/)
})

test("手写版本说明文件（manualNotes）可覆盖正文与弹窗摘要，并保留下载表与校验信息", () => {
  const manualNotes = [
    "# Jolu v0.1.30",
    "",
    "### ✨ 本次亮点",
    "- 新增模型路由高并发稳态保护，高峰期不再误报错",
    "- 优化账号页面响应速度，切换平台更流畅",
  ].join("\n")

  const commits = parseCommitLog([
    "aaaa111\x1ffeat: 内部代码整理与契约测试\x1e",
  ].join("\n"))

  const md = buildReleaseNotes({
    version: "0.1.30",
    tag: "v0.1.30",
    prevTag: "v0.1.29",
    date: "2026-12-13",
    commits,
    assets: [],
    manualNotes,
  })

  assert.match(md, /^## Jolu v0\.1\.30（2026-12-13）\n\n### ✨ 本次亮点/)
  assert.doesNotMatch(md, /^# Jolu v0\.1\.30$/m)
  assert.doesNotMatch(md, /内部代码整理与契约测试/)
  assert.match(md, /### 📥 下载与安装 · Downloads/)
  assert.match(md, /\*\*完整变更记录 · Full Changelog\*\*: https:\/\/github\.com\/meilule\/Jolu\/compare\/v0\.1\.29\.\.\.v0\.1\.30/)

  const updater = buildUpdaterNotes(commits, "v0.1.30", { manualNotes })
  assert.equal(
    updater,
    "• 新增模型路由高并发稳态保护，高峰期不再误报错\n• 优化账号页面响应速度，切换平台更流畅",
  )
})
