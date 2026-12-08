import {
  useCallback, useEffect, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState,
  type AriaRole, type Key, type KeyboardEventHandler, type ReactNode, type Ref,
} from "react"
import { cn } from "@/lib/utils"

export interface VirtualListHandle {
  scrollToIndex: (index: number, options?: { align?: "start" | "nearest" | "center" | "end" }) => void
  scrollElement: HTMLDivElement | null
}

export interface VirtualListProps<T> {
  items: readonly T[]
  getItemKey: (item: T, index: number) => Key
  renderItem: (item: T, index: number) => ReactNode
  estimateSize: number | ((item: T, index: number) => number)
  gap?: number
  overscan?: number
  className?: string
  contentClassName?: string
  header?: ReactNode
  footer?: ReactNode
  role?: AriaRole
  ariaLabel?: string
  onKeyDown?: KeyboardEventHandler<HTMLDivElement>
  anchorOnPrepend?: boolean
  ref?: Ref<VirtualListHandle>
}

function findStartIndex(offsets: readonly number[], sizes: readonly number[], top: number): number {
  let lo = 0, hi = offsets.length - 1, ans = offsets.length
  while (lo <= hi) {
    const mid = (lo + hi) >> 1
    if (offsets[mid] + sizes[mid] >= top) { ans = mid; hi = mid - 1 } else lo = mid + 1
  }
  return ans
}

function VirtualRow({ itemKey, index, top, observe, children }: {
  itemKey: Key; index: number; top: number; observe: (node: Element, key: Key) => () => void; children: ReactNode
}) {
  const rowRef = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => (rowRef.current ? observe(rowRef.current, itemKey) : undefined), [itemKey, observe])
  return <div ref={rowRef} role="none" data-vindex={index} className="absolute top-0 right-0 left-0" style={{ transform: `translateY(${top}px)` }}>{children}</div>
}

