import * as Effect from "effect/Effect"
import * as Layer from "effect/Layer"
import * as ManagedRuntime from "effect/ManagedRuntime"
import { unzipSync } from "fflate"
import {
  MemoryFileSystem,
  Network,
  ProxyHttpClient,
  ProxyWebSocket,
  TinyBrowser,
  WasmModule,
  Wasi,
  WebSocketFactory,
  domWebSocket,
  fetchHttpClientLayer,
  type BrowserExtension,
  type BrowserSnapshot,
  type BrowserTab,
  type HopSettledInfo,
  type IdleOptions,
  type NavigationOptions,
  type ScreenshotRequest,
  type TinyBrowser as TinyBrowserInstance,
  type UserContext,
} from "@tinybrowser/wasm"
import { instantiate } from "@tinybrowser/wasm/instantiate"

import { UBOL_PUBLIC_PATH } from "../../lib/ubol"
import { decodeSnapshotFile, encodeSnapshotFile } from "../snapshot-file"
import { wasmModuleUrl } from "../wasm-assets"
import { Automation } from "./automation"
import type {
  WorkerInboundMessage,
  WorkerMethod,
  WorkerOutboundMessage,
  WorkerRequest,
  WorkerResultByMethod,
  WireHopRecord,
} from "./protocol"

interface WorkerScopeLike {
  postMessage: (message: unknown, transfer?: Array<Transferable>) => void
  addEventListener: (type: "message", listener: (event: MessageEvent<unknown>) => void) => void
}

const scope = globalThis as unknown as WorkerScopeLike

function post(message: WorkerOutboundMessage, transfer?: Array<Transferable>): void {
  if (transfer === undefined) {
    scope.postMessage(message)
    return
  }
  scope.postMessage(message, transfer)
}

function respond<M extends WorkerMethod>(
  request: Extract<WorkerRequest, { method: M }>,
  value: WorkerResultByMethod[M],
  transfer?: Array<Transferable>,
): void {
  post(
    {
      kind: "result",
      requestId: request.requestId,
      method: request.method,
      value,
    } as WorkerOutboundMessage,
    transfer,
  )
}

function respondError(request: WorkerRequest, cause: unknown): void {
  post({
    kind: "error",
    requestId: request.requestId,
    method: request.method,
    message: cause instanceof Error ? cause.message : String(cause),
  })
}

function transferableBytes(bytes: Uint8Array): { bytes: Uint8Array; buffer: ArrayBuffer } {
  const buffer: ArrayBufferLike = bytes.buffer
  if (
    buffer instanceof ArrayBuffer &&
    bytes.byteOffset === 0 &&
    bytes.byteLength === buffer.byteLength
  ) {
    return { bytes, buffer }
  }
  const copy = new Uint8Array(bytes)
  return { bytes: copy, buffer: copy.buffer as ArrayBuffer }
}

function isBlankFrame(rgba: Uint8Array): boolean {
  const stride = 4 * 97
  for (let i = 0; i < rgba.length; i += stride) {
    const r = rgba[i]
    const g = rgba[i + 1]
    const b = rgba[i + 2]
    const a = rgba[i + 3]
    if (r === undefined || g === undefined || b === undefined || a === undefined) return false
    if (!(r >= 250 && g >= 250 && b >= 250 && a >= 250)) return false
  }
  return true
}

function mainTabIdOf(owner: bigint): number | null {
  for (const [tabId, { tab, contextId }] of tabs) {
    if (contexts.has(contextId) && !tab.isDisposed() && tab.owner() === owner) return tabId
  }
  return null
}

