import type { Socket as EffectSocket } from "effect/socket/Socket";
import * as Clock from "effect/Clock";
import * as Context from "effect/Context";
import * as Data from "effect/Data";
import * as Deferred from "effect/Deferred";
import * as Duration from "effect/Duration";
import * as Effect from "effect/Effect";
import * as FileSystem from "effect/FileSystem";
import * as FiberMap from "effect/FiberMap";
import * as FiberSet from "effect/FiberSet";
import * as Layer from "effect/Layer";
import * as Option from "effect/Option";
import * as PubSub from "effect/PubSub";
import * as Queue from "effect/Queue";
import * as Schema from "effect/Schema";
import type * as Scope from "effect/Scope";
import * as Stream from "effect/Stream";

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
import {
  BrowserDisposedError,
  DomNodeError,
  StateConversionError,
  resourceDispose,
} from "./types.js";
import { Network } from "./network.js";
import { readExtensionDirectory, readFiles } from "./file-reads.js";
import { WasmModule } from "./wasm-module.js";
import { Wasi } from "./wasi.js";
import { GuestClock } from "./guest-clock.js";
import {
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
  BindError,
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
const DEFAULT_DELTA_POLL_MS = 16;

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

function extensionGrantToWit(
  grant: ExtensionGrant,
): Effect.Effect<RawExtensionGrant, TinyBrowserError> {
  if (grant === "declared") return Effect.succeed({ tag: "declared" });
  const permissions = grant.permissions;
  const hostPermissions = grant.hostPermissions;
  if (!isStringArray(permissions) || !isStringArray(hostPermissions)) {
    return Effect.fail(
      new TinyBrowserError({
        message:
          "a listed extension grant requires permissions and hostPermissions arrays",
      }),
    );
  }
  return Effect.succeed({
    tag: "listed",
    val: {
      permissions: [...permissions],
      hostPermissions: [...hostPermissions],
    },
  });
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
      return { tag: Reflect.get(payload, "tag") as "invalid-package" | "persist", val: reason };
    }
    default:
      return undefined;
  }
}

function isStringArray(value: unknown): value is string[] {
  return Array.isArray(value) && value.every((item) => typeof item === "string");
}

export class TinyBrowserError extends Schema.TaggedError<
  TinyBrowserError,
  { readonly brand: unique symbol }
>()("TinyBrowserError", {
  message: Schema.String,
}) {}

export type BrowserError =
  | BrowserDisposedError
  | SnapshotError
  | TinyBrowserError;

export type DomOperationError = DomNodeError | BrowserError;

export interface TinyBrowserOptions {
  readonly instantiate: Instantiate;
  readonly fonts?: ReadonlyArray<Uint8Array>;
  readonly loadFonts?: Effect.Effect<
    ReadonlyArray<Uint8Array>,
    TinyBrowserError
  >;
  readonly onWake?: (owner: bigint) => void;
  readonly onError?: (error: unknown) => void;
  readonly onLog?: LogHandler;
  readonly onUserPrompt?: PromptHandler;
  readonly profile?: string;
  readonly identity?: Identity;
  readonly userAgent?: string;
  readonly proxy?: string;
  readonly resolve?: ReadonlyArray<string>;
  readonly tlsCa?: ReadonlyArray<string>;
  readonly logLevel?: string;
  readonly rendererRequestTimeoutMs?: number;
  readonly serviceWorkerIdleTimeoutMs?: number;
  readonly jsHeapLimitMib?: number;
  readonly extensionTestApi?: boolean;
  readonly allowUserScripts?: boolean;
}

export interface RestoreTinyBrowserOptions {
  readonly instantiate: Instantiate;
  readonly snapshot: BrowserSnapshot;
  readonly restore: RestoreSnapshotOptions;
  readonly loadFonts?: Effect.Effect<
    ReadonlyArray<Uint8Array>,
    TinyBrowserError
  >;
  readonly onWake?: (owner: bigint) => void;
  readonly onError?: (error: unknown) => void;
  readonly onLog?: LogHandler;
  readonly onUserPrompt?: PromptHandler;
}

function browserOptionsFrom(
  options: TinyBrowserOptions,
): Effect.Effect<RawBrowserOptions, TinyBrowserError> {
  if (options.identity !== undefined && options.userAgent !== undefined) {
    return Effect.fail(
      new TinyBrowserError({
        message: "identity and userAgent cannot be used together",
      }),
    );
  }
  const rendererRequestTimeoutMs = options.rendererRequestTimeoutMs;
  if (
    rendererRequestTimeoutMs !== undefined &&
    (!Number.isSafeInteger(rendererRequestTimeoutMs) ||
      rendererRequestTimeoutMs <= 0)
  ) {
    return Effect.fail(
      new TinyBrowserError({
        message: "rendererRequestTimeoutMs must be a positive safe integer",
      }),
    );
  }
  const serviceWorkerIdleTimeoutMs = options.serviceWorkerIdleTimeoutMs;
  if (
    serviceWorkerIdleTimeoutMs !== undefined &&
    (!Number.isSafeInteger(serviceWorkerIdleTimeoutMs) ||
      serviceWorkerIdleTimeoutMs <= 0)
  ) {
    return Effect.fail(
      new TinyBrowserError({
        message: "serviceWorkerIdleTimeoutMs must be a positive safe integer",
      }),
    );
  }
  const jsHeapLimitMib = options.jsHeapLimitMib;
  if (
    jsHeapLimitMib !== undefined &&
    (!Number.isInteger(jsHeapLimitMib) ||
      jsHeapLimitMib < 32 ||
      jsHeapLimitMib > 4095)
  ) {
    return Effect.fail(
      new TinyBrowserError({
        message: "jsHeapLimitMib must be an integer from 32 to 4095",
      }),
    );
  }
  return Effect.succeed({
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
  });
}

export interface CreateUserContextOptions {
  readonly identity?: Identity;
  readonly timeZone?: string;
  readonly storageState?: StorageState;
  readonly onUserPrompt?: PromptHandler;
}

export interface EvaluateOptions {
  readonly frame?: bigint | number;
  readonly timeout?: Duration.Input;
}

export interface NavigationOptions extends BudgetOptions {
  readonly waitUntil?: WaitUntil;
}

export interface IdleOptions extends BudgetOptions {
  readonly waitUntil?: "networkidle" | "quiet";
}

export interface StreamDeltasOptions {
  readonly interval?: Duration.Input;
  readonly skipEmpty?: boolean;
}

export interface OpenedTab {
  readonly id: bigint;
  readonly opener?: bigint;
  readonly tab: BrowserTab;
}

export type ExtensionLifetime = "persistent" | "session";

export type ExtensionSourceKind = "unpacked" | "archive" | "webStore";

function extensionSourceKind(
  source: string,
): Effect.Effect<ExtensionSourceKind, TinyBrowserError> {
  switch (source) {
    case "unpacked":
    case "archive":
    case "webStore":
      return Effect.succeed(source);
    default:
      return Effect.fail(
        new TinyBrowserError({ message: `unknown extension source ${source}` }),
      );
  }
}

export interface ExtensionInfo {
  readonly id: string;
  readonly name: string;
  readonly version: string;
  readonly lifetime: ExtensionLifetime;
  readonly source: ExtensionSourceKind;
}

// https://w3c.github.io/webdriver-bidi/#command-webExtension-install
export type ExtensionInstallSource =
  | { readonly type: "archive"; readonly bytes: Uint8Array }
  | {
      readonly type: "files";
      readonly files: Readonly<Record<string, Uint8Array>>;
      readonly rootPathForId: string;
    };

export type ExtensionGrant =
  | "declared"
  | {
      readonly permissions: ReadonlyArray<string>;
      readonly hostPermissions: ReadonlyArray<string>;
    };

