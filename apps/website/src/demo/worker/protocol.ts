import type { EngineModules } from "../wasm-assets"
import type {
  AxTree,
  AxTreeOptions,
  ContentSize,
  DomRect,
  FetchError,
  FetchHeader,
  FrameEvent,
  Identity,
  InputEvent,
  NavigationResponse,
  NavigationResult,
  NodeHandle,
  NodeState,
  ScreenshotClip,
  ScreenshotFormat,
  StorageCookie,
  StorageEntry,
  WaitUntil,
} from "@tinybrowser/wasm"

export interface WireFetchResponse {
  status: number
  http2: boolean
  headers: Array<FetchHeader>
  bodyByteLength: number
}

export type WireFetchOutcome =
  | { tag: "ok"; val: WireFetchResponse }
  | { tag: "err"; val: FetchError }

export interface WireHopRecord {
  id: number
  tabId: number | null
  owner: number
  method: string
  url: string
  requestHeaders: Array<FetchHeader>
  outcome: WireFetchOutcome
  durationMs: number
}

export interface HopStartInfo {
  id: number
  tabId: number | null
  owner: number
  method: string
  url: string
}

export interface WireRenderPatch {
  x: number
  y: number
  width: number
  height: number
  rgba: Uint8Array
}

export interface RenderDeltaResult {
  skipped: false
  width: number
  height: number
  fullFrame: boolean
  scrollDx: number
  scrollDy: number
  patches: Array<WireRenderPatch>
}

export type RenderResult = { skipped: true } | RenderDeltaResult

export interface WorkerScreenshotOptions {
  width: number
  height: number
  clip?: ScreenshotClip
  format?: ScreenshotFormat
  omitBackground?: boolean
}

export type AutomationStep =
  | { tag: "open"; url: string; width: number; height: number; scale: number }
  | { tag: "click"; selector: string }
  | { tag: "press"; key: string }

export type SnapshotInFlightIo = "abort" | "wait"

export interface StepWireResult {
  delayMs: number | null
  eventTags: Array<string>
}

export interface OpenedTabWire {
  tabId: number
  url: string
}

export interface FitPopupResult {
  width: number
  height: number
}

export interface CanGoBackForward {
  canGoBack: boolean
  canGoForward: boolean
}

export interface ExtensionInfoWire {
  id: string
  name: string
  version: string
}

export interface SnapshotMetaWire {
  snapshotId: number
  captureMs: number
  rawBytes: number
  compressedBytes?: number
  formatVersion: number
  contextCount: number
  tabCount: number
  wallMs: number
  activeContextId: string | null
  activeTabId: string | null
}

export interface ForkInfoWire {
  forkId: number
  tabId: number
  restoreMs: number
  networkHops: number
  url: string
  title: string
}

export interface PromoteForkResult {
  contextId: number
  tabId: number
  url: string
  title: string
}

