import * as Data from "effect/Data";
import type * as Duration from "effect/Duration";

export interface FetchHeader {
  name: string;
  value: string;
}

export type FetchError =
  | "dns"
  | "connect"
  | "tls"
  | "timeout"
  | "limit"
  | "queue-full"
  | "cancelled";

export interface FetchRequest {
  id: bigint;
  owner: bigint;
  method: string;
  url: string;
  headers: FetchHeader[];
  body?: Uint8Array;
  timeoutMs?: bigint;
  maxBodyBytes: bigint;
}

export interface FetchResponse {
  status: number;
  http2: boolean;
  headers: FetchHeader[];
  body: Uint8Array;
}

export type FetchOutcome =
  | { tag: "ok"; val: FetchResponse }
  | { tag: "err"; val: FetchError };

export type PromptKind = "alert" | "confirm" | "prompt";

export type PromptOutcome =
  | { tag: "accepted"; val: string | undefined }
  | { tag: "dismissed" };

export type LogLevel = "error" | "warn" | "info" | "debug" | "trace";

export type LogHandler = (level: LogLevel, message: string) => void;

// https://websockets.spec.whatwg.org/#websocket-opening-handshake
export interface WebsocketRequest {
  id: bigint;
  owner: bigint;
  url: string;
  origin: string;
  protocols: string[];
  cookie?: string;
}

// https://websockets.spec.whatwg.org/#websocket-opening-handshake
export interface WebSocketHandshake {
  readonly protocols: readonly string[];
  readonly origin: string;
  readonly cookie: string | undefined;
}

// https://websockets.spec.whatwg.org/#the-websocket-interface
export interface WebSocketLike {
  binaryType: BinaryType;
  readonly readyState: number;
  readonly protocol: string;
  readonly extensions: string;
  addEventListener(
    type: string,
    listener: EventListenerOrEventListenerObject | null,
    options?: boolean | AddEventListenerOptions,
  ): void;
  send(data: string | ArrayBuffer | ArrayBufferView<ArrayBuffer>): void;
  close(code?: number, reason?: string): void;
}

// https://websockets.spec.whatwg.org/#websocket-opening-handshake
export type WebSocketConnect = (
  url: string,
  handshake: WebSocketHandshake,
) => WebSocketLike;

// https://websockets.spec.whatwg.org/#data-frames
export type WebsocketMessage =
  | { tag: "text"; val: string }
  | { tag: "binary"; val: Uint8Array };

// https://websockets.spec.whatwg.org/#websocket-opening-handshake
interface WebsocketOpen {
  protocol?: string;
  extensions: string;
  setCookie: string[];
}

export type WebsocketOutcome =
  | { tag: "ok"; val: WebsocketOpen }
  | { tag: "err"; val: FetchError };

// https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-setFileInputFiles
export type FileReadError =
  | { tag: "not-found"; val: string }
  | { tag: "failed"; val: string };

export type FileReadOutcome =
  | { tag: "ok"; val: Array<[string, Uint8Array]> }
  | { tag: "err"; val: FileReadError };

// https://w3c.github.io/webdriver-bidi/#command-webExtension-install
export interface ExtensionFiles {
  files: Array<[string, Uint8Array]>;
  rootPathForId: string;
}

export type ExtensionReadOutcome =
  | { tag: "ok"; val: ExtensionFiles }
  | { tag: "err"; val: FileReadError };

export interface PromptRequest {
  frame: bigint;
  kind: PromptKind;
  message: string;
  defaultValue?: string;
}

export type PromptHandler = (prompt: PromptRequest) => PromptOutcome;

export interface WitCookie {
  name: string;
  value: string;
  domain: string;
  path: string;
  expires?: bigint;
  hostOnly: boolean;
  secure: boolean;
  httpOnly: boolean;
  sameSite: string;
  partitionKey?: string;
}

export interface WitStorageEntry {
  key: string;
  value: string;
}

export interface WitOriginStorage {
  origin: string;
  entries: WitStorageEntry[];
}

export interface WitStorageState {
  cookies: WitCookie[];
  localStorage: WitOriginStorage[];
  indexedDb: WitOriginStorage[];
}

export type WitHistoryEntry =
  | { tag: "remote"; val: string }
  | { tag: "local"; val: [string, string] };

export interface WitTabState {
  url: string;
  history: WitHistoryEntry[];
  historyIndex: number;
  sessionStorage: WitOriginStorage[];
}

