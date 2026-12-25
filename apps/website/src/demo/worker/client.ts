import type { EngineModules } from "../wasm-assets"
import type {
  AxTree,
  AxTreeOptions,
  ContentSize,
  DomRect,
  FrameEvent,
  Identity,
  InputEvent,
  NavigationResponse,
  NavigationResult,
  NodeHandle,
  NodeState,
  StorageCookie,
  StorageEntry,
  WaitUntil,
} from "@tinybrowser/wasm"

import type {
  AutomationStep,
  CanGoBackForward,
  ExtensionInfoWire,
  FitPopupResult,
  ForkInfoWire,
  HopStartInfo,
  OpenedTabWire,
  SnapshotInFlightIo,
  SnapshotMetaWire,
  RenderResult,
  RequestFields,
  StepWireResult,
  WorkerMethod,
  WorkerOutboundMessage,
  WorkerResponseMessage,
  WorkerResultByMethod,
  WorkerScreenshotOptions,
  WireHopRecord,
} from "./protocol"

export type { ForkInfoWire, SnapshotMetaWire, WorkerScreenshotOptions }

export interface WorkerFork {
  readonly forkId: number
  readonly tab: WorkerTab
  readonly restoreMs: number
  readonly networkHops: number
  readonly url: string
  readonly title: string
  dispose: () => Promise<void>
}

export interface WorkerNavigationOptions {
  waitUntil?: WaitUntil
  timeoutMs?: number
  maxSteps?: number
  maxIdleSteps?: number
  signal?: AbortSignal
}

export interface WorkerIdleOptions {
  waitUntil?: "networkidle" | "quiet"
  timeoutMs?: number
  maxSteps?: number
  maxIdleSteps?: number
  signal?: AbortSignal
}

export interface WorkerRenderOptions {
  scale?: number
  deferBlankFrame?: boolean
}

function optionFields<Wait extends string>(
  options:
    | {
        waitUntil?: Wait | undefined
        timeoutMs?: number | undefined
        maxSteps?: number | undefined
        maxIdleSteps?: number | undefined
      }
    | undefined,
): {
  waitUntil?: Wait
  timeoutMs?: number
  maxSteps?: number
  maxIdleSteps?: number
} {
  if (options === undefined) return {}
  return {
    ...(options.waitUntil === undefined ? {} : { waitUntil: options.waitUntil }),
    ...(options.timeoutMs === undefined ? {} : { timeoutMs: options.timeoutMs }),
    ...(options.maxSteps === undefined ? {} : { maxSteps: options.maxSteps }),
    ...(options.maxIdleSteps === undefined ? {} : { maxIdleSteps: options.maxIdleSteps }),
  }
}

export type TabEventListener = (entry: FrameEvent) => void

export interface WorkerPushHandlers {
  onHopStart?: (info: HopStartInfo) => void
  onHopSettled?: (record: WireHopRecord) => void
  onTabEvent?: (tabId: number, entry: FrameEvent) => void
}

interface PendingRequest {
  resolve: (value: unknown) => void
  reject: (cause: unknown) => void
  cleanup: () => void
}

export class WorkerBrowser {
  handlers: WorkerPushHandlers

  private readonly worker: Worker
  private readonly pending = new Map<number, PendingRequest>()
  private readonly replacedListeners = new Set<() => void>()
  private readonly tabListeners = new Map<number, Set<TabEventListener>>()
  private nextRequestId = 1
  private extension: WorkerExtension | null = null
  private terminated = false

  constructor(worker: Worker, handlers: WorkerPushHandlers = {}) {
    this.worker = worker
    this.handlers = handlers
    worker.addEventListener("message", this.onMessage)
    worker.addEventListener("error", this.onError)
    worker.addEventListener("messageerror", this.onMessageError)
  }

  private readonly failAll = (reason: string): void => {
    const error = new Error(reason)
    for (const [id, pending] of this.pending) {
      this.pending.delete(id)
      pending.cleanup()
      pending.reject(error)
    }
  }

  private readonly onError = (event: ErrorEvent): void => {
    const detail =
      event.message || (event.filename ? `failed to load ${event.filename}` : "worker crashed")
    this.failAll(`Worker error: ${detail}`)
  }

