// https://w3c.github.io/webdriver-bidi/#transport
import type { NonEmptyReadonlyArray } from "effect/Array";
import * as Effect from "effect/Effect";
import * as Queue from "effect/Queue";
import type * as Scope from "effect/Scope";
import * as Socket from "effect/socket/Socket";

import { deadlineDuration } from "./step-loop.js";
import type { WebDriverCore } from "./webdriver.js";

export interface BidiSocketHost<E = never> {
  createWebDriverSession(
    wsBaseUrl?: string,
  ): Effect.Effect<WebDriverCore, E, Scope.Scope>;
  onWake(listener: () => void): () => void;
  retainStepLoop?(): () => void;
}

function readError(cause: unknown): Socket.SocketError {
  return new Socket.SocketError({ reason: new Socket.SocketReadError({ cause }) });
}

function writeError(cause: unknown): Socket.SocketError {
  return new Socket.SocketError({ reason: new Socket.SocketWriteError({ cause }) });
}

export function createBidiSocket<E = never>(
  host: BidiSocketHost<E>,
): Effect.Effect<Socket.Socket, E, Scope.Scope> {
  return Effect.gen(function* () {
    const session = yield* host.createWebDriverSession();
    const connectionId = session.openBidi();
    const wake = yield* Queue.dropping<void>(1);
    let closed = false;
    let released = false;

    const release = (): void => {
      if (released) return;
      released = true;
      closed = true;
      Queue.offerUnsafe(wake, undefined);
      if (session.isDisposed()) return;
      session.closeBidi(connectionId);
      session.dispose();
    };

    yield* Effect.addFinalizer(() => Effect.sync(release));

    const takeText = (): string[] => {
      const outbound: string[] = [];
      for (const message of session.takeOutbound()) {
        if (message.tag === "http") continue;
        if (message.connectionId !== connectionId) continue;
        if (message.tag === "bidi") {
          outbound.push(message.text);
          continue;
        }
        closed = true;
      }
      return outbound;
    };

    const pull: Effect.Effect<NonEmptyReadonlyArray<string>, Socket.SocketError> =
      Effect.suspend(() => {
        if (closed) {
          return Effect.fail(readError(new Error("BiDi socket is closed")));
        }
        let outbound: string[];
        let deadline: bigint | null;
        try {
          deadline = session.step();
          outbound = takeText();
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
          release();
        }),
    );

    const write = (
      chunk: Uint8Array | string | Socket.CloseEvent,
    ): Effect.Effect<void, Socket.SocketError> =>
      Effect.suspend(() => {
        if (closed) {
          return Effect.fail(writeError(new Error("BiDi socket is closed")));
        }
        if (Socket.isCloseEvent(chunk)) {
          closed = true;
          Queue.offerUnsafe(wake, undefined);
          return Effect.void;
        }
        const text =
          typeof chunk === "string" ? chunk : new TextDecoder().decode(chunk);
        try {
          session.handleBidi(connectionId, text);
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
          release();
        }),
    );

    return Socket.make({ reader, writer });
  });
}
