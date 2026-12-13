import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as ManagedRuntime from "effect/ManagedRuntime";

import { normalizeMaxBodyBytes } from "./fetch-mapping.js";
import {
  fetchHttpClientLayer,
  Network,
  ProxyHttpClient,
  type FetchLike,
  type HopInfo,
  type HopSettledInfo,
  type NetworkOptions,
} from "./network.js";
import type {
  FetchError,
  FetchOutcome,
  FetchRequest,
  RawBrowser,
  WebsocketMessage,
  WebsocketOutcome,
  WebsocketRequest,
} from "./types.js";

export type { FetchLike, HopInfo, HopSettledInfo };

export interface Transport {
  exchange(request: FetchRequest, signal: AbortSignal): Promise<FetchOutcome>;
}

export interface FetchTransportOptions extends NetworkOptions {
  fetch: FetchLike;
}

export interface ProxyTransportOptions extends NetworkOptions {
  endpoint: string | URL;
  fetch: FetchLike;
  headers?: Readonly<Record<string, string>>;
}

export interface HostBridgeOptions {
  transport: Transport;
  onWake?: (owner: bigint) => void;
  onError?: (error: unknown) => void;
}

interface Exchange {
  owner: bigint;
  controller: AbortController;
}

// https://websockets.spec.whatwg.org/#websocket-opening-handshake — the DOM constructor has no handshake options, while Bun's has them
interface HandshakeWebSocketConstructor {
  new (
    url: string,
    options: { headers: Record<string, string>; protocols: string[] },
  ): WebSocket;
}

const BunWebSocket = WebSocket as unknown as HandshakeWebSocketConstructor;

function failure(error: FetchError): FetchOutcome {
  return { tag: "err", val: error };
}

function networkOptions(
  options: NetworkOptions,
  maxBodyBytes: number | undefined,
): NetworkOptions {
  return {
    ...(maxBodyBytes === undefined ? {} : { maxBodyBytes }),
    ...(options.stripCloudflareHeaders === undefined
      ? {}
      : { stripCloudflareHeaders: options.stripCloudflareHeaders }),
    ...(options.extraRequestHeadersToStrip === undefined
      ? {}
      : { extraRequestHeadersToStrip: options.extraRequestHeadersToStrip }),
    ...(options.onHopStart === undefined
      ? {}
      : { onHopStart: options.onHopStart }),
    ...(options.onHopSettled === undefined
      ? {}
      : { onHopSettled: options.onHopSettled }),
    ...(options.validateUrl === undefined
      ? {}
      : { validateUrl: options.validateUrl }),
  };
}

function runtimeFor(
  layer: Layer.Layer<Network>,
): ManagedRuntime.ManagedRuntime<Network, never> {
  return ManagedRuntime.make(layer);
}

function transportOf(
  runtime: ManagedRuntime.ManagedRuntime<Network, never>,
): Transport {
  return {
    exchange: (request, signal) =>
      runtime.runPromise(
        Effect.flatMap(Network, (network) =>
          network.exchange(request, signal),
        ),
      ),
  };
}

export function createFetchTransport(
  options: FetchTransportOptions,
): Transport {
  if (typeof options.fetch !== "function") {
    throw new TypeError("createFetchTransport requires options.fetch");
  }
  const maxBodyBytes = normalizeMaxBodyBytes(
    options.maxBodyBytes,
    "createFetchTransport",
  );
  const layer = Network.layer(networkOptions(options, maxBodyBytes)).pipe(
    Layer.provide(fetchHttpClientLayer(options.fetch)),
  );
  return transportOf(runtimeFor(layer));
}

export function createProxyTransport(
  options: ProxyTransportOptions,
): Transport {
  if (typeof options.fetch !== "function") {
    throw new TypeError("createProxyTransport requires options.fetch");
  }
  const maxBodyBytes = normalizeMaxBodyBytes(
    options.maxBodyBytes,
    "createProxyTransport",
  );
  const client = ProxyHttpClient.layer({
    endpoint: options.endpoint,
    ...(options.headers === undefined ? {} : { headers: options.headers }),
  }).pipe(Layer.provide(fetchHttpClientLayer(options.fetch)));
  const layer = Network.layer(networkOptions(options, maxBodyBytes)).pipe(
    Layer.provide(client),
  );
  return transportOf(runtimeFor(layer));
}

