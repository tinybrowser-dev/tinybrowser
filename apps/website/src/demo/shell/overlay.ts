import type { DomRect } from "@tinybrowser/wasm"

import { canvasScale } from "../scale"

/**
 * Overlay boxes are drawn in CSS pixels of the page. The canvases hold device
 * pixels, so drawing scales the context by the canvas's device scale and a rect
 * from `BrowserTab.nodeBox` maps straight onto it. Ink comes from the theme tokens so
 * the overlay follows light and dark mode.
 */
function themeInk(canvas: HTMLCanvasElement): { ink: string; paper: string } {
  return {
    ink: getComputedStyle(canvas).color,
    paper: getComputedStyle(canvas.ownerDocument.body).backgroundColor,
  }
}

export function drawHighlightBox(
  canvas: HTMLCanvasElement,
  options: { rect: DomRect; label: string | undefined; dashed?: boolean },
): void {
  const { rect, label, dashed = false } = options
  const ctx = canvas.getContext("2d")
  if (!ctx) return
  const { ink, paper } = themeInk(canvas)
  const x = Math.min(rect.x, rect.x + rect.width)
  const y = Math.min(rect.y, rect.y + rect.height)
  const w = Math.abs(rect.width)
  const h = Math.abs(rect.height)
  const scale = canvasScale(canvas)
  const width = canvas.width / scale
  const height = canvas.height / scale

  ctx.save()
  ctx.setTransform(scale, 0, 0, scale, 0, 0)
  ctx.globalAlpha = 0.08
  ctx.fillStyle = ink
  ctx.fillRect(x, y, w, h)
  ctx.globalAlpha = 1
  ctx.strokeStyle = ink
  ctx.lineWidth = 1.5
  if (dashed) ctx.setLineDash([4, 3])
  ctx.strokeRect(x + 0.75, y + 0.75, Math.max(0, w - 1.5), Math.max(0, h - 1.5))

  if (label !== undefined && label !== "") {
    ctx.font = "600 11px ui-monospace, SFMono-Regular, Menlo, monospace"
    const padX = 6
    const boxH = 18
    const boxW = Math.min(width - 8, ctx.measureText(label).width + padX * 2)
    const tipX = Math.max(4, Math.min(x, width - boxW - 4))
    const tipY = y >= boxH + 6 ? y - boxH - 4 : Math.min(height - boxH - 4, y + h + 4)
    ctx.fillStyle = ink
    ctx.fillRect(tipX, tipY, boxW, boxH)
    ctx.fillStyle = paper
    ctx.textBaseline = "middle"
    ctx.fillText(label, tipX + padX, tipY + boxH / 2, boxW - padX * 2)
  }
  ctx.restore()
}