export type RawHistoryHandling = "push" | "replace";

export type RawGotoOutcome = "cross-document" | "fragment";

export type ConsoleLevel =
  | "log"
  | "debug"
  | "info"
  | "warning"
  | "error"
  | "assert"
  | "trace"
  | "dir"
  | "dir-xml"
  | "table"
  | "start-group"
  | "start-group-collapsed"
  | "end-group"
  | "clear"
  | "count"
  | "time-log"
  | "time-end";

export interface ScriptException {
  text: string;
  filename: string;
  line: number;
  column: number;
}

export interface NavigationStart {
  url: string;
  replace: boolean;
  pending: boolean;
}

export type FrameEventType =
  | { tag: "navigated"; val: string }
  // https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationStarted
  | { tag: "navigation-began"; val: string }
  | { tag: "navigation-started"; val: NavigationStart }
  | { tag: "history-updated"; val: [string, string | undefined, RawHistoryHandling] }
  | { tag: "history-traversal"; val: number }
  | { tag: "frame-added"; val: string }
  | { tag: "frame-removed" }
  | { tag: "load" }
  | { tag: "document-opened" }
  | { tag: "timer"; val: bigint }
  | { tag: "fetch"; val: number }
  | { tag: "fetch-failed" }
  | { tag: "script-failed" }
  | { tag: "dom-content-loaded" }
  | { tag: "load-stopped" }
  | { tag: "console"; val: [ConsoleLevel, string] }
  | { tag: "exception-thrown"; val: ScriptException }
  | { tag: "binding"; val: [string, string] }
  | { tag: "window-opened"; val: bigint }
  | { tag: "navigation-failed"; val: string };

export interface FrameEvent {
  frame: bigint;
  event: FrameEventType;
}

export interface FrameInfo {
  id: bigint;
  parent?: bigint;
  url: string;
}

export interface ContentSize {
  width: number;
  height: number;
}

export interface DomRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface ScreenshotClip {
  x: number;
  y: number;
  width: number;
  height: number;
}

export type WitScreenshotFormat =
  | { tag: "png" }
  | { tag: "jpeg"; val: number };

export interface RawScreenshotRequest {
  frame: bigint;
  width: number;
  height: number;
  clip?: ScreenshotClip;
  format: WitScreenshotFormat;
  omitBackground: boolean;
}

export type ScreenshotFormat =
  | { tag: "png" }
  | { tag: "jpeg"; quality?: number };

export interface ScreenshotRequest {
  frame?: bigint | number;
  width: number;
  height: number;
  clip?: ScreenshotClip;
  format?: ScreenshotFormat;
  omitBackground?: boolean;
}

export interface NodeHandle {
  frame: bigint;
  node: bigint;
  documentGeneration: bigint;
}

export type DomError =
  | { tag: "stale" }
  | { tag: "missing" }
  | { tag: "failed"; val: string };

export class DomNodeError extends Data.TaggedError("DomNodeError")<{
  readonly code: "stale" | "missing" | "failed";
  readonly reason: string | undefined;
}> {
  constructor(payload: DomError) {
    super({
      code: payload.tag,
      reason: payload.tag === "failed" ? payload.val : undefined,
    });
    this.message =
      payload.tag === "stale"
        ? "node handle is stale"
        : payload.tag === "missing"
          ? "node is missing"
          : `node lookup failed: ${payload.val}`;
  }
}

export type AxPropertyValue =
  | { tag: "flag"; val: boolean }
  | { tag: "integer"; val: bigint }
  | { tag: "number"; val: number }
  | { tag: "text"; val: string }
  | { tag: "nodes"; val: BigUint64Array };

export interface AxProperty {
  name: string;
  value: AxPropertyValue;
}

export interface AxNode {
  handle: NodeHandle;
  ignored: boolean;
  role: string;
  name?: string;
  description?: string;
  value?: string;
  properties: AxProperty[];
  parent?: NodeHandle;
  children: NodeHandle[];
}

export interface AxTree {
  root?: NodeHandle;
  nodes: AxNode[];
  truncated: boolean;
  mutationEpoch: bigint;
}

export interface AxTreeOptions {
  root?: NodeHandle;
  includeIgnored: boolean;
  includeText: boolean;
  maxNodes: number;
  includeFrames: boolean;
}

