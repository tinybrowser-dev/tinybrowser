import type {
  AxNode,
  AxProperty,
  AxTree,
  AxTreeOptions,
  DomRect,
  NodeHandle,
} from "@tinybrowser/wasm"

import type { WorkerTab } from "../worker/client"
import { nodeHandleKey } from "./elements"

const AX_TREE_OPTIONS: AxTreeOptions = {
  includeIgnored: false,
  includeText: true,
  maxNodes: 2000,
  includeFrames: false,
}

export const INTERACTIVE_ROLES: ReadonlySet<string> = new Set([
  "link",
  "button",
  "textbox",
  "searchbox",
  "checkbox",
  "radio",
  "combobox",
  "listbox",
  "menuitem",
  "menuitemcheckbox",
  "menuitemradio",
  "tab",
  "switch",
  "slider",
  "spinbutton",
  "treeitem",
])

const NAME_SUPPRESSED: ReadonlySet<string> = new Set(["row", "cell", "columnheader", "rowheader"])

const LAYOUT_TABLE_ROLES: ReadonlySet<string> = new Set(["rowgroup", "row", "cell"])

export interface AgentRow {
  handle: NodeHandle
  boxHandle: NodeHandle | null
  depth: number
  role: string
  name: string
  value: string
  url: string | null
  ref: string | null
  states: Array<string>
  hasChildren: boolean
  line: string
}

export interface AgentSnapshot {
  rows: Array<AgentRow>
  plain: string
  truncated: boolean
}

export interface AgentRefTarget {
  ref: string
  role: string
  name: string
  url: string | null
  rect: DomRect
}

export async function buildAgentSnapshot(tab: WorkerTab): Promise<AgentSnapshot> {
  const tree = await tab.getFullAXTree(AX_TREE_OPTIONS)
  const rows = flattenAxTree(tree)
  const plain = rows.map((row) => row.line).join("\n")
  return {
    rows,
    plain,
    truncated: tree.truncated,
  }
}

export async function buildAgentRefs(
  tab: WorkerTab,
  rows: Array<AgentRow>,
  viewport: { width: number; height: number },
): Promise<Array<AgentRefTarget>> {
  const candidates = rows.filter((row) => row.ref !== null)
  const boxes = await tab.nodeBoxes(candidates.map((row) => row.handle))
  const refs: Array<AgentRefTarget> = []
  for (const [index, row] of candidates.entries()) {
    const ref = row.ref
    if (ref === null) continue
    const rect = boxes[index]
    if (rect === null || rect === undefined || rect.width < 2 || rect.height < 2) continue
    if (!rectInViewport(rect, viewport)) continue
    refs.push({ ref, role: row.role, name: row.name, url: row.url, rect })
  }
  return refs
}

export async function readNodeBox(tab: WorkerTab, handle: NodeHandle): Promise<DomRect | null> {
  try {
    return await tab.nodeBox(handle)
  } catch {
    return null
  }
}

export function rectInViewport(
  rect: DomRect,
  viewport: { width: number; height: number },
): boolean {
  return (
    rect.x < viewport.width &&
    rect.y < viewport.height &&
    rect.x + rect.width > 0 &&
    rect.y + rect.height > 0
  )
}

interface WalkParent {
  name: string
  showsName: boolean
  layoutScaffold: boolean
  inTable: boolean
  handle: NodeHandle | null
}

const DETACHED_PARENT: WalkParent = {
  name: "",
  showsName: false,
  layoutScaffold: false,
  inTable: false,
  handle: null,
}
const LAYOUT_PARENT: WalkParent = {
  name: "",
  showsName: false,
  layoutScaffold: true,
  inTable: false,
  handle: null,
}

