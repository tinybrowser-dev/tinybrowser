import { describe, test, expect } from "vitest";

import { readFileSync } from "node:fs";
import { createServer, request as httpRequest } from "node:http";

import * as Data from "effect/Data";
import * as Layer from "effect/Layer";
import * as ManagedRuntime from "effect/ManagedRuntime";
import * as HttpRouter from "effect/http/HttpRouter";
import * as HttpServer from "effect/http/HttpServer";
import { WebSocket as NodeWebSocket } from "@effect/platform-node/NodeWS";
import * as NodeHttpServer from "@effect/platform-node/NodeHttpServer";

import type { CdpCoreAdapter } from "../src/serve-cdp";
import { layerCdpRoutes } from "../src/serve-cdp";
import type { WebDriverCoreAdapter } from "../src/serve-webdriver";
import {
  layerWebDriverRoutes,
  WebDriverServing,
} from "../src/serve-webdriver";
import { serveCdp, serveWebDriver } from "../src/promise/serve";
import type { GuardRejection } from "../src/serve-request";
import { loopbackRejection } from "../src/serve-request";
import { waitUntil } from "./test-support";

const QUIET = { disableLogger: true, disableListenLog: true } as const;

function serverOptions(maxPayload?: number) {
  const websocket = maxPayload === undefined ? {} : { websocket: { maxPayload } };
  return { host: "127.0.0.1", port: 0, ...websocket };
}

async function start<A>(
  routes: Layer.Layer<A, never, HttpRouter.HttpRouter | HttpServer.HttpServer>,
) {
  const layer = HttpRouter.serve(routes, QUIET).pipe(
    Layer.provideMerge(
      NodeHttpServer.layer(() => createServer(), serverOptions()),
    ),
  );
  const runtime = ManagedRuntime.make(layer);
  const server = await runtime.runPromise(HttpServer.HttpServer);
  return {
    url: HttpServer.formatAddress(server.address),
    runtime,
    close: () => runtime.dispose(),
  };
}

class HandshakeRejection extends Data.TaggedError("HandshakeRejection")<{
  readonly status: number;
  readonly body: string;
  readonly headers: Headers;
}> {
  constructor(status: number, body: string, headers: Headers) {
    super({ status, body, headers });
    this.message = `handshake rejected with ${status}: ${body}`;
  }
}

async function openFailure(
  url: string,
  headers?: Readonly<Record<string, string>>,
): Promise<HandshakeRejection> {
  try {
    const client = await Client.open(url, headers);
    client.close();
    throw new Error("the handshake was accepted");
  } catch (error) {
    if (error instanceof HandshakeRejection) return error;
    throw error;
  }
}

class Client {
  readonly socket: NodeWebSocket;
  readonly messages: Array<string> = [];
  readonly waiters: Array<(text: string) => void> = [];
  readonly closed: Promise<{ readonly code: number; readonly reason: string }>;

  constructor(socket: NodeWebSocket) {
    this.socket = socket;
    socket.on("message", (data) => {
      const text = data.toString();
      const waiter = this.waiters.shift();
      if (waiter === undefined) this.messages.push(text);
      else waiter(text);
    });
    this.closed = new Promise((resolve) => {
      socket.on("close", (code, reason) => resolve({ code, reason: reason.toString() }));
    });
  }

  static open(
    url: string,
    headers?: Readonly<Record<string, string>>,
  ): Promise<Client> {
    return new Promise((resolve, reject) => {
      const socket = new NodeWebSocket(
        url,
        headers === undefined ? undefined : { headers: { ...headers } },
      );
      socket.once("open", () => resolve(new Client(socket)));
      socket.once("error", reject);
      socket.once("unexpected-response", (_request, response) => {
        const chunks: Array<Buffer> = [];
        response.on("data", (chunk: Buffer) => chunks.push(chunk));
        response.on("end", () => {
          const headers = new Headers();
          for (const [name, value] of Object.entries(response.headers)) {
            if (value === undefined) continue;
            for (const entry of Array.isArray(value) ? value : [value]) {
              headers.append(name, entry);
            }
          }
          reject(
            new HandshakeRejection(
              response.statusCode ?? 0,
              Buffer.concat(chunks).toString("utf8"),
              headers,
            ),
          );
        });
        response.on("error", reject);
      });
    });
  }

