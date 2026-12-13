import * as ByteSize from "effect/ByteSize";
import * as Context from "effect/Context";
import * as Duration from "effect/Duration";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Option from "effect/Option";
import * as Stream from "effect/Stream";
import * as HttpClient from "effect/http/HttpClient";
import * as HttpClientError from "effect/http/HttpClientError";
import * as HttpClientRequest from "effect/http/HttpClientRequest";
import * as HttpClientResponse from "effect/http/HttpClientResponse";
import * as Cookies from "effect/http/Cookies";
import * as FetchHttpClient from "effect/http/FetchHttpClient";
import type { HttpMethod } from "effect/http/HttpMethod";
import * as HttpBody from "effect/http/HttpBody";

import {
  bodyLimit,
  classifyError,
  isFetchError,
  isReplayableRequest,
  isStaleConnectionError,
  nowMs,
  normalizeMaxBodyBytes,
  parseHttpUrl,
  shouldStripHeader,
} from "./fetch-mapping.js";
import { decodeHopFrame, encodeBase64 } from "./hop-wire.js";
import type {
  FetchError,
  FetchHeader,
  FetchOutcome,
  FetchRequest,
  FetchResponse,
} from "./types.js";

export interface HopInfo {
  request: FetchRequest;
  startedAtMs: number;
}

export interface HopSettledInfo {
  request: FetchRequest;
  outcome: FetchOutcome;
  durationMs: number;
}

export interface NetworkOptions {
  maxBodyBytes?: number;
  stripCloudflareHeaders?: boolean;
  extraRequestHeadersToStrip?: readonly string[];
  onHopStart?: (info: HopInfo) => void;
  onHopSettled?: (info: HopSettledInfo) => void;
  validateUrl?: (url: URL) => boolean | void;
}

export type FetchLike = (
  input: string | URL,
  init?: RequestInit,
) => Promise<Response>;

export interface NetworkService {
  readonly exchange: (
    request: FetchRequest,
    signal: AbortSignal,
  ) => Effect.Effect<FetchOutcome>;
}

export interface RequestMetadata {
  readonly timeoutMs: bigint | undefined;
  readonly maxBodyBytes: bigint;
}

const requestMetadata = new WeakMap<
  HttpClientRequest.HttpClientRequest,
  RequestMetadata
>();

const HTTP2_MARK = Symbol.for("tinybrowser/network/http2");

function failure(error: FetchError): FetchOutcome {
  return { tag: "err", val: error };
}

class ProxyFetchFailure extends Error {
  readonly error: FetchError;

  constructor(error: FetchError, cause: unknown) {
    super("tinybrowser network proxy failed", { cause });
    this.name = "ProxyFetchFailure";
    this.error = error;
  }
}

function metadataFor(request: FetchRequest): RequestMetadata {
  return {
    timeoutMs: request.timeoutMs,
    maxBodyBytes: request.maxBodyBytes,
  };
}

export function buildHttpRequest(
  request: FetchRequest,
  extraHeaders: ReadonlySet<string>,
  stripCloudflareHeaders: boolean,
): HttpClientRequest.HttpClientRequest | null {
  const url = parseHttpUrl(request.url);
  if (url === null) return null;

  const headers: Array<readonly [string, string]> = [];
  for (const header of request.headers) {
    if (shouldStripHeader(header.name, extraHeaders, stripCloudflareHeaders)) {
      continue;
    }
    headers.push([header.name, header.value]);
  }

  const base = HttpClientRequest.modify(HttpClientRequest.empty, {
    method: request.method as HttpMethod,
    url,
    ...(request.body === undefined
      ? {}
      : { body: HttpBody.raw(request.body.slice()) }),
  });
  const built = HttpClientRequest.setHeaders(base, headers);
  requestMetadata.set(built, metadataFor(request));
  return built;
}

export function requestMetadataOf(
  request: HttpClientRequest.HttpClientRequest,
): RequestMetadata | undefined {
  return requestMetadata.get(request);
}

