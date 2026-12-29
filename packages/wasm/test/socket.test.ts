import { test, expect } from "vitest";

import * as Effect from "effect/Effect";
import * as Socket from "effect/socket/Socket";

import { createBidiSocket } from "../src/bidi-socket.js";
import { createCdpSocket } from "../src/cdp-socket.js";
import type {
  RawCdpSession,
  RawWebDriverCore,
  RawWebDriverOutbound,
} from "../src/types.js";
import { WebDriverCore } from "../src/webdriver.js";
import { CdpSession } from "../src/cdp.js";

// https://w3c.github.io/webdriver-bidi/#transport — a command settles over several engine steps while the embedder waits on the socket, so the reader drives the session on its own deadline instead of waiting for an external wake.
test("the BiDi socket steps its session until the reply arrives", async () => {
  const outbound: RawWebDriverOutbound[] = [];
  let steps = 0;
  const core: RawWebDriverCore = {
    handleClassic: () => ({ tag: "immediate", val: { status: 200, body: "{}" } }),
    hasSession: () => false,
    openBidi: () => 1n,
    closeBidi: () => undefined,
    handleBidi: () => undefined,
    takeOutbound: () => outbound.splice(0, outbound.length),
    shutdownRequested: () => false,
    nextDeadline: () => (steps < 3 ? 1n : undefined),
    step: () => {
      steps += 1;
      if (steps === 3) outbound.push({ tag: "bidi", val: [1n, "reply"] });
      return 1n;
    },
  };

  const messages = await Effect.runPromise(
    Effect.scoped(
      Effect.gen(function* () {
        const socket = yield* createBidiSocket({
          createWebDriverSession: () =>
            Effect.acquireRelease(
              Effect.sync(() => new WebDriverCore(core)),
              (session) => Effect.sync(() => session.dispose()),
            ),
          onWake: () => () => undefined,
        });
        const pull = yield* Socket.readerString(socket);
        return yield* pull;
      }),
    ),
  );

  expect(messages).toEqual(["reply"]);
});

// https://chromedevtools.github.io/devtools-protocol/#endpoints — the same driving rule keeps a CDP reply that needs more than one step from waiting on a wake that never comes.
test("the CDP socket steps its session until the reply arrives", async () => {
  const outbound: string[] = [];
  let steps = 0;
  const raw: RawCdpSession = {
    handleMessage: () => undefined,
    takeOutbound: () => outbound.splice(0, outbound.length),
    nextDeadline: () => (steps < 3 ? 1n : undefined),
    step: () => {
      steps += 1;
      if (steps === 3) outbound.push("reply");
      return 1n;
    },
  };

  const messages = await Effect.runPromise(
    Effect.scoped(
      Effect.gen(function* () {
        const socket = yield* createCdpSocket({
          createCdpSession: () =>
            Effect.acquireRelease(
              Effect.sync(() => new CdpSession(raw)),
              (session) => Effect.sync(() => session.dispose()),
            ),
          onWake: () => () => undefined,
        });
        const pull = yield* Socket.readerString(socket);
        return yield* pull;
      }),
    ),
  );

  expect(messages).toEqual(["reply"]);
});