  send(text: string): void {
    this.socket.send(text);
  }

  next(timeoutMs = 3000): Promise<string> {
    const queued = this.messages.shift();
    if (queued !== undefined) return Promise.resolve(queued);
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        const index = this.waiters.indexOf(waiter);
        if (index >= 0) this.waiters.splice(index, 1);
        reject(new Error("timed out waiting for a message"));
      }, timeoutMs);
      const waiter = (text: string): void => {
        clearTimeout(timer);
        resolve(text);
      };
      this.waiters.push(waiter);
    });
  }

  close(): void {
    this.socket.close();
  }
}

interface FakeCdpCore extends CdpCoreAdapter {
  readonly sessions: Set<string>;
  readonly outbound: Array<{ readonly sessionId: string; readonly text: string }>;
  readonly closedSessions: number;
  wake(): void;
}

function createCdpCore(): FakeCdpCore {
  const sessions = new Set<string>();
  const outbound: Array<{ sessionId: string; text: string }> = [];
  const wakers: Array<() => void> = [];
  let armed = false;
  let closedSessions = 0;
  return {
    sessions,
    outbound,
    get closedSessions() {
      return closedSessions;
    },
    openSession(target?: string) {
      if (target === "404") return null;
      const sessionId = target === undefined ? "browser" : `page-${target}`;
      sessions.add(sessionId);
      return sessionId;
    },
    closeSession(sessionId: string) {
      if (sessions.delete(sessionId)) closedSessions += 1;
    },
    handleMessage(sessionId: string, text: string) {
      const message = JSON.parse(text);
      outbound.push({
        sessionId,
        text: JSON.stringify({ id: message.id, result: { method: message.method } }),
      });
      if (message.method === "Test.arm") armed = true;
    },
    takeOutbound() {
      return outbound.splice(0);
    },
    nextDeadline() {
      return armed ? 5 : null;
    },
    step() {
      if (!armed) return;
      armed = false;
      for (const sessionId of sessions) {
        outbound.push({ sessionId, text: JSON.stringify({ method: "Test.fired" }) });
      }
    },
    httpVersion(host: string) {
      return {
        Browser: "TinyBrowser/Test",
        "Protocol-Version": "1.3",
        webSocketDebuggerUrl: `ws://${host}/devtools/browser`,
      };
    },
    httpList(host: string) {
      return [
        {
          id: "7",
          type: "page",
          url: "about:blank",
          webSocketDebuggerUrl: `ws://${host}/devtools/page/7`,
        },
      ];
    },
    httpProtocol() {
      return { version: { major: "1", minor: "3" } };
    },
    onWake(listener: () => void) {
      wakers.push(listener);
      return () => {
        const index = wakers.indexOf(listener);
        if (index >= 0) wakers.splice(index, 1);
      };
    },
    wake() {
      for (const waker of [...wakers]) waker();
    },
  };
}

interface FakeWebDriverCore extends WebDriverCoreAdapter {
  readonly connections: Map<string, string | undefined>;
  readonly outbound: ReadonlyArray<unknown>;
  requestShutdown(): void;
  wake(): void;
}

