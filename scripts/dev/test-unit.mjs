import { readdir } from "node:fs/promises"
import { spawn } from "node:child_process"
import path from "node:path"
import { fileURLToPath } from "node:url"
const root = fileURLToPath(new URL("../../", import.meta.url))
const files = []
async function discover(directory) {
  for (const entry of await readdir(directory, { withFileTypes: true })) {
    if (["node_modules", "dist", "output", "target", ".git"].includes(entry.name)) continue
    const full = path.join(directory, entry.name)
    if (entry.isDirectory()) await discover(full)
    else if (entry.name.endsWith(".test.mjs")) files.push(full)
  }
}
await discover(path.join(root, "frontend"))
await discover(path.join(root, "scripts"))
files.sort()
console.log("Node test files " + files.length)
const child = spawn(process.execPath, ["--test", ...files], { cwd: root, stdio: "inherit" })
child.on("error", error => { console.error(error); process.exitCode = 1 })
child.on("exit", code => { process.exitCode = code ?? 1 })
