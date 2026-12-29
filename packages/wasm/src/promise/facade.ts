import type { Socket as EffectSocket } from "effect/socket/Socket";
import * as Cause from "effect/Cause";
import * as Duration from "effect/Duration";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import type * as ManagedRuntime from "effect/ManagedRuntime";
import * as Scope from "effect/Scope";
import * as Stream from "effect/Stream";

import type { CdpAdapter, CdpSession } from "../cdp.js";
import type {
  BrowserExtension,
  BrowserTab,
  CreateUserContextOptions,
  EvaluateOptions,
  ExtensionInstallSource,
  ExtensionLifetime,
  ExtensionSourceKind,
  IdleOptions,
  InstallExtensionOptions,
  NavigationOptions,
  StreamDeltasOptions,
  TinyBrowser,
  TinyBrowserService,
  UserContext,
} from "../driver.js";
import type { HostBridge } from "../host-bridge.js";
import type { BrowserSnapshot, PrepareSnapshotOptions } from "../snapshot.js";
import { BrowserDisposedError } from "../types.js";
import type {
  AxNode,
  AxTree,
  AxTreeOptions,
  ContentSize,
  DomRect,
  FetchHeader,
  FrameEvent,
  FrameInfo,
  Identity,
  InputEvent,
  NavigationResponse,
  NavigationResult,
  NodeHandle,
  NodeState,
  PromptHandler,
  RawBrowser,
  RawExtensionAction,
  RawTab,
  RawUserContext,
  RenderedDelta,
  RenderedFrame,
  ScreenshotRequest,
  StepResult,
  StorageCookie,
  StorageEntry,
  StorageState,
  TabState,
  UploadFile,
  WaitUntil,
} from "../types.js";
import type { WebDriverAdapter, WebDriverCore } from "../webdriver.js";

export const INTERNAL_BROWSER = Symbol.for(
  "@tinybrowser/wasm/promise/internal-browser",
);

const TAB_RAW_HANDLE = new WeakMap<BrowserTabPromise, BrowserTab>();
const TAB_PROMISE_CACHE = new WeakMap<BrowserTab, BrowserTabPromise>();
const CONTEXT_PROMISE_CACHE = new WeakMap<UserContext, UserContextPromise>();
const EXTENSION_RAW_HANDLE = new WeakMap<
  BrowserExtensionPromise,
  BrowserExtension
>();

export interface PromiseBudgetOptions {
  readonly timeoutMs?: number;
  readonly timeout?: Duration.Input;
  readonly maxSteps?: number;
  readonly maxIdleSteps?: number;
  readonly signal?: AbortSignal;
}

export interface PromiseNavigationOptions extends PromiseBudgetOptions {
  readonly waitUntil?: WaitUntil;
}

export interface PromiseIdleOptions extends PromiseBudgetOptions {
  readonly waitUntil?: "networkidle" | "quiet";
}

export interface PromiseEvaluateOptions {
  readonly frame?: bigint | number;
  readonly timeoutMs?: number;
  readonly timeout?: Duration.Input;
}

export interface PromiseStreamDeltasOptions {
  readonly intervalMs?: number;
  readonly interval?: Duration.Input;
  readonly skipEmpty?: boolean;
}

export interface OpenedTabPromise {
  readonly id: bigint;
  readonly opener?: bigint;
  readonly tab: BrowserTabPromise;
}

export interface BrowserExtensionPromise {
  readonly id: string;
  readonly name: string;
  readonly version: string;
  readonly lifetime: ExtensionLifetime;
  readonly source: ExtensionSourceKind;
  triggerAction(tab: BrowserTabPromise): Promise<BrowserTabPromise | null>;
  actionView(tab?: BrowserTabPromise): Promise<RawExtensionAction>;
  uninstall(): Promise<void>;
  isUninstalled(): Promise<boolean>;
  [Symbol.asyncDispose](): Promise<void>;
}

