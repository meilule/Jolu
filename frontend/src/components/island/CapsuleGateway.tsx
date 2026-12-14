import { useI18n } from "@/i18n"
import { PlatformLogo } from "@/components/brand/PlatformLogo"
import { api, isTauri } from "@/lib/api"
import { agentLabel } from "@/lib/gatewayPage"
import {
  filterGatewayWiredAgents, formatDuration, isGatewayBridgeWiring, rejectReason, todayTotalText,
  type ActiveRelay, type ActivityState,
} from "@/lib/gatewayActivity"
import type { GatewayStatusDto, WiringStatusDto } from "@/lib/gatewayApi"
import { AGENT_PLATFORMS } from "@/lib/providers/registry"
import { cn } from "@/lib/utils"

/**
 * 胶囊灵动岛的模型入口部分（Jolu.pen A3-7 / A3-8，设计说明 §8.2）。
 * 只在转发模式且监听已启动时出现；观测模式或关闭时一个元素都不画。
 *
 * Agent → 平台的标识映射在 `lib/providers/registry.ts`：组件里不再写平台字面量。
 */

export function AgentAvatar({ agent, size, className, dot }: { agent: string | null; size: number; className?: string; dot?: boolean }) {
  const { t } = useI18n()
  const platform = agent ? AGENT_PLATFORMS[agent] : undefined
  return (
    <span className={cn("cap-av", className)} title={agent ? agentLabel(agent) : t("未知 Agent")}>
      {platform ? <PlatformLogo platform={platform} size={size} /> : <span className="cap-av-letter" style={{ fontSize: size * 0.75 }}>{agent ? agent.charAt(0).toUpperCase() : "?"}</span>}
      {dot && <i className="cap-av-dot" />}
    </span>
  )
}

/** 已接线的网关 / 桥接 Agent（剔除不经网关的原生直连），按最近一次请求时间排序 */
export function wiredAgents(status: GatewayStatusDto | null, activity: ActivityState): WiringStatusDto[] {
  return filterGatewayWiredAgents(status, activity)
}

/** 胶囊收缩态右侧的头像叠放：最多 3 个，超出 +N；正在转发的描青圈，刚成功的留绿点 */
export function AgentStack({ agents, activity, now }: { agents: WiringStatusDto[]; activity: ActivityState; now: number }) {
  const { t } = useI18n()
  if (agents.length === 0) return null
  const highlight = activity.shown?.phase === "in" ? activity.shown.agent : null
  const okAgent = activity.shown?.phase === "ok" ? activity.shown.agent : null
  const shown = agents.slice(0, 3)
  return (
    <span className="cap-stack" aria-label={t("已接线 {count} 个 Agent", { count: agents.length })}>
      {shown.map((w) => {
        const last = activity.lastByAgent[w.agent]
        const recentOk = w.agent === okAgent || Boolean(last?.ok && now - last.ts < 10_000)
        return <AgentAvatar key={w.agent} agent={w.agent} size={11} className={cn(w.agent === highlight && "hl")} dot={recentOk} />
      })}
      {agents.length > 3 && <span className="cap-av more">+{agents.length - 3}</span>}
    </span>
  )
}

/** 胶囊收缩态的转发路线：Agent → 来源/模型 · 状态 */
export function RelayRoute({ relay }: { relay: ActiveRelay }) {
  const { t } = useI18n()
  const state = relay.phase === "in" ? <span className="cap-c text-xs font-semibold">{t("转发中")}</span>
    : relay.phase === "ok" ? <span className="cap-g cap-num text-xs font-semibold">✓ {formatDuration(relay.durationMs)}</span>
    : <span className="cap-o text-xs font-semibold">{rejectReason(relay.statusCode, relay.phase)}</span>
  return (
    <>
      <span className="cap-route">
        <AgentAvatar agent={relay.agent} size={13} className="cap-av-bare" />
        {relay.agent ? agentLabel(relay.agent) : t("未知 Agent")}
        <span className="cap-arr">→</span>
        <span className="cap-model">{relay.source ? <s>{relay.source}/</s> : null}{relay.model}</span>
      </span>
      {state}
    </>
  )
}

