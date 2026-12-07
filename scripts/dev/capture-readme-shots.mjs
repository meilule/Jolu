#!/usr/bin/env node
/**
 * README 产品截图生成器：只打开静态脱敏快照 `output/jolu-ui-snapshot.html`，
 * 用无头 Chromium + Node 内建 WebSocket CDP 批量截取新版主窗口与灵动岛截图写入 `docs/assets/readme/`。
 *
 * 用法（仓库根目录）：
 *   pnpm snapshot && node scripts/dev/capture-readme-shots.mjs
 *   node scripts/dev/capture-readme-shots.mjs --only panel-mcp,island-capsule
 */
import { spawn } from "node:child_process"
import { existsSync } from "node:fs"
import { mkdir, rm, writeFile } from "node:fs/promises"
import { dirname, join, resolve } from "node:path"
import { fileURLToPath, pathToFileURL } from "node:url"
import { findChrome } from "../installer-art/find-chrome.mjs"

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..")
const HTML = resolve(ROOT, "output/jolu-ui-snapshot.html")
const OUT = resolve(ROOT, "docs/assets/readme")
const PROFILE = resolve(ROOT, "output/.readme-shot-chrome")

if (!existsSync(HTML)) throw new Error(`先构建脱敏快照：pnpm snapshot（缺少 ${HTML}）`)
const CHROME = findChrome()

const onlyIdx = process.argv.indexOf("--only")
const onlySet = onlyIdx >= 0 && process.argv[onlyIdx + 1]
  ? new Set(process.argv[onlyIdx + 1].split(",").map((s) => s.trim()).filter(Boolean))
  : null
const want = (name) => !onlySet || onlySet.has(name)

await mkdir(OUT, { recursive: true })
await rm(PROFILE, { recursive: true, force: true })

const port = 9341
const chrome = spawn(CHROME, [
  "--headless=new",
  `--remote-debugging-port=${port}`,
  `--user-data-dir=${PROFILE}`,
  "--allow-file-access-from-files",
  "--hide-scrollbars",
  "--force-device-scale-factor=2",
  "--window-size=1440,1080",
  "about:blank",
], { stdio: ["ignore", "pipe", "pipe"] })

const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

async function fetchJson(pathname) {
  for (let i = 0; i < 60; i++) {
    try {
      const res = await fetch(`http://127.0.0.1:${port}${pathname}`)
      if (res.ok) return res.json()
    } catch { /* wait for CDP */ }
    await sleep(200)
  }
  throw new Error(`CDP 未就绪：${pathname}`)
}

const targets = await fetchJson("/json/list")
const pageTarget = targets.find((t) => t.type === "page")
if (!pageTarget) throw new Error("没有可用的页面目标")

const ws = new WebSocket(pageTarget.webSocketDebuggerUrl)
let nextId = 1
const pending = new Map()
const errors = []

ws.addEventListener("message", (event) => {
  const msg = JSON.parse(event.data)
  if (msg.id && pending.has(msg.id)) {
    const { resolve: done, reject } = pending.get(msg.id)
    pending.delete(msg.id)
    if (msg.error) reject(new Error(JSON.stringify(msg.error)))
    else done(msg.result)
    return
  }
  if (msg.method === "Runtime.exceptionThrown") {
    const d = msg.params.exceptionDetails
    errors.push(d.exception?.description ?? d.text)
  }
  if (msg.method === "Runtime.consoleAPICalled" && msg.params.type === "error") {
    errors.push(msg.params.args.map((a) => a.value ?? a.description ?? a.type).join(" "))
  }
})

const send = (method, params = {}) => new Promise((done, reject) => {
  const id = nextId++
  pending.set(id, { resolve: done, reject })
  ws.send(JSON.stringify({ id, method, params }))
})

await new Promise((done, reject) => {
  ws.addEventListener("open", done, { once: true })
  ws.addEventListener("error", reject, { once: true })
})

await send("Runtime.enable")
await send("Page.enable")
await send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 1080, deviceScaleFactor: 2, mobile: false })
await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: "reduce" }] })