export interface BrowserTabPromise {
  readonly id: bigint;
  readonly owner: bigint;
  readonly raw: RawTab;
  events(): Promise<AsyncIterable<FrameEvent>>;
  promptHandler(): Promise<PromptHandler | undefined>;
  setPromptHandler(handler: PromptHandler | null): Promise<void>;
  url(): Promise<string>;
  title(): Promise<string>;
  text(): Promise<string>;
  userAgent(): Promise<string>;
  setUserAgentOverride(value?: Identity): Promise<void>;
  canGoBack(): Promise<boolean>;
  canGoForward(): Promise<boolean>;
  navigate(
    url: string,
    options?: PromiseNavigationOptions,
  ): Promise<NavigationResult>;
  setContent(
    html: string,
    url?: string,
    options?: PromiseNavigationOptions,
  ): Promise<NavigationResult>;
  traverseHistory(
    delta: number,
    options?: PromiseNavigationOptions,
  ): Promise<NavigationResult>;
  waitForIdle(options?: PromiseIdleOptions): Promise<NavigationResult>;
  step(): Promise<StepResult>;
  evaluate(
    expression: string,
    options?: PromiseEvaluateOptions,
  ): Promise<string>;
  frames(): Promise<FrameInfo[]>;
  contentSize(frame?: bigint | number): Promise<ContentSize>;
  documentGeneration(frame?: bigint | number): Promise<bigint>;
  getFullAXTree(options?: Partial<AxTreeOptions>): Promise<AxTree>;
  getPartialAXTree(node: NodeHandle): Promise<AxNode>;
  nodeBox(node: NodeHandle): Promise<DomRect | null>;
  nodeQuads(node: NodeHandle): Promise<DomRect[]>;
  nodeState(node: NodeHandle): Promise<NodeState>;
  nodeAttributes(node: NodeHandle): Promise<Array<[string, string]>>;
  scrollIntoView(node: NodeHandle): Promise<void>;
  focusNode(node: NodeHandle): Promise<NodeHandle | null>;
  hitTest(x: number, y: number): Promise<NodeHandle | null>;
  querySelector(selector: string, root?: NodeHandle): Promise<NodeHandle | null>;
  querySelectorAll(selector: string, root?: NodeHandle): Promise<NodeHandle[]>;
  setFileInputFiles(
    selector: string,
    files: ReadonlyArray<UploadFile>,
    append?: boolean,
  ): Promise<void>;
  setExtraHTTPHeaders(headers: ReadonlyArray<FetchHeader>): Promise<void>;
  setBlockedURLs(patterns: ReadonlyArray<string>): Promise<void>;
  stopLoading(): Promise<void>;
  captureScreenshot(request: ScreenshotRequest): Promise<Uint8Array>;
  dispatchInput(event: InputEvent): Promise<void>;
  windowId(): Promise<bigint | null>;
  windowOpener(): Promise<bigint | null>;
  isClosed(): Promise<boolean>;
  setViewport(width: number, height: number): Promise<void>;
  setDeviceScaleFactor(value: number): Promise<void>;
  deviceScaleFactor(): Promise<number>;
  render(width: number, height: number): Promise<RenderedFrame>;
  renderDelta(width: number, height: number): Promise<RenderedDelta>;
  streamDeltas(
    width: number,
    height: number,
    options?: PromiseStreamDeltasOptions,
  ): AsyncIterable<RenderedDelta>;
  sessionStorage(origin: string): Promise<StorageEntry[]>;
  exportTabState(): Promise<TabState>;
  importTabState(state: TabState): Promise<void>;
  lastResponse(): Promise<NavigationResponse | null>;
  addPreloadScript(script: string): Promise<bigint>;
  removePreloadScript(id: bigint): Promise<void>;
  addBinding(name: string): Promise<void>;
  waitForWake(delayMs: number, signal?: AbortSignal): Promise<void>;
  reload(options?: PromiseNavigationOptions): Promise<NavigationResult>;
  restoreTabState(
    state: TabState,
    options?: PromiseNavigationOptions,
  ): Promise<NavigationResult>;
  close(): Promise<void>;
  isDisposed(): Promise<boolean>;
  [Symbol.asyncDispose](): Promise<void>;
}

