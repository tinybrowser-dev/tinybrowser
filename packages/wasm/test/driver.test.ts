import { describe, test, expect } from "vitest";

import {
  BrowserDisposedError,
  DomNodeError,
  ExtensionInstallError,
  storageStateToWit,
  tabStateToWit,
} from "../src/index";
import type {
  NodeHandle,
  RawBrowserOptions,
  StorageState,
  TabState,
  TinyBrowserOptions,
} from "../src/index";
import {
  abortableDelayedNetwork,
  createBrowser,
  delayedNetwork,
  hangingNetwork,
  launchBrowser,
} from "./browser-harness";
import type { MockUserContext} from "./mock-engine";
import { createMockModule, MockTab } from "./mock-engine";
import { waitUntil } from "./test-support";

describe("browser options", () => {
  type BrowserOptions = Partial<
    Omit<TinyBrowserOptions, "instantiate" | "module" | "transport">
  >;
  const cases: ReadonlyArray<{
    name: string;
    options: BrowserOptions;
    expected: RawBrowserOptions;
  }> = [
    {
      name: "explicit options",
      options: {
        profile: "work",
        userAgent: "test-agent/1.0",
        resolve: ["example.test=127.0.0.1"],
        rendererRequestTimeoutMs: 2_500,
      },
      expected: {
        profile: "work",
        userAgent: "test-agent/1.0",
        resolve: ["example.test=127.0.0.1"],
        tlsCa: [],
        logLevel: "info",
        rendererRequestTimeoutMs: 2_500n,
        extensionTestApi: false,
        allowUserScripts: false,
      },
    },
    {
      name: "defaults",
      options: {},
      expected: {
        profile: "default",
        resolve: [],
        tlsCa: [],
        logLevel: "info",
        extensionTestApi: false,
        allowUserScripts: false,
      },
    },
    {
      name: "a service worker idle timeout",
      options: { serviceWorkerIdleTimeoutMs: 1_200 },
      expected: {
        profile: "default",
        resolve: [],
        tlsCa: [],
        logLevel: "info",
        serviceWorkerIdleTimeoutMs: 1_200n,
        extensionTestApi: false,
        allowUserScripts: false,
      },
    },
    {
      name: "the user scripts toggle",
      options: { allowUserScripts: true },
      expected: {
        profile: "default",
        resolve: [],
        tlsCa: [],
        logLevel: "info",
        extensionTestApi: false,
        allowUserScripts: true,
      },
    },
  ];

  test("passes browser options to the resource", async () => {
    for (const { name, options, expected } of cases) {
      const module = createMockModule();
      const browser = await launchBrowser(module.instantiate, options);
      expect(module.state.browserOptions, name).toEqual([expected]);
      browser.dispose();
    }
  });

  test("rejects an identity together with a user agent before instantiation", async () => {
    let instantiated = false;
    await expect(
      launchBrowser(async () => {
        instantiated = true;
        throw new Error("must not instantiate");
      }, {
        identity: "chrome",
        userAgent: "test-agent/1.0",
      }),
    ).rejects.toThrow("identity and userAgent cannot be used together");
    expect(instantiated).toBe(false);
  });

  test("rejects a non-positive renderer timeout before instantiation", async () => {
    await expect(
      launchBrowser(async () => {
        throw new Error("must not instantiate");
      }, { rendererRequestTimeoutMs: 0 }),
    ).rejects.toThrow("rendererRequestTimeoutMs must be a positive safe integer");
  });

  test("rejects a non-positive service worker idle timeout before instantiation", async () => {
    await expect(
      launchBrowser(async () => {
        throw new Error("must not instantiate");
      }, { serviceWorkerIdleTimeoutMs: 0 }),
    ).rejects.toThrow(
      "serviceWorkerIdleTimeoutMs must be a positive safe integer",
    );
  });
});

