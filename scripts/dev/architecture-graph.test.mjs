import test from "node:test"
import assert from "node:assert/strict"
import { runtimeImports, frontendEdges, rustCode, rustReferences, backendEdges, cyclicEdges } from "./architecture-graph.mjs"
import { compareBaseline, rejectsExpansion, frontendIssues, ignoredTestSymbols, sourcesAtRevision } from "./check-incremental-architecture.mjs"
const empty = () => ({ frontend: [], frontendCycles: [], backendCycles: [], ignoredRustTests: [] })
test("runtime graph excludes type-only declarations, strings and comments", () => {
  const source = "import type {A} from \"type\"; import {type B} from \"type2\"; import {x,type C} from \"run\"; export type {D} from \"type3\"; export {x} from \"barrel\"; // import \"comment\"\nconst s='import \"string\"'; import(\"lazy\")"
  assert.deepEqual(runtimeImports(source), ["run", "barrel", "lazy"])
})
test("aliases, runtime reexports and js specifiers form a concrete cycle", () => {
  const sources = new Map([["a.ts", 'export {b} from "@/b.js"'], ["b.ts", 'import {a} from "./a"']])
  assert.deepEqual(cyclicEdges(frontendEdges(sources)), ["a.ts -> b.ts", "b.ts -> a.ts"])
})
test("Rust grouped uses, self and super resolve against their modules", () => {
  assert.deepEqual(rustReferences('use crate::{auth::{A, B}, quota::C}; use super::store::X; use self::detail::Y;', ["service", "inner"]), [["auth","A"],["auth","B"],["quota","C"],["service","store","X"],["service","inner","detail","Y"]])
})
test("Rust skips nested comments, raw strings and test-only blocks", () => {
  const source = '/* crate::fake /* nested */ */ let s=r##"crate::secret"##; #[cfg(test)] mod tests { use crate::tests_only::X; } #[cfg(windows)] use crate::auth::X;'
  assert.doesNotMatch(rustCode(source), /secret|fake|nested/)
  assert.deepEqual(rustReferences(source, ["service"]), [["auth","X"]])
})
test("root reexports preserve alias ownership", () => {
  const edges = backendEdges(new Map([["lib.rs", "pub use crate::db::Db as Database;"], ["db/mod.rs", ""], ["service/mod.rs", "use crate::Database;"]]))
  assert.ok(edges.some(edge => edge.from === "service" && edge.to === "db"))
})
test("baseline blocks added edges, larger files and removed issues until tightened", () => {
  const previous = empty(); previous.frontend.push({file:"views/A.tsx",rule:"max-file-lines",symbol:"file",ceiling:650})
  const next = structuredClone(previous); next.frontend[0].ceiling++
  assert.ok(rejectsExpansion(next, previous).length)
  next.frontend[0].ceiling=649
  assert.ok(compareBaseline(next, previous).length)
  next.frontend=[]; assert.ok(compareBaseline(next, previous).length)
  next.frontendCycles=["a -> b"]; assert.ok(rejectsExpansion(next, previous).length)
})
test("direct icon imports and file growth are detected", () => {
  assert.ok(frontendIssues("views/A.tsx", 'import {X} from "lucide-react"').length)
  assert.ok(frontendIssues("views/A.tsx", "export const x=1\n".repeat(601)).some(issue => issue.rule === "max-file-lines"))
})

test("custom path aliases resolve runtime barrels and ignore type reexports", () => {
  const files = new Map([["feature/a.ts", 'export {b} from "~core/b"; export type {C} from "~core/c"'], ["core/b.ts", 'export {a} from "../feature/a"'], ["core/c.ts", 'export type C = string']])
  assert.deepEqual(cyclicEdges(frontendEdges(files, {"~core/*": ["core/*"]})), ["core/b.ts -> feature/a.ts", "feature/a.ts -> core/b.ts"])
})
test("Rust character literals preserve following imports and grouped aliases", () => {
  const files = new Map([["lib.rs", "pub use crate::{db::Database as Store, auth::User};"], ["db/mod.rs", ""], ["auth/mod.rs", ""], ["service/mod.rs", "let quote = '\"'; use crate::Store; mod nested { use super::super::auth::User; }"]])
  const edges = backendEdges(files)
  assert.ok(edges.some(edge => edge.from === "service" && edge.to === "db"))
  assert.ok(edges.some(edge => edge.from === "service" && edge.to === "auth"))
})
test("ignored tests include conditional attributes and skip comments and strings", () => {
  const code = '#[test] #[ignore = "manual"] fn one() {} #[test] #[cfg_attr(windows, ignore)] async fn two() {} // #[ignore] fn fake() {}\n const text = "#[ignore] fn string() {}";'
  assert.deepEqual(ignoredTestSymbols("domain/tests.rs", code), ["domain/tests.rs::one", "domain/tests.rs::two"])
})
test("template colors and raw animation imports remain gated", () => {
  assert.ok(frontendIssues("components/A.tsx", "const color = `#ff0000${suffix}`").length)
  assert.ok(frontendIssues("views/A.tsx", 'import {motion} from "motion/react"').some(issue => issue.rule.includes("motion")))
})

test("conditional compilation excludes test-only branches and keeps platform code", () => {
  const code = '#[cfg(all(test, windows))] mod tests { use crate::fake::X; } #[cfg(any(test, windows))] use crate::auth::X; #[cfg(not(test))] use crate::db::Db;'
  assert.deepEqual(rustReferences(code, ["service"]), [["auth", "X"], ["db", "Db"]])
})

test("initial baseline compares against committed source and preserves UTF-8", async () => {
  const { mkdtemp, mkdir, writeFile, rm } = await import("node:fs/promises")
  const { tmpdir } = await import("node:os")
  const path = await import("node:path")
  const { execFileSync } = await import("node:child_process")
  const root = await mkdtemp(path.join(tmpdir(), "jolu-baseline-"))
  const git = args => execFileSync("git", args, { cwd: root, stdio: "pipe" })
  try {
    await mkdir(path.join(root, "frontend/src/views"), { recursive: true })
    await mkdir(path.join(root, "backend/src"), { recursive: true })
    const original = 'import {Icon} from "lucide-react"; // 中文注释\n'
    await writeFile(path.join(root, "frontend/src/views/A.tsx"), original)
    await writeFile(path.join(root, "backend/src/lib.rs"), "pub mod auth;\n")
    git(["init"])
    git(["add", "."])
    git(["-c", "user.name=Quality Test", "-c", "user.email=quality@example.invalid", "commit", "-m", "fixture"])
    await writeFile(path.join(root, "frontend/src/views/A.tsx"), "export const changed = true")
    const sources = sourcesAtRevision("HEAD", root)
    assert.equal(sources.frontend.get("views/A.tsx"), original)
    assert.equal(sources.backend.get("lib.rs"), "pub mod auth;\n")
    const previous = empty()
    previous.frontend = frontendIssues("views/A.tsx", sources.frontend.get("views/A.tsx"))
    const current = structuredClone(previous)
    current.frontend.push(...frontendIssues("views/B.tsx", original))
    assert.ok(rejectsExpansion(current, previous).some(error => error.includes("views/B.tsx")))
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})
