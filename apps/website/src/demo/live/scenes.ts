import type { WorkerFork } from "../worker/client"
import type { Stage } from "./stage"

export type SceneId = "wasm" | "snapshots" | "automation" | "extensions"

export interface SceneScreen {
  name: string
  label: string
  width: number
  height: number
}

export interface Scene {
  screens: ReadonlyArray<SceneScreen>
  loops: boolean
  browser: "shared" | "own"
  run: (stage: Stage) => Promise<void>
}

const LARGE = { width: 1008, height: 588 }
const MEDIUM = { width: 840, height: 490 }
const SMALL = { width: 600, height: 350 }

const TODO_URL = "https://todomvc.com/examples/react/dist/"
const TODO_TEXT = "try tinybrowser"
// https://w3c.github.io/webdriver/#keyboard-actions
const ENTER_KEY = "\uE007"

type Cell = readonly [column: number, row: number]

const FIRST_CELL: Cell = [14, 7]
const FORK_SLOTS = [0, 1, 2] as const
const FORK_CELLS: ReadonlyArray<readonly [Cell, Cell, Cell]> = [
  [
    [3, 13],
    [28, 8],
    [1, 1],
  ],
  [
    [26, 5],
    [1, 7],
    [23, 13],
  ],
  [
    [20, 14],
    [12, 14],
    [10, 13],
  ],
  [
    [8, 1],
    [22, 1],
    [27, 3],
  ],
  [
    [28, 1],
    [4, 3],
    [2, 10],
  ],
]

function cellPoint([column, row]: Cell): { x: number; y: number } {
  return { x: 18 + column * 16, y: 90 + row * 16 }
}

async function runWasm(stage: Stage): Promise<void> {
  await stage.load(0, await stage.createTab(), "https://en.wikipedia.org/wiki/WebAssembly")
}

async function runSnapshots(stage: Stage): Promise<void> {
  const main = await stage.createTab()
  await stage.load(0, main, "https://minesweeperonline.com/")
  await stage.beat(600)
  await stage.click(0, main, cellPoint(FIRST_CELL))
  const snapshot = await stage.browser.captureSnapshot(main, { inFlightIo: "wait" })
  for (;;) {
    const forks: Array<{ slot: (typeof FORK_SLOTS)[number]; fork: WorkerFork }> = []
    try {
      for (const slot of FORK_SLOTS) {
        const screen = slot + 1
        await stage.beat(400)
        const fork = await stage.browser.forkFromSnapshot({
          snapshotId: snapshot.snapshotId,
          contextId: snapshot.activeContextId,
          tabId: snapshot.activeTabId,
          ...stage.size(screen),
        })
        forks.push({ slot, fork })
        await stage.paint(screen, fork.tab)
        stage.note(screen, `${fork.restoreMs} ms`)
      }
      for (const cells of FORK_CELLS) {
        await stage.beat(700)
        for (const { slot, fork } of forks) {
          await stage.click(slot + 1, fork.tab, cellPoint(cells[slot]))
        }
      }
      await stage.beat(2500)
    } finally {
      await Promise.all(forks.map(({ fork }) => fork.dispose()))
    }
    for (const slot of FORK_SLOTS) stage.clear(slot + 1)
  }
}

async function runAutomation(stage: Stage): Promise<void> {
  await stage.automate(0, { tag: "open", url: TODO_URL, ...stage.size(0) })
  for (;;) {
    await stage.beat(800)
    await stage.automate(0, { tag: "click", selector: ".new-todo" })
    for (const key of TODO_TEXT) {
      await stage.beat(60)
      await stage.automate(0, { tag: "press", key })
    }
    await stage.beat(400)
    await stage.automate(0, { tag: "press", key: ENTER_KEY })
    await stage.beat(800)
    await stage.automate(0, { tag: "click", selector: ".toggle" })
    await stage.beat(1400)
    await stage.automate(0, { tag: "click", selector: ".clear-completed" })
  }
}

async function runExtensions(stage: Stage): Promise<void> {
  const url = "https://www.gsmarena.com/"
  const tab = await stage.createTab()
  stage.clear(1)
  await stage.load(0, tab, url)
  await stage.beat(1500)
  const extension = await stage.browser.setUbolEnabled(true)
  if (extension === null) throw new Error("uBlock Origin Lite did not install")
  await stage.load(0, tab, url)
  const popup = await extension.triggerAction(tab)
  if (popup === null) throw new Error("uBlock Origin Lite opened no popup")
  const { width, height } = stage.size(1)
  await popup.setViewport(width, height)
  await popup.waitForIdle({ waitUntil: "quiet" })
  await stage.paint(1, popup)
}

export const SCENES: Readonly<Record<SceneId, Scene>> = {
  wasm: {
    screens: [
      { name: "en.wikipedia.org", label: "Wikipedia, rendered by tinybrowser.wasm", ...LARGE },
    ],
    loops: false,
    browser: "shared",
    run: runWasm,
  },
  snapshots: {
    screens: [
      { name: "main", label: "A Minesweeper game", ...SMALL },
      { name: "fork 1", label: "The first fork of the game", ...SMALL },
      { name: "fork 2", label: "The second fork of the game", ...SMALL },
      { name: "fork 3", label: "The third fork of the game", ...SMALL },
    ],
    loops: true,
    browser: "shared",
    run: runSnapshots,
  },
  automation: {
    screens: [
      {
        name: "todomvc.com",
        label: "TodoMVC, driven over WebDriver BiDi: a todo is typed, added and checked off",
        ...MEDIUM,
      },
    ],
    loops: true,
    browser: "shared",
    run: runAutomation,
  },
  extensions: {
    screens: [
      { name: "gsmarena.com", label: "GSMArena, before and after uBlock Origin Lite", ...LARGE },
      {
        name: "uBlock Origin Lite",
        label: "The uBlock Origin Lite popup",
        width: 274,
        height: 380,
      },
    ],
    loops: false,
    browser: "own",
    run: runExtensions,
  },
}
