// https://www.rfc-editor.org/rfc/rfc6455#section-5.5.1
// https://w3c.github.io/webdriver-bidi/#transport

import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as Queue from "effect/Queue";
import type * as Scope from "effect/Scope";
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
};

export const offerServeFrame = (sink: ServeSink, text: string): void => {
  Queue.offerUnsafe(sink.frames, text);
};

const decoder = new TextDecoder();

function decode(chunk: Uint8Array | string): string {
  return typeof chunk === "string" ? chunk : decoder.decode(chunk);
}

type Outbound =
  | { readonly tag: "text"; readonly text: string }
  | { readonly tag: "close"; readonly code: number };

export function pumpServeSocket(
  peer: Socket.Socket,
  sink: ServeSink,
  receive: (text: string) => void,
): Effect.Effect<void, never, Scope.Scope> {
  return Effect.gen(function* () {
    const reader = yield* peer.reader;
    const writer = yield* peer.writer;

    const inbound = Effect.gen(function* () {
      for (;;) {
        const chunks = yield* reader.pull;
        for (const chunk of chunks) receive(decode(chunk));
      }
    }).pipe(Effect.catch(() => Effect.void));

    const outbound = Effect.gen(function* () {
      for (;;) {
        const next: Outbound = yield* Effect.raceFirst(
          Queue.take(sink.frames).pipe(
            Effect.map((text): Outbound => ({ tag: "text", text })),
          ),
          Deferred.await(sink.closed).pipe(
            Effect.map((code): Outbound => ({ tag: "close", code })),
          ),
        );
        if (next.tag === "close") {
          yield* writer
            .write(new Socket.CloseEvent(next.code))
            .pipe(Effect.catch(() => Effect.void));
          return;
        }
        yield* writer.write(next.text);
      }
    }).pipe(Effect.catch(() => Effect.void));

    yield* Effect.raceFirst(inbound, outbound);
  }).pipe(Effect.catch(() => Effect.void));
}