  private readonly onMessageError = (): void => {
    this.failAll("Worker message deserialization failed")
  }

  private readonly onMessage = (event: MessageEvent<WorkerOutboundMessage>): void => {
    const message: WorkerOutboundMessage = event.data
    switch (message.kind) {
      case "result": {
        const pending = this.pending.get(message.requestId)
        if (pending === undefined) return
        this.pending.delete(message.requestId)
        pending.cleanup()
        pending.resolve(message.value)
        return
      }
      case "error": {
        const pending = this.pending.get(message.requestId)
        if (pending === undefined) return
        this.pending.delete(message.requestId)
        pending.cleanup()
        pending.reject(new Error(message.message))
        return
      }
      case "hop-start": {
        this.handlers.onHopStart?.(message.info)
        return
      }
      case "hop-settled": {
        this.handlers.onHopSettled?.(message.record)
        return
      }
      case "tab-event": {
        const listeners = this.tabListeners.get(message.tabId)
        if (listeners !== undefined) {
          for (const listener of Array.from(listeners)) listener(message.entry)
        }
        this.handlers.onTabEvent?.(message.tabId, message.entry)
        return
      }
      case "browser-replaced": {
        for (const listener of Array.from(this.replacedListeners)) listener()
        return
      }
      default: {
        const _exhaustive: never = message
        throw new Error(`unhandled worker message: ${String(_exhaustive)}`)
      }
    }
  }

  async request<M extends WorkerMethod>(
    method: M,
    fields: RequestFields<M>,
    signal?: AbortSignal,
  ): Promise<WorkerResultByMethod[M]> {
    if (this.terminated) throw new Error("worker browser is terminated")
    const requestId = this.nextRequestId
    this.nextRequestId += 1
    return new Promise<WorkerResultByMethod[M]>((resolve, reject) => {
      const onAbort = (): void => {
        this.worker.postMessage({ kind: "abort", requestId })
      }
      this.pending.set(requestId, {
        resolve: (value: unknown) => resolve(value as WorkerResultByMethod[M]),
        reject,
        cleanup: () => {
          if (signal !== undefined) signal.removeEventListener("abort", onAbort)
        },
      })
      this.worker.postMessage({ kind: "request", requestId, method, ...fields })
      if (signal !== undefined) {
        if (signal.aborted) {
          onAbort()
        } else {
          signal.addEventListener("abort", onAbort, { once: true })
        }
      }
    })
  }

  setTabEventListener(tabId: number, listener: TabEventListener | null): void {
    if (listener === null) {
      this.tabListeners.delete(tabId)
      return
    }
    const listeners = this.tabListeners.get(tabId) ?? new Set<TabEventListener>()
    listeners.add(listener)
    this.tabListeners.set(tabId, listeners)
  }

  onReplaced(listener: () => void): () => void {
    this.replacedListeners.add(listener)
    return () => this.replacedListeners.delete(listener)
  }

  async automate(step: AutomationStep): Promise<Uint8Array> {
    return this.request("automate", { step })
  }

  async init(modules: EngineModules, fontUrls: ReadonlyArray<string>): Promise<void> {
    await this.request("init", { modules, fontUrls })
  }

  async setUbolEnabled(enabled: boolean): Promise<WorkerExtension | null> {
    const info = await this.request("setUbolEnabled", { enabled })
    if (!enabled) {
      this.extension?.markUninstalled()
      this.extension = null
      return null
    }
    if (info === null) return null
    if (
      this.extension !== null &&
      this.extension.id === info.id &&
      !this.extension.isUninstalled()
    ) {
      return this.extension
    }
    this.extension = new WorkerExtension(this, info)
    return this.extension
  }

  async captureSnapshot(
    tab: WorkerTab,
    options: { inFlightIo: SnapshotInFlightIo },
  ): Promise<SnapshotMetaWire> {
    return this.request("captureSnapshot", { tabId: tab.tabId, inFlightIo: options.inFlightIo })
  }

  async exportSnapshot(snapshotId: number): Promise<Uint8Array> {
    return this.request("exportSnapshot", { snapshotId })
  }

