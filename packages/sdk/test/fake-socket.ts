import type { NonEmptyReadonlyArray } from "effect/Array"
import * as Effect from "effect/Effect"
import * as Queue from "effect/Queue"
import * as Socket from "effect/socket/Socket"

export interface FakeSocket {
  readonly socket: Socket.Socket
  receive(text: string): void
  end(): void
  nextWrite(): Promise<string>
}

export function makeFakeSocket(): FakeSocket {
  const incoming = Effect.runSync(
    Queue.unbounded<NonEmptyReadonlyArray<string | Uint8Array>>(),
  )
  const outgoing = Effect.runSync(Queue.unbounded<string | Uint8Array>())
  const pull = Queue.take(incoming).pipe(
    Effect.mapError(
      (cause) => new Socket.SocketError({ reason: new Socket.SocketReadError({ cause }) }),
    ),
  )
  const write = (chunk: Uint8Array | string | Socket.CloseEvent) =>
    Socket.isCloseEvent(chunk)
      ? Effect.void
      : Queue.offer(outgoing, chunk).pipe(Effect.asVoid)
  const socket = Socket.make({
    reader: Effect.acquireRelease(
      Effect.succeed({ pull, upgrade: Socket.SocketUpgradeError.unsupported }),
      () => Effect.void,
    ),
    writer: Effect.succeed({
      write,
      writeAll: (chunks: NonEmptyReadonlyArray<Uint8Array | string>) =>
        Effect.forEach(chunks, write, { discard: true }),
    }),
  })
  return {
    socket,
    receive(text) {
      Queue.offerUnsafe(incoming, [text])
    },
    end() {
      Effect.runSync(Queue.shutdown(incoming))
    },
    async nextWrite() {
      const chunk = await Effect.runPromise(Queue.take(outgoing))
      return typeof chunk === "string" ? chunk : new TextDecoder().decode(chunk)
    },
  }
}
