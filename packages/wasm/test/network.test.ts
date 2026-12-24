import { describe, test, expect } from "vitest";

import { createHash } from "node:crypto";
import { createServer } from "node:http";
import type { Duplex } from "node:stream";

import * as Duration from "effect/Duration";
import * as Effect from "effect/Effect";
import * as Fiber from "effect/Fiber";
import * as Layer from "effect/Layer";
import * as Option from "effect/Option";
import * as HttpClient from "effect/http/HttpClient";
import * as HttpClientRequest from "effect/http/HttpClientRequest";

import {
  fetchHttpClientLayer,
  headerWebSocket,
  makeFetchHttpClient,
  makeNetwork,
  Network,
  ProxyHttpClient,
} from "../src/index";
import type { FetchError, FetchLike, FetchOutcome, FetchRequest, NetworkOptions, ProxyHttpClientOptions } from "../src/index";
import { expiration } from "../src/network";
import { HostBridge } from "../src/host-bridge";
import { encodeHopFrame } from "../src/hop-wire";
import { createMockModule, unusedModuleLoader } from "./mock-engine";
import { waitUntil } from "./test-support";

const encoder = new TextEncoder();

function makeRequest(overrides: Partial<FetchRequest> = {}): FetchRequest {
  return {
    id: 1n,
    owner: 7n,
    method: "GET",
    url: "https://example.com/page",
    headers: [],
    maxBodyBytes: 1024n,
    ...overrides,
  };
}

function abortingFetch(): FetchLike {
  return (_url, init) =>
    new Promise<Response>((_resolve, reject) => {
      const signal = init?.signal;
      if (signal === undefined || signal === null) {
        throw new Error("fetch was called without a signal");
      }
      signal.addEventListener(
        "abort",
        () => reject(new DOMException("aborted", "AbortError")),
        { once: true },
      );
    });
}

function exchange(
  options: NetworkOptions,
  fetchImpl: FetchLike,
  request: FetchRequest,
): Promise<FetchOutcome> {
  const layer = Network.layer(options).pipe(
    Layer.provide(fetchHttpClientLayer(fetchImpl)),
  );
  return Effect.runPromise(
    Effect.flatMap(Network, (network) => network.exchange(request)).pipe(
      Effect.provide(layer),
    ),
  );
}

function proxyExchange(
  options: NetworkOptions,
  proxy: ProxyHttpClientOptions,
  fetchImpl: FetchLike,
  request: FetchRequest,
): Promise<FetchOutcome> {
  const client = ProxyHttpClient.layer(proxy).pipe(
    Layer.provide(fetchHttpClientLayer(fetchImpl)),
  );
  const layer = Network.layer(options).pipe(Layer.provide(client));
  return Effect.runPromise(
    Effect.flatMap(Network, (network) => network.exchange(request)).pipe(
      Effect.provide(layer),
    ),
  );
}

