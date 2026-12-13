import { For, Show, createEffect, createMemo, createSignal, onFlush, onSettled } from "solid-js"
import type { NodeState, DomRect } from "@tinybrowser/wasm"
import { ChevronRight, RotateCw, SquareMousePointer } from "lucide-static"
import type { DemoContext } from "./context"
import {
  MAX_ELEMENTS,
  type DomSnapshot,
  type SnapshotNode,
  ancestorChain,
  buildSnapshot,
  clipAttributeValue,
  describeError,
  nodeHandleKey,
  parseSnapshot,
  parseStyleRows,
  selectorFor,
  shortLabel,
  snapshotExpression,
  stateFlags,
  styleExpression,
  visibleRows,
} from "./elements"
import "./elements.css"

const REFRESH_DEBOUNCE_MS = 180
const ROW_HEIGHT = 20
const HTML_NAMESPACE = "http://www.w3.org/1999/xhtml"

const ariaBool = (value: boolean): "true" | "false" => (value ? "true" : "false")

interface NodeDetails {
  key: string
  node: SnapshotNode
  selector: string
  state: NodeState | null
  box: DomRect | null
  styles: Array<[string, string]>
  error: string | null
}

function formatNumber(value: number): string {
  return Number.isInteger(value) ? String(value) : value.toFixed(1)
}