function createWebDriverCore(): FakeWebDriverCore {
  const outbound: Array<
    | { tag: "http"; requestId: string; status: number; body: unknown }
    | { tag: "bidi"; connectionId: string; text: string }
    | { tag: "bidi-close"; connectionId: string }
  > = [];
  const connections = new Map<string, string | undefined>();
  const wakers: Array<() => void> = [];
  let sequence = 0;
  let pendingUrl = false;
  let steps = 0;
  let publish = false;
  let shutdown = false;
  return {
    connections,
    outbound,
    requestShutdown() {
      shutdown = true;
      for (const waker of [...wakers]) waker();
    },
    handleHttp(method: string, path: string, body: string) {
      if (method === "POST" && path === "/session") {
        return {
          tag: "reply",
          status: 200,
          body: { value: { sessionId: "s1", capabilities: {} } },
        };
      }
      if (method === "POST" && path === "/session/s1/url") {
        if (!body.includes("pending")) {
          return { tag: "reply", status: 200, body: { value: null } };
        }
        pendingUrl = true;
        steps = 0;
        return { tag: "pending", requestId: "url-1" };
      }
      return {
        tag: "reply",
        status: 404,
        body: {
          value: { error: "unknown command", message: path, stacktrace: "" },
        },
      };
    },
    handleBidi(connectionId: string, text: string) {
      const message = JSON.parse(text);
      if (message.method === "session.publish") {
        publish = true;
        outbound.push({
          tag: "bidi",
          connectionId,
          text: JSON.stringify({ id: message.id, result: {} }),
        });
        return;
      }
      if (message.method === "session.close") {
        outbound.push({
          tag: "bidi-close",
          connectionId,
        });
        return;
      }
      outbound.push({
        tag: "bidi",
        connectionId,
        text: JSON.stringify({ id: message.id, result: { ready: true } }),
      });
    },
    openBidi(initialSession?: string) {
      sequence += 1;
      const connectionId = `bidi-${sequence}`;
      connections.set(connectionId, initialSession);
      return connectionId;
    },
    closeBidi(connectionId: string) {
      connections.delete(connectionId);
    },
    hasSession(sessionId: string) {
      return sessionId === "s1";
    },
    shutdownRequested() {
      return shutdown;
    },
    takeOutbound() {
      return outbound.splice(0);
    },
    nextDeadline() {
      return pendingUrl || publish ? 5 : null;
    },
    step() {
      if (pendingUrl) {
        steps += 1;
        if (steps >= 2) {
          pendingUrl = false;
          outbound.push({
            tag: "http",
            requestId: "url-1",
            status: 200,
            body: { value: null },
          });
        }
        return;
      }
      if (publish) {
        publish = false;
        for (const connectionId of connections.keys()) {
          outbound.push({
            tag: "bidi",
            connectionId,
            text: JSON.stringify({ method: "session.subscribed", params: {} }),
          });
        }
      }
    },
    onWake(listener: () => void) {
      wakers.push(listener);
      return () => {
        const index = wakers.indexOf(listener);
        if (index >= 0) wakers.splice(index, 1);
      };
    },
    wake() {
      for (const waker of [...wakers]) waker();
    },
  };
}

function httpCall(
  base: string,
  path: string,
  options: { method?: string; headers?: Record<string, string>; body?: string } = {},
): Promise<{ status: number; headers: Headers; body: string }> {
  const url = new URL(`${base}${path}`);
  return new Promise((resolve, reject) => {
    const request = httpRequest(
      url,
      {
        method: options.method ?? "GET",
        // https://nodejs.org/api/http.html#requestoptions — the raw array form sends a header verbatim, including an empty Host
        headers: Object.entries({ host: url.host, ...options.headers }).flat(),
      },
      (response) => {
        const chunks: Array<Buffer> = [];
        response.on("data", (chunk: Buffer) => chunks.push(chunk));
        response.on("error", reject);
        response.on("end", () => {
          const headers = new Headers();
          for (const [name, value] of Object.entries(response.headers)) {
            if (value === undefined) continue;
            for (const entry of Array.isArray(value) ? value : [value]) {
              headers.append(name, entry);
            }
          }
          resolve({
            status: response.statusCode ?? 0,
            headers,
            body: Buffer.concat(chunks).toString("utf8"),
          });
        });
      },
    );
    request.on("error", reject);
    if (options.body !== undefined) request.write(options.body);
    request.end();
  });
}

function wsUrl(base: string, path: string): string {
  return `${base.replace("http://", "ws://")}${path}`;
}

async function expectConnectionRefused(url: string): Promise<void> {
  await waitUntil(
    "the WebDriver server to refuse connections",
    2_000,
    async () => {
      try {
        await httpCall(url, "/status", { headers: { connection: "close" } });
        return undefined;
      } catch {
        return true;
      }
    },
  );
}

interface GuardVector {
  readonly host: string | null;
  readonly headers: Readonly<Record<string, string>>;
  readonly expect: "allow" | GuardRejection;
}