describe("network", () => {
  test("makeFetchHttpClient serves a request with the fetch defaults", async () => {
    let init: RequestInit | undefined;
    const client = makeFetchHttpClient(async (_url, next) => {
      init = next;
      return new Response("ok");
    });
    const outcome = await Effect.runPromise(
      makeNetwork(client).exchange(makeRequest()),
    );
    if (outcome.tag !== "ok") throw new Error("expected an ok outcome");
    expect(outcome.val.status).toBe(200);
    expect(outcome.val.body).toEqual(encoder.encode("ok"));
    expect(init?.redirect).toBe("manual");
    expect(init?.cache).toBe("no-store");
  });

  test("replays a bodyless GET once when a kept-alive socket closed", async () => {
    let calls = 0;
    const outcome = await exchange(
      {},
      async () => {
        calls += 1;
        if (calls === 1) {
          throw new TypeError("fetch failed", {
            cause: Object.assign(new Error("other side closed"), {
              code: "UND_ERR_SOCKET",
            }),
          });
        }
        return new Response("ok");
      },
      makeRequest(),
    );
    expect(outcome.tag).toBe("ok");
    expect(calls).toBe(2);
  });

  test("does not replay a request that carries a body", async () => {
    let calls = 0;
    const outcome = await exchange(
      {},
      async () => {
        calls += 1;
        throw new TypeError("fetch failed", {
          cause: Object.assign(new Error("other side closed"), {
            code: "UND_ERR_SOCKET",
          }),
        });
      },
      makeRequest({ method: "POST", body: encoder.encode("payload") }),
    );
    expect(outcome).toEqual({ tag: "err", val: "connect" });
    expect(calls).toBe(1);
  });

  test("strips hop-by-hop and configured request headers", async () => {
    let init: RequestInit | undefined;
    await exchange(
      { stripCloudflareHeaders: true },
      async (_url, next) => {
        init = next;
        return new Response("ok");
      },
      makeRequest({
        headers: [
          { name: "host", value: "evil.example" },
          { name: "connection", value: "keep-alive" },
          { name: "content-length", value: "10" },
          { name: "transfer-encoding", value: "chunked" },
          { name: "keep-alive", value: "timeout=5" },
          { name: "upgrade", value: "h2c" },
          { name: "cf-connecting-ip", value: "203.0.113.1" },
          { name: "cookie", value: "a=1" },
          { name: "accept", value: "text/html" },
        ],
      }),
    );

    const sent = new Headers(init?.headers);
    expect([...sent.keys()].sort()).toEqual(["accept", "cookie"]);
  });

  test("keeps the page Content-Type on a request with a body", async () => {
    let init: RequestInit | undefined;
    await exchange(
      {},
      async (_url, next) => {
        init = next;
        return new Response("ok");
      },
      makeRequest({
        method: "POST",
        headers: [{ name: "content-type", value: "text/plain;charset=UTF-8" }],
        body: encoder.encode("hi"),
      }),
    );

    const sent = new Headers(init?.headers);
    expect(sent.get("content-type")).toBe("text/plain;charset=UTF-8");
    expect(sent.has("content-length")).toBe(false);
    expect(init?.body).toEqual(encoder.encode("hi"));
  });

  test("strips content encoding and length and keeps unjoined Set-Cookie", async () => {
    const outcome = await exchange(
      {},
      async () =>
        new Response(encoder.encode("hi"), {
          headers: [
            ["content-encoding", "gzip"],
            ["content-length", "2"],
            ["x-test", "yes"],
            ["set-cookie", "a=1; Path=/"],
            ["set-cookie", "b=2; Path=/"],
          ],
        }),
      makeRequest(),
    );
    if (outcome.tag !== "ok") throw new Error("expected an ok outcome");

    const names = outcome.val.headers.map(({ name }) => name);
    expect(names).not.toContain("content-encoding");
    expect(names).not.toContain("content-length");
    expect(outcome.val.headers).toContainEqual({ name: "x-test", value: "yes" });
    expect(
      outcome.val.headers
        .filter(({ name }) => name === "set-cookie")
        .map(({ value }) => value),
    ).toEqual(["a=1; Path=/", "b=2; Path=/"]);
    expect(outcome.val.body).toEqual(encoder.encode("hi"));
  });

  test("fails the hop when the body exceeds maxBodyBytes", async () => {
    let cancelled = false;
    const body = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(encoder.encode("abcdef"));
      },
      cancel() {
        cancelled = true;
      },
    });
    const outcome = await exchange(
      {},
      async () => new Response(body),
      makeRequest({ maxBodyBytes: 4n }),
    );
    expect(outcome).toEqual({ tag: "err", val: "limit" });
    expect(cancelled).toBe(true);
  });

  test("honours the option body cap as well as the request cap", async () => {
    expect(
      await exchange(
        { maxBodyBytes: 2 },
        async () => new Response("abc"),
        makeRequest(),
      ),
    ).toEqual({ tag: "err", val: "limit" });
  });

  test("accepts a body exactly at the limit", async () => {
    const outcome = await exchange(
      {},
      async () => new Response("abcd"),
      makeRequest({ maxBodyBytes: 4n }),
    );
    if (outcome.tag !== "ok") throw new Error("expected an ok outcome");
    expect(outcome.val.body).toEqual(encoder.encode("abcd"));
  });

  test("reads an empty body as an empty array", async () => {
    const outcome = await exchange(
      {},
      async () => new Response(null, { status: 204 }),
      makeRequest(),
    );
    if (outcome.tag !== "ok") throw new Error("expected an ok outcome");
    expect(outcome.val.body).toEqual(new Uint8Array(0));
  });

  test("interrupting the exchange aborts the fetch", async () => {
    let aborted = false;
    let started: (() => void) | undefined;
    const fetchStarted = new Promise<void>((resolve) => {
      started = resolve;
    });
    const fetchImpl: FetchLike = (_url, init) =>
      new Promise<Response>((_resolve, reject) => {
        const signal = init?.signal;
        if (signal === undefined || signal === null) {
          throw new Error("fetch was called without a signal");
        }
        started?.();
        signal.addEventListener(
          "abort",
          () => {
            aborted = true;
            reject(new DOMException("aborted", "AbortError"));
          },
          { once: true },
        );
      });
    const layer = Network.layer().pipe(
      Layer.provide(fetchHttpClientLayer(fetchImpl)),
    );

    await Effect.runPromise(
      Effect.gen(function* () {
        const fiber = yield* Effect.forkChild(
          Effect.flatMap(Network, (network) => network.exchange(makeRequest())),
        );
        yield* Effect.promise(() => fetchStarted);
        yield* Fiber.interrupt(fiber);
      }).pipe(Effect.provide(layer)),
    );

    expect(aborted).toBe(true);
  });

  test("maps its own deadline to timeout", async () => {
    expect(
      await exchange(
        {},
        abortingFetch(),
        makeRequest({ timeoutMs: 10n }),
      ),
    ).toEqual({ tag: "err", val: "timeout" });
  });

  test("does not clamp a deadline past the 2^31 ms timer range", () => {
    const limit = Option.getOrThrow(expiration(2_147_483_648n));
    expect(Duration.toMillis(limit)).toBe(2_147_483_648);
  });

  test("classifies DNS, TLS, and NetworkRefused failures", async () => {
    const cases: Array<[unknown, FetchError]> = [
      [new Error("getaddrinfo ENOTFOUND example.com"), "dns"],
      [new Error("TLS handshake failed: certificate verify error"), "tls"],
      [
        Object.assign(new Error("connection refused"), {
          name: "NetworkRefused",
        }),
        "connect",
      ],
    ];

    for (const [error, expected] of cases) {
      expect(
        await exchange(
          {},
          async () => {
            throw error;
          },
          makeRequest(),
        ),
      ).toEqual({ tag: "err", val: expected });
    }
  });

  test("rejects non-http URLs and validateUrl failures without fetching", async () => {
    let calls = 0;
    const fetchImpl: FetchLike = async () => {
      calls += 1;
      return new Response("unexpected");
    };
    expect(
      await exchange(
        { validateUrl: () => false },
        fetchImpl,
        makeRequest({ url: "file:///etc/passwd" }),
      ),
    ).toEqual({ tag: "err", val: "connect" });
    expect(
      await exchange(
        { validateUrl: () => false },
        fetchImpl,
        makeRequest(),
      ),
    ).toEqual({ tag: "err", val: "connect" });
    expect(calls).toBe(0);
  });

  test("passes 3xx statuses through instead of following them", async () => {
    const outcome = await exchange(
      {},
      async () =>
        new Response(null, {
          status: 302,
          headers: { location: "https://example.com/next" },
        }),
      makeRequest(),
    );
    if (outcome.tag !== "ok") throw new Error("expected an ok outcome");
    expect(outcome.val.status).toBe(302);
    expect(outcome.val.headers).toContainEqual({
      name: "location",
      value: "https://example.com/next",
    });
  });

  test("does not propagate trace headers into page requests", async () => {
    let init: RequestInit | undefined;
    const layer = Network.layer().pipe(
      Layer.provide(
        fetchHttpClientLayer(async (_url, next) => {
          init = next;
          return new Response("ok");
        }),
      ),
    );
    await Effect.runPromise(
      Effect.flatMap(Network, (network) =>
        network.exchange(makeRequest()),
      ).pipe(
        Effect.withSpan("network-test"),
        Effect.provide(layer),
      ),
    );
    const sent = new Headers(init?.headers);
    expect(sent.has("b3")).toBe(false);
    expect(sent.has("traceparent")).toBe(false);
  });
});

