import { common } from "./common.ts"
import { nav } from "./nav.ts"
import { tray } from "./tray.ts"
import { settings } from "./settings.ts"
import { settingsOps } from "./settingsOps.ts"
import { island } from "./island.ts"
import { islandCapsule } from "./islandCapsule.ts"
import { providers } from "./providers.ts"
import { providersExtra } from "./providersExtra.ts"
import { dynamic } from "./dynamic.ts"
import { checkin } from "./checkin.ts"
import { usage } from "./usage.ts"
import { sessions } from "./sessions.ts"
import { automation } from "./automation.ts"
import { skills } from "./skills.ts"
import { mcp } from "./mcp.ts"
import { agents } from "./agents.ts"
import { gateway } from "./gateway.ts"
import { gatewayExtra } from "./gatewayExtra.ts"

export const EN_DOMAIN_MODULES: Record<string, Record<string, string>> = {
  common,
  nav,
  tray,
  settings,
  settingsOps,
  island,
  islandCapsule,
  providers,
  providersExtra,
  dynamic,
  checkin,
  usage,
  sessions,
  automation,
  skills,
  mcp,
  agents,
  gateway,
  gatewayExtra,
}

export const EN_CATALOG: Record<string, string> = {
  ...common,
  ...nav,
  ...tray,
  ...settings,
  ...settingsOps,
  ...island,
  ...islandCapsule,
  ...providers,
  ...providersExtra,
  ...dynamic,
  ...checkin,
  ...usage,
  ...sessions,
  ...automation,
  ...skills,
  ...mcp,
  ...agents,
  ...gateway,
  ...gatewayExtra,
}
