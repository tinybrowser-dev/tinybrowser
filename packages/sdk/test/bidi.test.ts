import { describe, test, expect } from "vitest";

import * as Effect from "effect/Effect"
import * as Fiber from "effect/Fiber"
import * as Option from "effect/Option"
import * as Socket from "effect/socket/Socket"
import * as Stream from "effect/Stream"

import { Bidi, BidiTransportError, NoSuchFrame } from "../src/index.ts";
import type { BidiInterface } from "../src/index.ts";
import { Bidi as PromiseBidi } from "../src/promise/index.ts"
import type { BidiInterface as PromiseInterface } from "../src/promise/generated/bidi.ts"
import { makeFakeSocket } from "./fake-socket.ts";
import type { FakeSocket } from "./fake-socket.ts";

const tick = () => new Promise<void>((resolve) => { setTimeout(resolve, 0); })

interface Write {
  readonly id: number
  readonly method: string
  readonly params: unknown
}

function withEffectClient(
  run: (client: BidiInterface, fake: FakeSocket) => Effect.Effect<void, unknown>,
): Promise<void> {
  const fake = makeFakeSocket()
  return Effect.runPromise(
    Effect.scoped(
      Effect.gen(function* () {
        const client = yield* Bidi.create
        yield* run(client, fake)
      }).pipe(Effect.provideService(Socket.Socket, fake.socket)),
    ),
  )
}

async function withPromiseClient(
  run: (client: PromiseInterface, fake: FakeSocket) => Promise<void>,
): Promise<void> {
  const fake = makeFakeSocket()
  const client = await PromiseBidi.connect(fake.socket)
  try {
    await run(client, fake)
  } finally {
    await client.close()
  }
}

async function readWrite(fake: FakeSocket): Promise<Write> {
  return JSON.parse(await fake.nextWrite()) as Write
}

describe("Effect BiDi client", () => {
  test("correlates success replies", async () => {
    await withEffectClient((client, fake) =>
      Effect.gen(function* () {
        const pending = yield* Effect.forkChild(client.session.status())
        const write = yield* Effect.promise(() => readWrite(fake))
        expect(write.method).toBe("session.status")
        expect(write.params).toEqual({})
        fake.receive(
          JSON.stringify({
            type: "success",
            id: write.id,
            result: { ready: true, message: "ready" },
          }),
        )
        const result = yield* Fiber.join(pending)
        expect(result).toEqual({ ready: true, message: "ready" })
      }),
    )
  })

  test("maps an error reply to its tagged error", async () => {
    await withEffectClient((client, fake) =>
      Effect.gen(function* () {
        const pending = yield* Effect.forkChild(
          client.browsingContext.navigate({ context: "context-1", url: "data:text/html,x" }),
        )
        const write = yield* Effect.promise(() => readWrite(fake))
        fake.receive(
          JSON.stringify({
            type: "error",
            id: write.id,
            error: "no such frame",
            message: "no such frame: context-1",
          }),
        )
        const error = yield* Fiber.join(pending).pipe(
          Effect.catchTag("NoSuchFrame", (caught) => Effect.succeed(caught)),
        )
        expect(error).toBeInstanceOf(NoSuchFrame)
        if (error instanceof NoSuchFrame) {
          expect(error._tag).toBe("NoSuchFrame")
          expect(error.message).toContain("context-1")
        }
      }),
    )
  })

  test("ignores an error reply with a null id", async () => {
    await withEffectClient((client, fake) =>
      Effect.gen(function* () {
        fake.receive(
          JSON.stringify({
            type: "error",
            id: null,
            error: "invalid argument",
            message: "the message is not valid JSON",
          }),
        )
        const pending = yield* Effect.forkChild(client.session.status())
        const write = yield* Effect.promise(() => readWrite(fake))
        fake.receive(
          JSON.stringify({
            type: "success",
            id: write.id,
            result: { ready: true, message: "ready" },
          }),
        )
        const result = yield* Fiber.join(pending)
        expect(result.ready).toBe(true)
      }),
    )
  })

  test("delivers events named by the protocol", async () => {
    await withEffectClient((client, fake) =>
      Effect.gen(function* () {
        const pending = yield* Effect.forkChild(
          client.events("browsingContext.load").pipe(Stream.runHead),
        )
        yield* Effect.yieldNow
        yield* Effect.yieldNow
        fake.receive(
          JSON.stringify({
            type: "event",
            method: "browsingContext.load",
            params: {
              context: "context-1",
              navigation: null,
              timestamp: 1,
              url: "data:text/html,x",
            },
          }),
        )
        const event = yield* Fiber.join(pending)
        expect(Option.isSome(event)).toBe(true)
        if (Option.isSome(event)) {
          expect(event.value.context).toBe("context-1")
          expect(event.value.url).toBe("data:text/html,x")
        }
      }),
    )
  })

  test("fails a result that does not match its schema", async () => {
    await withEffectClient((client, fake) =>
      Effect.gen(function* () {
        const pending = yield* Effect.forkChild(client.session.status())
        const write = yield* Effect.promise(() => readWrite(fake))
        fake.receive(
          JSON.stringify({
            type: "success",
            id: write.id,
            result: { ready: "yes", message: "ready" },
          }),
        )
        const error = yield* Fiber.join(pending).pipe(Effect.flip)
        expect(error).toBeInstanceOf(BidiTransportError)
        if (error instanceof BidiTransportError) {
          expect(error.method).toBe("session.status")
        }
      }),
    )
  })
})

describe("Promise BiDi client", () => {
  test("calls protocol methods by their exact names", async () => {
    await withPromiseClient(async (client, fake) => {
      const pending = client.session.subscribe({ events: ["browsingContext.load"] })
      const write = await readWrite(fake)
      expect(write.method).toBe("session.subscribe")
      expect(write.params).toEqual({ events: ["browsingContext.load"] })
      fake.receive(
        JSON.stringify({
          type: "success",
          id: write.id,
          result: { subscription: "subscription-1" },
        }),
      )
      expect((await pending).subscription).toBe("subscription-1")
    })
  })

  test("throws the tagged error for the reply code", async () => {
    await withPromiseClient(async (client, fake) => {
      const pending = client.browsingContext.navigate({
        context: "context-1",
        url: "data:text/html,x",
      })
      const write = await readWrite(fake)
      fake.receive(
        JSON.stringify({
          type: "error",
          id: write.id,
          error: "unknown command",
          message: "unknown command: browsingContext.navigate",
        }),
      )
      const error = await pending.catch((error_: unknown) => error_)
      expect(error).toHaveProperty("_tag", "UnknownCommand")
    })
  })

  test("delivers events through AsyncIterable", async () => {
    await withPromiseClient(async (client, fake) => {
      const iterator = client.events("browsingContext.load")[Symbol.asyncIterator]()
      const next = iterator.next()
      await tick()
      fake.receive(
        JSON.stringify({
          type: "event",
          method: "browsingContext.load",
          params: {
            context: "context-2",
            navigation: "navigation-1",
            timestamp: 2,
            url: "data:text/html,y",
          },
        }),
      )
      const result = await next
      expect(result.done).toBe(false)
      if (!result.done) expect(result.value.context).toBe("context-2")
      await iterator.return?.(undefined)
    })
  })

  test("rejects calls after close", async () => {
    const fake = makeFakeSocket()
    const client = await PromiseBidi.connect(fake.socket)
    await client.close()
    await expect(client.session.status()).rejects.toBeInstanceOf(BidiTransportError)
  })
})