export interface NodeState {
  nodeType: number;
  tagName: string;
  namespace: string;
  connected: boolean;
  inShadowTree: boolean;
  hasShadowRoot: boolean;
  visible: boolean;
  enabled: boolean;
  editable: boolean;
  focusable: boolean;
  focused: boolean;
  value?: string;
  checked?: boolean;
  indeterminate?: boolean;
  selected?: boolean;
  invalid: boolean;
}

export interface PointerEventPayload {
  x: number;
  y: number;
  button: number;
  modifiers?: number;
}

export interface WheelEventPayload {
  x: number;
  y: number;
  deltaX: number;
  deltaY: number;
  modifiers?: number;
}

export interface KeyEventPayload {
  key: string;
  modifiers?: number;
}

export type KeyInput = KeyEventPayload | string;

export type InputEvent =
  | { tag: "pointer-move"; val: PointerEventPayload }
  | { tag: "pointer-down"; val: PointerEventPayload }
  | { tag: "pointer-up"; val: PointerEventPayload }
  | { tag: "double-click"; val: PointerEventPayload }
  | { tag: "touch-start"; val: PointerEventPayload }
  | { tag: "touch-move"; val: PointerEventPayload }
  | { tag: "touch-end"; val: PointerEventPayload }
  | { tag: "touch-cancel"; val: PointerEventPayload }
  | { tag: "wheel"; val: WheelEventPayload }
  | { tag: "key-down"; val: KeyInput }
  | { tag: "key-up"; val: KeyInput }
  | { tag: "insert-text"; val: string };

export interface RawPointerEvent {
  x: number;
  y: number;
  button: number;
  modifiers: number;
}

export interface RawWheelEvent {
  x: number;
  y: number;
  deltaX: number;
  deltaY: number;
  modifiers: number;
}

export interface RawKeyEvent {
  key: string;
  modifiers: number;
}

export type RawInputEvent =
  | { tag: "pointer-move"; val: RawPointerEvent }
  | { tag: "pointer-down"; val: RawPointerEvent }
  | { tag: "pointer-up"; val: RawPointerEvent }
  | { tag: "double-click"; val: RawPointerEvent }
  | { tag: "touch-start"; val: RawPointerEvent }
  | { tag: "touch-move"; val: RawPointerEvent }
  | { tag: "touch-end"; val: RawPointerEvent }
  | { tag: "touch-cancel"; val: RawPointerEvent }
  | { tag: "wheel"; val: RawWheelEvent }
  | { tag: "key-down"; val: RawKeyEvent }
  | { tag: "key-up"; val: RawKeyEvent }
  | { tag: "insert-text"; val: string };

export interface UploadFile {
  name: string;
  data: Uint8Array;
  mimeType: string;
  lastModified: bigint;
}

export interface RenderedFrame {
  width: number;
  height: number;
  rgba: Uint8Array;
}

export interface RenderedPatch {
  x: number;
  y: number;
  width: number;
  height: number;
  rgba: Uint8Array;
}

export interface RenderedDelta {
  width: number;
  height: number;
  fullFrame: boolean;
  scrollDx: number;
  scrollDy: number;
  patches: RenderedPatch[];
}

export type RawIdentitySpec =
  | { tag: "tinybrowser" }
  | { tag: "chrome" }
  | { tag: "custom"; val: string };

export type Identity = "tinybrowser" | "chrome" | { userAgent: string };

export interface RawOpenedTab {
  id: bigint;
  opener?: bigint;
  tab: RawTab;
}

export interface RawUserContext extends Partial<Disposable> {
  id(): string;
  tabIds(): BigUint64Array;
  bindTab(id: bigint): RawTab;
  close(): void;
  createTab(): RawTab;
  userAgent(): string;
  getCookies(): WitCookie[];
  setCookie(url: string, header: string): boolean;
  deleteCookies(): void;
  localStorage(origin: string): WitStorageEntry[];
  clearLocalStorage(origin: string): void;
  exportStorageState(): WitStorageState;
  importStorageState(state: WitStorageState): void;
  addPreloadScript(script: string): bigint;
  removePreloadScript(id: bigint): void;
  clearCache(): void;
  setCacheDisabled(disabled: boolean): void;
  triggerExtensionAction(id: string, tab: bigint): RawTab | undefined;
  takeOpenedTabs(): RawOpenedTab[];
  takeClosedTabs(): BigUint64Array;
}

export interface RawUserContextOptions {
  identity?: RawIdentitySpec;
  timeZone?: string;
}