function wireHopRecord(info: HopSettledInfo): WireHopRecord {
  return {
    id: Number(info.request.id),
    tabId: mainTabIdOf(info.request.owner),
    owner: Number(info.request.owner),
    method: info.request.method,
    url: info.request.url,
    requestHeaders: info.request.headers,
    outcome:
      info.outcome.tag === "ok"
        ? {
            tag: "ok",
            val: {
              status: info.outcome.val.status,
              http2: info.outcome.val.http2,
              headers: info.outcome.val.headers,
              bodyByteLength: info.outcome.val.body.byteLength,
            },
          }
        : info.outcome,
    durationMs: Math.round(info.durationMs),
  }
}

const pageFetch: typeof fetch = (input, init) => fetch(input, init)

const PageHttpClient = fetchHttpClientLayer(pageFetch)

const NetworkLayer = Network.layer({
  onHopStart: (info) => {
    post({
      kind: "hop-start",
      info: {
        id: Number(info.request.id),
        tabId: mainTabIdOf(info.request.owner),
        owner: Number(info.request.owner),
        method: info.request.method,
        url: info.request.url,
      },
    })
  },
  onHopSettled: (info) => {
    post({ kind: "hop-settled", record: wireHopRecord(info) })
  },
}).pipe(
  Layer.provide(
    ProxyHttpClient.layer({ endpoint: "/api/hop" }).pipe(Layer.provide(PageHttpClient)),
  ),
)

const compiledModules = new Map<string, Promise<WebAssembly.Module>>()

function loadCompiledModule(name: string): Promise<WebAssembly.Module> {
  const existing = compiledModules.get(name)
  if (existing !== undefined) return existing
  const pending = WebAssembly.compileStreaming(pageFetch(wasmModuleUrl(name))).catch(
    (cause: unknown) => {
      compiledModules.delete(name)
      throw cause
    },
  )
  compiledModules.set(name, pending)
  return pending
}

const WasmModuleLayer = WasmModule.layerLoader((name) => loadCompiledModule(name))

const BrowserLayer = TinyBrowser.layer({ instantiate }).pipe(
  Layer.provide(WasmModuleLayer),
  Layer.provide(NetworkLayer),
  Layer.provide(
    ProxyWebSocket.layer({ endpoint: "/api/hop-ws" }).pipe(
      Layer.provide(WebSocketFactory.layer(domWebSocket)),
    ),
  ),
  Layer.provide(MemoryFileSystem.layer({})),
  Layer.provide(Wasi.layer()),
)

const initialRuntime = ManagedRuntime.make(BrowserLayer)
let mainRuntime: { dispose: () => Promise<void> } = initialRuntime

let browser: TinyBrowserInstance | undefined
let installedExtension: BrowserExtension | null = null
let automation: Automation | null = null
let ubolFiles: Record<string, Uint8Array> | undefined
let ubolPromise: Promise<Record<string, Uint8Array>> | undefined

const contexts = new Map<number, UserContext>()
const tabs = new Map<number, { tab: BrowserTab; contextId: number }>()
const viewports = new Map<number, { width: number; height: number; scale: number }>()
const abortControllers = new Map<number, AbortController>()

interface ForkEntry {
  forkId: number
  tabId: number
  runtime: { dispose: () => Promise<void> }
  instance: TinyBrowserInstance
  context: UserContext
  tab: BrowserTab
  markMain: () => void
}

const IN_FLIGHT_POLL_MS = 100

const snapshots = new Map<number, BrowserSnapshot>()
const forks = new Map<number, ForkEntry>()

let nextContextId = 1
let nextTabId = 1
let nextSnapshotId = 1
let nextForkId = 1

function loadUbolFiles(): Promise<Record<string, Uint8Array>> {
  if (ubolFiles !== undefined) return Promise.resolve(ubolFiles)
  if (ubolPromise !== undefined) return ubolPromise
  ubolPromise = (async () => {
    const response = await fetch(UBOL_PUBLIC_PATH)
    if (!response.ok) throw new Error(`ubol.zip fetch failed: ${response.status}`)
    const files = unzipSync(new Uint8Array(await response.arrayBuffer()))
    ubolFiles = files
    return files
  })().catch((cause: unknown) => {
    ubolPromise = undefined
    throw cause
  })
  return ubolPromise
}

