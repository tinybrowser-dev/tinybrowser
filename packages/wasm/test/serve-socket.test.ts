import { expect, test } from "bun:test";
import * as Effect from "effect/Effect";
import * as Socket from "effect/socket/Socket";

import {
  closeServeSink,
  makeServeSink,
  offerServeFrame,
  pumpServeSocket,
} from "../src/serve-socket.js";

// https://www.rfc-editor.org/rfc/rfc6455#section-5.5.1
test("frames queued before the close are written before the close frame", async () => {
  const written: Array<string | number> = [];
  const peer = Socket.make({
    reader: Effect.succeed({
      pull: Effect.never,
      upgrade: Socket.SocketUpgradeError.unsupported,
    }),
    writer: Effect.succeed({
      write: (chunk: Uint8Array | string | Socket.CloseEvent) =>
        Effect.sync(() => {
          written.push(Socket.isCloseEvent(chunk) ? chunk.code : String(chunk));
        }),
      writeAll: () => Effect.void,
    }),
  });

  await Effect.runPromise(
    Effect.scoped(
      Effect.gen(function* () {
        const sink = yield* makeServeSink;
        offerServeFrame(sink, "first");
        offerServeFrame(sink, "last");
        closeServeSink(sink, 1000);
        yield* pumpServeSocket(peer, sink, () => undefined);
      }),
    ),
  );

  expect(written).toEqual(["first", "last", 1000]);
});