  async importSnapshot(bytes: Uint8Array): Promise<SnapshotMetaWire> {
    return this.request("importSnapshot", { bytes })
  }

  async forkFromSnapshot(options: {
    snapshotId: number
    contextId?: string | null
    tabId?: string | null
    width: number
    height: number
    scale: number
  }): Promise<WorkerFork> {
    const fields: RequestFields<"forkFromSnapshot"> = {
      snapshotId: options.snapshotId,
      width: options.width,
      height: options.height,
      scale: options.scale,
    }
    if (options.contextId !== undefined && options.contextId !== null) {
      fields.contextId = options.contextId
    }
    if (options.tabId !== undefined && options.tabId !== null) {
      fields.tabId = options.tabId
    }
    const info = await this.request("forkFromSnapshot", fields)
    const tab = new WorkerTab(this, info.tabId, null)
    return {
      forkId: info.forkId,
      tab,
      restoreMs: info.restoreMs,
      networkHops: info.networkHops,
      url: info.url,
      title: info.title,
      dispose: async () => {
        tab.setEventListener(null)
        await this.request("disposeFork", { forkId: info.forkId })
      },
    }
  }

  async promoteFork(forkId: number): Promise<{
    context: WorkerUserContext
    tab: WorkerTab
    url: string
    title: string
  }> {
    const result = await this.request("promoteFork", { forkId })
    const context = new WorkerUserContext(this, result.contextId)
    const tab = context.wrapTab(result.tabId)
    return { context, tab, url: result.url, title: result.title }
  }

  async disposeSnapshot(snapshotId: number): Promise<void> {
    await this.request("disposeSnapshot", { snapshotId })
  }

  async createUserContext(): Promise<WorkerUserContext> {
    const contextId = await this.request("createUserContext", {})
    return new WorkerUserContext(this, contextId)
  }

  terminate(): void {
    this.terminated = true
    const error = new Error("worker terminated")
    for (const pending of this.pending.values()) {
      pending.cleanup()
      pending.reject(error)
    }
    this.pending.clear()
    this.tabListeners.clear()
    this.worker.terminate()
  }
}

export function createWorkerBrowser(handlers: WorkerPushHandlers = {}): WorkerBrowser {
  const worker = new Worker(new URL("./browser.worker.ts", import.meta.url), { type: "module" })
  return new WorkerBrowser(worker, handlers)
}

export class WorkerUserContext {
  readonly contextId: number

  private readonly browser: WorkerBrowser

  constructor(browser: WorkerBrowser, contextId: number) {
    this.browser = browser
    this.contextId = contextId
  }

  wrapTab(tabId: number): WorkerTab {
    return new WorkerTab(this.browser, tabId, this)
  }

  async createTab(): Promise<WorkerTab> {
    const tabId = await this.browser.request("createTab", { contextId: this.contextId })
    return this.wrapTab(tabId)
  }

  async getCookies(): Promise<Array<StorageCookie>> {
    return this.browser.request("getCookies", { contextId: this.contextId })
  }

  async localStorage(url: string): Promise<Array<StorageEntry>> {
    return this.browser.request("contextLocalStorage", { contextId: this.contextId, url })
  }

  async setCookie(url: string, header: string): Promise<boolean> {
    return this.browser.request("setCookie", { contextId: this.contextId, url, header })
  }

  async deleteCookies(): Promise<void> {
    await this.browser.request("deleteCookies", { contextId: this.contextId })
  }

  async clearLocalStorage(url: string): Promise<void> {
    await this.browser.request("clearLocalStorage", { contextId: this.contextId, url })
  }

  async takeOpenedTabs(): Promise<Array<{ tabId: number; tab: WorkerTab; url: string }>> {
    const opened: Array<OpenedTabWire> = await this.browser.request("takeOpenedTabs", {
      contextId: this.contextId,
    })
    return opened.map((entry) => ({
      tabId: entry.tabId,
      tab: this.wrapTab(entry.tabId),
      url: entry.url,
    }))
  }

  async dispose(): Promise<void> {
    await this.browser.request("disposeUserContext", { contextId: this.contextId })
  }
}

