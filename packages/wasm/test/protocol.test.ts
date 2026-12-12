import { describe, expect, test } from "bun:test";

import {
  createTinyBrowser,
  type CdpOutboundMessage,
  type CoreModuleLoader,
  type FetchOutcome,
  type RawCdpSession,
  type RawEngine,
  type RawWebDriverClassicResult,
  type RawWebDriverCore,
  type RawWebDriverOutbound,
  type Transport,
} from "../src/index";
import { createMockEngine, createMockState, MockBrowser } from "./mock-engine";
import { resourceDispose } from "../src/types";

interface ProtocolState {
  cdpTargets: Array<bigint | undefined>;
  cdpSessions: FakeCdpSession[];
  cdpDisposed: number;
  steps: number;
  webDriverBaseUrls: Array<string | undefined>;
  webDriverCores: FakeWebDriverCore[];
  webDriverDisposed: number;
}

const idleModuleLoader: CoreModuleLoader = () => {
  throw new Error("the protocol fake does not load core modules");
};

function okOutcome(): FetchOutcome {
  return {
    tag: "ok",
    val: { status: 204, http2: false, headers: [], body: new Uint8Array(0) },
  };
}

function idleTransport(): Transport {
  return { exchange: async () => okOutcome() };
}

class FakeCdpSession implements RawCdpSession {
  readonly targetTab: bigint | undefined;
  readonly state: ProtocolState;
  readonly inbound: string[] = [];
  readonly pending: string[] = [];
  deadline: bigint | undefined;
  stepResult: bigint | undefined;
  failOnClose = false;
  disposed = false;

  constructor(state: ProtocolState, targetTab: bigint | undefined) {
    this.state = state;
    this.targetTab = targetTab;
    if (targetTab === 404n) throw new Error("unknown tab");
  }

  handleMessage(text: string): void {
    this.inbound.push(text);
    if (text === "fail") throw new Error("the CDP session is closed");
  }

  takeOutbound(): string[] {
    return this.pending.splice(0, this.pending.length);
  }

  nextDeadline(): bigint | undefined {
    return this.deadline;
  }

  step(): bigint | undefined {
    return this.stepResult;
  }

  [resourceDispose](): void {
    this.disposed = true;
    this.state.cdpDisposed += 1;
  }
}

class FakeWebDriverCore implements RawWebDriverCore {
  readonly state: ProtocolState;
  readonly wsBaseUrl: string | undefined;
  readonly inbound: Array<{ connectionId: bigint; text: string }> = [];
  readonly closed: bigint[] = [];
  queued: RawWebDriverOutbound[] = [];
  classic: (method: string, path: string, body: string) => RawWebDriverClassicResult =
    () => ({ tag: "immediate", val: { status: 200, body: '{"value":null}' } });
  deadline: bigint | undefined;
  shutdown = false;
  disposed = false;

  constructor(state: ProtocolState, wsBaseUrl: string | undefined) {
    this.state = state;
    this.wsBaseUrl = wsBaseUrl;
  }

  handleClassic(
    method: string,
    path: string,
    body: string,
  ): RawWebDriverClassicResult {
    return this.classic(method, path, body);
  }

  hasSession(sessionId: string): boolean {
    return sessionId === "s1";
  }

  openBidi(sessionId?: string): bigint {
    return sessionId === undefined ? 1n : 2n;
  }

  closeBidi(connectionId: bigint): void {
    this.closed.push(connectionId);
  }

  handleBidi(connectionId: bigint, text: string): void {
    this.inbound.push({ connectionId, text });
  }

  takeOutbound(): RawWebDriverOutbound[] {
    return this.queued.splice(0, this.queued.length);
  }

  shutdownRequested(): boolean {
    return this.shutdown;
  }

  nextDeadline(): bigint | undefined {
    return this.deadline;
  }

  step(): bigint | undefined {
    return undefined;
  }

  [resourceDispose](): void {
    this.disposed = true;
    this.state.webDriverDisposed += 1;
  }
}

function createProtocolState(): ProtocolState {
  return {
    cdpTargets: [],
    cdpSessions: [],
    cdpDisposed: 0,
    steps: 0,
    webDriverBaseUrls: [],
    webDriverCores: [],
    webDriverDisposed: 0,
  };
}

