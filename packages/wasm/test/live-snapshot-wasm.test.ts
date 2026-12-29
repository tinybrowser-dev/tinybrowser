import { describe, test, expect, beforeAll, afterAll } from "vitest";

import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import type { Server } from "node:http";
import type { Duplex } from "node:stream";
import { fileURLToPath } from "node:url";

import * as Clock from "effect/Clock";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import {
  BindError,
  MemoryFileSystem,
  Network,
  SNAPSHOT_FORMAT_VERSION,
  SnapshotError,
  TinyBrowser,
  WASM_PAGE_BYTES,
  Wasi,
  WasmModule,
  WebSocketFactory,
  createMinimalWasi,
  fetchHttpClientLayer,
  headerWebSocket,
} from "../dist/index.js";
import type {
  BrowserSnapshot,
  BrowserTab,
  ClockRestorePolicy,
  LogLevel,
  PrepareSnapshotOptions,
  RestoreSnapshotOptions,
  TinyBrowserService,
} from "../dist/index.js";
import type {
  BrowserTabPromise,
  TinyBrowserPromise,
  UserContextPromise,
} from "../dist/promise/index.js";
import { instantiate } from "../dist/wasm/tinybrowser.js";
import {
  launchLiveBrowser,
  loadCoreModuleBytes,
  restoreLiveBrowser,
} from "./live-harness.js";
import { waitUntil } from "./test-support.js";

const WASM_DIRECTORY = fileURLToPath(new URL("../dist/wasm/", import.meta.url));
const FONT_PATH = fileURLToPath(
  new URL("../../../crates/renderer/testdata/tiny.ttf", import.meta.url),
);

const BOOT_PREPARE: PrepareSnapshotOptions = {
  mode: "boot-only",
  inFlightIo: "fail-if-pending",
  dropRenderCaches: false,
};
const LIVE_PREPARE: PrepareSnapshotOptions = {
  mode: "live-tabs",
  inFlightIo: "fail-if-pending",
  dropRenderCaches: false,
};
const FROZEN_RESTORE: RestoreSnapshotOptions = {
  clock: { kind: "keep-frozen" },
  rng: { kind: "keep-frozen" },
};
const HOST_RESTORE: RestoreSnapshotOptions = {
  clock: { kind: "advance-to-host" },
  rng: { kind: "reseed-from-host" },
};
const ONE_HOUR_MS = 3_600_000;

async function expectSnapshotError(
  fn: () => Promise<unknown>,
): Promise<SnapshotError> {
  try {
    await fn();
  } catch (error) {
    expect(error).toBeInstanceOf(SnapshotError);
    return error as SnapshotError;
  }
  throw new Error("expected SnapshotError to be rejected");
}

async function expectBindError(fn: () => Promise<unknown>): Promise<BindError> {
  try {
    await fn();
  } catch (error) {
    expect(error).toBeInstanceOf(BindError);
    return error as BindError;
  }
  throw new Error("expected BindError to be rejected");
}

async function evaluateJson(
  tab: BrowserTabPromise,
  expression: string,
): Promise<unknown> {
  return JSON.parse(await tab.evaluate(`JSON.stringify(${expression})`));
}

function evaluateJsonEffect(tab: BrowserTab, expression: string) {
  return Effect.map(tab.evaluate(`JSON.stringify(${expression})`), (raw) =>
    JSON.parse(raw),
  );
}

async function stepUntil(
  tab: BrowserTabPromise,
  what: string,
  expression: string,
  timeoutMs = 10_000,
): Promise<unknown> {
  return waitUntil(what, timeoutMs, async () => {
    await tab.step();
    const value = await evaluateJson(tab, expression);
    return value === null || value === false ? undefined : value;
  });
}

async function bindOnlyTab(browser: TinyBrowserPromise): Promise<{
  context: UserContextPromise;
  tab: BrowserTabPromise;
}> {
  const [contextId] = await browser.userContextIds();
  if (contextId === undefined) throw new Error("no user context restored");
  const context = await browser.bindUserContext(contextId);
  const [tabId] = await context.tabIds();
  if (tabId === undefined) throw new Error("no tab restored");
  return { context, tab: await context.bindTab(tabId) };
}

