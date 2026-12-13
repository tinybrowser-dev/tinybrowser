import { describe, expect, test } from "bun:test";

import {
  createFetchTransport,
  HostBridge,
} from "../src/index";
import { createProxyTransport } from "../src/transport";
import type {
  FetchError,
  FetchLike,
  FetchOutcome,
  FetchRequest,
  Transport,
} from "../src/index";
import { encodeHopFrame } from "../src/hop-wire";
import {
  createMockModule,
  unusedModuleLoader,
} from "./mock-engine";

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

async function waitFor(predicate: () => boolean): Promise<void> {
  for (let attempt = 0; attempt < 200; attempt += 1) {
    if (predicate()) return;
    await new Promise((resolve) => setTimeout(resolve, 1));
  }
  throw new Error("condition was not met");
}

async function boundBridge(
  transport: Transport,
  onWake?: (owner: bigint) => void,
  onError?: (error: unknown) => void,
): Promise<{
  bridge: HostBridge;
  module: ReturnType<typeof createMockModule>;
}> {
  const module = createMockModule();
  const bridge = new HostBridge({
    transport,
    ...(onWake === undefined ? {} : { onWake }),
    ...(onError === undefined ? {} : { onError }),
  });
  await module.instantiate(unusedModuleLoader, {
    "tinybrowser:browser/host": {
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

describe("fetch transport", () => {
  test("replays a bodyless GET once when a kept-alive socket closed", async () => {
    let calls = 0;
    const transport = createFetchTransport({
      fetch: async () => {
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
    });
    const outcome = await transport.exchange(
      makeRequest(),
      new AbortController().signal,
    );
    expect(outcome.tag).toBe("ok");
    expect(calls).toBe(2);
  });

  test("does not replay a request that carries a body", async () => {
    let calls = 0;
    const transport = createFetchTransport({
      fetch: async () => {
        calls += 1;
        throw new TypeError("fetch failed", {
          cause: Object.assign(new Error("other side closed"), {
            code: "UND_ERR_SOCKET",
          }),
        });
      },
    });
    const outcome = await transport.exchange(
      makeRequest({
        method: "POST",
        body: encoder.encode("payload"),
      }),
      new AbortController().signal,
    );
    expect(outcome).toEqual({ tag: "err", val: "connect" });
    expect(calls).toBe(1);
  });

  test("forces manual redirects and no-store caching", async () => {
    let init: RequestInit | undefined;
    const transport = createFetchTransport({
      fetch: async (_url, next) => {
        init = next;
        return new Response("ok");
      },
    });
    const outcome = await transport.exchange(
      makeRequest(),
      new AbortController().signal,
    );
    expect(outcome.tag).toBe("ok");
    expect(init?.redirect).toBe("manual");
    expect(init?.cache).toBe("no-store");
  });

  test("strips hop-by-hop and configured request headers", async () => {
    let init: RequestInit | undefined;
    const transport = createFetchTransport({
      stripCloudflareHeaders: true,
      fetch: async (_url, next) => {
        init = next;
        return new Response("ok");
      },
    });
    await transport.exchange(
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
      new AbortController().signal,
    );

    const sent = new Headers(init?.headers);
    expect([...sent.keys()].sort()).toEqual(["accept", "cookie"]);
  });

  test("strips content encoding and length and keeps unjoined Set-Cookie", async () => {
    const transport = createFetchTransport({
      fetch: async () =>
        new Response(encoder.encode("hi"), {
          headers: [
            ["content-encoding", "gzip"],
            ["content-length", "2"],
            ["x-test", "yes"],
            ["set-cookie", "a=1; Path=/"],
            ["set-cookie", "b=2; Path=/"],
          ],
        }),
    });
    const outcome = await transport.exchange(
      makeRequest(),
      new AbortController().signal,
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
    const transport = createFetchTransport({
      fetch: async () => new Response(body),
    });
    const outcome = await transport.exchange(
      makeRequest({ maxBodyBytes: 4n }),
      new AbortController().signal,
    );
    expect(outcome).toEqual({ tag: "err", val: "limit" });
    expect(cancelled).toBe(true);
  });

  test("honours the option body cap as well as the request cap", async () => {
    const transport = createFetchTransport({
      maxBodyBytes: 2,
      fetch: async () => new Response("abc"),
    });
    expect(
      await transport.exchange(makeRequest(), new AbortController().signal),
    ).toEqual({ tag: "err", val: "limit" });
  });

  test("maps user cancellation to cancelled", async () => {
    const transport = createFetchTransport({ fetch: abortingFetch() });
    const controller = new AbortController();
    const pending = transport.exchange(makeRequest(), controller.signal);
    controller.abort();
    expect(await pending).toEqual({ tag: "err", val: "cancelled" });
  });

  test("maps its own deadline to timeout", async () => {
    const transport = createFetchTransport({ fetch: abortingFetch() });
    expect(
      await transport.exchange(
        makeRequest({ timeoutMs: 10n }),
        new AbortController().signal,
      ),
    ).toEqual({ tag: "err", val: "timeout" });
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
      const transport = createFetchTransport({
        fetch: async () => {
          throw error;
        },
      });
      expect(
        await transport.exchange(makeRequest(), new AbortController().signal),
      ).toEqual({ tag: "err", val: expected });
    }
  });

  test("rejects non-http URLs and validateUrl failures without fetching", async () => {
    let calls = 0;
    const transport = createFetchTransport({
      fetch: async () => {
        calls += 1;
        return new Response("unexpected");
      },
      validateUrl: () => false,
    });
    expect(
      await transport.exchange(
        makeRequest({ url: "file:///etc/passwd" }),
        new AbortController().signal,
      ),
    ).toEqual({ tag: "err", val: "connect" });
    expect(
      await transport.exchange(makeRequest(), new AbortController().signal),
    ).toEqual({ tag: "err", val: "connect" });
    expect(calls).toBe(0);
  });

  test("passes 3xx statuses through instead of following them", async () => {
    const transport = createFetchTransport({
      fetch: async () =>
        new Response(null, {
          status: 302,
          headers: { location: "https://example.com/next" },
        }),
    });
    const outcome = await transport.exchange(
      makeRequest(),
      new AbortController().signal,
    );
    if (outcome.tag !== "ok") throw new Error("expected an ok outcome");
    expect(outcome.val.status).toBe(302);
    expect(outcome.val.headers).toContainEqual({
      name: "location",
      value: "https://example.com/next",
    });
  });
});

describe("proxy transport", () => {
  test("posts one hop and decodes the binary response frame", async () => {
    let payload: unknown;
    const transport = createProxyTransport({
      endpoint: "https://proxy.example/api/hop",
      fetch: async (_url, init) => {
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
    });
    const outcome = await transport.exchange(
      makeRequest({
        method: "POST",
        headers: [{ name: "cookie", value: "a=1" }],
        body: encoder.encode("request-body"),
        timeoutMs: 100n,
        maxBodyBytes: 2048n,
      }),
      new AbortController().signal,
    );

    expect(payload).toEqual({
      method: "POST",
      url: "https://example.com/page",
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
    const timeoutProxy = createProxyTransport({
      endpoint: "https://proxy.example/api/hop",
      fetch: async () =>
        new Response(encodeHopFrame({ error: "timeout" }, new Uint8Array(0)), {
          headers: { "content-type": "application/octet-stream" },
        }),
    });
    expect(
      await timeoutProxy.exchange(makeRequest(), new AbortController().signal),
    ).toEqual({ tag: "err", val: "timeout" });

    const brokenProxy = createProxyTransport({
      endpoint: "https://proxy.example/api/hop",
      fetch: async () => new Response("not a frame"),
    });
    expect(
      await brokenProxy.exchange(makeRequest(), new AbortController().signal),
    ).toEqual({ tag: "err", val: "connect" });
  });

  test("maps a proxy HTTP failure to connect", async () => {
    const transport = createProxyTransport({
      endpoint: "https://proxy.example/hop",
      fetch: async () => new Response("no", { status: 503 }),
    });
    expect(
      await transport.exchange(makeRequest(), new AbortController().signal),
    ).toEqual({ tag: "err", val: "connect" });
  });
});

describe("host bridge", () => {
  test("completes a fetch once and wakes its owner", async () => {
    const wakes: bigint[] = [];
    const transport: Transport = {
      exchange: async () => okOutcome(),
    };
    const { bridge, module } = await boundBridge(transport, (owner) =>
      wakes.push(owner),
    );

    expect(bridge.startFetch(makeRequest({ id: 5n, owner: 9n }))).toBe(true);
    expect(bridge.inFlightFor(9n)).toBe(1);
    await waitFor(() => module.state.completions.length === 1);

    expect(module.state.completions).toEqual([
      { id: 5n, outcome: okOutcome() },
    ]);
    expect(bridge.inFlightFor(9n)).toBe(0);
    expect(wakes).toEqual([9n]);
  });

  test("cancelFetch aborts without completing", async () => {
    let aborted = false;
    const transport: Transport = {
      exchange: (_request, signal) =>
        new Promise((resolve) => {
          signal.addEventListener(
            "abort",
            () => {
              aborted = true;
              resolve({ tag: "err", val: "cancelled" });
            },
            { once: true },
          );
        }),
    };
    const { bridge, module } = await boundBridge(transport);

    bridge.startFetch(makeRequest({ id: 6n, owner: 10n }));
    bridge.cancelFetch(6n);
    expect(aborted).toBe(true);
    expect(bridge.inFlightFor(10n)).toBe(0);
    await new Promise((resolve) => setTimeout(resolve, 5));
    expect(module.state.completions).toEqual([]);
  });

  test("cancelOwner isolates other tabs", async () => {
    const transport: Transport = {
      exchange: (_request, signal) =>
        new Promise((resolve) => {
          signal.addEventListener(
            "abort",
            () => resolve({ tag: "err", val: "cancelled" }),
            { once: true },
          );
        }),
    };
    const { bridge } = await boundBridge(transport);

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
    const transport: Transport = {
      exchange: async () => okOutcome(),
    };
    const { bridge, module } = await boundBridge(transport, (owner) =>
      wakes.push(owner),
    );
    module.state.completeFetchResult = false;

    bridge.startFetch(makeRequest({ id: 7n, owner: 11n }));
    await waitFor(() => module.state.completions.length === 1);
    expect(wakes).toEqual([]);
  });

  test("maps an unexpected transport throw to connect", async () => {
    const errors: unknown[] = [];
    const transport: Transport = {
      exchange: async () => {
        throw new Error("transport bug");
      },
    };
    const { bridge, module } = await boundBridge(
      transport,
      undefined,
      (error) => errors.push(error),
    );

    bridge.startFetch(makeRequest({ id: 8n, owner: 12n }));
    await waitFor(() => module.state.completions.length === 1);
    expect(module.state.completions[0]?.outcome).toEqual({
      tag: "err",
      val: "connect",
    });
    expect(errors).toHaveLength(1);
  });
});

describe("websocket handshake", () => {
  // https://websockets.spec.whatwg.org/#websocket-opening-handshake
  test("a Bun host sends the Origin and Cookie the engine computed", async () => {
    const seen: { origin: string | null; cookie: string | null } = {
      origin: null,
      cookie: null,
    };
    let opened: unknown;
    const server = Bun.serve({
      port: 0,
      fetch(request, upgrade) {
        seen.origin = request.headers.get("origin");
        seen.cookie = request.headers.get("cookie");
        if (upgrade.upgrade(request)) return undefined;
        return new Response("not a websocket");
      },
      websocket: {
        open(socket) {
          socket.close();
        },
      },
    });
    const bridge = new HostBridge({
      transport: createFetchTransport({ fetch: globalThis.fetch }),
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
          url: `ws://127.0.0.1:${server.port}/extension`,
          origin: "chrome-extension://abcdefghijklmnopabcdefghijklmnop",
          protocols: [],
          cookie: "session=1",
        }),
      ).toBe(true);
      await waitFor(() => opened !== undefined);
      expect(seen.origin).toBe(
        "chrome-extension://abcdefghijklmnopabcdefghijklmnop",
      );
      expect(seen.cookie).toBe("session=1");
      expect(opened).toEqual({
        tag: "ok",
        val: { extensions: "", setCookie: [] },
      });
    } finally {
      server.stop(true);
    }
  });
});
