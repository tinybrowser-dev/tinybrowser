import type {
  UserContext,
  BrowserTab,
  FetchHeader,
  FetchOutcome,
  HopSettledInfo,
} from "@tinybrowser/wasm"
import { drawPaintDiffOverlay } from "./overlays"
import { canvasScale, setCanvasScale } from "./scale"

export interface HopRecord {
  id: number
  owner: number
  method: string
  url: string
  requestHeaders: Array<FetchHeader>
  outcome: FetchOutcome
  durationMs: number
}

export function hopRecord(info: HopSettledInfo): HopRecord {
  return {
    id: Number(info.request.id),
    owner: Number(info.request.owner),
    method: info.request.method,
    url: info.request.url,
    requestHeaders: info.request.headers,
    outcome: info.outcome,
    durationMs: Math.round(info.durationMs),
  }
}

export type StageMode = "single" | "dual" | "split"
export type SessionSlot = "a" | "b"
export type UserAgentPreset = "tinybrowser" | "chrome"

export interface SessionState {
  slot: SessionSlot
  label: string
  context: UserContext
  tab: BrowserTab
  lastRgba: Uint8Array | null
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

export function inputModifiers(event: KeyboardEvent): number {
  return (event.altKey ? 1 : 0) + (event.shiftKey ? 8 : 0)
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
      ? `${rec.outcome.val.status} (${rec.outcome.val.body.byteLength} B)`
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

export function paintCanvas(options: {
  session: SessionState
  targetCanvas: HTMLCanvasElement
  targetOverlay: HTMLCanvasElement
  width: number
  height: number
  isPrimary: boolean
  paintDiffEnabled: boolean
  onClearDiff: () => void
  deferBlankFrame?: boolean
}): { diffTimer?: ReturnType<typeof setTimeout>; skipped: boolean; error?: string } {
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
    const frame = session.tab.raw.render(width, height)
    if (deferBlankFrame === true && isBlankFrame(frame.rgba)) {
      return { skipped: true }
    }
    targetCanvas.width = frame.width
    targetCanvas.height = frame.height
    targetOverlay.width = frame.width
    targetOverlay.height = frame.height
    setCanvasScale(targetCanvas, frame.width / width)
    setCanvasScale(targetOverlay, frame.width / width)

    const rgba = frame.rgba
    const pixels =
      rgba.buffer instanceof ArrayBuffer
        ? new Uint8ClampedArray(rgba.buffer, rgba.byteOffset, rgba.byteLength)
        : new Uint8ClampedArray(rgba)
    ctx.putImageData(new ImageData(pixels, frame.width, frame.height), 0, 0)

    let diffTimer: ReturnType<typeof setTimeout> | undefined

    if (paintDiffEnabled && session.lastRgba !== null && isPrimary) {
      const summary = drawPaintDiffOverlay(targetOverlay, session.lastRgba, frame.rgba)
      if (summary && summary.changedPixels > 0) {
        diffTimer = setTimeout(onClearDiff, 650)
      }
    }

    if (isPrimary) {
      session.lastRgba = paintDiffEnabled ? new Uint8Array(frame.rgba) : null
    }

    return { diffTimer, skipped: false }
  } catch (error: unknown) {
    return { skipped: false, error: `render failed: ${formatError(error)}` }
  }
}

function isBlankFrame(rgba: Uint8Array): boolean {
  const stride = 4 * 97
  for (let i = 0; i < rgba.length; i += stride) {
    if (!(rgba[i] >= 250 && rgba[i + 1] >= 250 && rgba[i + 2] >= 250 && rgba[i + 3] >= 250)) {
      return false
    }
  }
  return true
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
