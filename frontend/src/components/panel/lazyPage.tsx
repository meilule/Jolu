import { Component, Suspense, createElement, lazy, useState, type ComponentProps, type ComponentType, type ReactNode } from "react"
import { t, useI18n } from "@/i18n"
import { LoadingSurface, type SkeletonLayout } from "@/components/ui/LoadingSurface"
import { JoluButton } from "@/components/ui/JoluButton"

class PageLoadError extends Error {}

function PageErrorFallback({ label, loadFailed, onRetry }: { label: string; loadFailed: boolean; onRetry: () => void }) {
  const { t } = useI18n()
  const page = t(label)
  return (
    <div role="alert" className="flex items-center justify-between gap-3 rounded-[10px] bg-jn-danger-soft px-4 py-2.5 text-xs text-jn-danger">
      <span>
        {loadFailed
          ? t("{label}暂时无法显示。页面资源加载失败，可以重新加载应用，或切换到其他页面。", { label: page })
          : t("{label}暂时无法显示。请重试。", { label: page })}
      </span>
      <JoluButton size="sm" variant="danger-soft" onClick={loadFailed ? () => window.location.reload() : onRetry}>
        {loadFailed ? t("重新加载应用") : t("重试")}
      </JoluButton>
    </div>
  )
}

function LazyPageFallback({ label, layout, fillHeight }: { label: string; layout: SkeletonLayout; fillHeight: boolean }) {
  const { t } = useI18n()
  return <LoadingSurface className={fillHeight ? "h-full" : undefined} layout={layout} label={t("正在加载{label}", { label: t(label) })} />
}

class PageErrorBoundary extends Component<{ children: ReactNode; label: string; onRetry: () => void }, { failed: boolean; loadFailed: boolean }> {
  state = { failed: false, loadFailed: false }

  static getDerivedStateFromError(error: unknown) { return { failed: true, loadFailed: error instanceof PageLoadError } }

  render() {
    return this.state.failed
      ? <PageErrorFallback label={this.props.label} loadFailed={this.state.loadFailed} onRetry={this.props.onRetry} />
      : this.props.children
  }
}

function ReadyPage({ children, fillHeight }: { children: ReactNode; fillHeight: boolean }) {
  return (
    <div
      className={fillHeight ? "flex h-full min-h-0 min-w-0 flex-1 flex-col overflow-hidden" : "min-w-0"}
    >
      {children}
    </div>
  )
}

/** 在模块顶层创建；普通重渲染复用同一 lazy 实例，支持 `preload()` 空闲 / 悬停预热 chunk。 */
export function createLazyPage<T extends ComponentType<any>>(load: () => Promise<{ default: T }>, label: string, layout: SkeletonLayout, fillHeight = false) {
  let inflight: Promise<{ default: T }> | null = null
  const loadPage = () => {
    inflight ??= load().catch((cause: unknown) => {
      inflight = null
      throw new PageLoadError(t("页面资源加载失败"), { cause })
    })
    return inflight
  }
  let current = lazy(loadPage)
  function LazyPage(props: ComponentProps<T>) {
    const [Page, setPage] = useState(() => current)
    const [attempt, setAttempt] = useState(0)
    const retry = () => {
      inflight = null
      current = lazy(loadPage)
      setPage(() => current)
      setAttempt((value) => value + 1)
    }
    return (
      <PageErrorBoundary key={attempt} label={label} onRetry={retry}>
        <Suspense fallback={<LazyPageFallback label={label} layout={layout} fillHeight={fillHeight} />}>
          <ReadyPage fillHeight={fillHeight}>{createElement(Page, props)}</ReadyPage>
        </Suspense>
      </PageErrorBoundary>
    )
  }
  LazyPage.preload = () => { void loadPage().catch(() => {}) }
  return LazyPage
}