function createProtocolEngine(state: ProtocolState): RawEngine {
  return {
    Browser: class extends MockBrowser {
      constructor() {
        super(createMockState(), {
          profile: "default",
          resolve: [],
          tlsCa: [],
          logLevel: "info",
          extensionTestApi: false,
          allowUserScripts: false,
        });
      }

      override step(): bigint | undefined {
        state.steps += 1;
        return 7n;
      }

      override cdpJsonVersion(wsHost: string): string {
        return JSON.stringify({
          Browser: "TinyBrowser/Test",
          "Protocol-Version": "1.3",
          webSocketDebuggerUrl: `ws://${wsHost}/devtools/browser`,
        });
      }

      override cdpJsonList(wsHost: string): string {
        return JSON.stringify([
          {
            id: "1",
            type: "page",
            url: "about:blank",
            webSocketDebuggerUrl: `ws://${wsHost}/devtools/page/1`,
          },
        ]);
      }

      override cdpJsonProtocol(): string {
        return JSON.stringify({ version: { major: "1", minor: "3" } });
      }

      override createCdpSession(targetTab?: bigint): RawCdpSession {
        const session = new FakeCdpSession(state, targetTab);
        state.cdpTargets.push(targetTab);
        state.cdpSessions.push(session);
        return session;
      }

      override createWebdriverCore(wsBaseUrl?: string): RawWebDriverCore {
        const core = new FakeWebDriverCore(state, wsBaseUrl);
        state.webDriverBaseUrls.push(wsBaseUrl);
        state.webDriverCores.push(core);
        return core;
      }
    },
  };
}

async function createProtocolBrowser(): Promise<{
  browser: Awaited<ReturnType<typeof createTinyBrowser>>;
  state: ProtocolState;
}> {
  const state = createProtocolState();
  const engine = createProtocolEngine(state);
  const browser = await createTinyBrowser({
    instantiate: async () => ({ engine }),
    module: idleModuleLoader,
    transport: idleTransport(),
  });
  return { browser, state };
}

describe("transport-free CDP adapter", () => {
  test("maps browser commands to the engine protocol surface", async () => {
    const { browser } = await createProtocolBrowser();
    try {
      expect(browser.step()).toBe(7n);
      expect(JSON.parse(browser.cdpJsonVersion("127.0.0.1:1"))).toMatchObject({
        webSocketDebuggerUrl: "ws://127.0.0.1:1/devtools/browser",
      });
      expect(JSON.parse(browser.cdpJsonList("127.0.0.1:1"))).toHaveLength(1);
      expect(JSON.parse(browser.cdpJsonProtocol())).toEqual({
        version: { major: "1", minor: "3" },
      });
    } finally {
      browser.dispose();
    }
  });

  test("opens one session per target and rejects unknown targets", async () => {
    const { browser, state } = await createProtocolBrowser();
    try {
      const adapter = browser.createCdpAdapter();
      const browserSession = adapter.openSession();
      const pageSession = adapter.openSession("1");
      expect(browserSession).toBe("cdp-1");
      expect(pageSession).toBe("cdp-2");
      expect(state.cdpTargets).toEqual([undefined, 1n]);
      expect(adapter.openSession("01")).toBe("cdp-3");
      expect(adapter.openSession("+2")).toBe("cdp-4");
      expect(adapter.openSession("404")).toBeNull();
      expect(adapter.openSession("nope")).toBeNull();
      expect(adapter.openSession("18446744073709551616")).toBeNull();
    } finally {
      browser.dispose();
    }
  });

  test("routes messages, outbound text, deadlines, and engine steps", async () => {
    const { browser, state } = await createProtocolBrowser();
    try {
      const adapter = browser.createCdpAdapter();
      const browserSession = adapter.openSession();
      const pageSession = adapter.openSession("1");
      expect(browserSession).not.toBeNull();
      expect(pageSession).not.toBeNull();
      adapter.handleMessage(browserSession ?? "", "ping");
      expect(state.cdpSessions[0]?.inbound).toEqual(["ping"]);

      state.cdpSessions[1]?.pending.push("from-page");
      state.cdpSessions[0]?.pending.push("from-browser");
      expect(adapter.takeOutbound()).toEqual<CdpOutboundMessage[]>([
        { sessionId: browserSession ?? "", text: "from-browser" },
        { sessionId: pageSession ?? "", text: "from-page" },
      ]);

      state.cdpSessions[0]!.deadline = 30n;
      state.cdpSessions[1]!.deadline = 10n;
      expect(adapter.nextDeadline()).toBe(10);
      state.cdpSessions[1]!.deadline = undefined;
      expect(adapter.nextDeadline()).toBe(30);
      state.cdpSessions[0]!.deadline = undefined;
      expect(adapter.nextDeadline()).toBeNull();

      adapter.step();
      expect(state.steps).toBe(1);
    } finally {
      browser.dispose();
    }
  });

  test("drops a session the core closed and disposes the rest", async () => {
    const { browser, state } = await createProtocolBrowser();
    const adapter = browser.createCdpAdapter();
    const sessionId = adapter.openSession();
    adapter.handleMessage(sessionId ?? "", "fail");
    expect(state.cdpSessions[0]?.disposed).toBe(true);
    expect(adapter.takeOutbound()).toEqual([]);
    expect(adapter.openSession()).toBe("cdp-2");
    adapter.dispose();
    expect(state.cdpDisposed).toBe(2);
    expect(adapter.nextDeadline()).toBeNull();
    browser.dispose();
  });

  test("serves JSON text through the adapter", async () => {
    const { browser, state } = await createProtocolBrowser();
    try {
      const adapter = browser.createCdpAdapter();
      expect(adapter.httpVersion("h")).toMatchObject({ "Protocol-Version": "1.3" });
      expect(adapter.httpList("h")).toHaveLength(1);
      expect(adapter.httpProtocol()).toEqual({ version: { major: "1", minor: "3" } });
      expect(state.cdpSessions).toHaveLength(0);
    } finally {
      browser.dispose();
    }
  });
});

