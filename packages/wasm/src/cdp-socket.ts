// https://chromedevtools.github.io/devtools-protocol/#endpoints
import type { NonEmptyReadonlyArray } from "effect/Array";
import * as Effect from "effect/Effect";
import * as Queue from "effect/Queue";
import type * as Scope from "effect/Scope";
import * as Socket from "effect/socket/Socket";

import { deadlineDuration } from "./step-loop.js";
import type { CdpSession } from "./cdp.js";

export interface CdpSocketHost<E = never> {
  createCdpSession(targetTab?: bigint): Effect.Effect<CdpSession, E, Scope.Scope>;
  onWake(listener: () => void): () => void;
  retainStepLoop?(): () => void;
}

function readError(cause: unknown): Socket.SocketError {
  return new Socket.SocketError({ reason: new Socket.SocketReadError({ cause }) });
}

function writeError(cause: unknown): Socket.SocketError {
  return new Socket.SocketError({ reason: new Socket.SocketWriteError({ cause }) });
}

export function createCdpSocket<E = never>(
  host: CdpSocketHost<E>,
  targetTab?: bigint,
): Effect.Effect<Socket.Socket, E, Scope.Scope> {
  return Effect.gen(function* () {
    const session = yield* host.createCdpSession(targetTab);
    const wake = yield* Queue.dropping<void>(1);
    let closed = false;

    yield* Effect.addFinalizer(() =>
      Effect.sync(() => {
        closed = true;
        Queue.offerUnsafe(wake, undefined);
      }),
    );

    const pull: Effect.Effect<NonEmptyReadonlyArray<string>, Socket.SocketError> =
      Effect.suspend(() => {
        if (closed) {
          return Effect.fail(readError(new Error("CDP socket is closed")));
        }
        let outbound: string[];
        let deadline: bigint | null;
        try {
          deadline = session.step();
          outbound = session.takeOutbound();
        } catch (error) {
          closed = true;
          return Effect.fail(readError(error));
        }
        if (outbound.length > 0) {
          return Effect.succeed(
            outbound as unknown as NonEmptyReadonlyArray<string>,
          );
        }
        const delay = deadlineDuration(session.nextDeadline() ?? deadline);
        if (delay === null) {
          return Effect.flatMap(Queue.take(wake), () => pull);
        }
        return Effect.flatMap(
          Queue.take(wake).pipe(
            Effect.timeoutOrElse({ duration: delay, orElse: () => Effect.void }),
          ),
          () => pull,
        );
      });

    const reader = Effect.acquireRelease(
      Effect.sync(() => {
        const unsubscribe = host.onWake(() => {
          Queue.offerUnsafe(wake, undefined);
        });
        const releaseStepLoop = host.retainStepLoop?.();
        return {
          pull,
          upgrade: Socket.SocketUpgradeError.unsupported,
          unsubscribe,
          releaseStepLoop,
        };
      }),
      (acquired) =>
        Effect.sync(() => {
          acquired.unsubscribe();
          acquired.releaseStepLoop?.();
          closed = true;
          session.dispose();
        }),
    );

    const decoder = new TextDecoder();
    const write = (
      chunk: Uint8Array | string | Socket.CloseEvent,
    ): Effect.Effect<void, Socket.SocketError> =>
      Effect.suspend(() => {
        if (closed) {
          return Effect.fail(writeError(new Error("CDP socket is closed")));
        }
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
        } catch (error) {
          closed = true;
          return Effect.fail(writeError(error));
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
  });
}