function responseHttp2(
  response: HttpClientResponse.HttpClientResponse,
): boolean {
  const marked: unknown = Reflect.get(response, HTTP2_MARK);
  if (typeof marked === "boolean") return marked;
  const web = HttpClientResponse.toWeb(response);
  if (Option.isSome(web)) {
    const version: unknown = Reflect.get(web.value, "httpVersion");
    return typeof version === "string" && version.startsWith("2");
  }
  return false;
}

function responseHeaders(
  response: HttpClientResponse.HttpClientResponse,
): FetchHeader[] {
  const headers: FetchHeader[] = [];
  const web = HttpClientResponse.toWeb(response);
  if (Option.isSome(web)) {
    const canReadSetCookie =
      typeof web.value.headers.getSetCookie === "function";
    for (const [name, value] of web.value.headers) {
      const lower = name.toLowerCase();
      if (lower === "content-encoding" || lower === "content-length") continue;
      if (lower === "set-cookie" && canReadSetCookie) continue;
      headers.push({ name, value });
    }
    if (canReadSetCookie) {
      for (const value of web.value.headers.getSetCookie()) {
        headers.push({ name: "set-cookie", value });
      }
    }
    return headers;
  }

  for (const [name, value] of Object.entries(response.headers)) {
    const lower = name.toLowerCase();
    if (lower === "content-encoding" || lower === "content-length") continue;
    headers.push({ name, value });
  }
  for (const value of Cookies.toSetCookieHeaders(response.cookies)) {
    headers.push({ name: "set-cookie", value });
  }
  return headers;
}

class BodyLimitExceeded extends Error {
  constructor() {
    super("response body exceeds the byte limit");
    this.name = "BodyLimitExceeded";
  }
}

function readBoundedBody(
  response: HttpClientResponse.HttpClientResponse,
  limit: number,
): Effect.Effect<Uint8Array | null, HttpClientError.HttpClientError> {
  const source: Stream.Stream<
    Uint8Array,
    HttpClientError.HttpClientError | BodyLimitExceeded
  > = response.stream;
  const bounded =
    limit === Number.POSITIVE_INFINITY
      ? source
      : source.pipe(
          Stream.limitBytes(ByteSize.bytes(limit), () =>
            Stream.fail(new BodyLimitExceeded()),
          ),
        );
  const concat: Effect.Effect<
    Uint8Array,
    HttpClientError.HttpClientError | BodyLimitExceeded
  > = bounded.pipe(Stream.mkUint8Array);
  const withinLimit: Effect.Effect<
    Uint8Array | null,
    HttpClientError.HttpClientError
  > = concat.pipe(
    Effect.catchIf(
      (error): error is BodyLimitExceeded => error instanceof BodyLimitExceeded,
      () => Effect.succeed(null),
    ),
  );
  return withinLimit.pipe(
    Effect.catchIf(
      (error): error is HttpClientError.HttpClientError =>
        error.reason._tag === "EmptyBodyError",
      () => Effect.succeed(new Uint8Array(0)),
    ),
  );
}

function classifyFailure(error: unknown): FetchError {
  if (!HttpClientError.isHttpClientError(error)) return classifyError(error);
  switch (error.reason._tag) {
    case "TransportError":
      return error.reason.cause instanceof ProxyFetchFailure
        ? error.reason.cause.error
        : classifyError(error.reason.cause);
    case "DecodeError":
      return classifyError(error.reason.cause);
    default:
      return "connect";
  }
}

export function expiration(
  timeoutMs: bigint | undefined,
): Option.Option<Duration.Duration> {
  if (timeoutMs === undefined) return Option.none();
  const milliseconds = Number(timeoutMs);
  if (!Number.isFinite(milliseconds) || milliseconds <= 0) {
    return Option.some(Duration.zero);
  }
  return Option.some(Duration.millis(milliseconds));
}