export class WorkerTab {
  readonly tabId: number
  readonly context: WorkerUserContext | null

  private readonly browser: WorkerBrowser

  constructor(browser: WorkerBrowser, tabId: number, context: WorkerUserContext | null = null) {
    this.browser = browser
    this.tabId = tabId
    this.context = context
  }

  setEventListener(listener: TabEventListener | null): void {
    this.browser.setTabEventListener(this.tabId, listener)
  }

  async navigate(url: string, options?: WorkerNavigationOptions): Promise<NavigationResult> {
    const fields: RequestFields<"navigate"> = {
      tabId: this.tabId,
      url,
      ...optionFields<WaitUntil>(options),
    }
    return this.browser.request("navigate", fields, options?.signal)
  }

  async setContent(
    html: string,
    url?: string,
    options?: WorkerNavigationOptions,
  ): Promise<NavigationResult> {
    const fields: RequestFields<"setContent"> = {
      tabId: this.tabId,
      html,
      ...optionFields<WaitUntil>(options),
    }
    if (url !== undefined) fields.url = url
    return this.browser.request("setContent", fields, options?.signal)
  }

  async waitForIdle(options?: WorkerIdleOptions): Promise<NavigationResult> {
    const fields: RequestFields<"waitForIdle"> = {
      tabId: this.tabId,
      ...optionFields<"networkidle" | "quiet">(options),
    }
    return this.browser.request("waitForIdle", fields, options?.signal)
  }

  async traverseHistory(
    delta: number,
    options?: WorkerNavigationOptions,
  ): Promise<NavigationResult> {
    const fields: RequestFields<"traverseHistory"> = {
      tabId: this.tabId,
      delta,
      ...optionFields<WaitUntil>(options),
    }
    return this.browser.request("traverseHistory", fields, options?.signal)
  }

  async render(
    width: number,
    height: number,
    options?: WorkerRenderOptions,
  ): Promise<RenderResult> {
    const fields: RequestFields<"render"> = {
      tabId: this.tabId,
      width,
      height,
      scale: options?.scale ?? globalThis.devicePixelRatio ?? 1,
    }
    if (options?.deferBlankFrame !== undefined) fields.deferBlankFrame = options.deferBlankFrame
    return this.browser.request("render", fields)
  }

  async captureScreenshot(options: WorkerScreenshotOptions): Promise<Uint8Array> {
    return this.browser.request("captureScreenshot", { tabId: this.tabId, options })
  }

  async evaluate(source: string, options?: { timeoutMs?: number }): Promise<string> {
    const fields: RequestFields<"evaluate"> = { tabId: this.tabId, source }
    if (options?.timeoutMs !== undefined) fields.timeoutMs = options.timeoutMs
    return this.browser.request("evaluate", fields)
  }

  async dispatchInput(event: InputEvent): Promise<void> {
    await this.browser.request("dispatchInput", { tabId: this.tabId, event })
  }

  async setViewport(width: number, height: number): Promise<void> {
    await this.browser.request("setViewport", { tabId: this.tabId, width, height })
  }

  async setDeviceScaleFactor(scale: number): Promise<void> {
    await this.browser.request("setDeviceScaleFactor", { tabId: this.tabId, scale })
  }

  async deviceScaleFactor(): Promise<number> {
    return this.browser.request("deviceScaleFactor", { tabId: this.tabId })
  }

  async url(): Promise<string> {
    return this.browser.request("url", { tabId: this.tabId })
  }

  async title(): Promise<string> {
    return this.browser.request("title", { tabId: this.tabId })
  }

  async text(): Promise<string> {
    return this.browser.request("text", { tabId: this.tabId })
  }

  async lastResponse(): Promise<NavigationResponse | null> {
    return this.browser.request("lastResponse", { tabId: this.tabId })
  }

  async contentSize(frame?: bigint | number): Promise<ContentSize> {
    const fields: RequestFields<"contentSize"> = { tabId: this.tabId }
    if (frame !== undefined) fields.frame = Number(frame)
    return this.browser.request("contentSize", fields)
  }

  async canGoBackForward(): Promise<CanGoBackForward> {
    return this.browser.request("canGoBackForward", { tabId: this.tabId })
  }

