// https://www.rfc-editor.org/rfc/rfc6455#section-5.5.1
// https://w3c.github.io/webdriver-bidi/#transport

import type * as Cause from "effect/Cause";
import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as Queue from "effect/Queue";
import type * as Scope from "effect/Scope";
import * as Socket from "effect/socket/Socket";
import * as Stream from "effect/Stream";

export interface ServeSink {
  readonly frames: Queue.Queue<string, Cause.Done>;
  readonly closed: Deferred.Deferred<number>;
}

export const makeServeSink: Effect.Effect<ServeSink> = Effect.gen(function* () {
  const frames = yield* Queue.unbounded<string, Cause.Done>();
  const closed = yield* Deferred.make<number>();
  return { frames, closed };
});

export const closeServeSink = (sink: ServeSink, code: number): void => {
  Deferred.doneUnsafe(sink.closed, Effect.succeed(code));
  Queue.endUnsafe(sink.frames);
};

export const offerServeFrame = (sink: ServeSink, text: string): void => {
  Queue.offerUnsafe(sink.frames, text);
};

const decoder = new TextDecoder();

function decode(chunk: Uint8Array | string): string {
  return typeof chunk === "string" ? chunk : decoder.decode(chunk);
}

export function pumpServeSocket(
  peer: Socket.Socket,
  sink: ServeSink,
  receive: (text: string) => void,
): Effect.Effect<void, never, Scope.Scope> {
  return Effect.gen(function* () {
    const reader = yield* peer.reader;
    const writer = yield* peer.writer;

    const inbound = Effect.forever(
      Effect.flatMap(reader.pull, (chunks) =>
        Effect.sync(() => {
          for (const chunk of chunks) receive(decode(chunk));
        }),
      ),
    ).pipe(Effect.catch(() => Effect.void));

    const outbound = Stream.fromQueue(sink.frames).pipe(
      Stream.runForEach((text) => writer.write(text)),
      Effect.andThen(Deferred.await(sink.closed)),
      Effect.flatMap((code) => writer.write(new Socket.CloseEvent(code))),
      Effect.catch(() => Effect.void),
    );

    yield* Effect.raceFirst(inbound, outbound);
  }).pipe(Effect.catch(() => Effect.void));
}