export interface RawTab extends Partial<Disposable> {
  setContent(html: string, url: string): void;
  navigate(url: string): RawGotoOutcome;
  traverseHistory(delta: number): boolean;
  reload(): void;
  canGoBack(): boolean;
  canGoForward(): boolean;
  owner(): bigint;
  url(): string;
  lastResponse(): NavigationResponse | undefined;
  addPreloadScript(script: string): bigint;
  removePreloadScript(id: bigint): void;
  addBinding(name: string): void;
  evaluate(
    expression: string,
    frame: bigint | undefined,
    timeoutMs: bigint | undefined,
  ): string;
  frames(): FrameInfo[];
  contentSize(frame: bigint): ContentSize;
  documentGeneration(frame: bigint): bigint;
  getFullAxTree(options: AxTreeOptions | undefined): AxTree;
  getPartialAxTree(node: NodeHandle): AxNode;
  nodeBox(node: NodeHandle): DomRect | undefined;
  nodeQuads(node: NodeHandle): DomRect[];
  nodeState(node: NodeHandle): NodeState;
  nodeAttributes(node: NodeHandle): Array<[string, string]>;
  scrollIntoView(node: NodeHandle): void;
  focusNode(node: NodeHandle): NodeHandle | undefined;
  hitTest(x: number, y: number): NodeHandle | undefined;
  querySelector(root: NodeHandle | undefined, selector: string): NodeHandle | undefined;
  querySelectorAll(root: NodeHandle | undefined, selector: string): NodeHandle[];
  setFileInputFiles(selector: string, files: UploadFile[], append: boolean): void;
  setExtraHttpHeaders(headers: FetchHeader[]): void;
  setBlockedUrls(patterns: string[]): void;
  stopLoading(): void;
  captureScreenshot(request: RawScreenshotRequest): Uint8Array;
  dispatchInput(event: RawInputEvent): void;
  setUserAgentOverride(value?: RawIdentitySpec): void;
  userAgent(): string;
  setViewport(width: number, height: number): void;
  setDeviceScaleFactor(value: number): void;
  deviceScaleFactor(): number;
  render(width: number, height: number): RenderedFrame;
  renderDelta(width: number, height: number): RenderedDelta;
  step(): bigint | undefined;
  events(): FrameEvent[];
  title(): string;
  text(): string;
  sessionStorage(origin: string): WitStorageEntry[];
  clearSessionStorage(origin: string): void;
  exportTabState(): WitTabState;
  importTabState(state: WitTabState): void;
  windowId(): bigint | undefined;
  windowOpener(): bigint | undefined;
  isClosed(): boolean;
  close(): void;
}

export interface RawBrowserOptions {
  profile: string;
  identity?: RawIdentitySpec;
  userAgent?: string;
  proxy?: string;
  resolve: string[];
  tlsCa: string[];
  logLevel: string;
  rendererRequestTimeoutMs?: bigint;
  serviceWorkerIdleTimeoutMs?: bigint;
  jsHeapLimitMib?: number;
  extensionTestApi: boolean;
  allowUserScripts: boolean;
}

interface RawExtensionFiles {
  files: Array<[string, Uint8Array]>;
  rootPathForId: string;
}

export type RawExtensionSource =
  | { tag: "archive"; val: Uint8Array }
  | { tag: "files"; val: RawExtensionFiles };

export type RawExtensionGrant =
  | { tag: "declared" }
  | { tag: "listed"; val: RawExtensionGrantLists };

interface RawExtensionGrantLists {
  permissions: string[];
  hostPermissions: string[];
}

export interface RawExtensionMissingPermissions {
  permissions: string[];
  hosts: string[];
}

export type RawExtensionInstallError =
  | { tag: "missing-permissions"; val: RawExtensionMissingPermissions }
  | { tag: "invalid-package"; val: string }
  | { tag: "persist"; val: string };

export type RawInstallLifetime = "persistent" | "session";


export interface RawInstalledExtension {
  id: string;
  name: string;
  version: string;
  lifetime: RawInstallLifetime;
  source: string;
}

export interface RawExtensionAction {
  extension: string;
  tab?: bigint;
  badgeText: string;
  badgeBackgroundColor?: Uint8Array;
  badgeTextColor?: Uint8Array;
  title?: string;
  popup?: string;
  enabled: boolean;
}

type RawSnapshotMode = "boot-only" | "live-tabs";

type RawInFlightIoPolicy = "fail-if-pending" | "abort-pending";

