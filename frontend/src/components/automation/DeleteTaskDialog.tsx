import { ConfirmDialog } from "@/components/ui/ConfirmDialog"
import { useI18n } from "@/i18n"

/** 画板 68/69：保留用量统计；失败留在弹窗中，允许重试。 */
export function DeleteTaskDialog({ name, onClose, onConfirm }: { name: string; onClose: () => void; onConfirm: () => Promise<void> }) {
  const { t } = useI18n()
  return <ConfirmDialog title={t("删除任务「{name}」？", { name })}
    description={t("任务和它的运行记录会一起删除，已产生的用量统计保留。此操作无法撤销。")}
    confirmLabel={t("删除")} cancelLabel={t("取消")} busyLabel={t("正在删除…")} width={440} danger onClose={onClose} onConfirm={onConfirm} />
}