  async canGoBack(): Promise<boolean> {
    return (await this.canGoBackForward()).canGoBack
  }

  async canGoForward(): Promise<boolean> {
    return (await this.canGoBackForward()).canGoForward
  }

  async step(): Promise<StepWireResult> {
    return this.browser.request("step", { tabId: this.tabId })
  }

  async setUserAgentOverride(preset: Identity): Promise<void> {
    await this.browser.request("setUserAgentOverride", { tabId: this.tabId, preset })
  }

  async sessionStorage(url: string): Promise<Array<StorageEntry>> {
    return this.browser.request("sessionStorage", { tabId: this.tabId, url })
  }

  async clearSessionStorage(url: string): Promise<void> {
    await this.browser.request("clearSessionStorage", { tabId: this.tabId, url })
  }

  async inFlightCount(): Promise<number> {
    return this.browser.request("inFlightCount", { tabId: this.tabId })
  }

  async isClosed(): Promise<boolean> {
    return this.browser.request("isClosed", { tabId: this.tabId })
  }

  async isDisposed(): Promise<boolean> {
    return this.browser.request("isDisposed", { tabId: this.tabId })
  }

  async querySelectorAll(selector: string): Promise<Array<NodeHandle>> {
    return this.browser.request("querySelectorAll", { tabId: this.tabId, selector })
  }

  async hitTest(x: number, y: number): Promise<NodeHandle | null> {
    return this.browser.request("hitTest", { tabId: this.tabId, x, y })
  }

  async nodeBox(handle: NodeHandle): Promise<DomRect | null> {
    return this.browser.request("nodeBox", { tabId: this.tabId, handle })
  }

  async nodeBoxes(handles: Array<NodeHandle>): Promise<Array<DomRect | null>> {
    return this.browser.request("nodeBoxes", { tabId: this.tabId, handles })
  }

  async nodeState(handle: NodeHandle): Promise<NodeState> {
    return this.browser.request("nodeState", { tabId: this.tabId, handle })
  }

  async scrollIntoView(handle: NodeHandle): Promise<void> {
    await this.browser.request("scrollIntoView", { tabId: this.tabId, handle })
  }

  async getFullAXTree(options?: Partial<AxTreeOptions>): Promise<AxTree> {
    const fields: RequestFields<"getFullAXTree"> = { tabId: this.tabId }
    if (options !== undefined) fields.options = options
    return this.browser.request("getFullAXTree", fields)
  }

  async snapshotElements(expression: string): Promise<{ raw: string; handles: Array<NodeHandle> }> {
    return this.browser.request("snapshotElements", { tabId: this.tabId, expression })
  }

  async fitPopup(maxWidth: number, maxHeight: number, minSize: number): Promise<FitPopupResult> {
    return this.browser.request("fitPopup", {
      tabId: this.tabId,
      maxWidth,
      maxHeight,
      minSize,
    })
  }

  async dispose(): Promise<void> {
    this.setEventListener(null)
    await this.browser.request("disposeTab", { tabId: this.tabId })
  }
}

export class WorkerExtension {
  readonly id: string
  readonly name: string
  readonly version: string

  private readonly browser: WorkerBrowser
  private uninstalled = false

  constructor(browser: WorkerBrowser, info: ExtensionInfoWire) {
    this.browser = browser
    this.id = info.id
    this.name = info.name
    this.version = info.version
  }

  markUninstalled(): void {
    this.uninstalled = true
  }

  isUninstalled(): boolean {
    return this.uninstalled
  }

  async uninstall(): Promise<void> {
    await this.browser.setUbolEnabled(false)
  }

  async actionView(page: WorkerTab): Promise<{ tab: number | null }> {
    return this.browser.request("extensionActionView", { tabId: page.tabId })
  }

  async triggerAction(page: WorkerTab): Promise<WorkerTab | null> {
    const result = await this.browser.request("extensionTriggerAction", { tabId: page.tabId })
    if (result === null) return null
    return page.context === null
      ? new WorkerTab(this.browser, result.tabId, null)
      : page.context.wrapTab(result.tabId)
  }
}

export type { WorkerResponseMessage }