describe("driver navigation", () => {
  test("pumps a new tab until load", async () => {
    const { browser, module } = await createBrowser();
    const context = browser.createUserContext({
      identity: { userAgent: "test-agent" },
    });
    const tab = context.createTab();

    const result = await tab.navigate("https://example.com/");

    expect(result.ok).toBe(true);
    expect(result.reason).toBe("load");
    expect(result.url).toBe("https://example.com/");
    expect(result.steps).toBeGreaterThan(0);
    expect(context.userAgent()).toBe("test-agent");
    expect(module.state.tabs).toHaveLength(1);

    browser.dispose();
  });

  test("settles a fragment navigation and delivers its queued events", async () => {
    const { browser } = await createBrowser({ gotoFragment: true });
    const tab = browser
      .createUserContext()
      .createTab();
    const tags: string[] = [];
    tab.setEventListener((event) => {
      tags.push(event.event.tag);
    });

    const result = await tab.navigate("https://example.com/page#fragment");

    expect(result.ok).toBe(true);
    expect(result.reason).toBe("fragment");
    expect(result.url).toBe("https://example.com/page#fragment");
    expect(result.steps).toBeGreaterThan(0);
    expect(tags).toContain("history-updated");

    browser.dispose();
  });

  test("drains stale document events before a fresh navigation", async () => {
    const { browser, module } = await createBrowser({ staleEvents: true });
    const tab = browser
      .createUserContext()
      .createTab();

    await tab.navigate("https://example.com/");

    expect(module.state.gotoSawPendingEvents).toBe(false);
    browser.dispose();
  });

  test("reports the last navigation response and clears it on mount", async () => {
    const headers = [
      { name: "content-type", value: "text/html" },
      { name: "x-trace", value: "abc" },
    ];
    const { browser } = await createBrowser({
      response: { status: 201, headers },
    });
    const tab = browser
      .createUserContext()
      .createTab();

    expect(tab.lastResponse()).toBeNull();

    const result = await tab.navigate("https://example.com/");

    expect(result.ok).toBe(true);
    expect(result.status).toBe(201);
    expect(result.headers).toEqual(headers);
    expect(tab.lastResponse()).toEqual({
      url: "https://example.com/",
      status: 201,
      headers,
    });

    const mounted = await tab.setContent("<p>local</p>", "https://example.com/local");

    expect(mounted.ok).toBe(true);
    expect(mounted.status).toBeUndefined();
    expect(mounted.headers).toBeUndefined();
    expect(tab.lastResponse()).toBeNull();
    browser.dispose();
  });

  test("can stop at DOMContentLoaded", async () => {
    const { browser } = await createBrowser();
    const tab = browser
      .createUserContext()
      .createTab();

    const result = await tab.navigate("https://example.com/", {
      waitUntil: "domcontentloaded",
    });

    expect(result.reason).toBe("domcontentloaded");
    expect(result.ok).toBe(true);
    browser.dispose();
  });

  test("waits for an in-flight fetch before load settles", async () => {
    const { browser, module } = await createBrowser({ network: true });
    const tab = browser
      .createUserContext()
      .createTab();

    const result = await tab.navigate("https://example.com/");

    expect(result.reason).toBe("load");
    expect(module.state.startFetchCalls).toHaveLength(1);
    expect(module.state.completions).toHaveLength(1);
    expect(browser.bridge.inFlightFor(tab.owner())).toBe(0);
    browser.dispose();
  });

  test("reports networkidle after a quiet network window", async () => {
    const { browser } = await createBrowser({ network: true });
    const tab = browser
      .createUserContext()
      .createTab();
    await tab.navigate("https://example.com/");

    const idle = await tab.waitForIdle({
      waitUntil: "networkidle",
      timeoutMs: 3_000,
    });

    expect(idle.ok).toBe(true);
    expect(idle.reason).toBe("networkidle");
    browser.dispose();
  });

  test("reports quiet when load happened before the idle pump", async () => {
    const { browser } = await createBrowser();
    const tab = browser
      .createUserContext()
      .createTab();
    await tab.navigate("https://example.com/");

    const idle = await tab.waitForIdle({ timeoutMs: 2_000 });

    expect(idle.ok).toBe(true);
    expect(idle.reason).toBe("quiet");
    browser.dispose();
  });

  test("a timeout stops the pump without cancelling its navigation fetch", async () => {
    let aborted = false;
    const { browser, module } = await createBrowser(
      { network: true, neverLoad: true, stepDelay: 5n },
      { network: hangingNetwork(() => { aborted = true; }) },
    );
    const tab = browser
      .createUserContext()
      .createTab();
    const owner = tab.owner();

    const result = await tab.navigate("https://example.com/", { timeoutMs: 25 });

    expect(result.ok).toBe(false);
    expect(result.reason).toBe("timeout");
    expect(aborted).toBe(false);
    expect(browser.bridge.inFlightFor(owner)).toBe(1);
    expect(module.state.cancelFetchCalls).toEqual([]);

    browser.dispose();
    await waitUntil(
      "the aborted fetch to settle",
      1_000,
      () => aborted && browser.bridge.inFlightFor(owner) === 0 ? true : undefined,
    );
  });

  test("an AbortSignal stops the pump without cancelling its navigation fetch", async () => {
    let aborted = false;
    const { browser, module } = await createBrowser(
      { network: true, neverLoad: true, stepDelay: 5n },
      { network: hangingNetwork(() => { aborted = true; }) },
    );
    const tab = browser
      .createUserContext()
      .createTab();
    const owner = tab.owner();
    const controller = new AbortController();
    const pending = tab.navigate("https://example.com/", {
      signal: controller.signal,
      timeoutMs: 1_000,
    });
    await waitUntil(
      "the navigation fetch",
      1_000,
      () => browser.bridge.inFlightFor(owner) === 1 ? true : undefined,
    );
    controller.abort();

    const result = await pending;

    expect(result.reason).toBe("aborted");
    expect(aborted).toBe(false);
    expect(browser.bridge.inFlightFor(owner)).toBe(1);
    expect(module.state.cancelFetchCalls).toEqual([]);

    browser.dispose();
    await waitUntil(
      "the aborted navigation fetch to settle",
      1_000,
      () => aborted && browser.bridge.inFlightFor(owner) === 0 ? true : undefined,
    );
  });

  test("an aborted waitForIdle leaves a page fetch running for the next pump", async () => {
    let aborts = 0;
    const { browser, module } = await createBrowser(
      {},
      { network: abortableDelayedNetwork(30, () => { aborts += 1; }) },
    );
    const tab = browser.createUserContext().createTab();
    await tab.setContent("<p>ready</p>", "https://example.com/");
    const mockTab = module.state.tabs[0];
    if (mockTab === undefined) throw new Error("mock tab missing");
    await tab.waitForIdle({ timeoutMs: 2_000 });

    mockTab.startPageFetch();
    expect(browser.bridge.inFlightFor(tab.owner())).toBe(1);

    const controller = new AbortController();
    const first = tab.waitForIdle({
      signal: controller.signal,
      timeoutMs: 2_000,
    });
    controller.abort();
    const firstResult = await first;

    expect(firstResult.ok).toBe(false);
    expect(firstResult.reason).toBe("aborted");
    expect(aborts).toBe(0);
    expect(browser.bridge.inFlightFor(tab.owner())).toBe(1);

    const secondResult = await tab.waitForIdle({ timeoutMs: 2_000 });

    expect(secondResult.ok).toBe(true);
    expect(aborts).toBe(0);
    expect(module.state.completions).toHaveLength(1);
    expect(module.state.cancelFetchCalls).toEqual([]);
    browser.dispose();
  });

  test("a lazily observed abort cannot cancel the next pump's page fetch", async () => {
    let aborts = 0;
    const { browser, module } = await createBrowser(
      {},
      { network: abortableDelayedNetwork(30, () => { aborts += 1; }) },
    );
    const tab = browser.createUserContext().createTab();
    await tab.setContent("<p>ready</p>", "https://example.com/");
    const mockTab = module.state.tabs[0];
    if (mockTab === undefined) throw new Error("mock tab missing");
    await tab.waitForIdle({ timeoutMs: 2_000 });

    const controller = new AbortController();
    const first = tab.waitForIdle({
      signal: controller.signal,
      timeoutMs: 2_000,
    });
    controller.abort();
    mockTab.startPageFetch();
    const second = tab.waitForIdle({ timeoutMs: 2_000 });

    const [firstResult, secondResult] = await Promise.all([first, second]);

    expect(firstResult.ok).toBe(false);
    expect(firstResult.reason).toBe("aborted");
    expect(secondResult.ok).toBe(true);
    expect(aborts).toBe(0);
    expect(module.state.completions).toHaveLength(1);
    expect(module.state.cancelFetchCalls).toEqual([]);
    browser.dispose();
  });

  test("stops at maxSteps", async () => {
    const { browser } = await createBrowser({
      neverLoad: true,
      stepDelay: 0n,
      htmlText: "",
    });
    const tab = browser
      .createUserContext()
      .createTab();

    const result = await tab.navigate("https://example.com/", { maxSteps: 5 });

    expect(result.ok).toBe(false);
    expect(result.reason).toBe("step-cap");
    expect(result.steps).toBe(5);
    browser.dispose();
  });

  test("stops at maxIdleSteps", async () => {
    const { browser } = await createBrowser({
      neverLoad: true,
      stepDelay: 0n,
    });
    const tab = browser
      .createUserContext()
      .createTab();

    const result = await tab.navigate("https://example.com/", {
      maxIdleSteps: 3,
    });

    expect(result.ok).toBe(false);
    expect(result.reason).toBe("step-cap");
    expect(result.steps).toBe(4);
    browser.dispose();
  });

  test("settles networkidle without exhausting maxIdleSteps", async () => {
    const { browser } = await createBrowser({ network: true });
    const tab = browser
      .createUserContext()
      .createTab();
    await tab.navigate("https://example.com/");

    const result = await tab.waitForIdle({
      waitUntil: "networkidle",
      maxIdleSteps: 3,
      timeoutMs: 5_000,
    });

    expect(result.ok).toBe(true);
    expect(result.reason).toBe("networkidle");
    expect(result.idleSteps).toBeGreaterThan(0);
    browser.dispose();
  });

  test("settles networkidle with zero-delay steps and a small idle budget", async () => {
    const { browser } = await createBrowser({
      network: true,
      stepDelay: 0n,
    });
    const tab = browser
      .createUserContext()
      .createTab();

    const result = await tab.navigate("https://example.com/", {
      waitUntil: "networkidle",
      maxIdleSteps: 3,
      timeoutMs: 5_000,
    });

    expect(result.ok).toBe(true);
    expect(result.reason).toBe("networkidle");
    expect(result.idleSteps).toBeGreaterThan(0);
    browser.dispose();
  });

  test("a committed load that never fires load stops at the step cap", async () => {
    const { browser } = await createBrowser({
      neverLoad: true,
      stepDelay: 1n,
      htmlText: "content",
    });
    const tab = browser
      .createUserContext()
      .createTab();

    const result = await tab.navigate("https://example.com/", {
      maxIdleSteps: 3,
      timeoutMs: 2_000,
    });

    expect(result.ok).toBe(false);
    expect(result.reason).toBe("step-cap");
    browser.dispose();
  });

  test("yields to a pending fetch instead of exhausting maxSteps at zero delay", async () => {
    const { browser } = await createBrowser(
      { network: true, neverLoad: true, stepDelay: 0n },
      { network: hangingNetwork(() => {}) },
    );
    const tab = browser
      .createUserContext()
      .createTab();

    const result = await tab.navigate("https://example.com/", {
      maxSteps: 100,
      timeoutMs: 200,
    });

    expect(result.ok).toBe(false);
    expect(result.reason).toBe("timeout");
    expect(result.steps).toBeLessThan(100);
    browser.dispose();
  });

  test("a settled fetch wakes the pump before the poll slice ends", async () => {
    const { browser } = await createBrowser(
      { network: true },
      { network: delayedNetwork(30) },
    );
    const tab = browser
      .createUserContext()
      .createTab();

    const result = await tab.navigate("https://example.com/", {
      timeoutMs: 5_000,
    });

    expect(result.ok).toBe(true);
    expect(result.reason).toBe("load");
    expect(result.elapsedMs).toBeLessThan(200);
    browser.dispose();
  });

  test("starts the networkidle window when a delayed fetch finishes", async () => {
    const fetchDelayMs = 400;
    const networkIdleMs = 500;
    const nodeTimerEarlyMs = 1;
    const { browser } = await createBrowser(
      { network: true },
      { network: delayedNetwork(fetchDelayMs) },
    );
    const tab = browser
      .createUserContext()
      .createTab();

    const result = await tab.navigate("https://example.com/", {
      waitUntil: "networkidle",
      timeoutMs: 5_000,
    });

    expect(result.ok).toBe(true);
    expect(result.reason).toBe("networkidle");
    expect(result.elapsedMs).toBeGreaterThanOrEqual(
      fetchDelayMs + networkIdleMs - nodeTimerEarlyMs,
    );
    browser.dispose();
  });

  test("surfaces navigation-failed events", async () => {
    const { browser } = await createBrowser({ navigationError: "boom" });
    const tab = browser
      .createUserContext()
      .createTab();

    const result = await tab.navigate("https://example.com/");

    expect(result.ok).toBe(false);
    expect(result.reason).toBe("navigation-failed");
    expect(result.error).toBe("boom");
    browser.dispose();
  });

  test("reports a missing history entry from back", async () => {
    const { browser } = await createBrowser();
    const tab = browser
      .createUserContext()
      .createTab();

    const result = await tab.traverseHistory(-1);

    expect(result.ok).toBe(false);
    expect(result.reason).toBe("navigation-failed");
    expect(result.error).toBe("no previous history entry");
    browser.dispose();
  });
});

