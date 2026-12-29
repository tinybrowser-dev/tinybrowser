import coreWasm from "@tinybrowser/wasm/dist/wasm/tinybrowser.core.wasm";
import core2Wasm from "@tinybrowser/wasm/dist/wasm/tinybrowser.core2.wasm";
import core3Wasm from "@tinybrowser/wasm/dist/wasm/tinybrowser.core3.wasm";
import { instantiate } from "@tinybrowser/wasm/instantiate";
import { CORE_MODULE_NAMES, MemoryFileSystem, WebSocketFactory, headerWebSocket, makeFetchHttpClient, makeNetwork, Network, TinyBrowser, WasmModule, Wasi } from "@tinybrowser/wasm";
import type { FetchLike, FetchOutcome, FetchRequest, FrameEvent, NetworkService, PromptHandler, TabState } from "@tinybrowser/wasm";
import { createTinyBrowserFromLayer } from "@tinybrowser/wasm/promise";
import type { BrowserTabPromise, PromiseNavigationOptions, TinyBrowserPromise, UserContextPromise } from "@tinybrowser/wasm/promise";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import type * as HttpClient from "effect/http/HttpClient";

import { executorFonts } from "./fonts.js";
import type { PageSnapshot } from "./navigation.js";
import { collectScrollMetrics, formatSnapshot } from "./snapshot.js";
import type { SnapshotResult } from "./snapshot.js";
import { appendLogs, getSession, loadSnapshotState, loadStorageState, loadTabState, saveArtifact, saveSessionState, saveSnapshotState } from "./store.js";
import type { LogEntryInput, SessionProfile, SqlLike, StoredSnapshot } from "./store.js";

const MAX_BODY_BYTES = 4 * 1024 * 1024;
const DEFAULT_VIEWPORT = {
  width: 1280,
  height: 800,
  deviceScaleFactor: 1,
} as const;
const SNAPSHOT_MAX_NODES = 2000;

const NETWORK_OPTIONS = {
  maxBodyBytes: MAX_BODY_BYTES,
  stripCloudflareHeaders: true,
} as const;

class OwnerNetwork implements NetworkService {
  readonly #clients = new Map<bigint, HttpClient.HttpClient>();

  register(owner: bigint, fetch: FetchLike): void {
    if (this.#clients.has(owner)) {
      throw new Error(`fetch client already registered for owner ${owner}`);
    }
    this.#clients.set(owner, makeFetchHttpClient(fetch));
  }

  unregister(owner: bigint): void {
    this.#clients.delete(owner);
  }

  exchange(request: FetchRequest): Effect.Effect<FetchOutcome> {
    const client = this.#clients.get(request.owner);
    if (client === undefined) {
      return Effect.succeed({ tag: "err", val: "cancelled" });
    }
    return makeNetwork(client, NETWORK_OPTIONS).exchange(request);
  }
}

const ownerNetwork = new OwnerNetwork();

const BROWSER_LAYER = TinyBrowser.layer({
  instantiate,
  fonts: executorFonts(),
}).pipe(
  Layer.provide(
    WasmModule.layerModules({
      [CORE_MODULE_NAMES.core]: coreWasm,
      [CORE_MODULE_NAMES.core2]: core2Wasm,
      [CORE_MODULE_NAMES.core3]: core3Wasm,
    }),
  ),
  Layer.provide(Layer.succeed(Network, ownerNetwork)),
  Layer.provide(WebSocketFactory.layer(headerWebSocket)),
  Layer.provide(MemoryFileSystem.layer({})),
  Layer.provide(Wasi.layer()),
);

function stableTabState(state: TabState): TabState {
  if (state.url !== "about:blank") return state;
  const entry = state.history[state.historyIndex];
  if (entry === undefined) return state;
  const url = entry.tag === "remote" ? entry.val : entry.val[0];
  if (url === state.url) return state;
  return { ...state, url };
}

let browserPromise: Promise<TinyBrowserPromise> | undefined;

async function createBrowser(): Promise<TinyBrowserPromise> {
  try {
    return await createTinyBrowserFromLayer(BROWSER_LAYER);
  } catch (error) {
    browserPromise = undefined;
    throw error;
  }
}

function getBrowser(): Promise<TinyBrowserPromise> {
  if (browserPromise === undefined) {
    browserPromise = createBrowser();
  }
  return browserPromise;
}

function promptHandler(policy: SessionProfile["dialogPolicy"]): PromptHandler {
  if (policy === "accept") {
    return (prompt) => ({
      tag: "accepted",
      val: prompt.defaultValue ?? "",
    });
  }
  return () => ({ tag: "dismissed" });
}