const GUARD_VECTORS: ReadonlyArray<GuardVector> = (
  JSON.parse(
    readFileSync(
      new URL("../../../crates/server/testdata/loopback-guard.json", import.meta.url),
      "utf8",
    ),
  ) as { readonly cases: ReadonlyArray<GuardVector> }
).cases;

describe("loopbackRejection", () => {
  test("matches the shared Rust guard vectors", () => {
    expect(GUARD_VECTORS.length).toBeGreaterThan(0);
    for (const vector of GUARD_VECTORS) {
      const headers =
        vector.host === null ? vector.headers : { ...vector.headers, host: vector.host };
      const want = vector.expect === "allow" ? null : vector.expect;
      expect(loopbackRejection("/", headers), JSON.stringify(vector)).toBe(want);
    }
  });
});

describe("layerCdpRoutes", () => {
  test("serves the version, list, alias, and protocol endpoints", async () => {
    const server = await start(layerCdpRoutes(createCdpCore()));
    try {
      const version = await httpCall(server.url, "/json/version");
      expect(version.status).toBe(200);
      const parsed = JSON.parse(version.body);
      expect(parsed.Browser).toBe("TinyBrowser/Test");
      expect(parsed["Protocol-Version"]).toBe("1.3");
      expect(parsed.webSocketDebuggerUrl).toBe(`${wsUrl(server.url, "/devtools/browser")}`);

      const slash = await httpCall(server.url, "/json/version/");
      expect(slash.status).toBe(200);

      const list = await httpCall(server.url, "/json/list");
      expect(list.status).toBe(200);
      const pages = JSON.parse(list.body);
      expect(pages.length).toBe(1);
      expect(pages[0].webSocketDebuggerUrl).toBe(
        wsUrl(server.url, "/devtools/page/7"),
      );

      const alias = await httpCall(server.url, "/json");
      expect(JSON.parse(alias.body)).toEqual(pages);

      const protocol = await httpCall(server.url, "/json/protocol");
      expect(JSON.parse(protocol.body)).toEqual({
        version: { major: "1", minor: "3" },
      });
    } finally {
      await server.close();
    }
  });

  test("answers 404 and 405 for other paths and methods", async () => {
    const server = await start(layerCdpRoutes(createCdpCore()));
    try {
      const missing = await httpCall(server.url, "/missing");
      expect(missing.status).toBe(404);
      expect(missing.body).toBe("not found");

      const head = await httpCall(server.url, "/json/version", { method: "HEAD" });
      expect(head.status).toBe(200);

      const rejected = await httpCall(server.url, "/json/version", {
        method: "POST",
      });
      expect(rejected.status).toBe(405);
      expect(rejected.headers.get("allow")).toBe("GET,HEAD");
    } finally {
      await server.close();
    }
  });

  test("rejects rebinding hosts, origins, and browser fetch metadata", async () => {
    const server = await start(layerCdpRoutes(createCdpCore()));
    try {
      const host = await httpCall(server.url, "/json/version", {
        headers: { host: "evil.example" },
      });
      expect(host.status).toBe(403);
      expect(host.body).toBe("non-loopback Host header rejected");
      expect(host.headers.get("cache-control")).toBe("no-cache");

      const origin = await httpCall(server.url, "/json/version", {
        headers: { origin: "http://evil.example" },
      });
      expect(origin.status).toBe(403);
      expect(origin.body).toBe("Origin header rejected");

      const site = await httpCall(server.url, "/json/version", {
        headers: { "sec-fetch-site": "cross-site" },
      });
      expect(site.status).toBe(403);
      expect(site.body).toBe("Sec-Fetch-* header rejected");

      const user = await httpCall(server.url, "/json/version", {
        headers: { "sec-fetch-user": "?1" },
      });
      expect(user.status).toBe(403);

      const mode = await httpCall(server.url, "/json/version", {
        headers: { "sec-fetch-mode": "navigate" },
      });
      expect(mode.status).toBe(403);

      const none = await httpCall(server.url, "/json/version", {
        headers: {
          "sec-fetch-site": "none",
          "sec-fetch-mode": "cors",
          "sec-fetch-dest": "empty",
        },
      });
      expect(none.status).toBe(200);

      const shortLoopback = await httpCall(server.url, "/json/version", {
        headers: { host: "127.1" },
      });
      expect(shortLoopback.status).toBe(200);

      const emptyHost = await httpCall(server.url, "/json/version", {
        headers: { host: "" },
      });
      expect(emptyHost.status).toBe(403);

      const badPort = await httpCall(server.url, "/json/version", {
        headers: { host: "localhost:99999" },
      });
      expect(badPort.status).toBe(403);

      const userinfo = await httpCall(server.url, "/json/version", {
        headers: { host: "evil.example@127.0.0.1" },
      });
      expect(userinfo.status).toBe(403);
    } finally {
      await server.close();
    }
  });

  test("validates page targets and plain HTTP access to the websocket paths", async () => {
    const server = await start(layerCdpRoutes(createCdpCore()));
    try {
      const invalid = await httpCall(server.url, "/devtools/page/abc");
      expect(invalid.status).toBe(400);
      expect(invalid.body).toBe("invalid page target");

      const unknown = await httpCall(server.url, "/devtools/page/404");
      expect(unknown.status).toBe(404);
      expect(unknown.body).toBe("unknown page target");

      const browser = await httpCall(server.url, "/devtools/browser");
      expect(browser.status).toBe(400);
      expect(browser.body).toBe("not a websocket request");

      const versionUpgrade = await httpCall(server.url, "/json/version", {
        headers: { upgrade: "websocket", connection: "Upgrade" },
      });
      expect(versionUpgrade.status).toBe(400);
      expect(versionUpgrade.body).toBe("not a websocket request");
    } finally {
      await server.close();
    }
  });

  test("rejects websocket upgrades from a rebinding host", async () => {
    const server = await start(layerCdpRoutes(createCdpCore()));
    try {
      const host = await openFailure(wsUrl(server.url, "/devtools/browser"), {
        host: "evil.example",
      });
      expect(host.status).toBe(403);
      expect(host.body).toBe("non-loopback Host header rejected");

      const origin = await openFailure(wsUrl(server.url, "/devtools/browser"), {
        origin: "http://evil.example",
      });
      expect(origin.status).toBe(403);
      expect(origin.body).toBe("Origin header rejected");

      const site = await openFailure(wsUrl(server.url, "/devtools/browser"), {
        "sec-fetch-site": "cross-site",
      });
      expect(site.status).toBe(403);
      expect(site.body).toBe("Sec-Fetch-* header rejected");
    } finally {
      await server.close();
    }
  });

  test("rejects upgrades for invalid and unknown page targets", async () => {
    const server = await start(layerCdpRoutes(createCdpCore()));
    try {
      const invalid = await openFailure(wsUrl(server.url, "/devtools/page/abc"));
      expect(invalid.status).toBe(400);
      expect(invalid.body).toBe("invalid page target");

      const unknown = await openFailure(wsUrl(server.url, "/devtools/page/404"));
      expect(unknown.status).toBe(404);
      expect(unknown.body).toBe("unknown page target");
    } finally {
      await server.close();
    }
  });

  test("runs a CDP session over a websocket", async () => {
    const core = createCdpCore();
    const server = await start(layerCdpRoutes(core));
    try {
      const client = await Client.open(wsUrl(server.url, "/devtools/browser"));
      client.send(JSON.stringify({ id: 1, method: "Runtime.evaluate" }));
      expect(JSON.parse(await client.next())).toEqual({
        id: 1,
        result: { method: "Runtime.evaluate" },
      });

      client.send(JSON.stringify({ id: 2, method: "Test.arm" }));
      let fired = false;
      for (let index = 0; index < 3 && !fired; index += 1) {
        const message = JSON.parse(await client.next());
        if (message.method === "Test.fired") fired = true;
      }
      expect(fired).toBe(true);

      client.close();
      expect((await client.closed).code).toBe(1005);
      await waitUntil(
        "the closed CDP session",
        2_000,
        () => core.closedSessions === 1 ? true : undefined,
      );
    } finally {
      await server.close();
    }
  });

  test("opens a page session and answers its commands", async () => {
    const core = createCdpCore();
    const server = await start(layerCdpRoutes(core));
    try {
      const client = await Client.open(wsUrl(server.url, "/devtools/page/7"));
      client.send(JSON.stringify({ id: 5, method: "Page.navigate" }));
      expect(JSON.parse(await client.next())).toEqual({
        id: 5,
        result: { method: "Page.navigate" },
      });
      expect(core.sessions.has("page-7")).toBe(true);
      client.close();
      await client.closed;
      await waitUntil(
        "the closed page session",
        2_000,
        () => core.sessions.has("page-7") ? undefined : true,
      );
    } finally {
      await server.close();
    }
  });
});

