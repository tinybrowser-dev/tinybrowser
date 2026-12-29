import type {
  AxNode,
  AxTree,
  AxTreeOptions,
  ContentSize,
  CoreModuleLoader,
  DomError,
  DomRect,
  EngineExports,
  FetchHeader,
  FetchOutcome,
  FetchRequest,
  FrameEvent,
  FrameInfo,
  LogLevel,
  NavigationResponse,
  NodeHandle,
  NodeState,
  PromptKind,
  PromptOutcome,
  RawUserContext,
  RawUserContextOptions,
  RawBrowser,
  RawBrowserOptions,
  RawCdpSession,
  RawEngine,
  RawExtensionGrant,
  RawExtensionInstallError,
  RawExtensionSource,
  RawGotoOutcome,
  RawIdentitySpec,
  RawInputEvent,
  RawExtensionAction,
  RawInstalledExtension,
  RawOpenedTab,
  RawScreenshotRequest,
  RawTab,
  RawWebDriverCore,
  RenderedDelta,
  RenderedFrame,
  UploadFile,
  WitCookie,
  WitHistoryEntry,
  WitStorageEntry,
  WitStorageState,
  WitTabState,
} from "../src/types";
import type { Instantiate } from "../src/instantiate";
import { resourceDispose } from "../src/types";

function identityUserAgent(identity: RawIdentitySpec | undefined): string {
  if (identity === undefined) return "tinybrowser";
  switch (identity.tag) {
    case "tinybrowser":
      return "tinybrowser";
    case "chrome":
      return "Chrome";
    case "custom":
      return identity.val;
  }
}

export interface MockScenario {
  network?: boolean;
  neverLoad?: boolean;
  navigationError?: string;
  stepDelay?: bigint;
  htmlText?: string;
  staleEvents?: boolean;
  gotoFragment?: boolean;
  response?: { status: number; headers: FetchHeader[] };
  extensionInstallError?: RawExtensionInstallError;
  prompt?: {
    kind: PromptKind;
    message: string;
    defaultValue?: string;
  };
}

export interface MockState {
  scenario: MockScenario;
  browsers: MockBrowser[];
  browserOptions: RawBrowserOptions[];
  contexts: MockUserContext[];
  tabs: MockTab[];
  fonts: Uint8Array[];
  completions: Array<{ id: bigint; outcome: FetchOutcome }>;
  startFetchCalls: FetchRequest[];
  cancelFetchCalls: bigint[];
  startFetch: ((request: FetchRequest) => boolean) | undefined;
  cancelFetch: ((id: bigint) => void) | undefined;
  log: ((level: LogLevel, message: string) => void) | undefined;
  logCalls: Array<{ level: LogLevel; message: string }>;
  stopCalls: number;
  nextFetchId: bigint;
  nextOwner: bigint;
  evaluateCalls: Array<{ source: string; timeoutMs: bigint }>;
  renderCalls: number;
  reloadCalls: number;
  traverseHistoryCalls: number[];
  importedStorageStates: WitStorageState[];
  importedTabStates: WitTabState[];
  contextInitScripts: string[];
  tabInitScripts: string[];
  initScriptId: bigint;
  contextInitScriptIds: Map<bigint, string>;
  tabInitScriptIds: Map<bigint, string>;
  bindingNames: string[];
  extensions: RawInstalledExtension[];
  inputEvents: RawInputEvent[];
  evalInCalls: Array<{ frame: bigint; source: string }>;
  evaluateInCalls: Array<{
    frame: bigint;
    source: string;
    timeoutMs: bigint;
  }>;
  fullAXTreeCalls: Array<AxTreeOptions | undefined>;
  fullAXTreeValue: AxTree;
  axNodeValue: AxNode | undefined;
  nodeBoxValue: DomRect | undefined;
  nodeQuadsValue: DomRect[];
  nodeStateValue: NodeState | undefined;
  nodeAttributesValue: Array<[string, string]>;
  focusNodeValue: NodeHandle | undefined;
  hitTestValue: NodeHandle | undefined;
  querySelectorValue: NodeHandle | undefined;
  querySelectorAllValue: NodeHandle[];
  queryCalls: Array<{ root: NodeHandle | undefined; selector: string }>;
  scrollCalls: NodeHandle[];
  domError: DomError | undefined;
  framesValue: FrameInfo[];
  contentSizeValue: ContentSize;
  generationValue: bigint;
  fileInputs: Array<{
    selector: string;
    files: UploadFile[];
    append: boolean;
  }>;
  extraHeaders: FetchHeader[];
  blockedUrls: string[];
  stopLoadingCalls: number;
  cacheCleared: number;
  cacheDisabled: boolean | undefined;
  screenshotRequests: RawScreenshotRequest[];
  screenshotResult: Uint8Array;
  openedTabs: RawOpenedTab[];
  closedTabs: bigint[];
  userPrompt:
    | ((
        frame: bigint,
        kind: PromptKind,
        message: string,
        defaultValue: string | undefined,
      ) => PromptOutcome)
    | undefined;
  promptCalls: Array<{
    frame: bigint;
    kind: PromptKind;
    message: string;
    defaultValue: string | undefined;
  }>;
  completeFetchResult: boolean;
  gotoSawPendingEvents: boolean;
}

