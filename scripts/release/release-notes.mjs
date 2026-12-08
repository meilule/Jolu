import { execFileSync } from "node:child_process"
import { createHash } from "node:crypto"
import { existsSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs"
import { join, resolve } from "node:path"
import { pathToFileURL } from "node:url"

const REPO_URL = "https://github.com/meilule/Jolu"
const TAG_PATTERN = /^v(\d+)\.(\d+)\.(\d+)$/
const CONVENTIONAL_PATTERN = /^([a-zA-Z]+)(?:\(([^)]+)\))?(!)?:\s*(.+)$/
const TRAILER_PATTERN = /^[A-Za-z][A-Za-z0-9-]*:\s+\S/
const BULLET_PATTERN = /^(?:[-*•]|\d+[.)])\s+(.+)$/

export const INSTALLER_SPECS = [
  {
    platform: "Windows x64（安装版）",
    suffix: "Windows-x86_64-Setup.exe",
    note: "NSIS 安装向导，支持自选目录与应用内自动更新",
  },
  {
    platform: "Windows x64（便携版）",
    suffix: "Windows-x86_64-Portable.zip",
    note: "免安装解压即用（需系统已装 WebView2），不走自动更新",
  },
  {
    platform: "macOS Apple Silicon",
    suffix: "macOS-arm64.dmg",
    note: "M 系列芯片；无 Apple 签名，首次打开请在系统设置中放行",
  },
  {
    platform: "macOS Intel",
    suffix: "macOS-x86_64.dmg",
    note: "Intel 芯片；无 Apple 签名，首次打开请在系统设置中放行",
  },
  {
    platform: "Linux x64（AppImage）",
    suffix: "Linux-x86_64.AppImage",
    note: "通用便携镜像，支持应用内自动更新",
  },
  {
    platform: "Linux x64（Debian / Ubuntu）",
    suffix: "Linux-x86_64.deb",
    note: "Debian 系系统安装包",
  },
]

const CATEGORIES = [
  { key: "feat", title: "### ✨ 新功能 · Features", types: new Set(["feat"]) },
  { key: "fix", title: "### 🐛 问题修复 · Bug Fixes", types: new Set(["fix"]) },
  { key: "perf", title: "### ⚡ 性能与优化 · Improvements", types: new Set(["perf", "refactor"]) },
  { key: "other", title: "### 📝 文档与工程 · Docs & Chores", types: new Set(["docs", "style", "test", "build", "ci", "chore", "revert"]) },
]

function parseTagParts(tag) {
  const match = TAG_PATTERN.exec(tag.trim())
  if (!match) return null
  return match.slice(1).map(Number)
}

function compareTagDesc(left, right) {
  const a = parseTagParts(left)
  const b = parseTagParts(right)
  if (!a || !b) return 0
  for (let i = 0; i < a.length; i += 1) {
    if (a[i] !== b[i]) return b[i] - a[i]
  }
  return 0
}

/** 从已有 vX.Y.Z 标签中找出严格早于当前版本的最近一个标签 */
export function findPreviousTag(tags, currentTag) {
  const currentParts = parseTagParts(currentTag)
  const candidates = tags
    .map((tag) => tag.trim())
    .filter((tag) => {
      const parts = parseTagParts(tag)
      if (!parts) return false
      if (!currentParts) return true
      return compareTagDesc(tag, currentTag) > 0
    })
    .sort(compareTagDesc)
  return candidates[0] ?? null
}

/** 清理提交标题里的 [skip ci] / [ci skip] 标记 */
export function cleanSubject(subject) {
  return subject.replace(/\s*\[(skip ci|ci skip)\]\s*/gi, " ").replace(/\s+/g, " ").trim()
}

export function isNoiseCommit(subject) {
  return /^merge\b/i.test(subject) || /^merge[:\s]/i.test(subject)
}

/** 从提交正文中提取用户可读的要点列表（自动跳过 Git trailer 与纯 [skip ci] 行） */
export function parseBodyDetails(body) {
  if (!body || !body.trim()) return []
  const items = []
  let current = null

  const flush = () => {
    if (!current) return
    const cleaned = cleanSubject(current)
    if (cleaned) items.push(cleaned)
    current = null
  }

  for (const rawLine of body.replace(/\r\n/g, "\n").split("\n")) {
    const trimmed = rawLine.trim()
    if (!trimmed) {
      flush()
      continue
    }
    if (/^BREAKING CHANGE:\s*/i.test(trimmed)) {
      flush()
      current = `⚠️ 破坏性变更：${trimmed.replace(/^BREAKING CHANGE:\s*/i, "").trim()}`
      continue
    }
    if (TRAILER_PATTERN.test(trimmed)) {
      flush()
      continue
    }
    const bullet = BULLET_PATTERN.exec(trimmed)
    if (bullet) {
      flush()
      current = bullet[1].trim()
      continue
    }
    if (current) {
      current = `${current} ${trimmed}`
    } else {
      current = trimmed
    }
  }
  flush()
  return items
}

