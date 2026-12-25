import * as Effect from "effect/Effect"
import * as Layer from "effect/Layer"
import * as Atom from "effect/reactivity/Atom"
import * as AtomRegistry from "effect/reactivity/AtomRegistry"
import sans from "@fontsource-variable/plus-jakarta-sans/files/plus-jakarta-sans-latin-wght-normal.woff2"
import symbols from "@fontsource/noto-sans-symbols-2/files/noto-sans-symbols-2-symbols-400-normal.woff2"

import { hopsAtom } from "./hops"
import { loadEngineModules } from "./wasm-assets"
import {
  createWorkerBrowser,
  type WorkerBrowser,
  type WorkerExtension,
  type WorkerPushHandlers,
} from "./worker/client"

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

export const browserRuntime = Atom.runtime(Layer.empty)

export const browserAtom = browserRuntime
  .atom(
    Effect.gen(function* () {
      const registry = yield* AtomRegistry.AtomRegistry
      const handlers: WorkerPushHandlers = {
        onHopStart: (info) => {
          registry.update(hopsAtom, (hops) =>
            new Map(hops).set(info.id, {
              id: info.id,
              tabId: info.tabId,
              owner: info.owner,
              method: info.method,
              url: info.url,
            }),
          )
        },
        onHopSettled: (record) => {
          registry.update(hopsAtom, (hops) =>
            new Map(hops).set(record.id, {
              id: record.id,
              tabId: record.tabId,
              owner: record.owner,
              method: record.method,
              url: record.url,
              record,
            }),
          )
        },
      }
      return yield* Effect.tryPromise({
        try: () => startBrowser(handlers),
        catch: (cause: unknown) => cause,
      })
    }),
  )
  .pipe(Atom.keepAlive)

export const ubolAtom = browserRuntime
  .fn<boolean>()((enabled, get) =>
    Effect.gen(function* () {
      const browser = yield* get.result(browserAtom)
      return yield* Effect.tryPromise({
        try: (): Promise<WorkerExtension | null> => browser.setUbolEnabled(enabled),
        catch: (cause: unknown) => cause,
      })
    }),
  )
  .pipe(Atom.keepAlive)
