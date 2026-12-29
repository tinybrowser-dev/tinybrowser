// https://chromedevtools.github.io/devtools-protocol/#endpoints
// https://www.rfc-editor.org/rfc/rfc6455#section-4.2.1

import * as Effect from "effect/Effect";
import * as Queue from "effect/Queue";
import * as HttpRouter from "effect/http/HttpRouter";
import type * as HttpServerRequest from "effect/http/HttpServerRequest";
import * as Response from "effect/http/HttpServerResponse";
import * as HttpServer from "effect/http/HttpServer";
import * as Layer from "effect/Layer";
import type * as Scope from "effect/Scope";

import type { BrowserError, TinyBrowserService } from "./driver.js";
import type { CdpCoreAdapter } from "./protocol.js";
import {
  guardedRoute,
  isWebSocketUpgrade,
  jsonResponse,
  methodNotAllowed,
  serverAddress,
  textResponse,
} from "./serve-request.js";
import type { GuardedHandler } from "./serve-request.js";
import { makeServeSink, offerServeFrame, pumpServeSocket } from "./serve-socket.js";
import type { ServeSink } from "./serve-socket.js";
import { stepLoop } from "./step-loop.js";

export type { CdpCoreAdapter } from "./protocol.js";

export type CdpServeTarget = CdpCoreAdapter | TinyBrowserService;

const PAGE_TARGET = /^\+?[0-9]+$/;

interface CdpRouteState {
  readonly core: CdpCoreAdapter;
  readonly authority: string;
  readonly sinks: Map<string, ServeSink>;
  readonly wake: () => void;
}

function isPageTarget(raw: string): boolean {
  if (!PAGE_TARGET.test(raw)) return false;
  const digits = raw.startsWith("+") ? raw.slice(1) : raw;
  if (digits.length > 20) return false;
  return BigInt(raw) <= 0xffff_ffff_ffff_ffffn;
}

function endpoint(state: CdpRouteState, value: () => unknown): GuardedHandler {
  return (request) => {
    if (isWebSocketUpgrade(request)) {
      return Effect.succeed(textResponse(400, "not a websocket request"));
    }
    if (request.method !== "GET" && request.method !== "HEAD") {
      return Effect.succeed(methodNotAllowed("GET,HEAD"));
    }
    let body: unknown;
    try {
      body = value();
    } catch {
      return Effect.succeed(textResponse(500, "internal server error"));
    }
    return Effect.succeed(jsonResponse(200, body));
  };
}

function serveSession(
  state: CdpRouteState,
  request: HttpServerRequest.HttpServerRequest,
  sessionId: string,
): Effect.Effect<Response.HttpServerResponse, never, Scope.Scope> {
  return Effect.gen(function* () {
    const peer = yield* request.upgrade.pipe(
      Effect.catchTag("HttpServerError", () => Effect.succeed(null)),
    );
    if (peer === null) return textResponse(500, "internal server error");
    const sink = yield* makeServeSink;
    state.sinks.set(sessionId, sink);
    yield* pumpServeSocket(peer, sink, (text) => {
      state.core.handleMessage(sessionId, text);
      state.wake();
    });
    return Response.empty({ status: 101 });
  });
}

function upgradeRoute(state: CdpRouteState): GuardedHandler {
  return (request) => {
    if (!isWebSocketUpgrade(request)) {
      return Effect.succeed(textResponse(400, "not a websocket request"));
    }
    return openSession(state, request, undefined);
  };
}

function openSession(
  state: CdpRouteState,
  request: HttpServerRequest.HttpServerRequest,
  target: string | undefined,
): Effect.Effect<Response.HttpServerResponse, never, Scope.Scope> {
  let sessionId: string | null;
  try {
    sessionId = state.core.openSession(target);
  } catch {
    return Effect.succeed(textResponse(500, "internal server error"));
  }
  if (sessionId === null) {
    return Effect.succeed(
      target === undefined
        ? textResponse(500, "session unavailable")
        : textResponse(404, "unknown page target"),
    );
  }
  return Effect.acquireUseRelease(
    Effect.succeed(sessionId),
    (id) => serveSession(state, request, id),
    (id) =>
      Effect.sync(() => {
        state.sinks.delete(id);
        state.core.closeSession(id);
      }),
  );
}

