import { decodeHopFrame, encodeBase64 } from "./hop-wire.js";
import type {
  FetchError,
  FetchHeader,
  FetchOutcome,
  FetchRequest,
  FetchResponse,
  RawBrowser,
  WebsocketMessage,
  WebsocketOutcome,
  WebsocketRequest,
} from "./types.js";

export type FetchLike = (input: string, init?: RequestInit) => Promise<Response>;

export interface Transport {
  exchange(request: FetchRequest, signal: AbortSignal): Promise<FetchOutcome>;
}

export interface HopInfo {
  request: FetchRequest;
  startedAtMs: number;
}

export interface HopSettledInfo {
  request: FetchRequest;
  outcome: FetchOutcome;
  durationMs: number;
}

export interface FetchTransportOptions {
  fetch: FetchLike;
  maxBodyBytes?: number;
  stripCloudflareHeaders?: boolean;
  extraRequestHeadersToStrip?: readonly string[];
  onHopStart?: (info: HopInfo) => void;
  onHopSettled?: (info: HopSettledInfo) => void;
  validateUrl?: (url: URL) => boolean | void;
}

export interface ProxyTransportOptions {
  endpoint: string | URL;
  fetch: FetchLike;
  headers?: Record<string, string>;
  maxBodyBytes?: number;
  onHopStart?: (info: HopInfo) => void;
  onHopSettled?: (info: HopSettledInfo) => void;
  validateUrl?: (url: URL) => boolean | void;
}

export interface HostBridgeOptions {
  transport: Transport;
  onWake?: (owner: bigint) => void;
  onError?: (error: unknown) => void;
}

interface Deadline {
  signal: AbortSignal;
  timedOut(): boolean;
  dispose(): void;
}

interface Exchange {
  owner: bigint;
  controller: AbortController;
}

const STRIPPED_REQUEST_HEADERS = new Set([
  "host",
  "connection",
  "content-length",
  "transfer-encoding",
  "keep-alive",
  "upgrade",
]);

const MAX_TIMER_DELAY_MS = 2_147_483_647;

// https://websockets.spec.whatwg.org/#websocket-opening-handshake — the DOM constructor has no handshake options, while Bun's has them
interface HandshakeWebSocketConstructor {
  new (
    url: string,
    options: { headers: Record<string, string>; protocols: string[] },
  ): WebSocket;
}

const BunWebSocket = WebSocket as unknown as HandshakeWebSocketConstructor;
const FETCH_ERRORS: ReadonlySet<string> = new Set([
  "dns",
  "connect",
  "tls",
  "timeout",
  "limit",
  "queue-full",
  "cancelled",
]);

function nowMs(): number {
  return typeof performance === "undefined" ? Date.now() : performance.now();
}

function startDeadline(
  timeoutMs: bigint | undefined,
  parent: AbortSignal,
): Deadline {
  const controller = new AbortController();
  let timedOut = false;
  let timer: ReturnType<typeof setTimeout> | undefined;

  if (timeoutMs !== undefined) {
    const milliseconds = Number(timeoutMs);
    if (!Number.isFinite(milliseconds) || milliseconds <= 0) {
      timedOut = true;
      controller.abort();
    } else if (milliseconds <= MAX_TIMER_DELAY_MS) {
      timer = setTimeout(() => {
        timedOut = true;
        controller.abort();
      }, milliseconds);
    }
  }

  const onAbort = (): void => {
    controller.abort();
  };
  if (parent.aborted) {
    controller.abort();
  } else {
    parent.addEventListener("abort", onAbort, { once: true });
  }

  return {
    signal: controller.signal,
    timedOut: () => timedOut,
    dispose: () => {
      if (timer !== undefined) clearTimeout(timer);
      parent.removeEventListener("abort", onAbort);
    },
  };
}

function bodyLimit(
  requestLimit: bigint,
  optionLimit: number | undefined,
): number {
  const requestValue =
    requestLimit > BigInt(Number.MAX_SAFE_INTEGER)
      ? Number.POSITIVE_INFINITY
      : Number(requestLimit);
  return optionLimit === undefined
    ? requestValue
    : Math.min(requestValue, optionLimit);
}

function shouldStripHeader(
  name: string,
  extraHeaders: ReadonlySet<string>,
  stripCloudflareHeaders: boolean,
): boolean {
  const lower = name.toLowerCase();
  if (STRIPPED_REQUEST_HEADERS.has(lower)) return true;
  if (stripCloudflareHeaders && lower.startsWith("cf-")) return true;
  return extraHeaders.has(lower);
}

function responseIsHttp2(response: Response): boolean {
  const version: unknown = Reflect.get(response, "httpVersion");
  return typeof version === "string" && version.startsWith("2");
}

