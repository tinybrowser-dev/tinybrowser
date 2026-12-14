import { For, Show, createSignal, flush, onSettled, untrack, useContext } from "solid-js"
import { RegistryContext, useAtomValue } from "@effect/atom-solid"
import * as Effect from "effect/Effect"
import * as AtomRegistry from "effect/reactivity/AtomRegistry"
import type {
  BrowserTab,
  DomRect,
  InputEvent,
  NavigationResult,
  OpenedTab,
  TinyBrowser,
  StorageCookie,
  StorageEntry,
} from "@tinybrowser/wasm"
import { ArrowLeft, ArrowRight, RotateCw } from "lucide-static"
import fetchPresetHtml from "./fixtures/fetch-cookies.html?raw"
import interactiveAppHtml from "./fixtures/interactive.html?raw"
import {
  type InspectHit,
  type RefLabel,
  drawAgentRefsOverlay,
  drawInspectOverlay,
  inspectElementAt,
} from "./overlays"
import {
  DEFAULT_VIEWPORT_HEIGHT,
  DEFAULT_VIEWPORT_WIDTH,
  DUAL_MOBILE_WIDTH,
  MAX_VIEWPORT_WIDTH,
  MIN_VIEWPORT_WIDTH,
  WEBDRIVER_KEYS,
  canvasPoint,
  clearOverlayCanvas,
  formatError,
  inputModifiers,
  paintCanvas,
  safeRead,
  type HopEntry,
  type SessionSlot,
  type SessionPump,
  type SessionState,
  type StageMode,
  type UserAgentPreset,
} from "./engine"
import type { DemoContext } from "./panels/context"
import { DEFAULT_LAB, QUICK_SITES, type LabId } from "./labs"
import { AgentPanel } from "./panels/AgentPanel"
import { ElementsPanel } from "./panels/ElementsPanel"
import { NotAnIframe, NOT_AN_IFRAME_URL } from "./labs/NotAnIframe"
import { ScreenshotLab } from "./labs/ScreenshotLab"
import { ExtensionPane, WebExtensionControls } from "./labs/WebExtensionLab"
import { ConsolePanel } from "./shell/ConsolePanel"
import { LabSwitch } from "./shell/LabSwitch"
import { NetworkPanel } from "./shell/NetworkPanel"
import { SettingsPanel } from "./shell/SettingsPanel"
import { StoragePanel } from "./shell/StoragePanel"
import { formatConsoleArgs, type ConsoleEntry } from "./shell/console"
import { drawHighlightBox } from "./shell/overlay"
import { hopsAtom } from "./hops"

const PROGRESSIVE_PAINT_INTERVAL_MS = 200
const MAX_CONSOLE_ENTRIES = 400
const VIEWPORT_RESIZE_DEBOUNCE_MS = 120
const LIVE_PAGE_URL = "https://news.ycombinator.com/"

type DemoTab = "elements" | "console" | "network" | "storage" | "accessibility" | "settings"

const DEVTOOLS_TABS: ReadonlyArray<{ id: DemoTab; label: string }> = [
  { id: "elements", label: "Elements" },
  { id: "console", label: "Console" },
  { id: "network", label: "Network" },
  { id: "storage", label: "Storage" },
  { id: "accessibility", label: "Accessibility" },
  { id: "settings", label: "Settings" },
]

interface PickCommit {
  x: number
  y: number
  seq: number
}

// Pages the labs mount themselves (inline fixtures and the /api/demo origin)
// are not a useful stage for the browse lab, so it starts from a real site
// instead.
function isLabFixtureUrl(value: string): boolean {
  try {
    const parsed = new URL(value, window.location.origin)
    return (
      parsed.hostname === "demo.tinybrowser.invalid" ||
      parsed.hostname === "tinybrowser.invalid" ||
      parsed.pathname.startsWith("/api/demo/")
    )
  } catch {
    return false
  }
}

function documentHasContent(tab: BrowserTab): boolean {
  try {
    return tab.text().trim().length > 0
  } catch {
    return false
  }
}

const ariaBool = (value: boolean): "true" | "false" => (value ? "true" : "false")

function panesFor(lab: LabId): "one" | "two" | "extension" {
  switch (lab) {
    case "iframe":
      return "two"
    case "web-extension":
      return "extension"
    default:
      return "one"
  }
}