export interface UserContextPromise {
  readonly id: string;
  readonly raw: RawUserContext;
  tabIds(): Promise<bigint[]>;
  bindTab(id: bigint): Promise<BrowserTabPromise>;
  close(): Promise<void>;
  promptHandler(): Promise<PromptHandler | undefined>;
  setPromptHandler(handler: PromptHandler | null): Promise<void>;
  userAgent(): Promise<string>;
  createTab(): Promise<BrowserTabPromise>;
  takeOpenedTabs(): Promise<OpenedTabPromise[]>;
  takeClosedTabs(): Promise<bigint[]>;
  getCookies(): Promise<StorageCookie[]>;
  setCookie(url: string, header: string): Promise<boolean>;
  deleteCookies(): Promise<void>;
  localStorage(origin: string): Promise<StorageEntry[]>;
  clearLocalStorage(origin: string): Promise<void>;
  exportStorageState(): Promise<StorageState>;
  importStorageState(state: StorageState): Promise<void>;
  addPreloadScript(script: string): Promise<bigint>;
  removePreloadScript(id: bigint): Promise<void>;
  clearCache(): Promise<void>;
  setCacheDisabled(disabled: boolean): Promise<void>;
  isDisposed(): Promise<boolean>;
  [Symbol.asyncDispose](): Promise<void>;
}

export interface TinyBrowserPromise {
  readonly [INTERNAL_BROWSER]: TinyBrowserService;
  readonly raw: RawBrowser;
  readonly bridge: HostBridge;
  fontFamilyCount(): Promise<number>;
  createUserContext(
    options?: CreateUserContextOptions,
  ): Promise<UserContextPromise>;
  userContextIds(): Promise<string[]>;
  bindUserContext(id: string): Promise<UserContextPromise>;
  registerFont(data: Uint8Array): Promise<number>;
  step(): Promise<bigint | null>;
  cdpJsonVersion(webSocketHost: string): Promise<string>;
  cdpJsonList(webSocketHost: string): Promise<string>;
  cdpJsonProtocol(): Promise<string>;
  createCdpSession(targetTab?: bigint): Promise<CdpSession>;
  cdpSocket(targetTab?: bigint): Promise<EffectSocket>;
  bidiSocket(): Promise<EffectSocket>;
  createWebDriverSession(wsBaseUrl?: string): Promise<WebDriverCore>;
  createCdpAdapter(): Promise<CdpAdapter>;
  createWebDriverAdapter(wsBaseUrl?: string): Promise<WebDriverAdapter>;
  installExtension(
    source: ExtensionInstallSource,
    options: InstallExtensionOptions,
  ): Promise<BrowserExtensionPromise>;
  uninstallExtension(
    extension: BrowserExtensionPromise | string,
  ): Promise<void>;
  getExtensions(): Promise<BrowserExtensionPromise[]>;
  prepareSnapshot(options: PrepareSnapshotOptions): Promise<BrowserSnapshot>;
  unfreezeSnapshot(): Promise<void>;
  isFrozen(): Promise<boolean>;
  isDisposed(): Promise<boolean>;
  close(): Promise<void>;
  [Symbol.asyncDispose](): Promise<void>;
}

type BrowserRuntime<E> = ManagedRuntime.ManagedRuntime<TinyBrowser, E>;

interface BrowserState<E> {
  readonly runtime: BrowserRuntime<E>;
  readonly rootScope: Scope.Closeable;
  closed: boolean;
}

function runEffect<A, E, R>(
  state: BrowserState<R>,
  what: string,
  effect: Effect.Effect<A, E>,
): Promise<A> {
  if (state.closed) {
    return Promise.reject(new BrowserDisposedError(what));
  }
  return state.runtime.runPromise(effect);
}

function toNavigationOptions(
  options: PromiseNavigationOptions | undefined,
): NavigationOptions {
  if (options === undefined) return {};
  const timeout =
    options.timeout !== undefined
      ? options.timeout
      : options.timeoutMs === undefined
        ? undefined
        : Duration.millis(options.timeoutMs);
  return {
    ...(options.waitUntil === undefined ? {} : { waitUntil: options.waitUntil }),
    ...(timeout === undefined ? {} : { timeout }),
    ...(options.maxSteps === undefined ? {} : { maxSteps: options.maxSteps }),
    ...(options.maxIdleSteps === undefined
      ? {}
      : { maxIdleSteps: options.maxIdleSteps }),
  };
}