function bindOnlyTabEffect(browser: TinyBrowserService) {
  return Effect.gen(function* () {
    const [contextId] = yield* browser.userContextIds;
    if (contextId === undefined) {
      return yield* Effect.die("no user context restored");
    }
    const context = yield* browser.bindUserContext(contextId);
    const [tabId] = yield* context.tabIds;
    if (tabId === undefined) {
      return yield* Effect.die("no tab restored");
    }
    const tab = yield* context.bindTab(tabId);
    return { context, tab };
  });
}

async function snapshotPage(
  html: string,
  url: string,
  prepare: PrepareSnapshotOptions = LIVE_PREPARE,
): Promise<BrowserSnapshot> {
  const source = await launchLiveBrowser(WASM_DIRECTORY);
  try {
    const context = await source.createUserContext();
    const tab = await context.createTab();
    await tab.setContent(html, url, { waitUntil: "load" });
    return await source.prepareSnapshot(prepare);
  } finally {
    await source.close();
  }
}

function readClockEffect(tab: BrowserTab) {
  return Effect.map(
    evaluateJsonEffect(tab, "[Date.now() - t0, performance.now() - p0, late]"),
    (value) => value as [number, number, boolean],
  );
}

function withRng(rng: RestoreSnapshotOptions["rng"]): RestoreSnapshotOptions {
  return { clock: { kind: "keep-frozen" }, rng };
}

class ShiftedClock implements Clock.Clock {
  readonly #base = Clock.Clock.defaultValue();
  readonly shiftMs: number;

  constructor(shiftMs: number) {
    this.shiftMs = shiftMs;
  }

  currentTimeMillisUnsafe(): number {
    return this.#base.currentTimeMillisUnsafe() + this.shiftMs;
  }

  get currentTimeMillis(): Effect.Effect<number> {
    return Effect.sync(() => this.currentTimeMillisUnsafe());
  }

  currentTimeNanosUnsafe(): bigint {
    return (
      this.#base.currentTimeNanosUnsafe() + BigInt(this.shiftMs) * 1_000_000n
    );
  }

  get currentTimeNanos(): Effect.Effect<bigint> {
    return Effect.sync(() => this.currentTimeNanosUnsafe());
  }

  monotonicTimeNanosUnsafe(): bigint {
    return (
      this.#base.monotonicTimeNanosUnsafe() + BigInt(this.shiftMs) * 1_000_000n
    );
  }

  get monotonicTimeNanos(): Effect.Effect<bigint> {
    return Effect.sync(() => this.monotonicTimeNanosUnsafe());
  }

  sleep(duration: Parameters<Clock.Clock["sleep"]>[0]): Effect.Effect<void> {
    return this.#base.sleep(duration);
  }
}

async function hostEnvironment(wasi: Layer.Layer<Wasi> = Wasi.layer({})) {
  const bytes = await loadCoreModuleBytes(WASM_DIRECTORY);
  return Layer.mergeAll(
    WasmModule.layerBytes(bytes),
    Network.layer(),
    WebSocketFactory.layer(headerWebSocket),
    MemoryFileSystem.layer({}),
    wasi,
  ).pipe(Layer.provide(fetchHttpClientLayer(globalThis.fetch)));
}

async function withRestoredEffect<A, E>(
  snapshot: BrowserSnapshot,
  restore: RestoreSnapshotOptions,
  hostClock: Clock.Clock,
  use: (browser: TinyBrowserService) => Effect.Effect<A, E>,
  wasi?: Layer.Layer<Wasi>,
): Promise<A> {
  const environment = await hostEnvironment(wasi);
  return Effect.runPromise(
    Effect.scoped(
      Effect.flatMap(TinyBrowser, use).pipe(
        Effect.provide(
          TinyBrowser.layerFromSnapshot({ instantiate, snapshot, restore }).pipe(
            Layer.provide(environment),
            Layer.provide(Layer.succeed(Clock.Clock, hostClock)),
          ),
        ),
      ),
    ),
  );
}

const WS_GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

