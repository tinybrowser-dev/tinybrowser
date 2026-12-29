import { describe, test, expect } from "vitest";

import { existsSync } from "node:fs"
import { join } from "node:path"
import { fileURLToPath } from "node:url"

import * as Effect from "effect/Effect"
import * as Fiber from "effect/Fiber"
import * as Option from "effect/Option"
import * as Socket from "effect/socket/Socket"
import * as Stream from "effect/Stream"

import { Bidi, Cdp } from "../src/index.ts";
import type { BidiScriptEvaluateResult } from "../src/index.ts";
import { Bidi as PromiseBidi, Cdp as PromiseCdp } from "../src/promise/index.ts"

const WASM_DIRECTORY = fileURLToPath(new URL("../../wasm/dist/wasm/", import.meta.url))

const WASM_FILES = [
  "tinybrowser.js",
  "tinybrowser.core.wasm",
  "tinybrowser.core2.wasm",
  "tinybrowser.core3.wasm",
] as const

const missing = WASM_FILES.filter((name) => !existsSync(join(WASM_DIRECTORY, name)))
if (missing.length > 0) {
  throw new Error(
    `the live wasm tests need the @tinybrowser/wasm dist: missing ${missing.join(", ")} in ${WASM_DIRECTORY}. Run bun run build in packages/wasm.`,
  )
}

const DATA_URL = "data:text/html,<title>sdk title</title><p>hello"

async function launchBrowser() {
  const { createTinyBrowser, headerWebSocket } = await import("@tinybrowser/wasm/promise")
  const { instantiate } = await import("@tinybrowser/wasm/instantiate")
  const { readFile } = await import("node:fs/promises")
  const names = [
    "tinybrowser.core.wasm",
    "tinybrowser.core2.wasm",
    "tinybrowser.core3.wasm",
  ]
  const modules = await Promise.all(
    names.map(async (name) => [name, await readFile(join(WASM_DIRECTORY, name))] as const),
  )
  return createTinyBrowser({
    instantiate,
    module: { bytes: Object.fromEntries(modules) },
    fetch: globalThis.fetch,
    webSocket: headerWebSocket,
    files: {},
  })
}

describe("live wasm CDP socket", () => {
  test("Effect client navigates, evaluates, and observes load events", async () => {
    const browser = await launchBrowser()
    try {
      const context = await browser.createUserContext()
      const tab = await context.createTab()
      const socket = await browser.cdpSocket(tab.owner)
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
          }).pipe(Effect.provideService(Socket.Socket, socket)),
        ),
      )
      expect(value).toBe("sdk title")
    } finally {
      await browser.close()
    }
  }, 60_000)

  test("Promise client connects through the same socket", async () => {
    const browser = await launchBrowser()
    try {
      const context = await browser.createUserContext()
      const tab = await context.createTab()
      const client = await PromiseCdp.connect(await browser.cdpSocket(tab.owner))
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
      await browser.close()
    }
  }, 60_000)
})

function titleOf(result: BidiScriptEvaluateResult): string | undefined {
  if (result.type !== "success") return undefined
  return result.result.type === "string" ? result.result.value : undefined
}

async function within<T>(promise: Promise<T>, label: string): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined
  try {
    return await Promise.race([
      promise,
      new Promise<never>((_, reject) => {
        timer = setTimeout(() => reject(new Error(`timed out waiting for ${label}`)), 10_000)
      }),
    ])
  } finally {
    clearTimeout(timer)
  }
}

describe("live wasm BiDi socket", () => {
  test("Effect client creates a session, evaluates, and observes load events", async () => {
    const browser = await launchBrowser()
    try {
      const userContext = await browser.createUserContext()
      await userContext.createTab()
      const socket = await browser.bidiSocket()
      const value = await Effect.runPromise(
        Effect.scoped(
          Effect.gen(function* () {
            const client = yield* Bidi.create
            yield* client.session["new"]({ capabilities: {} })
            const tree = yield* client.browsingContext.getTree()
            const context = tree.contexts[0]?.context
            if (context === undefined) throw new Error("the session has no browsing context")
            const load = yield* Effect.forkChild(
              client.events("browsingContext.load").pipe(Stream.runHead),
            )
            yield* Effect.yieldNow
            yield* Effect.yieldNow
            yield* client.session.subscribe({ events: ["browsingContext.load"] })
            const navigation = yield* client.browsingContext.navigate({
              context,
              url: DATA_URL,
              wait: "complete",
            })
            expect(navigation.url).toBe(DATA_URL)
            const event = yield* Fiber.join(load).pipe(Effect.timeout("10 seconds"))
            expect(Option.isSome(event)).toBe(true)
            if (Option.isSome(event)) expect(event.value.url).toBe(DATA_URL)
            const evaluated = yield* client.script.evaluate({
              expression: "document.title",
              target: { context },
              awaitPromise: false,
            })
            return titleOf(evaluated)
          }).pipe(Effect.provideService(Socket.Socket, socket)),
        ),
      )
      expect(value).toBe("sdk title")
    } finally {
      await browser.close()
    }
  }, 60_000)

  test("Promise client connects through the same socket", async () => {
    const browser = await launchBrowser()
    try {
      const userContext = await browser.createUserContext()
      await userContext.createTab()
      const client = await PromiseBidi.connect(await browser.bidiSocket())
      try {
        await client.session["new"]({ capabilities: {} })
        const tree = await client.browsingContext.getTree()
        const context = tree.contexts[0]?.context
        if (context === undefined) throw new Error("the session has no browsing context")
        await client.session.subscribe({ events: ["browsingContext.load"] })
        const iterator = client.events("browsingContext.load")[Symbol.asyncIterator]()
        const next = iterator.next()
        await new Promise((resolve) => { setTimeout(resolve, 0); })
        const navigation = await client.browsingContext.navigate({
          context,
          url: DATA_URL,
          wait: "complete",
        })
        expect(navigation.url).toBe(DATA_URL)
        const event = await within(next, "browsingContext.load")
        expect(event.done).toBe(false)
        if (!event.done) expect(event.value.url).toBe(DATA_URL)
        await iterator.return?.(undefined)
        const evaluated = await client.script.evaluate({
          expression: "document.title",
          target: { context },
          awaitPromise: false,
        })
        expect(titleOf(evaluated)).toBe("sdk title")
      } finally {
        await client.close()
      }
    } finally {
      await browser.close()
    }
  }, 60_000)
})
