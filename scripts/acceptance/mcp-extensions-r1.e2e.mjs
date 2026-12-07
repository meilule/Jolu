// M-01 ~ M-07 扩展与工具（Skills + MCP 工具 1 / 1.5 / 2 / 3 期）端到端浏览器验收（全合成快照桩，零真实配置文件访问）：
// 覆盖侧栏「扩展与工具」合并入口、页头页签切换零串台、M-01 列表、M-02 右侧浮层抽屉零挤压与变量拦截
// （ZCode / Kimi Code / Antigravity）、M-03 本机导入与明文密钥转引用、M-04 深色主题与改动预览 Diff、
// 冲突处理与启停保留目标、项目范围下无项目文件的 Agent 不可选、汇聚弹窗的 12 家接入与按需发现标注。
import assert from "node:assert/strict"
import { createRequire } from "node:module"
import { mkdir } from "node:fs/promises"
import { resolve } from "node:path"

const require = createRequire(import.meta.url)
const { chromium } = require(require.resolve("playwright-core", { paths: [resolve("output/acceptance/node")] }))
const base = process.env.JOLU_PREVIEW_URL || "http://127.0.0.1:5198"
assert.ok(["localhost", "127.0.0.1", "[::1]"].includes(new URL(base).hostname))
const output = resolve("output/acceptance/mcp-extensions-r1")
await mkdir(output, { recursive: true })

const browser = await chromium.launch({ channel: "msedge", headless: true })
const page = await browser.newPage({ viewport: { width: 1280, height: 900 } })
const errors = []
const noise = (text) => /WebSocket|\[vite\]|Failed to load resource/.test(text)

page.on("pageerror", (err) => errors.push(err.message))
page.on("console", (msg) => { if (msg.type() === "error" && !noise(msg.text())) errors.push(msg.text()) })

const shot = async (name) => {
  await page.waitForTimeout(300)
  await page.screenshot({ path: resolve(output, name) })
}

