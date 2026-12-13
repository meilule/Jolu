import { execFileSync } from "node:child_process"
import { createHash } from "node:crypto"
import { existsSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs"
import { basename, join, resolve } from "node:path"
import { fileURLToPath, pathToFileURL } from "node:url"

const REPO_URL = "https://github.com/meilule/Jolu"
const TAG_PATTERN = /^v(\d+)\.(\d+)\.(\d+)$/
const CONVENTIONAL_PATTERN = /^([a-zA-Z]+)(?:\(([^)]+)\))?(!)?:\s*(.+)$/
const RELEASE_NOTES_DIRECTIVE_PATTERN = /^(?:release-notes|用户更新说明|用户更新)\s*[:：]\s*(.*)$/i
const NONE_DIRECTIVE_VALUE_PATTERN = /^(?:none|skip|ignore|无|略|忽略)$/i
const TRAILER_PATTERN = /^[A-Za-z][A-Za-z0-9-]*:\s+\S/
const BULLET_PATTERN = /^(?:[-*•]|\d+[.)])\s+(.+)$/
const USER_FACING_TYPES = new Set(["feat", "fix", "perf"])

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
  { key: "breaking", title: "### ⚠️ 重要变更 · Breaking Changes", types: new Set() },
  { key: "feat", title: "### ✨ 新功能 · Features", types: new Set(["feat"]) },
  { key: "fix", title: "### 🐛 问题修复 · Bug Fixes", types: new Set(["fix"]) },
  { key: "perf", title: "### ⚡ 性能与优化 · Improvements", types: new Set(["perf"]) },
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

