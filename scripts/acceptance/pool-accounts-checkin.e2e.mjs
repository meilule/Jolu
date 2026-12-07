// S-01~S-06 + 融合 I-Fusion 端到端浏览器交互验收（全合成快照桩，零真实账号与本机文件访问）：
// 覆盖 5 页签极简模型池、3 步组合编辑页、账号管理 3D 翻面竖卡、零配置新建/本机导入、一键签到竖版礼券与圆章自动签到、跨页跳转、浅深色与减少动效。
import assert from "node:assert/strict"
import { createRequire } from "node:module"
import { mkdir } from "node:fs/promises"
import { resolve } from "node:path"

const require = createRequire(import.meta.url)
const { chromium } = require(require.resolve("playwright-core", { paths: [resolve("output/acceptance/node")] }))
const base = process.env.JOLU_PREVIEW_URL || "http://127.0.0.1:5199"
assert.ok(["localhost", "127.0.0.1", "[::1]"].includes(new URL(base).hostname))
const output = resolve("output/acceptance/s01-s06-fusion")
await mkdir(output, { recursive: true })

const browser = await chromium.launch({ channel: "msedge", headless: true })
const page = await browser.newPage({ viewport: { width: 1360, height: 960 } })
const errors = []
const noise = (text) => /WebSocket|\[vite\]|Failed to load resource/.test(text)

page.on("pageerror", (err) => errors.push(err.message))
page.on("console", (msg) => { if (msg.type() === "error" && !noise(msg.text())) errors.push(msg.text()) })

const shot = async (name) => {
  await page.waitForTimeout(350)
  await page.screenshot({ path: resolve(output, name) })
}

