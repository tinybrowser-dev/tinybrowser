import type { Socket as EffectSocket } from "effect/socket/Socket";
import * as Clock from "effect/Clock";
import * as Context from "effect/Context";
import * as Effect from "effect/Effect";
import * as FileSystem from "effect/FileSystem";
import * as FiberMap from "effect/FiberMap";
import * as FiberSet from "effect/FiberSet";
import * as Layer from "effect/Layer";
import * as Option from "effect/Option";
import * as Queue from "effect/Queue";
import * as Schema from "effect/Schema";

import {
  cookieFromWit,
  decodeDomString,
  storageStateFromWit,
  storageStateToWit,
  tabStateFromWit,
  tabStateToWit,
} from "./state.js";
import { CdpAdapter, CdpSession } from "./cdp.js";
import { createCdpSocket } from "./cdp-socket.js";
import { createBidiSocket } from "./bidi-socket.js";
import { BrowserDisposedError, DomNodeError, resourceDispose } from "./types.js";
import { Network } from "./network.js";
import { readExtensionDirectory, readFiles } from "./file-reads.js";
import { WasmModule } from "./wasm-module.js";
import { Wasi } from "./wasi.js";
import { GuestClock } from "./guest-clock.js";
import {
  BindError,
  bindErrorFromRaw,
  checkBuildId,
  makeSnapshotError,
  manifestFromWit,
  prepareOptionsToWit,
  readBuildId,
  restoreOptionsToWit,
  snapshotErrorFromRaw,
  validateRestoreOptions,
  validateSnapshotMemory,
  writeSnapshotMemory,
} from "./snapshot.js";
import type {
  BrowserSnapshot,
  PrepareSnapshotOptions,
  SnapshotError,
  RestoreSnapshotOptions,
} from "./snapshot.js";
import { stepLoop } from "./step-loop.js";
import type {
  AxNode,
  AxTree,
  AxTreeOptions,
  BudgetOptions,
  ContentSize,
  DomError,
  DomRect,
  EngineExports,
  EngineProtocol,
  ExtensionReadOutcome,
  FetchHeader,
  FetchOutcome,
  FileReadOutcome,
  FrameEvent,
  FrameInfo,
  Identity,
  InputEvent,
  KeyInput,
  LogHandler,
  LogLevel,
  NavigationReason,
  NavigationResponse,
  NavigationResult,
  NodeHandle,
  NodeState,
  PromptHandler,
  PromptKind,
  PromptOutcome,
  PromptRequest,
  RawUserContext,
  RawBrowser,
  RawBrowserOptions,
  RawEngine,
  RawExtensionAction,
  RawExtensionGrant,
  RawExtensionInstallError,
  RawExtensionMissingPermissions,
  RawExtensionSource,
  RawGotoOutcome,
  RawIdentitySpec,
  RawInputEvent,
  RawInstalledExtension,
  RawOpenedTab,
  RawPointerEvent,
  RawScreenshotRequest,
  RawTab,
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
} from "./types.js";
import { WebDriverAdapter, WebDriverCore } from "./webdriver.js";
import { HostBridge } from "./host-bridge.js";
import { WebSocketFactory } from "./web-socket.js";
import type { Instantiate, InstantiateCore } from "./instantiate.js";

export const HOST_INTERFACE = "tinybrowser:browser/host";

export const DEFAULT_NAVIGATION_BUDGET = {
  timeoutMs: 25_000,
  maxSteps: 10_000,
  maxIdleSteps: 400,
} as const;

const POST_MOUNT_SETTLE_MS = 350;
const PUMP_SLICE_MS = 250;
const MIN_LOAD_TICK_MS = 50;
const NETWORK_IDLE_MS = 500;

// https://tc39.es/ecma262/#sec-systemtimezoneidentifier
function hostTimeZone(): string {
  return Intl.DateTimeFormat().resolvedOptions().timeZone;
}

function identityToWit(identity: Identity): RawIdentitySpec {
  if (identity === "tinybrowser") return { tag: "tinybrowser" };
  if (identity === "chrome") return { tag: "chrome" };
  return { tag: "custom", val: identity.userAgent };
}

function extensionSourceToWit(source: ExtensionInstallSource): RawExtensionSource {
  if (source.type === "archive") return { tag: "archive", val: source.bytes };
  return {
    tag: "files",
    val: {
      files: Object.entries(source.files),
      rootPathForId: source.rootPathForId,
    },
  };
}

function extensionGrantToWit(grant: ExtensionGrant): RawExtensionGrant {
  if (grant === "declared") return { tag: "declared" };
  if (
    !Array.isArray(grant.permissions) ||
    !Array.isArray(grant.hostPermissions)
  ) {
    throw new TypeError(
      "a listed extension grant requires permissions and hostPermissions arrays",
    );
  }
  return {
    tag: "listed",
    val: {
      permissions: [...grant.permissions],
      hostPermissions: [...grant.hostPermissions],
    },
  };
}

function extensionInstallErrorPayload(
  error: unknown,
): RawExtensionInstallError | undefined {
  if (!(error instanceof Error)) return undefined;
  const payload: unknown = Reflect.get(error, "payload");
  if (typeof payload !== "object" || payload === null) return undefined;
  switch (Reflect.get(payload, "tag")) {
    case "missing-permissions": {
      const missing: unknown = Reflect.get(payload, "val");
      if (typeof missing !== "object" || missing === null) return undefined;
      const permissions: unknown = Reflect.get(missing, "permissions");
      const hosts: unknown = Reflect.get(missing, "hosts");
      if (!isStringArray(permissions) || !isStringArray(hosts)) return undefined;
      return { tag: "missing-permissions", val: { permissions, hosts } };
    }
    case "invalid-package":
    case "persist": {
      const reason: unknown = Reflect.get(payload, "val");
      if (typeof reason !== "string") return undefined;
      return { tag: Reflect.get(payload, "tag"), val: reason };
    }
    default:
      return undefined;
  }
}

function isStringArray(value: unknown): value is string[] {
  return Array.isArray(value) && value.every((item) => typeof item === "string");
}

export class TinyBrowserError extends Schema.TaggedError<TinyBrowserError>()(
  "TinyBrowserError",
  {
    message: Schema.String,
  },
) {}

export interface TinyBrowserOptions {
  instantiate: Instantiate;
  fonts?: readonly Uint8Array[];
  loadFonts?: () => Promise<readonly Uint8Array[]>;
  onWake?: (owner: bigint) => void;
  onError?: (error: unknown) => void;
  onLog?: LogHandler;
  onUserPrompt?: PromptHandler;
  profile?: string;
  identity?: Identity;
  userAgent?: string;
  proxy?: string;
  resolve?: readonly string[];
  tlsCa?: readonly string[];
  logLevel?: string;
  rendererRequestTimeoutMs?: number;
  serviceWorkerIdleTimeoutMs?: number;
  jsHeapLimitMib?: number;
  extensionTestApi?: boolean;
  allowUserScripts?: boolean;
}

export interface RestoreTinyBrowserOptions {
  readonly instantiate: Instantiate;
  readonly snapshot: BrowserSnapshot;
  readonly restore: RestoreSnapshotOptions;
  readonly loadFonts?: () => Promise<readonly Uint8Array[]>;
  readonly onWake?: (owner: bigint) => void;
  readonly onError?: (error: unknown) => void;
  readonly onLog?: LogHandler;
  readonly onUserPrompt?: PromptHandler;
}

type EngineOptions = Omit<TinyBrowserOptions, "instantiate">;

function browserOptionsFrom(options: TinyBrowserOptions): RawBrowserOptions {
  if (options.identity !== undefined && options.userAgent !== undefined) {
    throw new Error("identity and userAgent cannot be used together");
  }
  const rendererRequestTimeoutMs = options.rendererRequestTimeoutMs;
  if (
    rendererRequestTimeoutMs !== undefined &&
    (!Number.isSafeInteger(rendererRequestTimeoutMs) ||
      rendererRequestTimeoutMs <= 0)
  ) {
    throw new RangeError(
      "rendererRequestTimeoutMs must be a positive safe integer",
    );
  }
  const serviceWorkerIdleTimeoutMs = options.serviceWorkerIdleTimeoutMs;
  if (
    serviceWorkerIdleTimeoutMs !== undefined &&
    (!Number.isSafeInteger(serviceWorkerIdleTimeoutMs) ||
      serviceWorkerIdleTimeoutMs <= 0)
  ) {
    throw new RangeError(
      "serviceWorkerIdleTimeoutMs must be a positive safe integer",
    );
  }
  const jsHeapLimitMib = options.jsHeapLimitMib;
  if (
    jsHeapLimitMib !== undefined &&
    (!Number.isInteger(jsHeapLimitMib) ||
      jsHeapLimitMib < 32 ||
      jsHeapLimitMib > 4095)
  ) {
    throw new RangeError("jsHeapLimitMib must be an integer from 32 to 4095");
  }
  return {
    profile: options.profile ?? "default",
    ...(options.identity === undefined
      ? {}
      : { identity: identityToWit(options.identity) }),
    ...(options.userAgent === undefined
      ? {}
      : { userAgent: options.userAgent }),
    ...(options.proxy === undefined ? {} : { proxy: options.proxy }),
    resolve: [...(options.resolve ?? [])],
    tlsCa: [...(options.tlsCa ?? [])],
    logLevel: options.logLevel ?? "info",
    ...(rendererRequestTimeoutMs === undefined
      ? {}
      : { rendererRequestTimeoutMs: BigInt(rendererRequestTimeoutMs) }),
    ...(serviceWorkerIdleTimeoutMs === undefined
      ? {}
      : { serviceWorkerIdleTimeoutMs: BigInt(serviceWorkerIdleTimeoutMs) }),
    ...(jsHeapLimitMib === undefined ? {} : { jsHeapLimitMib }),
    extensionTestApi: options.extensionTestApi ?? false,
    allowUserScripts: options.allowUserScripts ?? false,
  };
}