/** 解析单条提交记录（type / scope / breaking / description / details） */
export function parseCommitRecord({ hash, subject, body = "" }) {
  const cleaned = cleanSubject(subject)
  if (!cleaned || isNoiseCommit(cleaned)) return null

  const shortHash = hash.slice(0, 7)
  const details = parseBodyDetails(body)
  const match = CONVENTIONAL_PATTERN.exec(cleaned)
  if (!match) {
    return {
      hash,
      shortHash,
      type: "other",
      scope: null,
      breaking: false,
      description: cleaned,
      details,
    }
  }
  const [, rawType, scope = null, bang = "", description] = match
  return {
    hash,
    shortHash,
    type: rawType.toLowerCase(),
    scope: scope?.trim() || null,
    breaking: bang === "!",
    description: description.trim(),
    details,
  }
}

/** 解析以 ASCII 记录/字段分隔符导出的 git log 输出（兼容 2 字段与 3 字段含正文格式） */
export function parseCommitLog(raw) {
  if (!raw?.trim()) return []
  return raw
    .split("\x1e")
    .map((entry) => entry.trim())
    .filter(Boolean)
    .map((entry) => {
      const [hash = "", subject = "", body = ""] = entry.split("\x1f")
      return parseCommitRecord({ hash: hash.trim(), subject: subject.trim(), body })
    })
    .filter(Boolean)
}

export function formatBytes(bytes) {
  if (!Number.isFinite(bytes) || bytes <= 0) return "—"
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
}

/** 为 latest.json 生成精炼纯文本更新摘要（供应用内 UpdateDialog 展示） */
export function buildUpdaterNotes(commits, tag) {
  const highlights = commits
    .filter((item) => item.type === "feat" || item.type === "fix" || item.type === "perf")
    .slice(0, 3)
  const picked = highlights.length > 0 ? highlights : commits.slice(0, 2)
  if (picked.length === 0) return `Jolu ${tag} 例行更新与稳定性优化`

  // 单条或少量大提交带有正文要点时，直接展开要点，避免应用内弹窗只有一句话
  const detailBullets = picked.flatMap((item) => item.details ?? [])
  if (picked.length <= 2 && detailBullets.length > 0) {
    const headline = picked.map((item) => item.description).join("；")
    const lines = [headline, ...detailBullets.slice(0, 6).map((d) => `• ${d}`)]
    const text = lines.join("\n")
    return text.length > 420 ? `${text.slice(0, 417)}…` : text
  }

  const joined = picked.map((item) => item.description).join("；")
  return joined.length > 240 ? `${joined.slice(0, 237)}…` : joined
}

