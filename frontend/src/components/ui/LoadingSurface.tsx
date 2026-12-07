import type { ReactNode } from "react"
import { cn } from "@/lib/utils"
import { useI18n } from "@/i18n"
import { useContentMotion } from "@/lib/motion"
import { METRIC_GRID } from "./MetricGrid"

export type SkeletonLayout = "stats" | "providers" | "accounts" | "calendar" | "island" | "tasks" | "table" | "cards" | "settings" | "sessions" | "messages"

function Bar({ className }: { className?: string }) {
  return <span aria-hidden className={cn("skeleton-bar block h-3 rounded-md", className)} />
}

/** 首帧显示布局占位；等待期间持续柔光，不人为延迟已就绪的数据。 */
export function LoadingSurface({ layout = "table", label, className }: {
  layout?: SkeletonLayout; label?: string; className?: string
}) {
  const { t } = useI18n()
  const resolvedLabel = label ?? t("正在加载")
  const rows = <div className="flex flex-col gap-5">{Array.from({ length: 5 }, (_, i) => <div key={i} className="flex items-center gap-4"><Bar className="size-8 shrink-0" /><div className="flex flex-1 flex-col gap-2"><Bar className={i % 2 ? "w-2/3" : "w-1/2"} /><Bar className="h-2 w-1/3" /></div><Bar className="w-16" /></div>)}</div>
  const card = <div className="flex h-[100px] flex-col gap-2 rounded-jn-card border border-jn-line bg-jn-surface p-3.5 shadow-jn-surface"><Bar className="w-1/3" /><Bar className="h-7 w-2/3" /><Bar className="h-2 w-1/2" /></div>
  return <div role="status" aria-label={resolvedLabel} aria-busy="true" className={cn("loading-surface min-w-0 w-full",layout==="accounts"&&"flex min-h-0 flex-col", className)}>
    <span className="sr-only">{resolvedLabel}</span>
    <div aria-hidden className={cn("skeleton-content flex flex-col gap-3",layout==="accounts"&&"min-h-0 flex-1")}>
      {layout === "providers" ? <><Bar className="h-7 w-44" /><div className="@container min-w-0"><div className="grid grid-cols-1 gap-4 @[620px]:grid-cols-2 @[920px]:grid-cols-3 @[1200px]:grid-cols-4">{Array.from({ length: 10 }, (_, i) => <div key={i} className="flex h-[160px] flex-col gap-4 rounded-jn-card border border-jn-line bg-jn-surface p-4 shadow-jn-surface"><Bar className="size-6" /><Bar className="w-2/3" /><Bar className="h-8 w-full" /></div>)}</div></div></>
      : layout === "accounts" ? <><Bar className="h-9 w-44 shrink-0" /><Bar className="h-9 w-2/3 shrink-0" /><div className="@container min-h-0 flex-1"><div className="grid content-start gap-3 grid-cols-1 @[620px]:grid-cols-2 @[920px]:grid-cols-3 @[1200px]:grid-cols-4">{Array.from({length:8},(_,i)=><div key={i} className="flex min-h-0 flex-col gap-3 rounded-jn-card border border-jn-line bg-jn-surface p-3 shadow-jn-surface"><Bar className="h-6 w-3/4" /><Bar className="h-2 w-2/3" /><Bar className="h-7" /><Bar className="h-7" /><Bar className="mt-auto h-7" /></div>)}</div></div></>
      : layout === "calendar" ? <div className="flex h-[175px] flex-col gap-2"><Bar className="h-4 w-3/4" /><div className="skeleton-calendar grid flex-1 grid-cols-[repeat(53,minmax(0,1fr))] gap-[3px]">{Array.from({ length: 53 }, (_, i) => <div key={i} className="flex flex-col gap-[3px]">{Array.from({ length: 7 }, (_, j) => <Bar key={j} className="h-[19px] rounded-[3px]" />)}</div>)}</div></div>
      : layout === "island" ? <><Bar className="h-[60px]" /><div className="grid grid-cols-2 gap-5"><Bar className="h-[210px]" /><Bar className="h-[210px]" /></div><Bar className="h-[150px]" /><Bar className="h-[60px]" /><Bar className="h-[60px]" /></>
      : layout === "tasks" ? <><div className="@container min-w-0"><div className={METRIC_GRID}>{[0,1,2,3].map(i => <div key={i}>{card}</div>)}</div></div><div className="rounded-jn-card border border-jn-line bg-jn-surface p-4 shadow-jn-surface">{rows}</div></>
      : layout === "stats" ? <><div className="@container min-w-0"><div className={METRIC_GRID}>{[0, 1, 2, 3].map(i => <div key={i}>{card}</div>)}</div></div><div className="grid grid-cols-[2fr_1fr] gap-4"><Bar className="h-[250px]" /><Bar className="h-[250px]" /></div><div className="rounded-jn-card border border-jn-line bg-jn-surface p-4 shadow-jn-surface">{rows}</div></>
      : layout === "cards" ? <div className="grid grid-cols-2 gap-4">{[0, 1, 2, 3].map(i => <div key={i}>{card}</div>)}</div>
      : layout === "sessions" ? <div className="grid min-h-[600px] grid-cols-[1fr_2fr] gap-4"><div className="rounded-jn-card border border-jn-line bg-jn-surface p-4 shadow-jn-surface">{rows}</div><div className="flex flex-col gap-6 rounded-jn-card border border-jn-line bg-jn-surface p-5 shadow-jn-surface"><Bar className="w-1/3" /><Bar className="h-20 w-full" /><Bar className="h-32 w-4/5" /></div></div>
      : layout === "messages" ? <div className="flex min-h-52 flex-col gap-5"><Bar className="h-16 w-4/5 self-end" /><Bar className="h-24 w-full" /><Bar className="h-12 w-3/4" /></div>
      : <div className={cn("rounded-jn-card border border-jn-line bg-jn-surface p-5 shadow-jn-surface", layout === "settings" && "min-h-[360px]")}>{rows}</div>}
    </div>
  </div>
}

/** 不重挂载内容；刷新仍显示原数据，只在页面标识或首次就绪变化时过渡。 */
export function ContentTransition({ identity, children, className }: { identity: string; children: ReactNode; className?: string }) {
  const ref = useContentMotion(identity)
  return <div ref={ref} className={cn("min-w-0", className)}>{children}</div>
}