describe("proxy network", () => {
  test("posts one hop and decodes the binary response frame", async () => {
    let payload: unknown;
    const outcome = await proxyExchange(
      {},
      { endpoint: "https://proxy.example/api/hop" },
      async (_url, init) => {
        payload = JSON.parse(String(init?.body));
        const frame = encodeHopFrame(
          {
            status: 201,
            http2: true,
            headers: [
              ["set-cookie", "a=1; Path=/"],
              ["x-proxy", "yes"],
            ],
          },
          encoder.encode("proxy body"),
        );
        return new Response(frame, {
          headers: { "content-type": "application/octet-stream" },
        });
      },
      makeRequest({
        method: "POST",
        url: "https://example.com/page?only=styles&flag&q=a%20b",
        headers: [{ name: "cookie", value: "a=1" }],
        body: encoder.encode("request-body"),
        timeoutMs: 100n,
        maxBodyBytes: 2048n,
      }),
    );

    expect(payload).toEqual({
      method: "POST",
      url: "https://example.com/page?only=styles&flag&q=a%20b",
      headers: [["cookie", "a=1"]],
      body: btoa("request-body"),
      timeoutMs: 100,
      maxBodyBytes: 2048,
    });
    if (outcome.tag !== "ok") throw new Error("expected an ok outcome");
    expect(outcome.val.status).toBe(201);
    expect(outcome.val.http2).toBe(true);
    expect(outcome.val.headers).toContainEqual({
      name: "set-cookie",
      value: "a=1; Path=/",
    });
    expect(outcome.val.body).toEqual(encoder.encode("proxy body"));
  });

  test("maps framed proxy errors and malformed responses", async () => {
    expect(
      await proxyExchange(
        {},
        { endpoint: "https://proxy.example/api/hop" },
        async () =>
          new Response(
            encodeHopFrame({ error: "timeout" }, new Uint8Array(0)),
            { headers: { "content-type": "application/octet-stream" } },
          ),
        makeRequest(),
      ),
    ).toEqual({ tag: "err", val: "timeout" });

    expect(
      await proxyExchange(
        {},
        { endpoint: "https://proxy.example/api/hop" },
        async () => new Response("not a frame"),
        makeRequest(),
      ),
    ).toEqual({ tag: "err", val: "connect" });
  });

  test("does not propagate trace headers into the hop request", async () => {
    let init: RequestInit | undefined;
    const client = ProxyHttpClient.layer({
      endpoint: "https://proxy.example/hop",
    }).pipe(
      Layer.provide(
        fetchHttpClientLayer(async (_url, next) => {
          init = next;
          return new Response(
            encodeHopFrame(
              { status: 200, http2: false, headers: [] },
              new Uint8Array(0),
            ),
            { headers: { "content-type": "application/octet-stream" } },
          );
        }),
      ),
    );
    const layer = Network.layer().pipe(Layer.provide(client));
    await Effect.runPromise(
      Effect.flatMap(Network, (network) =>
        network.exchange(makeRequest()),
      ).pipe(Effect.withSpan("proxy-test"), Effect.provide(layer)),
    );
    const sent = new Headers(init?.headers);
    expect(sent.get("content-type")).toBe("application/json");
    expect(sent.has("b3")).toBe(false);
    expect(sent.has("traceparent")).toBe(false);
  });

  test("maps a proxy HTTP failure to connect", async () => {
    expect(
      await proxyExchange(
        {},
        { endpoint: "https://proxy.example/hop" },
        async () => new Response("no", { status: 503 }),
        makeRequest(),
      ),
    ).toEqual({ tag: "err", val: "connect" });
  });
});

