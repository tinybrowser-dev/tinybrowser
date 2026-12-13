import { afterEach, describe, expect, it, vi } from "vitest";

import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";

import type {
  RawBrowser,
  WebSocketConnect,
  WebSocketHandshake,
  WebSocketLike,
} from "../src/types";
import { HostBridge } from "../src/host-bridge";
import { ProxyWebSocket, WebSocketFactory } from "../src/web-socket";
import {
  decodeRelayRequest,
  encodeRelayReply,
} from "../src/web-socket-relay";

class FakeSocket extends EventTarget implements WebSocketLike {
  binaryType: BinaryType = "blob";
  readyState = 0;
  protocol = "";
  extensions = "";
  readonly sent: Array<string | ArrayBuffer | ArrayBufferView<ArrayBuffer>> = [];
  readonly closes: Array<readonly [number | undefined, string | undefined]> =
    [];

  send(data: string | ArrayBuffer | ArrayBufferView<ArrayBuffer>): void {
    this.sent.push(data);
  }

  close(code?: number, reason?: string): void {
    this.closes.push([code, reason]);
    this.readyState = 3;
  }

  open(): void {
    this.readyState = 1;
    this.dispatchEvent(new Event("open"));
  }

  message(data: string | ArrayBuffer): void {
    this.dispatchEvent(new MessageEvent("message", { data }));
  }

  receiveClose(code: number, reason: string, wasClean = true): void {
    this.readyState = 3;
    this.dispatchEvent(new CloseEvent("close", { code, reason, wasClean }));
  }
}

interface ConnectCall {
  url: string;
  handshake: WebSocketHandshake;
}

function recordingFactory(): {
  factory: WebSocketConnect;
  calls: ConnectCall[];
  socket: FakeSocket;
} {
  const calls: ConnectCall[] = [];
  const socket = new FakeSocket();
  const factory: WebSocketConnect = (url, handshake) => {
    calls.push({ url, handshake });
    return socket;
  };
  return { factory, calls, socket };
}

interface ProxyOptions {
  endpoint?: string | URL;
  url?: string;
  handshake?: WebSocketHandshake;
}

async function proxyConnect(
  factory: WebSocketConnect,
  endpoint: string | URL = "wss://relay.example/api/hop-ws",
): Promise<WebSocketConnect> {
  return Effect.runPromise(
    Effect.gen(function* () {
      return yield* WebSocketFactory;
    }).pipe(
      Effect.provide(
        ProxyWebSocket.layer({ endpoint }).pipe(
          Layer.provide(WebSocketFactory.layer(factory)),
        ),
      ),
    ),
  );
}

async function connectProxy(
  factory: WebSocketConnect,
  options: ProxyOptions = {},
): Promise<WebSocketLike> {
  const connect = await proxyConnect(factory, options.endpoint);
  return connect(options.url ?? "wss://chat.example/room", options.handshake ?? {
    protocols: [],
    origin: "https://page.example",
    cookie: undefined,
  });
}

function recordEvents(socket: WebSocketLike): string[] {
  const events: string[] = [];
  socket.addEventListener("open", () => {
    events.push("open");
  });
  socket.addEventListener("message", () => {
    events.push("message");
  });
  socket.addEventListener("close", () => {
    events.push("close");
  });
  socket.addEventListener("error", () => {
    events.push("error");
  });
  return events;
}

