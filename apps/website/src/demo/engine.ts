import type { InputEvent } from "@tinybrowser/wasm"
import { drawPaintDeltaOverlay } from "./overlays"
import { canvasScale, setCanvasScale } from "./scale"
import type { WorkerRenderOptions, WorkerTab, WorkerUserContext } from "./worker/client"
import type { RenderDeltaResult, WireHopRecord } from "./worker/protocol"

export type HopRecord = WireHopRecord

export type StageMode = "single" | "dual" | "split"
export type SessionSlot = "a" | "b"
export type UserAgentPreset = "tinybrowser" | "chrome"

export interface SessionState {
  slot: SessionSlot
  label: string
  context: WorkerUserContext
  tab: WorkerTab
  lastSource: { kind: "url"; url: string } | { kind: "html"; url: string; html: string }
  navigated: boolean
  contentReady: boolean
  viewport: { width: number; height: number; scale: number } | null
  pump: SessionPump | null
}

export interface SessionPump {
  controller: AbortController
  settled: Promise<void>
  settleAgain: boolean
}

export interface HopEntry {
  id: number
  tabId: number | null
  owner: number
  method: string
  url: string
  record?: HopRecord
}

export const DEFAULT_VIEWPORT_WIDTH = 760
export const DEFAULT_VIEWPORT_HEIGHT = 400
export const MIN_VIEWPORT_WIDTH = 240
export const MAX_VIEWPORT_WIDTH = 1100
export const DUAL_MOBILE_WIDTH = 375

export const WEBDRIVER_KEYS: Record<string, string> = {
  Backspace: "\uE003",
  Tab: "\uE004",
  Enter: "\uE006",
  Shift: "\uE008",
  Control: "\uE009",
  Alt: "\uE00A",
  Escape: "\uE00C",
  " ": "\uE00D",
  PageUp: "\uE00E",
  PageDown: "\uE00F",
  End: "\uE010",
  Home: "\uE011",
  ArrowLeft: "\uE012",
  ArrowUp: "\uE013",
  ArrowRight: "\uE014",
  ArrowDown: "\uE015",
  Delete: "\uE017",
}

// https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-dispatchKeyEvent
const MODIFIER_ALT = 1
const MODIFIER_SHIFT = 8

export function inputModifiers(event: KeyboardEvent): number {
  return (event.altKey ? MODIFIER_ALT : 0) + (event.shiftKey ? MODIFIER_SHIFT : 0)
}

export function keyInputEvent(tag: "key-down" | "key-up", event: KeyboardEvent): InputEvent | null {
  if (event.metaKey || event.ctrlKey) return null
  const key = WEBDRIVER_KEYS[event.key] ?? (event.key.length === 1 ? event.key : null)
  if (key === null) return null
  event.preventDefault()
  return {
    tag,
    val: {
      key,
      modifiers: inputModifiers(event),
    },
  }
}

export const HIGHLIGHT_SCRIPT = `(() => {
  const id = '__tb_hl';
  const existing = document.getElementById(id);
  if (existing) { existing.remove(); return 'highlights removed'; }
  const s = document.createElement('style');
  s.id = id;
  s.textContent = 'h1,h2,h3,a { outline: 2px solid #111 !important; background: #e8e8e8 !important; color: #111 !important; }';
  (document.head || document.documentElement).appendChild(s);
  return 'highlighted ' + document.querySelectorAll('h1,h2,h3,a').length + ' headings and links';
})()`

export const DARK_CSS_SCRIPT = `(() => {
  const id = '__tb_inv';
  const existing = document.getElementById(id);
  if (existing) { existing.remove(); return 'restored original colors'; }
  const s = document.createElement('style');
  s.id = id;
  s.textContent = 'html, body, table, td, tr, div { background: #111111 !important; color: #ededed !important; border-color: #333333 !important; } a { color: #fcfcfc !important; }';
  (document.head || document.documentElement).appendChild(s);
  return 'injected monochrome dark stylesheet';
})()`

export const LINKS_SCRIPT = `Array.from(document.querySelectorAll('a[href]')).slice(0, 12).map((a, i) => (i + 1) + '. ' + (a.textContent || '').trim().slice(0, 50) + ' -> ' + a.href).join('\\n') || '(no links)'`

export function formatHopSummary(entry: HopEntry): string {
  if (!entry.record) {
    return `#${entry.id} ${entry.method} ${entry.url} -> pending…`
  }
  const rec = entry.record
  const outcomeText =
    rec.outcome.tag === "ok"
      ? `${rec.outcome.val.status} (${rec.outcome.val.bodyByteLength} B)`
      : `ERR ${rec.outcome.val}`
  const tags: Array<string> = []
  if (rec.requestHeaders.some((h) => h.name.toLowerCase() === "cookie")) tags.push("Cookie")
  if (
    rec.outcome.tag === "ok" &&
    rec.outcome.val.headers.some((h) => h.name.toLowerCase() === "set-cookie")
  ) {
    tags.push("Set-Cookie")
  }
  if (rec.outcome.tag === "ok" && rec.outcome.val.status >= 300 && rec.outcome.val.status < 400) {
    const loc = rec.outcome.val.headers.find((h) => h.name.toLowerCase() === "location")?.value
    if (loc) tags.push(`-> ${loc}`)
  }
  const suffix = tags.length > 0 ? ` [${tags.join(", ")}]` : ""
  return `#${rec.id} ${rec.method} ${rec.url} -> ${outcomeText} · ${rec.durationMs}ms${suffix}`
}