export class MockTab implements RawTab {
  readonly state: MockState;
  readonly ownerValue: bigint;
  readonly #events: FrameEvent[] = [];
  readonly #sessionStorage = new Map<string, WitStorageEntry[]>();
  #url: string;
  #title = "Mock Tab";
  #text: string;
  #userAgent = "tinybrowser";
  #history: WitHistoryEntry[];
  #historyIndex = 0;
  #pendingFetchId: bigint | undefined;
  #pendingFetchIsPage = false;
  #fetchCompleted = false;
  #loadEmitted = false;
  #navigationErrorPending: string | undefined;
  #lastResponse: NavigationResponse | undefined;
  readonly #windowId: bigint;
  #windowOpener: bigint | undefined;
  #closed = false;

  constructor(state: MockState, url: string, html: string) {
    this.state = state;
    this.ownerValue = state.nextOwner;
    state.nextOwner += 1n;
    this.#windowId = this.ownerValue;
    this.#url = url;
    this.#text = html;
    this.#history = [{ tag: "remote", val: url }];
    if (state.scenario.staleEvents === true) {
      this.#events.push({ frame: 0n, event: { tag: "dom-content-loaded" } });
      this.#events.push({ frame: 0n, event: { tag: "load" } });
    }
  }

  setContent(html: string, url: string): void {
    this.#url = url;
    this.#text = html.length === 0 ? (this.state.scenario.htmlText ?? "") : html;
    this.#lastResponse = undefined;
    this.#events.push({ frame: 0n, event: { tag: "navigated", val: url } });
    this.#loadEmitted = false;
    this.#history = [{ tag: "remote", val: url }];
    this.#historyIndex = 0;
  }

  navigate(url: string): RawGotoOutcome {
    if (this.#events.length > 0) this.state.gotoSawPendingEvents = true;
    if (this.state.scenario.gotoFragment === true) {
      this.#url = url;
      this.#history.push({ tag: "remote", val: url });
      this.#historyIndex = this.#history.length - 1;
      this.#events.push({
        frame: 0n,
        event: { tag: "history-updated", val: [url, undefined, "push"] },
      });
      return "fragment";
    }
    this.#url = url;
    this.#text = this.state.scenario.htmlText ?? "mock document";
    this.#recordResponse(url);
    this.#events.push({ frame: 0n, event: { tag: "navigated", val: url } });
    this.#loadEmitted = false;
    this.#history = this.#history.slice(0, this.#historyIndex + 1);
    this.#history.push({ tag: "remote", val: url });
    this.#historyIndex = this.#history.length - 1;

