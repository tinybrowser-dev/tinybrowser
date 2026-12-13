import { CORE_MODULE_NAMES } from "@tinybrowser/wasm"
import coreWasmUrl from "@tinybrowser/wasm/core.wasm?url"
import core2WasmUrl from "@tinybrowser/wasm/core2.wasm?url"
import core3WasmUrl from "@tinybrowser/wasm/core3.wasm?url"

export const CORE_WASM_URL = coreWasmUrl

const MODULE_URLS: ReadonlyMap<string, string> = new Map([
  [CORE_MODULE_NAMES.core, coreWasmUrl],
  [CORE_MODULE_NAMES.core2, core2WasmUrl],
  [CORE_MODULE_NAMES.core3, core3WasmUrl],
])

export function wasmModuleUrl(name: string): string {
  const url = MODULE_URLS.get(name)
  if (url === undefined) throw new Error(`unknown tinybrowser core module: ${name}`)
  return url
}