export function ElementsPanel(props: { ctx: DemoContext; active?: () => boolean }) {
  const [snapshot, setSnapshot] = createSignal<DomSnapshot | null>(null)
  const [expanded, setExpanded] = createSignal<ReadonlySet<string>>(new Set())
  const [selectedKey, setSelectedKey] = createSignal<string | null>(null)
  const [details, setDetails] = createSignal<NodeDetails | null>(null)
  const [notice, setNotice] = createSignal("")
  const [error, setError] = createSignal("")

  let treeEl: HTMLDivElement | undefined
  let refreshTimer: ReturnType<typeof setTimeout> | null = null
  let pickFrame = 0
  let wasPicking = false
  let hasSnapshot = false
  let autoExpand = true
  let documentGeneration: bigint | null = null
  let lastHover = { x: Number.NaN, y: Number.NaN }
  let lastCommitSeq: number | null = null

  const isReady = createMemo(() => props.ctx.ready())
  const pickerActive = createMemo(() => props.ctx.picking())

  const rows = createMemo(() => {
    const current = snapshot()
    return current === null ? [] : visibleRows(current, expanded())
  })

  const crumbs = createMemo(() => {
    const current = snapshot()
    const key = selectedKey()
    return current === null || key === null ? [] : ancestorChain(current, key)
  })

  const flags = createMemo(() => {
    const current = details()
    return current === null || current.state === null ? [] : stateFlags(current.state)
  })

  function highlight(rect: DomRect | null, label?: string): void {
    try {
      props.ctx.highlight(rect, label)
    } catch {
      return
    }
  }

  function boxFor(node: SnapshotNode): DomRect | null {
    const tab = props.ctx.tab()
    const current = snapshot()
    if (tab === null || current === null) return null
    try {
      const own = tab.nodeBox(node.handle)
      if (own !== null && own.width > 0 && own.height > 0) return own
      const pending = [...(current.childIndices[node.index] ?? [])]
      let found: DomRect | null = null
      let visited = 0
      while (pending.length > 0 && visited < 64) {
        const index = pending.pop()
        if (index === undefined) break
        visited += 1
        const child = current.nodes[index]
        if (child === undefined) continue
        const rect = tab.nodeBox(child.handle)
        if (rect !== null && rect.width > 0 && rect.height > 0) {
          if (found === null) {
            found = { ...rect }
          } else {
            const left = Math.min(found.x, rect.x)
            const top = Math.min(found.y, rect.y)
            const right = Math.max(found.x + found.width, rect.x + rect.width)
            const bottom = Math.max(found.y + found.height, rect.y + rect.height)
            found = { x: left, y: top, width: right - left, height: bottom - top }
          }
        } else {
          pending.push(...(current.childIndices[index] ?? []))
        }
      }
      return found
    } catch {
      return null
    }
  }

  function highlightNode(node: SnapshotNode): void {
    const rect = boxFor(node)
    if (rect === null) {
      highlight(null)
      return
    }
    highlight(rect, `${shortLabel(node)} ${Math.round(rect.width)}×${Math.round(rect.height)}`)
  }

  function clearHighlight(): void {
    highlight(null)
  }

  function loadDetails(current: DomSnapshot, key: string): NodeDetails | null {
    const node = current.byKey.get(key)
    const tab = props.ctx.tab()
    if (node === undefined || tab === null) return null
    const selector = selectorFor(current, node)
    try {
      const state = tab.nodeState(node.handle)
      const box = boxFor(node)
      const styles = parseStyleRows(tab.evaluate(styleExpression(selector)))
      return { key, node, selector, state, box, styles, error: null }
    } catch (cause) {
      return {
        key,
        node,
        selector,
        state: null,
        box: null,
        styles: [],
        error: describeError(cause),
      }
    }
  }

  function defaultExpansion(current: DomSnapshot): Set<string> {
    const next = new Set<string>()
    for (const index of current.rootIndices) {
      const root = current.nodes[index]
      if (root !== undefined) next.add(root.key)
    }
    const body = current.nodes.find((node) => node.tag === "body")
    if (body !== undefined) next.add(body.key)
    const focus = current.nodes.find(
      (node) => node.depth >= 2 && node.depth <= 5 && node.childCount >= 3,
    )
    if (focus !== undefined) {
      for (const node of ancestorChain(current, focus.key)) next.add(node.key)
    }
    return next
  }

  function refreshNow(): DomSnapshot | null {
    if (!props.ctx.ready()) {
      hasSnapshot = false
      setSnapshot(null)
      setDetails(null)
      setError("")
      return null
    }
    const tab = props.ctx.tab()
    if (tab === null) {
      hasSnapshot = false
      setSnapshot(null)
      return null
    }
    try {
      const raw = parseSnapshot(tab.evaluate(snapshotExpression(MAX_ELEMENTS)))
      const handles = tab.querySelectorAll("*")
      const next = buildSnapshot(raw, handles)
      const first = !hasSnapshot
      const generation = next.nodes[0]?.handle.documentGeneration ?? null
      const documentChanged =
        documentGeneration !== null && generation !== null && generation !== documentGeneration
      documentGeneration = generation
      hasSnapshot = true
      setSnapshot(next)
      setError("")
      if (first || documentChanged || autoExpand) {
        const defaults = defaultExpansion(next)
        const root = next.rootIndices.length > 0 ? next.nodes[next.rootIndices[0] ?? 0] : undefined
        if (first || documentChanged) setSelectedKey(root?.key ?? null)
        setExpanded(defaults)
      } else {
        const key = selectedKey()
        if (key !== null && !next.byKey.has(key)) {
          setSelectedKey(null)
          setDetails(null)
        }
      }
      return next
    } catch (cause) {
      hasSnapshot = false
      setError(describeError(cause))
      return null
    }
  }

  function isActive(): boolean {
    return props.active === undefined || props.active()
  }

  function scheduleRefresh(delay: number): void {
    if (refreshTimer !== null) clearTimeout(refreshTimer)
    refreshTimer = setTimeout(() => {
      refreshTimer = null
      if (!isActive()) return
      refreshNow()
    }, delay)
  }

  function toggleExpanded(key: string): void {
    autoExpand = false
    setExpanded((previous) => {
      const next = new Set(previous)
      if (next.has(key)) next.delete(key)
      else next.add(key)
      return next
    })
  }

  function collapseAll(): void {
    autoExpand = false
    const current = snapshot()
    if (current === null) return
    const roots = new Set<string>()
    for (const index of current.rootIndices) {
      const root = current.nodes[index]
      if (root !== undefined) roots.add(root.key)
    }
    setExpanded(roots)
  }

  function revealAncestors(current: DomSnapshot, key: string): void {
    const chain = ancestorChain(current, key).slice(0, -1)
    setExpanded((previous) => {
      const next = new Set(previous)
      for (const node of chain) next.add(node.key)
      return next
    })
  }

  function scrollRowIntoView(key: string): void {
    const tree = treeEl
    if (tree === undefined) return
    const index = rows().findIndex((row) => row.node.key === key)
    if (index < 0) return
    const top = index * ROW_HEIGHT
    const bottom = top + ROW_HEIGHT
    if (top < tree.scrollTop) tree.scrollTop = top
    else if (bottom > tree.scrollTop + tree.clientHeight) {
      tree.scrollTop = bottom - tree.clientHeight
    }
  }

  function selectNode(node: SnapshotNode, scroll: boolean): void {
    autoExpand = false
    const current = snapshot()
    if (current !== null) revealAncestors(current, node.key)
    setSelectedKey(node.key)
    setNotice("")
    if (scroll) onFlush(() => scrollRowIntoView(node.key))
  }

  function togglePicker(): void {
    const next = !props.ctx.picking()
    props.ctx.setPicking(next)
    if (!next) clearHighlight()
    setNotice("")
  }

  function handlePickCommit(x: number, y: number): void {
    const tab = props.ctx.tab()
    if (tab === null) return
    try {
      const handle = tab.hitTest(x, y)
      if (handle === null) {
        setNotice("No element at that point.")
        return
      }
      let current = snapshot()
      let node = current?.byHandle.get(nodeHandleKey(handle))
      if (node === undefined) {
        current = refreshNow()
        node = current?.byHandle.get(nodeHandleKey(handle))
      }
      if (node === undefined) {
        setNotice("Picked an element outside the captured tree.")
        return
      }
      selectNode(node, true)
    } catch (cause) {
      setNotice(describeError(cause))
    }
  }

  function handlePickHover(x: number, y: number): void {
    const tab = props.ctx.tab()
    if (tab === null) return
    try {
      const handle = tab.hitTest(x, y)
      if (handle === null) {
        clearHighlight()
        return
      }
      const node = snapshot()?.byHandle.get(nodeHandleKey(handle))
      if (node !== undefined) {
        highlightNode(node)
        return
      }
      const rect = tab.nodeBox(handle)
      if (rect === null) {
        clearHighlight()
        return
      }
      const tag = tab.nodeState(handle).tagName.toLowerCase()
      highlight(rect, `${tag} ${Math.round(rect.width)}×${Math.round(rect.height)}`)
    } catch {
      clearHighlight()
    }
  }

  function pickLoop(): void {
    pickFrame = requestAnimationFrame(pickLoop)
    const ctx = props.ctx
    const commit = ctx.pickCommit()
    if (lastCommitSeq === null) {
      lastCommitSeq = commit?.seq ?? 0
    } else if (commit !== null && commit.seq !== lastCommitSeq) {
      lastCommitSeq = commit.seq
      wasPicking = false
      handlePickCommit(commit.x, commit.y)
      clearHighlight()
      return
    }
    if (!ctx.ready() || !ctx.picking()) {
      if (wasPicking) {
        wasPicking = false
        clearHighlight()
        lastHover = { x: Number.NaN, y: Number.NaN }
      }
      return
    }
    wasPicking = true
    const hover = ctx.pickHover()
    if (hover !== null && (hover.x !== lastHover.x || hover.y !== lastHover.y)) {
      lastHover = hover
      handlePickHover(hover.x, hover.y)
    }
  }

  function scrollSelectedIntoView(): void {
    const current = details()
    const tab = props.ctx.tab()
    if (current === null || tab === null) return
    try {
      tab.scrollIntoView(current.node.handle)
      props.ctx.repaint()
      scheduleRefresh(120)
    } catch (cause) {
      setNotice(describeError(cause))
    }
  }

  function clickSelected(): void {
    const current = details()
    const box = current?.box
    if (box === undefined || box === null) return
    const x = box.x + box.width / 2
    const y = box.y + box.height / 2
    props.ctx.clickAt(x, y)
  }

  async function copySelector(): Promise<void> {
    const current = details()
    if (current === null) return
    try {
      await navigator.clipboard.writeText(current.selector)
    } catch {
      setNotice(`Copy failed: ${current.selector}`)
    }
  }

  function handleTreeKeyDown(event: KeyboardEvent): void {
    const list = rows()
    if (list.length === 0) return
    const key = selectedKey()
    const index = key === null ? -1 : list.findIndex((row) => row.node.key === key)
    const current = index >= 0 ? list[index] : undefined
    switch (event.key) {
      case "ArrowDown": {
        event.preventDefault()
        const next = list[Math.min(list.length - 1, index + 1)]
        if (next !== undefined) selectNode(next.node, true)
        break
      }
      case "ArrowUp": {
        event.preventDefault()
        const next = list[Math.max(0, index - 1)]
        if (next !== undefined) selectNode(next.node, true)
        break
      }
      case "ArrowRight": {
        event.preventDefault()
        if (current === undefined) {
          const first = list[0]
          if (first !== undefined) selectNode(first.node, true)
          break
        }
        if (current.hasChildren && !current.expanded) {
          toggleExpanded(current.node.key)
        } else if (current.expanded) {
          const child = list[index + 1]
          if (child !== undefined && child.node.depth === current.node.depth + 1) {
            selectNode(child.node, true)
          }
        }
        break
      }
      case "ArrowLeft": {
        event.preventDefault()
        if (current === undefined) break
        if (current.expanded) {
          toggleExpanded(current.node.key)
          break
        }
        const parent = snapshot()?.nodes[current.node.parentIndex]
        if (parent !== undefined) selectNode(parent, true)
        break
      }
      case "Home": {
        event.preventDefault()
        const first = list[0]
        if (first !== undefined) selectNode(first.node, true)
        break
      }
      case "End": {
        event.preventDefault()
        const last = list[list.length - 1]
        if (last !== undefined) selectNode(last.node, true)
        break
      }
      case "Enter":
      case " ": {
        if (current !== undefined && current.hasChildren) {
          event.preventDefault()
          toggleExpanded(current.node.key)
        }
        break
      }
      default:
        break
    }
  }

  createEffect(
    () => ({ revision: props.ctx.revision(), ready: props.ctx.ready() }),
    (tick) => {
      if (!tick.ready) {
        scheduleRefresh(0)
        return
      }
      scheduleRefresh(hasSnapshot ? REFRESH_DEBOUNCE_MS : 0)
    },
  )

  createEffect(
    () => isActive(),
    (active, previous) => {
      if (active && previous === false) scheduleRefresh(0)
    },
  )

  createEffect(
    () => {
      const current = snapshot()
      const key = selectedKey()
      return current === null || key === null ? null : { current, key }
    },
    (target) => {
      if (target === null) {
        queueMicrotask(() => setDetails(null))
        return
      }
      queueMicrotask(() => {
        if (snapshot() !== target.current || selectedKey() !== target.key) return
        setDetails(loadDetails(target.current, target.key))
      })
    },
  )

  onSettled(() => {
    pickFrame = requestAnimationFrame(pickLoop)
    return () => {
      if (refreshTimer !== null) clearTimeout(refreshTimer)
      cancelAnimationFrame(pickFrame)
      clearHighlight()
    }
  })

  return (
    <div class="el-panel">
      <div class="el-toolbar">
        <button
          class={["el-tool", { "el-tool-active": pickerActive() }]}
          type="button"
          title="Select an element in the page"
          aria-label="Select an element in the page"
          aria-pressed={ariaBool(pickerActive())}
          disabled={!isReady()}
          onClick={togglePicker}
        >
          <span class="icon" aria-hidden="true" innerHTML={SquareMousePointer} />
        </button>
        <button
          class="el-tool"
          type="button"
          title="Refresh DOM tree"
          aria-label="Refresh DOM tree"
          disabled={!isReady()}
          onClick={() => scheduleRefresh(0)}
        >
          <span class="icon" aria-hidden="true" innerHTML={RotateCw} />
        </button>
        <Show when={snapshot()?.truncated}>
          <span class="el-badge">truncated</span>
        </Show>
        <span class="el-spacer" />
        <button
          class="el-tool el-tool-text"
          type="button"
          title="Collapse the whole tree"
          disabled={!isReady() || rows().length === 0}
          onClick={collapseAll}
        >
          Collapse
        </button>
      </div>

      <div class="el-body">
        <div class="el-tree-wrap">
          <Show when={error()}>
            {(message) => (
              <div class="el-error-bar">
                <span>{message()}</span>
                <button class="el-action" type="button" onClick={() => scheduleRefresh(0)}>
                  Retry
                </button>
              </div>
            )}
          </Show>
          <div
            class="el-tree"
            role="tree"
            tabindex={0}
            aria-label="DOM tree"
            ref={(element) => {
              treeEl = element
            }}
            onKeyDown={handleTreeKeyDown}
            onMouseLeave={clearHighlight}
          >
            <For each={rows()} keyed={(row) => row.node.key}>
              {(row) => {
                const node = () => row().node
                const isExpanded = () => row().expanded
                const hasChildren = () => row().hasChildren
                return (
                  <div
                    class={["el-row", { selected: node().key === selectedKey() }]}
                    style={{ "padding-left": `${node().depth * 12 + 4}px` }}
                    role="treeitem"
                    aria-level={node().depth + 1}
                    aria-selected={ariaBool(node().key === selectedKey())}
                    aria-expanded={hasChildren() ? ariaBool(isExpanded()) : undefined}
                    onClick={() => {
                      treeEl?.focus()
                      selectNode(node(), true)
                    }}
                    onDblClick={() => {
                      if (hasChildren()) toggleExpanded(node().key)
                    }}
                    onMouseEnter={() => highlightNode(node())}
                  >
                    <span
                      class="el-twisty"
                      data-expanded={ariaBool(isExpanded())}
                      data-has-children={ariaBool(hasChildren())}
                      onClick={(event) => {
                        event.stopPropagation()
                        treeEl?.focus()
                        if (hasChildren()) toggleExpanded(node().key)
                      }}
                    >
                      <Show when={hasChildren()}>
                        <span class="icon" aria-hidden="true" innerHTML={ChevronRight} />
                      </Show>
                    </span>
                    <span class="el-tag">&lt;{node().tag}</span>
                    <For each={node().attrs}>
                      {(entry) => (
                        <>
                          <span class="el-attr">{entry[0]}</span>
                          <span class="el-eq">=</span>
                          <span class="el-str">"{clipAttributeValue(entry[1])}"</span>
                        </>
                      )}
                    </For>
                    <Show when={node().attrCount > node().attrs.length}>
                      <span class="el-ellipsis">…</span>
                    </Show>
                    <span class="el-tag">&gt;</span>
                    <Show when={node().text.length > 0}>
                      <span class="el-text-node">"{node().text}"</span>
                    </Show>
                  </div>
                )
              }}
            </For>
            <Show when={rows().length === 0}>
              <div class="el-empty">
                {isReady()
                  ? "No elements in this document."
                  : "Booting the engine… the DOM tree appears after the first page loads."}
              </div>
            </Show>
          </div>
        </div>

        <aside class="el-side" aria-label="Node details">
          <Show
            when={details()}
            fallback={<div class="el-empty">Select a node in the tree to inspect it.</div>}
          >
            {(current) => (
              <>
                <div class="el-side-head">
                  <div class="el-node-title">
                    <span class="el-tag">&lt;{current().node.tag}&gt;</span>
                  </div>
                  <div class="el-crumbs">
                    <For each={crumbs()}>
                      {(crumb, index) => (
                        <>
                          <Show when={index() > 0}>
                            <span class="el-crumb-sep">›</span>
                          </Show>
                          <button
                            class="el-crumb"
                            type="button"
                            onClick={() => selectNode(crumb, true)}
                          >
                            {shortLabel(crumb)}
                          </button>
                        </>
                      )}
                    </For>
                  </div>
                  <div class="el-selector" title={current().selector}>
                    {current().selector}
                  </div>
                </div>

                <Show when={current().error}>
                  {(message) => <p class="el-error">{message()}</p>}
                </Show>

                <section class="el-section">
                  <h3>Attributes</h3>
                  <Show
                    when={current().node.attrs.length > 0}
                    fallback={<p class="el-note">(none)</p>}
                  >
                    <table class="el-kv">
                      <tbody>
                        <For each={current().node.attrs}>
                          {(entry) => (
                            <tr>
                              <td>{entry[0]}</td>
                              <td>{entry[1]}</td>
                            </tr>
                          )}
                        </For>
                      </tbody>
                    </table>
                  </Show>
                  <Show when={current().node.attrCount > current().node.attrs.length}>
                    <p class="el-note">
                      +{current().node.attrCount - current().node.attrs.length} more attributes
                    </p>
                  </Show>
                </section>

                <section class="el-section">
                  <h3>Box</h3>
                  <Show when={current().box} fallback={<p class="el-note">(no layout box)</p>}>
                    {(box) => (
                      <table class="el-kv">
                        <tbody>
                          <tr>
                            <td>x</td>
                            <td>{formatNumber(box().x)}</td>
                          </tr>
                          <tr>
                            <td>y</td>
                            <td>{formatNumber(box().y)}</td>
                          </tr>
                          <tr>
                            <td>width</td>
                            <td>{formatNumber(box().width)}</td>
                          </tr>
                          <tr>
                            <td>height</td>
                            <td>{formatNumber(box().height)}</td>
                          </tr>
                        </tbody>
                      </table>
                    )}
                  </Show>
                </section>

                <section class="el-section">
                  <h3>State</h3>
                  <div class="el-flags">
                    <For each={flags()}>
                      {(flag) => (
                        <span class="el-chip" data-on={ariaBool(flag.value)}>
                          {flag.name}
                        </span>
                      )}
                    </For>
                  </div>
                  <Show when={current().state}>
                    {(state) => (
                      <p class="el-note">
                        nodeType {state().nodeType} ·{" "}
                        {state().namespace === HTML_NAMESPACE ? "HTML" : state().namespace}
                      </p>
                    )}
                  </Show>
                </section>

                <section class="el-section">
                  <h3>Computed</h3>
                  <Show
                    when={current().styles.length > 0}
                    fallback={<p class="el-note">(unavailable)</p>}
                  >
                    <table class="el-kv">
                      <tbody>
                        <For each={current().styles}>
                          {(entry) => (
                            <tr>
                              <td>{entry[0]}</td>
                              <td>{entry[1]}</td>
                            </tr>
                          )}
                        </For>
                      </tbody>
                    </table>
                  </Show>
                </section>

                <div class="el-actions">
                  <button class="el-action" type="button" onClick={scrollSelectedIntoView}>
                    Scroll into view
                  </button>
                  <button
                    class="el-action"
                    type="button"
                    disabled={!current().box}
                    onClick={clickSelected}
                  >
                    Click
                  </button>
                  <button class="el-action" type="button" onClick={() => void copySelector()}>
                    Copy selector
                  </button>
                </div>
                <Show when={notice().length > 0}>
                  <p class="el-notice">{notice()}</p>
                </Show>
              </>
            )}
          </Show>
        </aside>
      </div>
    </div>
  )
}