describe("live Wasm boot snapshot", () => {
  test("a boot snapshot keeps fonts and extensions in two independent clones", async () => {
    const extensionFiles: Record<string, Uint8Array> = {
      "manifest.json": new TextEncoder().encode(
        JSON.stringify({
          manifest_version: 3,
          name: "Snapshot Smoke Extension",
          version: "1.0.0",
        }),
      ),
    };
    const source = await launchLiveBrowser(WASM_DIRECTORY, {
      fonts: [readFileSync(FONT_PATH)],
    });
    let snapshot: BrowserSnapshot;
    let installedId: string;
    try {
      const installed = await source.installExtension(
        {
          type: "files",
          rootPathForId: "/snapshot-smoke-ext",
          files: extensionFiles,
        },
        { grant: "declared" },
      );
      installedId = installed.id;
      snapshot = await source.prepareSnapshot(BOOT_PREPARE);
      expect(await source.isFrozen()).toBe(true);
      expect(snapshot.manifest).toMatchObject({
        formatVersion: SNAPSHOT_FORMAT_VERSION,
        mode: "boot-only",
        extensionCount: 1,
        fontFamilyCount: await source.fontFamilyCount(),
        userContexts: [],
        abortedIo: {
          fetches: 0,
          websockets: 0,
          fileReads: 0,
          extensionReads: 0,
        },
      });
      expect(snapshot.memory.byteLength % WASM_PAGE_BYTES).toBe(0);
      expect(snapshot.memory.byteLength).toBe(snapshot.manifest.memoryBytes);
      expect(snapshot.buildId.byteLength).toBe(32);
      expect(
        (await expectSnapshotError(() => source.createUserContext())).reason
          ._tag,
      ).toBe("BrowserFrozen");
    } finally {
      await source.close();
    }

    for (const label of ["clone-b", "clone-c"]) {
      const clone = await restoreLiveBrowser(WASM_DIRECTORY, {
        snapshot,
        restore: HOST_RESTORE,
      });
      try {
        expect(await clone.isFrozen()).toBe(false);
        expect(await clone.fontFamilyCount()).toBe(
          snapshot.manifest.fontFamilyCount,
        );
        expect((await clone.getExtensions()).map((extension) => extension.id)).toEqual([
          installedId,
        ]);
        const context = await clone.createUserContext();
        const tab = await context.createTab();
        await tab.setContent(
          `<!doctype html><p id="tag">${label}</p><script>document.getElementById("tag").textContent += ":ok"</script>`,
          `https://${label}.snapshot.test/`,
          { waitUntil: "load" },
        );
        expect(
          await tab.evaluate('document.getElementById("tag").textContent'),
        ).toBe(`${label}:ok`);
        await tab.close();
        await context.close();
      } finally {
        await clone.close();
      }
    }
  }, 60_000);

  test("the Effect API prepares, unfreezes and restores with a log level override", async () => {
    const environment = await hostEnvironment();
    const snapshot = await Effect.runPromise(
      Effect.scoped(
        Effect.gen(function* () {
          const browser = yield* TinyBrowser;
          const captured = yield* TinyBrowser.prepareSnapshot(BOOT_PREPARE);
          expect(yield* browser.isFrozen).toBe(true);
          yield* TinyBrowser.unfreezeSnapshot();
          expect(yield* browser.isFrozen).toBe(false);
          return captured;
        }).pipe(
          Effect.provide(
            TinyBrowser.layer({ instantiate, logLevel: "error" }).pipe(
              Layer.provide(environment),
            ),
          ),
        ),
      ),
    );

    const logs: Array<{ level: LogLevel; message: string }> = [];
    const evaluated = await Effect.runPromise(
      Effect.scoped(
        Effect.gen(function* () {
          const browser = yield* TinyBrowser;
          const context = yield* browser.createUserContext();
          const tab = yield* context.createTab;
          yield* tab.setContent(
            '<!doctype html><script>console.log("rehydrated-log")</script><p id="r">effect-ok</p>',
            "https://effect-restore.test/",
            { waitUntil: "load" },
          );
          return yield* tab.evaluate('document.getElementById("r").textContent');
        }).pipe(
          Effect.provide(
            TinyBrowser.layerFromSnapshot({
              instantiate,
              snapshot,
              restore: { ...HOST_RESTORE, logLevel: "debug" },
              onLog: (level, message) => {
                logs.push({ level, message });
              },
            }).pipe(Layer.provide(environment)),
          ),
        ),
      ),
    );
    expect(evaluated).toBe("effect-ok");
    expect(logs.length).toBeGreaterThan(0);
  }, 60_000);

  test("boot-only refuses open tabs, and restore refuses mismatched snapshots", async () => {
    const source = await launchLiveBrowser(WASM_DIRECTORY);
    let snapshot: BrowserSnapshot;
    try {
      const context = await source.createUserContext();
      const tab = await context.createTab();
      expect(
        (await expectSnapshotError(() => source.prepareSnapshot(BOOT_PREPARE)))
          .reason,
      ).toEqual({
        _tag: "OpenResources",
        counts: {
          userContexts: 1,
          tabs: 1,
          cdpSessions: 0,
          webdriverSessions: 0,
        },
      });
      expect(await source.isFrozen()).toBe(false);
      await tab.close();
      await context.close();

      expect(
        (
          await expectSnapshotError(() =>
            source.prepareSnapshot({ ...BOOT_PREPARE, dropRenderCaches: true }),
          )
        ).reason._tag,
      ).toBe("Unsupported");

      snapshot = await source.prepareSnapshot(BOOT_PREPARE);
    } finally {
      await source.close();
    }

    const flipped = new Uint8Array(snapshot.buildId);
    flipped[0] = (flipped[0] ?? 0) ^ 0xff;
    const buildMismatch = await expectSnapshotError(() =>
      restoreLiveBrowser(WASM_DIRECTORY, {
        snapshot: { ...snapshot, buildId: flipped },
        restore: HOST_RESTORE,
      }),
    );
    expect(buildMismatch.reason._tag).toBe("BuildMismatch");

    const versionMismatch = await expectSnapshotError(() =>
      restoreLiveBrowser(WASM_DIRECTORY, {
        snapshot: {
          ...snapshot,
          manifest: {
            ...snapshot.manifest,
            formatVersion: snapshot.manifest.formatVersion + 1,
          },
        },
        restore: HOST_RESTORE,
      }),
    );
    expect(versionMismatch.reason).toEqual({
      _tag: "FormatVersionMismatch",
      expected: SNAPSHOT_FORMAT_VERSION + 1,
      actual: SNAPSHOT_FORMAT_VERSION,
    });

    const unaligned = await expectSnapshotError(() =>
      restoreLiveBrowser(WASM_DIRECTORY, {
        snapshot: { ...snapshot, memory: new Uint8Array(100) },
        restore: HOST_RESTORE,
      }),
    );
    expect(unaligned.reason._tag).toBe("MemoryUnaligned");

    const badSeed = await expectSnapshotError(() =>
      restoreLiveBrowser(WASM_DIRECTORY, {
        snapshot,
        restore: {
          clock: { kind: "keep-frozen" },
          rng: { kind: "set-seed", seed: -1n },
        },
      }),
    );
    expect(badSeed.reason._tag).toBe("InvalidOption");
  }, 60_000);
});