async function readBoundedBody(
  response: Response,
  limit: number,
): Promise<Uint8Array | null> {
  if (response.body === null) return new Uint8Array(0);
  const reader = response.body.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      if (value === undefined) continue;
      total += value.byteLength;
      if (total > limit) {
        await reader.cancel().catch(() => undefined);
        return null;
      }
      chunks.push(value);
    }
  } finally {
    reader.releaseLock();
  }

  const body = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    body.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return body;
}

function errorText(error: unknown): string {
  if (error instanceof Error) {
    const code: unknown = Reflect.get(error, "code");
    const cause = error.cause === undefined ? "" : errorText(error.cause);
    return `${error.name} ${error.message} ${String(code ?? "")} ${cause}`;
  }
  return String(error);
}

function classifyError(error: unknown): FetchError {
  const text = errorText(error).toLowerCase();
  if (
    text.includes("abort") &&
    !text.includes("timeout")
  ) {
    return "cancelled";
  }
  if (text.includes("timeout") || text.includes("timed out")) return "timeout";
  if (
    text.includes("dns") ||
    text.includes("enotfound") ||
    text.includes("eai_again") ||
    text.includes("getaddrinfo") ||
    text.includes("name resolution") ||
    text.includes("resolve")
  ) {
    return "dns";
  }
  if (
    text.includes("tls") ||
    text.includes("ssl") ||
    text.includes("certificate") ||
    text.includes("cert_") ||
    text.includes("handshake") ||
    text.includes("self signed") ||
    text.includes("unable to verify")
  ) {
    return "tls";
  }
  return "connect";
}

function classifyFetchFailure(
  error: unknown,
  timedOut: boolean,
  cancelled: boolean,
): FetchError {
  if (timedOut) return "timeout";
  if (cancelled) return "cancelled";
  return classifyError(error);
}

function isReplayableRequest(request: FetchRequest): boolean {
  if (request.body !== undefined) return false;
  const method = request.method.toUpperCase();
  return (
    method === "GET" ||
    method === "HEAD" ||
    method === "OPTIONS" ||
    method === "TRACE"
  );
}

function isStaleConnectionError(error: unknown): boolean {
  const text = errorText(error).toLowerCase();
  return text.includes("und_err_socket") || text.includes("other side closed");
}

async function fetchWithStaleConnectionRetry(
  fetchImpl: FetchLike,
  url: string,
  init: RequestInit,
  request: FetchRequest,
): Promise<Response> {
  try {
    return await fetchImpl(url, init);
  } catch (error) {
    if (!isReplayableRequest(request) || !isStaleConnectionError(error)) {
      throw error;
    }
    return await fetchImpl(url, init);
  }
}

function failure(error: FetchError): FetchOutcome {
  return { tag: "err", val: error };
}

function parseHttpUrl(value: string): URL | null {
  let url: URL;
  try {
    url = new URL(value);
  } catch {
    return null;
  }
  return url.protocol === "http:" || url.protocol === "https:" ? url : null;
}

function responseHeaders(
  response: Response,
): FetchHeader[] {
  const headers: FetchHeader[] = [];
  const canReadSetCookie =
    typeof response.headers.getSetCookie === "function";
  for (const [name, value] of response.headers) {
    const lower = name.toLowerCase();
    if (lower === "content-encoding" || lower === "content-length") continue;
    if (lower === "set-cookie" && canReadSetCookie) continue;
    headers.push({ name, value });
  }
  if (canReadSetCookie) {
    for (const value of response.headers.getSetCookie()) {
      headers.push({ name: "set-cookie", value });
    }
  }
  return headers;
}

function isFetchError(value: string): value is FetchError {
  return FETCH_ERRORS.has(value);
}

function normalizeMaxBodyBytes(
  value: number | undefined,
  factory: string,
): number | undefined {
  if (value === undefined) return undefined;
  if (!Number.isSafeInteger(value) || value < 0) {
    throw new RangeError(`${factory} maxBodyBytes must be a safe integer >= 0`);
  }
  return value;
}

