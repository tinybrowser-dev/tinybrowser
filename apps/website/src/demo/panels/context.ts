import type { BrowserTab, DomRect, OpenedTab } from "@tinybrowser/wasm"

/**
 * Contract between the demo shell (`DemoApp.tsx`) and every DevTools panel or
 * lab component. The shell owns the engine sessions, the canvases, and the
 * render loop; panels only read through these accessors and ask the shell to
 * act.
 */
export interface DemoContext {
  /** Engine finished booting and the active session has a tab. */
  ready: () => boolean
  /** Tab of the active session, or `null` before boot. */
  tab: () => BrowserTab | null
  /** Label of the active session, e.g. "Profile A". */
  sessionLabel: () => string
  /**
   * Bumps after every navigation commit and every repaint the shell performs.
   * Panels re-read engine state when it changes.
   */
  revision: () => number
  /** Current viewport size in CSS pixels. */
  viewport: () => { width: number; height: number }
  /**
   * Draws a highlight box on the active viewport's overlay canvas. `rect` is in
   * viewport CSS pixels (the same space as `BrowserTab.nodeBox`). `null` clears it.
   */
  highlight: (rect: DomRect | null, label?: string) => void
  /**
   * Draws accessibility ref labels on the active viewport's overlay canvas.
   * `rect` is in viewport CSS pixels. `null` clears the labels.
   */
  overlayRefs?: (items: Array<{ rect: DomRect; label: string }> | null) => void
  /** Repaints the active viewport now (after a DOM-changing action). */
  repaint: () => void
  /**
   * Pumps the active session until it is quiet, then repaints. For changes the
   * shell did not start, such as an extension reloading the page.
   */
  settle: () => void
  /**
   * Sets the claim for tabs the active session's page or extensions open. The
   * shell offers each opened tab to `claim` first; an unclaimed tab is
   * disposed and its http(s) URL loads in the session's viewport. `null`
   * removes the claim.
   */
  setOpenedTabClaim: (claim: ((opened: OpenedTab) => boolean) | null) => void
  /** Navigates the active session and pumps until idle. */
  navigate: (url: string) => Promise<boolean>
  /** Mounts inline HTML in the active session under `url`. */
  mountHtml: (url: string, html: string) => Promise<boolean>
  /** Clicks at viewport CSS pixel `(x, y)` through the engine input path. */
  clickAt: (x: number, y: number) => void
  /** Element picker: true while the user is picking an element on the canvas. */
  picking: () => boolean
  setPicking: (on: boolean) => void
  /** Last canvas point hovered while picking, in viewport CSS pixels. */
  pickHover: () => { x: number; y: number } | null
  /** Canvas point clicked while picking; the shell turns picking off after it. */
  pickCommit: () => { x: number; y: number; seq: number } | null
}