export function DemoApp() {
  const [ready, setReady] = createSignal(false)
  const [url, setUrl] = createSignal("")
  const [canGoBack, setCanGoBack] = createSignal(false)
  const [canGoForward, setCanGoForward] = createSignal(false)

  const [lab, setLab] = createSignal<LabId>(DEFAULT_LAB)
  const [activeTabSignal, setActiveTab] = createSignal<DemoTab>("elements")
  const [stageMode, setStageMode] = createSignal<StageMode>("single")
  const [activeSlotSignal, setActiveSlotSignal] = createSignal<SessionSlot>("a")
  const [viewportWidth, setViewportWidth] = createSignal(DEFAULT_VIEWPORT_WIDTH)
  const [viewportHeight, setViewportHeight] = createSignal(DEFAULT_VIEWPORT_HEIGHT)

  const [loopPaused, setLoopPaused] = createSignal(false)
  const [uaPreset, setUaPreset] = createSignal<UserAgentPreset>("tinybrowser")
  const [inspectEnabled, setInspectEnabled] = createSignal(false)
  const [paintDiffEnabled, setPaintDiffEnabled] = createSignal(false)

  const primaryTitle = () => (stageMode() === "dual" ? "Desktop" : "Profile A")
  const secondaryTitle = () => (stageMode() === "dual" ? "Mobile" : "Profile B")

  const [evalSource, setEvalSource] = createSignal(
    "document.title + ' · ' + document.querySelectorAll('*').length + ' nodes'",
  )
  const [consoleEntries, setConsoleEntries] = createSignal<ReadonlyArray<ConsoleEntry>>([])
  const [sourceHtml, setSourceHtml] = createSignal(interactiveAppHtml)

  const registry = useContext(RegistryContext)
  const [browserRuntime, setBrowserRuntime] = createSignal<
    typeof import("./browser-runtime") | null
  >(null)
  const hopLog = useAtomValue(() => hopsAtom)
  const hops = (): ReadonlyArray<HopEntry> => Array.from(hopLog().values()).reverse()
  const requestCount = (): number => hopLog().size

  const [cookies, setCookies] = createSignal<ReadonlyArray<StorageCookie>>([])
  const [localEntries, setLocalEntries] = createSignal<ReadonlyArray<StorageEntry>>([])
  const [sessionEntries, setSessionEntries] = createSignal<ReadonlyArray<StorageEntry>>([])

  const [revision, setRevision] = createSignal(0)

  const [picking, setPicking] = createSignal(false)
  const [pickHover, setPickHover] = createSignal<{ x: number; y: number } | null>(null)
  const [pickCommit, setPickCommit] = createSignal<PickCommit | null>(null)

  let canvasEl: HTMLCanvasElement | undefined
  let overlayEl: HTMLCanvasElement | undefined
  let canvasBEl: HTMLCanvasElement | undefined
  let overlayBEl: HTMLCanvasElement | undefined
  let stackEl: HTMLElement | undefined

  let browser: TinyBrowser | null = null
  let sessionA: SessionState | null = null
  let openedTabClaim: ((opened: OpenedTab) => boolean) | null = null
  let sessionB: SessionState | null = null
  let pinnedInspect: InspectHit | null = null
  let pinHighlight: { rect: DomRect; label?: string } | null = null
  let pickPreviewHit: InspectHit | null = null
  let pickSeq = 0
  let consoleSeq = 0
  let swallowPointerUp = false
  let overlayRefs: Array<RefLabel> | null = null
  let lastRenderError: string | null = null
  let diffTimer: ReturnType<typeof setTimeout> | null = null
  let viewportFrame: number | null = null
  let viewportResizeTimer: ReturnType<typeof setTimeout> | null = null
  let stackResizeObserver: ResizeObserver | null = null

  function getActiveSession(): SessionState | null {
    return activeSlotSignal() === "b" && sessionB !== null ? sessionB : sessionA
  }

  function bumpRevision(): void {
    setRevision((value) => value + 1)
  }

  function appendConsole(entry: Omit<ConsoleEntry, "id" | "at">): void {
    consoleSeq += 1
    const next: Array<ConsoleEntry> = [
      ...consoleEntries(),
      { ...entry, id: consoleSeq, at: performance.now() },
    ]
    if (next.length > MAX_CONSOLE_ENTRIES) next.splice(0, next.length - MAX_CONSOLE_ENTRIES)
    setConsoleEntries(next)
  }

  function note(text: string, level = "info"): void {
    appendConsole({ kind: "system", level, text })
  }

  function syncHistoryButtons(tab: BrowserTab): void {
    setCanGoBack(tab.canGoBack())
    setCanGoForward(tab.canGoForward())
  }

  function clearHops(): void {
    registry.set(hopsAtom, new Map())
  }

  function activeOverlay(): HTMLCanvasElement | undefined {
    if (stageMode() === "split" && activeSlotSignal() === "b") return overlayBEl
    return overlayEl
  }

  function redrawOverlays(hoverHit: InspectHit | null): void {
    if (!overlayEl) return
    clearOverlayCanvas(overlayEl)
    if (overlayBEl) clearOverlayCanvas(overlayBEl)
    if (overlayRefs !== null && overlayRefs.length > 0) {
      const overlay = activeOverlay() ?? overlayEl
      drawAgentRefsOverlay(overlay, overlayRefs)
    }
    if (inspectEnabled()) {
      const hit = hoverHit ?? pinnedInspect
      if (hit) drawInspectOverlay(overlayEl, hit, hoverHit === null && pinnedInspect !== null)
    }
    if (pinHighlight !== null) {
      drawHighlightBox(overlayEl, { rect: pinHighlight.rect, label: pinHighlight.label })
    }
    const overlay = activeOverlay()
    if (overlay !== undefined && overlay !== overlayEl && pickPreviewHit !== null) {
      drawHighlightBox(overlay, {
        rect: pickPreviewRect(pickPreviewHit),
        label: inspectLabel(pickPreviewHit),
        dashed: true,
      })
    } else if (pickPreviewHit !== null) {
      drawHighlightBox(overlayEl, {
        rect: pickPreviewRect(pickPreviewHit),
        label: inspectLabel(pickPreviewHit),
        dashed: true,
      })
    }
  }

  function pickPreviewRect(hit: InspectHit): DomRect {
    return { x: hit.rect.x, y: hit.rect.y, width: hit.rect.w, height: hit.rect.h }
  }

  function inspectLabel(hit: InspectHit): string {
    return `${hit.tag} · ${Math.round(hit.rect.w)}×${Math.round(hit.rect.h)}`
  }

  function refreshStorageView(): void {
    const active = getActiveSession()
    if (!active) return
    const currentUrl = safeRead(() => active.tab.url())
    setCookies(active.context.getCookies())
    setLocalEntries(active.context.localStorage(currentUrl))
    setSessionEntries(active.tab.sessionStorage(currentUrl))
  }

  function setHighlight(rect: DomRect | null, label?: string): void {
    pinHighlight = rect === null ? null : { rect, label }
    redrawOverlays(null)
  }

  function setPickingState(on: boolean): void {
    setPicking(on)
    if (!on) {
      setPickHover(null)
      pickPreviewHit = null
    }
    redrawOverlays(null)
  }

  function reportRenderError(result: { error?: string }): void {
    if (result.error === undefined) {
      lastRenderError = null
      return
    }
    if (result.error === lastRenderError) return
    lastRenderError = result.error
    note(result.error, "error")
  }

  function applyViewport(session: SessionState, width: number, height: number): void {
    const scale = window.devicePixelRatio
    const current = session.viewport
    if (current?.width !== width || current.height !== height)
      session.tab.setViewport(width, height)
    if (current?.scale !== scale) session.tab.setDeviceScaleFactor(scale)
    session.viewport = { width, height, scale }
  }

  function renderStage(refreshPanels = true, deferSession: SessionState | null = null): boolean {
    if (!sessionA || !canvasEl || !overlayEl) return true
    const width = viewportWidth()
    const height = viewportHeight()
    const mode = stageMode()
    let deferredCommitted = true
    applyViewport(sessionA, width, height)
    if (sessionB) applyViewport(sessionB, width, height)

    const primaryResult = paintCanvas({
      session: sessionA,
      targetCanvas: canvasEl,
      targetOverlay: overlayEl,
      width,
      height,
      isPrimary: true,
      paintDiffEnabled: paintDiffEnabled(),
      onClearDiff: () => redrawOverlays(null),
      deferBlankFrame: deferSession === sessionA,
    })
    reportRenderError(primaryResult)
    if (deferSession === sessionA) deferredCommitted = !primaryResult.skipped
    if (!primaryResult.skipped) {
      if (diffTimer !== null) {
        clearTimeout(diffTimer)
        diffTimer = null
      }
      if (primaryResult.diffTimer) diffTimer = primaryResult.diffTimer
    }

    if (mode === "dual" && canvasBEl && overlayBEl) {
      reportRenderError(
        paintCanvas({
          session: sessionA,
          targetCanvas: canvasBEl,
          targetOverlay: overlayBEl,
          width: DUAL_MOBILE_WIDTH,
          height,
          isPrimary: false,
          paintDiffEnabled: false,
          onClearDiff: () => {},
          deferBlankFrame: deferSession === sessionA,
        }),
      )
      sessionA.tab.setViewport(width, height)
    } else if (mode === "split" && sessionB && canvasBEl && overlayBEl) {
      const sec = paintCanvas({
        session: sessionB,
        targetCanvas: canvasBEl,
        targetOverlay: overlayBEl,
        width,
        height,
        isPrimary: false,
        paintDiffEnabled: false,
        onClearDiff: () => {},
        deferBlankFrame: deferSession === sessionB,
      })
      reportRenderError(sec)
      if (deferSession === sessionB) deferredCommitted = !sec.skipped
    }

    bumpRevision()

    if (!refreshPanels) {
      redrawOverlays(null)
      return deferredCommitted
    }

    redrawOverlays(null)
    refreshStorageView()
    return deferredCommitted
  }

  function setActiveSlot(slot: SessionSlot): void {
    setActiveSlotSignal(slot)
    flush()
    pinHighlight = null
    redrawOverlays(null)
    const active = slot === "b" && sessionB !== null ? sessionB : sessionA
    if (!active) return
    const currentUrl = safeRead(() => active.tab.url())
    setUrl(currentUrl)
    syncHistoryButtons(active.tab)
    refreshStorageView()
  }

  function openSession(
    owner: TinyBrowser,
    seed: Pick<SessionState, "slot" | "label" | "lastSource">,
  ): SessionState {
    const context = owner.createUserContext()
    const session: SessionState = {
      ...seed,
      context,
      tab: context.createTab(),
      lastRgba: null,
      navigated: false,
      contentReady: false,
      viewport: null,
      pump: null,
    }
    watchSession(session)
    return session
  }

  function watchSession(session: SessionState): void {
    session.tab.setEventListener((entry) => {
      if (entry.frame !== 0n) return
      const event = entry.event
      switch (event.tag) {
        case "navigation-began":
          if (session === getActiveSession()) clearHops()
          break
        case "navigated":
          overlayRefs = null
          session.navigated = true
          session.contentReady = false
          break
        case "dom-content-loaded":
        case "load":
          session.contentReady = true
          break
        case "console":
          appendConsole({
            kind: "page",
            level: event.val[0],
            text: formatConsoleArgs(event.val[1]),
          })
          break
        case "exception-thrown":
          appendConsole({ kind: "page", level: "error", text: event.val.text })
          break
        default:
          break
      }
    })
  }

  function contentReady(session: SessionState): boolean {
    if (session.contentReady) return true
    if (!session.navigated || browser === null) return false
    if (browser.bridge.inFlightFor(session.tab.owner()) > 0) return false
    session.contentReady = documentHasContent(session.tab)
    return session.contentReady
  }

  function runPump(
    session: SessionState,
    pump: {
      freshNavigation: boolean
      run: (signal: AbortSignal) => Promise<NavigationResult>
    },
  ): Promise<boolean> {
    const previous = session.pump
    previous?.controller.abort()
    const controller = new AbortController()
    const done = (async () => {
      if (previous !== null) await previous.settled
      if (loopPaused()) controller.abort()
      return drivePump(session, pump, controller.signal)
    })()
    const entry: SessionPump = {
      controller,
      settled: done.then(
        () => undefined,
        () => undefined,
      ),
      settleAgain: false,
    }
    session.pump = entry
    void entry.settled.then(() => {
      if (session.pump === entry) {
        session.pump = null
        if (entry.settleAgain && !controller.signal.aborted) settleSession(session)
      }
      routeOpenedTabs(session)
    })
    return done
  }

  // https://html.spec.whatwg.org/multipage/document-sequences.html#creating-a-new-top-level-traversable — the demo shows one viewport per session, so a tab the page opens loads in that viewport.
  function routeOpenedTabs(session: SessionState): void {
    for (const opened of session.tab.context.takeOpenedTabs()) {
      if (session === getActiveSession() && openedTabClaim?.(opened) === true) continue
      const url = safeRead(() => opened.tab.url())
      opened.tab.dispose()
      if (/^https?:\/\//i.test(url)) void navigateSession(session, url)
    }
  }

  async function drivePump(
    session: SessionState,
    pump: {
      freshNavigation: boolean
      run: (signal: AbortSignal) => Promise<NavigationResult>
    },
    signal: AbortSignal,
  ): Promise<boolean> {
    if (pump.freshNavigation) {
      session.navigated = false
      session.contentReady = false
    }
    const ticker = setInterval(() => {
      if (signal.aborted || !contentReady(session)) return
      renderStage(false, session)
    }, PROGRESSIVE_PAINT_INTERVAL_MS)
    let result: NavigationResult
    try {
      result = await pump.run(signal)
    } finally {
      clearInterval(ticker)
    }
    if (session === getActiveSession()) setUrl(result.url)
    syncHistoryButtons(session.tab)
    switch (result.reason) {
      case "aborted":
        if (loopPaused()) {
          renderStage()
        }
        return false
      case "navigation-failed":
        note(`navigation-failed: ${result.error ?? "unknown"}`, "error")
        renderStage()
        return false
      case "step-cap":
        note(`stopped after ${result.idleSteps} idle steps (timer loop)`)
        renderStage()
        return true
      case "timeout":
      case "load":
      case "fragment":
      case "domcontentloaded":
      case "networkidle":
      case "quiet":
        renderStage()
        return true
      default: {
        const unhandled: never = result.reason
        throw new Error(`unhandled navigation reason: ${String(unhandled)}`)
      }
    }
  }

  function settleSession(session: SessionState): void {
    const running = session.pump
    if (running !== null && !running.controller.signal.aborted) {
      running.settleAgain = true
      return
    }
    void runPump(session, {
      freshNavigation: false,
      run: (signal) => session.tab.waitForIdle({ signal, waitUntil: "quiet" }),
    })
  }

  async function navigateSession(session: SessionState, targetUrl: string): Promise<boolean> {
    const normalized = /^https?:\/\//i.test(targetUrl) ? targetUrl : `https://${targetUrl}`
    if (session === getActiveSession()) {
      setUrl(normalized)
    }
    pinnedInspect = null
    pinHighlight = null
    overlayRefs = null
    session.lastRgba = null
    session.lastSource = { kind: "url", url: normalized }
    return runPump(session, {
      freshNavigation: true,
      run: (signal) => session.tab.navigate(normalized, { signal, waitUntil: "quiet" }),
    })
  }

  async function mountSession(
    session: SessionState,
    targetUrl: string,
    html: string,
  ): Promise<boolean> {
    pinnedInspect = null
    pinHighlight = null
    overlayRefs = null
    session.lastRgba = null
    session.lastSource = { kind: "html", url: targetUrl, html }
    return runPump(session, {
      freshNavigation: true,
      run: (signal) => session.tab.setContent(html, targetUrl, { signal, waitUntil: "quiet" }),
    })
  }

  function traverseSession(session: SessionState, direction: "back" | "forward"): void {
    overlayRefs = null
    void runPump(session, {
      freshNavigation: true,
      run: (signal) =>
        direction === "back"
          ? session.tab.traverseHistory(-1, { signal, waitUntil: "quiet" })
          : session.tab.traverseHistory(1, { signal, waitUntil: "quiet" }),
    })
  }

  async function openUrlInActive(targetUrl: string): Promise<boolean> {
    const active = getActiveSession()
    if (!active) return false
    clearHops()
    return navigateSession(active, targetUrl)
  }

  async function openFixtureInActive(targetUrl: string, html: string): Promise<boolean> {
    const active = getActiveSession()
    if (!active) return false
    clearHops()
    setSourceHtml(html)
    return mountSession(active, targetUrl, html)
  }

  function reloadActive(): void {
    const active = getActiveSession()
    if (!active) return
    if (active.lastSource.kind === "url") {
      void openUrlInActive(active.lastSource.url)
    } else {
      void openFixtureInActive(active.lastSource.url, active.lastSource.html)
    }
  }

  async function reloadBothSessions(): Promise<void> {
    if (!sessionA) return
    clearHops()
    if (sessionA.lastSource.kind === "url") {
      await navigateSession(sessionA, sessionA.lastSource.url)
    } else {
      await mountSession(sessionA, sessionA.lastSource.url, sessionA.lastSource.html)
    }
    if (sessionB) {
      if (sessionB.lastSource.kind === "url") {
        await navigateSession(sessionB, sessionB.lastSource.url)
      } else {
        await mountSession(sessionB, sessionB.lastSource.url, sessionB.lastSource.html)
      }
    }
  }

  function dispatchInputTo(session: SessionState, event: InputEvent): void {
    try {
      session.tab.dispatchInput(event)
    } catch (error: unknown) {
      note(`input error: ${formatError(error)}`, "error")
      return
    }
    if (loopPaused()) {
      renderStage()
      return
    }
    settleSession(session)
  }

  function dispatchClickAt(session: SessionState, point: { x: number; y: number }): void {
    try {
      session.tab.dispatchInput({ tag: "pointer-down", val: { x: point.x, y: point.y, button: 0 } })
      session.tab.dispatchInput({ tag: "pointer-up", val: { x: point.x, y: point.y, button: 0 } })
    } catch (error: unknown) {
      note(`click error: ${formatError(error)}`, "error")
      return
    }
    if (loopPaused()) {
      renderStage()
      return
    }
    settleSession(session)
  }

  function runEval(sourceOverride?: string, label?: string): void {
    const active = getActiveSession()
    if (!active) return
    const source = (sourceOverride ?? evalSource()).trim()
    if (!source) return
    if (sourceOverride !== undefined) setEvalSource(sourceOverride)
    const started = performance.now()
    try {
      const value = active.tab.evaluate(source)
      const elapsed = (performance.now() - started).toFixed(1)
      const prefix = label ? `${label} (${elapsed}ms)` : `eval (${elapsed}ms)`
      appendConsole({ kind: "eval", level: "eval", text: `${prefix} → ${value}` })
      renderStage()
    } catch (error: unknown) {
      appendConsole({
        kind: "eval",
        level: "error",
        text: `eval threw: ${formatError(error)}`,
      })
    }
  }

  function runBoundedInfiniteLoopTest(): void {
    const active = getActiveSession()
    if (!active) return
    const started = performance.now()
    setEvalSource("while (true) {}")
    try {
      const value = active.tab.evaluate("while (true) {}", { timeoutMs: 200 })
      appendConsole({ kind: "eval", level: "eval", text: `evaluate returned: ${value}` })
    } catch (error: unknown) {
      const elapsed = Math.round(performance.now() - started)
      appendConsole({
        kind: "eval",
        level: "error",
        text: `QuickJS-ng interrupted while(true){} after ${elapsed}ms (host tab stayed responsive): ${formatError(error)}`,
      })
    }
  }

  async function runMultiTabBenchmark(): Promise<void> {
    if (!browser) return
    const count = 8
    const started = performance.now()
    const results: Array<string> = []
    for (let index = 0; index < count; index += 1) {
      const t0 = performance.now()
      const context = browser.createUserContext()
      const html = `<!doctype html><title>Tab ${index + 1}</title><body><p id="n">${index + 1}</p></body><script>document.getElementById("n").textContent = "tab-" + (${index + 1} * 10);</script>`
      const tab = context.createTab()
      await tab.setContent(html, `https://tab-${index + 1}.example/`, { waitUntil: "load" })
      const value = tab.evaluate('document.getElementById("n").textContent')
      results.push(
        `tab[${index}] ${tab.title()} -> ${value} (${(performance.now() - t0).toFixed(1)}ms)`,
      )
      context.dispose()
    }
    const totalMs = (performance.now() - started).toFixed(1)
    note(`spawned ${count} independent QuickJS-ng + Blitz contexts in ${totalMs}ms`)
    for (const line of results) note(line)
  }

  function ensureSessionB(): void {
    if (!browser || sessionB !== null || sessionA === null) return
    sessionB = openSession(browser, {
      slot: "b",
      label: "Profile B",
      lastSource: sessionA.lastSource,
    })
  }

  function selectTab(tab: DemoTab): void {
    setActiveTab(tab)
    if (tab === "storage") refreshStorageView()
  }

  function viewportHeightFor(width: number): number {
    if (stackEl === undefined) return viewportHeight()
    const boxWidth = stackEl.clientWidth
    const boxHeight = stackEl.clientHeight
    if (boxWidth <= 0 || boxHeight <= 0) return viewportHeight()
    return Math.max(1, Math.round((boxHeight * width) / boxWidth))
  }

  function scheduleViewportRender(width: number): void {
    setViewportWidth(width)
    setViewportHeight(viewportHeightFor(width))
    if (viewportFrame !== null) return
    viewportFrame = requestAnimationFrame(() => {
      viewportFrame = null
      renderStage()
    })
  }

  // The layout sizes the canvas box, and the engine renders at that box's own
  // pixel size so a page is never stretched or squashed by CSS scaling.
  function fitViewportToStack(): void {
    if (stackEl === undefined) return
    const available = stackEl.clientWidth
    if (available <= 0) return
    const width = Math.min(MAX_VIEWPORT_WIDTH, Math.max(MIN_VIEWPORT_WIDTH, available))
    if (width === viewportWidth() && viewportHeightFor(width) === viewportHeight()) return
    scheduleViewportRender(width)
  }

  function scheduleStackFit(): void {
    if (viewportResizeTimer !== null) clearTimeout(viewportResizeTimer)
    viewportResizeTimer = setTimeout(() => {
      viewportResizeTimer = null
      fitViewportToStack()
    }, VIEWPORT_RESIZE_DEBOUNCE_MS)
  }

  function scrollViewport(deltaY: number): void {
    const active = getActiveSession()
    if (!active) return
    dispatchInputTo(active, {
      tag: "wheel",
      val: { x: viewportWidth() / 2, y: viewportHeight() / 2, deltaX: 0, deltaY },
    })
  }

  function stepOnce(): void {
    const active = getActiveSession()
    if (!active) return
    const started = performance.now()
    const stepped = active.tab.step()
    const nextDelay = stepped.delayMs
    const events = stepped.events
    const elapsed = (performance.now() - started).toFixed(1)
    const eventTags =
      events.length > 0 ? events.map((event) => event.event.tag).join(", ") : "(no events)"
    const nextText = nextDelay === null ? "idle" : `next timer in ${String(nextDelay)}ms`
    note(`stepped 1 tick (${elapsed}ms) · ${nextText} · events: ${eventTags}`)
    syncHistoryButtons(active.tab)
    renderStage()
  }

  function toggleLoopPaused(): void {
    const next = !loopPaused()
    setLoopPaused(next)
    flush()
    if (next) {
      sessionA?.pump?.controller.abort()
      sessionB?.pump?.controller.abort()
      return
    }
    const active = getActiveSession()
    if (active) settleSession(active)
  }

  function toggleInspect(): void {
    const next = !inspectEnabled()
    setInspectEnabled(next)
    if (!next) pinnedInspect = null
    flush()
    redrawOverlays(null)
  }

  function togglePaintDiff(): void {
    const next = !paintDiffEnabled()
    setPaintDiffEnabled(next)
    if (!next && sessionA !== null) sessionA.lastRgba = null
  }

  function applyUserAgent(preset: UserAgentPreset): void {
    const active = getActiveSession()
    if (!active) return
    active.tab.setUserAgentOverride(preset)
    setUaPreset(preset)
    if (active.lastSource.kind === "url") {
      void openUrlInActive(active.lastSource.url)
    } else {
      renderStage()
    }
  }

  function injectCookie(): void {
    const active = getActiveSession()
    if (!active) return
    const currentUrl = safeRead(() => active.tab.url())
    const targetUrl =
      currentUrl.startsWith("http://") || currentUrl.startsWith("https://")
        ? currentUrl
        : `${window.location.origin}/`
    const token = Math.random().toString(36).slice(2, 8)
    active.context.setCookie(targetUrl, `lab_secret=${token}; Path=/; HttpOnly`)
    refreshStorageView()
  }

  function clearStorage(): void {
    const active = getActiveSession()
    if (!active) return
    const currentUrl = safeRead(() => active.tab.url())
    active.context.deleteCookies()
    active.context.clearLocalStorage(currentUrl)
    active.tab.raw.clearSessionStorage(currentUrl)
    refreshStorageView()
  }

  function readLiveDom(): void {
    const active = getActiveSession()
    if (!active) return
    setSourceHtml(safeRead(() => active.tab.evaluate("document.documentElement.outerHTML")))
  }

  function mountEditorHtml(): void {
    void openFixtureInActive(`${window.location.origin}/api/demo/hello.txt`, sourceHtml())
  }

  function isPickTarget(slot: SessionSlot): boolean {
    return stageMode() === "split" ? activeSlotSignal() === slot : slot === "a"
  }

  function pickTargetSession(slot: SessionSlot): SessionState | null {
    return slot === "b" && stageMode() === "split" ? sessionB : sessionA
  }

  function pickHitAt(session: SessionState, point: { x: number; y: number }): InspectHit | null {
    return inspectElementAt((source) => session.tab.evaluate(source), point.x, point.y)
  }

  function canvasHandlers(slot: SessionSlot) {
    return {
      onPointerMove: (event: PointerEvent & { currentTarget: HTMLCanvasElement }) => {
        if (picking() && isPickTarget(slot)) {
          const session = pickTargetSession(slot)
          const point = canvasPoint(event.currentTarget, event)
          if (!session || !point) return
          setPickHover(point)
          pickPreviewHit = pickHitAt(session, point)
          redrawOverlays(null)
          return
        }
        if (!inspectEnabled() || slot !== "a" || !sessionA) return
        const point = canvasPoint(event.currentTarget, event)
        if (!point) return
        const hit = inspectElementAt((src) => sessionA?.tab.evaluate(src) ?? "", point.x, point.y)
        redrawOverlays(hit)
      },
      onPointerLeave: () => {
        if (picking() && isPickTarget(slot)) {
          setPickHover(null)
          pickPreviewHit = null
          redrawOverlays(null)
        }
        if (inspectEnabled() && slot === "a") redrawOverlays(null)
      },
      onPointerDown: (event: PointerEvent & { currentTarget: HTMLCanvasElement }) => {
        const targetSession = pickTargetSession(slot)
        if (!targetSession) return
        const point = canvasPoint(event.currentTarget, event)
        if (!point) return

        if (picking() && isPickTarget(slot)) {
          event.preventDefault()
          pickSeq += 1
          setPickCommit({ x: point.x, y: point.y, seq: pickSeq })
          setPicking(false)
          setPickHover(null)
          pickPreviewHit = null
          swallowPointerUp = true
          redrawOverlays(null)
          return
        }

        if (stageMode() === "split") setActiveSlot(slot)
        event.currentTarget.focus()

        if (inspectEnabled() && slot === "a") {
          pinnedInspect = inspectElementAt(
            (src) => targetSession.tab.evaluate(src),
            point.x,
            point.y,
          )
          redrawOverlays(null)
          if (pinnedInspect) {
          }
          return
        }

        dispatchInputTo(targetSession, {
          tag: "pointer-down",
          val: { x: point.x, y: point.y, button: event.button },
        })
      },
      onPointerUp: (event: PointerEvent & { currentTarget: HTMLCanvasElement }) => {
        if (swallowPointerUp) {
          swallowPointerUp = false
          return
        }
        if (picking() && isPickTarget(slot)) return
        if (inspectEnabled() && slot === "a") return
        const targetSession = pickTargetSession(slot)
        if (!targetSession) return
        const point = canvasPoint(event.currentTarget, event)
        if (!point) return
        dispatchInputTo(targetSession, {
          tag: "pointer-up",
          val: { x: point.x, y: point.y, button: event.button },
        })
      },
      onKeyDown: (event: KeyboardEvent) => {
        const targetSession = pickTargetSession(slot)
        if (!targetSession || event.metaKey || event.ctrlKey) return
        const mapped = WEBDRIVER_KEYS[event.key] ?? (event.key.length === 1 ? event.key : null)
        if (mapped === null) return
        event.preventDefault()
        dispatchInputTo(targetSession, {
          tag: "key-down",
          val: {
            key: mapped,
            modifiers: inputModifiers(event),
          },
        })
      },
      onKeyUp: (event: KeyboardEvent) => {
        const targetSession = pickTargetSession(slot)
        if (!targetSession || event.metaKey || event.ctrlKey) return
        const mapped = WEBDRIVER_KEYS[event.key] ?? (event.key.length === 1 ? event.key : null)
        if (mapped === null) return
        event.preventDefault()
        dispatchInputTo(targetSession, {
          tag: "key-up",
          val: {
            key: mapped,
            modifiers: inputModifiers(event),
          },
        })
      },
      onWheel: (event: WheelEvent & { currentTarget: HTMLCanvasElement }) => {
        const targetSession = pickTargetSession(slot)
        if (!targetSession) return
        const point = canvasPoint(event.currentTarget, event)
        if (!point) return
        event.preventDefault()
        dispatchInputTo(targetSession, {
          tag: "wheel",
          val: { x: point.x, y: point.y, deltaX: 0, deltaY: event.deltaY },
        })
      },
    }
  }

  async function ensureLivePage(): Promise<void> {
    const active = getActiveSession()
    if (active === null) return
    const current = safeRead(() => active.tab.url())
    if (!isLabFixtureUrl(current)) return
    await openUrlInActive(LIVE_PAGE_URL)
  }

  async function selectLab(id: LabId): Promise<void> {
    setLab(id)
    if (!ready()) return
    pinHighlight = null
    overlayRefs = null
    redrawOverlays(null)
    flush()
    switch (id) {
      case "browse":
        setStageMode("single")
        setActiveSlot("a")
        await ensureLivePage()
        break
      case "iframe":
        setStageMode("single")
        setActiveSlot("a")
        flush()
        fitViewportToStack()
        await openUrlInActive(NOT_AN_IFRAME_URL)
        break
      case "ax-tree":
        setStageMode("single")
        setActiveSlot("a")
        break
      case "html":
        setStageMode("single")
        setActiveSlot("a")
        await openFixtureInActive("https://demo.tinybrowser.invalid/", interactiveAppHtml)
        break
      case "profiles": {
        setStageMode("split")
        ensureSessionB()
        const target = `${window.location.origin}/api/demo/hello.txt`
        const a = sessionA
        if (a) await mountSession(a, target, fetchPresetHtml)
        const b = sessionB
        if (b) await mountSession(b, target, fetchPresetHtml)
        break
      }
      case "viewports":
        setStageMode("dual")
        setActiveSlot("a")
        break
      case "screenshot":
        setStageMode("single")
        setActiveSlot("a")
        break
      case "web-extension":
        setStageMode("single")
        setActiveSlot("a")
        break
      default: {
        const unhandled: never = id
        throw new Error(`unhandled lab: ${String(unhandled)}`)
      }
    }
    flush()
    fitViewportToStack()
    renderStage()
  }

  async function boot(): Promise<void> {
    try {
      const runtime = await import("./browser-runtime")
      const started = await Effect.runPromise(
        AtomRegistry.getResult(registry, runtime.browserAtom, { suspendOnWaiting: true }),
      )
      browser = started
      setBrowserRuntime(runtime)
      sessionA = openSession(started, {
        slot: "a",
        label: "Profile A",
        lastSource: { kind: "url", url: LIVE_PAGE_URL },
      })

      setReady(true)

      const live = sessionA
      const loadedLive = await openUrlInActive(LIVE_PAGE_URL)
      const replaced = live.lastSource.kind !== "url" || live.lastSource.url !== LIVE_PAGE_URL
      if (!loadedLive && !replaced) {
        await openFixtureInActive("https://demo.tinybrowser.invalid/", interactiveAppHtml)
        note("Could not reach /api/hop. Loaded the playground fixture instead.", "error")
      }
      if (lab() !== DEFAULT_LAB) void selectLab(lab())
    } catch (error: unknown) {
      setConsoleEntries([
        {
          id: 1,
          kind: "system",
          level: "error",
          at: performance.now(),
          text: ["Could not start @tinybrowser/wasm.", "", `Detail: ${formatError(error)}`].join(
            "\n",
          ),
        },
      ])
    }
  }

  onSettled(() => {
    void boot()
    return () => {
      if (diffTimer !== null) clearTimeout(diffTimer)
      if (viewportFrame !== null) cancelAnimationFrame(viewportFrame)
      if (viewportResizeTimer !== null) clearTimeout(viewportResizeTimer)
      stackResizeObserver?.disconnect()
    }
  })

  const primaryHandlers = canvasHandlers("a")
  const secondaryHandlers = canvasHandlers("b")

  const ctx: DemoContext = {
    ready: () => ready(),
    tab: () => getActiveSession()?.tab ?? null,
    sessionLabel: () => getActiveSession()?.label ?? "Profile A",
    revision: () => revision(),
    viewport: () => ({ width: viewportWidth(), height: viewportHeight() }),
    highlight: (rect, label) => untrack(() => setHighlight(rect, label)),
    overlayRefs: (items) =>
      untrack(() => {
        overlayRefs =
          items === null
            ? null
            : items.map((item) => ({
                rect: { x: item.rect.x, y: item.rect.y, w: item.rect.width, h: item.rect.height },
                label: item.label,
              }))
        redrawOverlays(null)
      }),
    repaint: () => untrack(() => void renderStage()),
    settle: () =>
      untrack(() => {
        const active = getActiveSession()
        if (active) settleSession(active)
      }),
    setOpenedTabClaim: (claim) => {
      openedTabClaim = claim
    },
    navigate: (targetUrl) => untrack(() => openUrlInActive(targetUrl)),
    mountHtml: (targetUrl, html) => untrack(() => openFixtureInActive(targetUrl, html)),
    clickAt: (x, y) =>
      untrack(() => {
        const active = getActiveSession()
        if (active) dispatchClickAt(active, { x, y })
      }),
    picking: () => picking(),
    setPicking: (on) => setPickingState(on),
    pickHover: () => pickHover(),
    pickCommit: () => pickCommit(),
  }

  function tabCount(id: DemoTab): string | null {
    if (id === "console") return String(consoleEntries().length)
    if (id === "network") return String(requestCount())
    if (id === "storage") {
      return String(cookies().length + localEntries().length + sessionEntries().length)
    }
    return null
  }

  const addressBar = () => (
    <div class="engine-chrome">
      <div class="demo-nav-btns" role="group" aria-label="Session history">
        <button
          type="button"
          disabled={!canGoBack()}
          title="Back"
          aria-label="Back"
          onClick={() => {
            const active = getActiveSession()
            if (active) traverseSession(active, "back")
          }}
        >
          <span class="icon" aria-hidden="true" innerHTML={ArrowLeft} />
        </button>
        <button
          type="button"
          disabled={!canGoForward()}
          title="Forward"
          aria-label="Forward"
          onClick={() => {
            const active = getActiveSession()
            if (active) traverseSession(active, "forward")
          }}
        >
          <span class="icon" aria-hidden="true" innerHTML={ArrowRight} />
        </button>
        <button
          type="button"
          disabled={!ready()}
          title="Reload"
          aria-label="Reload"
          onClick={reloadActive}
        >
          <span class="icon" aria-hidden="true" innerHTML={RotateCw} />
        </button>
      </div>
      <input
        class="engine-url"
        type="url"
        placeholder="https://news.ycombinator.com/"
        spellcheck={false}
        aria-label="URL"
        value={url()}
        onInput={(event) => setUrl(event.currentTarget.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            const target = url().trim()
            if (target) void openUrlInActive(target)
          }
        }}
      />
      <button
        class="demo-action engine-go"
        type="button"
        disabled={!ready()}
        onClick={() => {
          const target = url().trim()
          if (target) void openUrlInActive(target)
        }}
      >
        Go
      </button>
    </div>
  )

  return (
    <div class="demo">
      <LabSwitch active={lab()} onSelect={(id) => void selectLab(id)} />

      <div class="demo-workspace" data-lab={lab()}>
        <div class="demo-stage-col">
          <Show when={lab() === "iframe"}>{addressBar()}</Show>

          <div class="lab-panes" data-panes={panesFor(lab())}>
            <section class="engine-pane" aria-label="tinybrowser viewport">
              <Show when={lab() !== "iframe"}>{addressBar()}</Show>
              <Show when={lab() === "browse"}>
                <div class="quick-sites" role="group" aria-label="Quick sites">
                  <For each={QUICK_SITES}>
                    {(site) => (
                      <button
                        type="button"
                        disabled={!ready()}
                        onClick={() => void openUrlInActive(site.url)}
                      >
                        {site.label}
                      </button>
                    )}
                  </For>
                </div>
              </Show>

              <div class="lab-stage" data-mode={stageMode()}>
                <div class="lab-viewport" data-active={String(activeSlotSignal() === "a")}>
                  <div class="lab-vp-head">
                    <span class="strong">{primaryTitle()}</span>
                  </div>
                  <div
                    class="lab-canvas-stack"
                    ref={(el) => {
                      stackEl = el
                      stackResizeObserver?.disconnect()
                      stackResizeObserver =
                        typeof ResizeObserver === "undefined"
                          ? null
                          : new ResizeObserver(() => scheduleStackFit())
                      stackResizeObserver?.observe(el)
                    }}
                  >
                    <canvas
                      ref={(el) => {
                        canvasEl = el
                      }}
                      width={viewportWidth()}
                      height={viewportHeight()}
                      tabindex={0}
                      title="Click, scroll, or type inside the rendered page."
                      data-picking={String(picking())}
                      {...primaryHandlers}
                    />
                    <canvas
                      ref={(el) => {
                        overlayEl = el
                      }}
                      class="lab-overlay-canvas"
                      width={viewportWidth()}
                      height={viewportHeight()}
                      aria-hidden="true"
                    />
                  </div>
                </div>

                <div class="lab-viewport" hidden={stageMode() === "single"}>
                  <div class="lab-vp-head">
                    <span class="strong">{secondaryTitle()}</span>
                  </div>
                  <div class="lab-canvas-stack">
                    <canvas
                      ref={(el) => {
                        canvasBEl = el
                      }}
                      width={DUAL_MOBILE_WIDTH}
                      height={viewportHeight()}
                      tabindex={0}
                      title="Secondary viewport"
                      data-picking={String(picking())}
                      {...secondaryHandlers}
                    />
                    <canvas
                      ref={(el) => {
                        overlayBEl = el
                      }}
                      class="lab-overlay-canvas"
                      width={DUAL_MOBILE_WIDTH}
                      height={viewportHeight()}
                      aria-hidden="true"
                    />
                  </div>
                </div>
              </div>
            </section>

            <Show when={lab() === "iframe"}>
              <NotAnIframe ctx={ctx} />
            </Show>

            <Show when={lab() === "web-extension" ? browserRuntime() : null}>
              {(runtime) => <ExtensionPane ctx={ctx} ubol={runtime().ubolAtom} />}
            </Show>
          </div>

          <Show when={lab() === "html"}>
            <div class="lab-body">
              <div class="lab-body-head">
                <button class="demo-action" type="button" disabled={!ready()} onClick={readLiveDom}>
                  Read live DOM
                </button>
                <button
                  class="demo-action"
                  type="button"
                  disabled={!ready()}
                  onClick={mountEditorHtml}
                >
                  Mount HTML
                </button>
              </div>
              <textarea
                class="lab-textarea"
                rows={8}
                spellcheck={false}
                aria-label="HTML source"
                value={sourceHtml()}
                onInput={(event) => setSourceHtml(event.currentTarget.value)}
              />
            </div>
          </Show>

          <Show when={lab() === "profiles"}>
            <div class="lab-body">
              <div class="lab-body-head">
                <button
                  class="demo-action"
                  type="button"
                  disabled={!ready()}
                  onClick={() => void reloadBothSessions()}
                >
                  Reload both
                </button>
                <button
                  class="demo-action"
                  type="button"
                  disabled={!ready()}
                  onClick={refreshStorageView}
                >
                  Refresh storage
                </button>
              </div>
            </div>
          </Show>

          <Show when={lab() === "screenshot"}>
            <ScreenshotLab ctx={ctx} />
          </Show>

          <Show when={lab() === "web-extension" ? browserRuntime() : null}>
            {(runtime) => <WebExtensionControls ctx={ctx} ubol={runtime().ubolAtom} />}
          </Show>
        </div>

        <aside class="demo-devtools" id="demo-devtools" aria-label="DevTools">
          <div class="devtools-tabs" role="tablist" aria-label="DevTools tabs">
            <For each={DEVTOOLS_TABS}>
              {(tab) => (
                <button
                  type="button"
                  role="tab"
                  aria-selected={ariaBool(activeTabSignal() === tab.id)}
                  onClick={() => selectTab(tab.id)}
                >
                  {tab.label}
                  <Show when={tabCount(tab.id)}>
                    {(count) => <span class="devtools-count">{count()}</span>}
                  </Show>
                </button>
              )}
            </For>
          </div>

          <div class="devtools-body">
            <div class="devtools-panel" role="tabpanel" hidden={activeTabSignal() !== "elements"}>
              <ElementsPanel ctx={ctx} active={() => activeTabSignal() === "elements"} />
            </div>

            <div
              class="devtools-panel devtools-panel-pad"
              role="tabpanel"
              hidden={activeTabSignal() !== "console"}
            >
              <ConsolePanel
                ready={ready()}
                entries={consoleEntries()}
                evalSource={evalSource()}
                onEvalSource={setEvalSource}
                onRun={runEval}
                onBoundedLoop={runBoundedInfiniteLoopTest}
                onBenchmark={() => void runMultiTabBenchmark()}
              />
            </div>

            <div
              class="devtools-panel devtools-panel-pad"
              role="tabpanel"
              hidden={activeTabSignal() !== "network"}
            >
              <NetworkPanel hops={hops()} />
            </div>

            <div
              class="devtools-panel devtools-panel-pad"
              role="tabpanel"
              hidden={activeTabSignal() !== "storage"}
            >
              <StoragePanel
                ready={ready()}
                cookies={cookies()}
                localEntries={localEntries()}
                sessionEntries={sessionEntries()}
                onInjectCookie={injectCookie}
                onClear={clearStorage}
                onRefresh={refreshStorageView}
              />
            </div>

            <div
              class="devtools-panel devtools-panel-pad"
              role="tabpanel"
              hidden={activeTabSignal() !== "accessibility"}
            >
              <AgentPanel
                ctx={ctx}
                active={() => activeTabSignal() === "accessibility"}
                showRefs={() => lab() === "ax-tree"}
              />
            </div>

            <div
              class="devtools-panel devtools-panel-pad"
              role="tabpanel"
              hidden={activeTabSignal() !== "settings"}
            >
              <SettingsPanel
                ready={ready()}
                viewportWidth={viewportWidth()}
                viewportHeight={viewportHeight()}
                onViewportWidth={scheduleViewportRender}
                onScroll={scrollViewport}
                inspectEnabled={inspectEnabled()}
                onInspect={toggleInspect}
                paintDiffEnabled={paintDiffEnabled()}
                onPaintDiff={togglePaintDiff}
                loopPaused={loopPaused()}
                onLoop={toggleLoopPaused}
                onStep={stepOnce}
                uaPreset={uaPreset()}
                onUserAgent={applyUserAgent}
              />
            </div>
          </div>
        </aside>
      </div>
    </div>
  )
}
