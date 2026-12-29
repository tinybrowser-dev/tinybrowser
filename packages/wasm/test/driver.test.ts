import { describe, test, expect } from "vitest";

import {
  BrowserDisposedError,
  DomNodeError,
  ExtensionInstallError,
  TinyBrowserError,
  storageStateToWit,
  tabStateToWit,
} from "../src/index";
import type {
  NodeHandle,
  RawBrowserOptions,
  StorageState,
  TabState,
} from "../src/index";
import type { CreateBrowserOptions } from "./browser-harness";
import {
  abortableDelayedNetwork,
  createBrowser,
  delayedNetwork,
  hangingNetwork,
  launchBrowser,
} from "./browser-harness";
import type { MockUserContext } from "./mock-engine";
import { createMockModule, MockTab } from "./mock-engine";
import { waitUntil } from "./test-support";

describe("browser options", () => {
  const cases: ReadonlyArray<{
    name: string;
    options: CreateBrowserOptions;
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
      name: "a JS heap limit",
      options: { jsHeapLimitMib: 256 },
      expected: {
        profile: "default",
        resolve: [],
        tlsCa: [],
        logLevel: "info",
        jsHeapLimitMib: 256,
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
      await browser.close();
    }
  });

  test("rejects an identity together with a user agent before instantiation", async () => {
    let instantiated = false;
    await expect(
      launchBrowser(
        async () => {
          instantiated = true;
          throw new Error("must not instantiate");
        },
        {
          identity: "chrome",
          userAgent: "test-agent/1.0",
        },
      ),
    ).rejects.toThrow("identity and userAgent cannot be used together");
    expect(instantiated).toBe(false);
  });

  test("rejects a non-positive renderer timeout before instantiation", async () => {
    await expect(
      launchBrowser(
        async () => {
          throw new Error("must not instantiate");
        },
        { rendererRequestTimeoutMs: 0 },
      ),
    ).rejects.toThrow("rendererRequestTimeoutMs must be a positive safe integer");
  });

  test("rejects a non-positive service worker idle timeout before instantiation", async () => {
    await expect(
      launchBrowser(
        async () => {
          throw new Error("must not instantiate");
        },
        { serviceWorkerIdleTimeoutMs: 0 },
      ),
    ).rejects.toThrow(
      "serviceWorkerIdleTimeoutMs must be a positive safe integer",
    );
  });
});