export function VirtualList<T>({
  items, getItemKey, renderItem, estimateSize, gap = 0, overscan = 5,
  className, contentClassName, header, footer, role, ariaLabel, onKeyDown, anchorOnPrepend = false, ref,
}: VirtualListProps<T>) {
  const scrollRef = useRef<HTMLDivElement>(null)
  const headerNodeRef = useRef<HTMLDivElement | null>(null)
  const sizeMapRef = useRef(new Map<Key, number>())
  const rowKeyMapRef = useRef(new Map<Element, Key>())
  const observerRef = useRef<ResizeObserver | null>(null)
  const scrollTopRef = useRef(0)
  const viewportHeightRef = useRef(0)
  const headerHeightRef = useRef(0)
  const [measureTick, setMeasureTick] = useState(0)
  const [range, setRange] = useState<[number, number]>([0, Math.min(items.length, 24)])
  const prevAnchorRef = useRef<{ firstKey: Key | undefined; len: number }>({ firstKey: undefined, len: 0 })

  const layout = useMemo(() => {
    const keys: Key[] = new Array(items.length), sizes: number[] = new Array(items.length), offsets: number[] = new Array(items.length)
    let cursor = 0
    for (let i = 0; i < items.length; i++) {
      const item = items[i], key = getItemKey(item, i)
      const est = typeof estimateSize === "function" ? estimateSize(item, i) : estimateSize
      const size = sizeMapRef.current.get(key) ?? Math.max(1, est)
      keys[i] = key; sizes[i] = size; offsets[i] = cursor
      cursor += size + (i + 1 < items.length ? gap : 0)
    }
    return { keys, sizes, offsets, totalHeight: cursor }
  }, [items, getItemKey, estimateSize, gap, measureTick])

  const layoutRef = useRef(layout)
  layoutRef.current = layout

  const computeRange = useCallback((top: number, height: number): [number, number] => {
    const { offsets, sizes } = layoutRef.current
    if (!offsets.length) return [0, 0]
    const h = height > 0 ? height : 560, relTop = Math.max(0, top - headerHeightRef.current)
    const first = findStartIndex(offsets, sizes, relTop)
    let end = first
    while (end < offsets.length && offsets[end] <= relTop + h) end++
    return [Math.max(0, first - overscan), Math.min(offsets.length, end + overscan)]
  }, [overscan])

  const syncRange = useCallback(() => {
    const [s, e] = computeRange(scrollTopRef.current, viewportHeightRef.current)
    setRange((prev) => (prev[0] === s && prev[1] === e ? prev : [s, e]))
  }, [computeRange])

  useLayoutEffect(() => {
    const el = scrollRef.current
    if (anchorOnPrepend && el && prevAnchorRef.current.firstKey !== undefined && layout.keys.length > prevAnchorRef.current.len) {
      const shiftedIdx = layout.keys.indexOf(prevAnchorRef.current.firstKey)
      if (shiftedIdx > 0 && layout.offsets[shiftedIdx] > 0) { el.scrollTop += layout.offsets[shiftedIdx]; scrollTopRef.current = el.scrollTop }
    }
    prevAnchorRef.current = { firstKey: layout.keys[0], len: layout.keys.length }
    syncRange()
  }, [anchorOnPrepend, layout, syncRange])

  useEffect(() => {
    const container = scrollRef.current
    if (!container || typeof ResizeObserver === "undefined") return
    viewportHeightRef.current = container.clientHeight
    headerHeightRef.current = headerNodeRef.current?.offsetHeight ?? 0
    syncRange()
    const ro = new ResizeObserver((entries) => {
      let dirtySizes = false, viewportChanged = false
      for (const entry of entries) {
        const target = entry.target, height = entry.borderBoxSize?.[0]?.blockSize ?? entry.contentRect.height
        if (target === container) { viewportHeightRef.current = entry.contentRect.height || container.clientHeight; viewportChanged = true }
        else if (target === headerNodeRef.current) { headerHeightRef.current = height; viewportChanged = true }
        else {
          const key = rowKeyMapRef.current.get(target)
          if (key === undefined) continue
          const prev = sizeMapRef.current.get(key)
          if (prev === undefined || Math.abs(prev - height) > 0.5) {
            sizeMapRef.current.set(key, height)
            const idx = Number(target.getAttribute("data-vindex") ?? -1)
            if (anchorOnPrepend && prev !== undefined && idx >= 0 && idx < layoutRef.current.offsets.length
              && layoutRef.current.offsets[idx] + prev + headerHeightRef.current <= scrollTopRef.current + 1) {
              container.scrollTop += height - prev; scrollTopRef.current = container.scrollTop
            }
            dirtySizes = true
          }
        }
      }
      if (dirtySizes) setMeasureTick((v) => v + 1)
      else if (viewportChanged) syncRange()
    })
    observerRef.current = ro; ro.observe(container)
    if (headerNodeRef.current) ro.observe(headerNodeRef.current)
    rowKeyMapRef.current.forEach((_, node) => ro.observe(node))
    return () => { ro.disconnect(); observerRef.current = null }
  }, [anchorOnPrepend, syncRange])

  const setHeaderRef = useCallback((node: HTMLDivElement | null) => {
    const prev = headerNodeRef.current
    if (prev === node) return
    if (prev) observerRef.current?.unobserve(prev)
    headerNodeRef.current = node; headerHeightRef.current = node?.offsetHeight ?? 0
    if (node) observerRef.current?.observe(node)
  }, [])

  const observeRow = useCallback((node: Element, key: Key) => {
    rowKeyMapRef.current.set(node, key); observerRef.current?.observe(node)
    return () => { rowKeyMapRef.current.delete(node); observerRef.current?.unobserve(node) }
  }, [])

  useImperativeHandle(ref, () => ({
    scrollElement: scrollRef.current,
    scrollToIndex(index, options) {
      const container = scrollRef.current, { offsets, sizes } = layoutRef.current
      if (!container || !offsets.length) return
      const clamped = Math.max(0, Math.min(offsets.length - 1, index))
      const top = headerHeightRef.current + offsets[clamped], height = sizes[clamped]
      const align = options?.align ?? "nearest", curTop = container.scrollTop, viewH = container.clientHeight
      let nextTop = curTop
      if (align === "start") nextTop = top
      else if (align === "end") nextTop = Math.max(0, top + height - viewH)
      else if (align === "center") nextTop = Math.max(0, top - (viewH - height) / 2)
      else if (top < curTop) nextTop = top
      else if (top + height > curTop + viewH) nextTop = Math.max(0, top + height - viewH)
      if (nextTop !== curTop) { container.scrollTop = nextTop; scrollTopRef.current = nextTop }
      syncRange()
    },
  }), [syncRange])

  const start = Math.max(0, Math.min(range[0], items.length)), end = Math.max(start, Math.min(range[1], items.length))
  return (
    <div ref={scrollRef} role={role} aria-label={ariaLabel} onKeyDown={onKeyDown}
      onScroll={(e) => { scrollTopRef.current = e.currentTarget.scrollTop; syncRange() }} className={cn("overflow-y-auto", className)}>
      <div className={cn("flex min-h-0 flex-col", contentClassName)}>
        {header && <div ref={setHeaderRef}>{header}</div>}
        {items.length > 0 && (
          <div className="relative w-full shrink-0" style={{ height: layout.totalHeight }}>
            {items.slice(start, end).map((item, offset) => {
              const index = start + offset, key = layout.keys[index]
              return <VirtualRow key={key} itemKey={key} index={index} top={layout.offsets[index]} observe={observeRow}>{renderItem(item, index)}</VirtualRow>
            })}
          </div>
        )}
        {footer}
      </div>
    </div>
  )
}