export interface InstallExtensionOptions {
  readonly grant: ExtensionGrant;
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

export class ExtensionInstallError extends Data.TaggedError(
  "ExtensionInstallError",
)<{
  readonly code: ExtensionInstallErrorCode;
  readonly missingPermissions: ReadonlyArray<string>;
  readonly missingHostPermissions: ReadonlyArray<string>;
}> {
  constructor(payload: RawExtensionInstallError) {
    super({
      code: payload.tag,
      missingPermissions:
        payload.tag === "missing-permissions" ? payload.val.permissions : [],
      missingHostPermissions:
        payload.tag === "missing-permissions" ? payload.val.hosts : [],
    });
    this.message = extensionInstallErrorMessage(payload);
  }
}

export interface BrowserExtension {
  readonly id: string;
  readonly name: string;
  readonly version: string;
  readonly lifetime: ExtensionLifetime;
  readonly source: ExtensionSourceKind;
  triggerAction(tab: BrowserTab): Effect.Effect<BrowserTab | null, BrowserError>;
  actionView(
    tab?: BrowserTab,
  ): Effect.Effect<RawExtensionAction, BrowserError>;
  readonly uninstall: Effect.Effect<void, BrowserError>;
  readonly isUninstalled: Effect.Effect<boolean>;
}

export interface BrowserTab {
  readonly id: bigint;
  readonly owner: bigint;
  readonly raw: RawTab;
  readonly events: Stream.Stream<FrameEvent>;
  readonly subscribeEvents: Effect.Effect<
    Stream.Stream<FrameEvent>,
    BrowserError,
    Scope.Scope
  >;
  readonly promptHandler: Effect.Effect<PromptHandler | undefined>;
  setPromptHandler(
    handler: PromptHandler | null,
  ): Effect.Effect<void, BrowserError>;
  readonly url: Effect.Effect<string, BrowserError>;
  readonly title: Effect.Effect<string, BrowserError>;
  readonly text: Effect.Effect<string, BrowserError>;
  readonly userAgent: Effect.Effect<string, BrowserError>;
  setUserAgentOverride(value?: Identity): Effect.Effect<void, BrowserError>;
  readonly canGoBack: Effect.Effect<boolean, BrowserError>;
  readonly canGoForward: Effect.Effect<boolean, BrowserError>;
  navigate(
    url: string,
    options?: NavigationOptions,
  ): Effect.Effect<NavigationResult, BrowserError>;
  setContent(
    html: string,
    url?: string,
    options?: NavigationOptions,
  ): Effect.Effect<NavigationResult, BrowserError>;
  traverseHistory(
    delta: number,
    options?: NavigationOptions,
  ): Effect.Effect<NavigationResult, BrowserError>;
  waitForIdle(
    options?: IdleOptions,
  ): Effect.Effect<NavigationResult, BrowserError>;
  readonly step: Effect.Effect<StepResult, BrowserError>;
  evaluate(
    expression: string,
    options?: EvaluateOptions,
  ): Effect.Effect<string, BrowserError>;
  readonly frames: Effect.Effect<ReadonlyArray<FrameInfo>, BrowserError>;
  contentSize(frame?: bigint | number): Effect.Effect<ContentSize, BrowserError>;
  documentGeneration(
    frame?: bigint | number,
  ): Effect.Effect<bigint, BrowserError>;
  getFullAXTree(
    options?: Partial<AxTreeOptions>,
  ): Effect.Effect<AxTree, BrowserError>;
  getPartialAXTree(node: NodeHandle): Effect.Effect<AxNode, DomOperationError>;
  nodeBox(node: NodeHandle): Effect.Effect<DomRect | null, DomOperationError>;
  nodeQuads(
    node: NodeHandle,
  ): Effect.Effect<ReadonlyArray<DomRect>, DomOperationError>;
  nodeState(node: NodeHandle): Effect.Effect<NodeState, DomOperationError>;
  nodeAttributes(
    node: NodeHandle,
  ): Effect.Effect<ReadonlyArray<readonly [string, string]>, DomOperationError>;
  scrollIntoView(node: NodeHandle): Effect.Effect<void, DomOperationError>;
  focusNode(
    node: NodeHandle,
  ): Effect.Effect<NodeHandle | null, DomOperationError>;
  hitTest(x: number, y: number): Effect.Effect<NodeHandle | null, BrowserError>;
  querySelector(
    selector: string,
    root?: NodeHandle,
  ): Effect.Effect<NodeHandle | null, DomOperationError>;
  querySelectorAll(
    selector: string,
    root?: NodeHandle,
  ): Effect.Effect<ReadonlyArray<NodeHandle>, DomOperationError>;
  setFileInputFiles(
    selector: string,
    files: ReadonlyArray<UploadFile>,
    append?: boolean,
  ): Effect.Effect<void, BrowserError>;
  setExtraHTTPHeaders(
    headers: ReadonlyArray<FetchHeader>,
  ): Effect.Effect<void, BrowserError>;
  setBlockedURLs(
    patterns: ReadonlyArray<string>,
  ): Effect.Effect<void, BrowserError>;
  readonly stopLoading: Effect.Effect<void, BrowserError>;
  captureScreenshot(
    request: ScreenshotRequest,
  ): Effect.Effect<Uint8Array, BrowserError>;
  dispatchInput(event: InputEvent): Effect.Effect<void, BrowserError>;
  readonly windowId: Effect.Effect<bigint | null, BrowserError>;
  readonly windowOpener: Effect.Effect<bigint | null, BrowserError>;
  readonly isClosed: Effect.Effect<boolean>;
  setViewport(width: number, height: number): Effect.Effect<void, BrowserError>;
  setDeviceScaleFactor(value: number): Effect.Effect<void, BrowserError>;
  readonly deviceScaleFactor: Effect.Effect<number, BrowserError>;
  render(
    width: number,
    height: number,
  ): Effect.Effect<RenderedFrame, BrowserError>;
  renderDelta(
    width: number,
    height: number,
  ): Effect.Effect<RenderedDelta, BrowserError>;
  streamDeltas(
    width: number,
    height: number,
    options?: StreamDeltasOptions,
  ): Stream.Stream<RenderedDelta, BrowserError>;
  sessionStorage(
    origin: string,
  ): Effect.Effect<ReadonlyArray<StorageEntry>, BrowserError>;
  readonly exportTabState: Effect.Effect<TabState, BrowserError>;
  importTabState(
    state: TabState,
  ): Effect.Effect<void, BrowserError | StateConversionError>;
  readonly lastResponse: Effect.Effect<NavigationResponse | null, BrowserError>;
  addPreloadScript(script: string): Effect.Effect<bigint, BrowserError>;
  removePreloadScript(id: bigint): Effect.Effect<void, BrowserError>;
  addBinding(name: string): Effect.Effect<void, BrowserError>;
  waitForWake(duration: Duration.Input): Effect.Effect<void, BrowserError>;
  reload(
    options?: NavigationOptions,
  ): Effect.Effect<NavigationResult, BrowserError>;
  restoreTabState(
    state: TabState,
    options?: NavigationOptions,
  ): Effect.Effect<NavigationResult, BrowserError | StateConversionError>;
  readonly close: Effect.Effect<void, BrowserError>;
  readonly isDisposed: Effect.Effect<boolean>;
}

export interface UserContext {
  readonly id: string;
  readonly raw: RawUserContext;
  readonly tabIds: Effect.Effect<ReadonlyArray<bigint>, BrowserError>;
  bindTab(id: bigint): Effect.Effect<BrowserTab, BindError | BrowserError>;
  readonly close: Effect.Effect<void, BrowserError>;
  readonly promptHandler: Effect.Effect<PromptHandler | undefined>;
  setPromptHandler(
    handler: PromptHandler | null,
  ): Effect.Effect<void, BrowserError>;
  readonly userAgent: Effect.Effect<string, BrowserError>;
  readonly createTab: Effect.Effect<BrowserTab, BrowserError, Scope.Scope>;
  readonly takeOpenedTabs: Effect.Effect<
    ReadonlyArray<OpenedTab>,
    BrowserError
  >;
  readonly takeClosedTabs: Effect.Effect<ReadonlyArray<bigint>, BrowserError>;
  readonly getCookies: Effect.Effect<ReadonlyArray<StorageCookie>, BrowserError>;
  setCookie(url: string, header: string): Effect.Effect<boolean, BrowserError>;
  readonly deleteCookies: Effect.Effect<void, BrowserError>;
  localStorage(
    origin: string,
  ): Effect.Effect<ReadonlyArray<StorageEntry>, BrowserError>;
  clearLocalStorage(origin: string): Effect.Effect<void, BrowserError>;
  readonly exportStorageState: Effect.Effect<StorageState, BrowserError>;
  importStorageState(
    state: StorageState,
  ): Effect.Effect<void, BrowserError | StateConversionError>;
  addPreloadScript(script: string): Effect.Effect<bigint, BrowserError>;
  removePreloadScript(id: bigint): Effect.Effect<void, BrowserError>;
  readonly clearCache: Effect.Effect<void, BrowserError>;
  setCacheDisabled(disabled: boolean): Effect.Effect<void, BrowserError>;
  readonly isDisposed: Effect.Effect<boolean>;
}

export interface TinyBrowserService {
  readonly raw: RawBrowser;
  readonly bridge: HostBridge;
  readonly fontFamilyCount: Effect.Effect<number>;
  readonly wakes: Stream.Stream<void>;
  createUserContext(
    options?: CreateUserContextOptions,
  ): Effect.Effect<
    UserContext,
    BrowserError | StateConversionError,
    Scope.Scope
  >;
  readonly userContextIds: Effect.Effect<ReadonlyArray<string>, BrowserError>;
  bindUserContext(
    id: string,
  ): Effect.Effect<UserContext, BindError | BrowserError>;
  registerFont(data: Uint8Array): Effect.Effect<number, BrowserError>;
  readonly step: Effect.Effect<bigint | null, BrowserError>;
  cdpJsonVersion(webSocketHost: string): Effect.Effect<string, BrowserError>;
  cdpJsonList(webSocketHost: string): Effect.Effect<string, BrowserError>;
  readonly cdpJsonProtocol: Effect.Effect<string, BrowserError>;
  createCdpSession(
    targetTab?: bigint,
  ): Effect.Effect<CdpSession, BrowserError, Scope.Scope>;
  cdpSocket(
    targetTab?: bigint,
  ): Effect.Effect<EffectSocket, BrowserError, Scope.Scope>;
  readonly bidiSocket: Effect.Effect<EffectSocket, BrowserError, Scope.Scope>;
  createWebDriverSession(
    wsBaseUrl?: string,
  ): Effect.Effect<WebDriverCore, BrowserError, Scope.Scope>;
  readonly createCdpAdapter: Effect.Effect<
    CdpAdapter,
    BrowserError,
    Scope.Scope
  >;
  createWebDriverAdapter(
    wsBaseUrl?: string,
  ): Effect.Effect<WebDriverAdapter, BrowserError, Scope.Scope>;
  installExtension(
    source: ExtensionInstallSource,
    options: InstallExtensionOptions,
  ): Effect.Effect<
    BrowserExtension,
    ExtensionInstallError | BrowserError,
    Scope.Scope
  >;
  uninstallExtension(
    extension: BrowserExtension | string,
  ): Effect.Effect<void, BrowserError>;
  readonly getExtensions: Effect.Effect<
    ReadonlyArray<BrowserExtension>,
    BrowserError
  >;
  prepareSnapshot(
    options: PrepareSnapshotOptions,
  ): Effect.Effect<BrowserSnapshot, SnapshotError | BrowserDisposedError>;
  readonly unfreezeSnapshot: Effect.Effect<
    void,
    SnapshotError | BrowserDisposedError
  >;
  readonly isFrozen: Effect.Effect<boolean>;
  readonly isDisposed: Effect.Effect<boolean>;
  /** @internal */
  onWake(listener: () => void): () => void;
  /** @internal */
  retainStepLoop(): () => void;
}

interface PromptTarget {
  getPromptHandler(): PromptHandler | undefined;
}

interface PromptScope {
  readonly tab?: PromptTarget;
  readonly context?: PromptTarget;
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
      scope?.tab?.getPromptHandler() ??
      scope?.context?.getPromptHandler() ??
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

function frameId(
  frame: bigint | number | undefined,
): Effect.Effect<bigint, TinyBrowserError> {
  if (frame === undefined) return Effect.succeed(0n);
  if (typeof frame === "bigint") {
    if (frame < 0n || frame > 18_446_744_073_709_551_615n) {
      return Effect.fail(
        new TinyBrowserError({
          message: "frame must be an unsigned 64-bit integer",
        }),
      );
    }
    return Effect.succeed(frame);
  }
  if (!Number.isSafeInteger(frame) || frame < 0) {
    return Effect.fail(
      new TinyBrowserError({
        message: "frame must be a non-negative safe integer",
      }),
    );
  }
  return Effect.succeed(BigInt(frame));
}

function modifiers(
  value: number | undefined,
): Effect.Effect<number, TinyBrowserError> {
  const resolved = value ?? 0;
  if (!Number.isInteger(resolved) || resolved < 0 || resolved > 255) {
    return Effect.fail(
      new TinyBrowserError({
        message: "modifiers must be an unsigned 8-bit integer",
      }),
    );
  }
  return Effect.succeed(resolved);
}

function rawPointerEvent(payload: {
  x: number;
  y: number;
  button: number;
  modifiers?: number;
}): Effect.Effect<RawPointerEvent, TinyBrowserError> {
  return Effect.map(modifiers(payload.modifiers), (resolved) => ({
    x: payload.x,
    y: payload.y,
    button: payload.button,
    modifiers: resolved,
  }));
}

function rawKeyEvent(
  value: KeyInput,
): Effect.Effect<{ key: string; modifiers: number }, TinyBrowserError> {
  if (typeof value === "string") {
    return Effect.succeed({ key: value, modifiers: 0 });
  }
  return Effect.map(modifiers(value.modifiers), (resolved) => ({
    key: value.key,
    modifiers: resolved,
  }));
}

function rawInputEvent(
  event: InputEvent,
): Effect.Effect<RawInputEvent, TinyBrowserError> {
  switch (event.tag) {
    case "pointer-move":
    case "pointer-down":
    case "pointer-up":
    case "double-click":
    case "touch-start":
    case "touch-move":
    case "touch-end":
    case "touch-cancel":
      return Effect.map(rawPointerEvent(event.val), (val) => ({
        tag: event.tag,
        val,
      }));
    case "wheel":
      return Effect.map(modifiers(event.val.modifiers), (resolved) => ({
        tag: "wheel",
        val: {
          x: event.val.x,
          y: event.val.y,
          deltaX: event.val.deltaX,
          deltaY: event.val.deltaY,
          modifiers: resolved,
        },
      }));
    case "key-down":
    case "key-up":
      return Effect.map(rawKeyEvent(event.val), (val) => ({
        tag: event.tag,
        val,
      }));
    case "insert-text":
      return Effect.succeed({ tag: "insert-text", val: event.val });
    default: {
      const exhaustive: never = event;
      return exhaustive;
    }
  }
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
      return typeof reason === "string"
        ? { tag: "failed", val: reason }
        : undefined;
    }
    default:
      return undefined;
  }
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

function tryRaw<A>(operation: () => A): Effect.Effect<A, TinyBrowserError> {
  return Effect.try({
    try: operation,
    catch: (cause) =>
      cause instanceof TinyBrowserError
        ? cause
        : new TinyBrowserError({ message: formatError(cause) }),
  });
}

function tryDom<A>(
  operation: () => A,
): Effect.Effect<A, DomNodeError | TinyBrowserError> {
  return Effect.try({
    try: operation,
    catch: (cause) => {
      const payload = domErrorPayload(cause);
      if (payload !== undefined) return new DomNodeError(payload);
      return cause instanceof TinyBrowserError
        ? cause
        : new TinyBrowserError({ message: formatError(cause) });
    },
  });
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

function dimension(
  value: number,
  name: string,
): Effect.Effect<number, TinyBrowserError> {
  if (!Number.isSafeInteger(value) || value <= 0 || value > 4_294_967_295) {
    return Effect.fail(
      new TinyBrowserError({
        message: `${name} must be a positive 32-bit integer`,
      }),
    );
  }
  return Effect.succeed(value);
}

function deviceScaleFactor(
  value: number,
  name: string,
): Effect.Effect<number, TinyBrowserError> {
  if (!Number.isFinite(value) || value <= 0) {
    return Effect.fail(
      new TinyBrowserError({
        message: `${name} must be a positive finite number`,
      }),
    );
  }
  return Effect.succeed(value);
}

function budgetValue(
  value: number | undefined,
  fallback: number,
  name: string,
): Effect.Effect<number, TinyBrowserError> {
  if (value === undefined) return Effect.succeed(fallback);
  if (!Number.isSafeInteger(value) || value <= 0) {
    return Effect.fail(
      new TinyBrowserError({
        message: `${name} must be a positive safe integer`,
      }),
    );
  }
  return Effect.succeed(value);
}

function positiveDurationMillis(
  value: Duration.Input,
  name: string,
): Effect.Effect<number, TinyBrowserError> {
  return Effect.gen(function* () {
    const duration = yield* Effect.try({
      try: () => Duration.fromInputUnsafe(value),
      catch: () =>
        new TinyBrowserError({
          message: `${name} must be a valid positive duration`,
        }),
    });
    const millis = Duration.toMillis(duration);
    if (!Number.isFinite(millis) || millis <= 0) {
      return yield* new TinyBrowserError({
        message: `${name} must be a positive finite duration`,
      });
    }
    return millis;
  });
}

function rawScreenshotRequest(
  request: ScreenshotRequest,
): Effect.Effect<RawScreenshotRequest, TinyBrowserError> {
  return Effect.gen(function* () {
    const format = request.format ?? { tag: "png" };
    let rawFormat: RawScreenshotRequest["format"];
    if (format.tag === "png") {
      rawFormat = { tag: "png" };
    } else {
      const quality = format.quality ?? 90;
      if (!Number.isInteger(quality) || quality < 0 || quality > 100) {
        return yield* new TinyBrowserError({
          message: "screenshot jpeg quality must be an integer 0-100",
        });
      }
      rawFormat = { tag: "jpeg", val: quality };
    }
    const frame = yield* frameId(request.frame);
    const width = yield* dimension(request.width, "screenshot width");
    const height = yield* dimension(request.height, "screenshot height");
    return {
      frame,
      width,
      height,
      ...(request.clip === undefined ? {} : { clip: request.clip }),
      format: rawFormat,
      omitBackground: request.omitBackground ?? false,
    };
  });
}

class OwnerWakeups {
  readonly #waiters = new Map<bigint, Set<Deferred.Deferred<void>>>();

  wake(owner: bigint): void {
    const waiters = this.#waiters.get(owner);
    if (waiters === undefined) return;
    this.#waiters.delete(owner);
    for (const deferred of waiters) {
      Deferred.doneUnsafe(deferred, Effect.void);
    }
  }

  wait(owner: bigint, duration: Duration.Input): Effect.Effect<void> {
    return Effect.acquireUseRelease(
      Effect.gen(function* (this: OwnerWakeups) {
        const deferred = yield* Deferred.make<void>();
        let waiters = this.#waiters.get(owner);
        if (waiters === undefined) {
          waiters = new Set();
          this.#waiters.set(owner, waiters);
        }
        waiters.add(deferred);
        return deferred;
      }.bind(this)),
      (deferred) =>
        Deferred.await(deferred).pipe(
          Effect.timeoutOrElse({
            duration,
            orElse: () => Effect.void,
          }),
        ),
      (deferred) =>
        Effect.sync(() => {
          const waiters = this.#waiters.get(owner);
          if (waiters !== undefined) {
            waiters.delete(deferred);
            if (waiters.size === 0) this.#waiters.delete(owner);
          }
        }),
    );
  }
}

interface WakeBus {
  readonly stream: Stream.Stream<void>;
  listen(listener: () => void): () => void;
  emit(): void;
  readonly shutdown: Effect.Effect<void>;
}

const makeWakeBus: Effect.Effect<WakeBus> = Effect.map(
  PubSub.unbounded<void>(),
  (pubsub) => {
    const listeners = new Set<() => void>();
    return {
      stream: Stream.fromPubSub(pubsub),
      listen(listener: () => void): () => void {
        listeners.add(listener);
        return () => {
          listeners.delete(listener);
        };
      },
      emit(): void {
        PubSub.publishUnsafe(pubsub, undefined);
        for (const listener of [...listeners]) listener();
      },
      shutdown: Effect.suspend(() => {
        listeners.clear();
        return PubSub.shutdown(pubsub);
      }),
    };
  },
);

function requireEngineProtocol(
  raw: RawBrowser,
): Effect.Effect<EngineProtocol, TinyBrowserError> {
  const missing = [
    "createCdpSession",
    "step",
    "cdpJsonVersion",
    "cdpJsonList",
    "cdpJsonProtocol",
  ].find((name) => typeof Reflect.get(raw, name) !== "function");
  if (missing !== undefined) {
    return Effect.fail(
      new TinyBrowserError({
        message: `the WebAssembly engine does not expose ${missing} on its browser resource`,
      }),
    );
  }
  return Effect.succeed(raw);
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

function hasDeltaChanges(delta: RenderedDelta): boolean {
  return (
    delta.fullFrame ||
    delta.scrollDx !== 0 ||
    delta.scrollDy !== 0 ||
    delta.patches.length > 0
  );
}

interface CapturedCore {
  readonly module: WebAssembly.Module;
  readonly memory: WebAssembly.Memory;
}

interface InternalTab extends BrowserTab {
  readonly context: InternalUserContext;
  readonly release: Effect.Effect<void>;
  readonly closeOnScopeExit: Effect.Effect<void>;
}

interface InternalUserContext extends UserContext {
  readonly release: Effect.Effect<void>;
  readonly closeOnScopeExit: Effect.Effect<void>;
  triggerExtensionAction(
    extension: string,
    tab: BrowserTab,
  ): Effect.Effect<BrowserTab | null, BrowserError>;
}

interface InternalExtension extends BrowserExtension {
  markUninstalled(): void;
  readonly uninstallOnScopeExit: Effect.Effect<void>;
}

const TAB_INTERNALS = new WeakMap<BrowserTab, InternalTab>();
const EXTENSION_INTERNALS = new WeakMap<BrowserExtension, InternalExtension>();

function makeTab(init: {
  readonly raw: RawTab;
  readonly context: InternalUserContext;
  readonly contextPrompt: PromptTarget;
  readonly bridge: HostBridge;
  readonly wakeups: OwnerWakeups;
  readonly router: PromptRouter;
  readonly ensureFonts: Effect.Effect<void, BrowserError>;
  readonly isFrozen: () => boolean;
  readonly onRelease: () => void;
}): Effect.Effect<InternalTab> {
  return Effect.map(PubSub.unbounded<FrameEvent>(), (eventsPubSub) => {
    const owner = init.raw.owner();
    let promptHandler: PromptHandler | undefined;
    let disposed = false;

    const tabPrompt: PromptTarget = {
      getPromptHandler: () => promptHandler,
    };

    const assertLive: Effect.Effect<void, BrowserDisposedError | SnapshotError> =
      Effect.suspend<void, BrowserDisposedError | SnapshotError, never>(() => {
        if (disposed) return Effect.fail(new BrowserDisposedError("BrowserTab"));
        if (init.isFrozen()) {
          return Effect.fail(makeSnapshotError({ _tag: "BrowserFrozen" }));
        }
        return Effect.void;
      });

    const runInScope = <A>(operation: () => A): A =>
      init.router.run({ tab: tabPrompt, context: init.contextPrompt }, operation);

    const deliverEvents = (events: ReadonlyArray<FrameEvent>): void => {
      for (const event of events) {
        PubSub.publishUnsafe(eventsPubSub, event);
      }
    };

    const liveRaw = <A>(
      operation: () => A,
    ): Effect.Effect<A, BrowserError> =>
      Effect.flatMap(assertLive, () => tryRaw(operation));

    const liveScopedRaw = <A>(
      operation: () => A,
    ): Effect.Effect<A, BrowserError> =>
      Effect.flatMap(assertLive, () => tryRaw(() => runInScope(operation)));

    const liveDom = <A>(
      operation: () => A,
    ): Effect.Effect<A, DomOperationError> =>
      Effect.flatMap(assertLive, () => tryDom(operation));

    const liveScopedDom = <A>(
      operation: () => A,
    ): Effect.Effect<A, DomOperationError> =>
      Effect.flatMap(assertLive, () => tryDom(() => runInScope(operation)));

    const failureResult = (
      startedAt: number,
      now: number,
      reason: NavigationReason,
      error: string,
    ): NavigationResult => ({
      ok: false,
      reason,
      url: safeTabUrl(init.raw),
      steps: 0,
      idleSteps: 0,
      elapsedMs: Math.round(now - startedAt),
      error,
    });

    const step: Effect.Effect<StepResult, BrowserError> = Effect.gen(
      function* () {
        yield* assertLive;
        const delay = yield* tryRaw(() => runInScope(() => init.raw.step()));
        const events = yield* tryRaw(() => init.raw.events());
        deliverEvents(events);
        const inFlight = init.bridge.inFlightFor(owner);
        const delayMs = delay === undefined ? null : Number(delay);
        return {
          delayMs,
          events,
          inFlight,
          url: safeTabUrl(init.raw),
          settled: delayMs === null && inFlight === 0,
        };
      },
    );

    const settleFragment = (
      options: NavigationOptions,
      startedAt: number,
    ): Effect.Effect<NavigationResult, BrowserError> =>
      Effect.gen(function* () {
        const maxSteps = yield* budgetValue(
          options.maxSteps,
          DEFAULT_NAVIGATION_BUDGET.maxSteps,
          "maxSteps",
        );
        let steps = 0;
        for (;;) {
          // https://html.spec.whatwg.org/multipage/browsing-the-web.html#fire-a-hashchange-event
          const { delayMs } = yield* step;
          steps += 1;
          if (delayMs !== 0 || steps >= maxSteps) break;
        }
        const endedAt = yield* Clock.currentTimeMillis;
        return {
          ok: true,
          reason: "fragment",
          url: safeTabUrl(init.raw),
          steps,
          idleSteps: 0,
          elapsedMs: Math.round(endedAt - startedAt),
        };
      });

    const pump = (
      freshNavigation: boolean,
      options: NavigationOptions,
      defaultWaitUntil: WaitUntil,
      startedAt: number,
    ): Effect.Effect<NavigationResult, BrowserError> =>
      Effect.gen(function* () {
        const timeoutMs =
          options.timeout === undefined
            ? DEFAULT_NAVIGATION_BUDGET.timeoutMs
            : yield* positiveDurationMillis(options.timeout, "timeout");
        const maxSteps = yield* budgetValue(
          options.maxSteps,
          DEFAULT_NAVIGATION_BUDGET.maxSteps,
          "maxSteps",
        );
        const maxIdleSteps = yield* budgetValue(
          options.maxIdleSteps,
          DEFAULT_NAVIGATION_BUDGET.maxIdleSteps,
          "maxIdleSteps",
        );
        const waitUntil = options.waitUntil ?? defaultWaitUntil;
        const rawTab = init.raw;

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
          now: number,
          ok: boolean,
          reason: NavigationReason,
          error?: string,
        ): NavigationResult => {
          const response = ok ? rawTab.lastResponse?.() : undefined;
          return {
            ok,
            reason,
            url: safeTabUrl(rawTab),
            steps,
            idleSteps,
            elapsedMs: Math.round(now - startedAt),
            ...(error === undefined ? {} : { error }),
            ...(response === undefined
              ? {}
              : {
                  status: response.status,
                  headers: response.headers.map((header) => ({ ...header })),
                }),
          };
        };

        const remainingBudgetMs = (now: number): number =>
          Math.max(0, timeoutMs - (now - startedAt));

        const idleWaitMs = (now: number): number => {
          const budget = remainingBudgetMs(now);
          switch (waitUntil) {
            case "networkidle":
              if (!contentCommitted) return Math.min(budget, 1);
              return Math.min(
                budget,
                PUMP_SLICE_MS,
                Math.max(
                  0,
                  NETWORK_IDLE_MS - (now - (networkIdleSince ?? steppedAt)),
                ),
              );
            case "quiet":
              if (!contentCommitted) return Math.min(budget, 1);
              return Math.min(
                budget,
                PUMP_SLICE_MS,
                Math.max(
                  0,
                  POST_MOUNT_SETTLE_MS - (now - (contentAt ?? startedAt)),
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

        const waitBudgeted = (waitMs: number): Effect.Effect<void> =>
          Effect.gen(function* () {
            const now = yield* Clock.currentTimeMillis;
            const budget = remainingBudgetMs(now);
            if (budget === 0) return;
            yield* init.wakeups.wait(
              owner,
              Duration.millis(Math.max(1, Math.min(waitMs, budget))),
            );
          });

        for (;;) {
          yield* assertLive;
          const loopStartedAt = yield* Clock.currentTimeMillis;
          if (loopStartedAt - startedAt >= timeoutMs) {
            return finish(loopStartedAt, false, "timeout");
          }
          if (steps >= maxSteps) {
            return finish(loopStartedAt, false, "step-cap");
          }

          const delay = yield* tryRaw(() => runInScope(() => rawTab.step()));
          steps += 1;
          steppedAt = yield* Clock.currentTimeMillis;
          const events = yield* tryRaw(() => rawTab.events());
          deliverEvents(events);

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
              case "navigation-began":
              case "navigation-started":
              case "history-updated":
              case "history-traversal":
              case "frame-added":
              case "frame-removed":
              case "document-opened":
              case "timer":
              case "fetch":
              case "fetch-failed":
              case "script-failed":
              case "load-stopped":
              case "console":
              case "exception-thrown":
              case "binding":
              case "window-opened":
                break;
            }
          }

          if (navigationFailed !== undefined) {
            return finish(
              steppedAt,
              false,
              "navigation-failed",
              navigationFailed,
            );
          }

          const inFlight = init.bridge.inFlightFor(owner);
          if (
            !contentCommitted &&
            (lifecycleEvent ||
              (navigatedSeen && inFlight === 0 && tabHasContent(rawTab)))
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
                if (domContentLoaded) {
                  return finish(steppedAt, true, "domcontentloaded");
                }
                break;
              case "load":
                if (loadFired) return finish(steppedAt, true, "load");
                break;
              case "networkidle":
                if (
                  inFlight === 0 &&
                  networkIdleSince !== null &&
                  steppedAt - networkIdleSince >= NETWORK_IDLE_MS
                ) {
                  return finish(steppedAt, true, "networkidle");
                }
                break;
              case "quiet":
                if (
                  inFlight === 0 &&
                  (loadFired || sinceContent >= POST_MOUNT_SETTLE_MS)
                ) {
                  return finish(steppedAt, true, loadFired ? "load" : "quiet");
                }
                break;
              default: {
                const exhaustive: never = waitUntil;
                return exhaustive;
              }
            }
          }

          if (idleSteps > maxIdleSteps) {
            return finish(steppedAt, false, "step-cap");
          }

          if (delay === undefined) {
            const waitMs =
              inFlight > 0
                ? Math.min(PUMP_SLICE_MS, remainingBudgetMs(steppedAt))
                : idleWaitMs(steppedAt);
            yield* waitBudgeted(waitMs);
            continue;
          }

          const delayMs = Number(delay);
          if (inFlight > 0) {
            yield* waitBudgeted(
              Math.max(MIN_LOAD_TICK_MS, Math.min(delayMs, PUMP_SLICE_MS)),
            );
          } else if (delayMs > 0) {
            yield* waitBudgeted(Math.min(delayMs, PUMP_SLICE_MS));
          } else if (
            contentCommitted &&
            (waitUntil === "networkidle" || waitUntil === "quiet")
          ) {
            yield* waitBudgeted(Math.max(1, idleWaitMs(steppedAt)));
          } else {
            yield* Effect.yieldNow;
          }
        }
      });

    const reloadWith = (
      options: NavigationOptions,
      defaultWaitUntil: WaitUntil,
    ): Effect.Effect<NavigationResult, BrowserError> =>
      Effect.gen(function* () {
        yield* assertLive;
        const startedAt = yield* Clock.currentTimeMillis;
        const failed = yield* tryRaw(() =>
          runInScope(() => {
            deliverEvents(init.raw.events());
            init.raw.reload();
          }),
        ).pipe(
          Effect.as<string | undefined>(undefined),
          Effect.catchTag("TinyBrowserError", (error) =>
            Effect.succeed(error.message),
          ),
        );
        if (failed !== undefined) {
          const now = yield* Clock.currentTimeMillis;
          return failureResult(startedAt, now, "navigation-failed", failed);
        }
        return yield* pump(true, options, defaultWaitUntil, startedAt);
      });

    const renderDelta = (
      width: number,
      height: number,
    ): Effect.Effect<RenderedDelta, BrowserError> =>
      Effect.gen(function* () {
        yield* assertLive;
        const renderWidth = yield* dimension(width, "render width");
        const renderHeight = yield* dimension(height, "render height");
        yield* init.ensureFonts;
        yield* assertLive;
        return yield* tryRaw(() => init.raw.renderDelta(renderWidth, renderHeight));
      });

    const streamDeltas = (
      width: number,
      height: number,
      options: StreamDeltasOptions = {},
    ): Stream.Stream<RenderedDelta, BrowserError> =>
      Stream.unwrap(
        Effect.gen(function* () {
          const renderWidth = yield* dimension(width, "render width");
          const renderHeight = yield* dimension(height, "render height");
          const intervalMs =
            options.interval === undefined
              ? undefined
              : yield* positiveDurationMillis(options.interval, "interval");
          const skipEmpty = options.skipEmpty === true;
          const pollWait = Duration.millis(intervalMs ?? DEFAULT_DELTA_POLL_MS);

          const pullDelta = (
            first: boolean,
          ): Effect.Effect<RenderedDelta, BrowserError> =>
            Effect.gen(function* () {
              if (!first && intervalMs !== undefined) {
                yield* Effect.sleep(Duration.millis(intervalMs));
              }
              if (!skipEmpty) {
                return yield* renderDelta(renderWidth, renderHeight);
              }
              for (;;) {
                const delta = yield* renderDelta(renderWidth, renderHeight);
                if (hasDeltaChanges(delta)) return delta;
                yield* init.wakeups.wait(owner, pollWait);
              }
            });

          return Stream.unfold(true, (first) =>
            Effect.map(
              pullDelta(first),
              (delta): readonly [RenderedDelta, boolean] => [delta, false],
            ),
          );
        }),
      );

    const release: Effect.Effect<void> = Effect.suspend(() => {
      if (disposed) return Effect.void;
      disposed = true;
      init.bridge.cancelOwner(owner);
      init.raw[resourceDispose]?.();
      init.onRelease();
      return PubSub.shutdown(eventsPubSub);
    });

    const close: Effect.Effect<void, BrowserError> = Effect.gen(function* () {
      yield* assertLive;
      yield* tryRaw(() => init.raw.close());
      yield* release;
    });

    const closeOnScopeExit: Effect.Effect<void> = Effect.suspend(() => {
      if (disposed) return Effect.void;
      if (!init.isFrozen()) {
        try {
          if (!init.raw.isClosed()) init.raw.close();
        } catch {
          return release;
        }
      }
      return release;
    });

    const importTabState = (
      state: TabState,
    ): Effect.Effect<void, BrowserError | StateConversionError> =>
      Effect.gen(function* () {
        yield* assertLive;
        const witState = yield* Effect.try({
          try: () => tabStateToWit(state),
          catch: (cause) =>
            cause instanceof StateConversionError
              ? cause
              : new TinyBrowserError({ message: formatError(cause) }),
        });
        yield* tryRaw(() => init.raw.importTabState(witState));
      });

    const tab: InternalTab = {
      id: owner,
      owner,
      raw: init.raw,
      context: init.context,
      events: Stream.fromPubSub(eventsPubSub),
      subscribeEvents: Effect.gen(function* () {
        yield* assertLive;
        const subscription = yield* PubSub.subscribe(eventsPubSub);
        return Stream.fromSubscription(subscription);
      }),
      promptHandler: Effect.sync(() => promptHandler),
      setPromptHandler: (handler) =>
        Effect.flatMap(assertLive, () =>
          Effect.sync(() => {
            promptHandler = handler ?? undefined;
          }),
        ),
      url: liveRaw(() => init.raw.url()),
      title: liveRaw(() => init.raw.title()),
      text: liveRaw(() => init.raw.text()),
      userAgent: liveRaw(() => init.raw.userAgent()),
      setUserAgentOverride: (value) =>
        liveRaw(() =>
          init.raw.setUserAgentOverride(
            value === undefined ? undefined : identityToWit(value),
          ),
        ),
      canGoBack: liveRaw(() => init.raw.canGoBack()),
      canGoForward: liveRaw(() => init.raw.canGoForward()),
      navigate: (url, options = {}) =>
        Effect.gen(function* () {
          yield* assertLive;
          const startedAt = yield* Clock.currentTimeMillis;
          const outcome = yield* tryRaw(() =>
            runInScope(() => {
              deliverEvents(init.raw.events());
              return init.raw.navigate(url);
            }),
          ).pipe(
            Effect.map(
              (
                value,
              ):
                | { readonly ok: true; readonly value: RawGotoOutcome }
                | { readonly ok: false; readonly message: string } => ({
                ok: true,
                value,
              }),
            ),
            Effect.catchTag("TinyBrowserError", (error) =>
              Effect.succeed({ ok: false as const, message: error.message }),
            ),
          );
          if (!outcome.ok) {
            const now = yield* Clock.currentTimeMillis;
            return failureResult(
              startedAt,
              now,
              "navigation-failed",
              outcome.message,
            );
          }
          if (outcome.value === "fragment") {
            return yield* settleFragment(options, startedAt);
          }
          return yield* pump(true, options, "load", startedAt);
        }),
      setContent: (html, url = "about:blank", options = {}) =>
        Effect.gen(function* () {
          yield* assertLive;
          const startedAt = yield* Clock.currentTimeMillis;
          const failed = yield* tryRaw(() =>
            runInScope(() => {
              deliverEvents(init.raw.events());
              init.raw.setContent(html, url);
            }),
          ).pipe(
            Effect.as<string | undefined>(undefined),
            Effect.catchTag("TinyBrowserError", (error) =>
              Effect.succeed(error.message),
            ),
          );
          if (failed !== undefined) {
            const now = yield* Clock.currentTimeMillis;
            return failureResult(startedAt, now, "navigation-failed", failed);
          }
          return yield* pump(true, options, "load", startedAt);
        }),
      traverseHistory: (delta, options = {}) =>
        Effect.gen(function* () {
          yield* assertLive;
          if (!Number.isSafeInteger(delta)) {
            return yield* new TinyBrowserError({
              message: "traverseHistory delta must be a safe integer",
            });
          }
          const startedAt = yield* Clock.currentTimeMillis;
          const outcome = yield* tryRaw(() =>
            runInScope(() => {
              deliverEvents(init.raw.events());
              return init.raw.traverseHistory(delta);
            }),
          ).pipe(
            Effect.map(
              (
                moved,
              ):
                | { readonly ok: true; readonly moved: boolean }
                | { readonly ok: false; readonly message: string } => ({
                ok: true,
                moved,
              }),
            ),
            Effect.catchTag("TinyBrowserError", (error) =>
              Effect.succeed({ ok: false as const, message: error.message }),
            ),
          );
          if (!outcome.ok) {
            const now = yield* Clock.currentTimeMillis;
            return failureResult(
              startedAt,
              now,
              "navigation-failed",
              outcome.message,
            );
          }
          if (!outcome.moved) {
            const now = yield* Clock.currentTimeMillis;
            return failureResult(
              startedAt,
              now,
              "navigation-failed",
              delta < 0 ? "no previous history entry" : "no next history entry",
            );
          }
          return yield* pump(true, options, "load", startedAt);
        }),
      waitForIdle: (options = {}) =>
        Effect.gen(function* () {
          yield* assertLive;
          const startedAt = yield* Clock.currentTimeMillis;
          return yield* pump(
            false,
            { ...options, waitUntil: options.waitUntil ?? "quiet" },
            "quiet",
            startedAt,
          );
        }),
      step,
      evaluate: (expression, options = {}) =>
        Effect.gen(function* () {
          yield* assertLive;
          const frame =
            options.frame === undefined
              ? undefined
              : yield* frameId(options.frame);
          const timeout =
            options.timeout === undefined
              ? undefined
              : BigInt(
                  Math.ceil(
                    yield* positiveDurationMillis(
                      options.timeout,
                      "evaluate timeout",
                    ),
                  ),
                );
          return yield* tryRaw(() =>
            runInScope(() => init.raw.evaluate(expression, frame, timeout)),
          );
        }),
      frames: liveRaw(() => init.raw.frames()),
      contentSize: (frame = 0n) =>
        Effect.gen(function* () {
          yield* assertLive;
          const id = yield* frameId(frame);
          return yield* tryRaw(() => init.raw.contentSize(id));
        }),
      documentGeneration: (frame = 0n) =>
        Effect.gen(function* () {
          yield* assertLive;
          const id = yield* frameId(frame);
          return yield* tryRaw(() => init.raw.documentGeneration(id));
        }),
      getFullAXTree: (options) =>
        liveRaw(() => init.raw.getFullAxTree(rawAxTreeOptions(options))),
      getPartialAXTree: (node) => liveDom(() => init.raw.getPartialAxTree(node)),
      nodeBox: (node) => liveDom(() => init.raw.nodeBox(node) ?? null),
      nodeQuads: (node) => liveDom(() => init.raw.nodeQuads(node)),
      nodeState: (node) => liveDom(() => init.raw.nodeState(node)),
      nodeAttributes: (node) => liveDom(() => init.raw.nodeAttributes(node)),
      scrollIntoView: (node) =>
        liveScopedDom(() => init.raw.scrollIntoView(node)),
      focusNode: (node) =>
        liveScopedDom(() => init.raw.focusNode(node) ?? null),
      hitTest: (x, y) => liveRaw(() => init.raw.hitTest(x, y) ?? null),
      querySelector: (selector, root) =>
        liveDom(() => init.raw.querySelector(root, selector) ?? null),
      querySelectorAll: (selector, root) =>
        liveDom(() => init.raw.querySelectorAll(root, selector)),
      setFileInputFiles: (selector, files, append = false) =>
        liveScopedRaw(() =>
          init.raw.setFileInputFiles(selector, [...files], append),
        ),
      setExtraHTTPHeaders: (headers) =>
        liveRaw(() => init.raw.setExtraHttpHeaders([...headers])),
      setBlockedURLs: (patterns) =>
        liveRaw(() => init.raw.setBlockedUrls([...patterns])),
      stopLoading: liveScopedRaw(() => init.raw.stopLoading()),
      captureScreenshot: (request) =>
        Effect.gen(function* () {
          yield* assertLive;
          const raw = yield* rawScreenshotRequest(request);
          yield* init.ensureFonts;
          yield* assertLive;
          return yield* tryRaw(() => init.raw.captureScreenshot(raw));
        }),
      dispatchInput: (event) =>
        Effect.gen(function* () {
          yield* assertLive;
          const raw = yield* rawInputEvent(event);
          yield* tryRaw(() => runInScope(() => init.raw.dispatchInput(raw)));
        }),
      windowId: liveRaw(() => init.raw.windowId() ?? null),
      windowOpener: liveRaw(() => init.raw.windowOpener() ?? null),
      isClosed: Effect.sync(() => (disposed ? true : init.raw.isClosed())),
      setViewport: (width, height) =>
        Effect.gen(function* () {
          yield* assertLive;
          const w = yield* dimension(width, "setViewport width");
          const h = yield* dimension(height, "setViewport height");
          yield* tryRaw(() => init.raw.setViewport(w, h));
        }),
      setDeviceScaleFactor: (value) =>
        Effect.gen(function* () {
          yield* assertLive;
          const factor = yield* deviceScaleFactor(
            value,
            "setDeviceScaleFactor value",
          );
          yield* tryRaw(() => init.raw.setDeviceScaleFactor(factor));
        }),
      deviceScaleFactor: liveRaw(() => init.raw.deviceScaleFactor()),
      render: (width, height) =>
        Effect.gen(function* () {
          yield* assertLive;
          const renderWidth = yield* dimension(width, "render width");
          const renderHeight = yield* dimension(height, "render height");
          yield* init.ensureFonts;
          yield* assertLive;
          return yield* tryRaw(() => init.raw.render(renderWidth, renderHeight));
        }),
      renderDelta,
      streamDeltas,
      sessionStorage: (origin) =>
        liveRaw(() =>
          init.raw.sessionStorage(origin).map(({ key, value }) => ({
            key: decodeDomString(key),
            value: decodeDomString(value),
          })),
        ),
      exportTabState: liveRaw(() => tabStateFromWit(init.raw.exportTabState())),
      importTabState,
      lastResponse: liveRaw(() => {
        const response = init.raw.lastResponse();
        if (response === undefined) return null;
        return {
          url: response.url,
          status: response.status,
          headers: response.headers.map((header) => ({ ...header })),
        };
      }),
      addPreloadScript: (script) =>
        liveRaw(() => init.raw.addPreloadScript(script)),
      removePreloadScript: (id) =>
        liveRaw(() => init.raw.removePreloadScript(id)),
      addBinding: (name) => liveRaw(() => init.raw.addBinding(name)),
      waitForWake: (duration) =>
        Effect.gen(function* () {
          yield* assertLive;
          const ms = yield* positiveDurationMillis(duration, "waitForWake");
          yield* init.wakeups.wait(owner, Duration.millis(ms));
        }),
      reload: (options = {}) => reloadWith(options, "load"),
      restoreTabState: (state, options = {}) =>
        Effect.gen(function* () {
          yield* importTabState(state);
          return yield* reloadWith(options, "quiet");
        }),
      close,
      isDisposed: Effect.sync(() => disposed),
      release,
      closeOnScopeExit,
    };

    TAB_INTERNALS.set(tab, tab);
    return tab;
  });
}

function makeUserContext(init: {
  readonly raw: RawUserContext;
  readonly bridge: HostBridge;
  readonly wakeups: OwnerWakeups;
  readonly router: PromptRouter;
  readonly ensureFonts: Effect.Effect<void, BrowserError>;
  readonly isFrozen: () => boolean;
  readonly onRelease: () => void;
}): InternalUserContext {
  const id = init.raw.id();
  const tabs = new Map<bigint, InternalTab>();
  let promptHandler: PromptHandler | undefined;
  let disposed = false;

  const contextPrompt: PromptTarget = {
    getPromptHandler: () => promptHandler,
  };

  const assertLive: Effect.Effect<void, BrowserDisposedError | SnapshotError> =
    Effect.suspend<void, BrowserDisposedError | SnapshotError, never>(() => {
      if (disposed) {
        return Effect.fail(new BrowserDisposedError("UserContext"));
      }
      if (init.isFrozen()) {
        return Effect.fail(makeSnapshotError({ _tag: "BrowserFrozen" }));
      }
      return Effect.void;
    });

  const liveRaw = <A>(operation: () => A): Effect.Effect<A, BrowserError> =>
    Effect.flatMap(assertLive, () => tryRaw(operation));

  const wrapTab = (rawTab: RawTab): Effect.Effect<InternalTab> =>
    Effect.suspend(() => {
      const tabId = rawTab.owner();
      const bound = tabs.get(tabId);
      if (bound !== undefined) {
        rawTab[resourceDispose]?.();
        return Effect.succeed(bound);
      }
      return Effect.map(
        makeTab({
          raw: rawTab,
          context,
          contextPrompt,
          bridge: init.bridge,
          wakeups: init.wakeups,
          router: init.router,
          ensureFonts: init.ensureFonts,
          isFrozen: init.isFrozen,
          onRelease: () => {
            tabs.delete(tabId);
          },
        }),
        (tab) => {
          tabs.set(tabId, tab);
          return tab;
        },
      );
    });

  const wrapOpenedTab = (entry: RawOpenedTab): Effect.Effect<OpenedTab> =>
    Effect.map(wrapTab(entry.tab), (tab) => ({
      id: entry.id,
      ...(entry.opener === undefined ? {} : { opener: entry.opener }),
      tab,
    }));

  const release: Effect.Effect<void> = Effect.gen(function* () {
    if (disposed) return;
    disposed = true;
    const openTabs = [...tabs.values()];
    tabs.clear();
    for (const tab of openTabs) {
      yield* tab.release;
    }
    init.raw[resourceDispose]?.();
    init.onRelease();
  });

  // https://w3c.github.io/webdriver-bidi/#command-browser-removeUserContext
  const close: Effect.Effect<void, BrowserError> = Effect.gen(function* () {
    yield* assertLive;
    yield* tryRaw(() => init.raw.close());
    yield* release;
  });

  const closeOnScopeExit: Effect.Effect<void> = Effect.suspend(() => {
    if (disposed) return Effect.void;
    if (!init.isFrozen()) {
      try {
        init.raw.close();
      } catch {
        return release;
      }
    }
    return release;
  });

  const context: InternalUserContext = {
    id,
    raw: init.raw,
    tabIds: liveRaw(() => Array.from(init.raw.tabIds())),
    bindTab: (tabId) =>
      Effect.gen(function* () {
        yield* assertLive;
        const bound = tabs.get(tabId);
        if (bound !== undefined) return bound;
        const rawTab = yield* Effect.try({
          try: () => init.raw.bindTab(tabId),
          catch: (cause) => {
            try {
              return bindErrorFromRaw(cause);
            } catch {
              return new TinyBrowserError({ message: formatError(cause) });
            }
          },
        });
        return yield* wrapTab(rawTab);
      }),
    close,
    promptHandler: Effect.sync(() => promptHandler),
    setPromptHandler: (handler) =>
      Effect.flatMap(assertLive, () =>
        Effect.sync(() => {
          promptHandler = handler ?? undefined;
        }),
      ),
    userAgent: liveRaw(() => init.raw.userAgent()),
    createTab: Effect.acquireRelease(
      Effect.gen(function* () {
        yield* assertLive;
        const rawTab = yield* tryRaw(() =>
          init.router.run({ context: contextPrompt }, () =>
            init.raw.createTab(),
          ),
        );
        return yield* wrapTab(rawTab);
      }),
      (tab) => tab.closeOnScopeExit,
    ),
    takeOpenedTabs: Effect.gen(function* () {
      yield* assertLive;
      const opened = yield* tryRaw(() => init.raw.takeOpenedTabs());
      return yield* Effect.forEach(opened, wrapOpenedTab);
    }),
    takeClosedTabs: liveRaw(() => Array.from(init.raw.takeClosedTabs())),
    getCookies: liveRaw(() => init.raw.getCookies().map(cookieFromWit)),
    setCookie: (url, header) => liveRaw(() => init.raw.setCookie(url, header)),
    deleteCookies: liveRaw(() => init.raw.deleteCookies()),
    localStorage: (origin) =>
      liveRaw(() =>
        init.raw.localStorage(origin).map(({ key, value }) => ({
          key: decodeDomString(key),
          value: decodeDomString(value),
        })),
      ),
    clearLocalStorage: (origin) =>
      liveRaw(() => init.raw.clearLocalStorage(origin)),
    exportStorageState: liveRaw(() =>
      storageStateFromWit(init.raw.exportStorageState()),
    ),
    importStorageState: (state) =>
      Effect.gen(function* () {
        yield* assertLive;
        const witState = yield* Effect.try({
          try: () => storageStateToWit(state),
          catch: (cause) =>
            cause instanceof StateConversionError
              ? cause
              : new TinyBrowserError({ message: formatError(cause) }),
        });
        yield* tryRaw(() => init.raw.importStorageState(witState));
      }),
    addPreloadScript: (script) =>
      liveRaw(() => init.raw.addPreloadScript(script)),
    removePreloadScript: (scriptId) =>
      liveRaw(() => init.raw.removePreloadScript(scriptId)),
    clearCache: liveRaw(() => init.raw.clearCache()),
    setCacheDisabled: (disabled) =>
      liveRaw(() => init.raw.setCacheDisabled(disabled)),
    isDisposed: Effect.sync(() => disposed),
    release,
    closeOnScopeExit,
    triggerExtensionAction: (extension, tab) =>
      Effect.gen(function* () {
        yield* assertLive;
        const raw = yield* tryRaw(() =>
          init.raw.triggerExtensionAction(extension, tab.owner),
        );
        if (raw === undefined) return null;
        return yield* wrapTab(raw);
      }),
  };

  return context;
}

function makeExtension(init: {
  readonly browser: {
    readonly raw: RawBrowser;
    readonly uninstallById: (id: string) => Effect.Effect<void, BrowserError>;
    readonly isDisposed: () => boolean;
    readonly isFrozen: () => boolean;
  };
  readonly info: RawInstalledExtension;
}): Effect.Effect<InternalExtension, TinyBrowserError> {
  return Effect.map(extensionSourceKind(init.info.source), (source) => {
    let uninstalled = false;

    const assertLive: Effect.Effect<void, BrowserDisposedError> =
      Effect.suspend(() =>
        uninstalled
          ? Effect.fail(new BrowserDisposedError("BrowserExtension"))
          : Effect.void,
      );

    const extension: InternalExtension = {
      id: init.info.id,
      name: init.info.name,
      version: init.info.version,
      lifetime: init.info.lifetime,
      source,
      // https://developer.chrome.com/docs/extensions/reference/api/action
      triggerAction: (tab) =>
        Effect.gen(function* () {
          yield* assertLive;
          const internalTab = TAB_INTERNALS.get(tab);
          if (internalTab === undefined) {
            return yield* new TinyBrowserError({
              message: "tab does not belong to this browser",
            });
          }
          return yield* internalTab.context.triggerExtensionAction(
            init.info.id,
            tab,
          );
        }),
      // https://developer.chrome.com/docs/extensions/reference/api/action — the effective badge, title, popup and enabled state for a tab (or globally).
      actionView: (tab) =>
        Effect.gen(function* () {
          yield* assertLive;
          if (init.browser.isDisposed()) {
            return yield* new BrowserDisposedError("TinyBrowser");
          }
          if (init.browser.isFrozen()) {
            return yield* makeSnapshotError({ _tag: "BrowserFrozen" });
          }
          return yield* tryRaw(() =>
            init.browser.raw.extensionActionView(
              init.info.id,
              tab === undefined ? undefined : tab.owner,
            ),
          );
        }),
      // https://w3c.github.io/webdriver-bidi/#command-webExtension-uninstall
      uninstall: Effect.gen(function* () {
        if (uninstalled) return;
        yield* init.browser.uninstallById(init.info.id);
        uninstalled = true;
      }),
      isUninstalled: Effect.sync(() => uninstalled),
      markUninstalled(): void {
        uninstalled = true;
      },
      uninstallOnScopeExit: Effect.suspend(() => {
        if (uninstalled || init.browser.isDisposed() || init.browser.isFrozen()) {
          return Effect.void;
        }
        uninstalled = true;
        try {
          init.browser.raw.uninstallExtension(init.info.id);
        } catch {
          return Effect.void;
        }
        return Effect.void;
      }),
    };

    EXTENSION_INTERNALS.set(extension, extension);
    return extension;
  });
}

interface HostWiringOptions {
  readonly instantiate: Instantiate;
  readonly fonts?: ReadonlyArray<Uint8Array>;
  readonly loadFonts?: Effect.Effect<
    ReadonlyArray<Uint8Array>,
    TinyBrowserError
  >;
  readonly onWake?: (owner: bigint) => void;
  readonly onError?: (error: unknown) => void;
  readonly onLog?: LogHandler;
  readonly onUserPrompt?: PromptHandler;
}

function makeHost<P, E>(
  options: HostWiringOptions,
  prepare: () => Effect.Effect<P, E>,
  createBrowser: (
    prepared: P,
    root: EngineExports,
    core: CapturedCore | undefined,
    clock: GuestClock,
  ) => Effect.Effect<
    { readonly raw: RawBrowser; readonly initialFontFamilyCount: number },
    E
  >,
): Effect.Effect<
  TinyBrowserService,
  TinyBrowserError | E,
  | Scope.Scope
  | WasmModule
  | Network
  | Wasi
  | WebSocketFactory
  | FileSystem.FileSystem
> {
  return Effect.gen(function* () {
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
    const wake = yield* makeWakeBus;
    const loopWake = yield* Queue.unbounded<void>();
    const active = { count: 0 };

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
        ): PromptOutcome => router.handle(frame, kind, message, defaultValue),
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
    bridge.bind(raw);

    let lastDeadline: bigint | null = null;
    yield* Effect.forkScoped(
      stepLoop({
        source: {
          step: () => {
            lastDeadline = raw.step() ?? null;
            return lastDeadline;
          },
          nextDeadline: () => {
            const next = raw.nextDeadline?.();
            return next === undefined ? lastDeadline : (next ?? null);
          },
        },
        wake: loopWake,
        active: Effect.sync(() => active.count > 0),
        ready: () => wake.emit(),
      }),
    );

    const retainStepLoop = (): (() => void) => {
      active.count += 1;
      Queue.offerUnsafe(loopWake, undefined);
      let released = false;
      return () => {
        if (released) return;
        released = true;
        active.count = Math.max(0, active.count - 1);
      };
    };

    const contexts = new Map<string, InternalUserContext>();
    const adapters = new Set<{ dispose(): void }>();
    let fontFamilyCount = initialFontFamilyCount;
    let protocol: EngineProtocol | undefined;
    let frozen = false;
    let disposed = false;

    for (const font of options.fonts ?? []) {
      fontFamilyCount += yield* tryRaw(() => raw.registerFont(font));
    }

    const assertLive: Effect.Effect<void, BrowserDisposedError | SnapshotError> =
      Effect.suspend<void, BrowserDisposedError | SnapshotError, never>(() => {
        if (disposed) {
          return Effect.fail(new BrowserDisposedError("TinyBrowser"));
        }
        if (frozen) {
          return Effect.fail(makeSnapshotError({ _tag: "BrowserFrozen" }));
        }
        return Effect.void;
      });

    const registerFont = (
      data: Uint8Array,
    ): Effect.Effect<number, BrowserError> =>
      Effect.gen(function* () {
        yield* assertLive;
        const families = yield* tryRaw(() => raw.registerFont(data));
        fontFamilyCount += families;
        return families;
      });

    const loadFontsEffect = options.loadFonts;
    const ensureFonts: Effect.Effect<void, BrowserError> =
      loadFontsEffect === undefined
        ? Effect.void
        : yield* Effect.cached(
            Effect.gen(function* () {
              const fonts = yield* loadFontsEffect;
              for (const font of fonts) {
                yield* registerFont(font);
              }
            }),
          );

    const protocolSurface: Effect.Effect<EngineProtocol, TinyBrowserError> =
      Effect.suspend(() => {
        if (protocol !== undefined) return Effect.succeed(protocol);
        return Effect.map(requireEngineProtocol(raw), (resolved) => {
          protocol = resolved;
          return resolved;
        });
      });

    const wrapUserContext = (rawContext: RawUserContext): InternalUserContext => {
      const id = rawContext.id();
      const context = makeUserContext({
        raw: rawContext,
        bridge,
        wakeups,
        router,
        ensureFonts,
        isFrozen: () => frozen,
        onRelease: () => {
          contexts.delete(id);
        },
      });
      contexts.set(id, context);
      return context;
    };

    const uninstallById = (id: string): Effect.Effect<void, BrowserError> =>
      Effect.gen(function* () {
        yield* assertLive;
        yield* tryRaw(() => raw.uninstallExtension(id));
      });

    const extensionHost = {
      raw,
      uninstallById,
      isDisposed: () => disposed,
      isFrozen: () => frozen,
    };

    const createCdpSession = (
      targetTab?: bigint,
    ): Effect.Effect<CdpSession, BrowserError, Scope.Scope> =>
      Effect.acquireRelease(
        Effect.gen(function* () {
          yield* assertLive;
          const surface = yield* protocolSurface;
          const rawSession = yield* tryRaw(() =>
            surface.createCdpSession(targetTab),
          );
          return new CdpSession(rawSession);
        }),
        (session) => Effect.sync(() => session.dispose()),
      );

    const createWebDriverSession = (
      wsBaseUrl?: string,
    ): Effect.Effect<WebDriverCore, BrowserError, Scope.Scope> =>
      Effect.acquireRelease(
        Effect.gen(function* () {
          yield* assertLive;
          const rawCore = yield* tryRaw(() =>
            raw.createWebdriverCore(wsBaseUrl),
          );
          return new WebDriverCore(rawCore);
        }),
        (session) => Effect.sync(() => session.dispose()),
      );

    const onWake = (listener: () => void): (() => void) => wake.listen(listener);

    const disposeBrowser: Effect.Effect<void> = Effect.gen(function* () {
      if (disposed) return;
      disposed = true;
      for (const adapter of [...adapters]) adapter.dispose();
      adapters.clear();
      bridge.cancelAll();
      const openContexts = [...contexts.values()];
      contexts.clear();
      for (const context of openContexts) {
        yield* context.release;
      }
      yield* wake.shutdown;
      root._util?.stop?.();
    });

    yield* Effect.addFinalizer(() => disposeBrowser);

    const browser: TinyBrowserService = {
      raw,
      bridge,
      fontFamilyCount: Effect.sync(() => fontFamilyCount),
      wakes: wake.stream,
      createUserContext: (contextOptions = {}) =>
        Effect.acquireRelease(
          Effect.gen(function* () {
            yield* assertLive;
            const initialStorageState = contextOptions.storageState;
            const witState =
              initialStorageState === undefined
                ? undefined
                : yield* Effect.try({
                    try: () => storageStateToWit(initialStorageState),
                    catch: (cause) =>
                      cause instanceof StateConversionError
                        ? cause
                        : new TinyBrowserError({ message: formatError(cause) }),
                  });
            const rawContext = yield* tryRaw(() =>
              raw.createUserContext({
                ...(contextOptions.identity === undefined
                  ? {}
                  : { identity: identityToWit(contextOptions.identity) }),
                timeZone: contextOptions.timeZone ?? hostTimeZone(),
              }),
            );
            const context = wrapUserContext(rawContext);
            if (contextOptions.onUserPrompt !== undefined) {
              yield* context.setPromptHandler(contextOptions.onUserPrompt);
            }
            if (witState !== undefined) {
              yield* tryRaw(() => rawContext.importStorageState(witState));
            }
            return context;
          }),
          (context) => context.closeOnScopeExit,
        ),
      userContextIds: Effect.flatMap(assertLive, () =>
        tryRaw(() => raw.userContextIds()),
      ),
      bindUserContext: (id) =>
        Effect.gen(function* () {
          yield* assertLive;
          const bound = contexts.get(id);
          if (bound !== undefined) return bound;
          const rawContext = yield* Effect.try({
            try: () => raw.bindUserContext(id),
            catch: (cause) => {
              try {
                return bindErrorFromRaw(cause);
              } catch {
                return new TinyBrowserError({ message: formatError(cause) });
              }
            },
          });
          return wrapUserContext(rawContext);
        }),
      registerFont,
      step: Effect.gen(function* () {
        yield* assertLive;
        const surface = yield* protocolSurface;
        return yield* tryRaw(() => surface.step() ?? null);
      }),
      cdpJsonVersion: (webSocketHost) =>
        Effect.gen(function* () {
          yield* assertLive;
          const surface = yield* protocolSurface;
          return yield* tryRaw(() => surface.cdpJsonVersion(webSocketHost));
        }),
      cdpJsonList: (webSocketHost) =>
        Effect.gen(function* () {
          yield* assertLive;
          const surface = yield* protocolSurface;
          return yield* tryRaw(() => surface.cdpJsonList(webSocketHost));
        }),
      cdpJsonProtocol: Effect.gen(function* () {
        yield* assertLive;
        const surface = yield* protocolSurface;
        return yield* tryRaw(() => surface.cdpJsonProtocol());
      }),
      createCdpSession,
      cdpSocket: (targetTab) =>
        Effect.flatMap(assertLive, () =>
          createCdpSocket(
            {
              createCdpSession,
              onWake,
              retainStepLoop,
            },
            targetTab,
          ),
        ),
      bidiSocket: Effect.flatMap(assertLive, () =>
        createBidiSocket({
          createWebDriverSession,
          onWake,
          retainStepLoop,
        }),
      ),
      createWebDriverSession,
      createCdpAdapter: Effect.acquireRelease(
        Effect.gen(function* () {
          yield* assertLive;
          const surface = yield* protocolSurface;
          const adapter = new CdpAdapter({
            engine: surface,
            onWake,
          });
          adapters.add(adapter);
          return adapter;
        }),
        (adapter) =>
          Effect.sync(() => {
            adapters.delete(adapter);
            adapter.dispose();
          }),
      ),
      createWebDriverAdapter: (wsBaseUrl) =>
        Effect.acquireRelease(
          Effect.gen(function* () {
            yield* assertLive;
            const rawCore = yield* tryRaw(() =>
              raw.createWebdriverCore(wsBaseUrl),
            );
            const adapter = new WebDriverAdapter(rawCore, { onWake });
            adapters.add(adapter);
            return adapter;
          }),
          (adapter) =>
            Effect.sync(() => {
              adapters.delete(adapter);
              adapter.dispose();
            }),
        ),
      // https://w3c.github.io/webdriver-bidi/#command-webExtension-install
      installExtension: (source, installOptions) =>
        Effect.acquireRelease(
          Effect.gen(function* () {
            yield* assertLive;
            const grant = yield* extensionGrantToWit(installOptions.grant);
            const id = yield* Effect.try({
              try: () =>
                raw.installExtension(extensionSourceToWit(source), grant),
              catch: (cause) => {
                const payload = extensionInstallErrorPayload(cause);
                if (payload !== undefined) {
                  return new ExtensionInstallError(payload);
                }
                return new TinyBrowserError({ message: formatError(cause) });
              },
            });
            const info = yield* tryRaw(() =>
              raw.extensions().find((extension) => extension.id === id),
            );
            if (info === undefined) {
              return yield* new TinyBrowserError({
                message: `installed extension ${id} is missing from the extension list`,
              });
            }
            return yield* makeExtension({ browser: extensionHost, info });
          }),
          (extension) => extension.uninstallOnScopeExit,
        ),
      // https://w3c.github.io/webdriver-bidi/#command-webExtension-uninstall
      uninstallExtension: (extension) =>
        Effect.gen(function* () {
          const id = typeof extension === "string" ? extension : extension.id;
          yield* uninstallById(id);
          if (typeof extension !== "string") {
            EXTENSION_INTERNALS.get(extension)?.markUninstalled();
          }
        }),
      getExtensions: Effect.gen(function* () {
        yield* assertLive;
        const list = yield* tryRaw(() => raw.extensions());
        return yield* Effect.forEach(list, (info) =>
          makeExtension({ browser: extensionHost, info }),
        );
      }),
      prepareSnapshot: (snapshotOptions) =>
        Effect.gen(function* () {
          if (disposed) {
            return yield* new BrowserDisposedError("TinyBrowser");
          }
          if (frozen) {
            return yield* makeSnapshotError({ _tag: "AlreadyFrozen" });
          }
          if (capturedCore === undefined) {
            return yield* makeSnapshotError({
              _tag: "MemoryUnavailable",
              detail: "no linear memory was captured during instantiation",
            });
          }
          const buildId = readBuildId(capturedCore.module);
          if (buildId instanceof Error) return yield* buildId;
          if (raw.prepareSnapshot === undefined) {
            return yield* makeSnapshotError({
              _tag: "Unsupported",
              detail: "engine does not implement prepareSnapshot",
            });
          }
          const prepareFn = raw.prepareSnapshot.bind(raw);
          const rawManifest = yield* Effect.try({
            try: () => prepareFn(prepareOptionsToWit(snapshotOptions)),
            catch: snapshotErrorFromRaw,
          });
          const snapshotClock = clock.read();
          const memory = new Uint8Array(capturedCore.memory.buffer.slice(0));
          frozen = true;
          return {
            manifest: manifestFromWit(rawManifest, memory.byteLength),
            memory,
            buildId,
            clock: snapshotClock,
          };
        }),
      unfreezeSnapshot: Effect.gen(function* () {
        if (disposed) {
          return yield* new BrowserDisposedError("TinyBrowser");
        }
        if (!frozen) {
          return yield* makeSnapshotError({ _tag: "NotFrozen" });
        }
        if (raw.unfreezeSnapshot === undefined) {
          return yield* makeSnapshotError({
            _tag: "Unsupported",
            detail: "engine does not implement unfreezeSnapshot",
          });
        }
        const unfreezeFn = raw.unfreezeSnapshot.bind(raw);
        yield* Effect.try({
          try: () => unfreezeFn(),
          catch: snapshotErrorFromRaw,
        });
        frozen = false;
      }),
      isFrozen: Effect.sync(() => frozen),
      isDisposed: Effect.sync(() => disposed),
      onWake,
      retainStepLoop,
    };

    return browser;
  });
}

export class TinyBrowser extends Context.Service<
  TinyBrowser,
  TinyBrowserService
>()("@tinybrowser/wasm/TinyBrowser") {
  static make(
    options: TinyBrowserOptions,
  ): Effect.Effect<
    TinyBrowserService,
    TinyBrowserError,
    | Scope.Scope
    | WasmModule
    | Network
    | Wasi
    | WebSocketFactory
    | FileSystem.FileSystem
  > {
    return makeHost(
      options,
      () => browserOptionsFrom(options),
      (rawOptions, root) =>
        Effect.try({
          try: () => ({
            raw: new root.engine.Browser(rawOptions),
            initialFontFamilyCount: 0,
          }),
          catch: (cause) =>
            new TinyBrowserError({ message: formatError(cause) }),
        }),
    );
  }

  static fromSnapshot(
    options: RestoreTinyBrowserOptions,
  ): Effect.Effect<
    TinyBrowserService,
    TinyBrowserError | SnapshotError,
    | Scope.Scope
    | WasmModule
    | Network
    | Wasi
    | WebSocketFactory
    | FileSystem.FileSystem
  > {
    return makeHost(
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
          const restoreFn = root.engine.restoreSnapshot.bind(root.engine);
          const raw = yield* Effect.try({
            try: () => restoreFn(rawRestore),
            catch: snapshotErrorFromRaw,
          });
          return {
            raw,
            initialFontFamilyCount: options.snapshot.manifest.fontFamilyCount,
          };
        }),
    );
  }

