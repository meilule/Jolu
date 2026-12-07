const TEXT_INPUT_TYPES = new Set([
  "",
  "text",
  "search",
  "url",
  "tel",
  "email",
  "password",
  "number",
])

interface RectLike {
  left: number
  right: number
  top: number
  bottom: number
  width: number
  height: number
}

interface RangeLike {
  getClientRects?: () => Iterable<RectLike> | ArrayLike<RectLike>
}

interface SelectionLike {
  isCollapsed: boolean
  rangeCount: number
  toString: () => string
  getRangeAt: (index: number) => RangeLike
  containsNode?: (node: Node, allowPartialContainment?: boolean) => boolean
}

interface TargetNodeLike {
  tagName?: string
  type?: string
  disabled?: boolean
  isContentEditable?: boolean
  parentElement?: TargetNodeLike | null
}

export interface ContextMenuEventLike {
  defaultPrevented: boolean
  target: EventTarget | TargetNodeLike | null
  button: number
  clientX: number
  clientY: number
  preventDefault: () => void
}

export interface SelectionWindowLike {
  getSelection?: () => SelectionLike | null
}

const SELECTION_HIT_TOLERANCE_PX = 2

function resolveElement(target: EventTarget | TargetNodeLike | null): TargetNodeLike | null {
  if (!target || typeof target !== "object") return null
  const node = target as TargetNodeLike
  if (typeof node.tagName === "string") return node
  if (node.parentElement && typeof node.parentElement.tagName === "string") {
    return node.parentElement
  }
  return null
}

function isEditableElement(element: TargetNodeLike | null): boolean {
  if (!element) return false
  if (element.isContentEditable) return true
  const tag = element.tagName?.toUpperCase()
  if (tag === "TEXTAREA") return !element.disabled
  if (tag === "INPUT") {
    if (element.disabled) return false
    const type = (element.type ?? "text").toLowerCase()
    return TEXT_INPUT_TYPES.has(type)
  }
  return false
}

function pointInsideSelection(selection: SelectionLike, x: number, y: number): boolean {
  for (let i = 0; i < selection.rangeCount; i += 1) {
    const rects = selection.getRangeAt(i)?.getClientRects?.()
    if (!rects) continue
    const list = Array.from(rects)
    for (const rect of list) {
      if (rect.width <= 0 || rect.height <= 0) continue
      if (
        x >= rect.left - SELECTION_HIT_TOLERANCE_PX &&
        x <= rect.right + SELECTION_HIT_TOLERANCE_PX &&
        y >= rect.top - SELECTION_HIT_TOLERANCE_PX &&
        y <= rect.bottom + SELECTION_HIT_TOLERANCE_PX
      ) {
        return true
      }
    }
  }
  return false
}

function isRightClickOnSelection(event: ContextMenuEventLike, win: SelectionWindowLike | null | undefined): boolean {
  const selection = win?.getSelection?.()
  if (!selection || selection.isCollapsed || selection.toString().trim().length === 0) {
    return false
  }
  // 键盘菜单键触发时没有有效指针坐标，按目标节点是否落在选区内判断
  const keyboardTriggered = event.button !== 2 && event.clientX === 0 && event.clientY === 0
  if (keyboardTriggered) {
    if (event.target && typeof selection.containsNode === "function") {
      return selection.containsNode(event.target as Node, true)
    }
    return true
  }
  return pointInsideSelection(selection, event.clientX, event.clientY)
}

export function shouldAllowNativeContextMenu(
  event: ContextMenuEventLike,
  win: SelectionWindowLike | null | undefined = typeof window !== "undefined" ? window : undefined,
): boolean {
  if (isEditableElement(resolveElement(event.target))) return true
  return isRightClickOnSelection(event, win)
}

export function installContextMenuGuard(
  target: Pick<EventTarget, "addEventListener" | "removeEventListener"> = document,
  win: SelectionWindowLike | null | undefined = typeof window !== "undefined" ? window : undefined,
): () => void {
  const onContextMenu = (raw: Event) => {
    const event = raw as unknown as ContextMenuEventLike
    if (event.defaultPrevented) return
    if (!shouldAllowNativeContextMenu(event, win)) {
      event.preventDefault()
    }
  }
  target.addEventListener("contextmenu", onContextMenu)
  return () => target.removeEventListener("contextmenu", onContextMenu)
}
