import { For, Show, createMemo, createSignal, flush, onSettled } from "solid-js"

import type { DemoContext } from "../panels/context"
import { formatBytes } from "../shell/console"
import type { SnapshotMetaWire, WorkerBrowser, WorkerFork } from "../worker/client"
import "./labs.css"

interface ForkCardState {
  fork: WorkerFork
  shortId: string
  label: string
  width: number
  height: number
  scale: number
  canvas: HTMLCanvasElement | null
}

function paintRgba(
  canvas: HTMLCanvasElement,
  frame: { rgba: Uint8Array; width: number; height: number },
): void {
  if (canvas.width !== frame.width || canvas.height !== frame.height) {
    canvas.width = frame.width
    canvas.height = frame.height
  }
  const context = canvas.getContext("2d")
  if (context === null) return
  const clamped = new Uint8ClampedArray(frame.rgba.byteLength)
  clamped.set(frame.rgba)
  context.putImageData(new ImageData(clamped, frame.width, frame.height), 0, 0)
}

export function SnapshotLab(props: {
  ctx: DemoContext
  browser: () => WorkerBrowser | null
  onPromoteFork: (forkId: number) => Promise<{ url: string; title: string }>
}) {
  const [snapshot, setSnapshot] = createSignal<SnapshotMetaWire | null>(null)
  const [compressedBytes, setCompressedBytes] = createSignal<number | null>(null)
  const [forks, setForks] = createSignal<ReadonlyArray<ForkCardState>>([])
  const [lineage, setLineage] = createSignal<ReadonlyArray<string>>(["main"])
  const [busy, setBusy] = createSignal(false)
  const [dragging, setDragging] = createSignal(false)
  const [notice, setNotice] = createSignal("")
  const [error, setError] = createSignal("")

  let fileInputRef: HTMLInputElement | null = null
  let branchCounter = 1
  const forkCanvases = new Map<number, HTMLCanvasElement>()

  const avgRestoreMs = createMemo(() => {
    const list = forks()
    if (list.length === 0) return null
    const sum = list.reduce((total, item) => total + item.fork.restoreMs, 0)
    return Math.round(sum / list.length)
  })

  const totalRestoreNetworkHops = createMemo(() =>
    forks().reduce((total, item) => total + item.fork.networkHops, 0),
  )

  onSettled(() => () => {
    const browser = props.browser()
    const currentSnapshot = snapshot()
    if (browser !== null) {
      void dropForks().catch(() => undefined)
      if (currentSnapshot !== null) {
        void browser.disposeSnapshot(currentSnapshot.snapshotId).catch(() => undefined)
      }
    }
  })

  async function dropForks(promotedForkId?: number): Promise<void> {
    const dropped = forks().filter((card) => card.fork.forkId !== promotedForkId)
    forkCanvases.clear()
    setForks([])
    await Promise.all(dropped.map((card) => card.fork.dispose()))
  }

  async function paintFork(card: ForkCardState): Promise<void> {
    const canvas = forkCanvases.get(card.fork.forkId) ?? card.canvas
    if (canvas === null) return
    const result = await card.fork.tab.render(card.width, card.height, {
      scale: card.scale,
      deferBlankFrame: false,
    })
    if (!result.skipped) {
      paintRgba(canvas, result)
    }
  }

  async function captureMainSnapshot(browser: WorkerBrowser): Promise<SnapshotMetaWire> {
    const tab = props.ctx.tab()
    if (tab === null) throw new Error("tinybrowser is still booting.")
    const previous = snapshot()
    const meta = await browser.captureSnapshot(tab, { inFlightIo: "abort" })
    setSnapshot(meta)
    setCompressedBytes(null)
    if (previous !== null) {
      void browser.disposeSnapshot(previous.snapshotId).catch(() => undefined)
    }
    return meta
  }

  async function forkMain(): Promise<void> {
    if (busy()) return
    const browser = props.browser()
    if (browser === null) {
      setError("tinybrowser is still booting.")
      return
    }
    setBusy(true)
    setError("")
    setNotice("")
    try {
      const meta = await captureMainSnapshot(browser)
      const vp = props.ctx.viewport()
      const width = Math.max(320, Math.round(vp.width))
      const height = Math.max(200, Math.round(vp.height))
      const scale = Math.min(window.devicePixelRatio || 1, 2)
      const fork = await browser.forkFromSnapshot({
        snapshotId: meta.snapshotId,
        contextId: meta.activeContextId,
        tabId: meta.activeTabId,
        width,
        height,
        scale,
      })
      const index = branchCounter
      branchCounter += 1
      const card: ForkCardState = {
        fork,
        shortId: `#${index}`,
        label: `Fork #${index}`,
        width,
        height,
        scale,
        canvas: null,
      }
      setForks((prev) => [...prev, card])
      flush()
      await new Promise<void>((resolve) => {
        setTimeout(resolve, 0)
      })
      await paintFork(card)
    } catch (cause: unknown) {
      setError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setBusy(false)
    }
  }

  async function promoteCard(card: ForkCardState): Promise<void> {
    if (busy()) return
    const browser = props.browser()
    if (browser === null) return
    setBusy(true)
    setError("")
    setNotice("")
    try {
      await props.onPromoteFork(card.fork.forkId)
      await dropForks(card.fork.forkId)
      branchCounter = 1
      setLineage((prev) => [...prev, card.shortId])
      setCompressedBytes(null)
    } catch (cause: unknown) {
      setError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setBusy(false)
    }
  }

  async function handleForkPointer(
    card: ForkCardState,
    event: MouseEvent,
    button: number,
  ): Promise<void> {
    const canvas = forkCanvases.get(card.fork.forkId) ?? card.canvas
    if (canvas === null || busy()) return
    const rect = canvas.getBoundingClientRect()
    if (rect.width <= 0 || rect.height <= 0) return
    const x = ((event.clientX - rect.left) / rect.width) * card.width
    const y = ((event.clientY - rect.top) / rect.height) * card.height
    try {
      await card.fork.tab.dispatchInput({ tag: "pointer-down", val: { x, y, button } })
      await card.fork.tab.dispatchInput({ tag: "pointer-up", val: { x, y, button } })
      await card.fork.tab.waitForIdle({ waitUntil: "quiet", timeoutMs: 500, maxIdleSteps: 12 })
      await paintFork(card)
    } catch (cause: unknown) {
      setError(cause instanceof Error ? cause.message : String(cause))
    }
  }

  async function removeFork(forkId: number): Promise<void> {
    const target = forks().find((item) => item.fork.forkId === forkId)
    if (target === undefined) return
    forkCanvases.delete(forkId)
    setForks((prev) => prev.filter((item) => item.fork.forkId !== forkId))
    await target.fork.dispose().catch(() => undefined)
  }

  async function clearForks(): Promise<void> {
    if (busy()) return
    branchCounter = 1
    await dropForks().catch(() => undefined)
  }

  async function downloadSnapshot(): Promise<void> {
    if (busy()) return
    const browser = props.browser()
    if (browser === null) {
      setError("tinybrowser is still booting.")
      return
    }
    setBusy(true)
    setError("")
    try {
      const meta = await captureMainSnapshot(browser)
      const encoded = await browser.exportSnapshot(meta.snapshotId)
      setCompressedBytes(encoded.byteLength)
      const blob = new Blob([new Uint8Array(encoded)], { type: "application/octet-stream" })
      const url = URL.createObjectURL(blob)
      const link = document.createElement("a")
      link.href = url
      link.download = `tinybrowser-snapshot-${meta.snapshotId}.snap`
      document.body.appendChild(link)
      link.click()
      link.remove()
      setTimeout(() => URL.revokeObjectURL(url), 1000)
      setNotice(
        `Saved ${formatBytes(encoded.byteLength)} gzipped snapshot (from ${formatBytes(meta.rawBytes)} raw). Refresh and drop it back in to wake cold.`,
      )
    } catch (cause: unknown) {
      setError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setBusy(false)
    }
  }

  async function importSnapshotFile(file: File): Promise<void> {
    const browser = props.browser()
    if (browser === null) {
      setError("tinybrowser is still booting.")
      return
    }
    setBusy(true)
    setError("")
    setNotice("")
    try {
      const bytes = new Uint8Array(await file.arrayBuffer())
      const previous = snapshot()
      const meta = await browser.importSnapshot(bytes)
      setSnapshot(meta)
      setCompressedBytes(bytes.byteLength)
      if (previous !== null) {
        void browser.disposeSnapshot(previous.snapshotId).catch(() => undefined)
      }
      const vp = props.ctx.viewport()
      const width = Math.max(320, Math.round(vp.width))
      const height = Math.max(200, Math.round(vp.height))
      const scale = Math.min(window.devicePixelRatio || 1, 2)
      const fork = await browser.forkFromSnapshot({
        snapshotId: meta.snapshotId,
        contextId: meta.activeContextId,
        tabId: meta.activeTabId,
        width,
        height,
        scale,
      })
      await props.onPromoteFork(fork.forkId)
      await dropForks()
      branchCounter = 1
      setLineage([file.name])
      setNotice(
        `Woke main browser from ${file.name} (${formatBytes(bytes.byteLength)} -> ${formatBytes(meta.rawBytes)}, ${fork.restoreMs} ms, 0 reqs).`,
      )
    } catch (cause: unknown) {
      setError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setBusy(false)
    }
  }

  function onFileInputChange(event: Event): void {
    const input = event.currentTarget as HTMLInputElement
    const file = input.files?.[0]
    input.value = ""
    if (file !== undefined) void importSnapshotFile(file)
  }

  function onDrop(event: DragEvent): void {
    event.preventDefault()
    setDragging(false)
    const file = event.dataTransfer?.files?.[0]
    if (file !== undefined) void importSnapshotFile(file)
  }

  return (
    <div
      class={dragging() ? "lab-snap-root lab-snap-dragging" : "lab-snap-root"}
      onDragOver={(event) => {
        event.preventDefault()
        setDragging(true)
      }}
      onDragLeave={() => setDragging(false)}
      onDrop={onDrop}
    >
      <div class="lab-snap-controls">
        <div class="lab-snap-actions">
          <button
            type="button"
            class="demo-action lab-snap-primary"
            disabled={busy()}
            onClick={() => void forkMain()}
          >
            {busy() ? "Forking..." : "Fork"}
          </button>
          <div class="lab-snap-secondary">
            <button
              type="button"
              class="demo-action"
              disabled={busy()}
              onClick={() => void downloadSnapshot()}
            >
              Save .snap
            </button>
            <button
              type="button"
              class="demo-action"
              disabled={busy()}
              onClick={() => fileInputRef?.click()}
            >
              Load .snap
            </button>
            <Show when={forks().length > 0}>
              <button
                type="button"
                class="demo-action"
                disabled={busy()}
                onClick={() => void clearForks()}
              >
                Clear
              </button>
            </Show>
          </div>
          <input
            ref={(el) => {
              fileInputRef = el
            }}
            type="file"
            accept=".snap,application/octet-stream"
            hidden
            onChange={onFileInputChange}
          />
        </div>
      </div>

      <Show when={snapshot() !== null || lineage().length > 1}>
        <div class="lab-snap-receipts" role="status" aria-live="polite">
          <span>lineage: {lineage().join(" / ")}</span>
          <Show when={snapshot()}>
            {(meta) => (
              <>
                <span>snapshot: {meta().captureMs} ms</span>
                <span>
                  memory: {formatBytes(meta().rawBytes)}
                  <Show when={compressedBytes()}>{(gz) => ` (gz: ${formatBytes(gz())})`}</Show>
                </span>
              </>
            )}
          </Show>
          <Show when={avgRestoreMs()}>{(ms) => <span>restore avg: {ms()} ms</span>}</Show>
          <Show when={forks().length > 0}>
            <span>network: {totalRestoreNetworkHops()} reqs</span>
          </Show>
        </div>
      </Show>

      <Show when={notice().length > 0}>
        <p class="lab-note">{notice()}</p>
      </Show>

      <Show when={error().length > 0}>
        <p class="lab-shot-error" role="alert">
          {error()}
        </p>
      </Show>

      <Show
        when={forks().length > 0}
        fallback={
          <p class="lab-note">
            Hit <strong>Fork</strong> to clone the live browser above with 0 network requests. Click
            inside any fork to diverge, then hit <strong>Set as main</strong> to promote it and keep
            branching.
          </p>
        }
      >
        <div class="lab-snap-grid">
          <For each={forks()}>
            {(card) => (
              <div class="lab-snap-card">
                <div class="lab-snap-card-head">
                  <span class="lab-snap-card-title">{card.label}</span>
                  <span class="lab-snap-card-meta">
                    {card.fork.restoreMs} ms · {card.fork.networkHops} reqs
                  </span>
                  <div class="lab-snap-card-actions">
                    <button
                      type="button"
                      class="lab-snap-promote"
                      disabled={busy()}
                      onClick={() => void promoteCard(card)}
                    >
                      Set as main
                    </button>
                    <button
                      type="button"
                      class="lab-snap-close"
                      aria-label={`Dispose ${card.label}`}
                      onClick={() => void removeFork(card.fork.forkId)}
                    >
                      x
                    </button>
                  </div>
                </div>
                <canvas
                  class="lab-snap-canvas"
                  ref={(el) => {
                    card.canvas = el
                    forkCanvases.set(card.fork.forkId, el)
                  }}
                  onClick={(event) => void handleForkPointer(card, event, 0)}
                  onContextMenu={(event) => {
                    event.preventDefault()
                    void handleForkPointer(card, event, 2)
                  }}
                />
              </div>
            )}
          </For>
        </div>
      </Show>
    </div>
  )
}
