import { For, Show, createEffect, createSignal, onCleanup, onSettled, untrack } from "solid-js"
import { useAtomSet, useAtomValue } from "@effect/atom-solid"
import * as Cause from "effect/Cause"
import * as AsyncResult from "effect/reactivity/AsyncResult"
import type { BrowserExtension, BrowserTab, InputEvent, OpenedTab } from "@tinybrowser/wasm"

import { UBOL_VERSION } from "@/lib/ubol"

import type { ubolAtom } from "../browser-runtime"
import { WEBDRIVER_KEYS, canvasPoint, formatError, inputModifiers, safeRead } from "../engine"
import { hopsAtom } from "../hops"
import type { DemoContext } from "../panels/context"
import { setCanvasScale } from "../scale"

export const WEB_EXTENSION_PAGE_URL = "https://www.bbc.com/news"

const PROGRESSIVE_PAINT_INTERVAL_MS = 250
const EXTENSION_PUMP_TIMEOUT_MS = 5000
// https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/ui/views/extensions/extension_popup.cc — a popup is laid out from its minimum size and grows to fit its content, between 25×25 and 800×600.
const POPUP_MIN_SIZE = 25
const POPUP_MAX_WIDTH = 800
const POPUP_MAX_HEIGHT = 600

type ExtensionView = "popup" | "settings" | "report"

const EXTENSION_VIEWS: ReadonlyArray<{ id: ExtensionView; label: string }> = [
  { id: "popup", label: "Popup" },
  { id: "settings", label: "Settings" },
  { id: "report", label: "Report" },
]

const EXTENSION_PAGES: ReadonlyMap<string, ExtensionView> = new Map([
  ["/dashboard.html", "settings"],
  ["/report.html", "report"],
])

function installedExtension(
  result: AsyncResult.AsyncResult<BrowserExtension | null, unknown>,
): BrowserExtension | null {
  return AsyncResult.match(result, {
    onInitial: () => null,
    onFailure: () => null,
    onSuccess: (success) =>
      success.value === null || success.value.isUninstalled() ? null : success.value,
  })
}

export function WebExtensionControls(props: { ctx: DemoContext; ubol: typeof ubolAtom }) {
  const ubol = useAtomValue(() => props.ubol)
  const setEnabled = useAtomSet(() => props.ubol, { mode: "promise" })
  const hops = useAtomValue(() => hopsAtom)

  const enabled = (): boolean => installedExtension(ubol()) !== null

  const status = (): string => {
    const result = ubol()
    if (result.waiting) return "Installing…"
    return AsyncResult.match(result, {
      onInitial: () => "Not installed",
      onFailure: (failure) => `Install failed: ${Cause.pretty(failure.cause)}`,
      onSuccess: (success) =>
        success.value === null || success.value.isUninstalled()
          ? "Off: the extension is uninstalled"
          : `On: ${success.value.name} ${success.value.version}`,
    })
  }

  const pageRequests = (): number => {
    const tab = props.ctx.tab()
    if (tab === null) return 0
    const owner = Number(tab.owner())
    let count = 0
    for (const hop of hops().values()) if (hop.owner === owner) count += 1
    return count
  }

  async function apply(next: boolean): Promise<void> {
    await setEnabled(next)
    await props.ctx.navigate(WEB_EXTENSION_PAGE_URL)
  }

  onSettled(() => {
    void apply(true)
  })

  return (
    <div class="lab-body">
      <div class="lab-body-head">
        <button
          class="demo-action"
          type="button"
          disabled={!props.ctx.ready() || ubol().waiting}
          aria-pressed={enabled() ? "true" : "false"}
          onClick={() => void apply(!enabled())}
        >
          {enabled() ? "Turn uBlock Origin Lite off" : "Turn uBlock Origin Lite on"}
        </button>
        <button
          class="demo-action"
          type="button"
          disabled={!props.ctx.ready() || ubol().waiting}
          onClick={() => void props.ctx.navigate(WEB_EXTENSION_PAGE_URL)}
        >
          Reload the page
        </button>
      </div>
      <p class="lab-note">
        {status()}. {pageRequests()} requests on this page. The real uBlock Origin Lite{" "}
        {UBOL_VERSION} runs inside the WebAssembly engine with its own rulesets, service worker,
        storage and pages. The element zapper and picker don't work yet (
        <a href="https://github.com/tinybrowser-dev/tinybrowser/issues/697">#697</a>).
      </p>
    </div>
  )
}

