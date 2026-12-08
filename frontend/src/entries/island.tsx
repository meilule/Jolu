import { IslandWindow } from "@/views/IslandWindow"
import { mountLightWindow } from "./lightBootstrap"

mountLightWindow(() => (
  <div className="flex h-full w-full items-start justify-start overflow-hidden bg-transparent">
    <IslandWindow />
  </div>
))
