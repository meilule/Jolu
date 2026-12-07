import { ConfirmDialog } from "@/components/ui/ConfirmDialog"
import { useI18n } from "@/i18n"

/** 画板 68：停止调度，保留运行记录和已经完成的文件修改。 */
export function CancelTaskDialog({ name, running, onClose, onConfirm }: { name: string; running: boolean; onClose: () => void; onConfirm: () => Promise<void> }) {
  const { t } = useI18n()
  return <ConfirmDialog title={t("取消「{name}」？", { name })}
    description={running ? t("停止后续等待与调度，保留运行记录和已经完成的文件修改。正在执行的运行会被停止。") : t("停止后续等待与调度，保留运行记录和已经完成的文件修改。")}
    confirmLabel={t("确认取消")} cancelLabel={t("继续等待")} busyLabel={t("正在取消…")} width={440} danger onClose={onClose} onConfirm={onConfirm} />
}
