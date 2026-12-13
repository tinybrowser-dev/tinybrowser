// https://w3c.github.io/webdriver/#protocol
// https://w3c.github.io/webdriver-bidi/#transport

import * as ByteSize from "effect/ByteSize";
import * as Context from "effect/Context";
import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as Queue from "effect/Queue";
import * as HttpIncomingMessage from "effect/http/HttpIncomingMessage";
import * as HttpRouter from "effect/http/HttpRouter";
import * as HttpServerRequest from "effect/http/HttpServerRequest";
import * as Response from "effect/http/HttpServerResponse";
import * as HttpServer from "effect/http/HttpServer";
import * as Layer from "effect/Layer";
import type * as Scope from "effect/Scope";
import type * as Socket from "effect/socket/Socket";

import type { TinyBrowser } from "./driver.js";
import type { WebDriverCoreAdapter } from "./protocol.js";
import {
  isJsonContentType,
  isWebSocketUpgrade,
  jsonResponse,
  protocolRejection,
  requestPath,
  serverAddress,
  textResponse,
} from "./serve-request.js";
import {
  closeServeSink,
  makeServeSink,
  makeServeSocket,
  offerServeFrame,
  pipeServeSocket,
  type ServeSink,
} from "./serve-socket.js";
import { stepLoop } from "./step-loop.js";

export type {
  WebDriverBidiClose,
  WebDriverBidiOutbound,
  WebDriverCoreAdapter,
  WebDriverHttpOutbound,
  WebDriverHttpPending,
  WebDriverHttpReply,
  WebDriverHttpResult,
  WebDriverOutbound,
} from "./protocol.js";

export type WebDriverServeTarget = WebDriverCoreAdapter | TinyBrowser;

export interface WebDriverRoutesOptions {
  readonly maxBodyBytes?: number;
}

export const DEFAULT_MAX_BODY_BYTES = 2 * 1024 * 1024;

const NO_CACHE: Readonly<Record<string, string>> = {
  "cache-control": "no-cache",
};

export class WebDriverServing extends Context.Service<
  WebDriverServing,
  {
    readonly stopped: Effect.Effect<void>;
  }
>()("@tinybrowser/wasm/WebDriverServing") {}

interface WebDriverReply {
  readonly status: number;
  readonly body: unknown;
}

interface WebDriverRouteState {
  readonly core: WebDriverCoreAdapter;
  readonly maxBodyBytes: number;
  readonly sinks: Map<string, ServeSink>;
  readonly pending: Map<string, Deferred.Deferred<WebDriverReply>>;
  readonly wake: () => void;
}

type WebDriverHandler = (
  request: HttpServerRequest.HttpServerRequest,
) => Effect.Effect<
  Response.HttpServerResponse,
  never,
  HttpServerRequest.HttpServerRequest | HttpRouter.RouteContext | Scope.Scope
>;

function isBodyMethod(method: string): boolean {
  return method === "POST" || method === "PUT" || method === "PATCH";
}

function internalError(): unknown {
  return {
    value: {
      error: "unknown error",
      message: "internal server error",
      stacktrace: "",
    },
  };
}

function resolveMaxBodyBytes(options: WebDriverRoutesOptions): number {
  const value = options.maxBodyBytes ?? DEFAULT_MAX_BODY_BYTES;
  if (!Number.isSafeInteger(value) || value <= 0) {
    throw new RangeError("maxBodyBytes must be a positive integer");
  }
  return value;
}

function guarded(handler: WebDriverHandler): WebDriverHandler {
  return (request) => {
    const rejection = protocolRejection(request);
    if (rejection !== null) {
      return Effect.succeed(
        textResponse(rejection.status, rejection.message, NO_CACHE),
      );
    }
    return handler(request);
  };
}

type BodyRead =
  | { readonly tag: "ok"; readonly body: string }
  | { readonly tag: "too-large" }
  | { readonly tag: "error" };

function isBodyTooLarge(error: {
  readonly reason: { readonly _tag: string; readonly reason?: string | undefined };
}): boolean {
  return (
    error.reason._tag === "RequestParseError" &&
    error.reason.reason === "BodyTooLarge"
  );
}

function readBody(
  request: HttpServerRequest.HttpServerRequest,
  maxBodyBytes: number,
): Effect.Effect<BodyRead> {
  return request.text.pipe(
    Effect.provideService(
      HttpIncomingMessage.MaxBodySize,
      ByteSize.bytes(maxBodyBytes),
    ),
    Effect.map((body): BodyRead => ({ tag: "ok", body })),
    Effect.catch((error): Effect.Effect<BodyRead> =>
      Effect.succeed({
        tag: isBodyTooLarge(error) ? "too-large" : "error",
      }),
    ),
  );
}

function serveBidi(
  state: WebDriverRouteState,
  request: HttpServerRequest.HttpServerRequest,
  sessionId: string | undefined,
): Effect.Effect<Response.HttpServerResponse, never, Scope.Scope> {
  let known = true;
  try {
    known = sessionId === undefined || state.core.hasSession(sessionId);
  } catch {
    return Effect.succeed(
      textResponse(500, "internal server error", NO_CACHE),
    );
  }
  if (!known) {
    return Effect.succeed(
      jsonResponse(
        404,
        {
          value: {
            error: "invalid session id",
            message: sessionId,
            stacktrace: "",
          },
        },
        NO_CACHE,
      ),
    );
  }
  return Effect.gen(function* () {
    const peer = yield* request.upgrade.pipe(
      Effect.catchTag("HttpServerError", () => Effect.succeed(null)),
    );
    if (peer === null) {
      return textResponse(500, "internal server error", NO_CACHE);
    }
    let connectionId: string;
    try {
      connectionId = state.core.openBidi(sessionId);
    } catch {
      return textResponse(500, "internal server error", NO_CACHE);
    }
    const sink = yield* makeServeSink;
    const bidi: Socket.Socket = makeServeSocket(sink, (text) => {
      state.core.handleBidi(connectionId, text);
      state.wake();
    });
    state.sinks.set(connectionId, sink);
    yield* Effect.raceFirst(
      pipeServeSocket(peer, bidi),
      pipeServeSocket(bidi, peer),
    ).pipe(
      Effect.ensuring(
        Effect.sync(() => {
          state.sinks.delete(connectionId);
          state.core.closeBidi(connectionId);
        }),
      ),
    );
    return Response.empty({ status: 101 });
  });
}

