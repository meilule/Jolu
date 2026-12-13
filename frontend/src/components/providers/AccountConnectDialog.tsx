import { useConnections } from "@/hooks/useConnections"
import { canLiveFetchModels,gatewayApi } from "@/lib/gatewayApi"
import type { ProviderId } from "@/lib/providerCatalog"
import { providersApi } from "@/lib/providersApi"
import { ConnectDialog } from "./ConnectDialog"

/** 所有入口复用同一连接表单和保存规则；保存后刷新发起操作的页面。 */
export function AccountConnectDialog({ platform, onClose, onSaved }: {
  platform: ProviderId
  onClose: () => void
  onSaved?: () => void
}) {
  const conn = useConnections()
  const readLocal = async (provider: string, kind: "auth" | "api", name?: string, edition?: string, serve = true) => {
    const before = new Set((await providersApi.listConnections()).map(c => c.id))
    const summary = await conn.readLocal(provider, kind, name, edition, serve)
    const added = (await providersApi.listConnections()).filter(c => !before.has(c.id) && c.platform === provider && c.kind === kind && (!edition || c.edition === edition))
    await Promise.all(added.map(c => providersApi.setConnectionPaused(c.id, false)))
    if (serve && added.length) {
      await gatewayApi.setServeMany(added.map(c => c.id), true).catch(() => {})
      const fetchable = added.filter(c => canLiveFetchModels(c.platform, c.kind))
      if (fetchable.length) {
        void Promise.allSettled(fetchable.map(c => gatewayApi.refreshModels(c.id)))
      }
    }
    if (added.length) await conn.reload()
    return summary
  }
  return <ConnectDialog platform={platform} actions={{ connections: conn.connections, readLocal, add: conn.add }} onClose={onClose} onSaved={onSaved} />
}