const evalJs = async (expression) => {
  const res = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true })
  if (res.exceptionDetails) throw new Error(`${res.exceptionDetails.text} :: ${expression}`)
  return res.result.value
}

async function clickNode(selectorOrMatcher) {
  return evalJs(`(() => {
    const node = (${selectorOrMatcher})();
    if (!node) return false;
    const box = node.getBoundingClientRect();
    const opts = { bubbles: true, cancelable: true, clientX: box.x + box.width / 2, clientY: box.y + box.height / 2, pointerId: 1, pointerType: "mouse", isPrimary: true, button: 0, buttons: 1 };
    node.dispatchEvent(new PointerEvent("pointerdown", opts));
    node.dispatchEvent(new PointerEvent("pointerup", { ...opts, buttons: 0 }));
    node.click();
    return true;
  })()`)
}

async function clickText(label, scope = "document") {
  return clickNode(`() => {
    const root = ${scope === "document" ? "document" : `document.querySelector(${JSON.stringify(scope)})`};
    if (!root) return null;
    const nodes = [...root.querySelectorAll('button, [role="tab"], [role="radio"], a')];
    return nodes.find((n) => n.textContent.trim() === ${JSON.stringify(label)}) ?? null;
  }`)
}

async function setTheme(dark) {
  await evalJs(`(() => {
    const isDark = document.documentElement.classList.contains("dark");
    if (isDark === ${Boolean(dark)}) return;
    const btn = document.querySelector('[aria-label="切换到深色"]') ?? document.querySelector('[aria-label="切换到浅色"]');
    btn?.click();
  })()`)
  await sleep(500)
}

async function setMode(label) {
  const ok = await clickText(label, '[aria-label="窗口类型"]')
  if (!ok) throw new Error(`切换窗口类型失败：${label}`)
  await sleep(900)
}

async function navPanel(label) {
  const ok = await clickText(label, '[aria-label="主导航"]')
  if (!ok) throw new Error(`找不到侧栏导航：${label}`)
  await sleep(1100)
}

async function captureClip(name, rect, { transparent = true } = {}) {
  if (transparent) {
    await send("Emulation.setDefaultBackgroundColorOverride", { color: { r: 0, g: 0, b: 0, a: 0 } })
  } else {
    await send("Emulation.setDefaultBackgroundColorOverride")
  }
  const { data } = await send("Page.captureScreenshot", {
    format: "png",
    captureBeyondViewport: true,
    clip: { x: rect.x, y: rect.y, width: rect.width, height: rect.height, scale: 1 },
  })
  const buf = Buffer.from(data, "base64")
  const outPath = join(OUT, `${name}.png`)
  await writeFile(outPath, buf)
  const w = buf.readUInt32BE(16)
  const h = buf.readUInt32BE(20)
  console.log(`ok  ${name.padEnd(32)} ${w}x${h}  ${(buf.length / 1024).toFixed(0)} KB`)
}

async function capturePanel(name) {
  if (!want(name)) return
  const rect = await evalJs(`(() => {
    const el = document.querySelector('[data-panel-opening]');
    if (!el) return null;
    el.scrollIntoView({ block: 'center', inline: 'center' });
    const r = el.getBoundingClientRect();
    return { x: Math.round(r.x), y: Math.round(r.y), width: Math.round(r.width), height: Math.round(r.height) };
  })()`)
  if (!rect) throw new Error(`找不到主面板容器：[data-panel-opening] (${name})`)
  await evalJs(`document.documentElement.setAttribute("data-capture-transparent", "1")`)
  await sleep(120)
  try {
    await captureClip(name, rect, { transparent: true })
  } finally {
    await evalJs(`document.documentElement.removeAttribute("data-capture-transparent")`)
  }
}