function toIdleOptions(options: PromiseIdleOptions | undefined): IdleOptions {
  if (options === undefined) return {};
  const timeout =
    options.timeout !== undefined
      ? options.timeout
      : options.timeoutMs === undefined
        ? undefined
        : Duration.millis(options.timeoutMs);
  return {
    ...(options.waitUntil === undefined ? {} : { waitUntil: options.waitUntil }),
    ...(timeout === undefined ? {} : { timeout }),
    ...(options.maxSteps === undefined ? {} : { maxSteps: options.maxSteps }),
    ...(options.maxIdleSteps === undefined
      ? {}
      : { maxIdleSteps: options.maxIdleSteps }),
  };
}

function toEvaluateOptions(
  options: PromiseEvaluateOptions | undefined,
): EvaluateOptions {
  if (options === undefined) return {};
  const timeout =
    options.timeout !== undefined
      ? options.timeout
      : options.timeoutMs === undefined
        ? undefined
        : Duration.millis(options.timeoutMs);
  return {
    ...(options.frame === undefined ? {} : { frame: options.frame }),
    ...(timeout === undefined ? {} : { timeout }),
  };
}

function toStreamDeltasOptions(
  options: PromiseStreamDeltasOptions | undefined,
): StreamDeltasOptions {
  if (options === undefined) return {};
  const interval =
    options.interval !== undefined
      ? options.interval
      : options.intervalMs === undefined
        ? undefined
        : Duration.millis(options.intervalMs);
  return {
    ...(interval === undefined ? {} : { interval }),
    ...(options.skipEmpty === undefined ? {} : { skipEmpty: options.skipEmpty }),
  };
}

function safeUrl(tab: BrowserTab): string {
  try {
    return tab.raw.url();
  } catch {
    return "";
  }
}

function isAborted(signal: AbortSignal | undefined): boolean {
  return signal?.aborted === true;
}

async function runNavigation<E, R>(
  state: BrowserState<R>,
  tab: BrowserTab,
  effect: Effect.Effect<NavigationResult, E>,
  signal: AbortSignal | undefined,
): Promise<NavigationResult> {
  if (state.closed) {
    throw new BrowserDisposedError("BrowserTab");
  }
  if (isAborted(signal)) {
    return {
      ok: false,
      reason: "aborted",
      url: safeUrl(tab),
      steps: 0,
      idleSteps: 0,
      elapsedMs: 0,
    };
  }
  const exit = await state.runtime.runPromiseExit(
    effect,
    signal === undefined ? undefined : { signal },
  );
  if (Exit.isSuccess(exit)) return exit.value;
  if (isAborted(signal) && Cause.hasInterruptsOnly(exit.cause)) {
    return {
      ok: false,
      reason: "aborted",
      url: safeUrl(tab),
      steps: 0,
      idleSteps: 0,
      elapsedMs: 0,
    };
  }
  throw Cause.squash(exit.cause);
}

function wrapStream<A, E, R>(
  state: BrowserState<R>,
  what: string,
  stream: Stream.Stream<A, E>,
): AsyncIterable<A> {
  return {
    [Symbol.asyncIterator](): AsyncIterator<A> {
      let inner: AsyncIterator<A> | undefined;
      return {
        async next(): Promise<IteratorResult<A>> {
          if (inner === undefined) {
            const iterable = await runEffect(
              state,
              what,
              Stream.toAsyncIterableEffect(stream),
            );
            inner = iterable[Symbol.asyncIterator]();
          }
          return inner.next();
        },
        async return(value?: unknown): Promise<IteratorResult<A>> {
          if (inner?.return !== undefined) {
            return inner.return(value);
          }
          return { done: true, value: undefined };
        },
        async throw(error?: unknown): Promise<IteratorResult<A>> {
          if (inner?.throw !== undefined) {
            return inner.throw(error);
          }
          throw error;
        },
      };
    },
  };
}

