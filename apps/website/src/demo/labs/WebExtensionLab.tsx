import { For, Show, createEffect, createSignal, onCleanup, onSettled, untrack } from "solid-js"
import { useAtomSet, useAtomValue } from "@effect/atom-solid"
import * as Cause from "effect/Cause"
import * as AsyncResult from "effect/reactivity/AsyncResult"
import type { InputEvent } from "@tinybrowser/wasm"

import type { ubolAtom } from "../browser-runtime"
import { applyRenderDelta, canvasPoint, formatError, keyInputEvent } from "../engine"
import type { DemoContext, WorkerOpenedTab } from "../panels/context"
import type { WorkerExtension, WorkerTab } from "../worker/client"
import { setCanvasScale } from "../scale"

export const WEB_EXTENSION_PAGE_URL = "https://www.gsmarena.com/"

const PROGRESSIVE_PAINT_INTERVAL_MS = 250
const EXTENSION_REFRESH_DEBOUNCE_MS = 300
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
  result: AsyncResult.AsyncResult<WorkerExtension | null, unknown>,
): WorkerExtension | null {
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

  const enabled = (): boolean => installedExtension(ubol()) !== null

  const installError = (): string | null => {
    const result = ubol()
    if (result.waiting) return null
    return AsyncResult.match(result, {
      onInitial: () => null,
      onFailure: (failure) => `Install failed: ${Cause.pretty(failure.cause)}`,
      onSuccess: () => null,
    })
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
      <Show when={installError()}>{(message) => <p class="lab-note">{message()}</p>}</Show>
      <p class="lab-note">
        Requests run inside tinybrowser through the demo proxy onto a canvas, so your host browser's
        ad blocker will not affect this test. The element zapper and picker don't work yet (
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

  const extension = (): WorkerExtension | null => installedExtension(ubol())

  const views = new Map<ExtensionView, { tab: WorkerTab; pageUrl: string }>()
  const sizes = new WeakMap<WorkerTab, { width: number; height: number; scale: number }>()
  const popupSizes = new WeakMap<WorkerTab, { width: number; height: number }>()
  let viewsOf: WorkerExtension | null = null
  let canvasEl: HTMLCanvasElement | undefined
  let boxEl: HTMLDivElement | undefined
  let pumping: Promise<void> = Promise.resolve()
  let refreshTimer: ReturnType<typeof setTimeout> | null = null
  let pressed = false
  let painting = false
  let paintedTabId: number | null = null

  async function disposeViews(): Promise<void> {
    for (const entry of views.values()) {
      if (!(await entry.tab.isDisposed())) await entry.tab.dispose()
    }
    views.clear()
    paintedTabId = null
  }

  function clearScheduledViewRefresh(): void {
    if (refreshTimer !== null) {
      clearTimeout(refreshTimer)
      refreshTimer = null
    }
  }

  function boxSize(): { width: number; height: number } {
    const width = Math.max(1, Math.floor(boxEl?.clientWidth ?? 320))
    const height = Math.max(1, Math.floor(boxEl?.clientHeight ?? 480))
    return { width, height }
  }

  function viewSize(id: ExtensionView, tab: WorkerTab): { width: number; height: number } {
    if (id !== "popup") return boxSize()
    return popupSizes.get(tab) ?? boxSize()
  }

  async function fitPopup(tab: WorkerTab): Promise<void> {
    const box = boxSize()
    const fitted = await tab.fitPopup(
      Math.min(POPUP_MAX_WIDTH, box.width),
      Math.min(POPUP_MAX_HEIGHT, box.height),
      POPUP_MIN_SIZE,
    )
    sizes.delete(tab)
    popupSizes.set(tab, { width: fitted.width, height: fitted.height })
  }

  async function applySize(tab: WorkerTab, width: number, height: number): Promise<void> {
    const scale = window.devicePixelRatio
    const current = sizes.get(tab)
    if (current === undefined || current.width !== width || current.height !== height)
      await tab.setViewport(width, height)
    if (current === undefined || current.scale !== scale) await tab.setDeviceScaleFactor(scale)
    sizes.set(tab, { width, height, scale })
  }

  // https://developer.chrome.com/docs/extensions/reference/api/action#popup
  async function pageUrlOf(
    id: ExtensionView,
    ext: WorkerExtension,
    page: WorkerTab,
  ): Promise<string> {
    const base = `chrome-extension://${ext.id}/`
    const tabId = (await ext.actionView(page)).tab ?? ""
    switch (id) {
      case "popup":
        return ""
      case "settings":
        return `${base}dashboard.html`
      case "report": {
        const params = new URLSearchParams({ tabid: String(tabId), url: await page.url() })
        const popup = views.get("popup")
        let level = ""
        if (popup !== undefined) {
          try {
            level = await popup.tab.evaluate(
              "document.querySelector('.filteringModeSlider')?.dataset.level ?? ''",
            )
          } catch {
            level = ""
          }
        }
        if (/^[0-3]$/.test(level)) params.set("mode", level)
        return `${base}report.html?${params.toString()}`
      }
      default: {
        const unhandled: never = id
        throw new Error(`unhandled extension view: ${String(unhandled)}`)
      }
    }
  }

  async function openView(
    id: ExtensionView,
    ext: WorkerExtension,
    page: WorkerTab,
  ): Promise<WorkerTab | null> {
    const pageUrl = await page.url()
    const existing = views.get(id)
    if (
      existing !== undefined &&
      !(await existing.tab.isDisposed()) &&
      !(await existing.tab.isClosed())
    ) {
      if (id === "settings" || existing.pageUrl === pageUrl) return existing.tab
      await existing.tab.dispose()
    }
    views.delete(id)
    let tab: WorkerTab | null
    if (id === "popup") {
      tab = await ext.triggerAction(page)
    } else {
      const context = page.context
      tab = context === null ? null : await context.createTab()
    }
    if (tab === null) return null
    const box = boxSize()
    await applySize(tab, box.width, box.height)
    if (id !== "popup") {
      const target = await pageUrlOf(id, ext, page)
      void tab.navigate(target, { waitUntil: "load" }).catch((cause: unknown) => {
        setError(formatError(cause))
      })
    }
    views.set(id, { tab, pageUrl })
    return tab
  }

  async function currentTab(): Promise<WorkerTab | null> {
    const entry = views.get(untrack(view))
    if (entry === undefined) return null
    if (await entry.tab.isDisposed()) return null
    if (await entry.tab.isClosed()) return null
    return entry.tab
  }

  // https://developer.chrome.com/docs/extensions/reference/api/action#popup — a popup that calls window.close() goes away until the action is triggered again.
  async function forgetClosed(tab: WorkerTab): Promise<void> {
    for (const [id, entry] of views) {
      if (entry.tab !== tab) continue
      views.delete(id)
      await tab.dispose()
      const label = EXTENSION_VIEWS.find((candidate) => candidate.id === id)?.label ?? id
      setBlank(true)
      setError(`The ${label.toLowerCase()} closed itself. Select ${label} to open it again.`)
    }
  }

  async function paint(): Promise<void> {
    if (painting) return
    painting = true
    try {
      const tab = await currentTab()
      const canvas = canvasEl
      if (tab === null || canvas === undefined) return
      const context = canvas.getContext("2d")
      if (context === null) return
      const { width, height } = viewSize(untrack(view), tab)
      await applySize(tab, width, height)
      const fullFrame = paintedTabId !== tab.tabId || canvas.width === 0
      const frame = await tab.render(width, height, { fullFrame })
      if (frame.skipped) return
      applyRenderDelta(context, frame)
      paintedTabId = tab.tabId
      canvas.style.width = `${width}px`
      canvas.style.height = `${height}px`
      setCanvasScale(canvas, frame.width / width)
      setBlank(false)
      setError(null)
    } catch (cause: unknown) {
      setError(`render failed: ${formatError(cause)}`)
    } finally {
      painting = false
    }
  }

  function pump(tab: WorkerTab): Promise<void> {
    const next = pumping.then(async () => {
      if (await tab.isDisposed()) return
      const ticker = setInterval(() => {
        if (refreshTimer === null) void paint()
      }, PROGRESSIVE_PAINT_INTERVAL_MS)
      try {
        await tab.waitForIdle({ waitUntil: "quiet", timeoutMs: EXTENSION_PUMP_TIMEOUT_MS })
      } catch (cause: unknown) {
        setError(formatError(cause))
      } finally {
        clearInterval(ticker)
      }
      if (await tab.isDisposed()) return
      if (await tab.isClosed()) {
        await forgetClosed(tab)
        return
      }
      if (views.get("popup")?.tab === tab) {
        try {
          await fitPopup(tab)
        } catch (cause: unknown) {
          setError(formatError(cause))
        }
      }
      await paint()
    })
    pumping = next.catch(() => undefined)
    return next
  }

  async function show(id: ExtensionView): Promise<void> {
    clearScheduledViewRefresh()
    setView(id)
    const ext = extension()
    const page = props.ctx.tab()
    if (ext === null || page === null) return
    if (viewsOf !== ext) {
      void disposeViews()
      viewsOf = ext
    }
    let tab: WorkerTab | null
    try {
      tab = await openView(id, ext, page)
    } catch (cause: unknown) {
      setError(formatError(cause))
      return
    }
    if (tab === null) {
      setError(`${ext.name} has no ${id}`)
      return
    }
    await paint()
    void pump(tab)
  }

  // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-create — the pane shows the extension's own settings and report pages when the extension opens them.
  async function claimOpened(opened: WorkerOpenedTab): Promise<boolean> {
    const ext = extension()
    const page = props.ctx.tab()
    if (ext === null || page === null) return false
    let url: string
    try {
      url = await opened.tab.url()
    } catch {
      return false
    }
    if (!url.startsWith(`chrome-extension://${ext.id}/`)) return false
    let pathname: string
    try {
      pathname = new URL(url).pathname
    } catch {
      return false
    }
    const id = EXTENSION_PAGES.get(pathname)
    if (id === undefined) return false
    const existing = views.get(id)
    if (existing !== undefined && !(await existing.tab.isDisposed())) await existing.tab.dispose()
    let pageUrl: string
    try {
      pageUrl = await page.url()
    } catch {
      return false
    }
    views.set(id, { tab: opened.tab, pageUrl })
    await show(id)
    return true
  }

  async function dispatch(event: InputEvent): Promise<void> {
    const tab = await currentTab()
    if (tab === null) return
    try {
      await tab.dispatchInput(event)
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
          void disposeViews()
          viewsOf = null
          return
        }
        void show(view())
      }),
  )

  function scheduleViewRefresh(): void {
    clearScheduledViewRefresh()
    refreshTimer = setTimeout(() => {
      refreshTimer = null
      void (async (): Promise<void> => {
        const page = props.ctx.tab()
        const current = view()
        const entry = views.get(current)
        if (page === null || entry === undefined) return
        let pageUrl: string
        try {
          pageUrl = await page.url()
        } catch {
          return
        }
        if (current !== "settings" && entry.pageUrl !== pageUrl) void show(current)
      })()
    }, EXTENSION_REFRESH_DEBOUNCE_MS)
  }

  createEffect(
    () => props.ctx.revision(),
    () =>
      untrack(() => {
        scheduleViewRefresh()
      }),
  )

  props.ctx.setOpenedTabClaim(claimOpened)

  onCleanup(() => {
    props.ctx.setOpenedTabClaim(null)
    clearScheduledViewRefresh()
    void disposeViews()
    viewsOf = null
  })

  const point = (event: MouseEvent & { currentTarget: HTMLCanvasElement }) =>
    canvasPoint(event.currentTarget, event)

  const key = (tag: "key-down" | "key-up", event: KeyboardEvent): void => {
    const input = keyInputEvent(tag, event)
    if (input !== null) void dispatch(input)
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
              onClick={() => void show(entry.id)}
            >
              {entry.label}
            </button>
          )}
        </For>
      </div>
      <div class="lab-ext-box" ref={(el) => (boxEl = el)}>
        <Show
          when={extension() !== null}
          fallback={<p class="lab-note">uBlock Origin Lite is off.</p>}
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
              void dispatch({
                tag: "pointer-down",
                val: { x: at.x, y: at.y, button: event.button },
              })
            }}
            onPointerMove={(event) => {
              if (!pressed) return
              const at = point(event)
              if (at === null) return
              void dispatch({ tag: "pointer-move", val: { x: at.x, y: at.y, button: 0 } })
            }}
            onPointerUp={(event) => {
              pressed = false
              const at = point(event)
              if (at === null) return
              void dispatch({ tag: "pointer-up", val: { x: at.x, y: at.y, button: event.button } })
            }}
            onWheel={(event) => {
              const at = point(event)
              if (at === null) return
              event.preventDefault()
              void dispatch({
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