    if (this.state.scenario.navigationError !== undefined) {
      this.#navigationErrorPending = this.state.scenario.navigationError;
      return "cross-document";
    }
    if (this.state.scenario.network === true) this.#startFetch();
    return "cross-document";
  }

  traverseHistory(delta: number): boolean {
    this.state.traverseHistoryCalls.push(delta);
    if (delta < 0) {
      if (this.#historyIndex <= 0) return false;
      this.#historyIndex -= 1;
    } else if (delta > 0) {
      if (this.#historyIndex >= this.#history.length - 1) return false;
      this.#historyIndex += 1;
    } else {
      return false;
    }
    this.#restoreHistoryUrl();
    return true;
  }

  reload(): void {
    this.state.reloadCalls += 1;
    const entry = this.#history[this.#historyIndex];
    if (entry === undefined) return;
    if (entry.tag === "remote") {
      this.#url = entry.val;
      this.#text = this.state.scenario.htmlText ?? "mock document";
    } else {
      this.#url = entry.val[0];
      this.#text =
        entry.val[1].length === 0
          ? (this.state.scenario.htmlText ?? "")
          : entry.val[1];
    }
    this.#recordResponse(this.#url);
    this.#events.push({ frame: 0n, event: { tag: "navigated", val: this.#url } });
    this.#loadEmitted = false;
    if (this.state.scenario.network === true) this.#startFetch();
  }

  canGoBack(): boolean {
    return this.#historyIndex > 0;
  }

  canGoForward(): boolean {
    return this.#historyIndex < this.#history.length - 1;
  }

  owner(): bigint {
    return this.ownerValue;
  }

  url(): string {
    return this.#url;
  }

  title(): string {
    return this.#title;
  }

  text(): string {
    return this.#text;
  }

  evaluate(
    expression: string,
    frame: bigint | undefined,
    timeoutMs: bigint | undefined,
  ): string {
    if (timeoutMs === undefined) {
      if (frame === undefined) {
        const prompt = this.state.scenario.prompt;
        if (prompt !== undefined && this.state.userPrompt !== undefined) {
          const outcome = this.state.userPrompt(
            0n,
            prompt.kind,
            prompt.message,
            prompt.defaultValue,
          );
          return JSON.stringify(outcome);
        }
        return expression;
      }
      this.state.evalInCalls.push({ frame, source: expression });
      return expression;
    }
    if (frame === undefined) {
      this.state.evaluateCalls.push({ source: expression, timeoutMs });
      return expression;
    }
    this.state.evaluateInCalls.push({
      frame,
      source: expression,
      timeoutMs,
    });
    return expression;
  }

  frames(): FrameInfo[] {
    return this.state.framesValue;
  }

  contentSize(frame: bigint): ContentSize {
    this.#throwDom();
    void frame;
    return this.state.contentSizeValue;
  }

  documentGeneration(frame: bigint): bigint {
    this.#throwDom();
    void frame;
    return this.state.generationValue;
  }

  getFullAxTree(options: AxTreeOptions | undefined): AxTree {
    this.state.fullAXTreeCalls.push(options);
    return this.state.fullAXTreeValue;
  }

  getPartialAxTree(node: NodeHandle): AxNode {
    this.#throwDom();
    void node;
    if (this.state.axNodeValue === undefined) {
      throw new Error("mock axNodeValue is not configured");
    }
    return this.state.axNodeValue;
  }

  nodeBox(node: NodeHandle): DomRect | undefined {
    this.#throwDom();
    void node;
    return this.state.nodeBoxValue;
  }

  nodeQuads(node: NodeHandle): DomRect[] {
    this.#throwDom();
    void node;
    return this.state.nodeQuadsValue;
  }

  nodeState(node: NodeHandle): NodeState {
    this.#throwDom();
    void node;
    if (this.state.nodeStateValue === undefined) {
      throw new Error("mock nodeStateValue is not configured");
    }
    return this.state.nodeStateValue;
  }

  nodeAttributes(node: NodeHandle): Array<[string, string]> {
    this.#throwDom();
    void node;
    return this.state.nodeAttributesValue;
  }

  scrollIntoView(node: NodeHandle): void {
    this.#throwDom();
    this.state.scrollCalls.push(node);
  }

  focusNode(node: NodeHandle): NodeHandle | undefined {
    this.#throwDom();
    void node;
    return this.state.focusNodeValue;
  }

  hitTest(x: number, y: number): NodeHandle | undefined {
    void x;
    void y;
    return this.state.hitTestValue;
  }

  querySelector(
    root: NodeHandle | undefined,
    selector: string,
  ): NodeHandle | undefined {
    this.#throwDom();
    this.state.queryCalls.push({ root, selector });
    return this.state.querySelectorValue;
  }

  querySelectorAll(
    root: NodeHandle | undefined,
    selector: string,
  ): NodeHandle[] {
    this.#throwDom();
    this.state.queryCalls.push({ root, selector });
    return this.state.querySelectorAllValue;
  }

  setFileInputFiles(
    selector: string,
    files: UploadFile[],
    append: boolean,
  ): void {
    this.state.fileInputs.push({ selector, files, append });
  }

  setExtraHttpHeaders(headers: FetchHeader[]): void {
    this.state.extraHeaders = headers;
  }

  setBlockedUrls(patterns: string[]): void {
    this.state.blockedUrls = patterns;
  }

  stopLoading(): void {
    this.state.stopLoadingCalls += 1;
  }

  captureScreenshot(request: RawScreenshotRequest): Uint8Array {
    this.state.screenshotRequests.push(request);
    return this.state.screenshotResult;
  }

  dispatchInput(event: RawInputEvent): void {
    this.state.inputEvents.push(event);
  }

  windowId(): bigint | undefined {
    return this.#windowId;
  }

  windowOpener(): bigint | undefined {
    return this.#windowOpener;
  }

  isClosed(): boolean {
    return this.#closed;
  }


  setUserAgentOverride(value?: RawIdentitySpec): void {
    this.#userAgent = identityUserAgent(value);
  }

  userAgent(): string {
    return this.#userAgent;
  }

  setViewport(_width: number, _height: number): void {}

  setDeviceScaleFactor(_value: number): void {}

  deviceScaleFactor(): number {
    return 1;
  }

  render(width: number, height: number): RenderedFrame {
    this.state.renderCalls += 1;
    return {
      width,
      height,
      rgba: new Uint8Array(width * height * 4),
    };
  }

  renderDelta(width: number, height: number): RenderedDelta {
    this.state.renderCalls += 1;
    return {
      width,
      height,
      fullFrame: true,
      scrollDx: 0,
      scrollDy: 0,
      patches: [
        {
          x: 0,
          y: 0,
          width,
          height,
          rgba: new Uint8Array(width * height * 4),
        },
      ],
    };
  }

  step(): bigint | undefined {
    if (this.#navigationErrorPending !== undefined) {
      const message = this.#navigationErrorPending;
      this.#navigationErrorPending = undefined;
      this.#events.push({
        frame: 0n,
        event: { tag: "navigation-failed", val: message },
      });
      return this.state.scenario.stepDelay;
    }

    if (this.state.scenario.neverLoad === true) {
      return this.state.scenario.stepDelay ?? 0n;
    }

    if (this.#pendingFetchId !== undefined && !this.#fetchCompleted) {
      return undefined;
    }

    if (this.#pendingFetchId !== undefined) {
      const pageFetch = this.#pendingFetchIsPage;
      this.#pendingFetchId = undefined;
      this.#pendingFetchIsPage = false;
      if (pageFetch) return this.state.scenario.stepDelay;
      this.#emitLifecycle();
      return 0n;
    }

    if (!this.#loadEmitted) {
      this.#emitLifecycle();
      return 0n;
    }

    return this.state.scenario.stepDelay;
  }

  events(): FrameEvent[] {
    return this.#events.splice(0, this.#events.length);
  }

  sessionStorage(origin: string): WitStorageEntry[] {
    const entries = this.#sessionStorage.get(origin) ?? [];
    return entries.map(({ key, value }) => ({ key, value }));
  }

  clearSessionStorage(origin: string): void {
    this.#sessionStorage.delete(origin);
  }

  exportTabState(): WitTabState {
    return {
      url: this.#url,
      history: this.#history.map((entry) =>
        entry.tag === "remote"
          ? { tag: "remote", val: entry.val }
          : { tag: "local", val: [entry.val[0], entry.val[1]] },
      ),
      historyIndex: this.#historyIndex,
      sessionStorage: [...this.#sessionStorage].map(([origin, entries]) => ({
        origin,
        entries: entries.map(({ key, value }) => ({ key, value })),
      })),
    };
  }

  importTabState(state: WitTabState): void {
    this.state.importedTabStates.push(state);
    this.#url = state.url;
    this.#history = state.history;
    this.#historyIndex = state.historyIndex;
    this.#sessionStorage.clear();
    for (const origin of state.sessionStorage) {
      this.#sessionStorage.set(origin.origin, origin.entries);
    }
  }

  lastResponse(): NavigationResponse | undefined {
    if (this.#lastResponse === undefined) return undefined;
    return {
      url: this.#lastResponse.url,
      status: this.#lastResponse.status,
      headers: this.#lastResponse.headers.map((header) => ({ ...header })),
    };
  }

  addPreloadScript(script: string): bigint {
    const id = this.state.initScriptId;
    this.state.initScriptId += 1n;
    this.state.tabInitScripts.push(script);
    this.state.tabInitScriptIds.set(id, script);
    return id;
  }

  removePreloadScript(id: bigint): void {
    const script = this.state.tabInitScriptIds.get(id);
    if (script === undefined) return;
    this.state.tabInitScriptIds.delete(id);
    const index = this.state.tabInitScripts.indexOf(script);
    if (index >= 0) this.state.tabInitScripts.splice(index, 1);
  }

  addBinding(name: string): void {
    this.state.bindingNames.push(name);
  }

  close(): void {
    this.#closed = true;
    this.state.closedTabs.push(this.#windowId);
  }

  receiveFetch(id: bigint): boolean {
    if (this.#pendingFetchId !== id) return false;
    this.#fetchCompleted = true;
    return true;
  }

  startPageFetch(): void {
    this.#startFetch(true);
  }

  [resourceDispose](): void {}

  #throwDom(): void {
    const payload = this.state.domError;
    if (payload === undefined) return;
    const error = new Error("mock dom error");
    Object.defineProperty(error, "payload", {
      value: payload,
      enumerable: false,
    });
    throw error;
  }

  #emitLifecycle(): void {
    this.#loadEmitted = true;
    this.#text = this.state.scenario.htmlText ?? "mock document";
    this.#events.push({ frame: 0n, event: { tag: "dom-content-loaded" } });
    this.#events.push({ frame: 0n, event: { tag: "load" } });
  }

  #startFetch(page = false): void {
    const id = this.state.nextFetchId;
    this.state.nextFetchId += 1n;
    this.#pendingFetchId = id;
    this.#pendingFetchIsPage = page;
    this.#fetchCompleted = false;
    const request: FetchRequest = {
      id,
      owner: this.ownerValue,
      method: "GET",
      url: this.#url,
      headers: [{ name: "accept", value: "text/html" }],
      maxBodyBytes: 1_000_000n,
    };
    this.state.startFetchCalls.push(request);
    const started =
      this.state.startFetch === undefined
        ? false
        : this.state.startFetch(request);
    if (!started) {
      this.#pendingFetchId = undefined;
      this.#pendingFetchIsPage = false;
      this.#fetchCompleted = true;
    }
  }

  #restoreHistoryUrl(): void {
    const entry = this.#history[this.#historyIndex];
    if (entry === undefined) return;
    this.#url = entry.tag === "remote" ? entry.val : entry.val[1];
    this.#recordResponse(this.#url);
    this.#events.push({ frame: 0n, event: { tag: "navigated", val: this.#url } });
    this.#loadEmitted = false;
  }

  #recordResponse(url: string): void {
    const response = this.state.scenario.response;
    this.#lastResponse =
      response === undefined
        ? undefined
        : {
            url,
            status: response.status,
            headers: response.headers.map((header) => ({ ...header })),
          };
  }
}