export type WorkerRequest =
  | {
      kind: "request"
      requestId: number
      method: "init"
      modules: EngineModules
      fonts: ReadonlyArray<Uint8Array>
    }
  | { kind: "request"; requestId: number; method: "setUbolEnabled"; enabled: boolean }
  | { kind: "request"; requestId: number; method: "createUserContext" }
  | { kind: "request"; requestId: number; method: "disposeUserContext"; contextId: number }
  | { kind: "request"; requestId: number; method: "createTab"; contextId: number }
  | { kind: "request"; requestId: number; method: "disposeTab"; tabId: number }
  | { kind: "request"; requestId: number; method: "getCookies"; contextId: number }
  | {
      kind: "request"
      requestId: number
      method: "contextLocalStorage"
      contextId: number
      url: string
    }
  | {
      kind: "request"
      requestId: number
      method: "setCookie"
      contextId: number
      url: string
      header: string
    }
  | { kind: "request"; requestId: number; method: "deleteCookies"; contextId: number }
  | {
      kind: "request"
      requestId: number
      method: "clearLocalStorage"
      contextId: number
      url: string
    }
  | { kind: "request"; requestId: number; method: "takeOpenedTabs"; contextId: number }
  | {
      kind: "request"
      requestId: number
      method: "navigate"
      tabId: number
      url: string
      waitUntil?: WaitUntil
      timeoutMs?: number
      maxSteps?: number
      maxIdleSteps?: number
    }
  | {
      kind: "request"
      requestId: number
      method: "setContent"
      tabId: number
      html: string
      url?: string
      waitUntil?: WaitUntil
      timeoutMs?: number
      maxSteps?: number
      maxIdleSteps?: number
    }
  | {
      kind: "request"
      requestId: number
      method: "waitForIdle"
      tabId: number
      waitUntil?: "networkidle" | "quiet"
      timeoutMs?: number
      maxSteps?: number
      maxIdleSteps?: number
    }
  | {
      kind: "request"
      requestId: number
      method: "traverseHistory"
      tabId: number
      delta: number
      waitUntil?: WaitUntil
      timeoutMs?: number
      maxSteps?: number
      maxIdleSteps?: number
    }
  | {
      kind: "request"
      requestId: number
      method: "render"
      tabId: number
      width: number
      height: number
      scale: number
      deferBlankFrame?: boolean
      fullFrame?: boolean
    }
  | {
      kind: "request"
      requestId: number
      method: "captureScreenshot"
      tabId: number
      options: WorkerScreenshotOptions
    }
  | {
      kind: "request"
      requestId: number
      method: "evaluate"
      tabId: number
      source: string
      timeoutMs?: number
    }
  | {
      kind: "request"
      requestId: number
      method: "dispatchInput"
      tabId: number
      event: InputEvent
    }
  | {
      kind: "request"
      requestId: number
      method: "setViewport"
      tabId: number
      width: number
      height: number
    }
  | {
      kind: "request"
      requestId: number
      method: "setDeviceScaleFactor"
      tabId: number
      scale: number
    }
  | { kind: "request"; requestId: number; method: "deviceScaleFactor"; tabId: number }
  | { kind: "request"; requestId: number; method: "url"; tabId: number }
  | { kind: "request"; requestId: number; method: "title"; tabId: number }
  | { kind: "request"; requestId: number; method: "text"; tabId: number }
  | { kind: "request"; requestId: number; method: "lastResponse"; tabId: number }
  | { kind: "request"; requestId: number; method: "contentSize"; tabId: number; frame?: number }
  | { kind: "request"; requestId: number; method: "canGoBackForward"; tabId: number }
  | { kind: "request"; requestId: number; method: "step"; tabId: number }
  | {
      kind: "request"
      requestId: number
      method: "setUserAgentOverride"
      tabId: number
      preset: Identity
    }
  | { kind: "request"; requestId: number; method: "sessionStorage"; tabId: number; url: string }
  | {
      kind: "request"
      requestId: number
      method: "clearSessionStorage"
      tabId: number
      url: string
    }
  | { kind: "request"; requestId: number; method: "inFlightCount"; tabId: number }
  | { kind: "request"; requestId: number; method: "isClosed"; tabId: number }
  | { kind: "request"; requestId: number; method: "isDisposed"; tabId: number }
  | {
      kind: "request"
      requestId: number
      method: "querySelectorAll"
      tabId: number
      selector: string
    }
  | { kind: "request"; requestId: number; method: "hitTest"; tabId: number; x: number; y: number }
  | { kind: "request"; requestId: number; method: "nodeBox"; tabId: number; handle: NodeHandle }
  | {
      kind: "request"
      requestId: number
      method: "nodeBoxes"
      tabId: number
      handles: Array<NodeHandle>
    }
  | { kind: "request"; requestId: number; method: "nodeState"; tabId: number; handle: NodeHandle }
  | {
      kind: "request"
      requestId: number
      method: "scrollIntoView"
      tabId: number
      handle: NodeHandle
    }
  | {
      kind: "request"
      requestId: number
      method: "getFullAXTree"
      tabId: number
      options?: Partial<AxTreeOptions>
    }
  | {
      kind: "request"
      requestId: number
      method: "snapshotElements"
      tabId: number
      expression: string
    }
  | { kind: "request"; requestId: number; method: "extensionActionView"; tabId: number }
  | { kind: "request"; requestId: number; method: "extensionTriggerAction"; tabId: number }
  | {
      kind: "request"
      requestId: number
      method: "fitPopup"
      tabId: number
      maxWidth: number
      maxHeight: number
      minSize: number
    }
  | {
      kind: "request"
      requestId: number
      method: "captureSnapshot"
      tabId: number
      inFlightIo: SnapshotInFlightIo
    }
  | { kind: "request"; requestId: number; method: "exportSnapshot"; snapshotId: number }
  | { kind: "request"; requestId: number; method: "importSnapshot"; bytes: Uint8Array }
  | {
      kind: "request"
      requestId: number
      method: "forkFromSnapshot"
      snapshotId: number
      contextId?: string
      tabId?: string
      width: number
      height: number
      scale: number
    }
  | { kind: "request"; requestId: number; method: "promoteFork"; forkId: number }
  | { kind: "request"; requestId: number; method: "disposeFork"; forkId: number }
  | { kind: "request"; requestId: number; method: "automate"; step: AutomationStep }
  | { kind: "request"; requestId: number; method: "disposeSnapshot"; snapshotId: number }

