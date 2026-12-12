// https://chromedevtools.github.io/devtools-protocol/#endpoints
// https://w3c.github.io/webdriver-bidi/#protocol
import * as Cause from "effect/Cause"
import * as Deferred from "effect/Deferred"
import * as Effect from "effect/Effect"
import * as PubSub from "effect/PubSub"
import * as Ref from "effect/Ref"
import * as Schema from "effect/Schema"
import type { Scope } from "effect/Scope"
import { Socket, readerString } from "effect/socket/Socket"
import * as Stream from "effect/Stream"

export interface RuntimeEvent {
  readonly method: string
  readonly params: unknown
  readonly sessionId: string | undefined
}

export interface Command {
  readonly id: number
  readonly method: string
  readonly params: unknown
  readonly sessionId: string | undefined
}

export interface Reply {
  readonly kind: "reply"
  readonly id: number
  readonly result: unknown
}

export interface ErrorReply<Payload> {
  readonly kind: "error"
  readonly id: number | null
  readonly error: Payload
}

export interface EventMessage {
  readonly kind: "event"
  readonly method: string
  readonly params: unknown
  readonly sessionId: string | undefined
}

export type IncomingMessage<Payload> = Reply | ErrorReply<Payload> | EventMessage

export interface ProtocolCodec<Payload, Error> {
  readonly encode: (command: Command) => Effect.Effect<string, Error>
  readonly decode: (text: string) => Effect.Effect<IncomingMessage<Payload>, Error>
  readonly failReply: (method: string, reply: ErrorReply<Payload>) => Error
  readonly failTransport: (method: string, cause: unknown) => Error
  readonly failClosed: (method: string, message: string) => Error
}

export interface RuntimeOptions {
  readonly readClosed: string
  readonly connectionClosed: string
}

export interface RuntimeService<Error> {
  readonly call: (
    method: string,
    params: unknown,
    sessionId: string | undefined,
  ) => Effect.Effect<unknown, Error>
  readonly events: Stream.Stream<RuntimeEvent>
  readonly close: Effect.Effect<void>
}

interface PendingCall<Error> {
  readonly deferred: Deferred.Deferred<unknown, Error>
  readonly method: string
}

export function messageOf(cause: unknown): string {
  if (cause instanceof Error) return cause.message
  if (typeof cause === "string") return cause
  return String(cause)
}

export const decodeValue =
  <Error>(fail: (method: string, cause: unknown) => Error) =>
  <A>(schema: Schema.Decoder<A>, method: string) =>
  (value: unknown): Effect.Effect<A, Error> =>
    Schema.decodeUnknownEffect(schema)(value).pipe(
      Effect.mapError((cause) => fail(method, cause)),
    )

export const makeRuntime = <Payload, Error>(
  codec: ProtocolCodec<Payload, Error>,
  options: RuntimeOptions,
): Effect.Effect<RuntimeService<Error>, Error, Socket | Scope> =>
  Effect.gen(function* () {
    const socket = yield* Socket
    const pull = yield* readerString(socket).pipe(
      Effect.mapError((cause) => codec.failTransport("connect", cause)),
    )
    const writer = yield* socket.writer

    const pending = yield* Ref.make(new Map<number, PendingCall<Error>>())
    const nextId = yield* Ref.make(1)
    const closed = yield* Ref.make<string | null>(null)
    const events = yield* PubSub.unbounded<RuntimeEvent>()

    const terminate = (message: string): Effect.Effect<void> =>
      Effect.gen(function* () {
        const first = yield* Ref.modify(closed, (current) =>
          current === null ? [true, message] : [false, current],
        )
        if (!first) return
        const entries = yield* Ref.getAndSet(pending, new Map<number, PendingCall<Error>>())
        yield* Effect.forEach(
          entries.values(),
          (entry) => Deferred.fail(entry.deferred, codec.failClosed(entry.method, message)),
          { discard: true },
        )
        yield* PubSub.shutdown(events)
      })

    const removePending = (id: number): Effect.Effect<void> =>
      Ref.update(pending, (current) => {
        if (!current.has(id)) return current
        const next = new Map(current)
        next.delete(id)
        return next
      })

    const dispatch = (text: string): Effect.Effect<void, Error> =>
      Effect.gen(function* () {
        const message = yield* codec.decode(text)
        if (message.kind === "event") {
          yield* PubSub.publish(events, {
            method: message.method,
            params: message.params,
            sessionId: message.sessionId,
          })
          return
        }
        if (message.id === null) return
        const id = message.id
        const entry = yield* Ref.modify(pending, (current) => {
          const found = current.get(id)
          if (found === undefined) return [undefined, current] as const
          const next = new Map(current)
          next.delete(id)
          return [found, next] as const
        })
        if (entry === undefined) return
        if (message.kind === "error") {
          yield* Deferred.fail(entry.deferred, codec.failReply(entry.method, message))
          return
        }
        yield* Deferred.succeed(entry.deferred, message.result)
      })

    const consume = Effect.forever(
      Effect.flatMap(pull, (batch) =>
        Effect.forEach(batch, (text) => dispatch(text), { discard: true }),
      ),
    ).pipe(
      Effect.catchCause((cause) => terminate(messageOf(Cause.squash(cause)))),
      Effect.ensuring(terminate(options.readClosed)),
    )
    yield* Effect.forkScoped(consume)

    const call = Effect.fnUntraced(function* (
      method: string,
      params: unknown,
      sessionId: string | undefined,
    ): Effect.fn.Return<unknown, Error> {
      const state = yield* Ref.get(closed)
      if (state !== null) {
        return yield* Effect.fail(codec.failClosed(method, state))
      }
      const id = yield* Ref.modify(nextId, (current) => [current, current + 1] as const)
      const deferred = yield* Deferred.make<unknown, Error>()
      yield* Ref.update(pending, (current) => {
        const next = new Map(current)
        next.set(id, { deferred, method })
        return next
      })
      const after = yield* Ref.get(closed)
      if (after !== null) {
        yield* removePending(id)
        return yield* Effect.fail(codec.failClosed(method, after))
      }
      const text = yield* codec.encode({ id, method, params, sessionId })
      yield* writer.write(text).pipe(
        Effect.mapError((cause) => codec.failTransport(method, cause)),
        Effect.onError(() => removePending(id)),
      )
      return yield* Deferred.await(deferred)
    })

    const close = Effect.gen(function* () {
      const state = yield* Ref.get(closed)
      if (state !== null) return
      yield* terminate(options.connectionClosed)
    })

    return {
      call,
      events: Stream.fromPubSub(events),
      close,
    }
  })
