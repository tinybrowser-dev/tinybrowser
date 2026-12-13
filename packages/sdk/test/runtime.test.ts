import { describe, test, expect } from "vitest";

import * as Effect from "effect/Effect"
import * as Fiber from "effect/Fiber"
import * as Option from "effect/Option"
import * as Socket from "effect/socket/Socket"
import * as Stream from "effect/Stream"

import { Cdp, CdpError } from "../src/index.ts";
import type { Interface } from "../src/index.ts";
import { Cdp as PromiseCdp } from "../src/promise/index.ts"
import type { Interface as PromiseInterface } from "../src/promise/generated/cdp.ts"
import { makeFakeSocket } from "./fake-socket.ts";
import type { FakeSocket } from "./fake-socket.ts";

const tick = () => new Promise<void>((resolve) => { setTimeout(resolve, 0); })

function withEffectClient(
  run: (client: Interface, fake: FakeSocket) => Effect.Effect<void, CdpError>,
): Promise<void> {
  const fake = makeFakeSocket()
  return Effect.runPromise(
    Effect.scoped(
      Effect.gen(function* () {
        const client = yield* Cdp.create
        yield* run(client, fake)
      }).pipe(Effect.provideService(Socket.Socket, fake.socket)),
    ),
  )
}

async function withPromiseClient(
  run: (client: PromiseInterface, fake: FakeSocket) => Promise<void>,
): Promise<void> {
  const fake = makeFakeSocket()
  const client = await PromiseCdp.connect(fake.socket)
  try {
    await run(client, fake)
  } finally {
    await client.close()
  }
}

async function readWrite(fake: FakeSocket): Promise<{
  readonly id: number
  readonly method: string
  readonly params: unknown
  readonly sessionId?: string
}> {
  return JSON.parse(await fake.nextWrite()) as {
    readonly id: number
    readonly method: string
    readonly params: unknown
    readonly sessionId?: string
  }
}

describe("Effect CDP client", () => {
  test("correlates out-of-order replies", async () => {
    await withEffectClient((client, fake) =>
      Effect.gen(function* () {
        const navigate = yield* Effect.forkChild(
          client.Page.navigate({ url: "data:text/html,<title>one</title>" }),
        )
        const evaluate = yield* Effect.forkChild(
          client.Runtime.evaluate({ expression: "1" }),
        )
        const first = yield* Effect.promise(() => readWrite(fake))
        const second = yield* Effect.promise(() => readWrite(fake))
        expect(first.method).toBe("Page.navigate")
        expect(second.method).toBe("Runtime.evaluate")
        fake.receive(
          JSON.stringify({
            id: second.id,
            result: { result: { type: "number", value: 1 } },
          }),
        )
        fake.receive(JSON.stringify({ id: first.id, result: { frameId: "frame-1" } }))
        const page = yield* Fiber.join(navigate)
        const evaluated = yield* Fiber.join(evaluate)
        expect(page.frameId).toBe("frame-1")
        expect(evaluated.result.type).toBe("number")
      }),
    )
  })

  test("delivers events and routes them by session", async () => {
    await withEffectClient((client, fake) =>
      Effect.gen(function* () {
        const session = client.session("session-1")
        const root = yield* Effect.forkChild(
          client.events("Page.loadEventFired").pipe(Stream.runHead),
        )
        const child = yield* Effect.forkChild(
          session.events("Page.loadEventFired").pipe(Stream.runHead),
        )
        yield* Effect.yieldNow
        yield* Effect.yieldNow
        fake.receive(
          JSON.stringify({
            method: "Page.loadEventFired",
            params: { timestamp: 1 },
            sessionId: "session-1",
          }),
        )
        const childEvent = yield* Fiber.join(child)
        expect(Option.isSome(childEvent)).toBe(true)
        if (Option.isSome(childEvent)) {
          expect(childEvent.value.timestamp).toBe(1)
        }
        fake.receive(
          JSON.stringify({
            method: "Page.loadEventFired",
            params: { timestamp: 2 },
          }),
        )
        const rootEvent = yield* Fiber.join(root)
        expect(Option.isSome(rootEvent)).toBe(true)
        if (Option.isSome(rootEvent)) {
          expect(rootEvent.value.timestamp).toBe(2)
        }
      }),
    )
  })
})