function bindFailure(payload: unknown): Error {
  const error = new Error("mock bind error");
  Object.defineProperty(error, "payload", { value: payload, enumerable: false });
  return error;
}

export class MockUserContext implements RawUserContext {
  readonly state: MockState;
  readonly timeZone: string | undefined;
  readonly idValue: string;
  readonly ownTabs: MockTab[] = [];
  closed = false;
  readonly #userAgent: string;
  readonly #cookies: WitCookie[] = [];
  readonly #localStorage = new Map<string, WitStorageEntry[]>();
  readonly #indexedDb = new Map<string, WitStorageEntry[]>();

  constructor(state: MockState, options: RawUserContextOptions = {}) {
    this.state = state;
    this.timeZone = options.timeZone;
    this.#userAgent = identityUserAgent(options.identity);
    this.idValue = `mock-context-${state.contexts.length + 1}`;
    state.contexts.push(this);
  }

  id(): string {
    return this.idValue;
  }

  tabIds(): BigUint64Array {
    return BigUint64Array.from(
      this.ownTabs.filter((tab) => !tab.isClosed()).map((tab) => tab.ownerValue),
    );
  }

  bindTab(id: bigint): RawTab {
    const tab = this.ownTabs.find(
      (candidate) => candidate.ownerValue === id && !candidate.isClosed(),
    );
    if (tab === undefined) throw bindFailure({ tag: "no-such-tab", val: id });
    return tab;
  }