describe("driver navigation", () => {
  test("pumps a new tab until load", async () => {
    const { browser, module } = await createBrowser();
    const context = await browser.createUserContext({
      identity: { userAgent: "test-agent" },
    });
    const tab = await context.createTab();

    const result = await tab.navigate("https://example.com/");

    expect(result.ok).toBe(true);
    expect(result.reason).toBe("load");
    expect(result.url).toBe("https://example.com/");
    expect(result.steps).toBeGreaterThan(0);
    expect(await context.userAgent()).toBe("test-agent");
    expect(module.state.tabs).toHaveLength(1);

    await browser.close();
  });

  test("settles a fragment navigation and delivers its queued events", async () => {
    const { browser } = await createBrowser({ gotoFragment: true });
    const context = await browser.createUserContext();
    const tab = await context.createTab();
    const tags: string[] = [];
    const iterator = (await tab.events())[Symbol.asyncIterator]();

    const result = await tab.navigate("https://example.com/page#fragment");
    const first = await iterator.next();
    if (!first.done) tags.push(first.value.event.tag);
    await iterator.return?.(undefined);

    expect(result.ok).toBe(true);
    expect(result.reason).toBe("fragment");
    expect(result.url).toBe("https://example.com/page#fragment");
    expect(result.steps).toBeGreaterThan(0);
    expect(tags).toContain("history-updated");

    await browser.close();
  });

  test("drains stale document events before a fresh navigation", async () => {
    const { browser, module } = await createBrowser({ staleEvents: true });
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    await tab.navigate("https://example.com/");

    expect(module.state.gotoSawPendingEvents).toBe(false);
    await browser.close();
  });

  test("reports the last navigation response and clears it on mount", async () => {
    const headers = [
      { name: "content-type", value: "text/html" },
      { name: "x-trace", value: "abc" },
    ];
    const { browser } = await createBrowser({
      response: { status: 201, headers },
    });
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    expect(await tab.lastResponse()).toBeNull();

    const result = await tab.navigate("https://example.com/");

    expect(result.ok).toBe(true);
    expect(result.status).toBe(201);
    expect(result.headers).toEqual(headers);
    expect(await tab.lastResponse()).toEqual({
      url: "https://example.com/",
      status: 201,
      headers,
    });

    const mounted = await tab.setContent(
      "<p>local</p>",
      "https://example.com/local",
    );

    expect(mounted.ok).toBe(true);
    expect(mounted.status).toBeUndefined();
    expect(mounted.headers).toBeUndefined();
    expect(await tab.lastResponse()).toBeNull();
    await browser.close();
  });

  test("can stop at DOMContentLoaded", async () => {
    const { browser } = await createBrowser();
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    const result = await tab.navigate("https://example.com/", {
      waitUntil: "domcontentloaded",
    });

    expect(result.reason).toBe("domcontentloaded");
    expect(result.ok).toBe(true);
    await browser.close();
  });

  test("waits for an in-flight fetch before load settles", async () => {
    const { browser, module } = await createBrowser({ network: true });
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    const result = await tab.navigate("https://example.com/");

    expect(result.reason).toBe("load");
    expect(module.state.startFetchCalls).toHaveLength(1);
    expect(module.state.completions).toHaveLength(1);
    expect(browser.bridge.inFlightFor(tab.owner)).toBe(0);
    await browser.close();
  });

  test("reports networkidle after a quiet network window", async () => {
    const { browser } = await createBrowser({ network: true });
    const context = await browser.createUserContext();
    const tab = await context.createTab();
    await tab.navigate("https://example.com/");

    const idle = await tab.waitForIdle({
      waitUntil: "networkidle",
      timeoutMs: 3_000,
    });

    expect(idle.ok).toBe(true);
    expect(idle.reason).toBe("networkidle");
    await browser.close();
  });

  test("reports quiet when load happened before the idle pump", async () => {
    const { browser } = await createBrowser();
    const context = await browser.createUserContext();
    const tab = await context.createTab();
    await tab.navigate("https://example.com/");

    const idle = await tab.waitForIdle({ timeoutMs: 2_000 });

    expect(idle.ok).toBe(true);
    expect(idle.reason).toBe("quiet");
    await browser.close();
  });

  test("a timeout stops the pump without cancelling its navigation fetch", async () => {
    let aborted = false;
    const { browser, module } = await createBrowser(
      { network: true, neverLoad: true, stepDelay: 5n },
      {
        network: hangingNetwork(() => {
          aborted = true;
        }),
      },
    );
    const context = await browser.createUserContext();
    const tab = await context.createTab();
    const owner = tab.owner;

    const result = await tab.navigate("https://example.com/", {
      timeoutMs: 25,
    });

    expect(result.ok).toBe(false);
    expect(result.reason).toBe("timeout");
    expect(aborted).toBe(false);
    expect(browser.bridge.inFlightFor(owner)).toBe(1);
    expect(module.state.cancelFetchCalls).toEqual([]);

    await browser.close();
    await waitUntil("the aborted fetch to settle", 1_000, () =>
      aborted && browser.bridge.inFlightFor(owner) === 0 ? true : undefined,
    );
  });

  test("an AbortSignal stops the pump without cancelling its navigation fetch", async () => {
    let aborted = false;
    const { browser, module } = await createBrowser(
      { network: true, neverLoad: true, stepDelay: 5n },
      {
        network: hangingNetwork(() => {
          aborted = true;
        }),
      },
    );
    const context = await browser.createUserContext();
    const tab = await context.createTab();
    const owner = tab.owner;
    const controller = new AbortController();
    const pending = tab.navigate("https://example.com/", {
      signal: controller.signal,
      timeoutMs: 1_000,
    });
    await waitUntil("the navigation fetch", 1_000, () =>
      browser.bridge.inFlightFor(owner) === 1 ? true : undefined,
    );
    controller.abort();

    const result = await pending;

    expect(result.reason).toBe("aborted");
    expect(aborted).toBe(false);
    expect(browser.bridge.inFlightFor(owner)).toBe(1);
    expect(module.state.cancelFetchCalls).toEqual([]);

    await browser.close();
    await waitUntil("the aborted navigation fetch to settle", 1_000, () =>
      aborted && browser.bridge.inFlightFor(owner) === 0 ? true : undefined,
    );
  });

  test("an aborted waitForIdle leaves a page fetch running for the next pump", async () => {
    let aborts = 0;
    const { browser, module } = await createBrowser(
      {},
      {
        network: abortableDelayedNetwork(30, () => {
          aborts += 1;
        }),
      },
    );
    const context = await browser.createUserContext();
    const tab = await context.createTab();
    await tab.setContent("<p>ready</p>", "https://example.com/");
    const mockTab = module.state.tabs[0];
    if (mockTab === undefined) throw new Error("mock tab missing");
    await tab.waitForIdle({ timeoutMs: 2_000 });

    mockTab.startPageFetch();
    expect(browser.bridge.inFlightFor(tab.owner)).toBe(1);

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
    expect(browser.bridge.inFlightFor(tab.owner)).toBe(1);

    const secondResult = await tab.waitForIdle({ timeoutMs: 2_000 });

    expect(secondResult.ok).toBe(true);
    expect(aborts).toBe(0);
    expect(module.state.completions).toHaveLength(1);
    expect(module.state.cancelFetchCalls).toEqual([]);
    await browser.close();
  });

  test("a lazily observed abort cannot cancel the next pump's page fetch", async () => {
    let aborts = 0;
    const { browser, module } = await createBrowser(
      {},
      {
        network: abortableDelayedNetwork(30, () => {
          aborts += 1;
        }),
      },
    );
    const context = await browser.createUserContext();
    const tab = await context.createTab();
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
    await browser.close();
  });

  test("stops at maxSteps", async () => {
    const { browser } = await createBrowser({
      neverLoad: true,
      stepDelay: 0n,
      htmlText: "",
    });
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    const result = await tab.navigate("https://example.com/", { maxSteps: 5 });

    expect(result.ok).toBe(false);
    expect(result.reason).toBe("step-cap");
    expect(result.steps).toBe(5);
    await browser.close();
  });

  test("stops at maxIdleSteps", async () => {
    const { browser } = await createBrowser({
      neverLoad: true,
      stepDelay: 0n,
    });
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    const result = await tab.navigate("https://example.com/", {
      maxIdleSteps: 3,
    });

    expect(result.ok).toBe(false);
    expect(result.reason).toBe("step-cap");
    expect(result.steps).toBe(4);
    await browser.close();
  });

  test("settles networkidle without exhausting maxIdleSteps", async () => {
    const { browser } = await createBrowser({ network: true });
    const context = await browser.createUserContext();
    const tab = await context.createTab();
    await tab.navigate("https://example.com/");

    const result = await tab.waitForIdle({
      waitUntil: "networkidle",
      maxIdleSteps: 3,
      timeoutMs: 5_000,
    });

    expect(result.ok).toBe(true);
    expect(result.reason).toBe("networkidle");
    expect(result.idleSteps).toBeGreaterThan(0);
    await browser.close();
  });

  test("settles networkidle with zero-delay steps and a small idle budget", async () => {
    const { browser } = await createBrowser({
      network: true,
      stepDelay: 0n,
    });
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    const result = await tab.navigate("https://example.com/", {
      waitUntil: "networkidle",
      maxIdleSteps: 5,
      timeoutMs: 5_000,
    });

    expect(result.ok).toBe(true);
    expect(result.reason).toBe("networkidle");
    expect(result.idleSteps).toBeGreaterThan(0);
    await browser.close();
  });

  test("a committed load that never fires load stops at the step cap", async () => {
    const { browser } = await createBrowser({
      neverLoad: true,
      stepDelay: 1n,
      htmlText: "content",
    });
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    const result = await tab.navigate("https://example.com/", {
      maxIdleSteps: 3,
      timeoutMs: 2_000,
    });

    expect(result.ok).toBe(false);
    expect(result.reason).toBe("step-cap");
    await browser.close();
  });

  test("yields to a pending fetch instead of exhausting maxSteps at zero delay", async () => {
    const { browser } = await createBrowser(
      { network: true, neverLoad: true, stepDelay: 0n },
      { network: hangingNetwork(() => {}) },
    );
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    const result = await tab.navigate("https://example.com/", {
      maxSteps: 100,
      timeoutMs: 200,
    });

    expect(result.ok).toBe(false);
    expect(result.reason).toBe("timeout");
    expect(result.steps).toBeLessThan(100);
    await browser.close();
  });

  test("a settled fetch wakes the pump before the poll slice ends", async () => {
    const { browser } = await createBrowser(
      { network: true },
      { network: delayedNetwork(30) },
    );
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    const result = await tab.navigate("https://example.com/", {
      timeoutMs: 5_000,
    });

    expect(result.ok).toBe(true);
    expect(result.reason).toBe("load");
    expect(result.elapsedMs).toBeLessThan(200);
    await browser.close();
  });

  test("starts the networkidle window when a delayed fetch finishes", async () => {
    const fetchDelayMs = 400;
    const networkIdleMs = 500;
    const nodeTimerEarlyMs = 1;
    const { browser } = await createBrowser(
      { network: true },
      { network: delayedNetwork(fetchDelayMs) },
    );
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    const result = await tab.navigate("https://example.com/", {
      waitUntil: "networkidle",
      timeoutMs: 5_000,
    });

    expect(result.ok).toBe(true);
    expect(result.reason).toBe("networkidle");
    expect(result.elapsedMs).toBeGreaterThanOrEqual(
      fetchDelayMs + networkIdleMs - nodeTimerEarlyMs,
    );
    await browser.close();
  });

  test("surfaces navigation-failed events", async () => {
    const { browser } = await createBrowser({ navigationError: "boom" });
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    const result = await tab.navigate("https://example.com/");

    expect(result.ok).toBe(false);
    expect(result.reason).toBe("navigation-failed");
    expect(result.error).toBe("boom");
    await browser.close();
  });

  test("reports a missing history entry from back", async () => {
    const { browser } = await createBrowser();
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    const result = await tab.traverseHistory(-1);

    expect(result.ok).toBe(false);
    expect(result.reason).toBe("navigation-failed");
    expect(result.error).toBe("no previous history entry");
    await browser.close();
  });
});