export interface CreateUserContextOptions {
  identity?: Identity;
  timeZone?: string;
  storageState?: StorageState;
  onUserPrompt?: PromptHandler;
}

export interface EvaluateOptions {
  frame?: bigint | number;
  timeoutMs?: number;
}

export interface NavigationOptions extends BudgetOptions {
  waitUntil?: WaitUntil;
}

export interface IdleOptions extends BudgetOptions {
  waitUntil?: "networkidle" | "quiet";
}

export interface OpenedTab {
  id: bigint;
  opener?: bigint;
  tab: BrowserTab;
}

export type ExtensionLifetime = "persistent" | "session";

export type ExtensionSourceKind = "unpacked" | "archive" | "webStore";

function extensionSourceKind(source: string): ExtensionSourceKind {
  switch (source) {
    case "unpacked":
      return source;
    case "archive":
      return source;
    case "webStore":
      return source;
    default:
      throw new Error(`unknown extension source ${source}`);
  }
}

export interface ExtensionInfo {
  id: string;
  name: string;
  version: string;
  lifetime: ExtensionLifetime;
  source: ExtensionSourceKind;
}

// https://w3c.github.io/webdriver-bidi/#command-webExtension-install
export type ExtensionInstallSource =
  | { type: "archive"; bytes: Uint8Array }
  | { type: "files"; files: Record<string, Uint8Array>; rootPathForId: string };

export type ExtensionGrant =
  | "declared"
  | { permissions: readonly string[]; hostPermissions: readonly string[] };

export interface InstallExtensionOptions {
  grant: ExtensionGrant;
}

export type ExtensionInstallErrorCode =
  | "missing-permissions"
  | "invalid-package"
  | "persist";

function missingPermissionsMessage(missing: RawExtensionMissingPermissions): string {
  const permissions = missing.permissions.join(", ");
  const hosts = missing.hosts.join(", ");
  if (missing.permissions.length > 0 && missing.hosts.length > 0) {
    return `API permissions [${permissions}] and host permissions [${hosts}]`;
  }
  if (missing.permissions.length > 0) return `API permissions [${permissions}]`;
  if (missing.hosts.length > 0) return `host permissions [${hosts}]`;
  return "no permissions";
}

function extensionInstallErrorMessage(payload: RawExtensionInstallError): string {
  switch (payload.tag) {
    case "missing-permissions":
      return `the grant does not cover what the manifest requires: ${missingPermissionsMessage(payload.val)}`;
    case "invalid-package":
      return payload.val;
    case "persist":
      return `extension profile write failed: ${payload.val}`;
  }
}

export class ExtensionInstallError extends Error {
  readonly code: ExtensionInstallErrorCode;
  readonly missingPermissions: readonly string[];
  readonly missingHostPermissions: readonly string[];

  constructor(payload: RawExtensionInstallError) {
    super(extensionInstallErrorMessage(payload));
    this.name = "ExtensionInstallError";
    this.code = payload.tag;
    this.missingPermissions =
      payload.tag === "missing-permissions" ? payload.val.permissions : [];
    this.missingHostPermissions =
      payload.tag === "missing-permissions" ? payload.val.hosts : [];
  }
}

interface UserContextInit {
  raw: RawUserContext;
  bridge: HostBridge;
  wakeups: OwnerWakeups;
  router: PromptRouter;
  ensureFonts: () => Promise<void>;
  isFrozen: () => boolean;
  onRelease: () => void;
}

interface BrowserTabInit {
  raw: RawTab;
  context: UserContext;
  bridge: HostBridge;
  wakeups: OwnerWakeups;
  router: PromptRouter;
  ensureFonts: () => Promise<void>;
  isFrozen: () => boolean;
  onRelease: () => void;
}

interface CapturedCore {
  readonly module: WebAssembly.Module;
  readonly memory: WebAssembly.Memory;
}

interface EngineHostInit {
  readonly root: EngineExports;
  readonly raw: RawBrowser;
  readonly bridge: HostBridge;
  readonly wakeups: OwnerWakeups;
  readonly router: PromptRouter;
  readonly wake: WakeBus;
  readonly options: EngineOptions;
  readonly retain: () => () => void;
  readonly core: CapturedCore | undefined;
  readonly clock: GuestClock;
  readonly initialFontFamilyCount: number;
}

interface PromptScope {
  tab?: BrowserTab;
  context?: UserContext;
}

class PromptRouter {
  readonly #global: PromptHandler | undefined;
  #active: PromptScope | undefined;

  constructor(handler: PromptHandler | undefined) {
    this.#global = handler;
  }

  run<T>(scope: PromptScope, operation: () => T): T {
    const previous = this.#active;
    this.#active = scope;
    try {
      return operation();
    } finally {
      this.#active = previous;
    }
  }

  handle(
    frame: bigint,
    kind: PromptKind,
    message: string,
    defaultValue: string | undefined,
  ): PromptOutcome {
    const scope = this.#active;
    const handler =
      scope?.tab?.promptHandler ??
      scope?.context?.promptHandler ??
      this.#global;
    if (handler === undefined) return { tag: "dismissed" };
    const prompt: PromptRequest = {
      frame,
      kind,
      message,
      ...(defaultValue === undefined ? {} : { defaultValue }),
    };
    return handler(prompt);
  }
}

function frameId(frame: bigint | number | undefined): bigint {
  if (frame === undefined) return 0n;
  if (typeof frame === "bigint") {
    if (frame < 0n || frame > 18_446_744_073_709_551_615n) {
      throw new RangeError("frame must be an unsigned 64-bit integer");
    }
    return frame;
  }
  if (!Number.isSafeInteger(frame) || frame < 0) {
    throw new RangeError("frame must be a non-negative safe integer");
  }
  return BigInt(frame);
}

function modifiers(value: number | undefined): number {
  const resolved = value ?? 0;
  if (!Number.isInteger(resolved) || resolved < 0 || resolved > 255) {
    throw new RangeError("modifiers must be an unsigned 8-bit integer");
  }
  return resolved;
}

function rawPointerEvent(payload: {
  x: number;
  y: number;
  button: number;
  modifiers?: number;
}): RawPointerEvent {
  return {
    x: payload.x,
    y: payload.y,
    button: payload.button,
    modifiers: modifiers(payload.modifiers),
  };
}

function rawInputEvent(event: InputEvent): RawInputEvent {
  switch (event.tag) {
    case "pointer-move":
      return { tag: "pointer-move", val: rawPointerEvent(event.val) };
    case "pointer-down":
      return { tag: "pointer-down", val: rawPointerEvent(event.val) };
    case "pointer-up":
      return { tag: "pointer-up", val: rawPointerEvent(event.val) };
    case "double-click":
      return { tag: "double-click", val: rawPointerEvent(event.val) };
    case "touch-start":
      return { tag: "touch-start", val: rawPointerEvent(event.val) };
    case "touch-move":
      return { tag: "touch-move", val: rawPointerEvent(event.val) };
    case "touch-end":
      return { tag: "touch-end", val: rawPointerEvent(event.val) };
    case "touch-cancel":
      return { tag: "touch-cancel", val: rawPointerEvent(event.val) };
    case "wheel":
      return {
        tag: "wheel",
        val: {
          x: event.val.x,
          y: event.val.y,
          deltaX: event.val.deltaX,
          deltaY: event.val.deltaY,
          modifiers: modifiers(event.val.modifiers),
        },
      };
    case "key-down":
      return { tag: "key-down", val: rawKeyEvent(event.val) };
    case "key-up":
      return { tag: "key-up", val: rawKeyEvent(event.val) };
    case "insert-text":
      return { tag: "insert-text", val: event.val };
    default: {
      const exhaustive: never = event;
      return exhaustive;
    }
  }
}

function rawKeyEvent(value: KeyInput): { key: string; modifiers: number } {
  if (typeof value === "string") return { key: value, modifiers: 0 };
  return { key: value.key, modifiers: modifiers(value.modifiers) };
}

function domErrorPayload(error: unknown): DomError | undefined {
  if (!(error instanceof Error)) return undefined;
  const payload: unknown = Reflect.get(error, "payload");
  if (typeof payload !== "object" || payload === null) return undefined;
  switch (Reflect.get(payload, "tag")) {
    case "stale":
      return { tag: "stale" };
    case "missing":
      return { tag: "missing" };
    case "failed": {
      const reason: unknown = Reflect.get(payload, "val");
      return typeof reason === "string" ? { tag: "failed", val: reason } : undefined;
    }
    default:
      return undefined;
  }
}

