import {
  PROVIDERS,
  providerEntry,
  providerName,
  type ProviderConnection,
  type ProviderEntry,
  type ProviderId,
} from "./providerCatalog.ts"

const LOOPBACK_HOSTS = new Set(["127.0.0.1", "localhost", "::1", "[::1]"])

function normalizeBaseUrl(url: string): string {
  return url.trim().replace(/\/+$/, "").toLowerCase()
}

function compileHostPattern(pattern: string): RegExp {
  const escaped = pattern
    .trim()
    .toLowerCase()
    .replace(/[.+?^${}()|[\]\\]/g, "\\$&")
    .replace(/\*/g, ".+")
  return new RegExp(`^${escaped}$`)
}

interface PresetLookup {
  exactUrls: Map<string, ProviderId>
  hosts: Map<string, ProviderId>
  hostPatterns: Array<{ regex: RegExp; id: ProviderId }>
  localPorts: Map<string, ProviderId>
}

/**
 * 从 `PROVIDERS` 单一配置源自动派生 URL / 官方域名 / 通配域名 / 历史旧域名 / 本机默认端口索引。
 * 后续新增任意生态只要在 `PROVIDERS` 登记元数据，供应商页、灵动岛与托盘菜单自动同步。
 */
function buildPresetLookup(entries: readonly ProviderEntry[]): PresetLookup {
  const exactUrls = new Map<string, ProviderId>()
  const hosts = new Map<string, ProviderId>()
  const hostPatterns: Array<{ regex: RegExp; id: ProviderId }> = []
  const localPorts = new Map<string, ProviderId>()

  const registerUrl = (rawUrl: string, id: ProviderId) => {
    const norm = normalizeBaseUrl(rawUrl)
    if (!norm) return
    if (!exactUrls.has(norm)) exactUrls.set(norm, id)
    try {
      const parsed = new URL(rawUrl.trim())
      const host = parsed.hostname.toLowerCase()
      if (LOOPBACK_HOSTS.has(host)) {
        if (parsed.port && !localPorts.has(parsed.port)) localPorts.set(parsed.port, id)
      } else if (host && !hosts.has(host)) {
        hosts.set(host, id)
      }
    } catch {
      // 忽略无效模板 URL
    }
  }

  for (const entry of entries) {
    if (entry.id === "custom") continue
    if (entry.baseUrl?.value) registerUrl(entry.baseUrl.value, entry.id)
    for (const choice of entry.baseUrlChoices ?? []) {
      registerUrl(choice.value, entry.id)
    }
    for (const legacyHost of entry.legacyHosts ?? []) {
      const host = legacyHost.trim().toLowerCase()
      if (host && !hosts.has(host)) hosts.set(host, entry.id)
    }
    for (const pattern of entry.hostPatterns ?? []) {
      if (pattern.trim()) hostPatterns.push({ regex: compileHostPattern(pattern), id: entry.id })
    }
  }

  return { exactUrls, hosts, hostPatterns, localPorts }
}

let cachedLookup: PresetLookup | null = null

function getPresetLookup(): PresetLookup {
  return (cachedLookup ??= buildPresetLookup(PROVIDERS))
}

/**
 * `custom` 连接按服务地址反查厂商预设：完全由 `PROVIDERS` 派生精确 URL、官方域名、
 * 声明式通配/旧域名与本机默认端口；自建中转或未知地址保持 `"custom"`。
 * 仅用于品牌图标、卡片分组与名称展示，不参与后端能力推断。
 */
export function customPresetProviderId(baseUrl?: string | null): ProviderId {
  if (!baseUrl?.trim()) return "custom"
  const lookup = getPresetLookup()
  const target = normalizeBaseUrl(baseUrl)
  const exactHit = lookup.exactUrls.get(target)
  if (exactHit) return exactHit

  try {
    const parsed = new URL(baseUrl.trim())
    const host = parsed.hostname.toLowerCase()
    const hostHit =
      lookup.hosts.get(host) ??
      (host.startsWith("api.") ? lookup.hosts.get(host.slice(4)) : undefined)
    if (hostHit) return hostHit

    for (const { regex, id } of lookup.hostPatterns) {
      if (regex.test(host)) return id
    }

    if (parsed.port) {
      const portHit = lookup.localPorts.get(parsed.port)
      if (portHit) return portHit
    }
  } catch {
    // 非法 URL 保持 custom
  }
  return "custom"
}

export function connectionLogoId(connection: ProviderConnection): ProviderId {
  if (connection.platformId === "custom" && connection.baseUrl) {
    return customPresetProviderId(connection.baseUrl)
  }
  return connection.platformId as ProviderId
}

export interface ConnectionDisplayIdentity {
  /** 品牌图标 ID（自动经 `PROVIDERS` 反查；未知自定义中转返回 `"custom"`） */
  logoId: ProviderId
  /** 命中已知平台 / 预设时的品牌展示名；未知自定义中转返回 `null`（避免硬拼「自定义供应商 ·」） */
  brandName: string | null
  /** 兜底平台名（未知自定义返回「自定义供应商」，其余同 `brandName`） */
  platformName: string
}

export interface ConnectionLabelInput extends ProviderConnection {
  name?: string | null
  baseName?: string | null
}

/**
 * 统一解析连接的品牌图标与展示名（灵动岛、托盘菜单、分身管理与主面板共用唯一口径）。
 */
export function connectionDisplayIdentity(
  connection: ProviderConnection,
  fallbackPlatformName?: string,
): ConnectionDisplayIdentity {
  if (connection.platformId === "custom") {
    const presetId = customPresetProviderId(connection.baseUrl)
    if (presetId !== "custom") {
      const name = providerEntry(presetId).name
      return { logoId: presetId, brandName: name, platformName: name }
    }
    return {
      logoId: "custom",
      brandName: null,
      platformName: fallbackPlatformName ?? providerName("custom"),
    }
  }
  const logoId = connectionLogoId(connection)
  const name = fallbackPlatformName ?? providerName(connection.platformId)
  return { logoId, brandName: name, platformName: name }
}

function includesBrandName(displayName: string, brandName: string): boolean {
  const lower = displayName.toLowerCase()
  const brandLower = brandName.toLowerCase()
  if (lower.includes(brandLower)) return true
  const shortBrand = brandName.split(/[（(]/)[0]?.trim().toLowerCase()
  return Boolean(shortBrand && shortBrand.length >= 2 && lower.includes(shortBrand))
}

/**
 * 灵动岛主标题展示名：已知平台/预设显示品牌名；未知自定义中转优先显示用户自定义名，空名兜底平台名。
 */
export function connectionDisplayLabel(
  connection: ConnectionLabelInput,
  fallbackPlatformName?: string,
): string {
  const identity = connectionDisplayIdentity(connection, fallbackPlatformName)
  if (identity.brandName) return identity.brandName
  return connection.baseName?.trim() || connection.name?.trim() || identity.platformName
}

/**
 * 抽屉 / 托盘菜单 / 分身下拉里的连接选项标题：
 * - 已知平台/预设在连接名尚未包含品牌词时拼接 `品牌 · 连接名`；
 * - 未知自定义中转不硬拼「自定义供应商 · 」，空名时兜底「自定义供应商」。
 */
export function connectionOptionTitle(
  connection: ConnectionLabelInput,
  fallbackPlatformName?: string,
): string {
  const identity = connectionDisplayIdentity(connection, fallbackPlatformName)
  const displayName = connection.name?.trim() || connection.baseName?.trim() || identity.platformName
  if (!identity.brandName || includesBrandName(displayName, identity.brandName)) {
    return displayName
  }
  return `${identity.brandName} · ${displayName}`
}