function abortFailure(signal: AbortSignal): Effect.Effect<FetchOutcome> {
  return Effect.callback<FetchOutcome>((resume) => {
    if (signal.aborted) {
      resume(Effect.succeed(failure("cancelled")));
      return;
    }
    const onAbort = (): void => {
      resume(Effect.succeed(failure("cancelled")));
    };
    signal.addEventListener("abort", onAbort, { once: true });
    return Effect.sync(() => {
      signal.removeEventListener("abort", onAbort);
    });
  });
}

function withoutTracerPropagation(
  client: HttpClient.HttpClient,
): HttpClient.HttpClient {
  return HttpClient.transform(client, (response) =>
    Effect.provideService(response, HttpClient.TracerPropagationEnabled, false),
  );
}

function execute(
  client: HttpClient.HttpClient,
  request: FetchRequest,
  built: HttpClientRequest.HttpClientRequest,
  maxBodyBytes: number | undefined,
  signal: AbortSignal,
): Effect.Effect<FetchOutcome> {
  const send = (
    isReplayableRequest(request)
      ? HttpClient.retry(client, {
          times: 1,
          while: (error) =>
            error.reason._tag === "TransportError" &&
            isStaleConnectionError(error.reason.cause),
        })
      : client
  ).execute(built);

  const exchange = Effect.gen(function* () {
    const response = yield* send;
    const body = yield* readBoundedBody(
      response,
      bodyLimit(request.maxBodyBytes, maxBodyBytes),
    );
    if (body === null) return failure("limit");
    return {
      tag: "ok",
      val: {
        status: response.status,
        http2: responseHttp2(response),
        headers: responseHeaders(response),
        body,
      },
    } satisfies FetchOutcome;
  }).pipe(
    Effect.orElseSucceed((error) => failure(classifyFailure(error))),
  );

  const limit = expiration(request.timeoutMs);
  const timed = Option.isNone(limit)
    ? exchange
    : Effect.timeoutOption(exchange, limit.value).pipe(
        Effect.map((outcome) =>
          Option.isNone(outcome) ? failure("timeout") : outcome.value,
        ),
      );

  return Effect.raceFirst(timed, abortFailure(signal));
}

function observe(
  options: NetworkOptions,
  request: FetchRequest,
  run: () => Effect.Effect<FetchOutcome>,
): Effect.Effect<FetchOutcome> {
  return Effect.suspend(() => {
    const startedAtMs = nowMs();
    options.onHopStart?.({ request, startedAtMs });
    return run().pipe(
      Effect.map((outcome) => {
        options.onHopSettled?.({
          request,
          outcome,
          durationMs: nowMs() - startedAtMs,
        });
        return outcome;
      }),
    );
  });
}

export function makeNetwork(
  client: HttpClient.HttpClient,
  options: NetworkOptions = {},
): NetworkService {
  const maxBodyBytes = normalizeMaxBodyBytes(
    options.maxBodyBytes,
    "Network.layer",
  );
  const extraHeaders = new Set(
    (options.extraRequestHeadersToStrip ?? []).map((header) =>
      header.toLowerCase(),
    ),
  );
  const stripCloudflareHeaders = options.stripCloudflareHeaders === true;
  const http = withoutTracerPropagation(client);

  const exchange = (
    request: FetchRequest,
    signal: AbortSignal,
  ): Effect.Effect<FetchOutcome> =>
    observe(options, request, () => {
      const built = buildHttpRequest(
        request,
        extraHeaders,
        stripCloudflareHeaders,
      );
      if (built === null) return Effect.succeed(failure("connect"));
      if (options.validateUrl !== undefined) {
        const url = parseHttpUrl(request.url);
        if (url === null) return Effect.succeed(failure("connect"));
        try {
          if (options.validateUrl(url) === false) {
            return Effect.succeed(failure("connect"));
          }
        } catch {
          return Effect.succeed(failure("connect"));
        }
      }
      return execute(http, request, built, maxBodyBytes, signal);
    });

  return { exchange };
}