export function formatHopDetail(rec: HopRecord): string {
  const reqLines = rec.requestHeaders.map((h) => `> ${h.name}: ${h.value}`)
  const resLines =
    rec.outcome.tag === "ok"
      ? rec.outcome.val.headers.map((h) => `< ${h.name}: ${h.value}`)
      : [`< error: ${rec.outcome.val}`]
  return [`tab owner: #${rec.owner}`, ...reqLines, "", ...resLines].join("\n")
}

export function clearOverlayCanvas(target: HTMLCanvasElement): void {
  const ctx = target.getContext("2d")
  if (ctx) ctx.clearRect(0, 0, target.width, target.height)
}

const canvasTabIds = new WeakMap<HTMLCanvasElement, number>()

export function applyRenderDelta(
  context: CanvasRenderingContext2D,
  delta: RenderDeltaResult,
): void {
  const { canvas } = context
  if (canvas.width !== delta.width || canvas.height !== delta.height) {
    canvas.width = delta.width
    canvas.height = delta.height
  }
  // https://html.spec.whatwg.org/multipage/canvas.html#dom-context-2d-drawimage — shift existing pixels on scroll before blitting dirty patches.
  if (!delta.fullFrame && (delta.scrollDx !== 0 || delta.scrollDy !== 0)) {
    context.globalCompositeOperation = "copy"
    context.drawImage(canvas, delta.scrollDx, delta.scrollDy)
    context.globalCompositeOperation = "source-over"
  }
  for (const patch of delta.patches) {
    const { rgba } = patch
    const pixels =
      rgba.buffer instanceof ArrayBuffer
        ? new Uint8ClampedArray(rgba.buffer, rgba.byteOffset, rgba.byteLength)
        : new Uint8ClampedArray(rgba)
    context.putImageData(new ImageData(pixels, patch.width, patch.height), patch.x, patch.y)
  }
}

export async function paintCanvas(options: {
  session: SessionState
  targetCanvas: HTMLCanvasElement
  targetOverlay: HTMLCanvasElement
  width: number
  height: number
  isPrimary: boolean
  paintDiffEnabled: boolean
  onClearDiff: () => void
  deferBlankFrame?: boolean
}): Promise<{
  diffTimer?: ReturnType<typeof setTimeout> | undefined
  skipped: boolean
  error?: string
}> {
  const {
    session,
    targetCanvas,
    targetOverlay,
    width,
    height,
    isPrimary,
    paintDiffEnabled,
    onClearDiff,
    deferBlankFrame,
  } = options
  const ctx = targetCanvas.getContext("2d")
  if (!ctx) return { skipped: false }
  try {
    const scale = window.devicePixelRatio
    const expectedWidth = Math.max(1, Math.round(width * scale))
    const expectedHeight = Math.max(1, Math.round(height * scale))
    const needsFullFrame =
      canvasTabIds.get(targetCanvas) !== session.tab.tabId ||
      targetCanvas.width !== expectedWidth ||
      targetCanvas.height !== expectedHeight
    const renderOptions: WorkerRenderOptions = { scale }
    if (deferBlankFrame !== undefined) renderOptions.deferBlankFrame = deferBlankFrame
    if (needsFullFrame) renderOptions.fullFrame = true
    const frame = await session.tab.render(width, height, renderOptions)
    if (frame.skipped) {
      return { skipped: true }
    }
    applyRenderDelta(ctx, frame)
    canvasTabIds.set(targetCanvas, session.tab.tabId)
    if (targetOverlay.width !== frame.width || targetOverlay.height !== frame.height) {
      targetOverlay.width = frame.width
      targetOverlay.height = frame.height
    }
    setCanvasScale(targetCanvas, frame.width / width)
    setCanvasScale(targetOverlay, frame.width / width)

    let diffTimer: ReturnType<typeof setTimeout> | undefined

    if (paintDiffEnabled && isPrimary && !frame.fullFrame && frame.patches.length > 0) {
      const summary = drawPaintDeltaOverlay(targetOverlay, frame)
      if (summary && summary.changedPixels > 0) {
        diffTimer = setTimeout(onClearDiff, 650)
      }
    }

    return { diffTimer, skipped: false }
  } catch (error: unknown) {
    return { skipped: false, error: `render failed: ${formatError(error)}` }
  }
}

export function canvasPoint(
  canvas: HTMLCanvasElement,
  event: MouseEvent,
): { x: number; y: number } | null {
  const rect = canvas.getBoundingClientRect()
  if (rect.width === 0 || rect.height === 0) return null
  const scale = canvasScale(canvas)
  return {
    x: (((event.clientX - rect.left) / rect.width) * canvas.width) / scale,
    y: (((event.clientY - rect.top) / rect.height) * canvas.height) / scale,
  }
}

export function safeRead(fn: () => string): string {
  try {
    return fn()
  } catch (error: unknown) {
    return `<error: ${formatError(error)}>`
  }
}

export function formatError(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}
