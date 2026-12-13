import type {
  FetchError,
  FetchOutcome,
  FetchRequest,
  RawBrowser,
  WebsocketMessage,
  WebsocketOutcome,
  WebsocketRequest,
} from "./types.js";

export interface HostBridgeOptions {
  exchange: (request: FetchRequest) => Promise<FetchOutcome>;
  cancelExchange: (requestId: bigint) => void;
  onWake?: (owner: bigint) => void;
  onError: (error: unknown) => void;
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

export class HostBridge {
  readonly #exchange: HostBridgeOptions["exchange"];
  readonly #cancelExchange: HostBridgeOptions["cancelExchange"];
  readonly #onWake: ((owner: bigint) => void) | undefined;
  readonly #onError: (error: unknown) => void;
  readonly #owners = new Map<bigint, bigint>();
  readonly #inFlight = new Map<bigint, number>();
  // https://websockets.spec.whatwg.org/#concept-websocket-connection
  readonly #sockets = new Map<bigint, { socket: WebSocket; owner: bigint }>();
  #engine: RawBrowser | undefined;

  constructor(options: HostBridgeOptions) {
    this.#exchange = options.exchange;
    this.#cancelExchange = options.cancelExchange;
    this.#onWake = options.onWake;
    this.#onError = options.onError;
  }

  bind(engine: RawBrowser): void {
    if (this.#engine !== undefined) {
      throw new Error("HostBridge is already bound to an engine");
    }
    this.#engine = engine;
  }

  readonly startFetch = (request: FetchRequest): boolean => {
    if (this.#engine === undefined) return false;
    if (this.#owners.has(request.id)) return false;

    this.#owners.set(request.id, request.owner);
    this.#inFlight.set(
      request.owner,
      this.inFlightFor(request.owner) + 1,
    );
    void this.#run(request);
    return true;
  };

  readonly cancelFetch = (id: bigint): void => {
    const owner = this.#owners.get(id);
    if (owner === undefined) return;
    this.#owners.delete(id);
    this.#decrement(owner);
    this.#cancelExchange(id);
  };

  readonly cancelOwner = (owner: bigint): void => {
    for (const [id, exchangeOwner] of [...this.#owners]) {
      if (exchangeOwner === owner) this.cancelFetch(id);
    }
    for (const [id, entry] of [...this.#sockets]) {
      if (entry.owner === owner) this.#closeSocket(id, 1001, "");
    }
  };

  readonly cancelAll = (): void => {
    for (const id of [...this.#owners.keys()]) {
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
    return this.#owners.size;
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
      let accepted: boolean;
      try {
        accepted = engine.receiveWebsocket(request.id, message);
      } catch (error) {
        this.#onError(error);
        return;
      }
      if (accepted) this.#wake(request.owner);
    });
    // https://websockets.spec.whatwg.org/#close-handshake
    socket.addEventListener("close", (event: CloseEvent) => {
      this.#sockets.delete(request.id);
      const engine = this.#engine;
      if (engine === undefined) return;
      let accepted: boolean;
      try {
        accepted = engine.closedWebsocket(
          request.id,
          event.wasClean,
          event.code,
          event.reason,
        );
      } catch (error) {
        this.#onError(error);
        return;
      }
      if (accepted) this.#wake(request.owner);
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
    if (accepted) this.#wake(owner);
  }

  async #run(request: FetchRequest): Promise<void> {
    let outcome: FetchOutcome;
    try {
      outcome = await this.#exchange(request);
    } catch (error) {
      if (!this.#owners.has(request.id)) return;
      this.#onError(error);
      outcome = failure("connect");
    }
    this.#settle(request.id, outcome);
  }

  #settle(id: bigint, outcome: FetchOutcome): void {
    const owner = this.#owners.get(id);
    if (owner === undefined) return;
    this.#owners.delete(id);
    this.#decrement(owner);

    const engine = this.#engine;
    if (engine === undefined) {
      this.#onError(new Error("fetch settled before HostBridge.bind"));
      return;
    }

    let accepted: boolean;
    try {
      accepted = engine.completeFetch(id, outcome);
    } catch (error) {
      this.#onError(error);
      return;
    }
    if (accepted) this.#wake(owner);
  }

  #wake(owner: bigint): void {
    if (this.#onWake !== undefined) this.#onWake(owner);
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