describe("driver lifecycle", () => {
  test("isolates in-flight fetches per tab owner", async () => {
    let aborts = 0;
    const { browser } = await createBrowser(
      { network: true, neverLoad: true, stepDelay: 5n },
      {
        network: hangingNetwork(() => {
          aborts += 1;
        }),
      },
    );
    const firstContext = await browser.createUserContext();
    const first = await firstContext.createTab();
    const secondContext = await browser.createUserContext();
    const second = await secondContext.createTab();
    const firstOwner = first.owner;
    const secondOwner = second.owner;

    first.raw.navigate("https://one.example/");
    second.raw.navigate("https://two.example/");

    expect(browser.bridge.inFlightFor(firstOwner)).toBe(1);
    expect(browser.bridge.inFlightFor(secondOwner)).toBe(1);

    await first.close();

    await waitUntil("the first tab's fetch to abort", 1_000, () =>
      aborts === 1 && browser.bridge.inFlightFor(firstOwner) === 0
        ? true
        : undefined,
    );
    expect(browser.bridge.inFlightFor(secondOwner)).toBe(1);

    await browser.close();
    await waitUntil("the second tab's fetch to abort", 1_000, () =>
      aborts === 2 && browser.bridge.inFlightFor(secondOwner) === 0
        ? true
        : undefined,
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
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    expect(module.state.fonts).toHaveLength(1);

    await tab.render(2, 2);

    expect(loads).toBe(1);
    expect(module.state.fonts).toHaveLength(2);

    await tab.render(2, 2);

    expect(loads).toBe(1);
    expect(module.state.fonts).toHaveLength(2);
    expect(module.state.renderCalls).toBe(2);
    await browser.close();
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
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    expect(module.state.fonts).toHaveLength(0);

    await tab.captureScreenshot({ width: 2, height: 2 });

    expect(loads).toBe(1);
    expect(module.state.fonts).toHaveLength(1);
    expect(module.state.screenshotRequests).toHaveLength(1);
    await browser.close();
  });

  test("close stops the engine and rejects later use", async () => {
    let aborted = false;
    const { browser, module } = await createBrowser(
      { network: true, neverLoad: true, stepDelay: 5n },
      {
        network: hangingNetwork(() => {
          aborted = true;
        }),
      },
    );
    const context = await browser.createUserContext();
    const tab = await context.createTab();
    const owner = tab.owner;
    tab.raw.navigate("https://example.com/");

    await browser.close();

    await waitUntil("the disposed tab's fetch to abort", 1_000, () =>
      aborted && browser.bridge.inFlightFor(owner) === 0 ? true : undefined,
    );
    expect(module.state.stopCalls).toBe(1);
    await expect(browser.createUserContext()).rejects.toThrow();
    await expect(tab.url()).rejects.toThrow();
  });

  test("close closes an open WebSocket without an invalid code", async () => {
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
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    expect(
      browser.bridge.startWebsocket({
        id: 1n,
        owner: tab.owner,
        url: "ws://example.com/socket",
        origin: "https://example.com",
        protocols: [],
      }),
    ).toBe(true);

    await expect(browser.close()).resolves.toBeUndefined();

    expect(closes.length).toBeGreaterThan(0);
    expect(closes.every((close) => close.arguments === 0)).toBe(true);
  });

  test("tracks disposal on the browser, context, and tab", async () => {
    const { browser } = await createBrowser();
    const firstContext = await browser.createUserContext();
    const firstTab = await firstContext.createTab();
    const secondContext = await browser.createUserContext();
    const secondTab = await secondContext.createTab();

    expect(await browser.isDisposed()).toBe(false);
    expect(await firstContext.isDisposed()).toBe(false);
    expect(await firstTab.isDisposed()).toBe(false);
    expect(await secondContext.isDisposed()).toBe(false);
    expect(await secondTab.isDisposed()).toBe(false);

    await firstTab.close();

    expect(await firstTab.isDisposed()).toBe(true);
    expect(await firstContext.isDisposed()).toBe(false);

    await firstContext.close();

    expect(await firstContext.isDisposed()).toBe(true);

    await browser.close();

    expect(await browser.isDisposed()).toBe(true);
    expect(await secondContext.isDisposed()).toBe(true);
    expect(await secondTab.isDisposed()).toBe(true);
  });

  test("forwards init scripts to the raw context and tab", async () => {
    const { browser, module } = await createBrowser();
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    await context.addPreloadScript("window.context = 1;");
    await tab.addPreloadScript("window.tab = 1;");

    expect(module.state.contextInitScripts).toEqual(["window.context = 1;"]);
    expect(module.state.tabInitScripts).toEqual(["window.tab = 1;"]);

    await tab.close();
    await context.close();

    await expect(context.addPreloadScript("late")).rejects.toThrow(
      BrowserDisposedError,
    );
    await expect(tab.addPreloadScript("late")).rejects.toThrow(
      BrowserDisposedError,
    );
    await browser.close();
  });

  test("waitForWake resolves early when the tab's fetch settles", async () => {
    const { browser } = await createBrowser(
      { network: true },
      { network: delayedNetwork(30) },
    );
    const context = await browser.createUserContext();
    const tab = await context.createTab();
    tab.raw.navigate("https://example.com/");

    const startedAt = performance.now();
    await tab.waitForWake(5_000);
    const elapsedMs = performance.now() - startedAt;

    expect(elapsedMs).toBeLessThan(1_000);
    expect(browser.bridge.inFlightFor(tab.owner)).toBe(0);
    await browser.close();
  });

  test("dispatches double-click input events", async () => {
    const { browser, module } = await createBrowser();
    const context = await browser.createUserContext();
    const tab = await context.createTab();
    const event = {
      tag: "double-click" as const,
      val: { x: 4, y: 5, button: 0 },
    };

    await tab.dispatchInput(event);

    expect(module.state.inputEvents).toEqual([
      { tag: "double-click", val: { x: 4, y: 5, button: 0, modifiers: 0 } },
    ]);
    await browser.close();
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

    const context = await browser.createUserContext({ storageState: state });

    expect(module.state.importedStorageStates).toEqual([
      storageStateToWit(state),
    ]);
    expect(await context.exportStorageState()).toEqual(state);
    expect(await context.getCookies()).toEqual(state.cookies);
    expect(await context.localStorage("https://example.com")).toEqual([
      { key: "theme", value: "dark" },
    ]);
    await browser.close();
  });

  test("decodes DOMString storage keys and values for callers", async () => {
    const { browser, module } = await createBrowser();
    const localKey = 'k"\n\uD800';
    const localValue = 'v"\n\uDC00';
    const context = await browser.createUserContext({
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

    expect(
      module.state.importedStorageStates[0]?.localStorage[0]?.entries,
    ).toEqual([
      {
        key: JSON.stringify(localKey),
        value: JSON.stringify(localValue),
      },
    ]);
    expect(await context.localStorage("https://example.com")).toEqual([
      { key: localKey, value: localValue },
    ]);

    const sessionKey = 's"\n\uD800';
    const sessionValue = 't"\n\uDC00';
    const tab = await context.createTab();
    await tab.importTabState({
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

    expect(
      module.state.importedTabStates[0]?.sessionStorage[0]?.entries,
    ).toEqual([
      {
        key: JSON.stringify(sessionKey),
        value: JSON.stringify(sessionValue),
      },
    ]);
    expect(await tab.sessionStorage("https://example.com")).toEqual([
      { key: sessionKey, value: sessionValue },
    ]);
    await browser.close();
  });

  test("maps evaluate and tab state through the public types", async () => {
    const { browser, module } = await createBrowser();
    const context = await browser.createUserContext();
    const tab = await context.createTab();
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

    expect(await tab.evaluate("1 + 1", { timeoutMs: 250 })).toBe("1 + 1");
    expect(module.state.evaluateCalls).toEqual([
      { source: "1 + 1", timeoutMs: 250n },
    ]);

    await tab.importTabState(state);
    expect(module.state.importedTabStates).toEqual([tabStateToWit(state)]);
    expect(await tab.exportTabState()).toEqual(state);

    const restored = await tab.restoreTabState(state, { timeoutMs: 2_000 });
    expect(restored.ok).toBe(true);
    expect(restored.reason).toBe("load");
    expect(restored.url).toBe("https://example.com/next");
    expect(module.state.reloadCalls).toBe(1);
    expect(await tab.exportTabState()).toEqual(state);
    await browser.close();
  });

  test("createTab starts at a blank document", async () => {
    const { browser, module } = await createBrowser();
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    expect(module.state.tabs).toHaveLength(1);
    expect(await tab.url()).toBe("about:blank");
    expect(await tab.exportTabState()).toEqual({
      url: "about:blank",
      history: [{ tag: "remote", val: "about:blank" }],
      historyIndex: 0,
      sessionStorage: [],
    });
    await browser.close();
  });

  test("evaluate rejects an invalid timeout or frame before touching the engine", async () => {
    const { browser, module } = await createBrowser();
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    await expect(tab.evaluate("1", { timeoutMs: 0 })).rejects.toThrow(
      TinyBrowserError,
    );
    await expect(tab.evaluate("1", { timeoutMs: -5 })).rejects.toThrow(
      TinyBrowserError,
    );
    await expect(tab.evaluate("1", { frame: -1 })).rejects.toThrow(
      "frame must be a non-negative safe integer",
    );
    expect(module.state.evaluateCalls).toEqual([]);
    await browser.close();
  });

  test("traverseHistory rejects a non-integer delta before touching the engine", async () => {
    const { browser, module } = await createBrowser();
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    await expect(tab.traverseHistory(1.5)).rejects.toThrow(
      "traverseHistory delta must be a safe integer",
    );
    expect(module.state.traverseHistoryCalls).toEqual([]);
    await browser.close();
  });

  test("reload pumps a fresh navigation without touching history", async () => {
    const { browser, module } = await createBrowser();
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    const result = await tab.reload({ waitUntil: "load" });

    expect(result.ok).toBe(true);
    expect(result.reason).toBe("load");
    expect(result.url).toBe("about:blank");
    expect(module.state.reloadCalls).toBe(1);
    expect((await tab.exportTabState()).history).toEqual([
      { tag: "remote", val: "about:blank" },
    ]);
    await browser.close();
  });
});

describe("driver time zone", () => {
  test("defaults the context time zone to the host's", async () => {
    const { browser } = await createBrowser();
    const context = await browser.createUserContext();
    expect((context.raw as unknown as MockUserContext).timeZone).toBe(
      Intl.DateTimeFormat().resolvedOptions().timeZone,
    );
    await browser.close();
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
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    expect(await tab.evaluate("prompt()")).toBe(
      JSON.stringify({ tag: "accepted", val: "global-answer" }),
    );

    await context.setPromptHandler(() => {
      seen.push("context");
      return { tag: "accepted", val: "context-answer" };
    });
    expect(await tab.evaluate("prompt()")).toBe(
      JSON.stringify({ tag: "accepted", val: "context-answer" }),
    );

    await tab.setPromptHandler(() => {
      seen.push("tab");
      return { tag: "dismissed" };
    });
    expect(await tab.evaluate("prompt()")).toBe(
      JSON.stringify({ tag: "dismissed" }),
    );

    await tab.setPromptHandler(null);
    expect(await tab.evaluate("prompt()")).toBe(
      JSON.stringify({ tag: "accepted", val: "context-answer" }),
    );
    expect(seen).toEqual(["global", "context", "tab", "context"]);

    await browser.close();
  });

  test("answers dismissed when no prompt handler is configured", async () => {
    const { browser, module } = await createBrowser({
      prompt: { kind: "alert", message: "Hi" },
    });
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    expect(await tab.evaluate("alert()")).toBe(
      JSON.stringify({ tag: "dismissed" }),
    );
    expect(module.state.promptCalls).toEqual([
      {
        frame: 0n,
        kind: "alert",
        message: "Hi",
        defaultValue: undefined,
      },
    ]);
    await browser.close();
  });

  test("wires init scripts, bindings, cache, and tab draining", async () => {
    const { browser, module } = await createBrowser();
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    const contextScript = await context.addPreloadScript("window.context = 1;");
    expect(contextScript).toBe(1n);
    const tabScript = await tab.addPreloadScript("window.tab = 1;");
    expect(tabScript).toBe(2n);
    expect(module.state.contextInitScripts).toEqual(["window.context = 1;"]);
    expect(module.state.tabInitScripts).toEqual(["window.tab = 1;"]);

    await context.removePreloadScript(contextScript);
    await tab.removePreloadScript(tabScript);
    expect(module.state.contextInitScripts).toEqual([]);
    expect(module.state.tabInitScripts).toEqual([]);

    await context.clearCache();
    await context.setCacheDisabled(true);
    expect(module.state.cacheCleared).toBe(1);
    expect(module.state.cacheDisabled).toBe(true);

    await tab.addBinding("probe");
    expect(module.state.bindingNames).toEqual(["probe"]);

    module.state.closedTabs.push(41n, 42n);
    expect(await context.takeClosedTabs()).toEqual([41n, 42n]);
    expect(await context.takeClosedTabs()).toEqual([]);

    const popup = new MockTab(module.state, "https://popup.test/", "");
    const owner = popup.owner();
    module.state.openedTabs.push({ id: 9n, opener: owner, tab: popup });
    const opened = await context.takeOpenedTabs();
    expect(opened).toHaveLength(1);
    expect(opened[0]?.id).toBe(9n);
    expect(opened[0]?.opener).toBe(owner);
    expect(opened[0]?.tab.raw).toBe(popup);
    expect(await opened[0]?.tab.url()).toBe("https://popup.test/");
    expect(await context.takeOpenedTabs()).toEqual([]);

    await browser.close();
  });

  test("forwards frame, DOM, input, and resource operations", async () => {
    const { browser, module } = await createBrowser();
    const context = await browser.createUserContext();
    const tab = await context.createTab();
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

    expect(await tab.frames()).toEqual([
      { id: 0n, url: "https://dom.test/" },
      { id: 3n, parent: 0n, url: "https://child.test/" },
    ]);
    expect(await tab.contentSize()).toEqual({ width: 640, height: 480 });
    expect(await tab.documentGeneration(3)).toBe(12n);
    expect(await tab.evaluate("document.title", { frame: 3 })).toBe(
      "document.title",
    );
    expect(module.state.evalInCalls).toEqual([
      { frame: 3n, source: "document.title" },
    ]);
    expect(await tab.evaluate("1 + 1", { frame: 3, timeoutMs: 25 })).toBe(
      "1 + 1",
    );
    expect(module.state.evaluateInCalls).toEqual([
      { frame: 3n, source: "1 + 1", timeoutMs: 25n },
    ]);

    expect(await tab.getFullAXTree()).toMatchObject({
      root: handle,
      truncated: true,
    });
    expect(module.state.fullAXTreeCalls).toEqual([undefined]);
    await tab.getFullAXTree({ maxNodes: 5, root: handle });
    expect(module.state.fullAXTreeCalls[1]).toEqual({
      root: handle,
      includeIgnored: true,
      includeText: true,
      maxNodes: 5,
      includeFrames: false,
    });

    expect(await tab.nodeBox(handle)).toEqual({
      x: 1,
      y: 2,
      width: 3,
      height: 4,
    });
    expect(await tab.nodeQuads(handle)).toHaveLength(1);
    expect((await tab.nodeState(handle)).value).toBe("hello");
    expect(await tab.nodeAttributes(handle)).toEqual([["id", "email"]]);
    expect(await tab.focusNode(handle)).toEqual(handle);
    expect(await tab.hitTest(4, 5)).toEqual(handle);
    expect(await tab.querySelector("#email")).toEqual(handle);
    expect(await tab.querySelectorAll("input")).toEqual([handle]);
    expect(module.state.queryCalls).toEqual([
      { root: undefined, selector: "#email" },
      { root: undefined, selector: "input" },
    ]);
    await tab.scrollIntoView(handle);
    expect(module.state.scrollCalls).toEqual([handle]);

    await tab.setFileInputFiles(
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

    await tab.setExtraHTTPHeaders([{ name: "x-probe", value: "on" }]);
    await tab.setBlockedURLs(["https://blocked.test/*"]);
    await tab.stopLoading();
    expect(module.state.extraHeaders).toEqual([
      { name: "x-probe", value: "on" },
    ]);
    expect(module.state.blockedUrls).toEqual(["https://blocked.test/*"]);
    expect(module.state.stopLoadingCalls).toBe(1);

    expect(await tab.windowId()).toBe(tab.owner);
    expect(await tab.windowOpener()).toBeNull();
    expect(await tab.isClosed()).toBe(false);

    await browser.close();
  });

  test("translates DOM error payloads into DomNodeError", async () => {
    const { browser, module } = await createBrowser();
    const context = await browser.createUserContext();
    const tab = await context.createTab();
    module.state.domError = { tag: "stale" };

    await expect(tab.nodeBox(handle)).rejects.toThrow(DomNodeError);
    try {
      await tab.querySelector("div");
    } catch (error) {
      expect(error).toBeInstanceOf(DomNodeError);
      expect((error as DomNodeError).code).toBe("stale");
    }

    module.state.domError = { tag: "failed", val: "boom" };
    await expect(tab.nodeState(handle)).rejects.toThrow("boom");
    module.state.domError = undefined;
    expect(await tab.nodeBox(handle)).toBeNull();

    await browser.close();
  });

  test("converts ergonomic input into the WIT event shape", async () => {
    const { browser, module } = await createBrowser();
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    await tab.dispatchInput({ tag: "key-down", val: "A" });
    await tab.dispatchInput({ tag: "key-up", val: { key: "A", modifiers: 8 } });
    await tab.dispatchInput({
      tag: "pointer-move",
      val: { x: 1, y: 2, button: 0 },
    });
    await tab.dispatchInput({
      tag: "touch-start",
      val: { x: 3, y: 4, button: 0, modifiers: 2 },
    });
    await tab.dispatchInput({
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

    await browser.close();
  });

  test("converts screenshot defaults and rejects bad quality", async () => {
    const { browser, module } = await createBrowser();
    const context = await browser.createUserContext();
    const tab = await context.createTab();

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
    ).rejects.toThrow(TinyBrowserError);
    expect(module.state.screenshotRequests).toHaveLength(2);
    await browser.close();
  });
});

// https://w3c.github.io/webdriver-bidi/#module-webExtension
describe("extensions", () => {
  test("installs, lists, triggers, and uninstalls", async () => {
    const { browser } = await createBrowser();
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    const extension = await browser.installExtension(
      {
        type: "files",
        files: { "manifest.json": new Uint8Array([1, 2, 3]) },
        rootPathForId: "/tmp/extension",
      },
      {
        grant: {
          permissions: ["storage"],
          hostPermissions: ["https://example.test/*"],
        },
      },
    );
    expect((await browser.getExtensions()).map((listed) => listed.id)).toEqual([
      extension.id,
    ]);

    const popup = await extension.triggerAction(tab);
    expect(popup).not.toBeNull();
    expect(await popup?.url()).toBe(
      `chrome-extension://${extension.id}/popup.html`,
    );

    await extension.uninstall();
    expect(await browser.getExtensions()).toEqual([]);
    expect(await extension.isUninstalled()).toBe(true);
    await expect(extension.triggerAction(tab)).rejects.toThrow(
      BrowserDisposedError,
    );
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
      await browser.installExtension(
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
    await browser.close();
  });

  test("rejects a listed grant without both arrays", async () => {
    const { browser } = await createBrowser();
    await expect(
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
    ).rejects.toThrow(TinyBrowserError);
    await browser.close();
  });
});
