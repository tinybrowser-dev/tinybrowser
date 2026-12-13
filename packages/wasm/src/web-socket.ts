import * as Context from "effect/Context";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";

import type { WebSocketConnect, WebSocketHandshake, WebSocketLike } from "./types.js";
import {
  closeMirrored,
  decodeRelayReply,
  encodeRelayRequest,
} from "./web-socket-relay.js";

interface HeaderWebSocketConstructor {
  new (
    url: string,
    options: { headers: Record<string, string>; protocols: string[] },
  ): WebSocket;
}

// https://websockets.spec.whatwg.org/#websocket-opening-handshake — the DOM constructor takes only the URL and subprotocols, so it cannot send the engine's Origin or Cookie.
export const domWebSocket: WebSocketConnect = (url, handshake) =>
  new WebSocket(url, [...handshake.protocols]);

// https://websockets.spec.whatwg.org/#websocket-opening-handshake — Bun's and Node's constructors take the handshake headers in their options argument.
export const headerWebSocket: WebSocketConnect = (url, handshake) =>
  new (WebSocket as unknown as HeaderWebSocketConstructor)(url, {
    headers: {
      Origin: handshake.origin,
      ...(handshake.cookie === undefined ? {} : { Cookie: handshake.cookie }),
    },
    protocols: [...handshake.protocols],
  });

// https://websockets.spec.whatwg.org/#dom-websocket-connecting
const CONNECTING = 0;
// https://websockets.spec.whatwg.org/#dom-websocket-open
const OPEN = 1;
// https://websockets.spec.whatwg.org/#dom-websocket-closing
const CLOSING = 2;
// https://websockets.spec.whatwg.org/#dom-websocket-closed
const CLOSED = 3;

class ProxyWebSocketSocket extends EventTarget implements WebSocketLike {
  readonly #relay: WebSocketLike;
  #binaryType: BinaryType = "arraybuffer";
  #state = CONNECTING;
  #protocol = "";
  #extensions = "";