async function captureIsland(name, style, expanded, dark, extra = null) {
  if (!want(name)) return
  await setTheme(dark)
  const styleLabel = style === "classic" ? "经典" : "胶囊"
  await clickText(styleLabel, '[aria-label="灵动岛样式"]')
  await sleep(900)

  const targetSel = style === "capsule" ? `[data-capsule-island]` : `.island-shell`

  if (expanded) {
    const toggled = await evalJs(`(() => {
      const target = document.querySelector(${JSON.stringify(targetSel)});
      if (!target) return false;
      target.dispatchEvent(new MouseEvent('dblclick', { bubbles: true, cancelable: true }));
      return true;
    })()`)
    if (!toggled) throw new Error(`展开灵动岛失败：${name}`)
    await sleep(1000)
  }

  if (extra === "controls") {
    const ok = await clickNode(`() => document.querySelector('${targetSel} [aria-label="窗口控制"]')`)
    if (!ok) throw new Error(`打开内置窗口控制面失败：${name}`)
    await sleep(600)
  } else if (extra === "connections") {
    const ok = await clickNode(`() => document.querySelector('${targetSel} [aria-label="切换显示连接"]')`)
    if (!ok) throw new Error(`打开内嵌连接抽屉失败：${name}`)
    await sleep(600)
  }

  await evalJs(`document.documentElement.setAttribute("data-capture-transparent", "1")`)
  await sleep(150)

  const rect = await evalJs(`(() => {
    const el = document.querySelector(${JSON.stringify(targetSel)});
    if (!el) return null;
    const r = el.getBoundingClientRect();
    let left = r.left, top = r.top, right = r.right, bottom = r.bottom;
    if (${JSON.stringify(style)} === "capsule") {
      const bubble = el.querySelector('.cap-bubble-content');
      if (bubble && getComputedStyle(bubble).display !== "none") {
        const b = bubble.getBoundingClientRect();
        if (b.width > 0 && b.height > 0) {
          left = Math.min(left, b.left);
          top = Math.min(top, b.top);
          right = Math.max(right, b.right);
          bottom = Math.max(bottom, b.bottom);
        }
      }
    }
    const pad = ${style === "capsule" ? (expanded ? 28 : 22) : 24};
    return {
      x: Math.max(0, Math.floor(left - pad)),
      y: Math.max(0, Math.floor(top - pad)),
      width: Math.ceil(right - left + pad * 2),
      height: Math.ceil(bottom - top + pad * 2),
    };
  })()`)
  if (!rect) throw new Error(`找不到灵动岛元素：${name}`)

  try {
    await captureClip(name, rect, { transparent: true })
  } finally {
    await evalJs(`document.documentElement.removeAttribute("data-capture-transparent")`)
    if (extra === "controls") {
      await clickText("返回看板", targetSel)
      await sleep(400)
    } else if (extra === "connections") {
      await clickNode(`() => document.querySelector('${targetSel} [aria-label="切换显示连接"]')`)
      await sleep(400)
    }
    if (expanded) {
      await evalJs(`(() => {
        const target = document.querySelector(${JSON.stringify(targetSel)});
        target?.dispatchEvent(new MouseEvent('dblclick', { bubbles: true, cancelable: true }));
      })()`)
      await sleep(600)
    }
  }
}