/** 解析提交正文：拆分普通开发要点与可选的用户更新说明指令（Release-Notes / 用户更新） */
function parseBodyStructure(body) {
  if (!body || !body.trim()) {
    return { details: [], releaseNotesMode: "default", releaseNotes: [] }
  }
  const details = []
  const releaseNotes = []
  let mode = "default"
  let current = null
  let currentTarget = "details"
  let inDirectiveBlock = false

  const flush = () => {
    if (!current) return
    const cleaned = cleanSubject(current)
    if (cleaned) {
      if (currentTarget === "releaseNotes") {
        releaseNotes.push(cleaned)
      } else {
        details.push(cleaned)
      }
    }
    current = null
  }

  for (const rawLine of body.replace(/\r\n/g, "\n").split("\n")) {
    const trimmed = rawLine.trim()
    if (!trimmed) {
      flush()
      inDirectiveBlock = false
      currentTarget = "details"
      continue
    }

    const directive = RELEASE_NOTES_DIRECTIVE_PATTERN.exec(trimmed)
    if (directive) {
      flush()
      const inlineValue = directive[1].trim()
      if (NONE_DIRECTIVE_VALUE_PATTERN.test(inlineValue)) {
        mode = "none"
        inDirectiveBlock = false
        currentTarget = "details"
        continue
      }
      inDirectiveBlock = true
      currentTarget = "releaseNotes"
      if (inlineValue) {
        const bullet = BULLET_PATTERN.exec(inlineValue)
        current = bullet ? bullet[1].trim() : inlineValue
      }
      continue
    }

    if (/^BREAKING CHANGE:\s*/i.test(trimmed)) {
      flush()
      inDirectiveBlock = false
      currentTarget = "details"
      current = `⚠️ 破坏性变更：${trimmed.replace(/^BREAKING CHANGE:\s*/i, "").trim()}`
      continue
    }

    if (TRAILER_PATTERN.test(trimmed)) {
      flush()
      inDirectiveBlock = false
      currentTarget = "details"
      continue
    }

    if (inDirectiveBlock) {
      const bullet = BULLET_PATTERN.exec(trimmed)
      if (bullet) {
        flush()
        current = bullet[1].trim()
      } else if (current) {
        current = `${current} ${trimmed}`
      } else {
        current = trimmed
      }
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

  if (mode !== "none" && releaseNotes.length > 0) {
    mode = "custom"
  }
  return {
    details,
    releaseNotesMode: mode,
    releaseNotes: mode === "custom" ? releaseNotes : [],
  }
}

/** 从提交正文中提取普通开发要点列表（自动跳过 Git trailer、[skip ci] 与用户更新说明指令） */
export function parseBodyDetails(body) {
  return parseBodyStructure(body).details
}

/** 从提交正文中提取面向用户的更新指令（default / none / custom） */
export function parseReleaseNoteDirective(body) {
  const { releaseNotesMode, releaseNotes } = parseBodyStructure(body)
  return { mode: releaseNotesMode, items: releaseNotes }
}

/** 解析单条提交记录（type / scope / breaking / description / details / releaseNotes） */
export function parseCommitRecord({ hash, subject, body = "" }) {
  const cleaned = cleanSubject(subject)
  if (!cleaned || isNoiseCommit(cleaned)) return null

  const shortHash = hash.slice(0, 7)
  const { details, releaseNotesMode, releaseNotes } = parseBodyStructure(body)
  const hasBreakingFooter = details.some((item) => item.startsWith("⚠️ 破坏性变更："))
  const match = CONVENTIONAL_PATTERN.exec(cleaned)
  if (!match) {
    return {
      hash,
      shortHash,
      type: "other",
      scope: null,
      breaking: hasBreakingFooter,
      description: cleaned,
      details,
      releaseNotesMode,
      releaseNotes,
    }
  }
  const [, rawType, scope = null, bang = "", description] = match
  return {
    hash,
    shortHash,
    type: rawType.toLowerCase(),
    scope: scope?.trim() || null,
    breaking: bang === "!" || hasBreakingFooter,
    description: description.trim(),
    details,
    releaseNotesMode,
    releaseNotes,
  }
}

/** 筛选应写入面向用户更新说明的提交，并确定目标分组 */
export function selectUserFacingCommits(commits) {
  const selected = []
  for (const commit of commits) {
    const mode = commit.releaseNotesMode ?? "default"
    if (mode === "none") continue

    const hasCustom = mode === "custom" && Array.isArray(commit.releaseNotes) && commit.releaseNotes.length > 0
    if (!hasCustom && !USER_FACING_TYPES.has(commit.type) && !commit.breaking) {
      continue
    }

    let categoryKey = "perf"
    if (USER_FACING_TYPES.has(commit.type)) {
      categoryKey = commit.type
    } else if (commit.breaking) {
      categoryKey = "breaking"
    }

    selected.push({
      ...commit,
      categoryKey,
      useCustomReleaseNotes: hasCustom,
    })
  }
  return selected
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

function truncateText(text, limit) {
  return text.length > limit ? `${text.slice(0, limit - 3)}…` : text
}

function stripDuplicateReleaseHeading(markdown, tag) {
  const lines = markdown.replace(/\r\n/g, "\n").trim().split("\n")
  if (lines.length > 0) {
    const first = lines[0].trim()
    if (/^#{1,2}\s+/.test(first) && (first.includes(tag) || /^#{1,2}\s+Jolu\b/i.test(first))) {
      lines.shift()
      while (lines.length > 0 && !lines[0].trim()) {
        lines.shift()
      }
    }
  }
  return lines.join("\n").trim()
}

function buildUpdaterNotesFromManual(manualNotes, tag) {
  const body = stripDuplicateReleaseHeading(manualNotes, tag)
  const bullets = []
  const plainLines = []
  let inCodeFence = false

  for (const rawLine of body.split("\n")) {
    const trimmed = rawLine.trim()
    if (/^```/.test(trimmed)) {
      inCodeFence = !inCodeFence
      continue
    }
    if (inCodeFence || !trimmed || /^#{1,6}\s+/.test(trimmed) || /^[-*_]{3,}$/.test(trimmed)) {
      continue
    }
    const bullet = BULLET_PATTERN.exec(trimmed)
    if (bullet) {
      bullets.push(bullet[1].trim())
    } else if (!trimmed.startsWith("|") && !trimmed.startsWith(">")) {
      plainLines.push(trimmed)
    }
  }

  const picked = (bullets.length > 0 ? bullets : plainLines).slice(0, 6)
  if (picked.length === 0) return null
  if (bullets.length === 0 && picked.length === 1) {
    return truncateText(picked[0], 420)
  }
  return truncateText(picked.map((line) => `• ${line}`).join("\n"), 420)
}

/** 为 latest.json 生成精炼纯文本更新摘要（供应用内 UpdateDialog 展示） */
export function buildUpdaterNotes(commits, tag, { manualNotes = null } = {}) {
  if (manualNotes && manualNotes.trim()) {
    const manualSummary = buildUpdaterNotesFromManual(manualNotes, tag)
    if (manualSummary) return manualSummary
  }

  const picked = selectUserFacingCommits(commits).slice(0, 3)
  if (picked.length === 0) return `Jolu ${tag} 例行维护与稳定性优化`

  const hasCustom = picked.some((item) => item.useCustomReleaseNotes)
  if (hasCustom) {
    const points = picked.flatMap((item) =>
      item.useCustomReleaseNotes ? item.releaseNotes : [item.description],
    )
    if (points.length === 1) {
      return truncateText(points[0], 420)
    }
    const lines = points.slice(0, 6).map((point) => `• ${point}`)
    return truncateText(lines.join("\n"), 420)
  }

  // 单条或少量大提交带有正文要点时，直接展开要点，避免应用内弹窗只有一句话
  const detailBullets = picked.flatMap((item) => item.details ?? [])
  if (picked.length <= 2 && detailBullets.length > 0) {
    const headline = picked.map((item) => item.description).join("；")
    const lines = [headline, ...detailBullets.slice(0, 6).map((d) => `• ${d}`)]
    return truncateText(lines.join("\n"), 420)
  }

  const joined = picked.map((item) => item.description).join("；")
  return truncateText(joined, 240)
}

/** 构造 GitHub Release 完整中英双语 Markdown 说明 */
export function buildReleaseNotes({ version, tag, prevTag = null, date, commits = [], assets = [], manualNotes = null }) {
  const prefix = `Jolu-v${version}-`
  const assetMap = new Map(assets.map((asset) => [asset.name, asset]))
  const lines = []

  lines.push(`## Jolu ${tag}${date ? `（${date}）` : ""}`)
  lines.push("")

  const cleanedManual = manualNotes && manualNotes.trim()
    ? stripDuplicateReleaseHeading(manualNotes, tag)
    : ""

  if (cleanedManual) {
    lines.push(cleanedManual)
    lines.push("")
  } else {
    const grouped = new Map(CATEGORIES.map((category) => [category.key, []]))
    for (const commit of selectUserFacingCommits(commits)) {
      grouped.get(commit.categoryKey).push(commit)
    }

    let hasChanges = false
    for (const category of CATEGORIES) {
      const list = grouped.get(category.key) ?? []
      if (list.length === 0) continue
      hasChanges = true
      lines.push(category.title)
      lines.push("")
      for (const item of list) {
        const breakingBadge = item.breaking ? "⚠️ **破坏性变更** · " : ""
        const commitLink = item.hash ? `（[${item.shortHash}](${REPO_URL}/commit/${item.hash})）` : ""
        if (item.useCustomReleaseNotes) {
          for (const entry of item.releaseNotes) {
            lines.push(`- ${breakingBadge}${entry}${commitLink}`)
          }
          continue
        }
        const scopeBadge = item.scope ? `**${item.scope}**：` : ""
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
      lines.push("### 🔧 维护与优化 · Maintenance")
      lines.push("")
      lines.push("- 例行维护与内部稳定性优化，完整工程变更请查看下方对比记录。")
      lines.push("")
    }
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

function resolveManualNotes(tag, explicitPath) {
  if (explicitPath) {
    const target = resolve(explicitPath)
    if (!existsSync(target)) {
      throw new Error(`找不到指定的版本说明文件：${target}`)
    }
    return readFileSync(target, "utf8")
  }
  const tagFile = `${basename(tag)}.md`
  const candidates = [
    resolve("docs", "release-notes", tagFile),
    fileURLToPath(new URL(`../../docs/release-notes/${tagFile}`, import.meta.url)),
  ]
  for (const candidate of candidates) {
    if (existsSync(candidate)) {
      return readFileSync(candidate, "utf8")
    }
  }
  return null
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const args = process.argv.slice(2)
  const version = readOpt(args, "--version")
  const tag = readOpt(args, "--tag") ?? (version ? `v${version}` : null)
  const assetsDir = readOpt(args, "--assets-dir")
  const outNotes = readOpt(args, "--out-notes")
  const outSummary = readOpt(args, "--out-summary")
  const manualNotesPath = readOpt(args, "--manual-notes")
  const date = readOpt(args, "--date") ?? new Date().toISOString().slice(0, 10)

  if (!version || !tag) {
    throw new Error("用法：node scripts/release/release-notes.mjs --version <X.Y.Z> [--tag vX.Y.Z] [--assets-dir dir] [--out-notes release-notes.md] [--out-summary updater-notes.txt] [--manual-notes path]")
  }

  const prevTag = readOpt(args, "--prev-tag") ?? findPreviousTag(readGitTags(), tag)
  const commits = readGitCommits(prevTag)
  const assets = collectAssetsFromDir(assetsDir)
  const manualNotes = resolveManualNotes(tag, manualNotesPath)
  const markdown = buildReleaseNotes({ version, tag, prevTag, date, commits, assets, manualNotes })
  const summary = buildUpdaterNotes(commits, tag, { manualNotes })

  if (outNotes) {
    writeFileSync(outNotes, markdown, "utf8")
  } else {
    process.stdout.write(markdown)
  }
  if (outSummary) {
    writeFileSync(outSummary, summary, "utf8")
  }
}