describe("live Wasm live-tab snapshot", () => {
  test("DOM, JS heap, cookies, storage and a pending timer survive into three independent clones", async () => {
    const origin = "https://state.snapshot.test";
    const source = await launchLiveBrowser(WASM_DIRECTORY);
    let snapshot: BrowserSnapshot;
    let contextId: string;
    let tabId: bigint;
    try {
      const context = await source.createUserContext();
      const tab = await context.createTab();
      contextId = context.id;
      tabId = tab.id;
      expect(await context.setCookie(`${origin}/`, "session=abc; Path=/")).toBe(
        true,
      );
      await tab.setContent(
        `<!doctype html><p id="v">source</p><script>
          globalThis.counter = 41;
          localStorage.setItem("k", "persisted");
          sessionStorage.setItem("s", "tab-scoped");
          setTimeout(() => { document.getElementById("v").textContent = "timer fired"; }, 400);
        </script>`,
        `${origin}/`,
        { waitUntil: "load" },
      );
      expect(
        await evaluateJson(tab, 'document.getElementById("v").textContent'),
      ).toBe("source");
      snapshot = await source.prepareSnapshot(LIVE_PREPARE);
      expect(snapshot.manifest.mode).toBe("live-tabs");
      expect(snapshot.manifest.userContexts).toEqual([
        { id: contextId, tabs: [tabId] },
      ]);
      expect((await expectSnapshotError(() => tab.url())).reason._tag).toBe(
        "BrowserFrozen",
      );
    } finally {
      await source.close();
    }

    const clones = await Promise.all(
      [1, 2, 3].map(() =>
        restoreLiveBrowser(WASM_DIRECTORY, { snapshot, restore: FROZEN_RESTORE }),
      ),
    );
    try {
      const bound = await Promise.all(
        clones.map(async (clone) => {
          expect(await clone.userContextIds()).toEqual([contextId]);
          const context = await clone.bindUserContext(contextId);
          expect(await clone.bindUserContext(contextId)).toBe(context);
          expect(await context.tabIds()).toEqual([tabId]);
          const tab = await context.bindTab(tabId);
          expect(await context.bindTab(tabId)).toBe(tab);
          return { context, tab };
        }),
      );

      for (const [index, { context, tab }] of bound.entries()) {
        expect(await tab.url()).toBe(`${origin}/`);
        expect(await evaluateJson(tab, "globalThis.counter")).toBe(41);
        expect(await context.localStorage(origin)).toContainEqual({
          key: "k",
          value: "persisted",
        });
        expect(await tab.sessionStorage(origin)).toContainEqual({
          key: "s",
          value: "tab-scoped",
        });
        expect((await context.getCookies()).map((cookie) => cookie.name)).toContain(
          "session",
        );
        await tab.evaluate(`globalThis.counter += ${index + 1}`);
      }
      for (const [index, { tab }] of bound.entries()) {
        expect(await evaluateJson(tab, "globalThis.counter")).toBe(42 + index);
        expect(
          await stepUntil(
            tab,
            "the restored timer",
            'document.getElementById("v").textContent === "timer fired"',
          ),
        ).toBe(true);
      }
    } finally {
      await Promise.all(clones.map((clone) => clone.close()));
    }
  }, 120_000);

  test("clock policies: keep-frozen, advance-to-host and set-explicit", async () => {
    const snapshot = await snapshotPage(
      `<!doctype html><script>
        globalThis.t0 = Date.now();
        globalThis.p0 = performance.now();
        globalThis.late = false;
        setTimeout(() => { globalThis.late = true; }, 30 * 60 * 1000);
      </script>`,
      "https://clock.snapshot.test/",
    );
    const hourAhead = new ShiftedClock(ONE_HOUR_MS);
    const restoreWith = (clock: ClockRestorePolicy) =>
      withRestoredEffect(
        snapshot,
        { clock, rng: { kind: "keep-frozen" } },
        hourAhead,
        (browser) =>
          Effect.gen(function* () {
            const { tab } = yield* bindOnlyTabEffect(browser);
            for (let step = 0; step < 5; step += 1) yield* tab.step;
            const [wallDelta, monotonicDelta, late] =
              yield* readClockEffect(tab);
            const now = (yield* evaluateJsonEffect(tab, "Date.now()")) as number;
            return { wallDelta, monotonicDelta, late, now };
          }),
      );

    const frozen = await restoreWith({ kind: "keep-frozen" });
    expect(frozen.wallDelta).toBeLessThan(60_000);
    expect(frozen.monotonicDelta).toBeLessThan(60_000);
    expect(frozen.late).toBe(false);

    const advanced = await restoreWith({ kind: "advance-to-host" });
    expect(advanced.wallDelta).toBeGreaterThanOrEqual(ONE_HOUR_MS);
    expect(advanced.monotonicDelta).toBeGreaterThanOrEqual(
      ONE_HOUR_MS - 60_000,
    );
    expect(advanced.late).toBe(true);

    const epochMillis = 1_700_000_000_000;
    const explicit = await restoreWith({ kind: "set-explicit", epochMillis });
    expect(explicit.now).toBeGreaterThanOrEqual(epochMillis);
    expect(explicit.now).toBeLessThan(epochMillis + 60_000);
    expect(explicit.monotonicDelta).toBeGreaterThanOrEqual(0);
  }, 120_000);

  test("a host whose monotonic clock runs behind the snapshot is refused", async () => {
    const snapshot = await snapshotPage(
      "<!doctype html><p>clock</p>",
      "https://backwards.snapshot.test/",
    );
    const brokenWasi = Layer.succeed(Wasi, {
      makeImports: () => createMinimalWasi({ monotonicNs: () => 1n }),
    });
    const error = await expectSnapshotError(() =>
      withRestoredEffect(
        snapshot,
        FROZEN_RESTORE,
        Clock.Clock.defaultValue(),
        () => Effect.void,
        brokenWasi,
      ),
    );
    expect(error.reason._tag).toBe("ClockWentBackwards");
  }, 60_000);

  test("rng policies: keep-frozen replays, reseed-from-host diverges, set-seed is reproducible", async () => {
    const snapshot = await snapshotPage(
      "<!doctype html><p>rng</p>",
      "https://rng.snapshot.test/",
    );
    const sample = async (restore: RestoreSnapshotOptions) => {
      const clone = await restoreLiveBrowser(WASM_DIRECTORY, {
        snapshot,
        restore,
      });
      try {
        const { tab } = await bindOnlyTab(clone);
        return {
          math: (await evaluateJson(
            tab,
            "Array.from({ length: 4 }, Math.random)",
          )) as number[],
          crypto: (await evaluateJson(
            tab,
            "Array.from(crypto.getRandomValues(new Uint32Array(4)))",
          )) as number[],
        };
      } finally {
        await clone.close();
      }
    };

    const frozenA = await sample(withRng({ kind: "keep-frozen" }));
    const frozenB = await sample(withRng({ kind: "keep-frozen" }));
    expect(frozenA.math).toEqual(frozenB.math);
    expect(frozenA.crypto).not.toEqual(frozenB.crypto);

    const hostA = await sample(withRng({ kind: "reseed-from-host" }));
    const hostB = await sample(withRng({ kind: "reseed-from-host" }));
    expect(hostA.math).not.toEqual(hostB.math);
    expect(hostA.math).not.toEqual(frozenA.math);

    const seededA = await sample(withRng({ kind: "set-seed", seed: 42n }));
    const seededB = await sample(withRng({ kind: "set-seed", seed: 42n }));
    const seededOther = await sample(withRng({ kind: "set-seed", seed: 43n }));
    expect(seededA.math).toEqual(seededB.math);
    expect(seededA.math).not.toEqual(frozenA.math);
    expect(seededA.math).not.toEqual(seededOther.math);
    expect(seededA.crypto).not.toEqual(seededB.crypto);
  }, 120_000);

  describe("in-flight I/O", () => {
    let server: Server;
    let base: string;
    const sockets = new Set<Duplex>();

    beforeAll(async () => {
      server = createServer((request, response) => {
        if (request.url === "/hang") return;
        response.writeHead(404).end();
      });
      server.on("upgrade", (request, socket) => {
        sockets.add(socket);
        const key = request.headers["sec-websocket-key"];
        // https://www.rfc-editor.org/rfc/rfc6455#section-4.2.2
        const accept = createHash("sha1")
          .update(`${key}${WS_GUID}`)
          .digest("base64");
        socket.write(
          "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" +
            `Sec-WebSocket-Accept: ${accept}\r\n\r\n`,
        );
      });
      server.on("connection", (socket) => {
        sockets.add(socket);
      });
      await new Promise<void>((resolve) => {
        server.listen(0, "127.0.0.1", resolve);
      });
      const address = server.address();
      if (address === null || typeof address === "string") {
        throw new Error("no port");
      }
      base = `http://127.0.0.1:${address.port}`;
    });

    afterAll(async () => {
      for (const socket of sockets) socket.destroy();
      await new Promise<void>((resolve) => {
        server.close(() => resolve());
      });
    });

    test("fail-if-pending refuses, abort-pending fails the fetch and the WebSocket before freezing", async () => {
      const source = await launchLiveBrowser(WASM_DIRECTORY);
      try {
        const context = await source.createUserContext();
        const tab = await context.createTab();
        await tab.setContent(
          `<!doctype html><script>
            globalThis.fetchResult = "pending";
            fetch("/hang").then(() => { fetchResult = "resolved"; }, (error) => { fetchResult = error.name; });
            globalThis.socketState = "connecting";
            globalThis.closeCode = null;
            const socket = new WebSocket("${base.replace("http", "ws")}/socket");
            socket.onopen = () => { socketState = "open"; };
            socket.onclose = (event) => { socketState = "closed"; closeCode = event.code; };
          </script>`,
          `${base}/page`,
          { waitUntil: "load" },
        );
        await stepUntil(tab, "the WebSocket to open", 'socketState === "open"');

        const refused = await expectSnapshotError(() =>
          source.prepareSnapshot(LIVE_PREPARE),
        );
        expect(refused.reason).toEqual({
          _tag: "InFlightIo",
          counts: {
            fetches: 1,
            websockets: 1,
            fileReads: 0,
            extensionReads: 0,
          },
        });
        expect(await source.isFrozen()).toBe(false);

        const snapshot = await source.prepareSnapshot({
          ...LIVE_PREPARE,
          inFlightIo: "abort-pending",
        });
        expect(snapshot.manifest.abortedIo).toEqual({
          fetches: 1,
          websockets: 1,
          fileReads: 0,
          extensionReads: 0,
        });

        const clone = await restoreLiveBrowser(WASM_DIRECTORY, {
          snapshot,
          restore: HOST_RESTORE,
        });
        try {
          const restored = (await bindOnlyTab(clone)).tab;
          expect(
            await stepUntil(
              restored,
              "the aborted fetch to reject",
              'fetchResult !== "pending" && fetchResult',
            ),
          ).toBe("TypeError");
          expect(
            await stepUntil(
              restored,
              "the aborted WebSocket to close",
              "closeCode",
            ),
          ).toBe(1006);
        } finally {
          await clone.close();
        }

        await source.unfreezeSnapshot();
        expect(
          await stepUntil(
            tab,
            "the source fetch to reject",
            'fetchResult !== "pending" && fetchResult',
          ),
        ).toBe("TypeError");
        expect(
          await stepUntil(tab, "the source WebSocket to close", "closeCode"),
        ).toBe(1006);
      } finally {
        await source.close();
      }
    }, 120_000);
  });

  test("bindings never close on release; close() does; unknown ids and frozen browsers are refused", async () => {
    const browser = await launchLiveBrowser(WASM_DIRECTORY);
    try {
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      expect(await browser.bindUserContext(context.id)).toBe(context);

      browser.raw.bindUserContext(context.id)[Symbol.dispose]?.();
      context.raw.bindTab(tab.id)[Symbol.dispose]?.();
      expect(await browser.userContextIds()).toEqual([context.id]);
      expect(await context.tabIds()).toEqual([tab.id]);

      expect(
        (await expectBindError(() => browser.bindUserContext("missing")))
          .reason,
      ).toEqual({
        _tag: "NoSuchUserContext",
        id: "missing",
      });
      expect(
        (await expectBindError(() => context.bindTab(999_999n))).reason,
      ).toEqual({
        _tag: "NoSuchTab",
        id: 999_999n,
      });

      const cdp = await browser.createCdpSession();
      expect(
        (await expectSnapshotError(() => browser.prepareSnapshot(LIVE_PREPARE)))
          .reason,
      ).toEqual({
        _tag: "OpenResources",
        counts: {
          userContexts: 1,
          tabs: 1,
          cdpSessions: 1,
          webdriverSessions: 0,
        },
      });
      cdp.dispose();

      await browser.prepareSnapshot(LIVE_PREPARE);
      expect(() => browser.raw.bindUserContext(context.id)).toThrow();
      expect(
        (await expectSnapshotError(() => browser.bindUserContext(context.id)))
          .reason._tag,
      ).toBe("BrowserFrozen");
      await browser.unfreezeSnapshot();

      await tab.close();
      expect(await tab.isDisposed()).toBe(true);
      expect(await context.tabIds()).toEqual([]);
      await context.close();
      expect(await context.isDisposed()).toBe(true);
      expect(await browser.userContextIds()).toEqual([]);
    } finally {
      await browser.close();
    }
  }, 60_000);
});