function wrapTab<R>(
  state: BrowserState<R>,
  tab: BrowserTab,
  scope: Scope.Closeable | undefined,
): BrowserTabPromise {
  const existing = TAB_PROMISE_CACHE.get(tab);
  if (existing !== undefined) return existing;

  const run = <A, E>(effect: Effect.Effect<A, E>): Promise<A> =>
    runEffect(state, "BrowserTab", effect);

  const close = async (): Promise<void> => {
    if (state.closed) return;
    if (scope !== undefined) {
      await state.runtime.runPromise(Scope.close(scope, Exit.void));
      return;
    }
    await state.runtime.runPromise(tab.close);
  };

  const facade: BrowserTabPromise = {
    id: tab.id,
    owner: tab.owner,
    raw: tab.raw,
    events: async () => {
      if (state.closed) throw new BrowserDisposedError("BrowserTab");
      const subScope = await state.runtime.runPromise(
        Scope.fork(scope ?? state.rootScope),
      );
      try {
        const stream = await state.runtime.runPromise(
          tab.subscribeEvents.pipe(Effect.provideService(Scope.Scope, subScope)),
        );
        const iterable = await state.runtime.runPromise(
          Stream.toAsyncIterableEffect(stream),
        );
        const closeSub = (): Promise<void> =>
          state.closed
            ? Promise.resolve()
            : state.runtime.runPromise(Scope.close(subScope, Exit.void));
        return {
          [Symbol.asyncIterator](): AsyncIterator<FrameEvent> {
            const inner = iterable[Symbol.asyncIterator]();
            return {
              next: () => inner.next(),
              async return(value?: unknown): Promise<IteratorResult<FrameEvent>> {
                try {
                  return inner.return !== undefined
                    ? await inner.return(value)
                    : { done: true, value: undefined };
                } finally {
                  await closeSub();
                }
              },
              async throw(error?: unknown): Promise<IteratorResult<FrameEvent>> {
                try {
                  if (inner.throw !== undefined) return await inner.throw(error);
                  throw error;
                } finally {
                  await closeSub();
                }
              },
            };
          },
        };
      } catch (error) {
        await state.runtime.runPromise(Scope.close(subScope, Exit.void));
        throw error;
      }
    },
    promptHandler: () => run(tab.promptHandler),
    setPromptHandler: (handler) => run(tab.setPromptHandler(handler)),
    url: () => run(tab.url),
    title: () => run(tab.title),
    text: () => run(tab.text),
    userAgent: () => run(tab.userAgent),
    setUserAgentOverride: (value) => run(tab.setUserAgentOverride(value)),
    canGoBack: () => run(tab.canGoBack),
    canGoForward: () => run(tab.canGoForward),
    navigate: (url, options) =>
      runNavigation(
        state,
        tab,
        tab.navigate(url, toNavigationOptions(options)),
        options?.signal,
      ),
    setContent: (html, url, options) =>
      runNavigation(
        state,
        tab,
        tab.setContent(html, url, toNavigationOptions(options)),
        options?.signal,
      ),
    traverseHistory: (delta, options) =>
      runNavigation(
        state,
        tab,
        tab.traverseHistory(delta, toNavigationOptions(options)),
        options?.signal,
      ),
    waitForIdle: (options) =>
      runNavigation(
        state,
        tab,
        tab.waitForIdle(toIdleOptions(options)),
        options?.signal,
      ),
    step: () => run(tab.step),
    evaluate: (expression, options) =>
      run(tab.evaluate(expression, toEvaluateOptions(options))),
    frames: () => run(tab.frames).then((list) => [...list]),
    contentSize: (frame) => run(tab.contentSize(frame)),
    documentGeneration: (frame) => run(tab.documentGeneration(frame)),
    getFullAXTree: (options) => run(tab.getFullAXTree(options)),
    getPartialAXTree: (node) => run(tab.getPartialAXTree(node)),
    nodeBox: (node) => run(tab.nodeBox(node)),
    nodeQuads: (node) => run(tab.nodeQuads(node)).then((list) => [...list]),
    nodeState: (node) => run(tab.nodeState(node)),
    nodeAttributes: (node) =>
      run(tab.nodeAttributes(node)).then((list) =>
        list.map(([name, value]): [string, string] => [name, value]),
      ),
    scrollIntoView: (node) => run(tab.scrollIntoView(node)),
    focusNode: (node) => run(tab.focusNode(node)),
    hitTest: (x, y) => run(tab.hitTest(x, y)),
    querySelector: (selector, root) => run(tab.querySelector(selector, root)),
    querySelectorAll: (selector, root) =>
      run(tab.querySelectorAll(selector, root)).then((list) => [...list]),
    setFileInputFiles: (selector, files, append) =>
      run(tab.setFileInputFiles(selector, files, append)),
    setExtraHTTPHeaders: (headers) => run(tab.setExtraHTTPHeaders(headers)),
    setBlockedURLs: (patterns) => run(tab.setBlockedURLs(patterns)),
    stopLoading: () => run(tab.stopLoading),
    captureScreenshot: (request) => run(tab.captureScreenshot(request)),
    dispatchInput: (event) => run(tab.dispatchInput(event)),
    windowId: () => run(tab.windowId),
    windowOpener: () => run(tab.windowOpener),
    isClosed: () =>
      state.closed ? Promise.resolve(true) : state.runtime.runPromise(tab.isClosed),
    setViewport: (width, height) => run(tab.setViewport(width, height)),
    setDeviceScaleFactor: (value) => run(tab.setDeviceScaleFactor(value)),
    deviceScaleFactor: () => run(tab.deviceScaleFactor),
    render: (width, height) => run(tab.render(width, height)),
    renderDelta: (width, height) => run(tab.renderDelta(width, height)),
    streamDeltas: (width, height, options) =>
      wrapStream(
        state,
        "BrowserTab",
        tab.streamDeltas(width, height, toStreamDeltasOptions(options)),
      ),
    sessionStorage: (origin) =>
      run(tab.sessionStorage(origin)).then((list) => [...list]),
    exportTabState: () => run(tab.exportTabState),
    importTabState: (tabState) => run(tab.importTabState(tabState)),
    lastResponse: () => run(tab.lastResponse),
    addPreloadScript: (script) => run(tab.addPreloadScript(script)),
    removePreloadScript: (id) => run(tab.removePreloadScript(id)),
    addBinding: (name) => run(tab.addBinding(name)),
    waitForWake: async (delayMs, signal) => {
      if (state.closed) throw new BrowserDisposedError("BrowserTab");
      if (isAborted(signal)) return;
      const exit = await state.runtime.runPromiseExit(
        tab.waitForWake(Duration.millis(delayMs)),
        signal === undefined ? undefined : { signal },
      );
      if (Exit.isSuccess(exit)) return;
      if (isAborted(signal) && Cause.hasInterruptsOnly(exit.cause)) return;
      throw Cause.squash(exit.cause);
    },
    reload: (options) =>
      runNavigation(
        state,
        tab,
        tab.reload(toNavigationOptions(options)),
        options?.signal,
      ),
    restoreTabState: (tabState, options) =>
      runNavigation(
        state,
        tab,
        tab.restoreTabState(tabState, toNavigationOptions(options)),
        options?.signal,
      ),
    close,
    isDisposed: () =>
      state.closed
        ? Promise.resolve(true)
        : state.runtime.runPromise(tab.isDisposed),
    [Symbol.asyncDispose]: close,
  };

  TAB_RAW_HANDLE.set(facade, tab);
  TAB_PROMISE_CACHE.set(tab, facade);
  return facade;
}