  static layer(
    options: TinyBrowserOptions,
  ): Layer.Layer<
    TinyBrowser,
    TinyBrowserError,
    WasmModule | Network | Wasi | WebSocketFactory | FileSystem.FileSystem
  > {
    return Layer.effect(TinyBrowser, TinyBrowser.make(options));
  }

  static layerFromSnapshot(
    options: RestoreTinyBrowserOptions,
  ): Layer.Layer<
    TinyBrowser,
    TinyBrowserError | SnapshotError,
    WasmModule | Network | Wasi | WebSocketFactory | FileSystem.FileSystem
  > {
    return Layer.effect(TinyBrowser, TinyBrowser.fromSnapshot(options));
  }

  static createUserContext(
    options?: CreateUserContextOptions,
  ): Effect.Effect<
    UserContext,
    BrowserError | StateConversionError,
    TinyBrowser | Scope.Scope
  > {
    return Effect.flatMap(TinyBrowser, (browser) =>
      browser.createUserContext(options),
    );
  }

  static prepareSnapshot(
    options: PrepareSnapshotOptions,
  ): Effect.Effect<
    BrowserSnapshot,
    SnapshotError | BrowserDisposedError,
    TinyBrowser
  > {
    return Effect.flatMap(TinyBrowser, (browser) =>
      browser.prepareSnapshot(options),
    );
  }

  static bindUserContext(
    id: string,
  ): Effect.Effect<UserContext, BindError | BrowserError, TinyBrowser> {
    return Effect.flatMap(TinyBrowser, (browser) =>
      browser.bindUserContext(id),
    );
  }

  static unfreezeSnapshot(): Effect.Effect<
    void,
    SnapshotError | BrowserDisposedError,
    TinyBrowser
  > {
    return Effect.flatMap(TinyBrowser, (browser) => browser.unfreezeSnapshot);
  }
}
