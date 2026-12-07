import { useState } from "react"
import { useI18n } from "@/i18n"
import { PageTabs, Tabs } from "@/ui"
import { SkillsView } from "./SkillsView"
import { McpToolsView } from "@/components/mcp/McpToolsView"

export type ExtensionTab = "skills" | "mcp"

/**
 * 扩展与工具（合并入口）：页头分段切换 Skills 与 MCP 工具（M-01～M-04）。
 */
export function ExtensionsView({ active, initialTab = "skills" }: { active: boolean; initialTab?: ExtensionTab }) {
  const { t } = useI18n()
  const [tab, setTab] = useState<ExtensionTab>(initialTab)

  return (
    <>
      <PageTabs active={active}>
        <Tabs
          style="segment"
          value={tab}
          onChange={setTab}
          items={[
            { key: "skills", label: "Skills" },
            { key: "mcp", label: t("MCP 工具") },
          ]}
        />
      </PageTabs>
      {tab === "skills" ? <SkillsView active={active} /> : <McpToolsView active={active} />}
    </>
  )
}