/** 展开态「模型入口」段 */
export function GatewaySection({ status, activity, agents, now }: {
  status: GatewayStatusDto
  activity: ActivityState
  agents: WiringStatusDto[]
  now: number
}) {
  const { t } = useI18n()
  const inFlight = new Map(activity.inFlight.map((r) => [r.agent ?? "", r]))
  const openGateway = () => { if (isTauri) void api.openMainSection("gateway").catch(() => {}) }
  const relayRunning = status.mode === "relay" && status.enabled
  const listenPort = relayRunning ? status.port : (status.bridge_port ?? status.port)
  return (
    <div className="cap-sec cap-col">
      <div className="cap-sh">
        <span className="cap-gwt"><i />{relayRunning ? t("模型入口 · 转发中") : t("单连接路由 · 桥接中")}</span>
        <span className="cap-port cap-num">127.0.0.1:{listenPort}</span>
      </div>
      {agents.length === 0 ? (
        <p className="cap-note">{t("还没有接线的 Agent。在主窗口「模型入口」里把工具接到网关后，这里会显示每次转发的去向。")}</p>
      ) : (
        <div className="cap-ag-list">
          {agents.map((w) => {
            const active = inFlight.get(w.agent)
            const last = activity.lastByAgent[w.agent]
            const drift = Boolean(w.drift)
            const isBridge = isGatewayBridgeWiring(w)
            return (
              <div key={w.agent} className={cn("cap-ag", active && "on")}>
                <AgentAvatar agent={w.agent} size={14} className="cap-avl" />
                <span className="cap-ag-t">
                  <span className="cap-ag-n">{agentLabel(w.agent)}</span>
                  <span className="cap-ag-s">
                    {active ? <>{t("正在用")} <span className="cap-m"><s>{active.source}/</s>{active.model}</span></>
                      : drift ? <span className="cap-o">{w.drift === "unreachable" && isBridge ? t("本地桥接监听未运行") : t("接线配置已被改动")}</span>
                      : last ? <>{t("最近一次")} <span className="cap-m">{last.source ? <s>{last.source}/</s> : null}{last.model}</span></>
                      : t("今天还没有经过网关")}
                  </span>
                </span>
                <span className="cap-ag-r">
                  {active ? <span className="cap-state cap-c">{t("转发中")}</span>
                    : drift ? <span className="cap-state cap-o">{t("需处理")}</span>
                    : isBridge ? <span className="cap-state cap-g">{t("单连接路由")}</span>
                    : <span className="cap-state cap-g">{t("已接线")}</span>}
                  {!active && !drift && last && (
                    <span className="cap-meta">{ago(last.ts, now, t)} · {last.ok ? formatDuration(last.durationMs) : <span className="cap-o">{rejectReason(last.statusCode, "rejected")}</span>}</span>
                  )}
                  {drift && <button type="button" className="cap-fix" onClick={openGateway} onDoubleClick={(e) => e.stopPropagation()}>{t("修复")}</button>}
                </span>
                {active && <span className="cap-flow" />}
              </div>
            )
          })}
        </div>
      )}
      <div className="cap-sum">
        {/* 待确认：截断时的「≥」无画板，按最小版处理 */}
        <div title={activity.todayPartial ? t("流水只保留最近 1000 条，今天更早的请求已被清理，这里是下限") : undefined}><span>{t("今日经网关")}</span><b className="cap-num">{todayTotalText(activity)}</b></div>
        <div><span>{t("成功")}</span><b className="cap-num cap-g">{activity.today.ok}</b></div>
        <div><span>{t("被拒")}</span><b className="cap-num cap-o">{activity.today.rejected}</b></div>
        {activity.today.failed > 0 && <div><span>{t("失败")}</span><b className="cap-num cap-r">{activity.today.failed}</b></div>}
      </div>
      <div className="cap-lnk">
        <span>{t("被拒不会自动换来源")}</span>
        <button type="button" onClick={openGateway} onDoubleClick={(e) => e.stopPropagation()}>{t("打开模型入口 ›")}</button>
      </div>
    </div>
  )
}

function ago(
  ts: number,
  now: number,
  t: (key: string, params?: Record<string, string | number>) => string,
) {
  const minutes = Math.round((now - ts) / 60_000)
  if (minutes < 1) return t("刚刚")
  if (minutes < 60) return t("{n} 分钟前", { n: minutes })
  const hours = Math.round(minutes / 60)
  return hours < 24 ? t("{n} 小时前", { n: hours }) : t("{n} 天前", { n: Math.round(hours / 24) })
}
