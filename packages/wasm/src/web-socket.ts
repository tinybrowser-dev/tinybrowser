import * as Context from "effect/Context";
import * as Layer from "effect/Layer";

import type { WebSocketConnect } from "./types.js";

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