function classicHandler(state: WebDriverRouteState): WebDriverHandler {
  return (request) => {
    if (isWebSocketUpgrade(request)) {
      return Effect.succeed(
        textResponse(404, "unknown WebDriver BiDi endpoint", NO_CACHE),
      );
    }
    if (
      isBodyMethod(request.method) &&
      request.headers["content-type"] !== undefined &&
      !isJsonContentType(request)
    ) {
      return Effect.succeed(
        textResponse(415, "Content-Type must be application/json", NO_CACHE),
      );
    }
    return Effect.gen(function* () {
      const read = yield* readBody(request, state.maxBodyBytes);
      if (read.tag === "too-large") {
        return textResponse(413, "request body too large", NO_CACHE);
      }
      if (read.tag === "error") {
        return textResponse(400, "invalid request body", NO_CACHE);
      }
      const path = requestPath(request.url);
      let result: ReturnType<WebDriverCoreAdapter["handleHttp"]>;
      try {
        result = state.core.handleHttp(request.method, path, read.body);
      } catch {
        return jsonResponse(500, internalError(), NO_CACHE);
      }
      if (result.tag === "reply") {
        return jsonResponse(result.status, result.body, NO_CACHE);
      }
      const deferred = yield* Deferred.make<WebDriverReply>();
      state.pending.set(result.requestId, deferred);
      state.wake();
      const reply = yield* Deferred.await(deferred).pipe(
        Effect.ensuring(
          Effect.sync(() => {
            state.pending.delete(result.requestId);
          }),
        ),
      );
      return jsonResponse(reply.status, reply.body, NO_CACHE);
    });
  };
}

function classicRoute(state: WebDriverRouteState): WebDriverHandler {
  return guarded(classicHandler(state));
}

function bidiRoute(state: WebDriverRouteState): WebDriverHandler {
  return guarded((request) => {
    if (!isWebSocketUpgrade(request)) {
      return classicHandler(state)(request);
    }
    return Effect.flatMap(HttpRouter.params, (params) =>
      serveBidi(state, request, params["sessionId"]),
    );
  });
}

function routes(state: WebDriverRouteState): ReadonlyArray<HttpRouter.Route> {
  return [
    HttpRouter.route("*", "/session", bidiRoute(state)),
    HttpRouter.route("*", "/session/:sessionId", bidiRoute(state)),
    HttpRouter.route("*", "/*", classicRoute(state)),
  ];
}

export function layerWebDriverRoutes(
  target: WebDriverServeTarget,
  options: WebDriverRoutesOptions = {},
): Layer.Layer<WebDriverServing, never, HttpRouter.HttpRouter | HttpServer.HttpServer> {
  return Layer.effect(
    WebDriverServing,
    Effect.gen(function* () {
      const maxBodyBytes = resolveMaxBodyBytes(options);
      const core =
        "handleHttp" in target
          ? target
          : target.createWebDriverAdapter(
              `ws://${serverAddress((yield* HttpServer.HttpServer).address).authority}`,
            );
      yield* Effect.addFinalizer(() => Effect.sync(() => core.dispose?.()));
      const sinks = new Map<string, ServeSink>();
      const pending = new Map<string, Deferred.Deferred<WebDriverReply>>();
      const wakers = yield* Queue.unbounded<void>();
      const wake = (): void => {
        Queue.offerUnsafe(wakers, undefined);
      };
      const flush = (): void => {
        for (const message of core.takeOutbound()) {
          switch (message.tag) {
            case "http": {
              const deferred = pending.get(message.requestId);
              if (deferred !== undefined) {
                pending.delete(message.requestId);
                Deferred.doneUnsafe(
                  deferred,
                  Effect.succeed({ status: message.status, body: message.body }),
                );
              }
              break;
            }
            case "bidi": {
              const sink = sinks.get(message.connectionId);
              if (sink !== undefined) offerServeFrame(sink, message.text);
              break;
            }
            case "bidi-close": {
              const sink = sinks.get(message.connectionId);
              if (sink === undefined) break;
              sinks.delete(message.connectionId);
              closeServeSink(sink, 1000);
              break;
            }
          }
        }
      };
      const stopped = yield* Deferred.make<void>();
      const unsubscribe = core.onWake?.(wake);
      if (unsubscribe !== undefined) {
        yield* Effect.addFinalizer(() => Effect.sync(unsubscribe));
      }
      yield* Effect.addFinalizer(() =>
        Effect.sync(() => {
          for (const sink of sinks.values()) closeServeSink(sink, 1001);
          sinks.clear();
        }),
      );
      yield* Effect.forkScoped(
        Effect.gen(function* () {
          yield* stepLoop({
            source: core,
            wake: wakers,
            active: Effect.succeed(true),
            ready: flush,
            stop: () => core.shutdownRequested(),
          });
          yield* Deferred.succeed(stopped, undefined);
        }),
      );
      yield* (yield* HttpRouter.HttpRouter).addAll(
        routes({ core, maxBodyBytes, sinks, pending, wake }),
      );
      return { stopped: Deferred.await(stopped) };
    }),
  );
}
