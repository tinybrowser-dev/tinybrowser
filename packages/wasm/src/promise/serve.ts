import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as ManagedRuntime from "effect/ManagedRuntime";
import * as HttpRouter from "effect/http/HttpRouter";
import * as HttpServer from "effect/http/HttpServer";
import type { createServer } from "node:http";
import type * as NodeHttpServer from "@effect/platform-node/NodeHttpServer";

import type { CdpServeTarget } from "../serve-cdp.js";
import { layerCdpRoutes } from "../serve-cdp.js";
import { serverAddress } from "../serve-request.js";
import type { WebDriverServeTarget } from "../serve-webdriver.js";
import {
  layerWebDriverRoutes,
  WebDriverServing,
} from "../serve-webdriver.js";
import { INTERNAL_BROWSER } from "./facade.js";
import type { TinyBrowserPromise } from "./facade.js";

export type CdpPromiseServeTarget = CdpServeTarget | TinyBrowserPromise;
export type WebDriverPromiseServeTarget =
  | WebDriverServeTarget
  | TinyBrowserPromise;

export interface ServeOptions {
  readonly host?: string;
  readonly port?: number;
  readonly maxMessageBytes?: number;
}

export interface WebDriverServeOptions extends ServeOptions {
  readonly maxBodyBytes?: number;
}

export interface CdpServerHandle {
  readonly url: string;
  readonly wsEndpoint: string;
  readonly port: number;
  close(): Promise<void>;
  [Symbol.asyncDispose](): Promise<void>;
}

export interface WebDriverServerHandle {
  readonly url: string;
  readonly port: number;
  close(): Promise<void>;
  [Symbol.asyncDispose](): Promise<void>;
}

const DEFAULT_HOST = "127.0.0.1";
const DEFAULT_MAX_MESSAGE_BYTES = 8 * 1024 * 1024;

const ROUTER_OPTIONS = {
  disableLogger: true,
  disableListenLog: true,
} as const;

function resolveHost(options: ServeOptions): string {
  const host = options.host ?? DEFAULT_HOST;
  if (host.length === 0) throw new RangeError("host must not be empty");
  return host;
}

function resolvePort(options: ServeOptions): number {
  const port = options.port ?? 0;
  if (!Number.isInteger(port) || port < 0 || port > 65535) {
    throw new RangeError("port must be an integer between 0 and 65535");
  }
  return port;
}

function resolveMaxMessageBytes(options: ServeOptions): number {
  const value = options.maxMessageBytes ?? DEFAULT_MAX_MESSAGE_BYTES;
  if (!Number.isSafeInteger(value) || value <= 0) {
    throw new RangeError("maxMessageBytes must be a positive integer");
  }
  return value;
}

interface NodePlatform {
  readonly createServer: typeof createServer;
  readonly nodeHttpServer: typeof NodeHttpServer;
}

async function loadNodePlatform(): Promise<NodePlatform> {
  const [http, nodeHttpServer] = await Promise.all([
    import("node:http"),
    import("@effect/platform-node/NodeHttpServer"),
  ]);
  return { createServer: http.createServer, nodeHttpServer };
}

function platformLayer(platform: NodePlatform, options: ServeOptions) {
  const maxPayload = resolveMaxMessageBytes(options);
  return platform.nodeHttpServer.layer(() => platform.createServer(), {
    host: resolveHost(options),
    port: resolvePort(options),
    websocket: { maxPayload },
  });
}

function closeOnce(runtime: { dispose(): Promise<void> }): () => Promise<void> {
  let closing: Promise<void> | undefined;
  return () => (closing ??= runtime.dispose());
}

function unwrapCdpTarget(target: CdpPromiseServeTarget): CdpServeTarget {
  return INTERNAL_BROWSER in target ? target[INTERNAL_BROWSER] : target;
}

function unwrapWebDriverTarget(
  target: WebDriverPromiseServeTarget,
): WebDriverServeTarget {
  return INTERNAL_BROWSER in target ? target[INTERNAL_BROWSER] : target;
}

export async function serveCdp(
  target: CdpPromiseServeTarget,
  options: ServeOptions = {},
): Promise<CdpServerHandle> {
  const platform = await loadNodePlatform();
  const runtime = ManagedRuntime.make(
    HttpRouter.serve(
      layerCdpRoutes(unwrapCdpTarget(target)),
      ROUTER_OPTIONS,
    ).pipe(Layer.provideMerge(platformLayer(platform, options))),
  );
  try {
    const { authority, port } = serverAddress(
      (await runtime.runPromise(HttpServer.HttpServer)).address,
    );
    const close = closeOnce(runtime);
    return {
      url: `http://${authority}`,
      wsEndpoint: `ws://${authority}/devtools/browser`,
      port,
      close,
      [Symbol.asyncDispose]: close,
    };
  } catch (error) {
    await runtime.dispose();
    throw error;
  }
}

export async function serveWebDriver(
  target: WebDriverPromiseServeTarget,
  options: WebDriverServeOptions = {},
): Promise<WebDriverServerHandle> {
  const platform = await loadNodePlatform();
  const runtime = ManagedRuntime.make(
    HttpRouter.serve(
      layerWebDriverRoutes(
        unwrapWebDriverTarget(target),
        options.maxBodyBytes === undefined
          ? {}
          : { maxBodyBytes: options.maxBodyBytes },
      ),
      ROUTER_OPTIONS,
    ).pipe(Layer.provideMerge(platformLayer(platform, options))),
  );
  try {
    const [server, serving] = await runtime.runPromise(
      Effect.all([HttpServer.HttpServer, WebDriverServing]),
    );
    const { authority, port } = serverAddress(server.address);
    const close = closeOnce(runtime);
    runtime.runFork(
      serving.stopped.pipe(Effect.andThen(runtime.disposeEffect)),
    );
    return {
      url: `http://${authority}`,
      port,
      close,
      [Symbol.asyncDispose]: close,
    };
  } catch (error) {
    await runtime.dispose();
    throw error;
  }
}

export type { CdpServeTarget, WebDriverServeTarget };
