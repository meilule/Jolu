import { useCallback, useEffect, useState } from "react"
import {
  BOT_ORB_CONFIG_EVENT,
  BOT_ORB_CONFIG_STORAGE_KEY,
  LEGACY_ACCESSORY_STORAGE_KEY,
  LEGACY_FOOD_STORAGE_KEY,
  patchBotOrbConfig,
  readBotOrbConfig,
  writeBotOrbConfig,
  type BotOrbConfig,
} from "@/lib/botOrbConfig"

/** 订阅并实时同步独立 Bot 圆球自定义配置（支持同窗口即时更新与跨 Tauri 窗口 storage 同步）。 */
export function useBotOrbConfig() {
  const [config, setConfig] = useState<BotOrbConfig>(readBotOrbConfig)

  useEffect(() => {
    const onCustom = (ev: Event) => {
      const detail = (ev as CustomEvent<BotOrbConfig>).detail
      setConfig(detail ?? readBotOrbConfig())
    }
    const onStorage = (ev: StorageEvent) => {
      if (
        ev.key === null ||
        ev.key === BOT_ORB_CONFIG_STORAGE_KEY ||
        ev.key === LEGACY_ACCESSORY_STORAGE_KEY ||
        ev.key === LEGACY_FOOD_STORAGE_KEY
      ) {
        setConfig(readBotOrbConfig())
      }
    }
    window.addEventListener(BOT_ORB_CONFIG_EVENT, onCustom)
    window.addEventListener("storage", onStorage)
    return () => {
      window.removeEventListener(BOT_ORB_CONFIG_EVENT, onCustom)
      window.removeEventListener("storage", onStorage)
    }
  }, [])

  const update = useCallback((patch: Partial<BotOrbConfig>) => {
    setConfig(patchBotOrbConfig(patch))
  }, [])

  const replace = useCallback((next: BotOrbConfig) => {
    setConfig(writeBotOrbConfig(next))
  }, [])

  return { config, update, replace }
}
