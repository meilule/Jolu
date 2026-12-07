import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import { dirname, resolve } from "node:path"
import test from "node:test"
import { fileURLToPath } from "node:url"
import { computeCapsuleWidth, measureUnzoomedWidth } from "./capsuleMeasure.ts"

const __dirname = dirname(fileURLToPath(import.meta.url))

test("85% 紧凑模式下还原真实未缩放宽度，不再截断右侧 Token 文字", () => {
  // Chromium / WebView2 下 CSS zoom=0.85 时 getBoundingClientRect().width 会乘以 0.85
  const unzoomed = measureUnzoomedWidth({
    offsetWidth: 186,
    scrollWidth: 186,
    rectWidth: 186.4 * 0.85,
    zoom: 0.85,
  })
  assert.equal(unzoomed, 187)
})

test("115% 大号模式下还原真实未缩放宽度，不产生右侧多余留白", () => {
  const unzoomed = measureUnzoomedWidth({
    offsetWidth: 186,
    scrollWidth: 186,
    rectWidth: 186.4 * 1.15,
    zoom: 1.15,
  })
  assert.equal(unzoomed, 187)
})

test("100% 标准模式与不缩放 rect 的引擎均返回精确向上取整宽度", () => {
  assert.equal(
    measureUnzoomedWidth({ offsetWidth: 186, scrollWidth: 186, rectWidth: 186.3, zoom: 1 }),
    187,
  )
  // 若旧引擎未对 rectWidth 乘 zoom（rectWidth 直接等于 186.3），不应误除 0.85 导致偏大
  assert.equal(
    measureUnzoomedWidth({ offsetWidth: 186, scrollWidth: 186, rectWidth: 186.3, zoom: 0.85 }),
    187,
  )
  // scrollWidth 大于 offsetWidth 时优先取 scrollWidth 避免内容溢出被裁
  assert.equal(
    measureUnzoomedWidth({ offsetWidth: 180, scrollWidth: 194, rectWidth: 180 * 0.85, zoom: 0.85 }),
    194,
  )
})

test("Bot 脱离后主胶囊动态缩窄不留空洞，靠近预扩展时恢复完整宽度", () => {
  const full = computeCapsuleWidth(180, true)
  const shrunk = computeCapsuleWidth(180, false)
  assert.equal(full, 240)
  assert.equal(shrunk, 208)
  assert.ok(shrunk < full, "Bot 脱离且未靠近时，胶囊应动态缩窄去掉左侧空位")
  assert.equal(computeCapsuleWidth(0, false), 48, "极短内容保留最小胶囊宽度下限")
})

test("CapsuleIsland 使用 measureUnzoomedWidth 并把 zoom 透传给 IslandContour", () => {
  const capsuleSrc = readFileSync(resolve(__dirname, "../components/island/CapsuleIsland.tsx"), "utf8")
  assert.match(capsuleSrc, /measureUnzoomedWidth/, "CapsuleIsland 必须使用 zoom 安全的宽度测量")
  assert.doesNotMatch(
    capsuleSrc,
    /setMainW\(Math\.ceil\(main\.getBoundingClientRect\(\)\.width\)\)/,
    "禁止直接拿 zoom 缩放后的 getBoundingClientRect().width 作为未缩放胶囊宽度",
  )
  const contourSrc = readFileSync(resolve(__dirname, "../components/island/IslandContour.tsx"), "utf8")
  assert.match(contourSrc, /\bzoom\b/, "IslandContour 必须在 zoom 变化时重绘并更新命中热区")
})