function plainPage(
  state: CdpRouteState,
  target: string,
): Response.HttpServerResponse {
  if (!isPageTarget(target)) return textResponse(400, "invalid page target");
  let sessionId: string | null;
  try {
    sessionId = state.core.openSession(target);
  } catch {
    return textResponse(500, "internal server error");
  }
  if (sessionId === null) return textResponse(404, "unknown page target");
  state.core.closeSession(sessionId);
  return textResponse(400, "not a websocket request");
}

function pageRoute(state: CdpRouteState): GuardedHandler {
  return (request) =>
    Effect.flatMap(HttpRouter.params, (params) => {
      const target = params["target"];
      if (target === undefined) {
        return Effect.succeed(textResponse(404, "not found"));
      }
      if (!isWebSocketUpgrade(request)) {
        return Effect.succeed(plainPage(state, target));
      }
      if (!isPageTarget(target)) {
        return Effect.succeed(textResponse(400, "invalid page target"));
      }
      return openSession(state, request, target);
    });
}

function routes(state: CdpRouteState): ReadonlyArray<HttpRouter.Route> {
  return [
    guardedRoute(
      "/json",
      endpoint(state, () => state.core.httpList(state.authority)),
    ),
    guardedRoute(
      "/json/list",
      endpoint(state, () => state.core.httpList(state.authority)),
    ),
    guardedRoute(
      "/json/version",
      endpoint(state, () => state.core.httpVersion(state.authority)),
    ),
    guardedRoute(
      "/json/protocol",
      endpoint(state, () => state.core.httpProtocol()),
    ),
    guardedRoute("/devtools/browser", upgradeRoute(state)),
    guardedRoute("/devtools/page/:target", pageRoute(state)),
    guardedRoute("/*", () => Effect.succeed(textResponse(404, "not found"))),
  ];
}

export function layerCdpRoutes(
  target: CdpCoreAdapter,
): Layer.Layer<never, never, HttpRouter.HttpRouter | HttpServer.HttpServer>;
export function layerCdpRoutes(
  target: CdpServeTarget,
): Layer.Layer<
  never,
  BrowserError,
  HttpRouter.HttpRouter | HttpServer.HttpServer
>;
export function layerCdpRoutes(
  target: CdpServeTarget,
): Layer.Layer<
  never,
  BrowserError,
  HttpRouter.HttpRouter | HttpServer.HttpServer
> {
  return Layer.effectDiscard(
    Effect.gen(function* () {
      let core: CdpCoreAdapter;
      if ("openSession" in target) {
        core = target;
        yield* Effect.addFinalizer(() => Effect.sync(() => core.dispose?.()));
      } else {
        core = yield* target.createCdpAdapter;
      }
      const authority = serverAddress(
        (yield* HttpServer.HttpServer).address,
      ).authority;
      const sinks = new Map<string, ServeSink>();
      const wakers = yield* Queue.unbounded<void>();
      const wake = (): void => {
        Queue.offerUnsafe(wakers, undefined);
      };
      const flush = (): void => {
        for (const message of core.takeOutbound()) {
          const sink = sinks.get(message.sessionId);
          if (sink !== undefined) offerServeFrame(sink, message.text);
        }
      };
      const unsubscribe = core.onWake?.(wake);
      if (unsubscribe !== undefined) {
        yield* Effect.addFinalizer(() => Effect.sync(unsubscribe));
      }
      yield* Effect.forkScoped(
        stepLoop({
          source: core,
          wake: wakers,
          active: Effect.succeed(true),
          ready: flush,
        }),
      );
      yield* (yield* HttpRouter.HttpRouter).addAll(
        routes({ core, authority, sinks, wake }),
      );
    }),
  );
}