describe("layerWebDriverRoutes", () => {
  test("answers classic commands, including a step-driven pending reply", async () => {
    const server = await start(layerWebDriverRoutes(createWebDriverCore()));
    try {
      const created = await httpCall(server.url, "/session", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: "{}",
      });
      expect(created.status).toBe(200);
      expect(created.headers.get("cache-control")).toBe("no-cache");
      expect(JSON.parse(created.body).value.sessionId).toBe("s1");

      const immediate = await httpCall(server.url, "/session/s1/url", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ url: "about:blank" }),
      });
      expect(immediate.status).toBe(200);
      expect(JSON.parse(immediate.body).value).toBeNull();

      const pending = await httpCall(server.url, "/session/s1/url", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ url: "pending" }),
      });
      expect(pending.status).toBe(200);
      expect(JSON.parse(pending.body).value).toBeNull();

      const unknown = await httpCall(server.url, "/session/s1/title");
      expect(unknown.status).toBe(404);
      expect(JSON.parse(unknown.body).value.error).toBe("unknown command");
    } finally {
      await server.close();
    }
  });

  test("rejects non-JSON and oversized request bodies", async () => {
    const server = await start(
      layerWebDriverRoutes(createWebDriverCore(), { maxBodyBytes: 64 }),
    );
    try {
      const media = await httpCall(server.url, "/session", {
        method: "POST",
        headers: { "content-type": "text/plain" },
        body: "{}",
      });
      expect(media.status).toBe(415);
      expect(media.body).toBe("Content-Type must be application/json");

      const oversized = await httpCall(server.url, "/session", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: "x".repeat(4096),
      });
      expect(oversized.status).toBe(413);
      expect(oversized.body).toBe("request body too large");
    } finally {
      await server.close();
    }
  });

  test("enforces the guards on classic HTTP", async () => {
    const server = await start(layerWebDriverRoutes(createWebDriverCore()));
    try {
      const host = await httpCall(server.url, "/status", {
        headers: { host: "evil.example" },
      });
      expect(host.status).toBe(403);
      expect(host.body).toBe("non-loopback Host header rejected");
      expect(host.headers.get("cache-control")).toBe("no-cache");

      const origin = await httpCall(server.url, "/status", {
        headers: { origin: "http://evil.example" },
      });
      expect(origin.status).toBe(403);
      expect(origin.body).toBe("Origin header rejected");

      const site = await httpCall(server.url, "/status", {
        headers: { "sec-fetch-site": "cross-site" },
      });
      expect(site.status).toBe(403);
      expect(site.body).toBe("Sec-Fetch-* header rejected");

      const upgrade = await openFailure(wsUrl(server.url, "/session"), {
        host: "evil.example",
      });
      expect(upgrade.status).toBe(403);
      expect(upgrade.body).toBe("non-loopback Host header rejected");
      expect(upgrade.headers.get("cache-control")).toBe("no-cache");

      const originUpgrade = await openFailure(wsUrl(server.url, "/session"), {
        origin: "http://evil.example",
      });
      expect(originUpgrade.status).toBe(403);
      expect(originUpgrade.body).toBe("Origin header rejected");
    } finally {
      await server.close();
    }
  });

  test("rejects unknown BiDi paths and unknown sessions", async () => {
    const server = await start(layerWebDriverRoutes(createWebDriverCore()));
    try {
      const path = await httpCall(server.url, "/nope", {
        headers: { upgrade: "websocket", connection: "Upgrade" },
      });
      expect(path.status).toBe(404);
      expect(path.body).toBe("unknown WebDriver BiDi endpoint");

      const unknownPath = await openFailure(wsUrl(server.url, "/nope"));
      expect(unknownPath.status).toBe(404);
      expect(unknownPath.body).toBe("unknown WebDriver BiDi endpoint");

      const session = await openFailure(wsUrl(server.url, "/session/nope"));
      expect(session.status).toBe(404);
      expect(JSON.parse(session.body)).toEqual({
        value: {
          error: "invalid session id",
          message: "nope",
          stacktrace: "",
        },
      });
      expect(session.headers.get("cache-control")).toBe("no-cache");

      const attached = await httpCall(server.url, "/session/nope");
      expect(attached.status).toBe(404);
      expect(JSON.parse(attached.body).value.error).toBe("unknown command");
    } finally {
      await server.close();
    }
  });

  test("round-trips BiDi text frames, events, and a server-initiated close", async () => {
    const server = await start(layerWebDriverRoutes(createWebDriverCore()));
    try {
      const standalone = await Client.open(wsUrl(server.url, "/session"));
      standalone.send(JSON.stringify({ id: 1, method: "session.status" }));
      expect(JSON.parse(await standalone.next())).toEqual({
        id: 1,
        result: { ready: true },
      });

      standalone.send(JSON.stringify({ id: 2, method: "session.publish" }));
      expect(JSON.parse(await standalone.next())).toEqual({ id: 2, result: {} });
      expect(JSON.parse(await standalone.next()).method).toBe("session.subscribed");

      standalone.send(JSON.stringify({ id: 3, method: "session.close" }));
      expect((await standalone.closed).code).toBe(1000);

      const attached = await Client.open(wsUrl(server.url, "/session/s1"));
      attached.send(JSON.stringify({ id: 4, method: "browsingContext.getTree" }));
      expect(JSON.parse(await attached.next())).toEqual({
        id: 4,
        result: { ready: true },
      });
      attached.close();
      await attached.closed;
    } finally {
      await server.close();
    }
  });

  test("signals shutdown when the engine asks for it", async () => {
    const core = createWebDriverCore();
    const layer = HttpRouter.serve(
      layerWebDriverRoutes(core),
      QUIET,
    ).pipe(
      Layer.provideMerge(
        NodeHttpServer.layer(() => createServer(), serverOptions()),
      ),
    );
    const runtime = ManagedRuntime.make(layer);
    try {
      const serving = await runtime.runPromise(WebDriverServing);
      const awaited = runtime.runPromise(serving.stopped);
      core.requestShutdown();
      await expect(awaited).resolves.toBeUndefined();
    } finally {
      await runtime.dispose();
    }
  });
});

