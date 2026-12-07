/**
 * 5.10 成本调优建议（后端 `tune.rs`，移植 magpie tune）的类型与文案。无画板，界面待确认。
 */

import { t } from "../i18n/core.ts"

export interface TunePointDto { value: number; cost: number; compacts: number }

export interface TuneFactsDto {
  calls: number
  streams: number
  compacts: number
  quick: number
  pause: number
  away: number
}

export interface TuneCompactionDto {
  model: string
  current: number
  /** 0 = 模型窗口未知 */
  window: number
  best: number
  cost: number
  low: number
  curve: TunePointDto[]
  facts: TuneFactsDto
}

export interface TuneTtlDto {
  current: string
  current_inferred: boolean
  best: string
  cost: number
  low: number
  facts: TuneFactsDto
}

export interface TuneAgentDto {
  platform: "claude" | "codex" | string
  calls: number
  compact_setting: number | null
  compactions: TuneCompactionDto[]
  cache: TuneTtlDto | null
}

export const kTokens = (n: number) => `${Math.round(n / 1000)}K`

export function savedShare(cost: number, low: number): string {
  if (!(cost > 0)) return "0%"
  return `${Math.round(((cost - low) / cost) * 100)}%`
}

export function agentName(platform: string): string {
  return platform === "claude" ? "Claude Code" : platform === "codex" ? "Codex" : platform
}

/** 一条压缩窗口建议的文案 */
export function compactionLine(c: TuneCompactionDto, setting: number | null): { title: string; detail: string; change: boolean } {
  const now = setting == null
    ? t("现在约 {tokens}（没设，按压缩点推断）", { tokens: kTokens(c.current) })
    : t("现在 {tokens}", { tokens: kTokens(c.current) })
  const facts = t("{calls} 次调用 · {streams} 个会话 · 压缩 {compacts} 次", {
    calls: c.facts.calls,
    streams: c.facts.streams,
    compacts: c.facts.compacts,
  })
  if (c.best === c.current) return { title: t("{model}：{now}，保持即可", { model: c.model, now }), detail: facts, change: false }
  const detail = c.window > 0
    ? facts
    : t("{facts} · 模型窗口未知，建议值可能超过它，改前先核对", { facts })
  return {
    title: t("{model}：{now} → 建议 {best}，加权 Token 省 {saved}", {
      model: c.model,
      now,
      best: kTokens(c.best),
      saved: savedShare(c.cost, c.low),
    }),
    detail,
    change: true,
  }
}

/** 提示词缓存建议的文案 */
export function ttlLine(ttl: TuneTtlDto): { title: string; detail: string; change: boolean } {
  const gaps = t("调用间隔 5 分钟内 {quick}% · 5 分钟到 1 小时 {pause}% · 超过 1 小时 {away}%", {
    quick: Math.round(ttl.facts.quick * 100),
    pause: Math.round(ttl.facts.pause * 100),
    away: Math.round(ttl.facts.away * 100),
  })
  if (ttl.best === ttl.current) {
    return {
      title: ttl.current_inferred
        ? t("提示词缓存：{current}（按 5 分钟推断：记录里没有 1 小时写入的拆分），保持即可", { current: ttl.current })
        : t("提示词缓存：{current}，保持即可", { current: ttl.current }),
      detail: gaps,
      change: false,
    }
  }
  return {
    title: ttl.current_inferred
      ? t("提示词缓存：{current}（按 5 分钟推断：记录里没有 1 小时写入的拆分） → 建议 {best}，加权 Token 省 {saved}", {
          current: ttl.current,
          best: ttl.best,
          saved: savedShare(ttl.cost, ttl.low),
        })
      : t("提示词缓存：{current} → 建议 {best}，加权 Token 省 {saved}", {
          current: ttl.current,
          best: ttl.best,
          saved: savedShare(ttl.cost, ttl.low),
        }),
    detail: gaps,
    change: true,
  }
}