describe("driver lifecycle", () => {
  test("isolates in-flight fetches per tab owner", async () => {
    let aborts = 0;
    const { browser } = await createBrowser(
      { network: true, neverLoad: true, stepDelay: 5n },
      { network: hangingNetwork(() => { aborts += 1; }) },
    );
    const first = browser
      .createUserContext()
      .createTab();
    const second = browser
      .createUserContext()
      .createTab();
    const firstOwner = first.owner();
    const secondOwner = second.owner();

    first.raw.navigate("https://one.example/");
    second.raw.navigate("https://two.example/");

    expect(browser.bridge.inFlightFor(firstOwner)).toBe(1);
    expect(browser.bridge.inFlightFor(secondOwner)).toBe(1);

    first.dispose();

    await waitUntil(
      "the first tab's fetch to abort",
      1_000,
      () => aborts === 1 && browser.bridge.inFlightFor(firstOwner) === 0 ? true : undefined,
    );
    expect(browser.bridge.inFlightFor(secondOwner)).toBe(1);

    browser.dispose();
    await waitUntil(
      "the second tab's fetch to abort",
      1_000,
      () => aborts === 2 && browser.bridge.inFlightFor(secondOwner) === 0 ? true : undefined,
    );
  });

  test("loads lazy fonts once before the first render", async () => {
    let loads = 0;
    const { browser, module } = await createBrowser(
      {},
      {
        fonts: [new Uint8Array([1])],
        loadFonts: async () => {
          loads += 1;
          return [new Uint8Array([2])];
        },
      },
    );
    const tab = browser
      .createUserContext()
      .createTab();

    expect(module.state.fonts).toHaveLength(1);

    await tab.render(2, 2);

    expect(loads).toBe(1);
    expect(module.state.fonts).toHaveLength(2);

    await tab.render(2, 2);

    expect(loads).toBe(1);
    expect(module.state.fonts).toHaveLength(2);
    expect(module.state.renderCalls).toBe(2);
    browser.dispose();
  });

  test("loads lazy fonts before the first screenshot", async () => {
    let loads = 0;
    const { browser, module } = await createBrowser(
      {},
      {
        loadFonts: async () => {
          loads += 1;
          return [new Uint8Array([2])];
        },
      },
    );
    const tab = browser
      .createUserContext()
      .createTab();

    expect(module.state.fonts).toHaveLength(0);

    await tab.captureScreenshot({ width: 2, height: 2 });

    expect(loads).toBe(1);
    expect(module.state.fonts).toHaveLength(1);
    expect(module.state.screenshotRequests).toHaveLength(1);
    browser.dispose();
  });

  test("dispose stops the engine and rejects later use", async () => {
    let aborted = false;
    const { browser, module } = await createBrowser(
      { network: true, neverLoad: true, stepDelay: 5n },
      { network: hangingNetwork(() => { aborted = true; }) },
    );
    const tab = browser
      .createUserContext()
      .createTab();
    const owner = tab.owner();
    tab.raw.navigate("https://example.com/");

    browser.dispose();

    await waitUntil(
      "the disposed tab's fetch to abort",
      1_000,
      () => aborted && browser.bridge.inFlightFor(owner) === 0 ? true : undefined,
    );
    expect(module.state.stopCalls).toBe(1);
    expect(() => browser.createUserContext()).toThrow(BrowserDisposedError);
    expect(() => tab.url()).toThrow(BrowserDisposedError);
  });

  test("dispose closes an open WebSocket without an invalid code", async () => {
    const closes: Array<{ arguments: number }> = [];
    class SpecWebSocket {
      static readonly CONNECTING = 0;
      static readonly OPEN = 1;
      readyState = SpecWebSocket.OPEN;
      binaryType = "blob";
      protocol = "";
      extensions = "";
      addEventListener(): void {}
      send(): void {}
      close(...args: [code?: number, reason?: string]): void {
        const code = args[0];
        if (
          code !== undefined &&
          code !== 1000 &&
          (code < 3000 || code > 4999)
        ) {
          throw new DOMException("invalid code", "InvalidAccessError");
        }
        closes.push({ arguments: args.length });
      }
    }
    const socket = new SpecWebSocket();
    const { browser } = await createBrowser(
      {},
      { webSocket: () => socket as unknown as WebSocket },
    );
    const tab = browser
      .createUserContext()
      .createTab();

    expect(
      browser.bridge.startWebsocket({
        id: 1n,
        owner: tab.owner(),
        url: "ws://example.com/socket",
        origin: "https://example.com",
        protocols: [],
      }),
    ).toBe(true);

    expect(() => browser.dispose()).not.toThrow();

    expect(closes.length).toBeGreaterThan(0);
    expect(closes.every((close) => close.arguments === 0)).toBe(true);
  });

  test("tracks disposal on the browser, context, and tab", async () => {
    const { browser } = await createBrowser();
    const firstContext = browser.createUserContext();
    const firstTab = firstContext.createTab();
    const secondContext = browser.createUserContext();
    const secondTab = secondContext.createTab();

    expect(browser.isDisposed()).toBe(false);
    expect(firstContext.isDisposed()).toBe(false);
    expect(firstTab.isDisposed()).toBe(false);
    expect(secondContext.isDisposed()).toBe(false);
    expect(secondTab.isDisposed()).toBe(false);

    firstTab.dispose();

    expect(firstTab.isDisposed()).toBe(true);
    expect(firstContext.isDisposed()).toBe(false);

    firstContext.dispose();

    expect(firstContext.isDisposed()).toBe(true);

    browser.dispose();

    expect(browser.isDisposed()).toBe(true);
    expect(secondContext.isDisposed()).toBe(true);
    expect(secondTab.isDisposed()).toBe(true);
  });

  test("forwards init scripts to the raw context and tab", async () => {
    const { browser, module } = await createBrowser();
    const context = browser.createUserContext();
    const tab = context.createTab();

    context.addPreloadScript("window.context = 1;");
    tab.addPreloadScript("window.tab = 1;");

    expect(module.state.contextInitScripts).toEqual(["window.context = 1;"]);
    expect(module.state.tabInitScripts).toEqual(["window.tab = 1;"]);

    browser.dispose();

    expect(() => context.addPreloadScript("late")).toThrow(BrowserDisposedError);
    expect(() => tab.addPreloadScript("late")).toThrow(BrowserDisposedError);
  });

  test("waitForWake resolves early when the tab's fetch settles", async () => {
    const { browser } = await createBrowser(
      { network: true },
      { network: delayedNetwork(30) },
    );
    const tab = browser
      .createUserContext()
      .createTab();
    tab.raw.navigate("https://example.com/");

    const startedAt = performance.now();
    await tab.waitForWake(5_000);
    const elapsedMs = performance.now() - startedAt;

    expect(elapsedMs).toBeLessThan(1_000);
    expect(browser.bridge.inFlightFor(tab.owner())).toBe(0);
    browser.dispose();
  });

  test("dispatches double-click input events", async () => {
    const { browser, module } = await createBrowser();
    const tab = browser.createUserContext().createTab();
    const event = {
      tag: "double-click" as const,
      val: { x: 4, y: 5, button: 0 },
    };

    tab.dispatchInput(event);

    expect(module.state.inputEvents).toEqual([
      { tag: "double-click", val: { x: 4, y: 5, button: 0, modifiers: 0 } },
    ]);
    browser.dispose();
  });

  test("wires storage state in and out of a context", async () => {
    const { browser, module } = await createBrowser();
    const state: StorageState = {
      cookies: [
        {
          name: "session",
          value: "abc",
          domain: "example.com",
          path: "/",
          expires: -1,
          httpOnly: true,
          secure: true,
          sameSite: "Lax",
          hostOnly: true,
        },
      ],
      origins: [
        {
          origin: "https://example.com",
          localStorage: [{ name: "theme", value: "dark" }],
        },
      ],
      indexedDB: [],
    };

    const context = browser.createUserContext({ storageState: state });

    expect(module.state.importedStorageStates).toEqual([
      storageStateToWit(state),
    ]);
    expect(context.exportStorageState()).toEqual(state);
    expect(context.getCookies()).toEqual(state.cookies);
    expect(context.localStorage("https://example.com")).toEqual([
      { key: "theme", value: "dark" },
    ]);
    browser.dispose();
  });

  test("decodes DOMString storage keys and values for callers", async () => {
    const { browser, module } = await createBrowser();
    const localKey = 'k"\n\uD800';
    const localValue = 'v"\n\uDC00';
    const context = browser.createUserContext({
      storageState: {
        cookies: [],
        origins: [
          {
            origin: "https://example.com",
            localStorage: [{ name: localKey, value: localValue }],
          },
        ],
        indexedDB: [],
      },
    });

    expect(module.state.importedStorageStates[0]?.localStorage[0]?.entries).toEqual(
      [
        {
          key: JSON.stringify(localKey),
          value: JSON.stringify(localValue),
        },
      ],
    );
    expect(context.localStorage("https://example.com")).toEqual([
      { key: localKey, value: localValue },
    ]);

    const sessionKey = 's"\n\uD800';
    const sessionValue = 't"\n\uDC00';
    const tab = context.createTab();
    tab.importTabState({
      url: "https://example.com/",
      history: [{ tag: "remote", val: "https://example.com/" }],
      historyIndex: 0,
      sessionStorage: [
        {
          origin: "https://example.com",
          entries: [{ key: sessionKey, value: sessionValue }],
        },
      ],
    });

    expect(module.state.importedTabStates[0]?.sessionStorage[0]?.entries).toEqual([
      {
        key: JSON.stringify(sessionKey),
        value: JSON.stringify(sessionValue),
      },
    ]);
    expect(tab.sessionStorage("https://example.com")).toEqual([
      { key: sessionKey, value: sessionValue },
    ]);
    browser.dispose();
  });

  test("maps evaluate and tab state through the public types", async () => {
    const { browser, module } = await createBrowser();
    const tab = browser
      .createUserContext()
      .createTab();
    const state: TabState = {
      url: "https://example.com/next",
      history: [
        { tag: "remote", val: "https://example.com/" },
        { tag: "remote", val: "https://example.com/next" },
      ],
      historyIndex: 1,
      sessionStorage: [
        {
          origin: "https://example.com",
          entries: [{ key: "step", value: "1" }],
        },
      ],
    };

    expect(tab.evaluate("1 + 1", { timeoutMs: 250 })).toBe("1 + 1");
    expect(module.state.evaluateCalls).toEqual([
      { source: "1 + 1", timeoutMs: 250n },
    ]);

    tab.importTabState(state);
    expect(module.state.importedTabStates).toEqual([tabStateToWit(state)]);
    expect(tab.exportTabState()).toEqual(state);

    const restored = await tab.restoreTabState(state, { timeoutMs: 2_000 });
    expect(restored.ok).toBe(true);
    expect(restored.reason).toBe("load");
    expect(restored.url).toBe("https://example.com/next");
    expect(module.state.reloadCalls).toBe(1);
    expect(tab.exportTabState()).toEqual(state);
    browser.dispose();
  });

  test("createTab starts at a blank document", async () => {
    const { browser, module } = await createBrowser();
    const tab = browser.createUserContext().createTab();

    expect(module.state.tabs).toHaveLength(1);
    expect(tab.url()).toBe("about:blank");
    expect(tab.exportTabState()).toEqual({
      url: "about:blank",
      history: [{ tag: "remote", val: "about:blank" }],
      historyIndex: 0,
      sessionStorage: [],
    });
    browser.dispose();
  });

  test("evaluate rejects an invalid timeout or frame before touching the engine", async () => {
    const { browser, module } = await createBrowser();
    const tab = browser.createUserContext().createTab();

    expect(() => tab.evaluate("1", { timeoutMs: 0 })).toThrow(
      "evaluate timeoutMs must be a positive safe integer",
    );
    expect(() => tab.evaluate("1", { timeoutMs: 1.5 })).toThrow(
      "evaluate timeoutMs must be a positive safe integer",
    );
    expect(() => tab.evaluate("1", { frame: -1 })).toThrow(
      "frame must be a non-negative safe integer",
    );
    expect(module.state.evaluateCalls).toEqual([]);
    browser.dispose();
  });

  test("traverseHistory rejects a non-integer delta before touching the engine", async () => {
    const { browser, module } = await createBrowser();
    const tab = browser.createUserContext().createTab();

    expect(() => tab.traverseHistory(1.5)).toThrow(
      "traverseHistory delta must be a safe integer",
    );
    expect(module.state.traverseHistoryCalls).toEqual([]);
    browser.dispose();
  });

  test("reload pumps a fresh navigation without touching history", async () => {
    const { browser, module } = await createBrowser();
    const tab = browser.createUserContext().createTab();

    const result = await tab.reload({ waitUntil: "load" });

    expect(result.ok).toBe(true);
    expect(result.reason).toBe("load");
    expect(result.url).toBe("about:blank");
    expect(module.state.reloadCalls).toBe(1);
    expect(tab.exportTabState().history).toEqual([
      { tag: "remote", val: "about:blank" },
    ]);
    browser.dispose();
  });
});

