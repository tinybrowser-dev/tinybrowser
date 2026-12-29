import { canvasScale } from "./scale"

export interface InspectHit {
  tag: string
  id: string
  className: string
  text: string
  rect: { x: number; y: number; w: number; h: number }
  font: string
  color: string
  bg: string
  display: string
}

export interface RefLabel {
  rect: { x: number; y: number; w: number; h: number }
  label: string
}

export interface PaintDiffSummary {
  changedPixels: number
  totalPixels: number
  percent: number
}

export async function inspectElementAt(
  evalJs: (source: string) => Promise<string>,
  x: number,
  y: number,
): Promise<InspectHit | null> {
  const rx = Math.round(x)
  const ry = Math.round(y)
  const script = `(() => {
    const el = document.elementFromPoint(${rx}, ${ry});
    if (!el) return "";
    const r = el.getBoundingClientRect();
    const cs = getComputedStyle(el);
    return JSON.stringify({
      tag: el.tagName.toLowerCase(),
      id: el.id || "",
      className: typeof el.className === "string" ? el.className.trim().slice(0, 60) : "",
      text: (el.textContent || "").replace(/\\s+/g, " ").trim().slice(0, 60),
      rect: { x: r.left, y: r.top, w: r.width, h: r.height },
      font: cs.fontSize + " " + (cs.fontFamily || "").split(",")[0].trim(),
      color: cs.color || "",
      bg: cs.backgroundColor || "",
      display: cs.display || ""
    });
  })()`
  try {
    const raw = await evalJs(script)
    if (!raw) return null
    return JSON.parse(raw) as InspectHit
  } catch {
    return null
  }
}

export function drawInspectOverlay(
  canvas: HTMLCanvasElement,
  hit: InspectHit | null,
  pinned: boolean,
): void {
  const ctx = canvas.getContext("2d")
  if (!ctx) return
  if (!hit) return

  const { x, y, w, h } = hit.rect
  const scale = canvasScale(canvas)
  const width = canvas.width / scale
  const height = canvas.height / scale
  ctx.save()
  ctx.setTransform(scale, 0, 0, scale, 0, 0)
  ctx.fillStyle = pinned ? "rgba(255, 90, 31, 0.22)" : "rgba(37, 99, 235, 0.18)"
  ctx.strokeStyle = pinned ? "#ff5a1f" : "#2563eb"
  ctx.lineWidth = 1.5
  ctx.fillRect(x, y, w, h)
  ctx.strokeRect(x + 0.5, y + 0.5, Math.max(0, w - 1), Math.max(0, h - 1))

  const idPart = hit.id ? `#${hit.id}` : ""
  const classPart = hit.className ? `.${hit.className.split(/\s+/).slice(0, 2).join(".")}` : ""
  const label = `${hit.tag}${idPart}${classPart} · ${Math.round(w)}×${Math.round(h)} · ${hit.font}`
  ctx.font = "600 11px ui-monospace, SFMono-Regular, Menlo, monospace"
  const metrics = ctx.measureText(label)
  const padX = 6
  const boxW = Math.min(width - 8, metrics.width + padX * 2)
  const boxH = 18
  const tipX = Math.max(4, Math.min(x, width - boxW - 4))
  const tipY = y >= boxH + 6 ? y - boxH - 4 : Math.min(height - boxH - 4, y + h + 4)

  ctx.fillStyle = "#111111"
  ctx.fillRect(tipX, tipY, boxW, boxH)
  ctx.fillStyle = "#fcfcfc"
  ctx.textBaseline = "middle"
  ctx.fillText(label, tipX + padX, tipY + boxH / 2, boxW - padX * 2)
  ctx.restore()
}

export function drawAgentRefsOverlay(
  canvas: HTMLCanvasElement,
  items: ReadonlyArray<RefLabel>,
): void {
  const ctx = canvas.getContext("2d")
  if (!ctx) return
  const scale = canvasScale(canvas)
  const width = canvas.width / scale
  ctx.save()
  ctx.setTransform(scale, 0, 0, scale, 0, 0)
  ctx.font = "600 10px ui-monospace, SFMono-Regular, Menlo, monospace"
  ctx.textBaseline = "middle"

  const placed: Array<{ x: number; y: number; w: number; h: number }> = []
  for (const item of items) {
    const { x, y, w, h } = item.rect
    ctx.strokeStyle = "rgba(17, 17, 17, 0.35)"
    ctx.lineWidth = 1
    ctx.strokeRect(x + 0.5, y + 0.5, Math.max(0, w - 1), Math.max(0, h - 1))

    const badgeW = Math.max(16, ctx.measureText(item.label).width + 8)
    const badgeH = 13
    const bx = Math.max(0, Math.min(x, width - badgeW))
    const by = Math.max(0, y - badgeH)
    const overlaps = placed.some(
      (other) =>
        bx < other.x + other.w + 2 &&
        other.x < bx + badgeW + 2 &&
        by < other.y + other.h &&
        other.y < by + badgeH,
    )
    if (overlaps) continue
    placed.push({ x: bx, y: by, w: badgeW, h: badgeH })
    ctx.fillStyle = "#111111"
    ctx.fillRect(bx, by, badgeW, badgeH)
    ctx.fillStyle = "#fcfcfc"
    ctx.fillText(item.label, bx + 4, by + badgeH / 2 + 0.5)
  }
  ctx.restore()
}

export function drawPaintDeltaOverlay(
  canvas: HTMLCanvasElement,
  delta: {
    width: number
    height: number
    patches: ReadonlyArray<{ x: number; y: number; width: number; height: number }>
  },
): PaintDiffSummary | null {
  const totalPixels = delta.width * delta.height
  if (totalPixels === 0 || delta.patches.length === 0) return null
  const ctx = canvas.getContext("2d")
  if (!ctx) return null

  let changedPixels = 0
  ctx.save()
  ctx.fillStyle = "rgba(255, 90, 31, 0.28)"
  ctx.strokeStyle = "rgba(255, 90, 31, 0.72)"
  ctx.lineWidth = 1
  for (const patch of delta.patches) {
    changedPixels += patch.width * patch.height
    ctx.fillRect(patch.x, patch.y, patch.width, patch.height)
    ctx.strokeRect(
      patch.x + 0.5,
      patch.y + 0.5,
      Math.max(0, patch.width - 1),
      Math.max(0, patch.height - 1),
    )
  }
  ctx.restore()

  const percent = (changedPixels / totalPixels) * 100
  return { changedPixels, totalPixels, percent }
}