export type RawRngRestorePolicy =
  | { tag: "keep-frozen" }
  | { tag: "reseed-from-host" }
  | { tag: "set-seed"; val: bigint };

export interface RawPrepareSnapshotOptions {
  mode: RawSnapshotMode;
  inFlightIo: RawInFlightIoPolicy;
  dropRenderCaches: boolean;
}

export interface RawRestoreSnapshotOptions {
  expectedFormatVersion: number;
  rng: RawRngRestorePolicy;
  logLevel?: string;
}

interface RawInFlightIoCounts {
  fetches: number;
  websockets: number;
  fileReads: number;
  extensionReads: number;
}

interface RawSnapshotUserContext {
  id: string;
  tabs: BigUint64Array;
}

export interface RawSnapshotManifest {
  formatVersion: number;
  mode: RawSnapshotMode;
  extensionCount: number;
  fontFamilyCount: number;
  userContexts: RawSnapshotUserContext[];
  abortedIo: RawInFlightIoCounts;
}

interface RawOpenResourcesCounts {
  userContexts: number;
  tabs: number;
  cdpSessions: number;
  webdriverSessions: number;
}

interface RawFormatVersionMismatch {
  expected: number;
  actual: number;
}

export type RawSnapshotError =
  | { tag: "open-resources"; val: RawOpenResourcesCounts }
  | { tag: "in-flight-io"; val: RawInFlightIoCounts }
  | { tag: "already-frozen" }
  | { tag: "not-frozen" }
  | { tag: "no-snapshot-root" }
  | { tag: "format-version-mismatch"; val: RawFormatVersionMismatch }
  | { tag: "clock-went-backwards"; val: bigint }
  | { tag: "reseed-failed"; val: string }
  | { tag: "unsupported"; val: string }
  | { tag: "invalid-option"; val: string };

export type RawBindError =
  | { tag: "no-such-user-context"; val: string }
  | { tag: "no-such-tab"; val: bigint }
  | { tag: "frozen" };

export interface RawBrowser extends Partial<Disposable> {
  createUserContext(options: RawUserContextOptions): RawUserContext;
  createCdpSession(targetTab?: bigint): RawCdpSession;
  createWebdriverCore(wsBaseUrl?: string): RawWebDriverCore;
  installExtension(source: RawExtensionSource, grant: RawExtensionGrant): string;
  uninstallExtension(id: string): void;
  extensions(): RawInstalledExtension[];
  extensionActionView(id: string, tab?: bigint): RawExtensionAction;
  registerFont(data: Uint8Array): number;
  completeFetch(id: bigint, outcome: FetchOutcome): boolean;
  completeFileRead(id: bigint, outcome: FileReadOutcome): boolean;
  completeExtensionRead(id: bigint, outcome: ExtensionReadOutcome): boolean;
  completeWebsocket(id: bigint, outcome: WebsocketOutcome): boolean;
  receiveWebsocket(id: bigint, message: WebsocketMessage): boolean;
  closedWebsocket(
    id: bigint,
    clean: boolean,
    code: number,
    reason: string,
  ): boolean;
  step(): bigint | undefined;
  nextDeadline?(): bigint | undefined;
  cdpJsonVersion(wsHost: string): string;
  cdpJsonList(wsHost: string): string;
  cdpJsonProtocol(): string;
  prepareSnapshot?(options: RawPrepareSnapshotOptions): RawSnapshotManifest;
  unfreezeSnapshot?(): void;
  userContextIds(): string[];
  bindUserContext(id: string): RawUserContext;
}

export interface RawBrowserConstructor {
  new (options: RawBrowserOptions): RawBrowser;
}export interface RawCdpSession extends Partial<Disposable> {
  handleMessage(text: string): void;
  takeOutbound(): string[];
  nextDeadline(): bigint | undefined;
  step(): bigint | undefined;
}

export interface RawWebDriverHttpReply {
  status: number;
  body: string;
}

export type RawWebDriverClassicResult =
  | { tag: "immediate"; val: RawWebDriverHttpReply }
  | { tag: "pending"; val: bigint };

export type RawWebDriverOutbound =
  | { tag: "http"; val: [bigint, number, string] }
  | { tag: "bidi"; val: [bigint, string] }
  | { tag: "bidi-close"; val: bigint };