const hopReply = () =>
  new Response(
    encodeHopFrame(
      { status: 200, http2: false, headers: [] },
      new Uint8Array(0),
    ),
    { headers: { "content-type": "application/octet-stream" } },
  );

function proxied(request: HttpClientRequest.HttpClientRequest) {
  const sent: string[] = [];
  const layer = ProxyHttpClient.layer({
    endpoint: "https://proxy.example/hop",
  }).pipe(
    Layer.provide(
      fetchHttpClientLayer(async (_url, init) => {
        const payload: { url: string } = JSON.parse(String(init?.body));
        sent.push(payload.url);
        return hopReply();
      }),
    ),
  );
  return Effect.runPromise(
    Effect.flatMap(HttpClient.HttpClient, (client) =>
      client.execute(request),
    ).pipe(
      Effect.match({
        onFailure: (error) => ({ sent, reason: error.reason._tag }),
        onSuccess: () => ({ sent, reason: undefined }),
      }),
      Effect.provide(layer),
    ),
  );
}

describe("request URLs", () => {
  test("sends no fragment, and keeps it for URL validation", async () => {
    let sent: string | undefined;
    let validated: string | undefined;
    await exchange(
      {
        validateUrl: (url) => {
          validated = url.href;
        },
      },
      async (url) => {
        sent = String(url);
        return new Response("");
      },
      makeRequest({ url: "https://example.com/page?a=1#part" }),
    );
    expect(sent).toBe("https://example.com/page?a=1");
    expect(validated).toBe("https://example.com/page?a=1#part");
  });

  test("sends no fragment through the proxy, not even an empty one", async () => {
    let sent: unknown;
    await proxyExchange(
      {},
      { endpoint: "https://proxy.example/hop" },
      async (_url, init) => {
        sent = JSON.parse(String(init?.body));
        return hopReply();
      },
      makeRequest({ url: "https://example.com/page#" }),
    );
    expect(sent).toMatchObject({ url: "https://example.com/page" });
  });

  test("builds the hop URL from the URL, parameters and hash of the request", async () => {
    expect(
      await proxied(
        HttpClientRequest.get("https://example.com/page?a=1#in-url", {
          urlParams: { q: "x y" },
          hash: "option",
        }),
      ),
    ).toEqual({
      sent: ["https://example.com/page?a=1&q=x+y"],
      reason: undefined,
    });
  });

  test("fails an invalid URL as InvalidUrlError without a hop", async () => {
    expect(await proxied(HttpClientRequest.get("https://"))).toEqual({
      sent: [],
      reason: "InvalidUrlError",
    });
  });
});