export function ExtensionPane(props: { ctx: DemoContext; ubol: typeof ubolAtom }) {
  const ubol = useAtomValue(() => props.ubol)
  const [view, setView] = createSignal<ExtensionView>("popup")
  const [error, setError] = createSignal<string | null>(null)
  const [blank, setBlank] = createSignal(false)

  const extension = (): BrowserExtension | null => installedExtension(ubol())

  const views = new Map<ExtensionView, { tab: BrowserTab; pageUrl: string }>()
  const sizes = new WeakMap<BrowserTab, { width: number; height: number; scale: number }>()
  const popupSizes = new WeakMap<BrowserTab, { width: number; height: number }>()
  let viewsOf: BrowserExtension | null = null
  let canvasEl: HTMLCanvasElement | undefined
  let boxEl: HTMLDivElement | undefined
  let pumping: Promise<void> = Promise.resolve()
  let pressed = false

  function disposeViews(): void {
    for (const entry of views.values()) {
      if (!entry.tab.isDisposed()) entry.tab.dispose()
    }
    views.clear()
  }

  function boxSize(): { width: number; height: number } {
    const width = Math.max(1, Math.floor(boxEl?.clientWidth ?? 320))
    const height = Math.max(1, Math.floor(boxEl?.clientHeight ?? 480))
    return { width, height }
  }

  function viewSize(id: ExtensionView, tab: BrowserTab): { width: number; height: number } {
    if (id !== "popup") return boxSize()
    return popupSizes.get(tab) ?? boxSize()
  }

  function fitPopup(tab: BrowserTab): void {
    const box = boxSize()
    const clamp = (value: number, max: number): number =>
      Math.max(POPUP_MIN_SIZE, Math.min(Math.ceil(value), max))
    tab.setViewport(POPUP_MIN_SIZE, POPUP_MIN_SIZE)
    const width = clamp(tab.contentSize().width, Math.min(POPUP_MAX_WIDTH, box.width))
    tab.setViewport(width, POPUP_MIN_SIZE)
    const height = clamp(tab.contentSize().height, Math.min(POPUP_MAX_HEIGHT, box.height))
    sizes.delete(tab)
    popupSizes.set(tab, { width, height })
  }

  function applySize(tab: BrowserTab, width: number, height: number): void {
    const scale = window.devicePixelRatio
    const current = sizes.get(tab)
    if (current?.width !== width || current.height !== height) tab.setViewport(width, height)
    if (current?.scale !== scale) tab.setDeviceScaleFactor(scale)
    sizes.set(tab, { width, height, scale })
  }

  // https://developer.chrome.com/docs/extensions/reference/api/action#popup
  function pageUrlOf(view: ExtensionView, ext: BrowserExtension, page: BrowserTab): string {
    const base = `chrome-extension://${ext.id}/`
    const tabId = ext.actionView(page).tab ?? ""
    switch (view) {
      case "popup":
        return ""
      case "settings":
        return `${base}dashboard.html`
      case "report": {
        const params = new URLSearchParams({ tabid: String(tabId), url: page.url() })
        const popup = views.get("popup")
        const level =
          popup === undefined
            ? ""
            : safeRead(() =>
                popup.tab.evaluate(
                  "document.querySelector('.filteringModeSlider')?.dataset.level ?? ''",
                ),
              )
        if (/^[0-3]$/.test(level)) params.set("mode", level)
        return `${base}report.html?${params.toString()}`
      }
      default: {
        const unhandled: never = view
        throw new Error(`unhandled extension view: ${String(unhandled)}`)
      }
    }
  }

  function openView(id: ExtensionView, ext: BrowserExtension, page: BrowserTab): BrowserTab | null {
    const pageUrl = page.url()
    const existing = views.get(id)
    if (existing !== undefined && !existing.tab.isDisposed() && !existing.tab.isClosed()) {
      if (id === "settings" || existing.pageUrl === pageUrl) return existing.tab
      existing.tab.dispose()
    }
    views.delete(id)
    const tab = id === "popup" ? ext.triggerAction(page) : page.context.createTab()
    if (tab === null) return null
    const box = boxSize()
    applySize(tab, box.width, box.height)
    if (id !== "popup") void tab.navigate(pageUrlOf(id, ext, page), { waitUntil: "load" })
    views.set(id, { tab, pageUrl })
    return tab
  }

  function currentTab(): BrowserTab | null {
    const entry = views.get(untrack(view))
    if (entry === undefined || entry.tab.isDisposed() || entry.tab.isClosed()) return null
    return entry.tab
  }

  // https://developer.chrome.com/docs/extensions/reference/api/action#popup — a popup that calls window.close() goes away until the action is triggered again.
  function forgetClosed(tab: BrowserTab): void {
    for (const [id, entry] of views) {
      if (entry.tab !== tab) continue
      views.delete(id)
      tab.dispose()
      const label = EXTENSION_VIEWS.find((candidate) => candidate.id === id)?.label ?? id
      setBlank(true)
      setError(`The ${label.toLowerCase()} closed itself. Select ${label} to open it again.`)
    }
  }

  function paint(): void {
    const tab = currentTab()
    const canvas = canvasEl
    if (tab === null || canvas === undefined) return
    const context = canvas.getContext("2d")
    if (context === null) return
    try {
      const { width, height } = viewSize(untrack(view), tab)
      applySize(tab, width, height)
      const frame = tab.raw.render(width, height)
      canvas.width = frame.width
      canvas.height = frame.height
      canvas.style.width = `${width}px`
      canvas.style.height = `${height}px`
      setCanvasScale(canvas, frame.width / width)
      const rgba = frame.rgba
      const pixels =
        rgba.buffer instanceof ArrayBuffer
          ? new Uint8ClampedArray(rgba.buffer, rgba.byteOffset, rgba.byteLength)
          : new Uint8ClampedArray(rgba)
      context.putImageData(new ImageData(pixels, frame.width, frame.height), 0, 0)
      setBlank(false)
      setError(null)
    } catch (cause: unknown) {
      setError(`render failed: ${formatError(cause)}`)
    }
  }

  function pump(tab: BrowserTab): Promise<void> {
    const next = pumping.then(async () => {
      if (tab.isDisposed()) return
      const ticker = setInterval(paint, PROGRESSIVE_PAINT_INTERVAL_MS)
      try {
        await tab.waitForIdle({ waitUntil: "quiet", timeoutMs: EXTENSION_PUMP_TIMEOUT_MS })
      } catch (cause: unknown) {
        setError(formatError(cause))
      } finally {
        clearInterval(ticker)
      }
      if (tab.isDisposed()) return
      if (tab.isClosed()) {
        forgetClosed(tab)
        return
      }
      if (views.get("popup")?.tab === tab) fitPopup(tab)
      paint()
    })
    pumping = next.catch(() => undefined)
    return next
  }

  function show(id: ExtensionView): void {
    setView(id)
    const ext = extension()
    const page = props.ctx.tab()
    if (ext === null || page === null) return
    if (viewsOf !== ext) {
      disposeViews()
      viewsOf = ext
    }
    const tab = openView(id, ext, page)
    if (tab === null) {
      setError(`${ext.name} has no ${id}`)
      return
    }
    paint()
    void pump(tab)
  }

  // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-create — the pane shows the extension's own settings and report pages when the extension opens them.
  function claimOpened(opened: OpenedTab): boolean {
    const ext = extension()
    const page = props.ctx.tab()
    if (ext === null || page === null) return false
    const url = safeRead(() => opened.tab.url())
    if (!url.startsWith(`chrome-extension://${ext.id}/`)) return false
    const id = EXTENSION_PAGES.get(new URL(url).pathname)
    if (id === undefined) return false
    const existing = views.get(id)
    if (existing !== undefined && !existing.tab.isDisposed()) existing.tab.dispose()
    views.set(id, { tab: opened.tab, pageUrl: page.url() })
    show(id)
    return true
  }

  function dispatch(event: InputEvent): void {
    const tab = currentTab()
    if (tab === null) return
    try {
      tab.dispatchInput(event)
    } catch (cause: unknown) {
      setError(`input failed: ${formatError(cause)}`)
      return
    }
    void pump(tab).then(() => props.ctx.settle())
  }

  createEffect(
    () => [extension(), props.ctx.ready()] as const,
    ([ext, ready]) =>
      untrack(() => {
        if (!ready) return
        if (ext === null) {
          disposeViews()
          viewsOf = null
          return
        }
        show(view())
      }),
  )

  createEffect(
    () => props.ctx.revision(),
    () =>
      untrack(() => {
        const page = props.ctx.tab()
        const current = view()
        const entry = views.get(current)
        if (page === null || entry === undefined) return
        if (current !== "settings" && entry.pageUrl !== safeRead(() => page.url())) show(current)
      }),
  )

  props.ctx.setOpenedTabClaim(claimOpened)

  onCleanup(() => {
    props.ctx.setOpenedTabClaim(null)
    disposeViews()
    viewsOf = null
  })

  const point = (event: MouseEvent & { currentTarget: HTMLCanvasElement }) =>
    canvasPoint(event.currentTarget, event)

  const key = (tag: "key-down" | "key-up", event: KeyboardEvent): void => {
    if (event.metaKey || event.ctrlKey) return
    const mapped = WEBDRIVER_KEYS[event.key] ?? (event.key.length === 1 ? event.key : null)
    if (mapped === null) return
    event.preventDefault()
    dispatch({ tag, val: { key: mapped, modifiers: inputModifiers(event) } })
  }

  return (
    <section class="lab-ext-pane" aria-label="Extension pages">
      <div class="devtools-tabs" role="tablist" aria-label="Extension pages">
        <For each={EXTENSION_VIEWS}>
          {(entry) => (
            <button
              type="button"
              role="tab"
              aria-selected={view() === entry.id ? "true" : "false"}
              disabled={extension() === null}
              onClick={() => show(entry.id)}
            >
              {entry.label}
            </button>
          )}
        </For>
      </div>
      <div class="lab-ext-box" ref={(el) => (boxEl = el)}>
        <Show
          when={extension() !== null}
          fallback={
            <p class="lab-note">uBlock Origin Lite is off. Turn it on to open its pages.</p>
          }
        >
          <canvas
            ref={(el) => (canvasEl = el)}
            hidden={blank()}
            tabindex={0}
            title="Click, scroll, or type inside the extension page."
            onPointerDown={(event) => {
              const at = point(event)
              if (at === null) return
              pressed = true
              event.currentTarget.focus()
              dispatch({ tag: "pointer-down", val: { x: at.x, y: at.y, button: event.button } })
            }}
            onPointerMove={(event) => {
              if (!pressed) return
              const at = point(event)
              if (at === null) return
              dispatch({ tag: "pointer-move", val: { x: at.x, y: at.y, button: 0 } })
            }}
            onPointerUp={(event) => {
              pressed = false
              const at = point(event)
              if (at === null) return
              dispatch({ tag: "pointer-up", val: { x: at.x, y: at.y, button: event.button } })
            }}
            onWheel={(event) => {
              const at = point(event)
              if (at === null) return
              event.preventDefault()
              dispatch({
                tag: "wheel",
                val: { x: at.x, y: at.y, deltaX: 0, deltaY: event.deltaY },
              })
            }}
            onKeyDown={(event) => key("key-down", event)}
            onKeyUp={(event) => key("key-up", event)}
          />
        </Show>
      </div>
      <Show when={error()}>{(message) => <p class="lab-note">{message()}</p>}</Show>
    </section>
  )
}