describe("driver time zone", () => {
  test("defaults the context time zone to the host's", async () => {
    const { browser } = await createBrowser();
    const context = browser.createUserContext();
    expect((context.raw as MockUserContext).timeZone).toBe(
      Intl.DateTimeFormat().resolvedOptions().timeZone,
    );
    browser.dispose();
  });
});

function nodeStateFixture() {
  return {
    nodeType: 1,
    tagName: "INPUT",
    namespace: "http://www.w3.org/1999/xhtml",
    connected: true,
    inShadowTree: false,
    hasShadowRoot: false,
    visible: true,
    enabled: true,
    editable: true,
    focusable: true,
    focused: false,
    value: "hello",
    invalid: false,
  };
}

describe("driver 0.9.0 surface", () => {
  const handle: NodeHandle = {
    frame: 0n,
    node: 7n,
    documentGeneration: 1n,
  };

  test("routes prompts through the global, context, and tab handlers", async () => {
    const seen: string[] = [];
    const browser = await launchBrowser(
      createMockModule({
        prompt: { kind: "prompt", message: "Question", defaultValue: "seed" },
      }).instantiate,
      {
        onUserPrompt: () => {
          seen.push("global");
          return { tag: "accepted", val: "global-answer" };
        },
      },
    );
    const context = browser.createUserContext();
    const tab = context.createTab();

    expect(tab.evaluate("prompt()")).toBe(
      JSON.stringify({ tag: "accepted", val: "global-answer" }),
    );

    context.setPromptHandler(() => {
      seen.push("context");
      return { tag: "accepted", val: "context-answer" };
    });
    expect(tab.evaluate("prompt()")).toBe(
      JSON.stringify({ tag: "accepted", val: "context-answer" }),
    );

    tab.setPromptHandler(() => {
      seen.push("tab");
      return { tag: "dismissed" };
    });
    expect(tab.evaluate("prompt()")).toBe(
      JSON.stringify({ tag: "dismissed" }),
    );

    tab.setPromptHandler(null);
    expect(tab.evaluate("prompt()")).toBe(
      JSON.stringify({ tag: "accepted", val: "context-answer" }),
    );
    expect(seen).toEqual(["global", "context", "tab", "context"]);

    browser.dispose();
  });

  test("answers dismissed when no prompt handler is configured", async () => {
    const { browser, module } = await createBrowser({
      prompt: { kind: "alert", message: "Hi" },
    });
    const tab = browser.createUserContext().createTab();

    expect(tab.evaluate("alert()")).toBe(JSON.stringify({ tag: "dismissed" }));
    expect(module.state.promptCalls).toEqual([
      {
        frame: 0n,
        kind: "alert",
        message: "Hi",
        defaultValue: undefined,
      },
    ]);
    browser.dispose();
  });

  test("wires init scripts, bindings, cache, and tab draining", async () => {
    const { browser, module } = await createBrowser();
    const context = browser.createUserContext();
    const tab = context.createTab();

    const contextScript = context.addPreloadScript("window.context = 1;");
    expect(contextScript).toBe(1n);
    const tabScript = tab.addPreloadScript("window.tab = 1;");
    expect(tabScript).toBe(2n);
    expect(module.state.contextInitScripts).toEqual(["window.context = 1;"]);
    expect(module.state.tabInitScripts).toEqual(["window.tab = 1;"]);

    context.removePreloadScript(contextScript);
    tab.removePreloadScript(tabScript);
    expect(module.state.contextInitScripts).toEqual([]);
    expect(module.state.tabInitScripts).toEqual([]);

    context.clearCache();
    context.setCacheDisabled(true);
    expect(module.state.cacheCleared).toBe(1);
    expect(module.state.cacheDisabled).toBe(true);

    tab.addBinding("probe");
    expect(module.state.bindingNames).toEqual(["probe"]);

    module.state.closedTabs.push(41n, 42n);
    expect(context.takeClosedTabs()).toEqual([41n, 42n]);
    expect(context.takeClosedTabs()).toEqual([]);

    const popup = new MockTab(module.state, "https://popup.test/", "");
    const owner = popup.owner();
    module.state.openedTabs.push({ id: 9n, opener: owner, tab: popup });
    const opened = context.takeOpenedTabs();
    expect(opened).toHaveLength(1);
    expect(opened[0]?.id).toBe(9n);
    expect(opened[0]?.opener).toBe(owner);
    expect(opened[0]?.tab.raw).toBe(popup);
    expect(opened[0]?.tab.url()).toBe("https://popup.test/");
    expect(context.takeOpenedTabs()).toEqual([]);

    browser.dispose();
  });

  test("forwards frame, DOM, input, and resource operations", async () => {
    const { browser, module } = await createBrowser();
    const tab = browser.createUserContext().createTab();
    module.state.framesValue = [
      { id: 0n, url: "https://dom.test/" },
      { id: 3n, parent: 0n, url: "https://child.test/" },
    ];
    module.state.contentSizeValue = { width: 640, height: 480 };
    module.state.generationValue = 12n;
    module.state.nodeStateValue = nodeStateFixture();
    module.state.nodeAttributesValue = [["id", "email"]];
    module.state.nodeBoxValue = { x: 1, y: 2, width: 3, height: 4 };
    module.state.nodeQuadsValue = [{ x: 1, y: 2, width: 3, height: 4 }];
    module.state.hitTestValue = handle;
    module.state.querySelectorValue = handle;
    module.state.querySelectorAllValue = [handle];
    module.state.focusNodeValue = handle;
    module.state.fullAXTreeValue = {
      root: handle,
      nodes: [],
      truncated: true,
      mutationEpoch: 4n,
    };

    expect(tab.frames()).toEqual([
      { id: 0n, url: "https://dom.test/" },
      { id: 3n, parent: 0n, url: "https://child.test/" },
    ]);
    expect(tab.contentSize()).toEqual({ width: 640, height: 480 });
    expect(tab.documentGeneration(3)).toBe(12n);
    expect(tab.evaluate("document.title", { frame: 3 })).toBe("document.title");
    expect(module.state.evalInCalls).toEqual([
      { frame: 3n, source: "document.title" },
    ]);
    expect(tab.evaluate("1 + 1", { frame: 3, timeoutMs: Number(25) })).toBe("1 + 1");
    expect(module.state.evaluateInCalls).toEqual([
      { frame: 3n, source: "1 + 1", timeoutMs: 25n },
    ]);

    expect(tab.getFullAXTree()).toMatchObject({ root: handle, truncated: true });
    expect(module.state.fullAXTreeCalls).toEqual([undefined]);
    tab.getFullAXTree({ maxNodes: 5, root: handle });
    expect(module.state.fullAXTreeCalls[1]).toEqual({
      root: handle,
      includeIgnored: true,
      includeText: true,
      maxNodes: 5,
      includeFrames: false,
    });

    expect(tab.nodeBox(handle)).toEqual({
      x: 1,
      y: 2,
      width: 3,
      height: 4,
    });
    expect(tab.nodeQuads(handle)).toHaveLength(1);
    expect(tab.nodeState(handle).value).toBe("hello");
    expect(tab.nodeAttributes(handle)).toEqual([["id", "email"]]);
    expect(tab.focusNode(handle)).toEqual(handle);
    expect(tab.hitTest(4, 5)).toEqual(handle);
    expect(tab.querySelector("#email")).toEqual(handle);
    expect(tab.querySelectorAll("input")).toEqual([handle]);
    expect(module.state.queryCalls).toEqual([
      { root: undefined, selector: "#email" },
      { root: undefined, selector: "input" },
    ]);
    tab.scrollIntoView(handle);
    expect(module.state.scrollCalls).toEqual([handle]);

    tab.setFileInputFiles(
      "#upload",
      [
        {
          name: "a.txt",
          data: new Uint8Array([1]),
          mimeType: "text/plain",
          lastModified: 5n,
        },
      ],
      true,
    );
    expect(module.state.fileInputs).toHaveLength(1);
    expect(module.state.fileInputs[0]?.append).toBe(true);

    tab.setExtraHTTPHeaders([{ name: "x-probe", value: "on" }]);
    tab.setBlockedURLs(["https://blocked.test/*"]);
    tab.stopLoading();
    expect(module.state.extraHeaders).toEqual([{ name: "x-probe", value: "on" }]);
    expect(module.state.blockedUrls).toEqual(["https://blocked.test/*"]);
    expect(module.state.stopLoadingCalls).toBe(1);

    expect(tab.windowId()).toBe(tab.owner());
    expect(tab.windowOpener()).toBeNull();
    expect(tab.isClosed()).toBe(false);

    browser.dispose();
  });

  test("translates DOM error payloads into DomNodeError", async () => {
    const { browser, module } = await createBrowser();
    const tab = browser.createUserContext().createTab();
    module.state.domError = { tag: "stale" };

    expect(() => tab.nodeBox(handle)).toThrow(DomNodeError);
    try {
      tab.querySelector("div");
    } catch (error) {
      expect(error).toBeInstanceOf(DomNodeError);
      expect((error as DomNodeError).code).toBe("stale");
    }

    module.state.domError = { tag: "failed", val: "boom" };
    expect(() => tab.nodeState(handle)).toThrow("boom");
    module.state.domError = undefined;
    expect(tab.nodeBox(handle)).toBeNull();

    browser.dispose();
  });

  test("converts ergonomic input into the WIT event shape", async () => {
    const { browser, module } = await createBrowser();
    const tab = browser.createUserContext().createTab();

    tab.dispatchInput({ tag: "key-down", val: "A" });
    tab.dispatchInput({ tag: "key-up", val: { key: "A", modifiers: 8 } });
    tab.dispatchInput({
      tag: "pointer-move",
      val: { x: 1, y: 2, button: 0 },
    });
    tab.dispatchInput({
      tag: "touch-start",
      val: { x: 3, y: 4, button: 0, modifiers: 2 },
    });
    tab.dispatchInput({
      tag: "wheel",
      val: { x: 5, y: 6, deltaX: 0, deltaY: 7, modifiers: 1 },
    });

    expect(module.state.inputEvents).toEqual([
      { tag: "key-down", val: { key: "A", modifiers: 0 } },
      { tag: "key-up", val: { key: "A", modifiers: 8 } },
      {
        tag: "pointer-move",
        val: { x: 1, y: 2, button: 0, modifiers: 0 },
      },
      {
        tag: "touch-start",
        val: { x: 3, y: 4, button: 0, modifiers: 2 },
      },
      {
        tag: "wheel",
        val: { x: 5, y: 6, deltaX: 0, deltaY: 7, modifiers: 1 },
      },
    ]);

    browser.dispose();
  });

  test("converts screenshot defaults and rejects bad quality", async () => {
    const { browser, module } = await createBrowser();
    const tab = browser.createUserContext().createTab();

    const bytes = await tab.captureScreenshot({ width: 10, height: 20 });
    expect(bytes).toBe(module.state.screenshotResult);
    expect(module.state.screenshotRequests[0]).toEqual({
      frame: 0n,
      width: 10,
      height: 20,
      format: { tag: "png" },
      omitBackground: false,
    });

    await tab.captureScreenshot({
      frame: 2,
      width: 30,
      height: 40,
      clip: { x: 1, y: 2, width: 3, height: 4 },
      format: { tag: "jpeg", quality: 75 },
      omitBackground: true,
    });
    expect(module.state.screenshotRequests[1]).toEqual({
      frame: 2n,
      width: 30,
      height: 40,
      clip: { x: 1, y: 2, width: 3, height: 4 },
      format: { tag: "jpeg", val: 75 },
      omitBackground: true,
    });

    await expect(
      tab.captureScreenshot({
        width: 10,
        height: 10,
        format: { tag: "jpeg", quality: 101 },
      }),
    ).rejects.toThrow(RangeError);
    expect(module.state.screenshotRequests).toHaveLength(2);
    browser.dispose();
  });
});

