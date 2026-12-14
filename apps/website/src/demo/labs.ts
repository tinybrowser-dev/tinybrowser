export type LabId =
  | "browse"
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