async function applyProfile(
  context: UserContextPromise,
  tab: BrowserTabPromise,
  profile: SessionProfile,
): Promise<void> {
  for (const script of profile.initScripts ?? []) {
    await context.addPreloadScript(script);
  }
  await context.setPromptHandler(promptHandler(profile.dialogPolicy));
  const viewport = profile.viewport ?? DEFAULT_VIEWPORT;
  await tab.setDeviceScaleFactor(viewport.deviceScaleFactor ?? 1);
  await tab.setViewport(viewport.width, viewport.height);
  if (profile.extraHeaders !== undefined && profile.extraHeaders.length > 0) {
    await tab.setExtraHTTPHeaders(
      profile.extraHeaders.map((header) => ({
        name: header.name,
        value: header.value,
      })),
    );
  }
  if (profile.blockedUrls !== undefined && profile.blockedUrls.length > 0) {
    await tab.setBlockedURLs([...profile.blockedUrls]);
  }
}

function consoleLog(event: FrameEvent): LogEntryInput | undefined {
  switch (event.event.tag) {
    case "console":
      return {
        kind: "console",
        level: event.event.val[0],
        text: event.event.val[1],
      };
    case "exception-thrown": {
      const exception = event.event.val;
      return {
        kind: "pageerror",
        level: "error",
        text: `${exception.text} (${exception.filename}:${exception.line}:${exception.column})`,
      };
    }
    case "script-failed":
      return { kind: "pageerror", level: "error", text: "script failed" };
    case "fetch":
      return { kind: "network", level: "info", text: `fetch ${event.event.val}` };
    case "fetch-failed":
      return { kind: "network", level: "error", text: "fetch failed" };
    case "navigated":
      return { kind: "network", level: "info", text: `navigated ${event.event.val}` };
    case "navigation-failed":
      return {
        kind: "network",
        level: "error",
        text: `navigation failed: ${event.event.val}`,
      };
    default:
      return undefined;
  }
}

function drainTabLogs(
  tab: BrowserTabPromise,
  captured: readonly FrameEvent[] = [],
): LogEntryInput[] {
  const entries: LogEntryInput[] = [];
  for (const event of [...captured, ...tab.raw.events()]) {
    const entry = consoleLog(event);
    if (entry !== undefined) entries.push(entry);
  }
  return entries;
}

export function recentErrors(
  entries: readonly LogEntryInput[],
): LogEntryInput[] {
  return entries.filter(
    (entry) => entry.kind === "pageerror" || entry.level === "error",
  );
}

export interface CaptureSnapshotOptions {
  readonly maxChars?: number;
  readonly interactiveOnly?: boolean;
  readonly includeFrames?: boolean;
  readonly sql?: SqlLike;
  readonly sessionId?: string;
  readonly tabId?: string;
  readonly previous?: StoredSnapshot;
}

export interface CapturedSnapshot {
  readonly result: SnapshotResult;
  readonly handle?: string;
}

export async function captureSnapshot(
  tab: BrowserTabPromise,
  options: CaptureSnapshotOptions = {},
): Promise<CapturedSnapshot> {
  const tree = await tab.getFullAXTree({
    includeIgnored: false,
    includeText: true,
    maxNodes: SNAPSHOT_MAX_NODES,
    includeFrames: options.includeFrames === true,
  });
  const scroll = await collectScrollMetrics(tab);
  const sql = options.sql;
  const sessionId = options.sessionId;
  const tabId = options.tabId;
  const stored = sql !== undefined && sessionId !== undefined && tabId !== undefined;
  const previous =
    options.previous ??
    (sql !== undefined && sessionId !== undefined && tabId !== undefined
      ? loadSnapshotState(sql, sessionId, tabId)
      : undefined);
  const result = formatSnapshot(
    {
      tree,
      url: await tab.url(),
      title: await tab.title(),
      scroll,
      ...(previous === undefined ? {} : { previous }),
    },
    {
      ...(options.maxChars === undefined ? {} : { maxChars: options.maxChars }),
      ...(options.interactiveOnly === undefined
        ? {}
        : { interactiveOnly: options.interactiveOnly }),
    },
  );

  let handle: string | undefined;
  if (
    stored &&
    result.truncated.text &&
    sql !== undefined &&
    sessionId !== undefined
  ) {
    handle = saveArtifact(sql, {
      sessionId,
      kind: "snapshot",
      content: result.fullText,
    }).handle;
  }
  if (
    stored &&
    sql !== undefined &&
    sessionId !== undefined &&
    tabId !== undefined
  ) {
    saveSnapshotState(sql, sessionId, tabId, {
      snapshotId: result.snapshotId,
      url: result.url,
      docGeneration: result.docGeneration,
      refs: result.refs,
      seenFingerprints: result.seenFingerprints,
      createdAt: Date.now(),
    });
  }
  return { result, ...(handle === undefined ? {} : { handle }) };
}