export class HostBridge {
  readonly #transport: Transport;
  readonly #onWake: ((owner: bigint) => void) | undefined;
  readonly #onError: (error: unknown) => void;
  readonly #exchanges = new Map<bigint, Exchange>();
  readonly #inFlight = new Map<bigint, number>();
  // https://websockets.spec.whatwg.org/#concept-websocket-connection
  readonly #sockets = new Map<bigint, { socket: WebSocket; owner: bigint }>();
  #engine: RawBrowser | undefined;

  constructor(options: HostBridgeOptions) {
    this.#transport = options.transport;
    this.#onWake = options.onWake;
    this.#onError =
      options.onError ??
      ((error: unknown): void => {
        console.error(error);
      });
  }

  bind(engine: RawBrowser): void {
    if (this.#engine !== undefined) {
      throw new Error("HostBridge is already bound to an engine");
    }
    this.#engine = engine;
  }

  readonly startFetch = (request: FetchRequest): boolean => {
    if (this.#engine === undefined) return false;
    if (this.#exchanges.has(request.id)) return false;

    const controller = new AbortController();
    this.#exchanges.set(request.id, {
      owner: request.owner,
      controller,
    });
    this.#inFlight.set(
      request.owner,
      this.inFlightFor(request.owner) + 1,
    );
    void this.#run(request, controller);
    return true;
  };

  readonly cancelFetch = (id: bigint): void => {
    const exchange = this.#exchanges.get(id);
    if (exchange === undefined) return;
    this.#exchanges.delete(id);
    this.#decrement(exchange.owner);
    exchange.controller.abort();
  };

  readonly cancelOwner = (owner: bigint): void => {
    for (const [id, exchange] of [...this.#exchanges]) {
      if (exchange.owner === owner) this.cancelFetch(id);
    }
    for (const [id, entry] of [...this.#sockets]) {
      if (entry.owner === owner) this.#closeSocket(id, 1001, "");
    }
  };

  readonly cancelAll = (): void => {
    for (const id of [...this.#exchanges.keys()]) {
      this.cancelFetch(id);
    }
    for (const id of [...this.#sockets.keys()]) {
      this.#closeSocket(id, 1001, "");
    }
  };

  inFlightFor(owner: bigint): number {
    return this.#inFlight.get(owner) ?? 0;
  }

  get inFlightCount(): number {
    return this.#exchanges.size;
  }

  // https://websockets.spec.whatwg.org/#websocket-opening-handshake
  readonly startWebsocket = (request: WebsocketRequest): boolean => {
    if (this.#engine === undefined) return false;
    if (this.#sockets.has(request.id)) return false;
    let socket: WebSocket;
    try {
      // https://websockets.spec.whatwg.org/#websocket-opening-handshake — the engine computes the Origin and Cookie headers; a browser WebSocket cannot set either, but Bun's host API takes both
      socket =
        typeof Bun === "undefined"
          ? new WebSocket(request.url, request.protocols)
          : new BunWebSocket(request.url, {
              headers: {
                Origin: request.origin,
                ...(request.cookie === undefined
                  ? {}
                  : { Cookie: request.cookie }),
              },
              protocols: request.protocols,
            });
    } catch {
      queueMicrotask(() => {
        this.#completeSocket(request.id, request.owner, { tag: "err", val: "connect" });
      });
      return true;
    }
    socket.binaryType = "arraybuffer";
    this.#sockets.set(request.id, { socket, owner: request.owner });
    socket.addEventListener("open", () => {
      this.#completeSocket(request.id, request.owner, {
        tag: "ok",
        val: {
          ...(socket.protocol === "" ? {} : { protocol: socket.protocol }),
          extensions: socket.extensions,
          setCookie: [],
        },
      });
    });
    // https://websockets.spec.whatwg.org/#receiving-a-message
    socket.addEventListener("message", (event: MessageEvent) => {
      const engine = this.#engine;
      if (engine === undefined) return;
      const message: WebsocketMessage =
        typeof event.data === "string"
          ? { tag: "text", val: event.data }
          : { tag: "binary", val: new Uint8Array(event.data as ArrayBuffer) };
      try {
        engine.receiveWebsocket(request.id, message);
      } catch (error) {
        this.#onError(error);
      }
    });
    // https://websockets.spec.whatwg.org/#close-handshake
    socket.addEventListener("close", (event: CloseEvent) => {
      this.#sockets.delete(request.id);
      const engine = this.#engine;
      if (engine === undefined) return;
      try {
        engine.closedWebsocket(request.id, event.wasClean, event.code, event.reason);
      } catch (error) {
        this.#onError(error);
      }
    });
    socket.addEventListener("error", () => {
      // https://websockets.spec.whatwg.org/#feedback-from-the-protocol — an error before the handshake settles is the handshake failure.
      if (socket.readyState === WebSocket.CONNECTING) {
        this.#sockets.delete(request.id);
        this.#completeSocket(request.id, request.owner, { tag: "err", val: "connect" });
      }
    });
    return true;
  };

  // https://websockets.spec.whatwg.org/#sending-and-receiving-data
  readonly sendWebsocket = (id: bigint, message: WebsocketMessage): boolean => {
    const entry = this.#sockets.get(id);
    if (entry === undefined || entry.socket.readyState !== WebSocket.OPEN) return false;
    try {
      if (message.tag === "text") entry.socket.send(message.val);
      else entry.socket.send(message.val.slice().buffer);
    } catch (error) {
      this.#onError(error);
      return false;
    }
    return true;
  };

  // https://websockets.spec.whatwg.org/#close-handshake
  readonly closeWebsocket = (id: bigint, code: number, reason: string): void => {
    this.#closeSocket(id, code, reason);
  };

  #closeSocket(id: bigint, code: number, reason: string): void {
    const entry = this.#sockets.get(id);
    if (entry === undefined) return;
    if (entry.socket.readyState === WebSocket.CONNECTING) {
      entry.socket.close();
    } else if (entry.socket.readyState === WebSocket.OPEN) {
      entry.socket.close(code === 0 ? undefined : code, reason);
    }
  }

  #completeSocket(id: bigint, owner: bigint, outcome: WebsocketOutcome): void {
    const engine = this.#engine;
    if (engine === undefined) {
      this.#onError(new Error("websocket settled before HostBridge.bind"));
      return;
    }
    let accepted: boolean;
    try {
      accepted = engine.completeWebsocket(id, outcome);
    } catch (error) {
      this.#onError(error);
      return;
    }
    if (accepted && this.#onWake !== undefined) {
      this.#onWake(owner);
    }
  }

  async #run(
    request: FetchRequest,
    controller: AbortController,
  ): Promise<void> {
    let outcome: FetchOutcome;
    try {
      outcome = await this.#transport.exchange(request, controller.signal);
    } catch (error) {
      if (controller.signal.aborted) {
        outcome = failure("cancelled");
      } else {
        this.#onError(error);
        outcome = failure("connect");
      }
    }
    this.#settle(request, outcome);
  }

  #settle(request: FetchRequest, outcome: FetchOutcome): void {
    const exchange = this.#exchanges.get(request.id);
    if (exchange === undefined) return;
    this.#exchanges.delete(request.id);
    this.#decrement(exchange.owner);

    const engine = this.#engine;
    if (engine === undefined) {
      this.#onError(new Error("fetch settled before HostBridge.bind"));
      return;
    }

    let accepted: boolean;
    try {
      accepted = engine.completeFetch(request.id, outcome);
    } catch (error) {
      this.#onError(error);
      return;
    }
    if (accepted && this.#onWake !== undefined) {
      this.#onWake(exchange.owner);
    }
  }

  #decrement(owner: bigint): void {
    const remaining = this.inFlightFor(owner) - 1;
    if (remaining > 0) {
      this.#inFlight.set(owner, remaining);
    } else {
      this.#inFlight.delete(owner);
    }
  }
}
