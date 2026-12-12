import { describe, expect, test } from "bun:test"
import { existsSync } from "node:fs"
import { join } from "node:path"
import { fileURLToPath } from "node:url"

import * as Effect from "effect/Effect"
import * as Fiber from "effect/Fiber"
import * as Option from "effect/Option"
import * as Socket from "effect/socket/Socket"
import * as Stream from "effect/Stream"

import { Cdp } from "../src/index.ts"
import { Cdp as PromiseCdp } from "../src/promise/index.ts"

const WASM_DIRECTORY = fileURLToPath(new URL("../../wasm/dist/wasm/", import.meta.url))
const COMPONENT = join(WASM_DIRECTORY, "tinybrowser.core.wasm")
const available = existsSync(COMPONENT)

const DATA_URL = "data:text/html,<title>sdk title</title><p>hello"

async function launchBrowser() {
  const { createTinyBrowser } = await import("@tinybrowser/wasm")
  const { createNodeModuleLoader, createNodeTransport, createNodeWasi } = await import(
    "@tinybrowser/wasm/node"
  )
  const { instantiate } = await import("@tinybrowser/wasm/instantiate")
  return createTinyBrowser({
    instantiate,
    module: createNodeModuleLoader(COMPONENT),
    wasi: createNodeWasi(),
    transport: createNodeTransport(),
  })
}

describe.skipIf(!available)("live wasm CDP socket", () => {
  test("Effect client navigates, evaluates, and observes load events", async () => {
    const browser = await launchBrowser()
    try {
      const tab = browser.createUserContext().createTab()
      const value = await Effect.runPromise(
        Effect.scoped(
          Effect.gen(function* () {
            const client = yield* Cdp.create
            yield* client.Page.enable()
            const load = yield* Effect.forkChild(
              client.events("Page.loadEventFired").pipe(Stream.runHead),
            )
            yield* client.Page.navigate({ url: DATA_URL })
            const event = yield* Fiber.join(load).pipe(Effect.timeout("10 seconds"))
            expect(Option.isSome(event)).toBe(true)
            const evaluated = yield* client.Runtime.evaluate({
              expression: "document.title",
              returnByValue: true,
            })
            return evaluated.result.value
          }).pipe(Effect.provideService(Socket.Socket, browser.cdpSocket(tab.raw.owner()))),
        ),
      )
      expect(value).toBe("sdk title")
    } finally {
      browser.dispose()
    }
  }, 60_000)

  test("Promise client connects through the same socket", async () => {
    const browser = await launchBrowser()
    try {
      const tab = browser.createUserContext().createTab()
      const client = await PromiseCdp.connect(browser.cdpSocket(tab.raw.owner()))
      try {
        await client.Page.enable()
        await client.Page.navigate({ url: DATA_URL })
        const evaluated = await client.Runtime.evaluate({
          expression: "document.title",
          returnByValue: true,
        })
        expect(evaluated.result.value).toBe("sdk title")
      } finally {
        await client.close()
      }
    } finally {
      browser.dispose()
    }
  }, 60_000)
})
