import assert from "node:assert/strict"
import test from "node:test"
import {
  checkSource,
  countLines,
  ENFORCED_DIRS,
  ENFORCED_FILES,
  MAX_FILE_LINES,
} from "./check-frontend-architecture.mjs"

test("countLines normalizes CRLF and trailing newline", () => {
  assert.equal(countLines(""), 0)
  assert.equal(countLines("a\nb\nc\n"), 3)
  assert.equal(countLines("a\r\nb\r\nc"), 3)
})

test("checkSource rejects direct lucide-react import except icons/ui.ts", () => {
  const code = 'import { Sparkles } from "lucide-react"\nexport const x = Sparkles\n'
  const bad = checkSource("views/island/IslandHubView.tsx", code)
  assert.deepEqual(
    bad.map((v) => v.rule),
    ["no-direct-icon-import"],
  )
  assert.deepEqual(checkSource("icons/ui.ts", code), [])
})

test("checkSource rejects direct framer-motion import except motion layer", () => {
  const code = 'import { motion } from "framer-motion"\nexport const Box = motion.div\n'
  const bad = checkSource("components/island/demo/CapsuleStudioStage.tsx", code)
  assert.deepEqual(
    bad.map((v) => v.rule),
    ["no-direct-motion-import"],
  )
  assert.deepEqual(checkSource("motion/components.tsx", code), [])
})

test("checkSource rejects hex color literals outside comments", () => {
  const commented = "// reference #16A862 in design spec\nexport const ok = 'var(--jn-primary)'\n"
  assert.deepEqual(checkSource("views/IslandView.tsx", commented), [])

  const literal = 'export const bad = "text-[#16A862]"\n'
  const hits = checkSource("views/IslandView.tsx", literal)
  assert.deepEqual(
    hits.map((v) => v.rule),
    ["no-hex-color-literal"],
  )
})

test("checkSource enforces max-file-lines even on allowlisted registry files", () => {
  const within = Array.from({ length: MAX_FILE_LINES }, (_, i) => `export const l${i} = ${i}`).join("\n") + "\n"
  assert.deepEqual(checkSource("views/island/CapsuleStudioTabs.tsx", within), [])

  const over = Array.from({ length: MAX_FILE_LINES + 1 }, (_, i) => `export const l${i} = ${i}`).join("\n") + "\n"
  const hits = checkSource("motion/components.tsx", over)
  assert.deepEqual(
    hits.map((v) => v.rule),
    ["max-file-lines"],
  )
})

test("enforced scope covers newly refactored island modules", () => {
  assert.ok(ENFORCED_DIRS.includes("i18n"))
  assert.ok(ENFORCED_DIRS.includes("components/island/demo"))
  assert.ok(ENFORCED_DIRS.includes("views/island"))
  assert.ok(ENFORCED_FILES.includes("views/IslandView.tsx"))
})