const visible = async (text) => {
  const loc = page.getByText(text).first()
  await loc.scrollIntoViewIfNeeded().catch(() => {})
  assert.ok(await loc.isVisible(), `页面未显示预期文案：${text}`)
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

  // ── 1. 模型路由 → 模型池（S-01 浅色 + S-03 3步组合页 + S-05 ① 选模型弹窗） ──
  await nav.getByRole("button", { name: "模型路由", exact: true }).click()
  await page.getByRole("tab", { name: "模型池" }).click()
  await page.getByText("已接入厂商").waitFor()
  assert.equal(await page.getByRole("tab", { name: "路由分组" }).count(), 0, "路由分组页签已合并移除")
  assert.equal(await page.locator('[data-model-pool] button[aria-expanded="true"]').count(), 0, "已接入厂商默认全部收起")
  for (const text of ["日常主力", "group/coding", "DeepSeek", "3 把 Key 自动轮替", "先用免费 Start Plan"]) {
    await visible(text)
  }

  // 验证点击收起的厂商头部可展开并可见内部通道与「拉取模型」按钮，再次点击可收起并重新展开
  await page.locator('[data-model-pool] button[aria-expanded="false"]').first().click()
  await page.waitForTimeout(260)
  assert.equal(await page.locator('[data-model-pool] button[aria-expanded="true"]').count(), 1, "点击收起的厂商头部应可展开")
  for (const text of ["主用 Key", "备用 Key", "免费赠送 Key", "拉取模型"]) {
    await visible(text)
  }
  await shot("01-pool-light-s01.png")

  const firstPoolHeader = page.locator('[data-model-pool] button[aria-expanded="true"]').first()
  await firstPoolHeader.click()
  await page.waitForTimeout(260)
  assert.equal(await page.locator('[data-model-pool] button[aria-expanded="true"]').count(), 0, "点击已展开厂商头部应可收起")
  await page.locator('[data-model-pool] button[aria-expanded="false"]').first().click()
  await page.waitForTimeout(260)
  assert.equal(await page.locator('[data-model-pool] button[aria-expanded="true"]').count(), 1, "再次点击厂商头部应重新展开")

  // 测试池内「优先用它」「立即恢复」与行内手动添加模型
  await page.getByRole("button", { name: "立即恢复" }).click()
  await page.getByRole("button", { name: "优先用它" }).first().click()
  const manualInput = page.getByLabel("向 DeepSeek 手动添加模型")
  await manualInput.fill("deepseek-v4-lite")
  await manualInput.press("Enter")
  await page.getByText("deepseek-v4-lite").first().waitFor()

  // 进入 S-03 2 级组合编辑页 + 打开 S-05 ① 添加模型弹窗
  await page.getByRole("button", { name: "编辑", exact: true }).first().click()
  await page.getByText("编辑模型组合 · 日常主力").waitFor()
  for (const text of ["1 · 组合名称", "2 · 怎么使用里面的模型？", "按顺序兜底", "余量多先用", "按难易自动省钱", "3 · 包含的模型与先后顺序", "菜单里只显示这个组合"]) {
    await visible(text)
  }
  await shot("02-group-editor-s03.png")

  await page.getByRole("button", { name: "添加模型" }).click()
  await page.getByText("选择加入「日常主力」的模型").waitFor()
  await shot("03-group-member-picker-s05.png")
  await page.getByRole("button", { name: "完成", exact: true }).click()
  await page.getByRole("button", { name: "返回模型池" }).click()
  await page.getByText("已接入厂商").waitFor()

  // 切深色主题对照 S-02
  await page.evaluate(() => document.documentElement.classList.add("dark"))
  await shot("04-pool-dark-s02.png")
  await page.evaluate(() => document.documentElement.classList.remove("dark"))

  // ── 2. 供应商 → 新建连接 / 本机导入 / 账号管理 3D 翻面竖卡（S-04 ~ S-06） ──
  await nav.getByRole("button", { name: "供应商", exact: true }).click()
  await page.getByRole("heading", { name: "连接你的 AI 工具" }).waitFor()

  // S-05 ③ 从本机导入零配置自动入池勾选
  await page.getByRole("button", { name: "从本机导入" }).click()
  await page.getByText("导入后直接加入模型池并拉取模型（同厂商自动合并）").waitFor()
  await shot("05-import-dialog-s05.png")
  await page.getByRole("button", { name: "取消" }).click()

  // 切到账号管理：验证 3D 竖卡封面、入池状态筛选与原地翻面
  await page.getByRole("tab", { name: "账号管理" }).click()
  await page.getByRole("group", { name: "模型池状态" }).waitFor()
  await shot("06-accounts-front-s04.png")

  // 翻开两张不同类型卡片对比背面档案（订阅卡 + API Key 卡）
  const flipButtons = page.locator('button:has-text("翻面")')
  const flipCount = await flipButtons.count()
  assert.ok(flipCount >= 2, "至少有两张可翻转的竖版账号卡")
  await flipButtons.nth(0).click()
  await flipButtons.nth(1).click()
  await page.waitForTimeout(450)
  await shot("07-accounts-flipped-s04.png")

  // 点铅笔打开 S-06 ① 编辑连接完整弹窗（默认折叠的计费摘要行 + 精简模型池条 + 展开核对）
  await page.getByLabel("编辑连接").first().click()
  await page.getByText("编辑已保存的连接").waitFor()
  for (const text of ["费用计费", "展开设置", "参与模型池", "去模型池管理 →"]) await visible(text)
  await shot("08-account-edit-s06.png")

  // 测试跨页深链：从编辑连接弹窗点「去模型池管理 →」直达模型路由 → 模型池！
  await page.getByRole("button", { name: "去模型池管理 →" }).click()
  await page.getByText("已接入厂商").waitFor()

  // 回到账号管理测试新建连接弹窗（S-05 ②）与批量入池条（S-06 ②）
  await nav.getByRole("button", { name: "供应商", exact: true }).click()
  await page.getByRole("tab", { name: "账号管理" }).click()
  await page.getByRole("button", { name: "批量管理" }).click()
  for (const text of ["加入模型池", "移出模型池"]) await visible(text)
  await shot("09-accounts-batch-s06.png")
  await page.getByLabel("取消选择").click()

  await page.getByRole("button", { name: "添加账号" }).first().click()
  await page.getByText(/保存后.*加入模型池/).waitFor()
  await shot("10-connect-dialog-s05.png")
  await page.getByRole("button", { name: "取消" }).click()

  // ── 3. 一键签到（融合 I-Fusion 竖版礼券 + 圆章落印 + 自动签到 + 日志舱） ──
  await nav.getByRole("button", { name: "一键签到", exact: true }).click()
  await page.getByText("签到与自动巡检日志").waitFor()
  for (const text of ["自动签到", "一键盖章", "添加签到账号", "去 ZCode 客户端领取"]) await visible(text)
  await shot("11-checkin-fusion-light.png")

  // 点击一键盖章，验证待签礼券落印变成「已盖章」圆章！
  const claimAllBtn = page.getByRole("button", { name: /一键盖章/ })
  if (await claimAllBtn.isEnabled()) {
    await claimAllBtn.click()
    await page.waitForTimeout(500)
  }
  await visible("已盖章")
  await shot("12-checkin-stamped.png")

  // 验证减少动效 + 深色模式在一键签到与账号管理下均正常渲染无报错
  await page.evaluate(() => {
    document.documentElement.classList.add("dark", "reduce-motion")
  })
  await shot("13-checkin-dark-reduced-motion.png")

  // 回归校验：离开保活的一键签到页切到「灵动岛」后，一键签到的页头按钮不得串台残留
  await page.evaluate(() => {
    document.documentElement.classList.remove("dark", "reduce-motion")
  })
  await nav.getByRole("button", { name: "灵动岛", exact: true }).click()
  await page.getByText("显示灵动岛").waitFor()
  const headerActions = page.locator("[data-jolu-header-actions]")
  assert.equal(await headerActions.getByRole("button", { name: "添加账号" }).count(), 0, "灵动岛页头不应残留一键签到的「添加账号」按钮")
  assert.equal(await headerActions.getByLabel("刷新签到状态").count(), 0, "灵动岛页头不应残留一键签到的「刷新签到状态」按钮")
  assert.equal(await headerActions.getByRole("button", { name: "重新读取" }).count(), 1, "灵动岛页头应正常保留自己的「重新读取」按钮")

  const unknown = await page.evaluate(() => window.__SNAPSHOT_UNKNOWN__ ?? [])
  assert.deepEqual(unknown, [], `存在未注册的快照命令：${unknown.join(", ")}`)
  assert.deepEqual(errors, [], `浏览器控制台或运行时出现错误：\n${errors.join("\n")}`)
  console.log(`通过：S-01~S-06 与融合 I-Fusion 全部 13 张交互截图与断言通过，见 ${output}`)
} finally {
  await browser.close()
}