describe("transport-free WebDriver adapter", () => {
  test("creates the core with the advertised base URL", async () => {
    const { browser, state } = await createProtocolBrowser();
    try {
      const adapter = browser.createWebDriverAdapter("ws://127.0.0.1:9");
      expect(state.webDriverBaseUrls).toEqual(["ws://127.0.0.1:9"]);
      expect(adapter.hasSession("s1")).toBe(true);
      expect(adapter.hasSession("s2")).toBe(false);
      expect(adapter.openBidi("s1")).toBe("2");
      expect(adapter.openBidi()).toBe("1");
      adapter.handleBidi("2", "hello");
      expect(state.webDriverCores[0]?.inbound).toEqual([
        { connectionId: 2n, text: "hello" },
      ]);
      adapter.closeBidi("2");
      expect(state.webDriverCores[0]?.closed).toEqual([2n]);
    } finally {
      browser.dispose();
    }
  });

  test("maps immediate, pending, and outbound messages", async () => {
    const { browser, state } = await createProtocolBrowser();
    const adapter = browser.createWebDriverAdapter();
    const core = state.webDriverCores[0];
    try {
      expect(adapter.handleHttp("POST", "/session", "{}")).toEqual({
        tag: "reply",
        status: 200,
        body: { value: null },
      });
      core!.classic = () => ({ tag: "pending", val: 5n });
      expect(adapter.handleHttp("POST", "/session/s1/url", "{}")).toEqual({
        tag: "pending",
        requestId: "5",
      });

      core!.queued.push(
        { tag: "http", val: [5n, 201, '{"value":{"url":"about:blank"}}'] },
        { tag: "bidi", val: [2n, '{"id":1}'] },
        { tag: "bidi-close", val: 2n },
      );
      expect(adapter.takeOutbound()).toEqual([
        {
          tag: "http",
          requestId: "5",
          status: 201,
          body: { value: { url: "about:blank" } },
        },
        { tag: "bidi", connectionId: "2", text: '{"id":1}' },
        { tag: "bidi-close", connectionId: "2" },
      ]);

      core!.deadline = 12n;
      expect(adapter.nextDeadline()).toBe(12);
      core!.deadline = undefined;
      expect(adapter.nextDeadline()).toBeNull();

      core!.shutdown = true;
      expect(adapter.shutdownRequested()).toBe(true);
    } finally {
      browser.dispose();
    }
  });

  test("disposing the adapter disposes the core once", async () => {
    const { browser, state } = await createProtocolBrowser();
    const adapter = browser.createWebDriverAdapter();
    adapter.dispose();
    adapter.dispose();
    browser.dispose();
    expect(state.webDriverDisposed).toBe(1);
  });
});

describe("protocol surface guard", () => {
  test("reports a browser resource without the protocol methods", async () => {
    const incomplete: RawEngine = {
      Browser: class {
        constructor(_options: unknown) {}
      } as unknown as RawEngine["Browser"],
    };
    const browser = await createTinyBrowser({
      instantiate: async () => ({ engine: incomplete }),
      module: idleModuleLoader,
      transport: idleTransport(),
    });
    try {
      expect(() => browser.step()).toThrow(
        "does not expose createCdpSession on its browser resource",
      );
      expect(() => browser.createCdpSession()).toThrow(
        "does not expose createCdpSession on its browser resource",
      );
      expect(() => browser.cdpJsonVersion("h")).toThrow(
        "does not expose createCdpSession on its browser resource",
      );
    } finally {
      browser.dispose();
    }
  });

  test("public session and core wrappers reject use after dispose", async () => {
    const { browser } = await createProtocolBrowser();
    const session = browser.createCdpSession(3n);
    expect(session.step()).toBeNull();
    session.dispose();
    expect(session.isDisposed()).toBe(true);
    expect(() => session.takeOutbound()).toThrow("CdpSession is disposed");

    const core = browser.createWebDriverSession("ws://h");
    expect(core.hasSession("s1")).toBe(true);
    core.dispose();
    expect(core.isDisposed()).toBe(true);
    expect(() => core.shutdownRequested()).toThrow("WebDriverCore is disposed");
    browser.dispose();
  });
});