  close(): void {
    if (this.closed) throw new Error("user context is closed");
    this.closed = true;
    for (const tab of this.ownTabs) {
      if (!tab.isClosed()) tab.close();
    }
  }

  userAgent(): string {
    return this.#userAgent;
  }

  createTab(): RawTab {
    const tab = new MockTab(this.state, "about:blank", "");
    this.state.tabs.push(tab);
    this.ownTabs.push(tab);
    return tab;
  }

  getCookies(): WitCookie[] {
    return this.#cookies.map((cookie) => ({ ...cookie }));
  }

  setCookie(_url: string, _header: string): boolean {
    return true;
  }

  deleteCookies(): void {
    this.#cookies.length = 0;
  }

  localStorage(origin: string): WitStorageEntry[] {
    const entries = this.#localStorage.get(origin) ?? [];
    return entries.map(({ key, value }) => ({ key, value }));
  }

  clearLocalStorage(origin: string): void {
    this.#localStorage.delete(origin);
  }

  exportStorageState(): WitStorageState {
    return {
      cookies: this.#cookies.map((cookie) => ({ ...cookie })),
      localStorage: [...this.#localStorage].map(([origin, entries]) => ({
        origin,
        entries: entries.map(({ key, value }) => ({ key, value })),
      })),
      indexedDb: [...this.#indexedDb].map(([origin, entries]) => ({
        origin,
        entries: entries.map(({ key, value }) => ({ key, value })),
      })),
    };
  }

  importStorageState(state: WitStorageState): void {
    this.state.importedStorageStates.push(state);
    this.#cookies.length = 0;
    this.#cookies.push(...state.cookies);
    this.#localStorage.clear();
    for (const origin of state.localStorage) {
      this.#localStorage.set(origin.origin, origin.entries);
    }
    this.#indexedDb.clear();
    for (const origin of state.indexedDb) {
      this.#indexedDb.set(origin.origin, origin.entries);
    }
  }

  addPreloadScript(script: string): bigint {
    const id = this.state.initScriptId;
    this.state.initScriptId += 1n;
    this.state.contextInitScripts.push(script);
    this.state.contextInitScriptIds.set(id, script);
    return id;
  }

  removePreloadScript(id: bigint): void {
    const script = this.state.contextInitScriptIds.get(id);
    if (script === undefined) return;
    this.state.contextInitScriptIds.delete(id);
    const index = this.state.contextInitScripts.indexOf(script);
    if (index >= 0) this.state.contextInitScripts.splice(index, 1);
  }

  clearCache(): void {
    this.state.cacheCleared += 1;
  }

  setCacheDisabled(disabled: boolean): void {
    this.state.cacheDisabled = disabled;
  }

  lastTriggeredExtension: { id: string; tab: bigint } | undefined;

  triggerExtensionAction(id: string, tab: bigint): RawTab | undefined {
    this.lastTriggeredExtension = { id, tab };
    if (!this.state.extensions.some((extension) => extension.id === id)) {
      return undefined;
    }
    return new MockTab(
      this.state,
      `chrome-extension://${id}/popup.html`,
      "<title>Mock Popup</title>",
    );
  }

  takeOpenedTabs(): RawOpenedTab[] {
    return this.state.openedTabs.splice(0, this.state.openedTabs.length);
  }

  takeClosedTabs(): BigUint64Array {
    return new BigUint64Array(
      this.state.closedTabs.splice(0, this.state.closedTabs.length),
    );
  }

  [resourceDispose](): void {}
}