describe("host bridge", () => {
  test("completes a fetch once and wakes its owner", async () => {
    const wakes: bigint[] = [];
    const { bridge, module } = await boundBridge(
      async () => okOutcome(),
      (owner) => wakes.push(owner),
    );

    expect(bridge.startFetch(makeRequest({ id: 5n, owner: 9n }))).toBe(true);
    expect(bridge.inFlightFor(9n)).toBe(1);
    await waitUntil(
      "the first fetch completion",
      1_000,
      () => module.state.completions.length === 1 ? true : undefined,
    );

    expect(module.state.completions).toEqual([
      { id: 5n, outcome: okOutcome() },
    ]);
    expect(bridge.inFlightFor(9n)).toBe(0);
    expect(wakes).toEqual([9n]);
  });

  test("cancelFetch cancels without completing", async () => {
    let cancelled: bigint | undefined;
    const pending: Array<(outcome: FetchOutcome) => void> = [];
    let continued: (() => void) | undefined;
    const exchangeContinued = new Promise<void>((resolve) => {
      continued = resolve;
    });
    const { bridge, module } = await boundBridge(
      () =>
        new Promise((resolve) => {
          pending.push(resolve);
        }),
      undefined,
      undefined,
      (id) => {
        cancelled = id;
        for (const resolve of pending.splice(0)) {
          resolve({ tag: "err", val: "cancelled" });
        }
        continued?.();
      },
    );

    bridge.startFetch(makeRequest({ id: 6n, owner: 10n }));
    bridge.cancelFetch(6n);
    expect(cancelled).toBe(6n);
    expect(bridge.inFlightFor(10n)).toBe(0);
    await exchangeContinued;
    expect(module.state.completions).toEqual([]);
  });

  test("an interrupted exchange is not an error", async () => {
    const errors: unknown[] = [];
    const pending: Array<(error: unknown) => void> = [];
    let continued: (() => void) | undefined;
    const exchangeContinued = new Promise<void>((resolve) => {
      continued = resolve;
    });
    const { bridge, module } = await boundBridge(
      () =>
        new Promise((_resolve, reject) => {
          pending.push(reject);
        }),
      undefined,
      (error) => errors.push(error),
      () => {
        for (const reject of pending.splice(0)) {
          reject(new Error("interrupted"));
        }
        continued?.();
      },
    );

    bridge.startFetch(makeRequest({ id: 9n, owner: 13n }));
    bridge.cancelFetch(9n);
    await exchangeContinued;
    expect(errors).toEqual([]);
    expect(module.state.completions).toEqual([]);
  });

  test("cancelOwner isolates other tabs", async () => {
    const { bridge } = await boundBridge(() => new Promise(() => {}));

    bridge.startFetch(makeRequest({ id: 1n, owner: 1n }));
    bridge.startFetch(makeRequest({ id: 2n, owner: 2n }));
    expect(bridge.inFlightFor(1n)).toBe(1);
    expect(bridge.inFlightFor(2n)).toBe(1);

    bridge.cancelOwner(1n);
    expect(bridge.inFlightFor(1n)).toBe(0);
    expect(bridge.inFlightFor(2n)).toBe(1);

    bridge.cancelAll();
    expect(bridge.inFlightFor(2n)).toBe(0);
  });

  test("does not wake when the engine ignores the completion", async () => {
    const wakes: bigint[] = [];
    const { bridge, module } = await boundBridge(
      async () => okOutcome(),
      (owner) => wakes.push(owner),
    );
    module.state.completeFetchResult = false;

    bridge.startFetch(makeRequest({ id: 7n, owner: 11n }));
    await waitUntil(
      "the ignored fetch completion",
      1_000,
      () => module.state.completions.length === 1 ? true : undefined,
    );
    expect(wakes).toEqual([]);
  });

  test("maps an unexpected exchange throw to connect", async () => {
    const errors: unknown[] = [];
    const { bridge, module } = await boundBridge(
      async () => {
        throw new Error("network bug");
      },
      undefined,
      (error) => errors.push(error),
    );

    bridge.startFetch(makeRequest({ id: 8n, owner: 12n }));
    await waitUntil(
      "the connect completion",
      1_000,
      () => module.state.completions.length === 1 ? true : undefined,
    );
    expect(module.state.completions[0]?.outcome).toEqual({
      tag: "err",
      val: "connect",
    });
    expect(errors).toHaveLength(1);
  });
});

