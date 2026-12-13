// https://www.rfc-editor.org/rfc/rfc6455#section-5.5.1
// https://w3c.github.io/webdriver-bidi/#transport

import type { NonEmptyReadonlyArray } from "effect/Array";
import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as Queue from "effect/Queue";
import * as Scope from "effect/Scope";
import * as Socket from "effect/socket/Socket";

export interface ServeSink {
  readonly frames: Queue.Queue<string>;
  readonly closed: Deferred.Deferred<number>;
}

export const makeServeSink: Effect.Effect<ServeSink> = Effect.gen(function* () {
  const frames = yield* Queue.unbounded<string>();
  const closed = yield* Deferred.make<number>();
  return { frames, closed };
});

export const closeServeSink = (sink: ServeSink, code: number): void => {
  Deferred.doneUnsafe(sink.closed, Effect.succeed(code));
  Queue.shutdownUnsafe(sink.frames);
};

export const offerServeFrame = (sink: ServeSink, text: string): void => {
  Queue.offerUnsafe(sink.frames, text);
};

function closeError(code: number): Socket.SocketError {
  return new Socket.SocketError({
    reason: new Socket.SocketCloseError({ code }),
  });
}

function failureCode(error: Socket.SocketError): number {
  const reason = error.reason;
  return reason._tag === "SocketCloseError" ? reason.code : 1011;
}

export function makeServeSocket(
  sink: ServeSink,
  receive: (text: string) => void,
): Socket.Socket {
  const pull: Effect.Effect<NonEmptyReadonlyArray<string>, Socket.SocketError> =
    Effect.raceFirst(
      Queue.takeAll(sink.frames),
      Effect.flatMap(Deferred.await(sink.closed), (code) =>
        Effect.fail(closeError(code)),
      ),
    );

  const reader = Effect.acquireRelease(
    Effect.succeed({
      pull,
      upgrade: Socket.SocketUpgradeError.unsupported,
    }),
    () => Effect.sync(() => Queue.shutdownUnsafe(sink.frames)),
  );

  const decoder = new TextDecoder();
  const receiveChunk = (chunk: Uint8Array | string): void => {
    receive(typeof chunk === "string" ? chunk : decoder.decode(chunk));
  };
  const write = (
    chunk: Uint8Array | string | Socket.CloseEvent,
  ): Effect.Effect<void, Socket.SocketError> =>
    Effect.sync(() => {
      if (Socket.isCloseEvent(chunk)) {
        closeServeSink(sink, chunk.code);
        return;
      }
      receiveChunk(chunk);
    });

  const writer = Effect.acquireRelease(
    Effect.succeed({
      write,
      writeAll: (chunks: NonEmptyReadonlyArray<Uint8Array | string>) =>
        Effect.sync(() => {
          for (const chunk of chunks) receiveChunk(chunk);
        }),
    }),
    () => Effect.sync(() => Queue.shutdownUnsafe(sink.frames)),
  );

  return Socket.make({ reader, writer });
}

export function pipeServeSocket(
  source: Socket.Socket,
  destination: Socket.Socket,
): Effect.Effect<void, never, Scope.Scope> {
  return Effect.gen(function* () {
    const reader = yield* source.reader;
    const writer = yield* destination.writer;
    const forward = (): Effect.Effect<never, Socket.SocketError> =>
      Effect.flatMap(reader.pull, (chunks) =>
        Effect.flatMap(writer.writeAll(chunks), forward),
      );
    yield* forward().pipe(
      Effect.catch((error: Socket.SocketError) =>
        writer
          .write(new Socket.CloseEvent(failureCode(error)))
          .pipe(Effect.catch(() => Effect.void)),
      ),
    );
  }).pipe(Effect.catch(() => Effect.void));
}