// https://w3c.github.io/webdriver-bidi/#module-webExtension
describe("extensions", () => {
  test("installs, lists, triggers, and uninstalls", async () => {
    const { browser } = await createBrowser();
    const context = browser.createUserContext();
    const tab = context.createTab();

    const extension = browser.installExtension(
      {
        type: "files",
        files: { "manifest.json": new Uint8Array([1, 2, 3]) },
        rootPathForId: "/tmp/extension",
      },
      { grant: { permissions: ["storage"], hostPermissions: ["https://example.test/*"] } },
    );
    expect(extension.id).toBe("mock-extension-1");
    expect(extension.name).toBe("Mock Extension");
    expect(extension.version).toBe("1.0.0");
    expect(extension.lifetime).toBe("persistent");
    expect(extension.source).toBe("unpacked");
    expect(browser.getExtensions().map((listed) => listed.id)).toEqual([extension.id]);

    const popup = extension.triggerAction(tab);
    expect(popup).not.toBeNull();
    expect(popup?.url()).toBe(`chrome-extension://${extension.id}/popup.html`);

    extension.uninstall();
    expect(browser.getExtensions()).toEqual([]);
    expect(extension.isUninstalled()).toBe(true);
    expect(() => extension.triggerAction(tab)).toThrow(BrowserDisposedError);
  });

  // https://developer.chrome.com/docs/extensions/reference/api/action — an embedder reads the effective badge state without the extension page.
  test("reads the effective action state per tab", async () => {
    const { browser } = await createBrowser();
    const context = browser.createUserContext();
    const tab = context.createTab();
    const extension = browser.installExtension(
      {
        type: "files",
        files: { "manifest.json": new Uint8Array([1, 2, 3]) },
        rootPathForId: "/tmp/extension",
      },
      { grant: "declared" },
    );

    const view = extension.actionView(tab);
    expect(view.badgeText).toBe("9");
    expect(view.badgeBackgroundColor).toEqual(new Uint8Array([255, 0, 0, 255]));
    expect(view.title).toBe("Mock Action");
    expect(view.popup).toBe(`chrome-extension://${extension.id}/popup.html`);
    expect(view.enabled).toBe(true);

    const global = extension.actionView();
    expect(global.tab).toBeUndefined();
    expect(global.badgeText).toBe("9");
    browser.dispose();
  });

  test("accepts a declared grant", async () => {    const { browser } = await createBrowser();
    const extension = browser.installExtension(
      {
        type: "archive",
        bytes: new Uint8Array([1, 2, 3]),
      },
      { grant: "declared" },
    );
    expect(extension.lifetime).toBe("persistent");
    expect(extension.source).toBe("unpacked");
    browser.dispose();
  });

  test("maps a missing-permissions install error to typed fields", async () => {
    const { browser } = await createBrowser({
      extensionInstallError: {
        tag: "missing-permissions",
        val: {
          permissions: ["storage"],
          hosts: ["https://example.test/*"],
        },
      },
    });
    let error: unknown;
    try {
      browser.installExtension(
        {
          type: "files",
          files: { "manifest.json": new Uint8Array([1, 2, 3]) },
          rootPathForId: "/tmp/extension",
        },
        { grant: { permissions: [], hostPermissions: [] } },
      );
    } catch (error_) {
      error = error_;
    }
    expect(error).toBeInstanceOf(ExtensionInstallError);
    if (error instanceof ExtensionInstallError) {
      expect(error.code).toBe("missing-permissions");
      expect(error.missingPermissions).toEqual(["storage"]);
      expect(error.missingHostPermissions).toEqual(["https://example.test/*"]);
      expect(error.message).toBe(
        "the grant does not cover what the manifest requires: API permissions [storage] and host permissions [https://example.test/*]",
      );
    }
    browser.dispose();
  });

  test("rejects a listed grant without both arrays", async () => {
    const { browser } = await createBrowser();
    expect(() =>
      browser.installExtension(
        {
          type: "archive",
          bytes: new Uint8Array(),
        },
        {
          grant: {
            permissions: ["storage"],
          } as unknown as { permissions: string[]; hostPermissions: string[] },
        },
      ),
    ).toThrow(TypeError);
    browser.dispose();
  });
});