describe("websocket handshake", () => {
  // https://websockets.spec.whatwg.org/#websocket-opening-handshake
  test("headerWebSocket sends the Origin and Cookie the engine computed", async () => {
    const seen: { origin: string | null; cookie: string | null } = {
      origin: null,
      cookie: null,
    };
    let opened: unknown;
    const upgraded = new Set<Duplex>();
    const server = createServer((_request, response) => {
      response.statusCode = 400;
      response.end("not a websocket");
    });
    server.on("upgrade", (request, socket) => {
      seen.origin = request.headers.origin ?? null;
      seen.cookie = request.headers.cookie ?? null;
      const key = request.headers["sec-websocket-key"];
      if (key === undefined) {
        socket.destroy();
        return;
      }
      // https://datatracker.ietf.org/doc/html/rfc6455#section-1.3
      const accept = createHash("sha1")
        .update(`${key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`)
        .digest("base64");
      upgraded.add(socket);
      socket.write(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" +
          `Sec-WebSocket-Accept: ${accept}\r\n\r\n`,
      );
    });
    await new Promise<void>((resolve, reject) => {
      server.once("error", reject);
      server.listen(0, "127.0.0.1", resolve);
    });
    const address = server.address();
    if (address === null || typeof address === "string") {
      throw new Error("the websocket test server has no port");
    }
    const bridge = new HostBridge({
      exchange: async () => okOutcome(),
      cancelExchange: () => {},
      webSocket: headerWebSocket,
      readFiles: noFiles,
      readExtension: noExtension,
      onLoopWake: () => {},
      onError: rethrowBridgeError,
    });
    bridge.bind({
      completeWebsocket: (_id: bigint, outcome: unknown) => {
        opened = outcome;
        return true;
      },
      closedWebsocket: () => {},
    } as never);
    try {
      expect(
        bridge.startWebsocket({
          id: 1n,
          owner: 7n,
          url: `ws://127.0.0.1:${address.port}/extension`,
          origin: "chrome-extension://abcdefghijklmnopabcdefghijklmnop",
          protocols: [],
          cookie: "session=1",
        }),
      ).toBe(true);
      await waitUntil(
        "the websocket handshake",
        1_000,
        () => opened !== undefined ? true : undefined,
      );
      expect(seen.origin).toBe(
        "chrome-extension://abcdefghijklmnopabcdefghijklmnop",
      );
      expect(seen.cookie).toBe("session=1");
      expect(opened).toEqual({
        tag: "ok",
        val: { extensions: "", setCookie: [] },
      });
    } finally {
      for (const socket of upgraded) socket.destroy();
      server.close();
    }
  });
});