function withDomErrors<T>(operation: () => T): T {
  try {
    return operation();
  } catch (error) {
    const payload = domErrorPayload(error);
    if (payload === undefined) throw error;
    throw new DomNodeError(payload);
  }
}

function rawAxTreeOptions(
  options: Partial<AxTreeOptions> | undefined,
): AxTreeOptions | undefined {
  if (options === undefined) return undefined;
  return {
    ...(options.root === undefined ? {} : { root: options.root }),
    includeIgnored: options.includeIgnored ?? true,
    includeText: options.includeText ?? true,
    maxNodes: options.maxNodes ?? 0,
    includeFrames: options.includeFrames ?? false,
  };
}

function rawScreenshotRequest(
  request: ScreenshotRequest,
): RawScreenshotRequest {
  const format = request.format ?? { tag: "png" };
  let rawFormat: RawScreenshotRequest["format"];
  if (format.tag === "png") {
    rawFormat = { tag: "png" };
  } else {
    const quality = format.quality ?? 90;
    if (!Number.isInteger(quality) || quality < 0 || quality > 100) {
      throw new RangeError("screenshot jpeg quality must be an integer 0-100");
    }
    rawFormat = { tag: "jpeg", val: quality };
  }
  return {
    frame: frameId(request.frame),
    width: dimension(request.width, "screenshot width"),
    height: dimension(request.height, "screenshot height"),
    ...(request.clip === undefined ? {} : { clip: request.clip }),
    format: rawFormat,
    omitBackground: request.omitBackground ?? false,
  };
}

class OwnerWakeups {
  readonly #waiters = new Map<bigint, Set<() => void>>();

  wake(owner: bigint): void {
    const waiters = this.#waiters.get(owner);
    if (waiters === undefined) return;
    this.#waiters.delete(owner);
    for (const resolve of waiters) resolve();
  }

  wait(
    owner: bigint,
    milliseconds: number,
    signal?: AbortSignal,
  ): Promise<void> {
    if (signal?.aborted === true) return Promise.resolve();
    return new Promise((resolve) => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      let settled = false;
      const finish = (): void => {
        if (settled) return;
        settled = true;
        if (timer !== undefined) clearTimeout(timer);
        if (signal !== undefined) signal.removeEventListener("abort", finish);
        const waiters = this.#waiters.get(owner);
        if (waiters !== undefined) {
          waiters.delete(finish);
          if (waiters.size === 0) this.#waiters.delete(owner);
        }
        resolve();
      };

      timer = setTimeout(finish, milliseconds);
      let waiters = this.#waiters.get(owner);
      if (waiters === undefined) {
        waiters = new Set();
        this.#waiters.set(owner, waiters);
      }
      waiters.add(finish);
      if (signal !== undefined) {
        signal.addEventListener("abort", finish, { once: true });
        if (signal.aborted) finish();
      }
    });
  }
}

class WakeBus {
  readonly #listeners = new Set<() => void>();

  listen(listener: () => void): () => void {
    this.#listeners.add(listener);
    return () => {
      this.#listeners.delete(listener);
    };
  }

