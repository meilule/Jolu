import { invoke } from "./transport.ts"
import type { CommandMap } from "./providerContracts.ts"

export function invokeCommand<K extends keyof CommandMap>(
  command: K,
  ...args: keyof CommandMap[K]["args"] extends never ? [args?: CommandMap[K]["args"]] : [args: CommandMap[K]["args"]]
): Promise<CommandMap[K]["result"]> {
  return invoke<CommandMap[K]["result"]>(command, args[0])
}
