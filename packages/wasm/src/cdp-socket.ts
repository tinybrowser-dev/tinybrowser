// https://chromedevtools.github.io/devtools-protocol/#endpoints
import type { NonEmptyReadonlyArray } from "effect/Array";
import * as Duration from "effect/Duration";
import * as Effect from "effect/Effect";
import * as Queue from "effect/Queue";
import * as Socket from "effect/socket/Socket";

import type { CdpSession } from "./cdp.js";

export interface CdpSocketHost {
  createCdpSession(targetTab?: bigint): CdpSession;
  onWake(listener: () => void): () => void;
}

function readError(cause: unknown): Socket.SocketError {
  return new Socket.SocketError({ reason: new Socket.SocketReadError({ cause }) });
}

function writeError(cause: unknown): Socket.SocketError {
  return new Socket.SocketError({ reason: new Socket.SocketWriteError({ cause }) });
}

function deadlineDelay(deadline: bigint | null): number | null {
  if (deadline === null) return null;
  const milliseconds = Number(deadline);
  if (!Number.isFinite(milliseconds)) return null;
  return Math.max(0, Math.min(Math.trunc(milliseconds), 2_147_483_647));
}

export function createCdpSocket(host: CdpSocketHost, targetTab?: bigint): Socket.Socket {
  const session = host.createCdpSession(targetTab);
  const wake = Effect.runSync(Queue.dropping<void>(1));
  let closed = false;

  const pull: Effect.Effect<NonEmptyReadonlyArray<string>, Socket.SocketError> = Effect.suspend(
    () => {
      if (closed) return Effect.fail(readError(new Error("CDP socket is closed")));
      let outbound: string[];
      try {
        session.step();
        outbound = session.takeOutbound();
      } catch (cause) {
        closed = true;
        return Effect.fail(readError(cause));
      }
      if (outbound.length > 0) {
        return Effect.succeed(outbound as unknown as NonEmptyReadonlyArray<string>);
      }
      const delay = deadlineDelay(session.nextDeadline());
      const wait =
        delay === null
          ? Queue.take(wake)
          : Effect.race(Queue.take(wake), Effect.sleep(Duration.millis(delay)));
      return Effect.flatMap(wait, () => pull);
    },
  );

  const reader = Effect.acquireRelease(
    Effect.sync(() => {
      const unsubscribe = host.onWake(() => {
        Queue.offerUnsafe(wake, undefined);
      });
      return {
        pull,
        upgrade: Socket.SocketUpgradeError.unsupported,
        unsubscribe,
      };
    }),
    (acquired) =>
      Effect.sync(() => {
        acquired.unsubscribe();
        closed = true;
        session.dispose();
      }),
  );

  const decoder = new TextDecoder();
  const write = (
    chunk: Uint8Array | string | Socket.CloseEvent,
  ): Effect.Effect<void, Socket.SocketError> =>
    Effect.suspend(() => {
      if (closed) return Effect.fail(writeError(new Error("CDP socket is closed")));
      if (Socket.isCloseEvent(chunk)) {
        closed = true;
        session.dispose();
        Queue.offerUnsafe(wake, undefined);
        return Effect.void;
      }
      const text = typeof chunk === "string" ? chunk : decoder.decode(chunk);
      try {
        session.handleMessage(text);
        session.step();
      } catch (cause) {
        closed = true;
        return Effect.fail(writeError(cause));
      }
      Queue.offerUnsafe(wake, undefined);
      return Effect.void;
    });

  const writer = Effect.acquireRelease(
    Effect.succeed({
      write,
      writeAll: (chunks: NonEmptyReadonlyArray<Uint8Array | string>) =>
        Effect.forEach(chunks, write, { discard: true }),
    }),
    () =>
      Effect.sync(() => {
        closed = true;
        session.dispose();
      }),
  );

  return Socket.make({ reader, writer });
}