async function observeExchange(
  request: FetchRequest,
  hooks: Pick<
    FetchTransportOptions,
    "onHopStart" | "onHopSettled"
  >,
  run: () => Promise<FetchOutcome>,
): Promise<FetchOutcome> {
  const startedAtMs = nowMs();
  if (hooks.onHopStart !== undefined) {
    hooks.onHopStart({ request, startedAtMs });
  }
  const outcome = await run();
  if (hooks.onHopSettled !== undefined) {
    hooks.onHopSettled({
      request,
      outcome,
      durationMs: nowMs() - startedAtMs,
    });
  }
  return outcome;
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
  const extraHeaders = new Set(
    (options.extraRequestHeadersToStrip ?? []).map((header) =>
      header.toLowerCase(),
    ),
  );
  const stripCloudflareHeaders = options.stripCloudflareHeaders === true;

  return {
    exchange: (request, signal) =>
      observeExchange(request, options, async () => {
        const url = parseHttpUrl(request.url);
        if (url === null) return failure("connect");
        if (options.validateUrl !== undefined) {
          try {
            if (options.validateUrl(url) === false) return failure("connect");
          } catch {
            return failure("connect");
          }
        }

        const deadline = startDeadline(request.timeoutMs, signal);
        try {
          const headers = new Headers();
          for (const header of request.headers) {
            if (
              shouldStripHeader(
                header.name,
                extraHeaders,
                stripCloudflareHeaders,
              )
            ) {
              continue;
            }
            try {
              headers.append(header.name, header.value);
            } catch {
              return failure("connect");
            }
          }

          const init: RequestInit = {
            method: request.method,
            headers,
            redirect: "manual",
            cache: "no-store",
            signal: deadline.signal,
          };
          if (request.body !== undefined) {
            init.body = request.body.slice();
          }

          const response = await fetchWithStaleConnectionRetry(
            options.fetch,
            url.href,
            init,
            request,
          );
          const body = await readBoundedBody(
            response,
            bodyLimit(request.maxBodyBytes, maxBodyBytes),
          );
          if (body === null) return failure("limit");

          return {
            tag: "ok",
            val: {
              status: response.status,
              http2: responseIsHttp2(response),
              headers: responseHeaders(response),
              body,
            },
          };
        } catch (error) {
          return failure(
            classifyFetchFailure(
              error,
              deadline.timedOut(),
              signal.aborted,
            ),
          );
        } finally {
          deadline.dispose();
        }
      }),
  };
}

export function createProxyTransport(
  options: ProxyTransportOptions,
): Transport {
  if (typeof options.fetch !== "function") {
    throw new TypeError("createProxyTransport requires options.fetch");
  }
  const endpoint =
    options.endpoint instanceof URL
      ? options.endpoint.href
      : options.endpoint;
  if (endpoint.length === 0) {
    throw new TypeError("createProxyTransport requires a non-empty endpoint");
  }
  const maxBodyBytes = normalizeMaxBodyBytes(
    options.maxBodyBytes,
    "createProxyTransport",
  );

  return {
    exchange: (request, signal) =>
      observeExchange(request, options, async () => {
        const url = parseHttpUrl(request.url);
        if (url === null) return failure("connect");
        if (options.validateUrl !== undefined) {
          try {
            if (options.validateUrl(url) === false) return failure("connect");
          } catch {
            return failure("connect");
          }
        }

        const deadline = startDeadline(request.timeoutMs, signal);
        try {
          const headers = new Headers({ "content-type": "application/json" });
          if (options.headers !== undefined) {
            for (const [name, value] of Object.entries(options.headers)) {
              headers.set(name, value);
            }
          }

          const response = await options.fetch(endpoint, {
            method: "POST",
            headers,
            body: JSON.stringify({
              method: request.method,
              url: request.url,
              headers: request.headers.map(({ name, value }) => [name, value]),
              body:
                request.body === undefined
                  ? null
                  : encodeBase64(request.body),
              timeoutMs:
                request.timeoutMs === undefined
                  ? null
                  : Number(request.timeoutMs),
              maxBodyBytes: Number(request.maxBodyBytes),
            }),
            redirect: "manual",
            cache: "no-store",
            signal: deadline.signal,
          });

          if (!response.ok) return failure("connect");
          const contentType = response.headers.get("content-type") ?? "";
          if (!contentType.toLowerCase().startsWith("application/octet-stream")) {
            return failure("connect");
          }

          const frame = decodeHopFrame(
            new Uint8Array(await response.arrayBuffer()),
          );
          if (frame === null) return failure("connect");
          if ("error" in frame.metadata) {
            return failure(
              isFetchError(frame.metadata.error)
                ? frame.metadata.error
                : "connect",
            );
          }
          if (
            frame.body.byteLength >
            bodyLimit(request.maxBodyBytes, maxBodyBytes)
          ) {
            return failure("limit");
          }

          return {
            tag: "ok",
            val: {
              status: frame.metadata.status,
              http2: frame.metadata.http2,
              headers: frame.metadata.headers.map(([name, value]) => ({
                name,
                value,
              })),
              body: frame.body,
            } satisfies FetchResponse,
          };
        } catch {
          if (deadline.timedOut()) return failure("timeout");
          if (signal.aborted) return failure("cancelled");
          return failure("connect");
        } finally {
          deadline.dispose();
        }
      }),
  };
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
