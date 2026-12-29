import { applyRenderDelta } from "../engine"
import type { AutomationStep } from "../worker/protocol"
import type { WorkerBrowser, WorkerTab } from "../worker/client"

const LOADING_PAINT_INTERVAL_MS = 250

export interface Screen {
  canvas: HTMLCanvasElement
  width: number
  height: number
}

export interface StageHost {
  browser: WorkerBrowser
  screens: ReadonlyArray<Screen>
  signal: AbortSignal
  untilPlaying: () => Promise<void>
  setNote: (screen: number, note: string | null) => void
}

export function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms))
}

export class Stage {
  readonly browser: WorkerBrowser
  private readonly host: StageHost
  private readonly screenTabs = new Map<number, number>()

  constructor(host: StageHost) {
    this.browser = host.browser
    this.host = host
  }

  async beat(ms: number): Promise<void> {
    await sleep(ms)
    await this.host.untilPlaying()
    this.host.signal.throwIfAborted()
  }

  note(screen: number, note: string | null): void {
    this.host.setNote(screen, note)
  }

  size(screen: number): { width: number; height: number; scale: number } {
    const { canvas, width, height } = this.screen(screen)
    return { width, height, scale: (canvas.clientWidth * window.devicePixelRatio) / width }
  }

  async createTab(): Promise<WorkerTab> {
    const context = await this.browser.createUserContext()
    return context.createTab()
  }

  async load(screen: number, tab: WorkerTab, url: string): Promise<void> {
    const { width, height, scale } = this.size(screen)
    await tab.setViewport(width, height)
    await tab.setDeviceScaleFactor(scale)
    let loading = true
    const navigation = tab.navigate(url, { waitUntil: "networkidle" }).finally(() => {
      loading = false
    })
    while (loading) {
      await Promise.race([navigation, sleep(LOADING_PAINT_INTERVAL_MS)])
      await this.paint(screen, tab, true)
    }
    const result = await navigation
    if (result.reason === "navigation-failed") {
      throw new Error(`Could not load ${new URL(url).hostname}: ${result.error ?? "unknown error"}`)
    }
    await this.paint(screen, tab)
  }

  async click(screen: number, tab: WorkerTab, point: { x: number; y: number }): Promise<void> {
    const val = { ...point, button: 0 }
    await tab.dispatchInput({ tag: "pointer-down", val })
    await tab.dispatchInput({ tag: "pointer-up", val })
    await this.paint(screen, tab)
  }

  async paint(screen: number, tab: WorkerTab, deferBlankFrame = false): Promise<void> {
    const { width, height, scale } = this.size(screen)
    const { canvas } = this.screen(screen)
    const context = canvas.getContext("2d")
    if (context === null) throw new Error("canvas has no 2d context")
    const fullFrame = this.screenTabs.get(screen) !== tab.tabId || canvas.width === 0
    const frame = await tab.render(width, height, { scale, deferBlankFrame, fullFrame })
    if (frame.skipped) return
    applyRenderDelta(context, frame)
    this.screenTabs.set(screen, tab.tabId)
  }

  async automate(screen: number, step: AutomationStep): Promise<void> {
    const png = await this.browser.automate(step)
    const bitmap = await createImageBitmap(new Blob([new Uint8Array(png)], { type: "image/png" }))
    this.resize(screen, bitmap.width, bitmap.height).drawImage(bitmap, 0, 0)
    this.screenTabs.delete(screen)
    bitmap.close()
  }

  clear(screen: number): void {
    const { canvas } = this.screen(screen)
    this.resize(screen, canvas.width, canvas.height)
    this.screenTabs.delete(screen)
    this.note(screen, null)
  }

  private screen(index: number): Screen {
    const screen = this.host.screens[index]
    if (screen === undefined) throw new Error(`scene has no screen ${index}`)
    return screen
  }

  private resize(index: number, width: number, height: number): CanvasRenderingContext2D {
    const { canvas } = this.screen(index)
    const context = canvas.getContext("2d")
    if (context === null) throw new Error("canvas has no 2d context")
    canvas.width = width
    canvas.height = height
    return context
  }
}