function scheduleIdlePreload(): void {
  const preload = (): void => {
    void loadUbolFiles().catch(() => undefined)
  }
  const idle = globalThis as unknown as {
    requestIdleCallback?: (callback: () => void, options?: { timeout: number }) => number
  }
  if (typeof idle.requestIdleCallback === "function") {
    idle.requestIdleCallback(preload, { timeout: 5000 })
    return
  }
  setTimeout(preload, 0)
}

async function loadFont(url: string): Promise<Uint8Array> {
  const response = await fetch(url)
  if (!response.ok) throw new Error(`font fetch failed: ${response.status}`)
  return new Uint8Array(await response.arrayBuffer())
}

async function ensureBrowser(fontUrls: ReadonlyArray<string> = []): Promise<TinyBrowserInstance> {
  if (browser !== undefined) return browser
  const instance = await initialRuntime.runPromise(
    Effect.gen(function* () {
      return yield* TinyBrowser
    }),
  )
  browser = instance
  for (const font of await Promise.all(fontUrls.map(loadFont))) instance.registerFont(font)
  scheduleIdlePreload()
  return instance
}

async function untilNoInFlightIo(instance: TinyBrowserInstance): Promise<void> {
  while (instance.bridge.inFlightCount > 0) {
    await new Promise((resolve) => setTimeout(resolve, IN_FLIGHT_POLL_MS))
  }
}

function registerTab(tab: BrowserTab, contextId: number): number {
  const tabId = nextTabId
  nextTabId += 1
  tabs.set(tabId, { tab, contextId })
  tab.setEventListener((entry) => {
    post({ kind: "tab-event", tabId, entry })
  })
  return tabId
}

function getContext(contextId: number): UserContext {
  const context = contexts.get(contextId)
  if (context === undefined) throw new Error(`unknown user context: ${contextId}`)
  return context
}

function getTab(tabId: number): BrowserTab {
  const entry = tabs.get(tabId)
  if (entry === undefined) throw new Error(`unknown tab: ${tabId}`)
  return entry.tab
}

function setViewportCached(tabId: number, width: number, height: number): void {
  const tab = getTab(tabId)
  tab.setViewport(width, height)
  const cached = viewports.get(tabId)
  viewports.set(tabId, { width, height, scale: cached?.scale ?? tab.deviceScaleFactor() })
}

function setScaleCached(tabId: number, scale: number): void {
  const tab = getTab(tabId)
  tab.setDeviceScaleFactor(scale)
  const cached = viewports.get(tabId)
  if (cached !== undefined) viewports.set(tabId, { ...cached, scale })
}

function disposeTabById(tabId: number): void {
  const entry = tabs.get(tabId)
  if (entry === undefined) return
  tabs.delete(tabId)
  viewports.delete(tabId)
  entry.tab.setEventListener(null)
  if (!entry.tab.isDisposed()) entry.tab.dispose()
}

function disposeContextById(contextId: number): void {
  const context = contexts.get(contextId)
  if (context === undefined) return
  contexts.delete(contextId)
  for (const [tabId, entry] of Array.from(tabs.entries())) {
    if (entry.contextId !== contextId) continue
    disposeTabById(tabId)
  }
  if (!context.isDisposed()) context.dispose()
}

async function withAbort<T>(
  requestId: number,
  run: (signal: AbortSignal) => Promise<T>,
): Promise<T> {
  const controller = new AbortController()
  abortControllers.set(requestId, controller)
  try {
    return await run(controller.signal)
  } finally {
    abortControllers.delete(requestId)
  }
}