try {
  await send("Page.navigate", { url: pathToFileURL(HTML).href })
  await sleep(2200)

  // 注入透明截图辅助样式 + 给胶囊舞台一个明确画布尺寸
  await evalJs(`(() => {
    const style = document.createElement("style");
    style.textContent = \`
      .island-stage { overflow: visible !important; min-height: 1240px !important; }
      .island-stage-shell[data-style="capsule"] { width: 560px; height: 1200px; }
      html[data-capture-transparent="1"],
      html[data-capture-transparent="1"] body,
      html[data-capture-transparent="1"] #root > div,
      html[data-capture-transparent="1"] .island-stage {
        background: transparent !important;
        background-image: none !important;
        border-color: transparent !important;
        box-shadow: none !important;
      }
      html[data-capture-transparent="1"] div:has(> div > [data-bot-orb-stage]) {
        background: transparent !important;
        background-image: none !important;
        border-color: transparent !important;
        box-shadow: none !important;
      }
      html[data-capture-transparent="1"] div:has(> div > [data-bot-orb-stage]) > div:not(:has([data-bot-orb-stage])) {
        visibility: hidden !important;
      }
      html[data-capture-transparent="1"] #root > div > header {
        visibility: hidden !important;
      }
    \`;
    document.head.appendChild(style);
  })()`)

  // ── 1. 主面板（浅色） ──
  await setMode("主面板")
  await setTheme(false)

  await navPanel("灵动岛")
  await capturePanel("panel-island")
  if (want("panel-island-studio") || want("panel-island-orb")) {
    const ok = await clickText("进入胶囊设置", "[data-panel-opening]")
    if (!ok) throw new Error("找不到「进入胶囊设置」入口")
    await sleep(900)
    await capturePanel("panel-island-studio")
    if (want("panel-island-orb")) {
      const okOrb = await clickText("独立圆球", '[aria-label="胶囊灵动岛设置分组"]')
      if (!okOrb) throw new Error("找不到「独立圆球」页签")
      await sleep(900)
      await capturePanel("panel-island-orb")
    }
    await clickNode(`() => [...document.querySelectorAll('[data-panel-opening] button')].find((b) => b.textContent.includes("返回灵动岛") || b.textContent.trim() === "返回") ?? null`)
    await sleep(500)
  }

  await navPanel("供应商")
  await capturePanel("panel-providers")

  await navPanel("一键签到")
  await capturePanel("panel-checkin")

  await navPanel("用量统计")
  await capturePanel("panel-usage")

  await navPanel("会话线程")
  await capturePanel("panel-sessions")

  await navPanel("自动化")
  await capturePanel("panel-automation")
  if (want("automation-wait")) {
    const opened = await clickNode(`() => {
      const btns = [...document.querySelectorAll('[data-panel-opening] button, [data-panel-opening] tr')];
      return btns.find((n) => n.textContent.includes("完善登录页面")) ?? null;
    }`)
    if (!opened) throw new Error("找不到等待额度任务「完善登录页面」")
    await sleep(900)
    await capturePanel("automation-wait")
    await clickText("返回任务", "[data-panel-opening]")
    await sleep(400)
  }

  await navPanel("扩展与工具")
  await clickText("Skills", "[data-panel-opening]")
  await sleep(800)
  await capturePanel("panel-skills")

  if (want("panel-mcp")) {
    const ok = await clickText("MCP 工具", "[data-panel-opening]")
    if (!ok) throw new Error("找不到「MCP 工具」页签")
    await sleep(900)
    await capturePanel("panel-mcp")
  }

  await navPanel("Agent")
  await capturePanel("panel-agents")

  await navPanel("模型路由")
  await clickText("概览", "[data-panel-opening]")
  await sleep(900)
  await capturePanel("gateway-overview")

  if (want("gateway-session") || want("gateway-session-dark")) {
    const opened = await clickNode(`() => {
      const btns = [...document.querySelectorAll('[data-panel-opening] main button')];
      return btns.find((b) => b.textContent.includes("排查缓存") || b.textContent.includes("168.4K")) ?? null;
    }`)
    if (!opened) throw new Error("找不到模型路由活跃会话行")
    await sleep(900)
    await capturePanel("gateway-session")
    if (want("gateway-session-dark")) {
      await setTheme(true)
      await sleep(500)
      await capturePanel("gateway-session-dark")
      await setTheme(false)
      await sleep(400)
    }
    await clickNode(`() => [...document.querySelectorAll('[data-panel-opening] button')].find((b) => b.textContent.includes("运行概览") || b.textContent.includes("返回概览")) ?? null`)
    await sleep(600)
  }

  if (want("gateway-pool")) {
    const ok = await clickText("模型池", "[data-panel-opening]")
    if (!ok) throw new Error("找不到模型路由「模型池」页签")
    await sleep(900)
    await capturePanel("gateway-pool")
  }

  await navPanel("设置")
  await clickText("常规", '[aria-label="设置分类"]')
  await sleep(800)
  await capturePanel("panel-settings")

  if (want("panel-privacy")) {
    const ok = await clickText("隐私脱敏", '[aria-label="设置分类"]')
    if (!ok) throw new Error("找不到设置「隐私脱敏」分类")
    await sleep(800)
    await capturePanel("panel-privacy")
  }

  // ── 2. 主面板（深色对照图） ──
  if (want("panel-agents-dark") || want("gateway-overview-dark")) {
    await setTheme(true)
    if (want("panel-agents-dark")) {
      await navPanel("Agent")
      await capturePanel("panel-agents-dark")
    }
    if (want("gateway-overview-dark")) {
      await navPanel("模型路由")
      await clickText("概览", "[data-panel-opening]")
      await sleep(900)
      await capturePanel("gateway-overview-dark")
    }
  }

  // ── 3. 灵动岛（经典 / 胶囊 × 收缩 / 展开 × 浅色 / 深色 + 内置窗口控制面与内嵌连接抽屉） ──
  if ([
    "island-collapsed", "island-collapsed-dark", "island-expanded", "island-expanded-dark",
    "island-control-panel", "island-connection-drawer",
    "island-capsule", "island-capsule-dark", "island-capsule-expanded", "island-capsule-expanded-dark",
  ].some(want)) {
    await setMode("灵动岛")
    await captureIsland("island-collapsed", "classic", false, false)
    await captureIsland("island-expanded", "classic", true, false)
    await captureIsland("island-control-panel", "classic", true, false, "controls")
    await captureIsland("island-connection-drawer", "classic", true, false, "connections")
    await captureIsland("island-collapsed-dark", "classic", false, true)
    await captureIsland("island-expanded-dark", "classic", true, true)

    await captureIsland("island-capsule", "capsule", false, false)
    await captureIsland("island-capsule-expanded", "capsule", true, false)
    await captureIsland("island-capsule-dark", "capsule", false, true)
    await captureIsland("island-capsule-expanded-dark", "capsule", true, true)
  }

  if (want("island-bot-orb-wheel")) {
    await setTheme(false)
    await setMode("独立圆球")
    const openedWheel = await evalJs(`(() => {
      const stage = document.querySelector('[data-bot-orb-stage="true"]');
      if (!stage) return false;
      stage.scrollIntoView({ block: 'center', inline: 'center' });
      stage.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
      return true;
    })()`)
    if (!openedWheel) throw new Error("找不到独立圆球舞台：[data-bot-orb-stage]")
    await sleep(800)
    await evalJs(`document.documentElement.setAttribute("data-capture-transparent", "1")`)
    await sleep(150)
    const rect = await evalJs(`(() => {
      const stage = document.querySelector('[data-bot-orb-stage="true"]');
      if (!stage) return null;
      const r = stage.getBoundingClientRect();
      const pad = 12;
      return {
        x: Math.max(0, Math.floor(r.left - pad)),
        y: Math.max(0, Math.floor(r.top - pad)),
        width: Math.ceil(r.width + pad * 2),
        height: Math.ceil(r.height + pad * 2),
      };
    })()`)
    if (!rect) throw new Error("无法测量独立圆球舞台区域")
    try {
      await captureClip("island-bot-orb-wheel", rect, { transparent: true })
    } finally {
      await evalJs(`document.documentElement.removeAttribute("data-capture-transparent")`)
    }
  }

  if (errors.length) {
    console.warn(`\n控制台错误 ${errors.length} 条：`)
    for (const err of errors.slice(0, 20)) console.warn("  -", err.slice(0, 300))
  } else {
    console.log("\n全部截图完成，控制台零错误。")
  }
} finally {
  ws.close()
  chrome.kill()
  for (let i = 0; i < 10; i++) {
    try { await rm(PROFILE, { recursive: true, force: true }); break } catch { await sleep(300) }
  }
}
