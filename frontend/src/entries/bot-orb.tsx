import { BotOrbWindow } from "@/views/capsule/BotOrbWindow"
import { mountLightWindow } from "./lightBootstrap"

mountLightWindow(() => (
  <div className="flex h-full w-full items-start justify-start overflow-hidden bg-transparent">
    <BotOrbWindow />
  </div>
))
