import { CORE_MODULE_NAMES } from "@tinybrowser/wasm"
import coreWasmUrl from "@tinybrowser/wasm/core.wasm?url"
import core2WasmUrl from "@tinybrowser/wasm/core2.wasm?url"
import core3WasmUrl from "@tinybrowser/wasm/core3.wasm?url"

export const CORE_WASM_URL = coreWasmUrl

export type EngineModules = ReadonlyMap<string, WebAssembly.Module>

const MODULE_URLS: ReadonlyArray<readonly [name: string, url: string]> = [
  [CORE_MODULE_NAMES.core, coreWasmUrl],
  [CORE_MODULE_NAMES.core2, core2WasmUrl],
  [CORE_MODULE_NAMES.core3, core3WasmUrl],
]

let engineModules: Promise<EngineModules> | undefined

async function compileEngineModules(): Promise<EngineModules> {
  return new Map(
    await Promise.all(
      MODULE_URLS.map(
        async ([name, url]) => [name, await WebAssembly.compileStreaming(fetch(url))] as const,
      ),
    ),
  )
}

export function loadEngineModules(): Promise<EngineModules> {
  engineModules ??= compileEngineModules().catch((cause: unknown) => {
    engineModules = undefined
    throw cause
  })
  return engineModules
}