export type WorkerMethod = WorkerRequest["method"]

export type RequestFields<M extends WorkerMethod> = Omit<
  Extract<WorkerRequest, { method: M }>,
  "kind" | "requestId" | "method"
>

export interface WorkerAbortMessage {
  kind: "abort"
  requestId: number
}

export type WorkerInboundMessage = WorkerRequest | WorkerAbortMessage

export interface WorkerResultByMethod {
  init: void
  setUbolEnabled: ExtensionInfoWire | null
  createUserContext: number
  disposeUserContext: void
  createTab: number
  disposeTab: void
  getCookies: Array<StorageCookie>
  contextLocalStorage: Array<StorageEntry>
  setCookie: boolean
  deleteCookies: void
  clearLocalStorage: void
  takeOpenedTabs: Array<OpenedTabWire>
  navigate: NavigationResult
  setContent: NavigationResult
  waitForIdle: NavigationResult
  traverseHistory: NavigationResult
  render: RenderResult
  captureScreenshot: Uint8Array
  evaluate: string
  dispatchInput: void
  setViewport: void
  setDeviceScaleFactor: void
  deviceScaleFactor: number
  url: string
  title: string
  text: string
  lastResponse: NavigationResponse | null
  contentSize: ContentSize
  canGoBackForward: CanGoBackForward
  step: StepWireResult
  setUserAgentOverride: void
  sessionStorage: Array<StorageEntry>
  clearSessionStorage: void
  inFlightCount: number
  isClosed: boolean
  isDisposed: boolean
  querySelectorAll: Array<NodeHandle>
  hitTest: NodeHandle | null
  nodeBox: DomRect | null
  nodeBoxes: Array<DomRect | null>
  nodeState: NodeState
  scrollIntoView: void
  getFullAXTree: AxTree
  snapshotElements: { raw: string; handles: Array<NodeHandle> }
  extensionActionView: { tab: number | null }
  extensionTriggerAction: { tabId: number } | null
  fitPopup: FitPopupResult
  captureSnapshot: SnapshotMetaWire
  exportSnapshot: Uint8Array
  importSnapshot: SnapshotMetaWire
  forkFromSnapshot: ForkInfoWire
  promoteFork: PromoteForkResult
  disposeFork: void
  automate: Uint8Array
  disposeSnapshot: void
}

export type WorkerResultMessage = {
  [M in WorkerMethod]: {
    kind: "result"
    requestId: number
    method: M
    value: WorkerResultByMethod[M]
  }
}[WorkerMethod]

export interface WorkerErrorMessage {
  kind: "error"
  requestId: number
  method?: WorkerMethod
  message: string
}

export type WorkerResponseMessage = WorkerResultMessage | WorkerErrorMessage

export type WorkerPushEvent =
  | { kind: "hop-start"; info: HopStartInfo }
  | { kind: "hop-settled"; record: WireHopRecord }
  | { kind: "tab-event"; tabId: number; entry: FrameEvent }

export type WorkerOutboundMessage = WorkerResponseMessage | WorkerPushEvent
