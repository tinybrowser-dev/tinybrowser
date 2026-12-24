export type LabId =
  | "browse"
  | "snapshot"
  | "iframe"
  | "ax-tree"
  | "html"
  | "profiles"
  | "viewports"
  | "screenshot"
  | "web-extension"

export interface LabDefinition {
  id: LabId
  title: string
}

export const LABS: ReadonlyArray<LabDefinition> = [
  {
    id: "browse",
    title: "Basic Browsing",
  },
  {
    id: "snapshot",
    title: "Snapshot & Fork",
  },
  {
    id: "iframe",
    title: "iframe vs tinybrowser",
  },
  {
    id: "ax-tree",
    title: "Accessibility Tree View",
  },
  {
    id: "html",
    title: "Render Custom HTML",
  },
  {
    id: "profiles",
    title: "Multiple Profiles",
  },
  {
    id: "viewports",
    title: "Multiple Viewports",
  },
  {
    id: "screenshot",
    title: "Screenshot",
  },
  {
    id: "web-extension",
    title: "Web Extension",
  },
]

export const DEFAULT_LAB: LabId = "browse"

export function isLabId(value: string): value is LabId {
  return LABS.some((lab) => lab.id === value)
}

export function parseLabFromHash(hash: string): LabId | null {
  const raw = hash.replace(/^#/, "").trim()
  if (raw.length === 0) return null
  if (raw.startsWith("demo=")) {
    const candidate = raw.slice("demo=".length)
    return isLabId(candidate) ? candidate : null
  }
  return isLabId(raw) ? raw : null
}

export function labHash(id: LabId): string {
  return id === DEFAULT_LAB ? "" : `#${id}`
}

export interface QuickSite {
  label: string
  url: string
}

export const QUICK_SITES: ReadonlyArray<QuickSite> = [
  { label: "Hacker News", url: "https://news.ycombinator.com/" },
  { label: "Wikipedia", url: "https://en.wikipedia.org/wiki/WebAssembly" },
  { label: "example.com", url: "https://example.com/" },
  { label: "NPR text", url: "https://text.npr.org/" },
]

export const SNAPSHOT_SITES: readonly [QuickSite, ...ReadonlyArray<QuickSite>] = [
  { label: "Minesweeper", url: "https://minesweeperonline.com/" },
  { label: "Game of Life", url: "https://playgameoflife.com/" },
  { label: "TodoMVC", url: "https://todomvc.com/examples/react/dist/" },
]