export function createMockState(scenario: MockScenario = {}): MockState {
  return {
    scenario,
    browsers: [],
    browserOptions: [],
    contexts: [],
    tabs: [],
    fonts: [],
    completions: [],
    startFetchCalls: [],
    cancelFetchCalls: [],
    startFetch: undefined,
    cancelFetch: undefined,
    log: undefined,
    logCalls: [],
    stopCalls: 0,
    nextFetchId: 1n,
    nextOwner: 1n,
    evaluateCalls: [],
    renderCalls: 0,
    reloadCalls: 0,
    traverseHistoryCalls: [],
    importedStorageStates: [],
    importedTabStates: [],
    contextInitScripts: [],
    tabInitScripts: [],
    initScriptId: 1n,
    contextInitScriptIds: new Map(),
    tabInitScriptIds: new Map(),
    bindingNames: [],
    extensions: [],
    inputEvents: [],
    evalInCalls: [],
    evaluateInCalls: [],
    fullAXTreeCalls: [],
    fullAXTreeValue: {
      nodes: [],
      truncated: false,
      mutationEpoch: 0n,
    },
    axNodeValue: undefined,
    nodeBoxValue: undefined,
    nodeQuadsValue: [],
    nodeStateValue: undefined,
    nodeAttributesValue: [],
    focusNodeValue: undefined,
    hitTestValue: undefined,
    querySelectorValue: undefined,
    querySelectorAllValue: [],
    queryCalls: [],
    scrollCalls: [],
    domError: undefined,
    framesValue: [{ id: 0n, url: "about:blank" }],
    contentSizeValue: { width: 0, height: 0 },
    generationValue: 1n,
    fileInputs: [],
    extraHeaders: [],
    blockedUrls: [],
    stopLoadingCalls: 0,
    cacheCleared: 0,
    cacheDisabled: undefined,
    screenshotRequests: [],
    screenshotResult: new Uint8Array([137, 80, 78, 71]),
    openedTabs: [],
    closedTabs: [],
    userPrompt: undefined,
    promptCalls: [],
    completeFetchResult: false,
    gotoSawPendingEvents: false,
  };
}

