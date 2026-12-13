export const isTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window

export async function invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  if (!isTauri) throw new Error("not-tauri")
  const { invoke: tauriInvoke } = await import("@tauri-apps/api/core")
  return tauriInvoke<T>(command, args)
}