describe("Promise server handles", () => {
  test("serveCdp advertises the bound address and closes", async () => {
    const core = createCdpCore();
    const cdp = await serveCdp(core, { maxMessageBytes: 128 });
    try {
      expect(cdp.url).toMatch(/^http:\/\/127\.0\.0\.1:\d+$/);
      expect(cdp.wsEndpoint).toBe(`${wsUrl(cdp.url, "/devtools/browser")}`);
      expect(cdp.port).toBeGreaterThan(0);

      const client = await Client.open(cdp.wsEndpoint);
      client.send(JSON.stringify({ id: 1, method: "Runtime.evaluate" }));
      expect(JSON.parse(await client.next()).id).toBe(1);

      client.send("x".repeat(4096));
      const closed = await client.closed;
      expect(closed.code).toBe(1009);
    } finally {
      await cdp.close();
      await cdp.close();
    }
  });

  test("serveWebDriver answers classic and BiDi traffic", async () => {
    const driver = await serveWebDriver(createWebDriverCore());
    try {
      const status = await httpCall(driver.url, "/status");
      expect(status.status).toBe(404);
      expect(JSON.parse(status.body).value.error).toBe("unknown command");

      const client = await Client.open(wsUrl(driver.url, "/session"));
      client.send(JSON.stringify({ id: 9, method: "session.status" }));
      expect(JSON.parse(await client.next()).result.ready).toBe(true);
      client.close();
      await client.closed;
    } finally {
      await driver.close();
      await driver.close();
    }
  });

  test("serveWebDriver closes itself when the engine asks to stop", async () => {
    const core = createWebDriverCore();
    const driver = await serveWebDriver(core);
    core.requestShutdown();
    await expectConnectionRefused(driver.url);
    await driver.close();
  });
});