export class Network extends Context.Service<Network, NetworkService>()(
  "@tinybrowser/wasm/Network",
) {
  static layer(
    options: NetworkOptions = {},
  ): Layer.Layer<Network, never, HttpClient.HttpClient> {
    return Layer.effect(
      Network,
      Effect.map(HttpClient.HttpClient, (client) =>
        makeNetwork(client, options),
      ),
    );
  }
}

export interface ProxyHttpClientOptions {
  endpoint: string | URL;
  headers?: Readonly<Record<string, string>>;
}

function proxyFailure(
  request: HttpClientRequest.HttpClientRequest,
  error: FetchError,
  cause: unknown,
): HttpClientError.HttpClientError {
  return new HttpClientError.HttpClientError({
    reason: new HttpClientError.TransportError({
      request,
      cause: new ProxyFetchFailure(error, cause),
    }),
  });
}

function hopBodyBytes(
  request: HttpClientRequest.HttpClientRequest,
): Uint8Array | undefined | null {
  const body = request.body;
  switch (body._tag) {
    case "Empty":
      return undefined;
    case "Uint8Array":
      return body.body;
    case "Raw":
      if (body.body instanceof Uint8Array) return body.body;
      if (typeof body.body === "string") {
        return new TextEncoder().encode(body.body);
      }
      return null;
    default:
      return null;
  }
}

function hopRequest(
  original: HttpClientRequest.HttpClientRequest,
  endpoint: string,
  headers: Readonly<Record<string, string>>,
  body: Uint8Array | undefined,
): HttpClientRequest.HttpClientRequest {
  const metadata = requestMetadataOf(original);
  const payload = JSON.stringify({
    method: original.method,
    url: original.url,
    headers: Object.entries(original.headers),
    body: body === undefined ? null : encodeBase64(body),
    timeoutMs:
      metadata?.timeoutMs === undefined ? null : Number(metadata.timeoutMs),
    maxBodyBytes: Number(metadata?.maxBodyBytes ?? 0n),
  });
  return HttpClientRequest.post(endpoint, {
    headers: {
      "content-type": "application/json",
      ...headers,
    },
    body: HttpBody.raw(payload, { contentType: "application/json" }),
  });
}

function decodeHopResponse(
  original: HttpClientRequest.HttpClientRequest,
  response: HttpClientResponse.HttpClientResponse,
): Effect.Effect<
  HttpClientResponse.HttpClientResponse,
  HttpClientError.HttpClientError
> {
  return Effect.gen(function* () {
    const bytes = yield* response.arrayBuffer;
    const frame = decodeHopFrame(new Uint8Array(bytes));
    if (frame === null) {
      return yield* Effect.fail(
        proxyFailure(original, "connect", new Error("invalid hop frame")),
      );
    }
    if ("error" in frame.metadata) {
      const error = isFetchError(frame.metadata.error)
        ? frame.metadata.error
        : "connect";
      return yield* Effect.fail(
        proxyFailure(original, error, new Error("hop reported an error")),
      );
    }
    const limit = requestMetadataOf(original)?.maxBodyBytes;
    if (
      limit !== undefined &&
      BigInt(frame.body.byteLength) > limit
    ) {
      return yield* Effect.fail(
        proxyFailure(original, "limit", new Error("hop body exceeds the limit")),
      );
    }

    const headers = new Headers();
    for (const [name, value] of frame.metadata.headers) {
      headers.append(name, value);
    }
    const web = new Response(
      frame.body.byteLength === 0 ? null : frame.body.slice(),
      {
        status: frame.metadata.status,
        headers,
      },
    );
    const decoded = HttpClientResponse.fromWeb(original, web);
    Object.defineProperty(decoded, HTTP2_MARK, {
      value: frame.metadata.http2,
    });
    return decoded;
  });
}

