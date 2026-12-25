import { For, Show, createSignal, onSettled, untrack, useContext } from "solid-js"
import { RegistryContext } from "@effect/atom-solid"
import * as Effect from "effect/Effect"
import * as AtomRegistry from "effect/reactivity/AtomRegistry"

import { formatError } from "../engine"
import type { WorkerBrowser } from "../worker/client"
import { SCENES, type SceneId, type SceneScreen } from "./scenes"
import { Stage, type Screen } from "./stage"

export function LiveScene(props: { scene: SceneId }) {
  const id = untrack(() => props.scene)
  const scene = SCENES[id]
  const registry = useContext(RegistryContext)

  const [status, setStatus] = createSignal<"loading" | "running" | "done" | "failed">("loading")
  const [error, setError] = createSignal("")
  const [playing, setPlaying] = createSignal(true)
  const [notes, setNotes] = createSignal<ReadonlyArray<string | null>>(
    scene.screens.map(() => null),
  )

  const canvases: Array<HTMLCanvasElement> = []
  let root: HTMLElement | undefined
  let visible = false
  let wanted = true
  let resume: Array<() => void> = []
  let current = new AbortController()

  function untilPlaying(): Promise<void> {
    if (visible && wanted) return Promise.resolve()
    return new Promise((resolve) => {
      resume.push(resolve)
    })
  }

  function wake(): void {
    if (!visible || !wanted) return
    const waiting = resume
    resume = []
    for (const resolve of waiting) resolve()
  }

  function toggle(): void {
    wanted = !wanted
    setPlaying(wanted)
    wake()
  }

  async function openBrowser(signal: AbortSignal): Promise<WorkerBrowser> {
    const { browserAtom, startBrowser } = await import("../browser-runtime")
    if (scene.browser === "own") {
      const browser = await startBrowser()
      if (signal.aborted) browser.terminate()
      signal.throwIfAborted()
      signal.addEventListener("abort", () => browser.terminate(), { once: true })
      return browser
    }
    const browser = await Effect.runPromise(
      AtomRegistry.getResult(registry, browserAtom, { suspendOnWaiting: true }),
    )
    signal.throwIfAborted()
    signal.addEventListener(
      "abort",
      browser.onReplaced(() => void run()),
      { once: true },
    )
    return browser
  }

  async function run(): Promise<void> {
    current.abort()
    const controller = new AbortController()
    current = controller
    setStatus("loading")
    setError("")
    try {
      const browser = await openBrowser(controller.signal)
      const screens = scene.screens.map((screen, index): Screen => {
        const canvas = canvases[index]
        if (canvas === undefined) throw new Error(`Scene window "${screen.name}" has no canvas`)
        return { canvas, width: screen.width, height: screen.height }
      })
      const stage = new Stage({
        browser,
        screens,
        signal: controller.signal,
        untilPlaying,
        setNote: (screen, note) =>
          setNotes((previous) => previous.map((value, index) => (index === screen ? note : value))),
      })
      setStatus("running")
      await scene.run(stage)
      if (controller.signal.aborted) return
      setStatus("done")
      if (scene.browser === "own") controller.abort()
    } catch (cause: unknown) {
      if (controller.signal.aborted) return
      controller.abort()
      setError(formatError(cause))
      setStatus("failed")
    }
  }

  onSettled(() => {
    if (scene.loops && window.matchMedia("(prefers-reduced-motion: reduce)").matches) toggle()
    const observer = new IntersectionObserver((entries) => {
      visible = entries.at(-1)?.isIntersecting ?? false
      wake()
    })
    if (root !== undefined) observer.observe(root)
    void run()
    return () => {
      observer.disconnect()
      current.abort()
    }
  })

  const Window = (window: { screen: SceneScreen; index: number }) => (
    <div class="scene-window">
      <div class="scene-bar">
        <span>{window.screen.name}</span>
        <Show when={notes()[window.index]}>{(note) => <span>{note()}</span>}</Show>
      </div>
      <canvas
        ref={(element) => {
          canvases[window.index] = element
        }}
        role="img"
        aria-label={window.screen.label}
        width={window.screen.width}
        height={window.screen.height}
      />
    </div>
  )

  return (
    <div
      class={`scene scene-${id}`}
      ref={(element) => {
        root = element
      }}
    >
      <For each={scene.screens}>
        {(screen, index) => <Window screen={screen} index={index()} />}
      </For>
      <div class="scene-controls">
        <Show when={status() === "failed"}>
          <span role="alert">{error()}</span>
        </Show>
        <Show when={status() === "failed" || (status() === "done" && id === "extensions")}>
          <button type="button" onClick={() => void run()}>
            Run again
          </button>
        </Show>
        <Show when={scene.loops && status() === "running"}>
          <button type="button" onClick={toggle}>
            {playing() ? "Pause" : "Play"}
          </button>
        </Show>
      </div>
    </div>
  )
}