function recordClose(socket: WebSocketLike): CloseEvent[] {
  const events: CloseEvent[] = [];
  socket.addEventListener("close", (event) => {
    events.push(event as CloseEvent);
  });
  return events;
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("ProxyWebSocket.layer", () => {
  it("opens the relay without subprotocols and sends the engine handshake", async () => {
    const { factory, calls, socket } = recordingFactory();
    await connectProxy(factory, {
      handshake: {
        protocols: ["chat", "superchat"],
        origin: "https://page.example",
        cookie: "session=abc",
      },
    });

    expect(calls).toHaveLength(1);
    expect(calls[0]).toEqual({
      url: "wss://relay.example/api/hop-ws",
      handshake: {
        protocols: [],
        origin: "https://page.example",
        cookie: undefined,
      },
    });

    expect(socket.sent).toHaveLength(0);
    socket.open();

    expect(socket.sent).toHaveLength(1);
    const sent = socket.sent[0];
    expect(typeof sent).toBe("string");
    expect(JSON.parse(sent as string)).toEqual({
      url: "wss://chat.example/room",
      protocols: ["chat", "superchat"],
      origin: "https://page.example",
      cookie: "session=abc",
    });
    expect(decodeRelayRequest(sent as string)).toEqual({
      url: "wss://chat.example/room",
      protocols: ["chat", "superchat"],
      origin: "https://page.example",
      cookie: "session=abc",
    });
  });

  it("sends a null cookie when the handshake has none", async () => {
    const { factory, socket } = recordingFactory();
    await connectProxy(factory);
    socket.open();

    const request = decodeRelayRequest(socket.sent[0] as string);
    expect(request?.cookie).toBeNull();
  });

  it("sets protocol and extensions from the success reply and fires open", async () => {
    const { factory, socket } = recordingFactory();
    const proxy = await connectProxy(factory);
    const events = recordEvents(proxy);

    expect(proxy.readyState).toBe(0);
    socket.open();
    expect(proxy.readyState).toBe(0);
    expect(events).toEqual([]);

    socket.message(
      '{"protocol":"chat","extensions":"permessage-deflate"}',
    );

    expect(proxy.readyState).toBe(1);
    expect(proxy.protocol).toBe("chat");
    expect(proxy.extensions).toBe("permessage-deflate");
    expect(events).toEqual(["open"]);
  });

  it("settles an error reply as an error and a close with code 1006", async () => {
    const { factory, socket } = recordingFactory();
    const proxy = await connectProxy(factory);
    const events = recordEvents(proxy);
    const closes = recordClose(proxy);
    const states: number[] = [];
    proxy.addEventListener("error", () => {
      states.push(proxy.readyState);
    });

    socket.open();
    socket.message(encodeRelayReply({ error: "timeout" }));

    expect(events).toEqual(["error", "close"]);
    expect(states).toEqual([0]);
    expect(proxy.readyState).toBe(3);
    expect(closes[0]?.code).toBe(1006);
    expect(closes[0]?.wasClean).toBe(false);
  });

  it("settles a relay close before the reply as a failed handshake", async () => {
    const { factory, socket } = recordingFactory();
    const proxy = await connectProxy(factory);
    const events = recordEvents(proxy);
    const closes = recordClose(proxy);

    socket.open();
    socket.receiveClose(1006, "", false);

    expect(events).toEqual(["error", "close"]);
    expect(proxy.readyState).toBe(3);
    expect(closes[0]?.code).toBe(1006);
    expect(closes[0]?.wasClean).toBe(false);
  });

  it("passes text and binary messages through after open", async () => {
    const { factory, socket } = recordingFactory();
    const proxy = await connectProxy(factory);
    const messages: Array<string | ArrayBuffer> = [];
    proxy.addEventListener("message", (event) => {
      messages.push((event as MessageEvent).data as string | ArrayBuffer);
    });

    socket.open();
    socket.message(encodeRelayReply({ protocol: "", extensions: "" }));
    socket.message("hello");

    const binary = new Uint8Array([1, 2, 3]).buffer;
    socket.message(binary);

    expect(messages).toHaveLength(2);
    expect(messages[0]).toBe("hello");
    expect(messages[1]).toBe(binary);
  });

  it("mirrors a close with its code and reason", async () => {
    const { factory, socket } = recordingFactory();
    const proxy = await connectProxy(factory);
    const closes = recordClose(proxy);

    socket.open();
    socket.message(encodeRelayReply({ protocol: "", extensions: "" }));

    proxy.close(1000, "done");
    expect(proxy.readyState).toBe(2);
    expect(socket.closes).toEqual([[1000, "done"]]);

    socket.receiveClose(1000, "done");
    expect(proxy.readyState).toBe(3);
    expect(closes).toHaveLength(1);
    expect(closes[0]?.code).toBe(1000);
    expect(closes[0]?.reason).toBe("done");
    expect(closes[0]?.wasClean).toBe(true);
  });

  it("closes the relay with no code for a reserved close code", async () => {
    const { factory, socket } = recordingFactory();
    const proxy = await connectProxy(factory);

    socket.open();
    socket.message(encodeRelayReply({ protocol: "", extensions: "" }));

    proxy.close(1001, "going away");
    expect(socket.closes).toEqual([[undefined, undefined]]);
  });

  it("throws InvalidStateError when sending before open", async () => {
    const { factory } = recordingFactory();
    const proxy = await connectProxy(factory);

    let thrown: unknown;
    try {
      proxy.send("early");
    } catch (error) {
      thrown = error;
    }
    expect(thrown).toBeInstanceOf(DOMException);
    expect((thrown as DOMException).name).toBe("InvalidStateError");
  });

  it("settles the engine handshake as connect when the relay refuses", async () => {
    const { factory, socket } = recordingFactory();
    const connect = await proxyConnect(factory);
    const outcomes: unknown[] = [];
    const bridge = new HostBridge({
      exchange: () => Promise.reject(new Error("unexpected fetch")),
      cancelExchange: () => {},
      webSocket: connect,
      readFiles: () => Promise.reject(new Error("the relay test reads no files")),
      readExtension: () =>
        Promise.reject(new Error("the relay test reads no extensions")),
      onLoopWake: () => {},
      onError: (error) => {
        throw error;
      },
    });
    bridge.bind({
      completeWebsocket: (_id: bigint, outcome: unknown) => {
        outcomes.push(outcome);
        return true;
      },
      closedWebsocket: () => false,
    } as unknown as RawBrowser);

    expect(
      bridge.startWebsocket({
        id: 1n,
        owner: 7n,
        url: "wss://chat.example/room",
        origin: "https://page.example",
        protocols: [],
      }),
    ).toBe(true);

    socket.open();
    socket.message(encodeRelayReply({ error: "connect" }));

    expect(outcomes).toEqual([{ tag: "err", val: "connect" }]);
  });

  it("maps http and https endpoints to ws and wss and accepts ws and wss", async () => {
    const cases: Array<[string | URL, string]> = [
      ["https://relay.example/api/hop-ws", "wss://relay.example/api/hop-ws"],
      ["http://relay.example/api/hop-ws", "ws://relay.example/api/hop-ws"],
      ["wss://relay.example/api/hop-ws", "wss://relay.example/api/hop-ws"],
      ["ws://relay.example/api/hop-ws", "ws://relay.example/api/hop-ws"],
      [new URL("https://relay.example/api/hop-ws"), "wss://relay.example/api/hop-ws"],
    ];
    for (const [endpoint, expected] of cases) {
      const { factory, calls } = recordingFactory();
      await connectProxy(factory, { endpoint });
      expect(calls[0]?.url).toBe(expected);
    }
  });

  it("resolves a relative endpoint against the page location", async () => {
    vi.stubGlobal("location", {
      origin: "https://page.example",
      pathname: "/demo/",
    });
    const { factory, calls } = recordingFactory();
    await connectProxy(factory, { endpoint: "/api/hop-ws" });
    expect(calls[0]?.url).toBe("wss://page.example/api/hop-ws");
  });

  it("rejects an empty endpoint", () => {
    expect(() => ProxyWebSocket.layer({ endpoint: "" })).toThrowError(
      /ProxyWebSocket\.layer/,
    );
  });

  it("rejects a non-WebSocket endpoint scheme", () => {
    expect(() =>
      ProxyWebSocket.layer({ endpoint: "ftp://relay.example/api/hop-ws" }),
    ).toThrowError(/ProxyWebSocket\.layer/);
  });

  it("rejects a relative endpoint outside a browser", () => {
    expect(() => ProxyWebSocket.layer({ endpoint: "/api/hop-ws" })).toThrowError(
      /ProxyWebSocket\.layer/,
    );
  });
});