  emit(): void {
    for (const listener of [...this.#listeners]) listener();
  }
}

function requireEngineProtocol(raw: RawBrowser): EngineProtocol {
  const missing = [
    "createCdpSession",
    "step",
    "cdpJsonVersion",
    "cdpJsonList",
    "cdpJsonProtocol",
  ].find((name) => typeof Reflect.get(raw, name) !== "function");
  if (missing !== undefined) {
    throw new Error(
      `the WebAssembly engine does not expose ${missing} on its browser resource`,
    );
  }
  return raw;
}

function nowMs(): number {
  return typeof performance === "undefined" ? Date.now() : performance.now();
}

function formatError(error: unknown): string {
  if (error instanceof Error) {
    const payload: unknown = Reflect.get(error, "payload");
    return payload === undefined
      ? error.message
      : `${error.message}: ${String(payload)}`;
  }
  return typeof error === "string" ? error : String(error);
}

function safeTabUrl(tab: RawTab): string {
  try {
    return tab.url();
  } catch {
    return "";
  }
}

function tabHasContent(tab: RawTab): boolean {
  try {
    return tab.text().trim().length > 0;
  } catch {
    return false;
  }
}

function budgetValue(
  value: number | undefined,
  fallback: number,
  name: string,
): number {
  if (value === undefined) return fallback;
  if (!Number.isSafeInteger(value) || value <= 0) {
    throw new RangeError(`${name} must be a positive safe integer`);
  }
  return value;
}

function dimension(value: number, name: string): number {
  if (!Number.isSafeInteger(value) || value <= 0 || value > 4_294_967_295) {
    throw new RangeError(`${name} must be a positive 32-bit integer`);
  }
  return value;
}

function deviceScaleFactor(value: number, name: string): number {
  if (!Number.isFinite(value) || value <= 0) {
    throw new RangeError(`${name} must be a positive finite number`);
  }
  return value;
}

export interface TinyBrowser {
  readonly raw: RawBrowser;
  readonly bridge: HostBridge;
  readonly fontFamilyCount: number;
  createUserContext(options?: CreateUserContextOptions): UserContext;
  userContextIds(): string[];
  bindUserContext(id: string): UserContext;
  registerFont(data: Uint8Array): number;
  onWake(listener: () => void): () => void;
  step(): bigint | null;
  cdpJsonVersion(webSocketHost: string): string;
  cdpJsonList(webSocketHost: string): string;
  cdpJsonProtocol(): string;
  createCdpSession(targetTab?: bigint): CdpSession;
  cdpSocket(targetTab?: bigint): EffectSocket;
  bidiSocket(): EffectSocket;
  createWebDriverSession(wsBaseUrl?: string): WebDriverCore;
  createCdpAdapter(): CdpAdapter;
  installExtension(
    source: ExtensionInstallSource,
    options: InstallExtensionOptions,
  ): BrowserExtension;
  uninstallExtension(extension: BrowserExtension | string): void;
  getExtensions(): BrowserExtension[];
  createWebDriverAdapter(wsBaseUrl?: string): WebDriverAdapter;
  prepareSnapshot(options: PrepareSnapshotOptions): BrowserSnapshot;
  unfreezeSnapshot(): void;
  isFrozen(): boolean;
  isDisposed(): boolean;
  dispose(): void;
  readonly [Symbol.dispose]: () => void;
  /** @internal */
  retainStepLoop(): () => void;
}

class EngineHost implements TinyBrowser {
  readonly raw: RawBrowser;
  readonly bridge: HostBridge;
  readonly #root: EngineExports;
  readonly #wakeups: OwnerWakeups;
  readonly #router: PromptRouter;
  readonly #wake: WakeBus;
  readonly #contexts = new Map<string, UserContext>();
  readonly #adapters = new Set<{ dispose(): void }>();
  readonly #loadFonts: (() => Promise<readonly Uint8Array[]>) | undefined;
  readonly #retain: () => () => void;
  readonly #core: CapturedCore | undefined;
  readonly #clock: GuestClock;
  #fontsLoading: Promise<void> | undefined;
  #fontsLoaded = false;
  #fontFamilyCount = 0;
  #protocol: EngineProtocol | undefined;
  #frozen = false;
  #disposed = false;

  constructor(init: EngineHostInit) {
    this.#root = init.root;
    this.raw = init.raw;
    this.bridge = init.bridge;
    this.#wakeups = init.wakeups;
    this.#router = init.router;
    this.#wake = init.wake;
    this.#retain = init.retain;
    this.#core = init.core;
    this.#clock = init.clock;
    this.#fontFamilyCount = init.initialFontFamilyCount;
    this.#loadFonts = init.options.loadFonts;
    for (const font of init.options.fonts ?? []) {
      this.#fontFamilyCount += this.raw.registerFont(font);
    }
  }

  retainStepLoop(): () => void {
    return this.#retain();
  }

  get fontFamilyCount(): number {
    return this.#fontFamilyCount;
  }

  createUserContext(options: CreateUserContextOptions = {}): UserContext {
    this.#assertLive();
    const witState =
      options.storageState === undefined
        ? undefined
        : storageStateToWit(options.storageState);
    const rawContext = this.raw.createUserContext({
      ...(options.identity === undefined
        ? {}
        : { identity: identityToWit(options.identity) }),
      timeZone: options.timeZone ?? hostTimeZone(),
    });
    const context = this.#wrapUserContext(rawContext);
    if (options.onUserPrompt !== undefined) {
      context.setPromptHandler(options.onUserPrompt);
    }
    if (witState !== undefined) rawContext.importStorageState(witState);
    return context;
  }

  userContextIds(): string[] {
    this.#assertLive();
    return this.raw.userContextIds();
  }

  bindUserContext(id: string): UserContext {
    this.#assertLive();
    const bound = this.#contexts.get(id);
    if (bound !== undefined) return bound;
    let rawContext: RawUserContext;
    try {
      rawContext = this.raw.bindUserContext(id);
    } catch (error) {
      throw bindErrorFromRaw(error);
    }
    return this.#wrapUserContext(rawContext);
  }

  #wrapUserContext(rawContext: RawUserContext): UserContext {
    const id = rawContext.id();
    const context = new UserContext({
      raw: rawContext,
      bridge: this.bridge,
      wakeups: this.#wakeups,
      router: this.#router,
      ensureFonts: () => this.#ensureLazyFonts(),
      isFrozen: () => this.#frozen,
      onRelease: () => {
        this.#contexts.delete(id);
      },
    });
    this.#contexts.set(id, context);
    return context;
  }

  registerFont(data: Uint8Array): number {
    this.#assertLive();
    const families = this.raw.registerFont(data);
    this.#fontFamilyCount += families;
    return families;
  }

  onWake(listener: () => void): () => void {
    this.#assertLive();
    return this.#wake.listen(listener);
  }

  step(): bigint | null {
    this.#assertLive();
    return this.#protocolSurface().step() ?? null;
  }

  cdpJsonVersion(webSocketHost: string): string {
    this.#assertLive();
    return this.#protocolSurface().cdpJsonVersion(webSocketHost);
  }

  cdpJsonList(webSocketHost: string): string {
    this.#assertLive();
    return this.#protocolSurface().cdpJsonList(webSocketHost);
  }

  cdpJsonProtocol(): string {
    this.#assertLive();
    return this.#protocolSurface().cdpJsonProtocol();
  }

  createCdpSession(targetTab?: bigint): CdpSession {
    this.#assertLive();
    return new CdpSession(this.#protocolSurface().createCdpSession(targetTab));
  }

  cdpSocket(targetTab?: bigint): EffectSocket {
    this.#assertLive();
    return createCdpSocket(this, targetTab);
  }

  bidiSocket(): EffectSocket {
    this.#assertLive();
    return createBidiSocket(this);
  }

  createWebDriverSession(wsBaseUrl?: string): WebDriverCore {
    this.#assertLive();
    return new WebDriverCore(this.raw.createWebdriverCore(wsBaseUrl));
  }

  createCdpAdapter(): CdpAdapter {
    this.#assertLive();
    const adapter = new CdpAdapter({
      engine: this.#protocolSurface(),
      onWake: (listener) => this.onWake(listener),
    });
    this.#adapters.add(adapter);
    return adapter;
  }

  // https://w3c.github.io/webdriver-bidi/#command-webExtension-install
  installExtension(
    source: ExtensionInstallSource,
    options: InstallExtensionOptions,
  ): BrowserExtension {
    this.#assertLive();
    let id: string;
    try {
      id = this.raw.installExtension(
        extensionSourceToWit(source),
        extensionGrantToWit(options.grant),
      );
    } catch (error) {
      const payload = extensionInstallErrorPayload(error);
      if (payload === undefined) throw error;
      throw new ExtensionInstallError(payload);
    }
    const info = this.raw.extensions().find((extension) => extension.id === id);
    if (info === undefined) {
      throw new Error(`installed extension ${id} is missing from the extension list`);
    }
    return new BrowserExtension(this, info);
  }

  // https://w3c.github.io/webdriver-bidi/#command-webExtension-uninstall
  uninstallExtension(extension: BrowserExtension | string): void {
    this.#assertLive();
    const id = typeof extension === "string" ? extension : extension.id;
    this.raw.uninstallExtension(id);
    if (typeof extension !== "string") extension.markUninstalled();
  }

  getExtensions(): BrowserExtension[] {
    this.#assertLive();
    return this.raw.extensions().map((info) => new BrowserExtension(this, info));
  }

  createWebDriverAdapter(wsBaseUrl?: string): WebDriverAdapter {
    this.#assertLive();
    const adapter = new WebDriverAdapter(
      this.raw.createWebdriverCore(wsBaseUrl),
      { onWake: (listener) => this.onWake(listener) },
    );
    this.#adapters.add(adapter);
    return adapter;
  }

  prepareSnapshot(options: PrepareSnapshotOptions): BrowserSnapshot {
    if (this.#disposed) throw new BrowserDisposedError("TinyBrowser");
    if (this.#frozen) {
      throw makeSnapshotError({ _tag: "AlreadyFrozen" });
    }
    if (this.#core === undefined) {
      throw makeSnapshotError({
        _tag: "MemoryUnavailable",
        detail: "no linear memory was captured during instantiation",
      });
    }
    const buildId = readBuildId(this.#core.module);
    if (buildId instanceof Error) throw buildId;
    if (this.raw.prepareSnapshot === undefined) {
      throw makeSnapshotError({
        _tag: "Unsupported",
        detail: "engine does not implement prepareSnapshot",
      });
    }
    let rawManifest;
    try {
      rawManifest = this.raw.prepareSnapshot(prepareOptionsToWit(options));
    } catch (error) {
      throw snapshotErrorFromRaw(error);
    }
    const clock = this.#clock.read();
    const memory = new Uint8Array(this.#core.memory.buffer.slice(0));
    this.#frozen = true;
    return {
      manifest: manifestFromWit(rawManifest, memory.byteLength),
      memory,
      buildId,
      clock,
    };
  }

  unfreezeSnapshot(): void {
    if (this.#disposed) throw new BrowserDisposedError("TinyBrowser");
    if (!this.#frozen) {
      throw makeSnapshotError({ _tag: "NotFrozen" });
    }
    if (this.raw.unfreezeSnapshot === undefined) {
      throw makeSnapshotError({
        _tag: "Unsupported",
        detail: "engine does not implement unfreezeSnapshot",
      });
    }
    try {
      this.raw.unfreezeSnapshot();
    } catch (error) {
      throw snapshotErrorFromRaw(error);
    }
    this.#frozen = false;
  }

  isFrozen(): boolean {
    return this.#frozen;
  }

  isDisposed(): boolean {
    return this.#disposed;
  }

  dispose(): void {
    if (this.#disposed) return;
    this.#disposed = true;
    for (const adapter of [...this.#adapters]) adapter.dispose();
    this.#adapters.clear();
    this.bridge.cancelAll();
    for (const context of [...this.#contexts.values()]) context.release();
    this.#contexts.clear();
    this.#root._util?.stop?.();
  }

  [Symbol.dispose](): void {
    this.dispose();
  }

  async #ensureLazyFonts(): Promise<void> {
    if (this.#fontsLoaded) return;
    if (this.#fontsLoading === undefined) {
      this.#fontsLoading = (async () => {
        if (this.#loadFonts !== undefined) {
          for (const font of await this.#loadFonts()) {
            this.registerFont(font);
          }
        }
        this.#fontsLoaded = true;
      })();
    }
    await this.#fontsLoading;
  }

  #assertLive(): void {
    if (this.#disposed) throw new BrowserDisposedError("TinyBrowser");
    if (this.#frozen) throw makeSnapshotError({ _tag: "BrowserFrozen" });
  }

  #protocolSurface(): EngineProtocol {
    this.#protocol ??= requireEngineProtocol(this.raw);
    return this.#protocol;
  }
}

export class UserContext {
  readonly raw: RawUserContext;
  readonly #bridge: HostBridge;
  readonly #wakeups: OwnerWakeups;
  readonly #router: PromptRouter;
  readonly id: string;
  readonly #ensureFonts: () => Promise<void>;
  readonly #isFrozen: () => boolean;
  readonly #onRelease: () => void;
  readonly #tabs = new Map<bigint, BrowserTab>();
  #promptHandler: PromptHandler | undefined;
  #disposed = false;

  constructor(init: UserContextInit) {
    this.raw = init.raw;
    this.id = init.raw.id();
    this.#bridge = init.bridge;
    this.#wakeups = init.wakeups;
    this.#router = init.router;
    this.#ensureFonts = init.ensureFonts;
    this.#isFrozen = init.isFrozen;
    this.#onRelease = init.onRelease;
  }

  tabIds(): bigint[] {
    this.#assertLive();
    return Array.from(this.raw.tabIds());
  }

  bindTab(id: bigint): BrowserTab {
    this.#assertLive();
    const bound = this.#tabs.get(id);
    if (bound !== undefined) return bound;
    let rawTab: RawTab;
    try {
      rawTab = this.raw.bindTab(id);
    } catch (error) {
      throw bindErrorFromRaw(error);
    }
    return this.#wrapTab(rawTab);
  }

  // https://w3c.github.io/webdriver-bidi/#command-browser-removeUserContext
  close(): void {
    this.#assertLive();
    this.raw.close();
    this.release();
  }

  get promptHandler(): PromptHandler | undefined {
    return this.#promptHandler;
  }

  setPromptHandler(handler: PromptHandler | null): void {
    this.#assertLive();
    this.#promptHandler = handler ?? undefined;
  }

  userAgent(): string {
    this.#assertLive();
    return this.raw.userAgent();
  }

  createTab(): BrowserTab {
    this.#assertLive();
    const rawTab = this.#router.run({ context: this }, () =>
      this.raw.createTab(),
    );
    return this.#wrapTab(rawTab);
  }

  takeOpenedTabs(): OpenedTab[] {
    this.#assertLive();
    return this.raw.takeOpenedTabs().map((entry) => this.#wrapOpenedTab(entry));
  }

  takeClosedTabs(): bigint[] {
    this.#assertLive();
    return Array.from(this.raw.takeClosedTabs());
  }

  getCookies(): StorageCookie[] {
    this.#assertLive();
    return this.raw.getCookies().map(cookieFromWit);
  }

  setCookie(url: string, header: string): boolean {
    this.#assertLive();
    return this.raw.setCookie(url, header);
  }

  deleteCookies(): void {
    this.#assertLive();
    this.raw.deleteCookies();
  }

  localStorage(origin: string): StorageEntry[] {
    this.#assertLive();
    return this.raw.localStorage(origin).map(({ key, value }) => ({
      key: decodeDomString(key),
      value: decodeDomString(value),
    }));
  }

  clearLocalStorage(origin: string): void {
    this.#assertLive();
    this.raw.clearLocalStorage(origin);
  }

  exportStorageState(): StorageState {
    this.#assertLive();
    return storageStateFromWit(this.raw.exportStorageState());
  }

  importStorageState(state: StorageState): void {
    this.#assertLive();
    this.raw.importStorageState(storageStateToWit(state));
  }

  addPreloadScript(script: string): bigint {
    this.#assertLive();
    return this.raw.addPreloadScript(script);
  }

  removePreloadScript(id: bigint): void {
    this.#assertLive();
    this.raw.removePreloadScript(id);
  }

  clearCache(): void {
    this.#assertLive();
    this.raw.clearCache();
  }

  setCacheDisabled(disabled: boolean): void {
    this.#assertLive();
    this.raw.setCacheDisabled(disabled);
  }

  isDisposed(): boolean {
    return this.#disposed;
  }

  dispose(): void {
    if (this.#disposed) return;
    this.close();
  }

  /** @internal */
  release(): void {
    if (this.#disposed) return;
    this.#disposed = true;
    for (const tab of [...this.#tabs.values()]) tab.release();
    this.#tabs.clear();
    this.raw[resourceDispose]?.();
    this.#onRelease();
  }

  [Symbol.dispose](): void {
    this.dispose();
  }

  /** @internal */
  triggerExtensionAction(extension: string, tab: BrowserTab): BrowserTab | null {
    this.#assertLive();
    const raw = this.raw.triggerExtensionAction(extension, tab.owner());
    return raw === undefined ? null : this.#wrapTab(raw);
  }

  #wrapTab(rawTab: RawTab): BrowserTab {
    const id = rawTab.owner();
    const bound = this.#tabs.get(id);
    if (bound !== undefined) {
      rawTab[resourceDispose]?.();
      return bound;
    }
    const tab = new BrowserTab({
      raw: rawTab,
      context: this,
      bridge: this.#bridge,
      wakeups: this.#wakeups,
      router: this.#router,
      ensureFonts: this.#ensureFonts,
      isFrozen: this.#isFrozen,
      onRelease: () => {
        this.#tabs.delete(id);
      },
    });
    this.#tabs.set(id, tab);
    return tab;
  }

  #wrapOpenedTab(entry: RawOpenedTab): OpenedTab {
    return {
      id: entry.id,
      ...(entry.opener === undefined ? {} : { opener: entry.opener }),
      tab: this.#wrapTab(entry.tab),
    };
  }

  #assertLive(): void {
    if (this.#disposed) throw new BrowserDisposedError("UserContext");
    if (this.#isFrozen()) throw makeSnapshotError({ _tag: "BrowserFrozen" });
  }
}

export class BrowserTab {
  readonly raw: RawTab;
  readonly #context: UserContext;
  readonly #bridge: HostBridge;
  readonly #wakeups: OwnerWakeups;
  readonly #router: PromptRouter;
  readonly id: bigint;
  readonly #ensureFonts: () => Promise<void>;
  readonly #isFrozen: () => boolean;
  readonly #onRelease: () => void;
  readonly #owner: bigint;
  #promptHandler: PromptHandler | undefined;
  #eventListener: ((event: FrameEvent) => void) | undefined;
  #disposed = false;

  constructor(init: BrowserTabInit) {
    this.raw = init.raw;
    this.#context = init.context;
    this.#bridge = init.bridge;
    this.#wakeups = init.wakeups;
    this.#router = init.router;
    this.#ensureFonts = init.ensureFonts;
    this.#isFrozen = init.isFrozen;
    this.#onRelease = init.onRelease;
    this.#owner = init.raw.owner();
    this.id = this.#owner;
  }

  get promptHandler(): PromptHandler | undefined {
    return this.#promptHandler;
  }

  setPromptHandler(handler: PromptHandler | null): void {
    this.#assertLive();
    this.#promptHandler = handler ?? undefined;
  }

  setEventListener(listener: ((event: FrameEvent) => void) | null): void {
    this.#assertLive();
    this.#eventListener = listener ?? undefined;
  }

  owner(): bigint {
    this.#assertLive();
    return this.#owner;
  }

  /** @internal */
  get context(): UserContext {
    return this.#context;
  }

  url(): string {
    this.#assertLive();
    return this.raw.url();
  }

  title(): string {
    this.#assertLive();
    return this.raw.title();
  }

  text(): string {
    this.#assertLive();
    return this.raw.text();
  }

  userAgent(): string {
    this.#assertLive();
    return this.raw.userAgent();
  }

  setUserAgentOverride(value?: Identity): void {
    this.#assertLive();
    this.raw.setUserAgentOverride(
      value === undefined ? undefined : identityToWit(value),
    );
  }

  canGoBack(): boolean {
    this.#assertLive();
    return this.raw.canGoBack();
  }

  canGoForward(): boolean {
    this.#assertLive();
    return this.raw.canGoForward();
  }

  navigate(
    url: string,
    options: NavigationOptions = {},
  ): Promise<NavigationResult> {
    this.#assertLive();
    const startedAt = nowMs();
    let outcome: RawGotoOutcome;
    try {
      outcome = this.#run(() => {
        this.#deliverEvents(this.raw.events());
        return this.raw.navigate(url);
      });
    } catch (error) {
      return Promise.resolve(
        this.#failureResult(startedAt, "navigation-failed", formatError(error)),
      );
    }
    if (outcome === "fragment") {
      return Promise.resolve(this.#settleFragment(options, startedAt));
    }
    return this.#pump(true, options, "load", startedAt);
  }

  setContent(
    html: string,
    url = "about:blank",
    options: NavigationOptions = {},
  ): Promise<NavigationResult> {
    this.#assertLive();
    const startedAt = nowMs();
    try {
      this.#run(() => {
        this.#deliverEvents(this.raw.events());
        this.raw.setContent(html, url);
      });
    } catch (error) {
      return Promise.resolve(
        this.#failureResult(startedAt, "navigation-failed", formatError(error)),
      );
    }
    return this.#pump(true, options, "load", startedAt);
  }

  traverseHistory(
    delta: number,
    options: NavigationOptions = {},
  ): Promise<NavigationResult> {
    this.#assertLive();
    if (!Number.isSafeInteger(delta)) {
      throw new RangeError("traverseHistory delta must be a safe integer");
    }
    const startedAt = nowMs();
    let moved: boolean;
    try {
      moved = this.#run(() => {
        this.#deliverEvents(this.raw.events());
        return this.raw.traverseHistory(delta);
      });
    } catch (error) {
      return Promise.resolve(
        this.#failureResult(startedAt, "navigation-failed", formatError(error)),
      );
    }
    if (!moved) {
      return Promise.resolve(
        this.#failureResult(
          startedAt,
          "navigation-failed",
          delta < 0 ? "no previous history entry" : "no next history entry",
        ),
      );
    }
    return this.#pump(true, options, "load", startedAt);
  }

  waitForIdle(options: IdleOptions = {}): Promise<NavigationResult> {
    this.#assertLive();
    const startedAt = nowMs();
    return this.#pump(
      false,
      { ...options, waitUntil: options.waitUntil ?? "quiet" },
      "quiet",
      startedAt,
    );
  }

  step(): StepResult {
    this.#assertLive();
    const delay = this.#run(() => this.raw.step());
    const events = this.raw.events();
    this.#deliverEvents(events);
    const inFlight = this.#bridge.inFlightFor(this.#owner);
    const delayMs = delay === undefined ? null : Number(delay);
    return {
      delayMs,
      events,
      inFlight,
      url: safeTabUrl(this.raw),
      settled: delayMs === null && inFlight === 0,
    };
  }

  evaluate(expression: string, options: EvaluateOptions = {}): string {
    this.#assertLive();
    const frame =
      options.frame === undefined ? undefined : frameId(options.frame);
    const timeout =
      options.timeoutMs === undefined
        ? undefined
        : BigInt(budgetValue(options.timeoutMs, 1, "evaluate timeoutMs"));
    return this.#run(() => this.raw.evaluate(expression, frame, timeout));
  }

  frames(): FrameInfo[] {
    this.#assertLive();
    return this.raw.frames();
  }

  contentSize(frame: bigint | number = 0n): ContentSize {
    this.#assertLive();
    return this.raw.contentSize(frameId(frame));
  }

  documentGeneration(frame: bigint | number = 0n): bigint {
    this.#assertLive();
    return this.raw.documentGeneration(frameId(frame));
  }

  getFullAXTree(options?: Partial<AxTreeOptions>): AxTree {
    this.#assertLive();
    return this.raw.getFullAxTree(rawAxTreeOptions(options));
  }

  getPartialAXTree(node: NodeHandle): AxNode {
    this.#assertLive();
    return withDomErrors(() => this.raw.getPartialAxTree(node));
  }

  nodeBox(node: NodeHandle): DomRect | null {
    this.#assertLive();
    return withDomErrors(() => this.raw.nodeBox(node)) ?? null;
  }

  nodeQuads(node: NodeHandle): DomRect[] {
    this.#assertLive();
    return withDomErrors(() => this.raw.nodeQuads(node));
  }

  nodeState(node: NodeHandle): NodeState {
    this.#assertLive();
    return withDomErrors(() => this.raw.nodeState(node));
  }

  nodeAttributes(node: NodeHandle): Array<[string, string]> {
    this.#assertLive();
    return withDomErrors(() => this.raw.nodeAttributes(node));
  }

  scrollIntoView(node: NodeHandle): void {
    this.#assertLive();
    withDomErrors(() => this.#run(() => this.raw.scrollIntoView(node)));
  }

  focusNode(node: NodeHandle): NodeHandle | null {
    this.#assertLive();
    return withDomErrors(() => this.#run(() => this.raw.focusNode(node))) ?? null;
  }

  hitTest(x: number, y: number): NodeHandle | null {
    this.#assertLive();
    return this.raw.hitTest(x, y) ?? null;
  }

  querySelector(selector: string, root?: NodeHandle): NodeHandle | null {
    this.#assertLive();
    return withDomErrors(() => this.raw.querySelector(root, selector)) ?? null;
  }

  querySelectorAll(selector: string, root?: NodeHandle): NodeHandle[] {
    this.#assertLive();
    return withDomErrors(() => this.raw.querySelectorAll(root, selector));
  }

  setFileInputFiles(
    selector: string,
    files: UploadFile[],
    append = false,
  ): void {
    this.#assertLive();
    this.#run(() => this.raw.setFileInputFiles(selector, files, append));
  }

  setExtraHTTPHeaders(headers: FetchHeader[]): void {
    this.#assertLive();
    this.raw.setExtraHttpHeaders(headers);
  }

  setBlockedURLs(patterns: string[]): void {
    this.#assertLive();
    this.raw.setBlockedUrls(patterns);
  }

  stopLoading(): void {
    this.#assertLive();
    this.#run(() => this.raw.stopLoading());
  }

  async captureScreenshot(request: ScreenshotRequest): Promise<Uint8Array> {
    this.#assertLive();
    const raw = rawScreenshotRequest(request);
    await this.#ensureFonts();
    this.#assertLive();
    return this.raw.captureScreenshot(raw);
  }

  dispatchInput(event: InputEvent): void {
    this.#assertLive();
    this.#run(() => this.raw.dispatchInput(rawInputEvent(event)));
  }

  windowId(): bigint | null {
    this.#assertLive();
    return this.raw.windowId() ?? null;
  }

  windowOpener(): bigint | null {
    this.#assertLive();
    return this.raw.windowOpener() ?? null;
  }

  isClosed(): boolean {
    if (this.#disposed) return true;
    return this.raw.isClosed();
  }

  setViewport(width: number, height: number): void {
    this.#assertLive();
    this.raw.setViewport(
      dimension(width, "setViewport width"),
      dimension(height, "setViewport height"),
    );
  }

  setDeviceScaleFactor(value: number): void {
    this.#assertLive();
    this.raw.setDeviceScaleFactor(
      deviceScaleFactor(value, "setDeviceScaleFactor value"),
    );
  }

  deviceScaleFactor(): number {
    this.#assertLive();
    return this.raw.deviceScaleFactor();
  }

  async render(width: number, height: number): Promise<RenderedFrame> {
    this.#assertLive();
    const renderWidth = dimension(width, "render width");
    const renderHeight = dimension(height, "render height");
    await this.#ensureFonts();
    this.#assertLive();
    return this.raw.render(renderWidth, renderHeight);
  }

  async renderDelta(width: number, height: number): Promise<RenderedDelta> {
    this.#assertLive();
    const renderWidth = dimension(width, "render width");
    const renderHeight = dimension(height, "render height");
    await this.#ensureFonts();
    this.#assertLive();
    return this.raw.renderDelta(renderWidth, renderHeight);
  }

  sessionStorage(origin: string): StorageEntry[] {
    this.#assertLive();
    return this.raw.sessionStorage(origin).map(({ key, value }) => ({
      key: decodeDomString(key),
      value: decodeDomString(value),
    }));
  }

  exportTabState(): TabState {
    this.#assertLive();
    return tabStateFromWit(this.raw.exportTabState());
  }

  importTabState(state: TabState): void {
    this.#assertLive();
    this.raw.importTabState(tabStateToWit(state));
  }

  lastResponse(): NavigationResponse | null {
    this.#assertLive();
    const response = this.raw.lastResponse();
    if (response === undefined) return null;
    return {
      url: response.url,
      status: response.status,
      headers: response.headers.map((header) => ({ ...header })),
    };
  }

  addPreloadScript(script: string): bigint {
    this.#assertLive();
    return this.raw.addPreloadScript(script);
  }

  removePreloadScript(id: bigint): void {
    this.#assertLive();
    this.raw.removePreloadScript(id);
  }

  addBinding(name: string): void {
    this.#assertLive();
    this.raw.addBinding(name);
  }

  waitForWake(delayMs: number, signal?: AbortSignal): Promise<void> {
    this.#assertLive();
    return this.#wakeups.wait(this.#owner, delayMs, signal);
  }

  reload(options: NavigationOptions = {}): Promise<NavigationResult> {
    this.#assertLive();
    return this.#reload(options, "load");
  }

  restoreTabState(
    state: TabState,
    options: NavigationOptions = {},
  ): Promise<NavigationResult> {
    this.#assertLive();
    this.importTabState(state);
    return this.#reload(options, "quiet");
  }

  #reload(
    options: NavigationOptions,
    defaultWaitUntil: WaitUntil,
  ): Promise<NavigationResult> {
    const startedAt = nowMs();
    try {
      this.#run(() => {
        this.#deliverEvents(this.raw.events());
        this.raw.reload();
      });
    } catch (error) {
      return Promise.resolve(
        this.#failureResult(startedAt, "navigation-failed", formatError(error)),
      );
    }
    return this.#pump(true, options, defaultWaitUntil, startedAt);
  }

  // https://w3c.github.io/webdriver-bidi/#command-browsingContext-close
  close(): void {
    this.#assertLive();
    this.raw.close();
    this.release();
  }

  dispose(): void {
    if (this.#disposed) return;
    if (this.raw.isClosed()) {
      this.release();
      return;
    }
    this.close();
  }

  /** @internal */
  release(): void {
    if (this.#disposed) return;
    this.#disposed = true;
    this.#bridge.cancelOwner(this.#owner);
    this.raw[resourceDispose]?.();
    this.#onRelease();
  }

  isDisposed(): boolean {
    return this.#disposed;
  }

  [Symbol.dispose](): void {
    this.dispose();
  }

  #failureResult(
    startedAt: number,
    reason: NavigationReason,
    error: string,
  ): NavigationResult {
    return {
      ok: false,
      reason,
      url: safeTabUrl(this.raw),
      steps: 0,
      idleSteps: 0,
      elapsedMs: Math.round(nowMs() - startedAt),
      error,
    };
  }

  #settleFragment(
    options: NavigationOptions,
    startedAt: number,
  ): NavigationResult {
    const maxSteps = budgetValue(
      options.maxSteps,
      DEFAULT_NAVIGATION_BUDGET.maxSteps,
      "maxSteps",
    );
    let steps = 0;
    for (;;) {
      // https://html.spec.whatwg.org/multipage/browsing-the-web.html#fire-a-hashchange-event
      const { delayMs } = this.step();
      steps += 1;
      if (delayMs !== 0 || steps >= maxSteps) break;
    }
    return { ...this.#fragmentResult(startedAt), steps };
  }

  #fragmentResult(startedAt: number): NavigationResult {
    return {
      ok: true,
      reason: "fragment",
      url: safeTabUrl(this.raw),
      steps: 0,
      idleSteps: 0,
      elapsedMs: Math.round(nowMs() - startedAt),
    };
  }

  async #pump(
    freshNavigation: boolean,
    options: NavigationOptions,
    defaultWaitUntil: WaitUntil,
    startedAt: number,
  ): Promise<NavigationResult> {
    const timeoutMs = budgetValue(
      options.timeoutMs,
      DEFAULT_NAVIGATION_BUDGET.timeoutMs,
      "timeoutMs",
    );
    const maxSteps = budgetValue(
      options.maxSteps,
      DEFAULT_NAVIGATION_BUDGET.maxSteps,
      "maxSteps",
    );
    const maxIdleSteps = budgetValue(
      options.maxIdleSteps,
      DEFAULT_NAVIGATION_BUDGET.maxIdleSteps,
      "maxIdleSteps",
    );
    const waitUntil = options.waitUntil ?? defaultWaitUntil;
    const signal = options.signal;
    const owner = this.#owner;
    const tab = this.raw;

    let steps = 0;
    let idleSteps = 0;
    let lastInFlight = 0;
    let contentCommitted = !freshNavigation;
    let contentAt: number | null = freshNavigation ? null : startedAt;
    let navigatedSeen = false;
    let loadFired = false;
    let domContentLoaded = false;
    let networkIdleSince: number | null = null;
    let steppedAt = startedAt;

    const finish = (
      ok: boolean,
      reason: NavigationReason,
      error?: string,
    ): NavigationResult => {
      const response = ok ? tab.lastResponse?.() : undefined;
      return {
        ok,
        reason,
        url: safeTabUrl(tab),
        steps,
        idleSteps,
        elapsedMs: Math.round(nowMs() - startedAt),
        ...(error === undefined ? {} : { error }),
        ...(response === undefined
          ? {}
          : {
              status: response.status,
              headers: response.headers.map((header) => ({ ...header })),
            }),
      };
    };

    const remainingBudgetMs = (): number =>
      Math.max(0, timeoutMs - (nowMs() - startedAt));

    const idleWaitMs = (): number => {
      const budget = remainingBudgetMs();
      switch (waitUntil) {
        case "networkidle":
          if (!contentCommitted) return Math.min(budget, 1);
          return Math.min(
            budget,
            PUMP_SLICE_MS,
            Math.max(
              0,
              NETWORK_IDLE_MS - (nowMs() - (networkIdleSince ?? steppedAt)),
            ),
          );
        case "quiet":
          if (!contentCommitted) return Math.min(budget, 1);
          return Math.min(
            budget,
            PUMP_SLICE_MS,
            Math.max(
              0,
              POST_MOUNT_SETTLE_MS - (nowMs() - (contentAt ?? startedAt)),
            ),
          );
        case "load":
        case "domcontentloaded":
          return Math.min(budget, 1);
        default: {
          const exhaustive: never = waitUntil;
          return exhaustive;
        }
      }
    };

    const waitBudgeted = async (waitMs: number): Promise<void> => {
      const budget = remainingBudgetMs();
      if (budget === 0) return;
      await this.#wakeups.wait(
        owner,
        Math.max(1, Math.min(waitMs, budget)),
        signal,
      );
    };

    for (;;) {
      if (signal?.aborted === true) {
        return finish(false, "aborted");
      }

      const loopStartedAt = nowMs();
      if (loopStartedAt - startedAt >= timeoutMs) {
        return finish(false, "timeout");
      }
      if (steps >= maxSteps) {
        return finish(false, "step-cap");
      }

      const delay = this.#run(() => tab.step());
      steps += 1;
      steppedAt = nowMs();
      const events = tab.events();
      this.#deliverEvents(events);

      let navigationFailed: string | undefined;
      let lifecycleEvent = false;
      for (const entry of events) {
        if (entry.frame !== 0n) continue;
        const event = entry.event;
        switch (event.tag) {
          case "navigation-failed":
            navigationFailed = event.val;
            break;
          case "navigated":
            if (contentCommitted) {
              contentCommitted = false;
              contentAt = null;
              loadFired = false;
              domContentLoaded = false;
            }
            navigatedSeen = true;
            break;
          case "dom-content-loaded":
            domContentLoaded = true;
            lifecycleEvent = true;
            break;
          case "load":
            loadFired = true;
            lifecycleEvent = true;
            break;
          case "history-updated":
          case "history-traversal":
          case "timer":
          case "fetch":
          case "fetch-failed":
          case "script-failed":
            break;
        }
      }

      if (navigationFailed !== undefined) {
        return finish(false, "navigation-failed", navigationFailed);
      }

      const inFlight = this.#bridge.inFlightFor(owner);
      if (
        !contentCommitted &&
        (lifecycleEvent ||
          (navigatedSeen && inFlight === 0 && tabHasContent(tab)))
      ) {
        contentCommitted = true;
        idleSteps = 0;
        if (contentAt === null) contentAt = steppedAt;
      }

      if (inFlight > 0) {
        idleSteps = 0;
        networkIdleSince = null;
      } else {
        if (inFlight < lastInFlight) idleSteps = 0;
        networkIdleSince ??= steppedAt;
        idleSteps += 1;
      }
      lastInFlight = inFlight;

      const sinceContent =
        contentAt === null ? steppedAt - startedAt : steppedAt - contentAt;

      if (contentCommitted) {
        switch (waitUntil) {
          case "domcontentloaded":
            if (domContentLoaded) return finish(true, "domcontentloaded");
            break;
          case "load":
            if (loadFired) return finish(true, "load");
            break;
          case "networkidle":
            if (
              inFlight === 0 &&
              networkIdleSince !== null &&
              steppedAt - networkIdleSince >= NETWORK_IDLE_MS
            ) {
              return finish(true, "networkidle");
            }
            break;
          case "quiet":
            if (
              inFlight === 0 &&
              (loadFired || sinceContent >= POST_MOUNT_SETTLE_MS)
            ) {
              return finish(true, loadFired ? "load" : "quiet");
            }
            break;
          default: {
            const exhaustive: never = waitUntil;
            return exhaustive;
          }
        }
      }

      if (idleSteps > maxIdleSteps) {
        return finish(false, "step-cap");
      }

      if (delay === undefined) {
        const waitMs =
          inFlight > 0
            ? Math.min(PUMP_SLICE_MS, remainingBudgetMs())
            : idleWaitMs();
        await waitBudgeted(waitMs);
        continue;
      }

      const delayMs = Number(delay);
      if (inFlight > 0) {
        await waitBudgeted(
          Math.max(MIN_LOAD_TICK_MS, Math.min(delayMs, PUMP_SLICE_MS)),
        );
      } else if (delayMs > 0) {
        await waitBudgeted(Math.min(delayMs, PUMP_SLICE_MS));
      } else if (
        contentCommitted &&
        (waitUntil === "networkidle" || waitUntil === "quiet")
      ) {
        await waitBudgeted(Math.max(1, idleWaitMs()));
      }
    }
  }

  #run<T>(operation: () => T): T {
    return this.#router.run({ tab: this, context: this.#context }, operation);
  }

  #deliverEvents(events: readonly FrameEvent[]): void {
    const listener = this.#eventListener;
    if (listener === undefined) return;
    for (const event of events) listener(event);
  }

  #assertLive(): void {
    if (this.#disposed) throw new BrowserDisposedError("BrowserTab");
    if (this.#isFrozen()) throw makeSnapshotError({ _tag: "BrowserFrozen" });
  }
}

export class BrowserExtension {
  readonly id: string;
  readonly name: string;
  readonly version: string;
  readonly lifetime: ExtensionLifetime;
  readonly source: ExtensionSourceKind;
  readonly #browser: TinyBrowser;
  #uninstalled = false;

  constructor(browser: TinyBrowser, info: RawInstalledExtension) {
    this.#browser = browser;
    this.id = info.id;
    this.name = info.name;
    this.version = info.version;
    this.lifetime = info.lifetime;
    this.source = extensionSourceKind(info.source);
  }

  // https://developer.chrome.com/docs/extensions/reference/api/action
  triggerAction(tab: BrowserTab): BrowserTab | null {
    this.#assertLive();
    return tab.context.triggerExtensionAction(this.id, tab);
  }

  // https://developer.chrome.com/docs/extensions/reference/api/action — the effective badge, title, popup and enabled state for a tab (or globally).
  actionView(tab?: BrowserTab): RawExtensionAction {
    this.#assertLive();
    return this.#browser.raw.extensionActionView(
      this.id,
      tab === undefined ? undefined : tab.owner(),
    );
  }

  // https://w3c.github.io/webdriver-bidi/#command-webExtension-uninstall
  uninstall(): void {
    if (this.#uninstalled) return;
    this.#browser.uninstallExtension(this.id);
    this.#uninstalled = true;
  }

  isUninstalled(): boolean {
    return this.#uninstalled;
  }

  /** @internal */
  markUninstalled(): void {
    this.#uninstalled = true;
  }

  #assertLive(): void {
    if (this.#uninstalled) {
      throw new BrowserDisposedError("BrowserExtension");
    }
  }
}

interface HostWiringOptions {
  readonly instantiate: Instantiate;
  readonly fonts?: readonly Uint8Array[];
  readonly loadFonts?: () => Promise<readonly Uint8Array[]>;
  readonly onWake?: (owner: bigint) => void;
  readonly onError?: (error: unknown) => void;
  readonly onLog?: LogHandler;
  readonly onUserPrompt?: PromptHandler;
}

function makeHostLayer<P, E>(
  options: HostWiringOptions,
  prepare: () => Effect.Effect<P, E>,
  createBrowser: (
    prepared: P,
    root: EngineExports,
    core: CapturedCore | undefined,
    clock: GuestClock,
  ) => Effect.Effect<{ readonly raw: RawBrowser; readonly initialFontFamilyCount: number }, E>,
): Layer.Layer<
  TinyBrowserService,
  TinyBrowserError | E,
  WasmModule | Network | Wasi | WebSocketFactory | FileSystem.FileSystem
> {
  return Layer.effect(
    TinyBrowserService,
    Effect.gen(function* () {
      const prepared = yield* prepare();
      const moduleService = yield* WasmModule;
      const networkService = yield* Network;
      const webSocket = yield* WebSocketFactory;
      const wasiService = yield* Wasi;
      const clock = new GuestClock(yield* Clock.Clock);
      yield* FileSystem.FileSystem;
      const moduleContext = yield* Effect.context<WasmModule>();

      const loadModule = (name: string): Promise<WebAssembly.Module> =>
        Effect.runPromiseWith(moduleContext)(moduleService.load(name));

      const wakeups = new OwnerWakeups();
      const wake = new WakeBus();
      const loopWake = yield* Queue.unbounded<void>();
      const active = { count: 0 };
      let engine: RawBrowser | undefined;
      let lastDeadline: bigint | null = null;

      yield* Effect.forkScoped(
        stepLoop({
          source: {
            step: () => {
              lastDeadline = engine?.step() ?? null;
              return lastDeadline;
            },
            nextDeadline: () => {
              if (engine === undefined) return null;
              const next = engine.nextDeadline?.();
              return next === undefined ? lastDeadline : (next ?? null);
            },
          },
          wake: loopWake,
          active: Effect.sync(() => active.count > 0),
          ready: () => wake.emit(),
        }),
      );

      const fetches = yield* FiberMap.make<bigint, FetchOutcome>();
      const runFetch = yield* FiberMap.runtimePromise(fetches)<Network>();
      const fileReads = yield* FiberMap.make<bigint, FileReadOutcome>();
      const runFileRead =
        yield* FiberMap.runtimePromise(fileReads)<FileSystem.FileSystem>();
      const directoryReads = yield* FiberMap.make<bigint, ExtensionReadOutcome>();
      const runDirectoryRead =
        yield* FiberMap.runtimePromise(directoryReads)<FileSystem.FileSystem>();
      const bridgeErrors = yield* FiberSet.make<void>();
      const runBridgeError = yield* FiberSet.runtime(bridgeErrors)();
      const logMessages = yield* FiberSet.make<void>();
      const runLog = yield* FiberSet.runtime(logMessages)();

      const bridge = new HostBridge({
        exchange: (request) =>
          runFetch(request.id, networkService.exchange(request)),
        cancelExchange: (requestId) => {
          const fiber = FiberMap.getUnsafe(fetches, requestId);
          if (Option.isSome(fiber)) fiber.value.interruptUnsafe();
        },
        webSocket,
        readFiles: (id, paths) => runFileRead(id, readFiles(paths)),
        readExtension: (id, path) =>
          runDirectoryRead(id, readExtensionDirectory(path)),
        onLoopWake: () => {
          Queue.offerUnsafe(loopWake, undefined);
        },
        onWake: (owner) => {
          wakeups.wake(owner);
          options.onWake?.(owner);
        },
        onError:
          options.onError ??
          ((error) => {
            runBridgeError(Effect.logError(error));
          }),
      });
      const router = new PromptRouter(options.onUserPrompt);
      const imports = {
        ...wasiService.makeImports(clock),
        [HOST_INTERFACE]: {
          log: (level: LogLevel, message: string): void => {
            if (options.onLog !== undefined) {
              options.onLog(level, message);
              return;
            }
            switch (level) {
              case "error":
                runLog(Effect.logError(message));
                break;
              case "warn":
                runLog(Effect.logWarning(message));
                break;
              case "info":
                runLog(Effect.logInfo(message));
                break;
              case "debug":
                runLog(Effect.logDebug(message));
                break;
              case "trace":
                runLog(Effect.logTrace(message));
                break;
            }
          },
          startFetch: bridge.startFetch,
          cancelFetch: bridge.cancelFetch,
          startWebsocket: bridge.startWebsocket,
          sendWebsocket: bridge.sendWebsocket,
          closeWebsocket: bridge.closeWebsocket,
          readFiles: bridge.readFiles,
          readExtensionDirectory: bridge.readExtensionDirectory,
          userPrompt: (
            frame: bigint,
            kind: PromptKind,
            message: string,
            defaultValue: string | undefined,
          ): PromptOutcome =>
            router.handle(frame, kind, message, defaultValue),
        },
      };

      let capturedCore: CapturedCore | undefined;
      const captureCore: InstantiateCore = async (core, coreImports) => {
        const instance =
          coreImports === undefined
            ? await WebAssembly.instantiate(core)
            : await WebAssembly.instantiate(core, coreImports);
        const exported = instance.exports.memory;
        if (exported instanceof WebAssembly.Memory) {
          if (capturedCore !== undefined) {
            throw new Error("expected a single exported linear memory");
          }
          capturedCore = { module: core, memory: exported };
        }
        return instance;
      };

      const root = yield* Effect.tryPromise({
        try: () =>
          Promise.resolve(options.instantiate(loadModule, imports, captureCore)),
        catch: (cause) =>
          new TinyBrowserError({
            message: `failed to instantiate the engine: ${String(cause)}`,
          }),
      });

      const { raw, initialFontFamilyCount } = yield* createBrowser(
        prepared,
        root,
        capturedCore,
        clock,
      );
      engine = raw;
      bridge.bind(raw);

      const retain = (): (() => void) => {
        active.count += 1;
        Queue.offerUnsafe(loopWake, undefined);
        let released = false;
        return () => {
          if (released) return;
          released = true;
          active.count = Math.max(0, active.count - 1);
        };
      };

      const host = new EngineHost({
        root,
        raw,
        bridge,
        wakeups,
        router,
        wake,
        options,
        retain,
        core: capturedCore,
        clock,
        initialFontFamilyCount,
      });
      yield* Effect.addFinalizer(() => Effect.sync(() => host.dispose()));
      return host;
    }),
  );
}

export class TinyBrowserService extends Context.Service<
  TinyBrowserService,
  TinyBrowser
>()("@tinybrowser/wasm/TinyBrowser") {
  static layer(
    options: TinyBrowserOptions,
  ): Layer.Layer<
    TinyBrowserService,
    TinyBrowserError,
    WasmModule | Network | Wasi | WebSocketFactory | FileSystem.FileSystem
  > {
    return makeHostLayer(
      options,
      () =>
        Effect.try({
          try: () => browserOptionsFrom(options),
          catch: (cause) => new TinyBrowserError({ message: String(cause) }),
        }),
      (rawOptions, root) =>
        Effect.try({
          try: () => ({
            raw: new root.engine.Browser(rawOptions),
            initialFontFamilyCount: 0,
          }),
          catch: (cause) => new TinyBrowserError({ message: String(cause) }),
        }),
    );
  }

  static layerFromSnapshot(
    options: RestoreTinyBrowserOptions,
  ): Layer.Layer<
    TinyBrowserService,
    TinyBrowserError | SnapshotError,
    WasmModule | Network | Wasi | WebSocketFactory | FileSystem.FileSystem
  > {
    return makeHostLayer(
      options,
      () => {
        const memoryValidation = validateSnapshotMemory(options.snapshot);
        if (memoryValidation !== undefined) {
          return Effect.fail(memoryValidation);
        }
        const optionsValidation = validateRestoreOptions(options.restore);
        if (optionsValidation !== undefined) {
          return Effect.fail(optionsValidation);
        }
        return Effect.succeed(
          restoreOptionsToWit(options.snapshot.manifest, options.restore),
        );
      },
      (rawRestore, root, core, clock) =>
        Effect.gen(function* () {
          if (core === undefined) {
            return yield* makeSnapshotError({
              _tag: "MemoryUnavailable",
              detail: "no linear memory was captured during instantiation",
            });
          }
          const engineBuildId = readBuildId(core.module);
          if (engineBuildId instanceof Error) {
            return yield* engineBuildId;
          }
          const buildMismatch = checkBuildId(
            options.snapshot.buildId,
            engineBuildId,
          );
          if (buildMismatch !== undefined) {
            return yield* buildMismatch;
          }
          if (root.engine.restoreSnapshot === undefined) {
            return yield* makeSnapshotError({
              _tag: "Unsupported",
              detail: "engine does not implement restoreSnapshot",
            });
          }
          const writeError = writeSnapshotMemory(
            core.memory,
            options.snapshot.memory,
          );
          if (writeError !== undefined) {
            return yield* writeError;
          }
          clock.rebaseForRestore(options.snapshot.clock, options.restore.clock);
          const raw = yield* Effect.try({
            try: () => {
              if (root.engine.restoreSnapshot === undefined) {
                throw makeSnapshotError({
                  _tag: "Unsupported",
                  detail: "engine does not implement restoreSnapshot",
                });
              }
              return root.engine.restoreSnapshot(rawRestore);
            },
            catch: snapshotErrorFromRaw,
          });
          return {
            raw,
            initialFontFamilyCount: options.snapshot.manifest.fontFamilyCount,
          };
        }),
    );
  }

  static prepareSnapshot(
    options: PrepareSnapshotOptions,
  ): Effect.Effect<BrowserSnapshot, SnapshotError, TinyBrowserService> {
    return Effect.flatMap(TinyBrowserService, (browser) =>
      Effect.try({
        try: () => browser.prepareSnapshot(options),
        catch: snapshotErrorFromRaw,
      }),
    );
  }

  static bindUserContext(
    id: string,
  ): Effect.Effect<UserContext, BindError | SnapshotError, TinyBrowserService> {
    return Effect.flatMap(TinyBrowserService, (browser) =>
      Effect.try({
        try: () => browser.bindUserContext(id),
        catch: (cause) =>
          cause instanceof BindError ? cause : snapshotErrorFromRaw(cause),
      }),
    );
  }

  static unfreezeSnapshot(): Effect.Effect<
    void,
    SnapshotError,
    TinyBrowserService
  > {
    return Effect.flatMap(TinyBrowserService, (browser) =>
      Effect.try({
        try: () => browser.unfreezeSnapshot(),
        catch: snapshotErrorFromRaw,
      }),
    );
  }
}

export const TinyBrowser = TinyBrowserService;