function flattenAxTree(tree: AxTree): Array<AgentRow> {
  const byKey = new Map<string, AxNode>()
  for (const node of tree.nodes) byKey.set(nodeHandleKey(node.handle), node)

  const childrenOf = new Map<string, Array<AxNode>>()
  const roots: Array<AxNode> = []
  for (const node of tree.nodes) {
    if (node.parent === undefined) {
      roots.push(node)
      continue
    }
    const parentKey = nodeHandleKey(node.parent)
    if (!byKey.has(parentKey)) {
      roots.push(node)
      continue
    }
    const siblings = childrenOf.get(parentKey)
    if (siblings === undefined) childrenOf.set(parentKey, [node])
    else siblings.push(node)
  }
  if (tree.root !== undefined) {
    const root = byKey.get(nodeHandleKey(tree.root))
    if (root !== undefined) roots.unshift(root)
  }

  const rows: Array<AgentRow> = []
  const visited = new Set<string>()
  let refCount = 0
  const walk = (node: AxNode, depth: number, parent: WalkParent): void => {
    const key = nodeHandleKey(node.handle)
    if (visited.has(key)) return
    visited.add(key)

    const role = displayRole(node.role)
    let name = collapse(node.name ?? "")
    const value = collapse(node.value ?? "")
    const children = childrenOf.get(key) ?? []

    if (role === "text" && parent.showsName && parent.name.includes(name)) return

    if (LAYOUT_TABLE_ROLES.has(role) && (parent.layoutScaffold || !parent.inTable)) {
      const scaffold: WalkParent = { ...LAYOUT_PARENT, handle: node.handle }
      for (const child of children) walk(child, depth, scaffold)
      return
    }
    if (role === "table" && isLayoutTable(node, childrenOf)) {
      const scaffold: WalkParent = { ...LAYOUT_PARENT, handle: node.handle }
      for (const child of children) walk(child, depth, scaffold)
      return
    }

    if (NAME_SUPPRESSED.has(role)) name = ""
    const pruned = role === "generic" && name.length === 0 && value.length === 0
    if (pruned) {
      const transparent: WalkParent = { ...parent, handle: node.handle }
      for (const child of children) walk(child, depth, transparent)
      return
    }

    const interactive = INTERACTIVE_ROLES.has(role)
    const row: AgentRow = {
      handle: node.handle,
      boxHandle: role === "text" ? parent.handle : node.handle,
      depth,
      role,
      name,
      value,
      url: linkUrl(node),
      ref: interactive ? `e${(refCount += 1)}` : null,
      states: propertyStates(node.properties),
      hasChildren: false,
      line: "",
    }
    rows.push(row)
    const before = rows.length
    const nextParent: WalkParent = {
      name,
      showsName: name.length > 0,
      layoutScaffold: role === "table" ? false : parent.layoutScaffold,
      inTable: role === "table" || role === "grid" || role === "treegrid" || parent.inTable,
      handle: role === "text" ? parent.handle : node.handle,
    }
    for (const child of children) walk(child, depth + 1, nextParent)
    row.hasChildren = rows.length > before
  }

  for (const root of roots) walk(root, 0, DETACHED_PARENT)

  for (const row of rows) row.line = formatRowLine(row)
  return rows
}

function isLayoutTable(node: AxNode, childrenOf: Map<string, Array<AxNode>>): boolean {
  const stack = [...(childrenOf.get(nodeHandleKey(node.handle)) ?? [])]
  while (stack.length > 0) {
    const child = stack.pop()
    if (child === undefined) continue
    const role = displayRole(child.role)
    if (role === "table") continue
    if (role === "columnheader" || role === "rowheader" || role === "caption") return false
    const grandchildren = childrenOf.get(nodeHandleKey(child.handle))
    if (grandchildren !== undefined) stack.push(...grandchildren)
  }
  return true
}

function displayRole(role: string): string {
  if (role === "RootWebArea") return "document"
  if (role === "StaticText") return "text"
  return role.charAt(0).toLowerCase() + role.slice(1)
}

function linkUrl(node: AxNode): string | null {
  for (const prop of node.properties) {
    if (prop.name === "url" && prop.value.tag === "text") return prop.value.val
  }
  return null
}

function propertyStates(properties: Array<AxProperty>): Array<string> {
  const states: Array<string> = []
  for (const prop of properties) {
    const value = prop.value
    switch (prop.name) {
      case "level":
        if (value.tag === "integer") states.push(`level=${value.val}`)
        break
      case "checked":
        if (value.tag === "text") {
          states.push(value.val === "true" ? "checked" : `checked=${value.val}`)
        }
        break
      case "selected":
        if (value.tag === "flag" && value.val) states.push("selected")
        break
      case "pressed":
        if (value.tag === "text") {
          states.push(value.val === "true" ? "pressed" : `pressed=${value.val}`)
        }
        break
      case "expanded":
        if (value.tag === "flag") states.push(value.val ? "expanded" : "expanded=false")
        break
      case "disabled":
        if (value.tag === "flag" && value.val) states.push("disabled")
        break
      case "required":
        if (value.tag === "flag" && value.val) states.push("required")
        break
      case "readonly":
        if (value.tag === "flag" && value.val) states.push("readonly")
        break
      case "invalid":
        if (value.tag === "flag" && value.val) states.push("invalid")
        break
      case "focused":
        if (value.tag === "flag" && value.val) states.push("focused")
        break
      case "haspopup":
        if (value.tag === "text") states.push(`haspopup=${value.val}`)
        break
      default:
        break
    }
  }
  return states
}

function formatRowLine(row: AgentRow): string {
  const indent = "  ".repeat(row.depth)
  if (row.role === "text") return `${indent}- text: ${row.name}`
  let line = `${indent}- ${row.role}`
  if (row.name.length > 0) line += ` ${quoteName(row.name)}`
  for (const state of row.states) line += ` [${state}]`
  if (row.ref !== null) line += ` [ref=${row.ref}]`
  if (row.value.length > 0) line += `: ${row.value}`
  if (row.hasChildren) line += ":"
  return line
}

export function quoteName(name: string): string {
  return `"${name.replaceAll("\\", "\\\\").replaceAll('"', '\\"')}"`
}

export function rowRoleText(row: AgentRow): string {
  if (row.name.length > 0) return row.role
  if (row.value.length > 0) return `${row.role}: ${row.value}`
  return row.hasChildren ? `${row.role}:` : row.role
}

export function rowNameText(row: AgentRow): string {
  if (row.name.length === 0) return ""
  let text = quoteName(row.name)
  if (row.value.length > 0) text += `: ${row.value}`
  if (row.hasChildren) text += ":"
  return text
}

function collapse(value: string): string {
  return value.replace(/\s+/g, " ").trim()
}