function wrapUserContext<R>(
  state: BrowserState<R>,
  context: UserContext,
  scope: Scope.Closeable | undefined,
): UserContextPromise {
  const existing = CONTEXT_PROMISE_CACHE.get(context);
  if (existing !== undefined) return existing;

  const run = <A, E>(effect: Effect.Effect<A, E>): Promise<A> =>
    runEffect(state, "UserContext", effect);

  const close = async (): Promise<void> => {
    if (state.closed) return;
    if (scope !== undefined) {
      await state.runtime.runPromise(Scope.close(scope, Exit.void));
      return;
    }
    await state.runtime.runPromise(context.close);
  };

  const facade: UserContextPromise = {
    id: context.id,
    raw: context.raw,
    tabIds: () => run(context.tabIds).then((list) => [...list]),
    bindTab: async (id) => {
      const tab = await run(context.bindTab(id));
      return wrapTab(state, tab, undefined);
    },
    close,
    promptHandler: () => run(context.promptHandler),
    setPromptHandler: (handler) => run(context.setPromptHandler(handler)),
    userAgent: () => run(context.userAgent),
    createTab: async () => {
      if (state.closed) throw new BrowserDisposedError("UserContext");
      const tabScope = await state.runtime.runPromise(
        scope === undefined ? Scope.make() : Scope.fork(scope),
      );
      try {
        const tab = await state.runtime.runPromise(
          context.createTab.pipe(Effect.provideService(Scope.Scope, tabScope)),
        );
        return wrapTab(state, tab, tabScope);
      } catch (error) {
        await state.runtime.runPromise(Scope.close(tabScope, Exit.void));
        throw error;
      }
    },
    takeOpenedTabs: async () => {
      const opened = await run(context.takeOpenedTabs);
      return opened.map((entry) => ({
        id: entry.id,
        ...(entry.opener === undefined ? {} : { opener: entry.opener }),
        tab: wrapTab(state, entry.tab, undefined),
      }));
    },
    takeClosedTabs: () => run(context.takeClosedTabs).then((list) => [...list]),
    getCookies: () => run(context.getCookies).then((list) => [...list]),
    setCookie: (url, header) => run(context.setCookie(url, header)),
    deleteCookies: () => run(context.deleteCookies),
    localStorage: (origin) =>
      run(context.localStorage(origin)).then((list) => [...list]),
    clearLocalStorage: (origin) => run(context.clearLocalStorage(origin)),
    exportStorageState: () => run(context.exportStorageState),
    importStorageState: (storageState) =>
      run(context.importStorageState(storageState)),
    addPreloadScript: (script) => run(context.addPreloadScript(script)),
    removePreloadScript: (id) => run(context.removePreloadScript(id)),
    clearCache: () => run(context.clearCache),
    setCacheDisabled: (disabled) => run(context.setCacheDisabled(disabled)),
    isDisposed: () =>
      state.closed
        ? Promise.resolve(true)
        : state.runtime.runPromise(context.isDisposed),
    [Symbol.asyncDispose]: close,
  };
  CONTEXT_PROMISE_CACHE.set(context, facade);
  return facade;
}