try {
  await page.route("**/snapshot-check*", (r) => r.fulfill({
    contentType: "text/html",
    body: `<!doctype html><html><head><meta charset="UTF-8"></head><body><div id="root"></div><script type="module">
import RefreshRuntime from '/@react-refresh'; RefreshRuntime.injectIntoGlobalHook(window);
window.$RefreshReg$=()=>{}; window.$RefreshSig$=()=>type=>type; window.__vite_plugin_react_preamble_installed__=true;
await import('/src/snapshot/entry.tsx');</script></body></html>`,
  }))

  await page.goto(`${base}/snapshot-check`)
  const nav = page.locator('aside[aria-label="主导航"]')
  await nav.waitFor({ timeout: 15000 })

  // 1. 进入「扩展与工具」，默认 Skills 页签，验证页头按钮无串台
  await nav.getByRole("button", { name: "扩展与工具", exact: true }).click()
  const headerTabs = page.locator("[data-jolu-header-tabs]")
  const headerActions = page.locator("[data-jolu-header-actions]")
  await headerTabs.getByRole("button", { name: "Skills" }).waitFor()
  await headerTabs.getByRole("button", { name: "MCP 工具" }).waitFor()
  assert.equal(await headerActions.getByRole("button", { name: "新建 Skill" }).count(), 1, "Skills 页签应显示新建 Skill")
  assert.equal(await headerActions.getByRole("button", { name: "添加 MCP" }).count(), 0, "Skills 页签不应串台 MCP 按钮")

  // 2. 切到「MCP 工具」页签（M-01 浅色）
  await headerTabs.getByRole("button", { name: "MCP 工具" }).click()
  await page.locator("[data-mcp-list]").waitFor()
  assert.equal(await headerActions.getByRole("button", { name: "添加 MCP" }).count(), 1, "MCP 页签应显示添加 MCP")
  assert.equal(await headerActions.getByRole("button", { name: "从本机导入" }).count(), 1, "MCP 页签应显示从本机导入")
  assert.equal(await headerActions.getByRole("button", { name: "新建 Skill" }).count(), 0, "MCP 页签不应串台 Skills 按钮")
  for (const name of ["jolu-search", "context7", "linear", "postgres-readonly", "filesystem-docs"]) {
    assert.ok(await page.getByText(name, { exact: true }).first().isVisible(), `列表应显示 ${name}`)
  }
  await shot("01-mcp-list-light-m01.png")

  // 3. 记录底层列表宽度，点 context7 打开右侧浮层抽屉（M-02），验证零挤压 + ZCode 禁用
  const listBefore = await page.locator("[data-mcp-list]").boundingBox()
  await page.getByText("context7", { exact: true }).first().click()
  const dialog = page.getByRole("dialog", { name: "配置 context7" })
  await dialog.waitFor()
  await page.waitForTimeout(320)
  const listAfter = await page.locator("[data-mcp-list]").boundingBox()
  assert.ok(listBefore && listAfter && Math.abs(listBefore.width - listAfter.width) < 1, "右侧浮层抽屉不得挤压底层列表宽度")
  assert.ok(await dialog.getByText("不支持变量").first().isVisible(), "含变量引用时应标记不支持变量")
  assert.equal(await dialog.getByText("不支持变量").count(), 3, "ZCode、Kimi Code、Antigravity 没有变量语法，应各标一次不支持变量")
  await shot("02-mcp-drawer-config-m02.png")

  // 4. 同抽屉切到「改动预览」并验证深色模式（M-04）
  await dialog.getByText("查看 Diff ›").click()
  await dialog.getByText("写入前自动备份").waitFor()
  await page.evaluate(() => document.documentElement.classList.add("dark"))
  await shot("03-mcp-drawer-diff-dark-m04.png")
  await page.evaluate(() => document.documentElement.classList.remove("dark"))
  await dialog.getByRole("button", { name: "关闭抽屉" }).click()
  await page.waitForTimeout(260)

  // 5. 测试本机导入弹窗（M-03）：导入 playwright + memory-graph（保留 github 需手动处理状态）
  await headerActions.getByRole("button", { name: "从本机导入" }).click()
  const importDlg = page.getByRole("dialog")
  await importDlg.getByText("playwright").waitFor()
  await importDlg.getByText("需手动处理").waitFor()
  await shot("04-mcp-import-dialog-m03.png")
  await importDlg.getByRole("button", { name: "导入 2 项" }).click()
  await page.getByText("playwright", { exact: true }).first().waitFor()

  // 6. 测试处理冲突（postgres-readonly → 覆盖同步），待留意清零并切回「可用子工具」汇总卡
  await page.getByText("postgres-readonly", { exact: true }).first().click()
  const conflictDlg = page.getByRole("dialog", { name: "配置 postgres-readonly" })
  await conflictDlg.getByRole("button", { name: "覆盖同步" }).click()
  await conflictDlg.getByRole("button", { name: "关闭抽屉" }).click()
  await page.waitForTimeout(260)
  assert.ok(await page.getByText("可用子工具").isVisible(), "覆盖同步清零待留意后应显示可用子工具汇总卡")

  // 6.2 测试开启网关汇聚（M-05）、抽屉「范围与子工具」（M-06）与汇聚接入弹窗（M-07）
  const hubBar = page.locator("[data-mcp-hub-bar]")
  await hubBar.getByRole("switch", { name: "开启网关汇聚" }).click()
  await hubBar.getByText(/运行中 · \d+ 个共享进程/).waitFor()
  await page.getByText("网关汇聚", { exact: true }).first().waitFor()
  await page.getByText("保持直连", { exact: true }).first().waitFor()
  await shot("06-mcp-hub-on-m05.png")

  // 打开 postgres-readonly → 范围与子工具（M-06）：验证项目芯片、子工具筛选与屏蔽切换
  await page.getByText("postgres-readonly", { exact: true }).first().click()
  const pgDlg = page.getByRole("dialog", { name: "配置 postgres-readonly" })
  await pgDlg.waitFor()
  assert.equal(await pgDlg.getByText("不支持项目").count(), 2, "项目范围下 WorkBuddy 与 Qoder CN 应标为不支持项目")
  await pgDlg.getByRole("button", { name: /范围与子工具/ }).click()
  await pgDlg.locator("[data-mcp-tool-list]").waitFor()
  assert.ok(await pgDlg.getByText("D:/develop/Jolu").isVisible(), "应显示已绑定的项目目录芯片")
  assert.ok(await pgDlg.getByText("drop_table").isVisible(), "应显示子工具 drop_table")
  await pgDlg.getByRole("switch", { name: "启用子工具 execute_write" }).click()
  await shot("07-mcp-scope-tools-m06.png")
  await pgDlg.getByRole("button", { name: "关闭抽屉" }).click()
  await page.waitForTimeout(240)

  // 打开网关汇聚接入与进程状态弹窗（M-07）：核对 12 家接入、按需发现标注与共享进程，并测关闭切回直连
  await hubBar.getByRole("button", { name: /接入状态/ }).click()
  const hubDlg = page.getByRole("dialog")
  await hubDlg.getByText("Agent 汇聚接入（12 / 12）").waitFor()
  await hubDlg.getByText("ZCode").waitFor()
  await hubDlg.getByText("Kimi Code").waitFor()
  // Gemini CLI 拿到 18 个工具 > 10：按需发现；Claude Code / Codex / Pi / Antigravity 自带工具搜索
  await hubDlg.locator('[data-mcp-discovery="on_demand"]').first().waitFor()
  assert.equal(await hubDlg.locator('[data-mcp-discovery="native"]').count(), 4, "四家自带工具搜索的 Agent 应标出")
  await hubDlg.getByText("后台共享进程与工具探测").waitFor()
  await shot("08-mcp-hub-modal-m07.png")
  await hubDlg.getByRole("button", { name: "关闭并切回直连" }).click()
  await hubBar.getByText("未开启 · 默认直连").waitFor()

  // 6.5 测试「添加 MCP」粘贴官方 JSON 自动识别拆分与一键转环境变量引用
  await headerActions.getByRole("button", { name: "添加 MCP" }).click()
  const addDlg = page.getByRole("dialog", { name: "添加 MCP 工具" })
  await addDlg.waitFor()
  await addDlg.getByRole("button", { name: "粘贴框" }).click()
  const pasteBox = addDlg.getByLabel("粘贴 MCP JSON 配置")
  await pasteBox.fill(JSON.stringify({
    mcpServers: {
      "brave-search": {
        command: "npx",
        args: ["-y", "@modelcontextprotocol/server-brave-search"],
        env: { BRAVE_API_KEY: "BSA-demo-plaintext" },
      },
    },
  }, null, 2))
  await addDlg.getByRole("button", { name: "识别并填入" }).click()
  assert.equal(await addDlg.locator("#mcp-name-input").inputValue(), "brave-search", "应自动填入名称")
  assert.equal(await addDlg.locator("#mcp-cmd-input").inputValue(), "npx", "应自动填入命令")
  assert.equal(await addDlg.locator("#mcp-args-input").inputValue(), "-y @modelcontextprotocol/server-brave-search", "应自动填入参数")
  await addDlg.getByRole("button", { name: /一键转为/ }).click()
  await shot("05-mcp-add-smart-paste.png")
  await addDlg.getByRole("button", { name: "关闭抽屉" }).click()
  await page.waitForTimeout(240)

  // 7. 切到灵动岛页回归：页头不能残留扩展与工具页签或 MCP 按钮
  await nav.getByRole("button", { name: "灵动岛", exact: true }).click()
  await page.getByText("显示桌面灵动岛").first().waitFor()
  assert.equal(await headerActions.getByRole("button", { name: "添加 MCP" }).count(), 0, "切走后页头不能残留添加 MCP")
  assert.equal(await headerTabs.getByRole("button", { name: "MCP 工具" }).count(), 0, "切走后页头不能残留 MCP 页签")

  const unknown = await page.evaluate(() => window.__SNAPSHOT_UNKNOWN__ ?? [])
  assert.deepEqual(unknown, [], `存在未注册的快照命令：${unknown.join(", ")}`)
  assert.deepEqual(errors, [], `浏览器控制台或运行时出现错误：\n${errors.join("\n")}`)
  console.log(`通过：M-01~M-07 扩展与工具（1 / 1.5 / 2 / 3 期）全部 8 张交互截图与断言通过，见 ${output}`)
} finally {
  await browser.close()
}
