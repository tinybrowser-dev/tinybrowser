import { Show, createMemo, createSignal, onSettled } from "solid-js"
import type { ScreenshotFormat } from "@tinybrowser/wasm"
import type { DemoContext } from "../panels/context"
import { formatBytes } from "../shell/console"
import "./labs.css"

type FormatKind = "png" | "jpeg"
type CaptureMode = "viewport" | "full"

interface Capture {
  url: string
  width: number
  height: number
  pixelWidth: number
  pixelHeight: number
  bytes: number
  format: FormatKind
  quality: number
  omitBackground: boolean
  filename: string
}

const FULL_PAGE_MAX_HEIGHT = 4000

const ariaBool = (value: boolean): "true" | "false" => (value ? "true" : "false")

function formatMime(kind: FormatKind): string {
  return kind === "png" ? "image/png" : "image/jpeg"
}

export function ScreenshotLab(props: { ctx: DemoContext }) {
  const [formatKind, setFormatKind] = createSignal<FormatKind>("png")
  const [quality, setQuality] = createSignal(82)
  const [mode, setMode] = createSignal<CaptureMode>("viewport")
  const [omitBackground, setOmitBackground] = createSignal(false)
  const [busy, setBusy] = createSignal(false)
  const [capture, setCapture] = createSignal<Capture | null>(null)
  const [error, setError] = createSignal("")

  let objectUrl: string | null = null

  const viewport = createMemo(() => props.ctx.viewport())

  onSettled(() => () => {
    if (objectUrl !== null) URL.revokeObjectURL(objectUrl)
  })

  async function captureScreenshot(): Promise<void> {
    if (busy()) return
    const tab = props.ctx.tab()
    if (tab === null) {
      setError("tinybrowser is still booting.")
      return
    }
    setBusy(true)
    setError("")
    try {
      const size = viewport()
      const width = Math.max(1, Math.round(size.width))
      let height = Math.max(1, Math.round(size.height))
      if (mode() === "full") {
        const content = tab.contentSize(0)
        height = Math.min(FULL_PAGE_MAX_HEIGHT, Math.max(height, Math.ceil(Number(content.height))))
      }
      const kind = formatKind()
      const format: ScreenshotFormat =
        kind === "png" ? { tag: "png" } : { tag: "jpeg", quality: quality() }
      // The renderer resizes its viewport to the requested capture size for the
      // paint and restores it afterwards, so full page needs no shell resize.
      const bytes = await tab.captureScreenshot({
        width,
        height,
        format,
        omitBackground: omitBackground(),
      })
      const scale = tab.deviceScaleFactor()
      const pixelWidth = Math.round(width * scale)
      const pixelHeight = Math.round(height * scale)
      const blob = new Blob([new Uint8Array(bytes)], { type: formatMime(kind) })
      const nextUrl = URL.createObjectURL(blob)
      if (objectUrl !== null) URL.revokeObjectURL(objectUrl)
      objectUrl = nextUrl
      setCapture({
        url: nextUrl,
        width,
        height,
        pixelWidth,
        pixelHeight,
        bytes: blob.size,
        format: kind,
        quality: quality(),
        omitBackground: omitBackground(),
        filename: `tinybrowser-${pixelWidth}x${pixelHeight}.${kind}`,
      })
    } catch (failure: unknown) {
      setError(failure instanceof Error ? failure.message : String(failure))
    } finally {
      setBusy(false)
      props.ctx.repaint()
    }
  }

  return (
    <section class="lab-shot-root" aria-label="Wasm screenshot encoder">
      <div class="lab-shot-controls">
        <div class="lab-shot-control">
          <span class="lab-shot-label">Format</span>
          <div class="lab-shot-segmented" role="group" aria-label="Screenshot format">
            <button
              type="button"
              aria-pressed={ariaBool(formatKind() === "png")}
              onClick={() => setFormatKind("png")}
            >
              PNG
            </button>
            <button
              type="button"
              aria-pressed={ariaBool(formatKind() === "jpeg")}
              onClick={() => setFormatKind("jpeg")}
            >
              JPEG
            </button>
          </div>
        </div>

        <Show when={formatKind() === "jpeg"}>
          <label class="lab-shot-control">
            <span class="lab-shot-label">
              Quality <span class="lab-shot-mono">{quality()}</span>
            </span>
            <input
              type="range"
              min={1}
              max={100}
              step={1}
              value={quality()}
              onInput={(event) => setQuality(Number.parseInt(event.currentTarget.value, 10))}
            />
          </label>
        </Show>

        <div class="lab-shot-control">
          <span class="lab-shot-label">Area</span>
          <div class="lab-shot-segmented" role="group" aria-label="Capture area">
            <button
              type="button"
              aria-pressed={ariaBool(mode() === "viewport")}
              onClick={() => setMode("viewport")}
            >
              Viewport
            </button>
            <button
              type="button"
              aria-pressed={ariaBool(mode() === "full")}
              onClick={() => setMode("full")}
            >
              Full page
            </button>
          </div>
        </div>

        <label class="lab-shot-check">
          <input
            type="checkbox"
            checked={omitBackground()}
            onChange={(event) => setOmitBackground(event.currentTarget.checked)}
          />
          Omit background
        </label>

        <button
          type="button"
          class="lab-shot-capture"
          disabled={!props.ctx.ready() || busy()}
          onClick={() => void captureScreenshot()}
        >
          {busy() ? "Encoding…" : "Capture"}
        </button>
      </div>

      <Show when={error()}>
        <p class="lab-shot-error">{error()}</p>
      </Show>

      <Show when={capture()} keyed>
        {(shot) => (
          <figure class="lab-shot-result">
            <div
              class={{
                "lab-shot-preview": true,
                "lab-shot-preview-transparent": shot.omitBackground,
              }}
            >
              <img
                src={shot.url}
                width={shot.width}
                height={shot.height}
                alt={`Encoded ${shot.format.toUpperCase()} screenshot of ${props.ctx.sessionLabel()}`}
              />
            </div>
            <figcaption class="lab-shot-meta">
              <dl class="lab-shot-stats">
                <div>
                  <dt>Dimensions</dt>
                  <dd>
                    {shot.pixelWidth} × {shot.pixelHeight}
                  </dd>
                </div>
                <div>
                  <dt>Bytes</dt>
                  <dd>{formatBytes(shot.bytes)}</dd>
                </div>
                <div>
                  <dt>Format</dt>
                  <dd>
                    {shot.format.toUpperCase()}
                    <Show when={shot.format === "jpeg"}> · q{shot.quality}</Show>
                  </dd>
                </div>
              </dl>
              <div class="lab-shot-actions">
                <a class="lab-shot-download" href={shot.url} download={shot.filename}>
                  Download
                </a>
                <button
                  type="button"
                  onClick={() => window.open(shot.url, "_blank", "noopener,noreferrer")}
                >
                  Open
                </button>
              </div>
            </figcaption>
          </figure>
        )}
      </Show>
    </section>
  )
}
