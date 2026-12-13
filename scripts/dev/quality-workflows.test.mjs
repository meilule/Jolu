import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import test from "node:test"

const release = readFileSync(new URL("../../.github/workflows/release.yml", import.meta.url), "utf8")
const quality = readFileSync(new URL("../../.github/workflows/quality.yml", import.meta.url), "utf8")

function section(text, heading, indent) {
  const lines = text.split(/\r?\n/)
  const prefix = " ".repeat(indent)
  const start = lines.findIndex(line => line === prefix + heading + ":")
  assert.ok(start >= 0, "Missing workflow section " + heading)
  const end = lines.findIndex((line, index) => index > start && line.trim() && line.search(/\S/) <= indent)
  return lines.slice(start + 1, end < 0 ? undefined : end).join("\n")
}

test("release triggers run on main pushes, version tags and manual runs", () => {
  const triggers = section(release, "on", 0)
  const push = section(triggers, "push", 2)
  assert.match(triggers, /workflow_dispatch:/)
  assert.match(push, /branches: \[main\]/)
  assert.match(push, /tags: \[['"]v\*['"]\]/)
  assert.doesNotMatch(triggers, /pull_request:/)
})

test("release preparation waits for the reusable quality workflow", () => {
  assert.match(section(release, "quality", 2), /uses: \.\/\.github\/workflows\/quality\.yml/)
  assert.match(section(release, "prepare", 2), /needs: quality/)
  assert.match(section(release, "build", 2), /needs: prepare/)
})

test("quality checks cover pull requests and workflow calls", () => {
  const triggers = section(quality, "on", 0)
  assert.match(triggers, /pull_request:/)
  assert.match(triggers, /workflow_call:/)
  assert.doesNotMatch(triggers, /push:/)
  assert.match(quality, /ARCHITECTURE_BASE_SHA:/)
  for (const job of ["frontend", "rust"]) {
    const body = section(quality, job, 2)
    assert.match(body, /runs-on: windows-latest/)
    assert.match(body, /fetch-depth: 0/)
    assert.match(body, /pnpm install --frozen-lockfile/)
    assert.match(body, /pnpm --dir frontend install --frozen-lockfile/)
  }
  const frontend = section(quality, "frontend", 2)
  for (const command of ["pnpm check", "pnpm test:unit", "pnpm exec playwright install chromium", "pnpm test:ui"]) {
    assert.ok(frontend.includes(command), "Missing frontend command " + command)
  }
  assert.match(section(quality, "rust", 2), /pnpm check:rust/)
})

test("stable gate fails for failed, skipped or cancelled prerequisite jobs", () => {
  const gate = section(quality, "gate", 2)
  assert.match(gate, /name: Quality \/ gate/)
  assert.match(gate, /if: always\(\)/)
  assert.match(gate, /needs: \[frontend, rust\]/)
  assert.match(gate, /FRONTEND_RESULT: \$\{\{ needs\.frontend\.result \}\}/)
  assert.match(gate, /RUST_RESULT: \$\{\{ needs\.rust\.result \}\}/)
  assert.match(gate, /\$env:FRONTEND_RESULT -ne 'success' -or \$env:RUST_RESULT -ne 'success'/)
  assert.match(gate, /throw "Quality checks failed/)
})