function okOutcome(): FetchOutcome {
  return {
    tag: "ok",
    val: {
      status: 200,
      http2: false,
      headers: [],
      body: new Uint8Array(0),
    },
  };
}

function noFiles(): Promise<never> {
  return Promise.reject(new Error("the network tests read no files"));
}

function noExtension(): Promise<never> {
  return Promise.reject(new Error("the network tests read no extensions"));
}

function rethrowBridgeError(error: unknown): never {
  throw error;
}

async function boundBridge(
  exchange: (request: FetchRequest) => Promise<FetchOutcome>,
  onWake?: (owner: bigint) => void,
  onError: (error: unknown) => void = rethrowBridgeError,
  cancelExchange: (requestId: bigint) => void = () => {},
): Promise<{
  bridge: HostBridge;
  module: ReturnType<typeof createMockModule>;
}> {
  const module = createMockModule();
  const bridge = new HostBridge({
    exchange,
    cancelExchange,
    webSocket: headerWebSocket,
    readFiles: noFiles,
    readExtension: noExtension,
    onLoopWake: () => {},
    ...(onWake === undefined ? {} : { onWake }),
    onError,
  });
  await module.instantiate(unusedModuleLoader, {
    "tinybrowser:browser/host": {
      log: () => {},
      startFetch: bridge.startFetch,
      cancelFetch: bridge.cancelFetch,
      userPrompt: () => ({ tag: "dismissed" }),
    },
  });
  module.state.completeFetchResult = true;
  bridge.bind(
    new module.engine.Browser({
      profile: "default",
      resolve: [],
      tlsCa: [],
      logLevel: "info",
      extensionTestApi: false,
      allowUserScripts: false,
    }),
  );
  return { bridge, module };
}
