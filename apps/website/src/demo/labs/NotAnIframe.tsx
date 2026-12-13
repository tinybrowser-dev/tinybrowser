import { createEffect, createMemo } from "solid-js"
import type { DemoContext } from "../panels/context"
import "./labs.css"

/**
 * `news.ycombinator.com` sends `x-frame-options: DENY` and paints in about
 * 850 ms through `/api/hop`, so the native iframe visibly refuses while the
 * tinybrowser pane shows the same page. `lite.cnn.com` and `github.com` also
 * refuse framing; GitHub is much heavier to render.
 */
export const NOT_AN_IFRAME_URL = "https://news.ycombinator.com/"

function isFramable(url: string): boolean {
  const parsed = URL.parse(url)
  return (
    parsed !== null &&
    (parsed.protocol === "https:" || parsed.protocol === "http:") &&
    !parsed.hostname.endsWith(".invalid")
  )
}

function loadedUrl(ctx: DemoContext): string | null {
  const tab = ctx.tab()
  if (!ctx.ready() || tab === null) return null
  try {
    return tab.lastResponse() === null ? null : tab.url()
  } catch {
    return null
  }
}

export function NotAnIframe(props: { ctx: DemoContext }) {
  let frameEl: HTMLIFrameElement | undefined
  let frameSrc = ""

  const url = createMemo(() => {
    props.ctx.revision()
    return loadedUrl(props.ctx)
  })

  createEffect(url, (next) => {
    if (next === null || frameEl === undefined || frameSrc === next || !isFramable(next)) return
    frameSrc = next
    frameEl.src = next
  })

  return (
    <section class="lab-x-pane" aria-label="Native iframe">
      <iframe
        ref={(el) => {
          frameEl = el
          frameSrc = el.src
        }}
        src={NOT_AN_IFRAME_URL}
        title="Native browser iframe"
      />
    </section>
  )
}