function applyOptions<Wait extends string>(
  options: {
    waitUntil?: Wait
    timeoutMs?: number
    maxSteps?: number
    maxIdleSteps?: number
  },
  request: {
    readonly waitUntil?: Wait | undefined
    readonly timeoutMs?: number | undefined
    readonly maxSteps?: number | undefined
    readonly maxIdleSteps?: number | undefined
  },
): void {
  if (request.waitUntil !== undefined) options.waitUntil = request.waitUntil
  if (request.timeoutMs !== undefined) options.timeoutMs = request.timeoutMs
  if (request.maxSteps !== undefined) options.maxSteps = request.maxSteps
  if (request.maxIdleSteps !== undefined) options.maxIdleSteps = request.maxIdleSteps
}

function navigationOptions(
  request: Extract<WorkerRequest, { method: "navigate" | "setContent" | "traverseHistory" }>,
  signal: AbortSignal,
): NavigationOptions {
  const options: NavigationOptions = { signal }
  applyOptions(options, request)
  return options
}

function idleOptions(
  request: Extract<WorkerRequest, { method: "waitForIdle" }>,
  signal: AbortSignal,
): IdleOptions {
  const options: IdleOptions = { signal }
  applyOptions(options, request)
  return options
}

async function handleRequest(request: WorkerRequest): Promise<void> {
  try {
    switch (request.method) {
      case "init": {
        await ensureBrowser(request.fontUrls)
        respond(request, undefined)
        return
      }
      case "setUbolEnabled": {
        const instance = await ensureBrowser()
        if (!request.enabled) {
          if (installedExtension !== null && !installedExtension.isUninstalled()) {
            installedExtension.uninstall()
          }
          installedExtension = null
          respond(request, null)
          return
        }
        if (installedExtension !== null && !installedExtension.isUninstalled()) {
          respond(request, {
            id: installedExtension.id,
            name: installedExtension.name,
            version: installedExtension.version,
          })
          return
        }
        const files = await loadUbolFiles()
        installedExtension = instance.installExtension(
          { type: "files", files, rootPathForId: "/extensions/ubol" },
          { grant: "declared" },
        )
        respond(request, {
          id: installedExtension.id,
          name: installedExtension.name,
          version: installedExtension.version,
        })
        return
      }
      case "createUserContext": {
        const instance = await ensureBrowser()
        const contextId = nextContextId
        nextContextId += 1
        contexts.set(contextId, instance.createUserContext())
        respond(request, contextId)
        return
      }
      case "disposeUserContext": {
        disposeContextById(request.contextId)
        respond(request, undefined)
        return
      }
      case "createTab": {
        const tabId = registerTab(getContext(request.contextId).createTab(), request.contextId)
        respond(request, tabId)
        return
      }
      case "disposeTab": {
        disposeTabById(request.tabId)
        respond(request, undefined)
        return
      }
      case "getCookies": {
        respond(request, getContext(request.contextId).getCookies())
        return
      }
      case "contextLocalStorage": {
        respond(request, getContext(request.contextId).localStorage(request.url))
        return
      }
      case "setCookie": {
        respond(request, getContext(request.contextId).setCookie(request.url, request.header))
        return
      }
      case "deleteCookies": {
        getContext(request.contextId).deleteCookies()
        respond(request, undefined)
        return
      }
      case "clearLocalStorage": {
        getContext(request.contextId).clearLocalStorage(request.url)
        respond(request, undefined)
        return
      }
      case "takeOpenedTabs": {
        const opened = getContext(request.contextId).takeOpenedTabs()
        respond(
          request,
          opened.map((entry) => {
            const tabId = registerTab(entry.tab, request.contextId)
            let url = ""
            try {
              url = entry.tab.url()
            } catch {
              url = ""
            }
            return { tabId, url }
          }),
        )
        return
      }
      case "navigate": {
        const result = await withAbort(request.requestId, (signal) =>
          getTab(request.tabId).navigate(request.url, navigationOptions(request, signal)),
        )
        respond(request, result)
        return
      }
      case "setContent": {
        const result = await withAbort(request.requestId, (signal) =>
          getTab(request.tabId).setContent(
            request.html,
            request.url,
            navigationOptions(request, signal),
          ),
        )
        respond(request, result)
        return
      }
      case "waitForIdle": {
        const result = await withAbort(request.requestId, (signal) =>
          getTab(request.tabId).waitForIdle(idleOptions(request, signal)),
        )
        respond(request, result)
        return
      }
      case "traverseHistory": {
        const result = await withAbort(request.requestId, (signal) =>
          getTab(request.tabId).traverseHistory(request.delta, navigationOptions(request, signal)),
        )
        respond(request, result)
        return
      }
      case "render": {
        const tab = getTab(request.tabId)
        const cached = viewports.get(request.tabId)
        if (cached?.width !== request.width || cached?.height !== request.height) {
          setViewportCached(request.tabId, request.width, request.height)
        }
        if (cached?.scale !== request.scale) {
          setScaleCached(request.tabId, request.scale)
        }
        const frame = await tab.render(request.width, request.height)
        if (request.deferBlankFrame === true && isBlankFrame(frame.rgba)) {
          respond(request, { skipped: true })
          return
        }
        const transferred = transferableBytes(frame.rgba)
        respond(
          request,
          {
            skipped: false,
            width: frame.width,
            height: frame.height,
            rgba: transferred.bytes,
          },
          [transferred.buffer],
        )
        return
      }
      case "captureScreenshot": {
        const options: ScreenshotRequest = {
          width: request.options.width,
          height: request.options.height,
        }
        if (request.options.clip !== undefined) options.clip = request.options.clip
        if (request.options.format !== undefined) options.format = request.options.format
        if (request.options.omitBackground !== undefined) {
          options.omitBackground = request.options.omitBackground
        }
        const bytes = await getTab(request.tabId).captureScreenshot(options)
        const transferred = transferableBytes(bytes)
        respond(request, transferred.bytes, [transferred.buffer])
        return
      }
      case "evaluate": {
        respond(
          request,
          getTab(request.tabId).evaluate(
            request.source,
            request.timeoutMs === undefined ? undefined : { timeoutMs: request.timeoutMs },
          ),
        )
        return
      }
      case "dispatchInput": {
        getTab(request.tabId).dispatchInput(request.event)
        respond(request, undefined)
        return
      }
      case "setViewport": {
        setViewportCached(request.tabId, request.width, request.height)
        respond(request, undefined)
        return
      }
      case "setDeviceScaleFactor": {
        setScaleCached(request.tabId, request.scale)
        respond(request, undefined)
        return
      }
      case "deviceScaleFactor": {
        respond(request, getTab(request.tabId).deviceScaleFactor())
        return
      }
      case "url": {
        respond(request, getTab(request.tabId).url())
        return
      }
      case "title": {
        respond(request, getTab(request.tabId).title())
        return
      }
      case "text": {
        respond(request, getTab(request.tabId).text())
        return
      }
      case "lastResponse": {
        respond(request, getTab(request.tabId).lastResponse())
        return
      }
      case "contentSize": {
        respond(request, getTab(request.tabId).contentSize(request.frame))
        return
      }
      case "canGoBackForward": {
        const tab = getTab(request.tabId)
        respond(request, { canGoBack: tab.canGoBack(), canGoForward: tab.canGoForward() })
        return
      }
      case "step": {
        const stepped = getTab(request.tabId).step()
        respond(request, {
          delayMs: stepped.delayMs,
          eventTags: stepped.events.map((entry) => entry.event.tag),
        })
        return
      }
      case "setUserAgentOverride": {
        getTab(request.tabId).setUserAgentOverride(request.preset)
        respond(request, undefined)
        return
      }
      case "sessionStorage": {
        respond(request, getTab(request.tabId).sessionStorage(request.url))
        return
      }
      case "clearSessionStorage": {
        getTab(request.tabId).raw.clearSessionStorage(request.url)
        respond(request, undefined)
        return
      }
      case "inFlightCount": {
        const instance = await ensureBrowser()
        respond(request, instance.bridge.inFlightFor(getTab(request.tabId).owner()))
        return
      }
      case "isClosed": {
        respond(request, getTab(request.tabId).isClosed())
        return
      }
      case "isDisposed": {
        respond(request, getTab(request.tabId).isDisposed())
        return
      }
      case "querySelectorAll": {
        respond(request, getTab(request.tabId).querySelectorAll(request.selector))
        return
      }
      case "hitTest": {
        respond(request, getTab(request.tabId).hitTest(request.x, request.y))
        return
      }
      case "nodeBox": {
        respond(request, getTab(request.tabId).nodeBox(request.handle))
        return
      }
      case "nodeBoxes": {
        const tab = getTab(request.tabId)
        respond(
          request,
          request.handles.map((handle) => {
            try {
              return tab.nodeBox(handle)
            } catch {
              return null
            }
          }),
        )
        return
      }
      case "nodeState": {
        respond(request, getTab(request.tabId).nodeState(request.handle))
        return
      }
      case "scrollIntoView": {
        getTab(request.tabId).scrollIntoView(request.handle)
        respond(request, undefined)
        return
      }
      case "getFullAXTree": {
        respond(request, getTab(request.tabId).getFullAXTree(request.options))
        return
      }
      case "snapshotElements": {
        const tab = getTab(request.tabId)
        const raw = tab.evaluate(request.expression)
        const handles = tab.querySelectorAll("*")
        respond(request, { raw, handles })
        return
      }
      case "extensionActionView": {
        if (installedExtension === null || installedExtension.isUninstalled()) {
          throw new Error("extension is not installed")
        }
        const view = installedExtension.actionView(getTab(request.tabId))
        respond(request, { tab: view.tab === undefined ? null : Number(view.tab) })
        return
      }
      case "extensionTriggerAction": {
        if (installedExtension === null || installedExtension.isUninstalled()) {
          respond(request, null)
          return
        }
        const page = tabs.get(request.tabId)
        if (page === undefined) throw new Error(`unknown tab: ${request.tabId}`)
        const tab = installedExtension.triggerAction(page.tab)
        if (tab === null) {
          respond(request, null)
          return
        }
        respond(request, { tabId: registerTab(tab, page.contextId) })
        return
      }
      case "fitPopup": {
        const tab = getTab(request.tabId)
        const clamp = (value: number, max: number): number =>
          Math.max(request.minSize, Math.min(Math.ceil(value), max))
        setViewportCached(request.tabId, request.minSize, request.minSize)
        const width = clamp(tab.contentSize().width, request.maxWidth)
        setViewportCached(request.tabId, width, request.minSize)
        const height = clamp(tab.contentSize().height, request.maxHeight)
        respond(request, { width, height })
        return
      }
      case "captureSnapshot": {
        const instance = await ensureBrowser()
        if (request.inFlightIo === "wait") await untilNoInFlightIo(instance)
        const entry = tabs.get(request.tabId)
        const activeContext = entry === undefined ? undefined : contexts.get(entry.contextId)
        const activeContextId = activeContext?.id ?? null
        const activeTabId = entry === undefined ? null : entry.tab.id.toString()
        const started = performance.now()
        const prepare = (): BrowserSnapshot => {
          try {
            return instance.prepareSnapshot({
              mode: "live-tabs",
              inFlightIo: "abort-pending",
              dropRenderCaches: false,
            })
          } finally {
            if (instance.isFrozen()) instance.unfreezeSnapshot()
          }
        }
        const snapshot =
          automation === null ? prepare() : await automation.whileDisconnected(prepare)
        const captureMs = Math.max(1, Math.round(performance.now() - started))
        const snapshotId = nextSnapshotId
        nextSnapshotId += 1
        snapshots.set(snapshotId, snapshot)
        const tabCount = snapshot.manifest.userContexts.reduce(
          (total, ctx) => total + ctx.tabs.length,
          0,
        )
        respond(request, {
          snapshotId,
          captureMs,
          rawBytes: snapshot.memory.byteLength,
          formatVersion: snapshot.manifest.formatVersion,
          contextCount: snapshot.manifest.userContexts.length,
          tabCount,
          wallMs: snapshot.clock.wallMs,
          activeContextId,
          activeTabId,
        })
        return
      }
      case "exportSnapshot": {
        const snapshot = snapshots.get(request.snapshotId)
        if (snapshot === undefined) throw new Error(`unknown snapshot: ${request.snapshotId}`)
        const encoded = encodeSnapshotFile(snapshot)
        const { bytes, buffer } = transferableBytes(encoded)
        respond(request, bytes, [buffer])
        return
      }
      case "importSnapshot": {
        const started = performance.now()
        const snapshot = decodeSnapshotFile(request.bytes)
        const captureMs = Math.max(1, Math.round(performance.now() - started))
        const snapshotId = nextSnapshotId
        nextSnapshotId += 1
        snapshots.set(snapshotId, snapshot)
        const firstCtx = snapshot.manifest.userContexts[0]
        const firstTab = firstCtx?.tabs[0]
        const tabCount = snapshot.manifest.userContexts.reduce(
          (total, ctx) => total + ctx.tabs.length,
          0,
        )
        respond(request, {
          snapshotId,
          captureMs,
          rawBytes: snapshot.memory.byteLength,
          compressedBytes: request.bytes.byteLength,
          formatVersion: snapshot.manifest.formatVersion,
          contextCount: snapshot.manifest.userContexts.length,
          tabCount,
          wallMs: snapshot.clock.wallMs,
          activeContextId: firstCtx?.id ?? null,
          activeTabId: firstTab === undefined ? null : firstTab.toString(),
        })
        return
      }
      case "forkFromSnapshot": {
        const snapshot = snapshots.get(request.snapshotId)
        if (snapshot === undefined) throw new Error(`unknown snapshot: ${request.snapshotId}`)
        const targetCtxMeta =
          request.contextId === undefined
            ? snapshot.manifest.userContexts[0]
            : (snapshot.manifest.userContexts.find((ctx) => ctx.id === request.contextId) ??
              snapshot.manifest.userContexts[0])
        if (targetCtxMeta === undefined) {
          throw new Error("snapshot contains no user contexts to restore")
        }
        const targetTabId =
          request.tabId === undefined
            ? targetCtxMeta.tabs[0]
            : (targetCtxMeta.tabs.find((id) => id.toString() === request.tabId) ??
              targetCtxMeta.tabs[0])
        if (targetTabId === undefined) {
          throw new Error("snapshot user context contains no tabs to restore")
        }

        let networkHops = 0
        let isMain = false
        const forkNetworkLayer = Network.layer({
          onHopStart: (info) => {
            if (isMain) {
              post({
                kind: "hop-start",
                info: {
                  id: Number(info.request.id),
                  tabId: mainTabIdOf(info.request.owner),
                  owner: Number(info.request.owner),
                  method: info.request.method,
                  url: info.request.url,
                },
              })
              return
            }
            networkHops += 1
          },
          onHopSettled: (info) => {
            if (isMain) {
              post({ kind: "hop-settled", record: wireHopRecord(info) })
            }
          },
        }).pipe(
          Layer.provide(
            ProxyHttpClient.layer({ endpoint: "/api/hop" }).pipe(Layer.provide(PageHttpClient)),
          ),
        )
        const forkLayer = TinyBrowser.layerFromSnapshot({
          instantiate,
          snapshot,
          restore: {
            clock: { kind: "advance-to-host" },
            rng: { kind: "reseed-from-host" },
          },
        }).pipe(
          Layer.provide(WasmModuleLayer),
          Layer.provide(forkNetworkLayer),
          Layer.provide(
            ProxyWebSocket.layer({ endpoint: "/api/hop-ws" }).pipe(
              Layer.provide(WebSocketFactory.layer(domWebSocket)),
            ),
          ),
          Layer.provide(MemoryFileSystem.layer({})),
          Layer.provide(Wasi.layer()),
        )

        const started = performance.now()
        const forkRuntime = ManagedRuntime.make(forkLayer)
        try {
          const {
            instance: forkInstance,
            context,
            tab,
          } = await forkRuntime.runPromise(
            Effect.gen(function* () {
              const inst = yield* TinyBrowser
              const ctx = yield* TinyBrowser.bindUserContext(targetCtxMeta.id)
              const boundTab = ctx.bindTab(targetTabId)
              return { instance: inst, context: ctx, tab: boundTab }
            }),
          )
          const restoreMs = Math.max(1, Math.round(performance.now() - started))
          const forkId = nextForkId
          nextForkId += 1
          const tabId = registerTab(tab, -forkId)
          setScaleCached(tabId, request.scale)
          setViewportCached(tabId, request.width, request.height)
          forks.set(forkId, {
            forkId,
            tabId,
            runtime: forkRuntime,
            instance: forkInstance,
            context,
            tab,
            markMain: () => {
              isMain = true
            },
          })
          respond(request, {
            forkId,
            tabId,
            restoreMs,
            networkHops,
            url: tab.url(),
            title: tab.title(),
          })
        } catch (cause: unknown) {
          await forkRuntime.dispose()
          throw cause
        }
        return
      }
      case "promoteFork": {
        const fork = forks.get(request.forkId)
        if (fork === undefined) throw new Error(`unknown fork: ${request.forkId}`)
        forks.delete(request.forkId)
        const newContextId = nextContextId
        nextContextId += 1
        contexts.set(newContextId, fork.context)
        tabs.set(fork.tabId, { tab: fork.tab, contextId: newContextId })
        for (const ctxId of Array.from(contexts.keys())) {
          if (ctxId === newContextId) continue
          disposeContextById(ctxId)
        }
        const oldRuntime = mainRuntime
        mainRuntime = fork.runtime
        browser = fork.instance
        installedExtension = fork.instance.getExtensions()[0] ?? null
        automation = null
        fork.markMain()
        await oldRuntime.dispose()
        post({ kind: "browser-replaced" })
        respond(request, {
          contextId: newContextId,
          tabId: fork.tabId,
          url: fork.tab.url(),
          title: fork.tab.title(),
        })
        return
      }
      case "disposeFork": {
        const fork = forks.get(request.forkId)
        if (fork !== undefined) {
          forks.delete(request.forkId)
          disposeTabById(fork.tabId)
          if (!fork.context.isDisposed()) fork.context.dispose()
          await fork.runtime.dispose()
        }
        respond(request, undefined)
        return
      }
      case "automate": {
        const instance = await ensureBrowser()
        automation ??= new Automation(instance)
        const { bytes, buffer } = transferableBytes(await automation.run(request.step))
        respond(request, bytes, [buffer])
        return
      }
      case "disposeSnapshot": {
        snapshots.delete(request.snapshotId)
        respond(request, undefined)
        return
      }
      default: {
        const _exhaustive: never = request
        throw new Error(`unhandled worker method: ${String(_exhaustive)}`)
      }
    }
  } catch (cause: unknown) {
    respondError(request, cause)
  }
}

scope.addEventListener("message", (event) => {
  const data: unknown = event.data
  if (typeof data !== "object" || data === null) return
  const message = data as WorkerInboundMessage
  if (message.kind === "abort") {
    if (typeof message.requestId !== "number") return
    abortControllers.get(message.requestId)?.abort()
    return
  }
  if (message.kind !== "request") return
  void handleRequest(message)
})
