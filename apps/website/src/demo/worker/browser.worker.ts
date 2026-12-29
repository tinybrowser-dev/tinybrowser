import * as Layer from "effect/Layer"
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
  type BrowserSnapshot,
  type HopSettledInfo,
  type ScreenshotRequest,
} from "@tinybrowser/wasm"
import {
  createTinyBrowserFromLayer,
  type BrowserExtensionPromise,
  type BrowserTabPromise,
  type PromiseIdleOptions,
  type PromiseNavigationOptions,
  type TinyBrowserPromise,
  type UserContextPromise,
} from "@tinybrowser/wasm/promise"
import { instantiate } from "@tinybrowser/wasm/instantiate"

import { UBOL_PUBLIC_PATH } from "../../lib/ubol"
import { decodeSnapshotFile, encodeSnapshotFile } from "../snapshot-file"
import type { EngineModules } from "../wasm-assets"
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
    if (contexts.has(contextId) && tab.owner === owner) return tabId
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

const engineModules = Promise.withResolvers<EngineModules>()

const WasmModuleLayer = WasmModule.layerLoader(async (name) => {
  const module = (await engineModules.promise).get(name)
  if (module === undefined) throw new Error(`unknown tinybrowser core module: ${name}`)
  return module
})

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

let browser: TinyBrowserPromise | undefined
let browserInit: Promise<TinyBrowserPromise> | undefined
let installedExtension: BrowserExtensionPromise | null = null
let automation: Automation | null = null
let ubolFiles: Record<string, Uint8Array> | undefined
let ubolPromise: Promise<Record<string, Uint8Array>> | undefined

interface TabEntry {
  tab: BrowserTabPromise
  contextId: number
  stopEvents: () => Promise<void>
}

const contexts = new Map<number, UserContextPromise>()
const tabs = new Map<number, TabEntry>()
const viewports = new Map<number, { width: number; height: number; scale: number }>()
const skippedBlankTabs = new Set<number>()
const abortControllers = new Map<number, AbortController>()

