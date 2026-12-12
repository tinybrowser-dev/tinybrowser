// https://chromedevtools.github.io/devtools-protocol/#endpoints
// https://chromedevtools.github.io/devtools-protocol/#how-do-i-attach-to-a-page-target
import * as Cause from "effect/Cause"
import * as Deferred from "effect/Deferred"
import * as Effect from "effect/Effect"
import * as PubSub from "effect/PubSub"
import * as Ref from "effect/Ref"
import * as Schema from "effect/Schema"
import type { Scope } from "effect/Scope"
import { Socket, readerString } from "effect/socket/Socket"
import * as Stream from "effect/Stream"

import { CdpError } from "./errors.ts"

export interface CdpEvent {
  readonly method: string
  readonly params: unknown
  readonly sessionId: string | undefined
}

export interface CdpRuntimeService {
  readonly call: (
    method: string,
    params: unknown,
    sessionId: string | undefined,
  ) => Effect.Effect<unknown, CdpError>
  readonly events: Stream.Stream<CdpEvent>
  readonly close: Effect.Effect<void>
}

interface PendingCall {
  readonly deferred: Deferred.Deferred<unknown, CdpError>
  readonly method: string
}

interface CloseReason {
  readonly code: number
  readonly message: string
}

const ReplyMessage = Schema.Struct({
  id: Schema.Int,
  result: Schema.optionalKey(Schema.Unknown),
  error: Schema.optionalKey(
    Schema.Struct({
      code: Schema.Int,
      message: Schema.String,
      data: Schema.optionalKey(Schema.String),
    }),
  ),
})

const EventMessage = Schema.Struct({
  method: Schema.String,
  params: Schema.optionalKey(Schema.Unknown),
  sessionId: Schema.optionalKey(Schema.String),
})

const IncomingMessage = Schema.fromJsonString(Schema.Union([ReplyMessage, EventMessage]))

const CommandMessage = Schema.fromJsonString(
  Schema.Struct({
    id: Schema.Int,
    method: Schema.String,
    params: Schema.Unknown,
    sessionId: Schema.optionalKey(Schema.String),
  }),
)

function messageOf(cause: unknown): string {
  if (cause instanceof Error) return cause.message
  if (typeof cause === "string") return cause
  return String(cause)
}

export const decodeReceived =
  <A>(schema: Schema.Decoder<A>, method: string) =>
  (value: unknown): Effect.Effect<A, CdpError> =>
    Schema.decodeUnknownEffect(schema)(value).pipe(
      Effect.mapError(
        (cause) => new CdpError({ code: -32700, message: messageOf(cause), method }),
      ),
    )

function asCloseReason(cause: unknown): CloseReason {
  if (cause instanceof CdpError) return { code: cause.code, message: cause.message }
  return { code: -32000, message: messageOf(cause) }
}

export const makeCdpRuntime = Effect.fnUntraced(function* (): Effect.fn.Return<
  CdpRuntimeService,
  CdpError,
  Socket | Scope
> {
  const socket = yield* Socket
  const pull = yield* readerString(socket).pipe(
    Effect.mapError(
      (cause) => new CdpError({ code: -32000, message: messageOf(cause), method: "connect" }),
    ),
  )
  const writer = yield* socket.writer

  const pending = yield* Ref.make(new Map<number, PendingCall>())
  const nextId = yield* Ref.make(1)
  const closed = yield* Ref.make<CloseReason | null>(null)
  const events = yield* PubSub.unbounded<CdpEvent>()

  const terminate = (reason: CloseReason): Effect.Effect<void> =>
    Effect.gen(function* () {
      const first = yield* Ref.modify(closed, (current) =>
        current === null ? [true, reason] : [false, current],
      )
      if (!first) return
      const entries = yield* Ref.getAndSet(pending, new Map<number, PendingCall>())
      yield* Effect.forEach(
        entries.values(),
        (entry) =>
          Deferred.fail(
            entry.deferred,
            new CdpError({
              code: reason.code,
              message: reason.message,
              method: entry.method,
            }),
          ),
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

  const dispatch = (text: string): Effect.Effect<void, CdpError> =>
    Effect.gen(function* () {
      const message = yield* decodeReceived(IncomingMessage, "transport")(text)
      if ("id" in message) {
        const entry = yield* Ref.modify(pending, (current) => {
          const found = current.get(message.id)
          if (found === undefined) return [undefined, current] as const
          const next = new Map(current)
          next.delete(message.id)
          return [found, next] as const
        })
        if (entry === undefined) return
        if (message.error !== undefined) {
          yield* Deferred.fail(
            entry.deferred,
            new CdpError({
              code: message.error.code,
              message: message.error.message,
              method: entry.method,
            }),
          )
          return
        }
        yield* Deferred.succeed(entry.deferred, message.result ?? {})
        return
      }
      yield* PubSub.publish(events, {
        method: message.method,
        params: message.params,
        sessionId: message.sessionId,
      })
    })

  const consume = Effect.forever(
    Effect.flatMap(pull, (batch) =>
      Effect.forEach(batch, (text) => dispatch(text), { discard: true }),
    ),
  ).pipe(
    Effect.catchCause((cause) => terminate(asCloseReason(Cause.squash(cause)))),
    Effect.ensuring(terminate({ code: -32000, message: "CDP socket closed" })),
  )
  yield* Effect.forkScoped(consume)

  const call = Effect.fnUntraced(function* (
    method: string,
    params: unknown,
    sessionId: string | undefined,
  ): Effect.fn.Return<unknown, CdpError> {
    const state = yield* Ref.get(closed)
    if (state !== null) {
      return yield* Effect.fail(
        new CdpError({ code: state.code, message: state.message, method }),
      )
    }
    const id = yield* Ref.modify(nextId, (current) => [current, current + 1] as const)
    const deferred = yield* Deferred.make<unknown, CdpError>()
    yield* Ref.update(pending, (current) => {
      const next = new Map(current)
      next.set(id, { deferred, method })
      return next
    })
    const after = yield* Ref.get(closed)
    if (after !== null) {
      yield* removePending(id)
      return yield* Effect.fail(
        new CdpError({ code: after.code, message: after.message, method }),
      )
    }
    const text = yield* Effect.try({
      try: () =>
        Schema.encodeSync(CommandMessage)({
          id,
          method,
          params,
          ...(sessionId === undefined ? {} : { sessionId }),
        }),
      catch: (cause) =>
        new CdpError({ code: -32000, message: messageOf(cause), method }),
    })
    yield* writer.write(text).pipe(
      Effect.mapError(
        (cause) => new CdpError({ code: -32000, message: messageOf(cause), method }),
      ),
      Effect.onError(() => removePending(id)),
    )
    return yield* Deferred.await(deferred)
  })

  const close = Effect.gen(function* () {
    const state = yield* Ref.get(closed)
    if (state !== null) return
    yield* terminate({ code: -32000, message: "CDP connection closed" })
  })

  return {
    call,
    events: Stream.fromPubSub(events),
    close,
  }
})