export interface RawWebDriverCore extends Partial<Disposable> {
  handleClassic(
    method: string,
    path: string,
    body: string,
  ): RawWebDriverClassicResult;
  hasSession(sessionId: string): boolean;
  openBidi(sessionId?: string): bigint;
  closeBidi(connectionId: bigint): void;
  handleBidi(connectionId: bigint, text: string): void;
  takeOutbound(): RawWebDriverOutbound[];
  shutdownRequested(): boolean;
  nextDeadline(): bigint | undefined;
  step(): bigint | undefined;
}

export interface WebDriverClassicReply {
  tag: "immediate";
  status: number;
  body: string;
}

export interface WebDriverClassicPending {
  tag: "pending";
  id: bigint;
}

export type WebDriverClassicResult =
  | WebDriverClassicReply
  | WebDriverClassicPending;

export interface EngineProtocol {
  createCdpSession(targetTab?: bigint): RawCdpSession;
  step(): bigint | undefined;
  cdpJsonVersion(wsHost: string): string;
  cdpJsonList(wsHost: string): string;
  cdpJsonProtocol(): string;
}

export type WebDriverCoreOutbound =
  | { tag: "http"; requestId: bigint; status: number; body: string }
  | { tag: "bidi"; connectionId: bigint; text: string }
  | { tag: "bidi-close"; connectionId: bigint };

export interface RawEngine {
  Browser: RawBrowserConstructor;
  restoreSnapshot?(options: RawRestoreSnapshotOptions): RawBrowser;
}

export interface EngineExports {
  engine: RawEngine;
  _util?: {
    stop?: () => void;
    whenIdle?: () => Promise<void>;
  };
}

export type CoreModuleLoader = (
  path: string,
) => WebAssembly.Module | Promise<WebAssembly.Module>;

export type SameSitePolicy = "Strict" | "Lax" | "None";

export interface StorageCookie {
  name: string;
  value: string;
  domain: string;
  path: string;
  expires: number;
  httpOnly: boolean;
  secure: boolean;
  sameSite: SameSitePolicy;
  hostOnly?: boolean;
  sameSiteRaw?: "Default";
  partitionKey?: string;
}

export interface StorageEntry {
  key: string;
  value: string;
}

export interface StorageOriginEntry {
  name: string;
  value: string;
}

export interface StorageOrigin {
  origin: string;
  localStorage: StorageOriginEntry[];
}

export interface IndexedDbOrigin {
  origin: string;
  entries: StorageEntry[];
}

export interface StorageState {
  cookies: StorageCookie[];
  origins: StorageOrigin[];
  indexedDB?: IndexedDbOrigin[];
}

export type HistoryEntry =
  | { tag: "remote"; val: string }
  | { tag: "local"; val: [string, string] };

export interface TabSessionStorageOrigin {
  origin: string;
  entries: StorageEntry[];
}

export interface TabState {
  url: string;
  history: HistoryEntry[];
  historyIndex: number;
  sessionStorage: TabSessionStorageOrigin[];
}

export type WaitUntil = "load" | "domcontentloaded" | "networkidle" | "quiet";

export type NavigationReason =
  | "load"
  | "domcontentloaded"
  | "networkidle"
  | "quiet"
  | "fragment"
  | "timeout"
  | "aborted"
  | "step-cap"
  | "navigation-failed";

export interface NavigationResponse {
  url: string;
  status: number;
  headers: FetchHeader[];
}

export interface NavigationResult {
  ok: boolean;
  reason: NavigationReason;
  url: string;
  steps: number;
  idleSteps: number;
  elapsedMs: number;
  error?: string;
  status?: number;
  headers?: FetchHeader[];
}

export interface StepResult {
  delayMs: number | null;
  events: FrameEvent[];
  inFlight: number;
  url: string;
  settled: boolean;
}

export interface BudgetOptions {
  timeout?: Duration.Input;
  maxSteps?: number;
  maxIdleSteps?: number;
}

export class StateConversionError extends Data.TaggedError("StateConversionError")<{
  readonly path: string;
  readonly detail: string;
}> {
  constructor(path: string, detail: string) {
    super({ path, detail });
    this.message = `${path}: ${detail}`;
  }
}

export class BrowserDisposedError extends Data.TaggedError("BrowserDisposedError")<{
  readonly what: string;
}> {
  constructor(what: string) {
    super({ what });
    this.message = `${what} is disposed`;
  }
}

const nativeDispose: symbol | undefined = Symbol.dispose;

export const resourceDispose: typeof Symbol.dispose = (nativeDispose ??
  Symbol.for("dispose")) as typeof Symbol.dispose;