interface ForkEntry {
  forkId: number
  tabId: number
  instance: TinyBrowserPromise
  context: UserContextPromise
  tab: BrowserTabPromise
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

async function ensureBrowser(fonts: ReadonlyArray<Uint8Array> = []): Promise<TinyBrowserPromise> {
  if (browser !== undefined) return browser
  browserInit ??= createTinyBrowserFromLayer(BrowserLayer).catch((cause: unknown) => {
    browserInit = undefined
    throw cause
  })
  const instance = await browserInit
  browser = instance
  for (const font of fonts) await instance.registerFont(font)
  return instance
}

async function untilNoInFlightIo(instance: TinyBrowserPromise): Promise<void> {
  while (instance.bridge.inFlightCount > 0) {
    await new Promise((resolve) => setTimeout(resolve, IN_FLIGHT_POLL_MS))
  }
}

async function registerTab(tab: BrowserTabPromise, contextId: number): Promise<number> {
  const tabId = nextTabId
  nextTabId += 1
  const iterator = (await tab.events())[Symbol.asyncIterator]()
  let stopped = false
  const pump = (async () => {
    while (!stopped) {
      const next = await iterator.next()
      if (next.done) break
      post({ kind: "tab-event", tabId, entry: next.value })
    }
  })().catch(() => undefined)
  const stopEvents = async (): Promise<void> => {
    if (stopped) return
    stopped = true
    await iterator.return?.(undefined).catch(() => undefined)
    await pump
  }
  tabs.set(tabId, { tab, contextId, stopEvents })
  return tabId
}

function getContext(contextId: number): UserContextPromise {
  const context = contexts.get(contextId)
  if (context === undefined) throw new Error(`unknown user context: ${contextId}`)
  return context
}

function getTab(tabId: number): BrowserTabPromise {
  const entry = tabs.get(tabId)
  if (entry === undefined) throw new Error(`unknown tab: ${tabId}`)
  return entry.tab
}

async function setViewportCached(tabId: number, width: number, height: number): Promise<void> {
  const tab = getTab(tabId)
  await tab.setViewport(width, height)
  const cached = viewports.get(tabId)
  viewports.set(tabId, { width, height, scale: cached?.scale ?? (await tab.deviceScaleFactor()) })
}

async function setScaleCached(tabId: number, scale: number): Promise<void> {
  const tab = getTab(tabId)
  await tab.setDeviceScaleFactor(scale)
  const cached = viewports.get(tabId)
  if (cached !== undefined) viewports.set(tabId, { ...cached, scale })
}

async function disposeTabById(tabId: number): Promise<void> {
  const entry = tabs.get(tabId)
  if (entry === undefined) return
  tabs.delete(tabId)
  viewports.delete(tabId)
  skippedBlankTabs.delete(tabId)
  await entry.stopEvents()
  if (!(await entry.tab.isDisposed())) await entry.tab.close()
}

async function disposeContextById(contextId: number): Promise<void> {
  const context = contexts.get(contextId)
  if (context === undefined) return
  contexts.delete(contextId)
  for (const [tabId, entry] of Array.from(tabs.entries())) {
    if (entry.contextId !== contextId) continue
    await disposeTabById(tabId)
  }
  if (!(await context.isDisposed())) await context.close()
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

function navigationOptions(
  request: Extract<WorkerRequest, { method: "navigate" | "setContent" | "traverseHistory" }>,
  signal: AbortSignal,
): PromiseNavigationOptions {
  return {
    signal,
    ...(request.waitUntil === undefined ? {} : { waitUntil: request.waitUntil }),
    ...(request.timeoutMs === undefined ? {} : { timeoutMs: request.timeoutMs }),
    ...(request.maxSteps === undefined ? {} : { maxSteps: request.maxSteps }),
    ...(request.maxIdleSteps === undefined ? {} : { maxIdleSteps: request.maxIdleSteps }),
  }
}

function idleOptions(
  request: Extract<WorkerRequest, { method: "waitForIdle" }>,
  signal: AbortSignal,
): PromiseIdleOptions {
  return {
    signal,
    ...(request.waitUntil === undefined ? {} : { waitUntil: request.waitUntil }),
    ...(request.timeoutMs === undefined ? {} : { timeoutMs: request.timeoutMs }),
    ...(request.maxSteps === undefined ? {} : { maxSteps: request.maxSteps }),
    ...(request.maxIdleSteps === undefined ? {} : { maxIdleSteps: request.maxIdleSteps }),
  }
}

async function handleRequest(request: WorkerRequest): Promise<void> {
  try {
    switch (request.method) {
      case "init": {
        engineModules.resolve(request.modules)
        await ensureBrowser(request.fonts)
        respond(request, undefined)
        return
      }
      case "setUbolEnabled": {
        const instance = await ensureBrowser()
        if (!request.enabled) {
          if (installedExtension !== null && !(await installedExtension.isUninstalled())) {
            await installedExtension.uninstall()
          }
          installedExtension = null
          respond(request, null)
          return
        }
        if (installedExtension !== null && !(await installedExtension.isUninstalled())) {
          respond(request, {
            id: installedExtension.id,
            name: installedExtension.name,
            version: installedExtension.version,
          })
          return
        }
        const files = await loadUbolFiles()
        installedExtension = await instance.installExtension(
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
        contexts.set(contextId, await instance.createUserContext())
        respond(request, contextId)
        return
      }
      case "disposeUserContext": {
        await disposeContextById(request.contextId)
        respond(request, undefined)
        return
      }
      case "createTab": {
        const tab = await getContext(request.contextId).createTab()
        const tabId = await registerTab(tab, request.contextId)
        respond(request, tabId)
        return
      }
      case "disposeTab": {
        await disposeTabById(request.tabId)
        respond(request, undefined)
        return
      }
      case "getCookies": {
        respond(request, await getContext(request.contextId).getCookies())
        return
      }
      case "contextLocalStorage": {
        respond(request, await getContext(request.contextId).localStorage(request.url))
        return
      }
      case "setCookie": {
        respond(request, await getContext(request.contextId).setCookie(request.url, request.header))
        return
      }
      case "deleteCookies": {
        await getContext(request.contextId).deleteCookies()
        respond(request, undefined)
        return
      }
      case "clearLocalStorage": {
        await getContext(request.contextId).clearLocalStorage(request.url)
        respond(request, undefined)
        return
      }
      case "takeOpenedTabs": {
        const opened = await getContext(request.contextId).takeOpenedTabs()
        const entries = await Promise.all(
          opened.map(async (entry) => {
            const tabId = await registerTab(entry.tab, request.contextId)
            let url = ""
            try {
              url = await entry.tab.url()
            } catch {
              url = ""
            }
            return { tabId, url }
          }),
        )
        respond(request, entries)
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
          await setViewportCached(request.tabId, request.width, request.height)
        }
        if (cached?.scale !== request.scale) {
          await setScaleCached(request.tabId, request.scale)
        }
        if (request.fullFrame === true) {
          const frame = await tab.render(request.width, request.height)
          if (request.deferBlankFrame === true && isBlankFrame(frame.rgba)) {
            skippedBlankTabs.add(request.tabId)
            respond(request, { skipped: true })
            return
          }
          skippedBlankTabs.delete(request.tabId)
          const transferred = transferableBytes(frame.rgba)
          respond(
            request,
            {
              skipped: false,
              width: frame.width,
              height: frame.height,
              fullFrame: true,
              scrollDx: 0,
              scrollDy: 0,
              patches: [
                {
                  x: 0,
                  y: 0,
                  width: frame.width,
                  height: frame.height,
                  rgba: transferred.bytes,
                },
              ],
            },
            [transferred.buffer],
          )
          return
        }
        const delta = await tab.renderDelta(request.width, request.height)
        if (request.deferBlankFrame === true) {
          const firstPatch = delta.patches[0]
          if (
            delta.fullFrame &&
            delta.patches.length === 1 &&
            firstPatch !== undefined &&
            isBlankFrame(firstPatch.rgba)
          ) {
            skippedBlankTabs.add(request.tabId)
            respond(request, { skipped: true })
            return
          }
          if (
            !delta.fullFrame &&
            delta.patches.length === 0 &&
            skippedBlankTabs.has(request.tabId)
          ) {
            respond(request, { skipped: true })
            return
          }
        }
        if (skippedBlankTabs.delete(request.tabId) && !delta.fullFrame) {
          const frame = await tab.render(request.width, request.height)
          const transferred = transferableBytes(frame.rgba)
          respond(
            request,
            {
              skipped: false,
              width: frame.width,
              height: frame.height,
              fullFrame: true,
              scrollDx: 0,
              scrollDy: 0,
              patches: [
                {
                  x: 0,
                  y: 0,
                  width: frame.width,
                  height: frame.height,
                  rgba: transferred.bytes,
                },
              ],
            },
            [transferred.buffer],
          )
          return
        }
        const transferables: Array<Transferable> = []
        const patches = delta.patches.map((patch) => {
          const transferred = transferableBytes(patch.rgba)
          transferables.push(transferred.buffer)
          return {
            x: patch.x,
            y: patch.y,
            width: patch.width,
            height: patch.height,
            rgba: transferred.bytes,
          }
        })
        respond(
          request,
          {
            skipped: false,
            width: delta.width,
            height: delta.height,
            fullFrame: delta.fullFrame,
            scrollDx: delta.scrollDx,
            scrollDy: delta.scrollDy,
            patches,
          },
          transferables,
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
          await getTab(request.tabId).evaluate(
            request.source,
            request.timeoutMs === undefined ? undefined : { timeoutMs: request.timeoutMs },
          ),
        )
        return
      }
      case "dispatchInput": {
        await getTab(request.tabId).dispatchInput(request.event)
        respond(request, undefined)
        return
      }
      case "setViewport": {
        await setViewportCached(request.tabId, request.width, request.height)
        respond(request, undefined)
        return
      }
      case "setDeviceScaleFactor": {
        await setScaleCached(request.tabId, request.scale)
        respond(request, undefined)
        return
      }
      case "deviceScaleFactor": {
        respond(request, await getTab(request.tabId).deviceScaleFactor())
        return
      }
      case "url": {
        respond(request, await getTab(request.tabId).url())
        return
      }
      case "title": {
        respond(request, await getTab(request.tabId).title())
        return
      }
      case "text": {
        respond(request, await getTab(request.tabId).text())
        return
      }
      case "lastResponse": {
        respond(request, await getTab(request.tabId).lastResponse())
        return
      }
      case "contentSize": {
        respond(request, await getTab(request.tabId).contentSize(request.frame))
        return
      }
      case "canGoBackForward": {
        const tab = getTab(request.tabId)
        respond(request, {
          canGoBack: await tab.canGoBack(),
          canGoForward: await tab.canGoForward(),
        })
        return
      }
      case "step": {
        const stepped = await getTab(request.tabId).step()
        respond(request, {
          delayMs: stepped.delayMs,
          eventTags: stepped.events.map((entry) => entry.event.tag),
        })
        return
      }
      case "setUserAgentOverride": {
        await getTab(request.tabId).setUserAgentOverride(request.preset)
        respond(request, undefined)
        return
      }
      case "sessionStorage": {
        respond(request, await getTab(request.tabId).sessionStorage(request.url))
        return
      }
      case "clearSessionStorage": {
        getTab(request.tabId).raw.clearSessionStorage(request.url)
        respond(request, undefined)
        return
      }
      case "inFlightCount": {
        const instance = await ensureBrowser()
        respond(request, instance.bridge.inFlightFor(getTab(request.tabId).owner))
        return
      }
      case "isClosed": {
        respond(request, await getTab(request.tabId).isClosed())
        return
      }
      case "isDisposed": {
        respond(request, await getTab(request.tabId).isDisposed())
        return
      }
      case "querySelectorAll": {
        respond(request, await getTab(request.tabId).querySelectorAll(request.selector))
        return
      }
      case "hitTest": {
        respond(request, await getTab(request.tabId).hitTest(request.x, request.y))
        return
      }
      case "nodeBox": {
        respond(request, await getTab(request.tabId).nodeBox(request.handle))
        return
      }
      case "nodeBoxes": {
        const tab = getTab(request.tabId)
        const boxes = await Promise.all(
          request.handles.map(async (handle) => {
            try {
              return await tab.nodeBox(handle)
            } catch {
              return null
            }
          }),
        )
        respond(request, boxes)
        return
      }
      case "nodeState": {
        respond(request, await getTab(request.tabId).nodeState(request.handle))
        return
      }
      case "scrollIntoView": {
        await getTab(request.tabId).scrollIntoView(request.handle)
        respond(request, undefined)
        return
      }
      case "getFullAXTree": {
        respond(request, await getTab(request.tabId).getFullAXTree(request.options))
        return
      }
      case "snapshotElements": {
        const tab = getTab(request.tabId)
        const raw = await tab.evaluate(request.expression)
        const handles = await tab.querySelectorAll("*")
        respond(request, { raw, handles })
        return
      }
      case "extensionActionView": {
        if (installedExtension === null || (await installedExtension.isUninstalled())) {
          throw new Error("extension is not installed")
        }
        const view = await installedExtension.actionView(getTab(request.tabId))
        respond(request, { tab: view.tab === undefined ? null : Number(view.tab) })
        return
      }
      case "extensionTriggerAction": {
        if (installedExtension === null || (await installedExtension.isUninstalled())) {
          respond(request, null)
          return
        }
        const page = tabs.get(request.tabId)
        if (page === undefined) throw new Error(`unknown tab: ${request.tabId}`)
        const tab = await installedExtension.triggerAction(page.tab)
        if (tab === null) {
          respond(request, null)
          return
        }
        respond(request, { tabId: await registerTab(tab, page.contextId) })
        return
      }
      case "fitPopup": {
        const tab = getTab(request.tabId)
        const clamp = (value: number, max: number): number =>
          Math.max(request.minSize, Math.min(Math.ceil(value), max))
        await setViewportCached(request.tabId, request.minSize, request.minSize)
        const width = clamp((await tab.contentSize()).width, request.maxWidth)
        await setViewportCached(request.tabId, width, request.minSize)
        const height = clamp((await tab.contentSize()).height, request.maxHeight)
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
        const prepare = async (): Promise<BrowserSnapshot> => {
          try {
            return await instance.prepareSnapshot({
              mode: "live-tabs",
              inFlightIo: "abort-pending",
              dropRenderCaches: false,
            })
          } finally {
            if (await instance.isFrozen()) await instance.unfreezeSnapshot()
          }
        }
        const snapshot =
          automation === null ? await prepare() : await automation.whileDisconnected(prepare)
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
        const forkInstance = await createTinyBrowserFromLayer(forkLayer)
        try {
          const context = await forkInstance.bindUserContext(targetCtxMeta.id)
          const tab = await context.bindTab(targetTabId)
          const restoreMs = Math.max(1, Math.round(performance.now() - started))
          const forkId = nextForkId
          nextForkId += 1
          const tabId = await registerTab(tab, -forkId)
          await setScaleCached(tabId, request.scale)
          await setViewportCached(tabId, request.width, request.height)
          forks.set(forkId, {
            forkId,
            tabId,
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
            url: await tab.url(),
            title: await tab.title(),
          })
        } catch (cause: unknown) {
          await forkInstance.close()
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
        const existingTab = tabs.get(fork.tabId)
        if (existingTab !== undefined) {
          tabs.set(fork.tabId, { ...existingTab, contextId: newContextId })
        }
        for (const ctxId of Array.from(contexts.keys())) {
          if (ctxId === newContextId) continue
          await disposeContextById(ctxId)
        }
        const oldBrowser = browser
        browser = fork.instance
        browserInit = Promise.resolve(fork.instance)
        installedExtension = (await fork.instance.getExtensions())[0] ?? null
        automation = null
        fork.markMain()
        if (oldBrowser !== undefined) await oldBrowser.close()
        respond(request, {
          contextId: newContextId,
          tabId: fork.tabId,
          url: await fork.tab.url(),
          title: await fork.tab.title(),
        })
        return
      }
      case "disposeFork": {
        const fork = forks.get(request.forkId)
        if (fork !== undefined) {
          forks.delete(request.forkId)
          await disposeTabById(fork.tabId)
          if (!(await fork.context.isDisposed())) await fork.context.close()
          await fork.instance.close()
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