export interface SessionTabOptions {
  readonly sessionId: string;
  readonly tabId: string;
  readonly fetch: FetchLike;
  readonly userAgent?: string;
  readonly restore?: boolean;
  readonly navigation?: PromiseNavigationOptions;
}

interface SessionTab {
  readonly context: UserContextPromise;
  readonly tab: BrowserTabPromise;
  readonly tabId: string;
  readonly storedState: TabState | undefined;
  drainLogs(): LogEntryInput[];
}

export type SessionTabWork<T> = (session: SessionTab) => Promise<T> | T;

export async function withSessionTab<T>(
  sql: SqlLike,
  options: SessionTabOptions,
  work: SessionTabWork<T>,
): Promise<T> {
  const engine = await getBrowser();
  const session = getSession(sql, options.sessionId);
  const profile = session?.profile ?? {};
  const storedState = loadTabState(sql, options.sessionId, options.tabId);
  const storageState = loadStorageState(sql, options.sessionId);
  const userAgent = options.userAgent ?? profile.userAgent;
  const context = await engine.createUserContext({
    storageState,
    ...(userAgent === undefined ? {} : { identity: { userAgent } }),
  });
  const tab = await context.createTab();
  const owner = tab.owner;
  ownerNetwork.register(owner, options.fetch);
  const captured: FrameEvent[] = [];
  const eventsIterator = (await tab.events())[Symbol.asyncIterator]();
  const pumpEvents = (async () => {
    for (;;) {
      const next = await eventsIterator.next();
      if (next.done) break;
      captured.push(next.value);
    }
  })().catch(() => undefined);
  const drainLogs = (): LogEntryInput[] => {
    const events = [...captured];
    captured.length = 0;
    return drainTabLogs(tab, events);
  };

  let started = false;
  let result: T | undefined;
  let failure: { readonly error: unknown } | undefined;

  try {
    await applyProfile(context, tab, profile);
    if (storedState !== undefined) {
      if (options.restore === true && storedState.url !== "about:blank") {
        const restored = await tab.restoreTabState(
          storedState,
          options.navigation ?? {},
        );
        if (!restored.ok) {
          throw new Error(
            `navigation failed: ${restored.reason}${restored.error === undefined ? "" : `: ${restored.error}`}`,
          );
        }
      } else {
        await tab.importTabState(storedState);
      }
    }
    started = true;
    result = await work({
      context,
      tab,
      tabId: options.tabId,
      storedState,
      drainLogs,
    });
  } catch (error) {
    failure = { error };
  } finally {
    const pending = drainLogs();
    if (pending.length > 0) {
      try {
        appendLogs(sql, options.sessionId, options.tabId, pending);
      } catch (error) {
        if (failure === undefined) failure = { error };
      }
    }
    if (started) {
      try {
        saveSessionState(sql, {
          sessionId: options.sessionId,
          storageState: await context.exportStorageState(),
          tab: {
            tabId: options.tabId,
            state: stableTabState(await tab.exportTabState()),
          },
          userAgent: await context.userAgent(),
        });
      } catch (error) {
        if (failure === undefined) failure = { error };
      }
    }
    try {
      await eventsIterator.return?.(undefined);
      await pumpEvents;
      await tab.close();
      await context.close();
    } finally {
      ownerNetwork.unregister(owner);
    }
  }

  if (failure !== undefined) throw failure.error;
  return result as T;
}

export interface EphemeralTabOptions<T> {
  readonly fetch: FetchLike;
  readonly profile?: SessionProfile;
  readonly work: (tab: BrowserTabPromise) => Promise<T> | T;
}

export async function withEphemeralTab<T>(
  options: EphemeralTabOptions<T>,
): Promise<T> {
  const engine = await getBrowser();
  const profile = options.profile ?? {};
  const context = await engine.createUserContext(
    profile.userAgent === undefined
      ? {}
      : { identity: { userAgent: profile.userAgent } },
  );
  const tab = await context.createTab();
  const owner = tab.owner;
  ownerNetwork.register(owner, options.fetch);

  let failure: { readonly error: unknown } | undefined;
  let result: T | undefined;
  try {
    await applyProfile(context, tab, profile);
    result = await options.work(tab);
  } catch (error) {
    failure = { error };
  } finally {
    try {
      await tab.close();
      await context.close();
    } finally {
      ownerNetwork.unregister(owner);
    }
  }

  if (failure !== undefined) throw failure.error;
  return result as T;
}

export async function pageSnapshot(
  tab: BrowserTabPromise,
): Promise<PageSnapshot> {
  return {
    url: await tab.url(),
    title: await tab.title(),
    text: await tab.text(),
  };
}
