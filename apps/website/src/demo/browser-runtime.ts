import sans from "@fontsource-variable/plus-jakarta-sans/files/plus-jakarta-sans-latin-wght-normal.woff2"
import symbols from "@fontsource/noto-sans-symbols-2/files/noto-sans-symbols-2-symbols-400-normal.woff2"

import { loadEngineModules } from "./wasm-assets"
import { createWorkerBrowser, type WorkerBrowser, type WorkerPushHandlers } from "./worker/client"

const FONT_URLS: ReadonlyArray<string> = [sans, symbols]

let engineFonts: Promise<ReadonlyArray<Uint8Array>> | undefined

async function fetchFont(url: string): Promise<Uint8Array> {
  const response = await fetch(url)
  if (!response.ok) throw new Error(`font fetch failed: ${response.status}`)
  return new Uint8Array(await response.arrayBuffer())
}

function loadEngineFonts(): Promise<ReadonlyArray<Uint8Array>> {
  engineFonts ??= Promise.all(FONT_URLS.map(fetchFont)).catch((cause: unknown) => {
    engineFonts = undefined
    throw cause
  })
  return engineFonts
}

export async function startBrowser(handlers: WorkerPushHandlers = {}): Promise<WorkerBrowser> {
  const browser = createWorkerBrowser(handlers)
  try {
    const [modules, fonts] = await Promise.all([loadEngineModules(), loadEngineFonts()])
    await browser.init(modules, fonts)
  } catch (cause: unknown) {
    browser.terminate()
    throw cause
  }
  return browser
}