export class MockBrowser implements RawBrowser {
  readonly state: MockState;

  constructor(state: MockState, options: RawBrowserOptions) {
    this.state = state;
    state.browsers.push(this);
    state.browserOptions.push(options);
  }

  createUserContext(options: RawUserContextOptions = {}): RawUserContext {
    return new MockUserContext(this.state, options);
  }

  userContextIds(): string[] {
    return this.state.contexts
      .filter((context) => !context.closed)
      .map((context) => context.idValue);
  }

  bindUserContext(id: string): RawUserContext {
    const context = this.state.contexts.find(
      (candidate) => candidate.idValue === id && !candidate.closed,
    );
    if (context === undefined) {
      throw bindFailure({ tag: "no-such-user-context", val: id });
    }
    return context;
  }

  createCdpSession(): RawCdpSession {
    throw new Error("the mock browser does not provide CDP sessions");
  }

  createWebdriverCore(): RawWebDriverCore {
    throw new Error("the mock browser does not provide a WebDriver core");
  }

  installExtension(
    _source: RawExtensionSource,
    _grant: RawExtensionGrant,
  ): string {
    const payload = this.state.scenario.extensionInstallError;
    if (payload !== undefined) {
      const error = new Error("mock extension install error");
      Object.defineProperty(error, "payload", {
        value: payload,
        enumerable: false,
      });
      throw error;
    }
    const id = `mock-extension-${this.state.extensions.length + 1}`;
    this.state.extensions.push({
      id,
      name: "Mock Extension",
      version: "1.0.0",
      lifetime: "persistent",
      source: "unpacked",
    });
    return id;
  }

  uninstallExtension(id: string): void {
    this.state.extensions = this.state.extensions.filter((extension) => extension.id !== id);
  }

  extensions(): RawInstalledExtension[] {
    return [...this.state.extensions];
  }

