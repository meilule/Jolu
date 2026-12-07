/**
 * 计算外层套有 CSS `zoom`（如紧凑 85% / 标准 100% / 大号 115%）容器内元素的真实未缩放 CSS 宽度。
 *
 * 根因：Chromium / WebView2 下 `getBoundingClientRect().width` 会乘以 CSS `zoom` 系数，
 * 若直接将其用作同一 `zoom` 容器内的胶囊外框 `width`，在 85% 紧凑模式下外框会缩小 15%，
 * 导致右侧 Token 读数被 `.cap-content-box { overflow: hidden }` 截断；115% 大号模式下则会多出多余空白。
 */
export function measureUnzoomedWidth({
  offsetWidth,
  scrollWidth,
  rectWidth,
  zoom,
}: {
  offsetWidth: number
  scrollWidth: number
  rectWidth: number
  zoom: number
}): number {
  const safeZoom = Number.isFinite(zoom) && zoom > 0 ? zoom : 1
  const layoutWidth = Math.max(offsetWidth, scrollWidth)

  if (rectWidth > 0 && offsetWidth > 0) {
    const unzoomedRect = rectWidth / safeZoom
    // 现代 Chromium / WebView2：rectWidth = 真实宽度 * zoom，反除后应与 offsetWidth 在 ±2px 亚像素误差内
    if (Math.abs(unzoomedRect - offsetWidth) <= 2) {
      return Math.ceil(Math.max(layoutWidth, unzoomedRect))
    }
    // 兼容未对 rectWidth 乘 zoom 的环境：直接比对 rectWidth 与 offsetWidth
    if (Math.abs(rectWidth - offsetWidth) <= 2) {
      return Math.ceil(Math.max(layoutWidth, rectWidth))
    }
  }

  return Math.ceil(layoutWidth > 0 ? layoutWidth : rectWidth / safeZoom)
}

/**
 * 计算主胶囊未缩放逻辑宽度：
 * - `showBotSlot = true`（Bot 在位，或脱离圆球靠近主胶囊预扩展）：左 4px + Bot 32px + 间距 10px + 右 14px = +60px；
 * - `showBotSlot = false`（Bot 已脱离且未靠近）：收起左侧空槽，改为左右对称 14px 内边距 = +28px，胶囊动态缩窄不留空洞。
 */
export function computeCapsuleWidth(mainWidth: number, showBotSlot: boolean): number {
  const chrome = showBotSlot ? 60 : 28
  return Math.max(48, mainWidth + chrome)
}