describe("Promise CDP client", () => {
  test("scopes commands to a session", async () => {
    await withPromiseClient(async (client, fake) => {
      const page = client.session("session-2")
      const pending = page.Page.navigate({ url: "data:text/html,<title>x</title>" })
      const write = await readWrite(fake)
      expect(write.sessionId).toBe("session-2")
      fake.receive(JSON.stringify({ id: write.id, result: { frameId: "frame-2" } }))
      expect((await pending).frameId).toBe("frame-2")
    })
  })

  test("maps protocol errors to CdpError", async () => {
    await withPromiseClient(async (client, fake) => {
      const pending = client.Page.navigate({ url: "data:text/html,<title>x</title>" })
      const write = await readWrite(fake)
      fake.receive(
        JSON.stringify({
          id: write.id,
          error: { code: -32601, message: "'Page.navigate' wasn't found" },
        }),
      )
      const error = await pending.catch((error_: unknown) => error_)
      expect(error).toBeInstanceOf(CdpError)
      if (error instanceof CdpError) {
        expect(error.code).toBe(-32601)
        expect(error.method).toBe("Page.navigate")
        expect(error.message).toContain("wasn't found")
      }
    })
  })

  test("maps a result that does not match its schema to CdpError", async () => {
    await withPromiseClient(async (client, fake) => {
      const pending = client.Page.navigate({ url: "data:text/html,<title>x</title>" })
      const write = await readWrite(fake)
      fake.receive(JSON.stringify({ id: write.id, result: { frameId: 7 } }))
      const error = await pending.catch((error_: unknown) => error_)
      expect(error).toBeInstanceOf(CdpError)
      if (error instanceof CdpError) {
        expect(error.code).toBe(-32700)
        expect(error.method).toBe("Page.navigate")
      }
    })
  })

  test("maps an event that does not match its schema to CdpError", async () => {
    await withPromiseClient(async (client, fake) => {
      const iterator = client.events("Page.loadEventFired")[Symbol.asyncIterator]()
      const next = iterator.next()
      await tick()
      fake.receive(
        JSON.stringify({
          method: "Page.loadEventFired",
          params: { timestamp: "soon" },
        }),
      )
      const error = await next.catch((error_: unknown) => error_)
      expect(error).toBeInstanceOf(CdpError)
      if (error instanceof CdpError) {
        expect(error.code).toBe(-32700)
        expect(error.method).toBe("Page.loadEventFired")
      }
    })
  })

  test("rejects pending calls when the socket closes", async () => {
    await withPromiseClient(async (client, fake) => {
      const pending = client.Page.navigate({ url: "data:text/html,<title>x</title>" })
      await readWrite(fake)
      fake.end()
      const error = await pending.catch((error_: unknown) => error_)
      expect(error).toBeInstanceOf(CdpError)
      if (error instanceof CdpError) {
        expect(error.method).toBe("Page.navigate")
      }
    })
  })

  test("rejects pending calls when the client closes", async () => {
    const fake = makeFakeSocket()
    const client = await PromiseCdp.connect(fake.socket)
    const pending = client.Page.navigate({ url: "data:text/html,<title>x</title>" })
    await readWrite(fake)
    const closing = client.close()
    const error = await pending.catch((error_: unknown) => error_)
    await closing
    expect(error).toBeInstanceOf(CdpError)
    if (error instanceof CdpError) {
      expect(error.method).toBe("Page.navigate")
    }
  })

  test("delivers events through AsyncIterable", async () => {
    await withPromiseClient(async (client, fake) => {
      const iterator = client.events("Page.loadEventFired")[Symbol.asyncIterator]()
      const next = iterator.next()
      await tick()
      fake.receive(
        JSON.stringify({
          method: "Page.loadEventFired",
          params: { timestamp: 3 },
        }),
      )
      const result = await next
      expect(result.done).toBe(false)
      if (!result.done) expect(result.value.timestamp).toBe(3)
      await iterator.return?.(undefined)
    })
  })

  test("rejects calls after close", async () => {
    const fake = makeFakeSocket()
    const client = await PromiseCdp.connect(fake.socket)
    await client.close()
    await expect(client.Page.navigate({ url: "data:text/html,x" })).rejects.toBeInstanceOf(
      CdpError,
    )
  })
})
