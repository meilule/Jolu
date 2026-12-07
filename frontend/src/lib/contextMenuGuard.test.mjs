import assert from "node:assert/strict"
import test from "node:test"
import { installContextMenuGuard, shouldAllowNativeContextMenu } from "./contextMenuGuard.ts"

function makeEvent(overrides = {}) {
  let defaultPrevented = false
  return {
    get defaultPrevented() {
      return defaultPrevented
    },
    target: { tagName: "DIV" },
    button: 2,
    clientX: 120,
    clientY: 80,
    preventDefault() {
      defaultPrevented = true
    },
    ...overrides,
  }
}

function makeSelection(text, rects, { collapsed = false, contains = false } = {}) {
  return {
    getSelection: () => ({
      isCollapsed: collapsed,
      rangeCount: rects.length > 0 ? 1 : 0,
      toString: () => text,
      getRangeAt: () => ({ getClientRects: () => rects }),
      containsNode: () => contains,
    }),
  }
}

test("空白处和普通界面元素禁用原生右键菜单", () => {
  const emptyWin = { getSelection: () => null }
  assert.equal(shouldAllowNativeContextMenu(makeEvent({ target: { tagName: "DIV" } }), emptyWin), false)
  assert.equal(shouldAllowNativeContextMenu(makeEvent({ target: { tagName: "BUTTON" } }), emptyWin), false)
  assert.equal(shouldAllowNativeContextMenu(makeEvent({ target: null }), emptyWin), false)
})

test("可编辑文本输入框、textarea 与 contenteditable 放行原生右键菜单", () => {
  const emptyWin = { getSelection: () => null }
  assert.equal(shouldAllowNativeContextMenu(makeEvent({ target: { tagName: "INPUT", type: "text" } }), emptyWin), true)
  assert.equal(shouldAllowNativeContextMenu(makeEvent({ target: { tagName: "INPUT", type: "search" } }), emptyWin), true)
  assert.equal(shouldAllowNativeContextMenu(makeEvent({ target: { tagName: "INPUT", type: "password" } }), emptyWin), true)
  assert.equal(shouldAllowNativeContextMenu(makeEvent({ target: { tagName: "TEXTAREA" } }), emptyWin), true)
  assert.equal(shouldAllowNativeContextMenu(makeEvent({ target: { tagName: "DIV", isContentEditable: true } }), emptyWin), true)
  assert.equal(
    shouldAllowNativeContextMenu(makeEvent({ target: { parentElement: { tagName: "DIV", isContentEditable: true } } }), emptyWin),
    true,
  )
})

test("非文本 input 与禁用输入框不放行原生右键菜单", () => {
  const emptyWin = { getSelection: () => null }
  assert.equal(shouldAllowNativeContextMenu(makeEvent({ target: { tagName: "INPUT", type: "checkbox" } }), emptyWin), false)
  assert.equal(shouldAllowNativeContextMenu(makeEvent({ target: { tagName: "INPUT", type: "range" } }), emptyWin), false)
  assert.equal(shouldAllowNativeContextMenu(makeEvent({ target: { tagName: "INPUT", type: "text", disabled: true } }), emptyWin), false)
  assert.equal(shouldAllowNativeContextMenu(makeEvent({ target: { tagName: "TEXTAREA", disabled: true } }), emptyWin), false)
})

test("存在文本选区时，仅右键点在选区范围内放行，右键空白处仍拦截", () => {
  const win = makeSelection("selected text", [{ left: 100, right: 200, top: 60, bottom: 80, width: 100, height: 20 }])
  assert.equal(shouldAllowNativeContextMenu(makeEvent({ clientX: 150, clientY: 70 }), win), true)
  assert.equal(shouldAllowNativeContextMenu(makeEvent({ clientX: 400, clientY: 300 }), win), false)
  assert.equal(
    shouldAllowNativeContextMenu(makeEvent({ button: 0, clientX: 0, clientY: 0 }), makeSelection("selected", [], { contains: true })),
    true,
  )
  assert.equal(
    shouldAllowNativeContextMenu(makeEvent({ button: 0, clientX: 0, clientY: 0 }), makeSelection("selected", [], { contains: false })),
    false,
  )
})

test("installContextMenuGuard 拦截未处理的空白处右键并支持卸载", () => {
  let handler = null
  const fakeDoc = {
    addEventListener(type, fn) {
      if (type === "contextmenu") handler = fn
    },
    removeEventListener(type, fn) {
      if (type === "contextmenu" && handler === fn) handler = null
    },
  }
  const emptyWin = { getSelection: () => null }
  const dispose = installContextMenuGuard(fakeDoc, emptyWin)
  assert.ok(handler)

  const blankEvent = makeEvent({ target: { tagName: "MAIN" } })
  handler(blankEvent)
  assert.equal(blankEvent.defaultPrevented, true)

  const inputEvent = makeEvent({ target: { tagName: "INPUT", type: "text" } })
  handler(inputEvent)
  assert.equal(inputEvent.defaultPrevented, false)

  dispose()
  assert.equal(handler, null)
})