function wrapExtension<R>(
  state: BrowserState<R>,
  extension: BrowserExtension,
  scope: Scope.Closeable | undefined,
): BrowserExtensionPromise {
  const run = <A, E>(effect: Effect.Effect<A, E>): Promise<A> =>
    runEffect(state, "BrowserExtension", effect);

  const uninstall = async (): Promise<void> => {
    if (state.closed) return;
    if (scope !== undefined) {
      await state.runtime.runPromise(Scope.close(scope, Exit.void));
      return;
    }
    await state.runtime.runPromise(extension.uninstall);
  };

  const facade: BrowserExtensionPromise = {
    id: extension.id,
    name: extension.name,
    version: extension.version,
    lifetime: extension.lifetime,
    source: extension.source,
    triggerAction: async (tab) => {
      const rawTab = TAB_RAW_HANDLE.get(tab);
      if (rawTab === undefined) {
        throw new TypeError("tab does not belong to this browser");
      }
      const popup = await run(extension.triggerAction(rawTab));
      return popup === null ? null : wrapTab(state, popup, undefined);
    },
    actionView: async (tab) => {
      const rawTab = tab === undefined ? undefined : TAB_RAW_HANDLE.get(tab);
      if (tab !== undefined && rawTab === undefined) {
        throw new TypeError("tab does not belong to this browser");
      }
      return run(extension.actionView(rawTab));
    },
    uninstall,
    isUninstalled: () =>
      state.closed
        ? Promise.resolve(true)
        : state.runtime.runPromise(extension.isUninstalled),
    [Symbol.asyncDispose]: uninstall,
  };

  EXTENSION_RAW_HANDLE.set(facade, extension);
  return facade;
}