/** 构造 GitHub Release 完整中英双语 Markdown 说明 */
export function buildReleaseNotes({ version, tag, prevTag = null, date, commits = [], assets = [] }) {
  const prefix = `Jolu-v${version}-`
  const assetMap = new Map(assets.map((asset) => [asset.name, asset]))
  const lines = []

  lines.push(`## Jolu ${tag}${date ? `（${date}）` : ""}`)
  lines.push("")

  const grouped = new Map(CATEGORIES.map((category) => [category.key, []]))
  for (const commit of commits) {
    const target = CATEGORIES.find((category) => category.types.has(commit.type)) ?? CATEGORIES[CATEGORIES.length - 1]
    grouped.get(target.key).push(commit)
  }

  let hasChanges = false
  for (const category of CATEGORIES) {
    const list = grouped.get(category.key) ?? []
    if (list.length === 0) continue
    hasChanges = true
    lines.push(category.title)
    lines.push("")
    for (const item of list) {
      const scopeBadge = item.scope ? `**${item.scope}**：` : ""
      const breakingBadge = item.breaking ? "⚠️ **破坏性变更** · " : ""
      const commitLink = item.hash ? `（[${item.shortHash}](${REPO_URL}/commit/${item.hash})）` : ""
      const details = item.details ?? []
      if (details.length > 0) {
        lines.push(`- ${breakingBadge}${scopeBadge}**${item.description}**${commitLink}`)
        for (const detail of details) {
          lines.push(`  - ${detail}`)
        }
      } else {
        lines.push(`- ${breakingBadge}${scopeBadge}${item.description}${commitLink}`)
      }
    }
    lines.push("")
  }

  if (!hasChanges) {
    lines.push("### 📝 更新说明 · Changes")
    lines.push("")
    lines.push("- 同步最新构建与多平台发行产物。")
    lines.push("")
  }

  lines.push("### 📥 下载与安装 · Downloads")
  lines.push("")
  lines.push("| 平台 · Platform | 安装包 · Package | 大小 · Size | 说明 · Notes |")
  lines.push("| --- | --- | --- | --- |")
  for (const spec of INSTALLER_SPECS) {
    const fileName = `${prefix}${spec.suffix}`
    const meta = assetMap.get(fileName)
    const sizeText = meta ? formatBytes(meta.size) : "—"
    const url = `${REPO_URL}/releases/download/${tag}/${encodeURIComponent(fileName)}`
    lines.push(`| ${spec.platform} | [${fileName}](${url}) | ${sizeText} | ${spec.note} |`)
  }
  lines.push("")
  lines.push("> [!NOTE]")
  lines.push("> - **Windows**：`Setup.exe` 支持自选安装目录与应用内自动更新；`Portable.zip` 解压即用（需系统已装 WebView2 Runtime），不参与自动更新。")
  lines.push("> - **macOS**：暂未配置 Apple 开发者签名与公证，首次打开若提示无法验证，请在「系统设置 → 隐私与安全性」中放行。")
  lines.push("> - **更新校验文件**：附件中的 `.sig` 与 `latest.json` 仅供应用内自动更新验签使用，手动安装无需下载。")
  lines.push("")

  const checksumRows = INSTALLER_SPECS
    .map((spec) => `${prefix}${spec.suffix}`)
    .map((name) => ({ name, sha256: assetMap.get(name)?.sha256 }))
    .filter((entry) => entry.sha256)

  if (checksumRows.length > 0) {
    lines.push("<details>")
    lines.push("<summary>🔐 SHA-256 校验值 · Checksums</summary>")
    lines.push("")
    lines.push("```text")
    for (const row of checksumRows) {
      lines.push(`${row.sha256}  ${row.name}`)
    }
    lines.push("```")
    lines.push("")
    lines.push("</details>")
    lines.push("")
  }

  const compareUrl = prevTag
    ? `${REPO_URL}/compare/${prevTag}...${tag}`
    : `${REPO_URL}/commits/${tag}`
  lines.push(`**完整变更记录 · Full Changelog**: ${compareUrl}`)
  lines.push("")

  return lines.join("\n")
}

function collectAssetsFromDir(dir) {
  if (!dir || !existsSync(dir)) return []
  return readdirSync(dir)
    .sort()
    .map((name) => {
      const fullPath = join(dir, name)
      const st = statSync(fullPath)
      if (!st.isFile()) return null
      const sha256 = createHash("sha256").update(readFileSync(fullPath)).digest("hex")
      return { name, size: st.size, sha256 }
    })
    .filter(Boolean)
}

function readGitCommits(prevTag) {
  const range = prevTag ? `${prevTag}..HEAD` : "HEAD"
  const raw = execFileSync("git", ["log", range, "--no-merges", "--format=%H%x1f%s%x1f%b%x1e"], { encoding: "utf8" })
  return parseCommitLog(raw)
}

function readGitTags() {
  const raw = execFileSync("git", ["tag", "--list", "v*", "--merged", "HEAD"], { encoding: "utf8" })
  return raw.split(/\r?\n/).filter(Boolean)
}

function readOpt(args, flag) {
  const index = args.indexOf(flag)
  return index === -1 ? null : args[index + 1] ?? null
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const args = process.argv.slice(2)
  const version = readOpt(args, "--version")
  const tag = readOpt(args, "--tag") ?? (version ? `v${version}` : null)
  const assetsDir = readOpt(args, "--assets-dir")
  const outNotes = readOpt(args, "--out-notes")
  const outSummary = readOpt(args, "--out-summary")
  const date = readOpt(args, "--date") ?? new Date().toISOString().slice(0, 10)

  if (!version || !tag) {
    throw new Error("用法：node scripts/release/release-notes.mjs --version <X.Y.Z> [--tag vX.Y.Z] [--assets-dir dir] [--out-notes release-notes.md] [--out-summary updater-notes.txt]")
  }

  const prevTag = readOpt(args, "--prev-tag") ?? findPreviousTag(readGitTags(), tag)
  const commits = readGitCommits(prevTag)
  const assets = collectAssetsFromDir(assetsDir)
  const markdown = buildReleaseNotes({ version, tag, prevTag, date, commits, assets })
  const summary = buildUpdaterNotes(commits, tag)

  if (outNotes) {
    writeFileSync(outNotes, markdown, "utf8")
  } else {
    process.stdout.write(markdown)
  }
  if (outSummary) {
    writeFileSync(outSummary, summary, "utf8")
  }
}
