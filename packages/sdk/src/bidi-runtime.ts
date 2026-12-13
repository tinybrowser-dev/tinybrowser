// https://w3c.github.io/webdriver-bidi/#protocol
import * as Effect from "effect/Effect"
import * as Schema from "effect/Schema"
import type { Scope } from "effect/Scope"
import type { Socket } from "effect/socket/Socket"

import { BidiTransportError } from "./errors.ts"
import { errorForCode } from './generated/bidi-errors.ts';
import type { BidiError } from './generated/bidi-errors.ts';
import { decodeValue, makeRuntime, messageOf } from './runtime.ts';
import type { ErrorReply, ProtocolCodec, RuntimeService } from './runtime.ts';

export interface BidiRuntimeService extends RuntimeService<BidiError> {}

interface BidiErrorPayload {
  readonly error: string
  readonly message: string
  readonly stacktrace: string | undefined
}

const SuccessResponse = Schema.Struct({
  type: Schema.Literal("success"),
  id: Schema.Int,
  result: Schema.Unknown,
})

const ErrorResponse = Schema.Struct({
  type: Schema.Literal("error"),
  id: Schema.Union([Schema.Int, Schema.Null]),
  error: Schema.String,
  message: Schema.String,
  stacktrace: Schema.optionalKey(Schema.String),
})

const EventMessage = Schema.Struct({
  type: Schema.Literal("event"),
  method: Schema.String,
  params: Schema.Unknown,
})

const IncomingMessage = Schema.fromJsonString(
  Schema.Union([SuccessResponse, ErrorResponse, EventMessage]),
)

const CommandMessage = Schema.fromJsonString(
  Schema.Struct({
    id: Schema.Int,
    method: Schema.String,
    params: Schema.Unknown,
  }),
)

const failBidiTransport = (method: string, cause: unknown): BidiTransportError =>
  new BidiTransportError({ method, message: messageOf(cause) })

export const decodeBidiResult = decodeValue<BidiError>(failBidiTransport)

const codec: ProtocolCodec<BidiErrorPayload, BidiError> = {
  encode: (command) =>
    Effect.try({
      try: () =>
        Schema.encodeSync(CommandMessage)({
          id: command.id,
          method: command.method,
          params: command.params,
        }),
      catch: (cause) => failBidiTransport(command.method, cause),
    }),
  decode: (text) =>
    Schema.decodeUnknownEffect(IncomingMessage)(text).pipe(
      Effect.mapError((cause) => failBidiTransport("transport", cause)),
      Effect.map((message) => {
        switch (message.type) {
          case "success":
            return { kind: "reply" as const, id: message.id, result: message.result }
          case "error":
            return {
              kind: "error" as const,
              id: message.id,
              error: {
                error: message.error,
                message: message.message,
                stacktrace: message.stacktrace,
              },
            }
          case "event":
            return {
              kind: "event" as const,
              method: message.method,
              params: message.params,
              sessionId: undefined,
            }
        }
      }),
    ),
  failReply: (method, reply: ErrorReply<BidiErrorPayload>) => {
    const error = errorForCode(reply.error.error, reply.error.message, reply.error.stacktrace)
    if (error !== undefined) return error
    return new BidiTransportError({
      method,
      message: `${reply.error.error}: ${reply.error.message}`,
    })
  },
  failTransport: failBidiTransport,
  failClosed: (method, message) => new BidiTransportError({ method, message }),
}

export const makeBidiRuntime: Effect.Effect<BidiRuntimeService, BidiError, Socket | Scope> = makeRuntime(
  codec,
  { readClosed: "BiDi socket closed", connectionClosed: "BiDi connection closed" },
)