  constructor(
    base: WebSocketConnect,
    relayUrl: string,
    targetUrl: string,
    handshake: WebSocketHandshake,
  ) {
    super();
    const relay = base(relayUrl, {
      protocols: [],
      origin: handshake.origin,
      cookie: undefined,
    });
    this.#relay = relay;
    this.binaryType = "arraybuffer";
    // https://websockets.spec.whatwg.org/#websocket-opening-handshake
    relay.addEventListener("open", () => {
      relay.send(
        encodeRelayRequest({
          url: targetUrl,
          protocols: [...handshake.protocols],
          origin: handshake.origin,
          cookie: handshake.cookie ?? null,
        }),
      );
    });
    relay.addEventListener("message", this.#handleRelayMessage);
    relay.addEventListener("close", this.#handleRelayClose);
    relay.addEventListener("error", this.#handleRelayError);
  }

  get readyState(): number {
    return this.#state;
  }

  get binaryType(): BinaryType {
    return this.#binaryType;
  }

  set binaryType(value: BinaryType) {
    this.#binaryType = value;
    this.#relay.binaryType = value;
  }

  get protocol(): string {
    return this.#protocol;
  }

  get extensions(): string {
    return this.#extensions;
  }

  // https://websockets.spec.whatwg.org/#dom-websocket-send
  send(data: string | ArrayBuffer | ArrayBufferView<ArrayBuffer>): void {
    if (this.#state !== OPEN) {
      throw new DOMException(
        "cannot send while the WebSocket is not open",
        "InvalidStateError",
      );
    }
    this.#relay.send(data);
  }

  // https://websockets.spec.whatwg.org/#dom-websocket-close
  close(code?: number, reason?: string): void {
    if (this.#state === CLOSING || this.#state === CLOSED) return;
    if (this.#state === CONNECTING) {
      this.#failHandshake();
      return;
    }
    this.#state = CLOSING;
    if (code === undefined) {
      this.#relay.close();
    } else {
      closeMirrored(this.#relay, code, reason ?? "");
    }
  }

  #handleRelayMessage = (event: Event): void => {
    const message = event as MessageEvent<unknown>;
    if (this.#state === CONNECTING) {
      const reply =
        typeof message.data === "string"
          ? decodeRelayReply(message.data)
          : null;
      if (reply === null || "error" in reply) {
        this.#failHandshake();
        return;
      }
      this.#protocol = reply.protocol;
      this.#extensions = reply.extensions;
      this.#state = OPEN;
      this.dispatchEvent(new Event("open"));
      return;
    }
    if (this.#state === OPEN) {
      // https://websockets.spec.whatwg.org/#receiving-a-message
      this.dispatchEvent(new MessageEvent("message", { data: message.data }));
    }
  };

  #handleRelayClose = (event: Event): void => {
    const close = event as CloseEvent;
    if (this.#state === CONNECTING) {
      this.#failHandshake();
      return;
    }
    if (this.#state === CLOSED) return;
    this.#fireClose(close.wasClean, close.code, close.reason);
  };

  #handleRelayError = (): void => {
    if (this.#state === CONNECTING) {
      this.#failHandshake();
      return;
    }
    if (this.#state === OPEN) {
      this.dispatchEvent(new Event("error"));
    }
  };

  // https://websockets.spec.whatwg.org/#feedback-from-the-protocol — HostBridge settles a failed handshake on error while readyState is CONNECTING, so error fires before the readyState turns CLOSED.
  #failHandshake(): void {
    if (this.#state !== CONNECTING) return;
    this.#relay.close();
    this.dispatchEvent(new Event("error"));
    this.#fireClose(false, 1006, "");
  }

  #fireClose(wasClean: boolean, code: number, reason: string): void {
    this.#state = CLOSED;
    // https://websockets.spec.whatwg.org/#close-handshake
    this.dispatchEvent(new CloseEvent("close", { wasClean, code, reason }));
  }
}

export interface ProxyWebSocketOptions {
  endpoint: string | URL;
}

function resolveRelayEndpoint(endpoint: string | URL): string {
  const raw = endpoint instanceof URL ? endpoint.href : endpoint;
  if (raw.length === 0) {
    throw new TypeError(
      "ProxyWebSocket.layer requires a non-empty endpoint",
    );
  }
  let url: URL | null = null;
  try {
    url = new URL(raw);
  } catch {
    if (
      typeof location !== "undefined" &&
      typeof location.origin === "string" &&
      location.origin !== "null"
    ) {
      url = new URL(raw, location.origin + location.pathname);
    }
  }
  if (url === null) {
    throw new TypeError(
      `ProxyWebSocket.layer requires an absolute endpoint outside a browser: ${raw}`,
    );
  }
  if (url.protocol === "http:") {
    url.protocol = "ws:";
  } else if (url.protocol === "https:") {
    url.protocol = "wss:";
  } else if (url.protocol !== "ws:" && url.protocol !== "wss:") {
    throw new TypeError(
      `ProxyWebSocket.layer requires an http:, https:, ws:, or wss: endpoint: ${raw}`,
    );
  }
  return url.href;
}

export class WebSocketFactory extends Context.Service<
  WebSocketFactory,
  WebSocketConnect
>()("@tinybrowser/wasm/WebSocketFactory") {
  static layer(connect: WebSocketConnect): Layer.Layer<WebSocketFactory> {
    if (typeof connect !== "function") {
      throw new TypeError("a WebSocket factory is required");
    }
    return Layer.succeed(WebSocketFactory, connect);
  }
}

export const ProxyWebSocket = {
  layer(
    options: ProxyWebSocketOptions,
  ): Layer.Layer<WebSocketFactory, never, WebSocketFactory> {
    const endpoint = resolveRelayEndpoint(options.endpoint);
    return Layer.effect(
      WebSocketFactory,
      Effect.map(WebSocketFactory, (base): WebSocketConnect => {
        return (url, handshake) =>
          new ProxyWebSocketSocket(base, endpoint, url, handshake);
      }),
    );
  },
} as const;
