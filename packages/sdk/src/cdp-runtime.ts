// https://chromedevtools.github.io/devtools-protocol/#endpoints
import * as Effect from "effect/Effect"
import * as Schema from "effect/Schema"
import type { Scope } from "effect/Scope"
import type { Socket } from "effect/socket/Socket"

import { CdpError } from "./errors.ts"
import { decodeValue, makeRuntime, messageOf } from './runtime.ts';
import type { ErrorReply, ProtocolCodec, RuntimeService } from './runtime.ts';

export interface CdpRuntimeService extends RuntimeService<CdpError> {}

interface CdpErrorPayload {
  readonly code: number
  readonly message: string
  readonly data: string | undefined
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

const failCdpTransport = (method: string, cause: unknown): CdpError =>
  new CdpError({ code: -32700, message: messageOf(cause), method })

export const decodeCdpResult = decodeValue<CdpError>(failCdpTransport)

const codec: ProtocolCodec<CdpErrorPayload, CdpError> = {
  encode: (command) =>
    Effect.try({
      try: () =>
        Schema.encodeSync(CommandMessage)({
          id: command.id,
          method: command.method,
          params: command.params,
          ...(command.sessionId === undefined ? {} : { sessionId: command.sessionId }),
        }),
      catch: (cause) => failCdpTransport(command.method, cause),
    }),
  decode: (text) =>
    Schema.decodeUnknownEffect(IncomingMessage)(text).pipe(
      Effect.mapError((cause) => failCdpTransport("transport", cause)),
      Effect.map((message) => {
        if (!("id" in message)) {
          return {
            kind: "event" as const,
            method: message.method,
            params: message.params,
            sessionId: message.sessionId,
          }
        }
        if (message.error !== undefined) {
          return {
            kind: "error" as const,
            id: message.id,
            error: {
              code: message.error.code,
              message: message.error.message,
              data: message.error.data,
            },
          }
        }
        return { kind: "reply" as const, id: message.id, result: message.result ?? {} }
      }),
    ),
  failReply: (method, reply: ErrorReply<CdpErrorPayload>) =>
    new CdpError({ code: reply.error.code, message: reply.error.message, method }),
  failTransport: failCdpTransport,
  failClosed: (method, message) => new CdpError({ code: -32000, message, method }),
}

export const makeCdpRuntime: Effect.Effect<CdpRuntimeService, CdpError, Socket | Scope> = makeRuntime(
  codec,
  { readClosed: "CDP socket closed", connectionClosed: "CDP connection closed" },
)
