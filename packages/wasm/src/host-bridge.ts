import type {
  ExtensionReadOutcome,
  FetchError,
  FetchOutcome,
  FetchRequest,
  FileReadOutcome,
  RawBrowser,
  WebSocketConnect,
  WebSocketLike,
  WebsocketMessage,
  WebsocketOutcome,
  WebsocketRequest,
} from "./types.js";

export interface HostBridgeOptions {
  exchange: (request: FetchRequest) => Promise<FetchOutcome>;
  cancelExchange: (requestId: bigint) => void;
  webSocket: WebSocketConnect;
  readFiles: (id: bigint, paths: readonly string[]) => Promise<FileReadOutcome>;
  readExtension: (
    id: bigint,
    path: string,
  ) => Promise<ExtensionReadOutcome>;
  onLoopWake: () => void;
  onWake?: (owner: bigint) => void;
  onError: (error: unknown) => void;
}

function failure(error: FetchError): FetchOutcome {
  return { tag: "err", val: error };
}

export class HostBridge {
  readonly #exchange: HostBridgeOptions["exchange"];
  readonly #cancelExchange: HostBridgeOptions["cancelExchange"];
  readonly #webSocket: HostBridgeOptions["webSocket"];
  readonly #readFiles: HostBridgeOptions["readFiles"];
  readonly #readExtension: HostBridgeOptions["readExtension"];
  readonly #onLoopWake: HostBridgeOptions["onLoopWake"];
  readonly #onWake: ((owner: bigint) => void) | undefined;
  readonly #onError: (error: unknown) => void;
  readonly #owners = new Map<bigint, bigint>();
  readonly #inFlight = new Map<bigint, number>();
  // https://websockets.spec.whatwg.org/#concept-websocket-connection
  readonly #sockets = new Map<
    bigint,
    { socket: WebSocketLike; owner: bigint }
  >();
  readonly #fileReads = new Set<bigint>();
  #engine: RawBrowser | undefined;

  constructor(options: HostBridgeOptions) {
    this.#exchange = options.exchange;
    this.#cancelExchange = options.cancelExchange;
    this.#webSocket = options.webSocket;
    this.#readFiles = options.readFiles;
    this.#readExtension = options.readExtension;
    this.#onLoopWake = options.onLoopWake;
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
    let socket: WebSocketLike;
    try {
      // https://websockets.spec.whatwg.org/#websocket-opening-handshake
      socket = this.#webSocket(request.url, {
        protocols: request.protocols,
        origin: request.origin,
        cookie: request.cookie,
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
    socket.addEventListener("message", (event) => {
      const engine = this.#engine;
      if (engine === undefined) return;
      const data: unknown = (event as MessageEvent<unknown>).data;
      const message: WebsocketMessage =
        typeof data === "string"
          ? { tag: "text", val: data }
          : { tag: "binary", val: new Uint8Array(data as ArrayBuffer) };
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
    socket.addEventListener("close", (event) => {
      const close = event as CloseEvent;
      this.#sockets.delete(request.id);
      const engine = this.#engine;
      if (engine === undefined) return;
      let accepted: boolean;
      try {
        accepted = engine.closedWebsocket(
          request.id,
          close.wasClean,
          close.code,
          close.reason,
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

  // https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-setFileInputFiles
  readonly readFiles = (id: bigint, paths: string[]): boolean => {
    if (this.#engine === undefined) return false;
    if (this.#fileReads.has(id)) return false;
    this.#fileReads.add(id);
    this.#readFiles(id, paths).then(
      (outcome) => {
        this.#settleFiles(id, outcome);
      },
      (error: unknown) => {
        this.#fileReads.delete(id);
        this.#onError(error);
      },
    );
    return true;
  };

  // https://w3c.github.io/webdriver-bidi/#command-webExtension-install
  readonly readExtensionDirectory = (id: bigint, path: string): boolean => {
    if (this.#engine === undefined) return false;
    if (this.#fileReads.has(id)) return false;
    this.#fileReads.add(id);
    this.#readExtension(id, path).then(
      (outcome) => {
        this.#settleExtension(id, outcome);
      },
      (error: unknown) => {
        this.#fileReads.delete(id);
        this.#onError(error);
      },
    );
    return true;
  };

  #closeSocket(id: bigint, code: number, reason: string): void {
    const entry = this.#sockets.get(id);
    if (entry === undefined) return;
    if (entry.socket.readyState === WebSocket.CONNECTING) {
      entry.socket.close();
    } else if (entry.socket.readyState === WebSocket.OPEN) {
      // https://websockets.spec.whatwg.org/#dom-websocket-close — step 1 rejects any code other than 1000 or 3000-4999; 1001 is reserved for the user agent (https://websockets.spec.whatwg.org/#make-disappear).
      if (code === 1000 || (code >= 3000 && code <= 4999)) {
        entry.socket.close(code, reason);
      } else {
        entry.socket.close();
      }
    }
  }

  #settleFiles(id: bigint, outcome: FileReadOutcome): void {
    this.#fileReads.delete(id);
    const engine = this.#engine;
    if (engine === undefined) {
      this.#onError(new Error("file read settled before HostBridge.bind"));
      return;
    }
    let accepted: boolean;
    try {
      accepted = engine.completeFileRead(id, outcome);
    } catch (error) {
      this.#onError(error);
      return;
    }
    if (accepted) this.#onLoopWake();
  }

  #settleExtension(id: bigint, outcome: ExtensionReadOutcome): void {
    this.#fileReads.delete(id);
    const engine = this.#engine;
    if (engine === undefined) {
      this.#onError(new Error("extension read settled before HostBridge.bind"));
      return;
    }
    let accepted: boolean;
    try {
      accepted = engine.completeExtensionRead(id, outcome);
    } catch (error) {
      this.#onError(error);
      return;
    }
    if (accepted) this.#onLoopWake();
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
    this.#onLoopWake();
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