  extensionActionView(
    id: string,
    tab: bigint | undefined,
  ): RawExtensionAction {
    const view: RawExtensionAction = {
      extension: id,
      badgeText: "9",
      badgeBackgroundColor: new Uint8Array([255, 0, 0, 255]),
      title: "Mock Action",
      popup: `chrome-extension://${id}/popup.html`,
      enabled: true,
    };
    if (tab !== undefined) view.tab = tab;
    return view;
  }

  registerFont(data: Uint8Array): number {
    this.state.fonts.push(data);
    return 1;
  }

  completeFetch(id: bigint, outcome: FetchOutcome): boolean {
    this.state.completions.push({ id, outcome });
    const tab = this.state.tabs.find((candidate) => candidate.receiveFetch(id));
    return tab === undefined ? this.state.completeFetchResult : true;
  }

  completeFileRead(): boolean {
    return false;
  }

  completeExtensionRead(): boolean {
    return false;
  }

  completeWebsocket(): boolean {
    return false;
  }

  receiveWebsocket(): boolean {
    return false;
  }

  closedWebsocket(): boolean {
    return false;
  }

  step(): bigint | undefined {
    return undefined;
  }

  cdpJsonVersion(wsHost: string): string {
    return JSON.stringify({
      Browser: "TinyBrowser/Mock",
      "Protocol-Version": "1.3",
      webSocketDebuggerUrl: `ws://${wsHost}/devtools/browser`,
    });
  }

  cdpJsonList(wsHost: string): string {
    return JSON.stringify([
      {
        id: "1",
        type: "page",
        url: "about:blank",
        webSocketDebuggerUrl: `ws://${wsHost}/devtools/page/1`,
      },
    ]);
  }

  cdpJsonProtocol(): string {
    return JSON.stringify({ version: { major: "1", minor: "3" } });
  }

  [resourceDispose](): void {}
}

export function createMockEngine(state: MockState): RawEngine {
  return {
    Browser: class extends MockBrowser {
      constructor(options: RawBrowserOptions) {
        super(state, options);
      }
    },
  };
}

export function createMockInstantiate(
  state: MockState,
  engine: RawEngine = createMockEngine(state),
): Instantiate {
  return async (_module, imports): Promise<EngineExports> => {
    const host: unknown = Reflect.get(imports, "tinybrowser:browser/host");
    if (typeof host !== "object" || host === null) {
      throw new Error("mock instantiate is missing tinybrowser:browser/host");
    }
    const startFetch: unknown = Reflect.get(host, "startFetch");
    const cancelFetch: unknown = Reflect.get(host, "cancelFetch");
    const userPrompt: unknown = Reflect.get(host, "userPrompt");
    const log: unknown = Reflect.get(host, "log");
    if (
      typeof startFetch !== "function" ||
      typeof cancelFetch !== "function" ||
      typeof userPrompt !== "function" ||
      typeof log !== "function"
    ) {
      throw new Error("mock instantiate is missing host functions");
    }
    state.startFetch = (request) =>
      Boolean(Reflect.apply(startFetch, host, [request]));
    state.cancelFetch = (id) => {
      state.cancelFetchCalls.push(id);
      Reflect.apply(cancelFetch, host, [id]);
    };
    state.userPrompt = (frame, kind, message, defaultValue) => {
      state.promptCalls.push({ frame, kind, message, defaultValue });
      return Reflect.apply(userPrompt, host, [
        frame,
        kind,
        message,
        defaultValue,
      ]) as PromptOutcome;
    };
    state.log = (level: LogLevel, message: string) => {
      state.logCalls.push({ level, message });
      Reflect.apply(log, host, [level, message]);
    };
    return {
      engine,
      _util: {
        stop: () => {
          state.stopCalls += 1;
        },
      },
    };
  };
}

export interface MockModule {
  state: MockState;
  engine: RawEngine;
  instantiate: Instantiate;
}

export function createMockModule(scenario: MockScenario = {}): MockModule {
  const state = createMockState(scenario);
  const engine = createMockEngine(state);
  return {
    state,
    engine,
    instantiate: createMockInstantiate(state, engine),
  };
}

export const unusedModuleLoader: CoreModuleLoader = () => {
  throw new Error("the mock instantiate does not load core modules");
};