export function wrapTinyBrowser<R>(
  runtime: BrowserRuntime<R>,
  browser: TinyBrowserService,
  rootScope: Scope.Closeable,
): TinyBrowserPromise {
  const state: BrowserState<R> = { runtime, rootScope, closed: false };
  const run = <A, E>(effect: Effect.Effect<A, E>): Promise<A> =>
    runEffect(state, "TinyBrowser", effect);

  let closing: Promise<void> | undefined;
  const close = (): Promise<void> => {
    closing ??= (async () => {
      state.closed = true;
      try {
        await runtime.runPromise(Scope.close(rootScope, Exit.void));
      } finally {
        await runtime.dispose();
      }
    })();
    return closing;
  };

  const acquireInRoot = <A, E>(
    effect: Effect.Effect<A, E, Scope.Scope>,
  ): Promise<A> =>
    run(effect.pipe(Effect.provideService(Scope.Scope, rootScope)));

  return {
    [INTERNAL_BROWSER]: browser,
    raw: browser.raw,
    bridge: browser.bridge,
    fontFamilyCount: () => run(browser.fontFamilyCount),
    createUserContext: async (options) => {
      if (state.closed) throw new BrowserDisposedError("TinyBrowser");
      const contextScope = await runtime.runPromise(Scope.fork(rootScope));
      try {
        const context = await runtime.runPromise(
          browser
            .createUserContext(options)
            .pipe(Effect.provideService(Scope.Scope, contextScope)),
        );
        return wrapUserContext(state, context, contextScope);
      } catch (error) {
        await runtime.runPromise(Scope.close(contextScope, Exit.void));
        throw error;
      }
    },
    userContextIds: () => run(browser.userContextIds).then((list) => [...list]),
    bindUserContext: async (id) => {
      const context = await run(browser.bindUserContext(id));
      return wrapUserContext(state, context, undefined);
    },
    registerFont: (data) => run(browser.registerFont(data)),
    step: () => run(browser.step),
    cdpJsonVersion: (webSocketHost) =>
      run(browser.cdpJsonVersion(webSocketHost)),
    cdpJsonList: (webSocketHost) => run(browser.cdpJsonList(webSocketHost)),
    cdpJsonProtocol: () => run(browser.cdpJsonProtocol),
    createCdpSession: (targetTab) =>
      acquireInRoot(browser.createCdpSession(targetTab)),
    cdpSocket: (targetTab) => acquireInRoot(browser.cdpSocket(targetTab)),
    bidiSocket: () => acquireInRoot(browser.bidiSocket),
    createWebDriverSession: (wsBaseUrl) =>
      acquireInRoot(browser.createWebDriverSession(wsBaseUrl)),
    createCdpAdapter: () => acquireInRoot(browser.createCdpAdapter),
    createWebDriverAdapter: (wsBaseUrl) =>
      acquireInRoot(browser.createWebDriverAdapter(wsBaseUrl)),
    installExtension: async (source, options) => {
      if (state.closed) throw new BrowserDisposedError("TinyBrowser");
      const extensionScope = await runtime.runPromise(Scope.fork(rootScope));
      try {
        const extension = await runtime.runPromise(
          browser
            .installExtension(source, options)
            .pipe(Effect.provideService(Scope.Scope, extensionScope)),
        );
        return wrapExtension(state, extension, extensionScope);
      } catch (error) {
        await runtime.runPromise(Scope.close(extensionScope, Exit.void));
        throw error;
      }
    },
    uninstallExtension: (extension) => {
      if (typeof extension === "string") {
        return run(browser.uninstallExtension(extension));
      }
      const rawExtension = EXTENSION_RAW_HANDLE.get(extension);
      return run(browser.uninstallExtension(rawExtension ?? extension.id));
    },
    getExtensions: async () => {
      const list = await run(browser.getExtensions);
      return list.map((extension) => wrapExtension(state, extension, undefined));
    },
    prepareSnapshot: (options) => run(browser.prepareSnapshot(options)),
    unfreezeSnapshot: () => run(browser.unfreezeSnapshot),
    isFrozen: () =>
      state.closed ? Promise.resolve(false) : runtime.runPromise(browser.isFrozen),
    isDisposed: () =>
      state.closed ? Promise.resolve(true) : runtime.runPromise(browser.isDisposed),
    close,
    [Symbol.asyncDispose]: close,
  };
}
