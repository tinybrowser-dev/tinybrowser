export type LabId =
  | "browse"
  | "snapshot"
  | "iframe"
  | "accessibility"
  | "html"
  | "profiles"
  | "viewports"
  | "screenshot"
  | "extensions"

export interface LabDefinition {
  id: Exclude<LabId, "browse">
  title: string
}

export const LABS: ReadonlyArray<LabDefinition> = [
  {
    id: "snapshot",
    title: "Snapshot & Fork",
  },
  {
    id: "extensions",
    title: "Web Extension",
  },
  {
    id: "iframe",
    title: "iframe vs tinybrowser",
  },
  {
    id: "accessibility",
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
]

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