function resolveHopEndpoint(endpoint: string | URL, factory: string): string {
  const raw = endpoint instanceof URL ? endpoint.href : endpoint;
  if (raw.length === 0) {
    throw new TypeError(`${factory} requires a non-empty endpoint`);
  }
  try {
    return new URL(raw).href;
  } catch {
    if (
      typeof location !== "undefined" &&
      typeof location.origin === "string" &&
      location.origin !== "null"
    ) {
      return new URL(raw, location.origin + location.pathname).href;
    }
  }
  throw new TypeError(
    `${factory} requires an absolute endpoint outside a browser: ${raw}`,
  );
}

export function makeProxyHttpClient(
  client: HttpClient.HttpClient,
  options: ProxyHttpClientOptions,
): HttpClient.HttpClient {
  const endpoint = resolveHopEndpoint(options.endpoint, "ProxyHttpClient.layer");
  const headers = options.headers ?? {};
  const http = withoutTracerPropagation(client);

  const postprocess = (
    request: Effect.Effect<HttpClientRequest.HttpClientRequest>,
  ): Effect.Effect<
    HttpClientResponse.HttpClientResponse,
    HttpClientError.HttpClientError
  > =>
    Effect.gen(function* () {
      const original = yield* request;
      const body = hopBodyBytes(original);
      if (body === null) {
        return yield* Effect.fail(
          new HttpClientError.HttpClientError({
            reason: new HttpClientError.EncodeError({
              request: original,
              description:
                "ProxyHttpClient.layer supports an empty, byte, or raw string body",
            }),
          }),
        );
      }
      const hop = hopRequest(original, endpoint, headers, body);
      const response = yield* http.execute(hop);
      if (response.status < 200 || response.status >= 300) {
        return yield* Effect.fail(
          proxyFailure(
            original,
            "connect",
            new Error(`hop endpoint returned ${response.status}`),
          ),
        );
      }
      const contentType = response.headers["content-type"] ?? "";
      if (!contentType.toLowerCase().startsWith("application/octet-stream")) {
        return yield* Effect.fail(
          proxyFailure(
            original,
            "connect",
            new Error("hop endpoint returned a non-binary content type"),
          ),
        );
      }
      return yield* decodeHopResponse(original, response);
    });

  const preprocess = (
    request: HttpClientRequest.HttpClientRequest,
  ): Effect.Effect<HttpClientRequest.HttpClientRequest> =>
    Effect.succeed(request);

  return HttpClient.makeWith(postprocess, preprocess);
}

export const ProxyHttpClient = {
  layer(
    options: ProxyHttpClientOptions,
  ): Layer.Layer<HttpClient.HttpClient, never, HttpClient.HttpClient> {
    const endpoint = resolveHopEndpoint(
      options.endpoint,
      "ProxyHttpClient.layer",
    );
    return Layer.effect(
      HttpClient.HttpClient,
      Effect.map(HttpClient.HttpClient, (client) =>
        makeProxyHttpClient(client, { ...options, endpoint }),
      ),
    );
  },
} as const;

export function fetchHttpClientLayer(
  fetchImpl: FetchLike,
): Layer.Layer<HttpClient.HttpClient> {
  if (typeof fetchImpl !== "function") {
    throw new TypeError("a fetch implementation is required");
  }
  return FetchHttpClient.layer.pipe(
    Layer.provide(
      Layer.succeed(
        FetchHttpClient.Fetch,
        fetchImpl as unknown as typeof globalThis.fetch,
      ),
    ),
    Layer.provide(
      Layer.succeed(FetchHttpClient.RequestInit, {
        redirect: "manual",
        cache: "no-store",
      }),
    ),
  );
}

export function makeFetchHttpClient(
  fetchImpl: FetchLike,
): HttpClient.HttpClient {
  return Effect.runSync(
    Effect.scoped(
      Layer.build(fetchHttpClientLayer(fetchImpl)).pipe(
        Effect.map((context) => Context.get(context, HttpClient.HttpClient)),
      ),
    ),
  );
}

