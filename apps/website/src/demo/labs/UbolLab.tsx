import { onSettled } from "solid-js"
import { useAtomSet, useAtomValue } from "@effect/atom-solid"
import * as Cause from "effect/Cause"
import * as AsyncResult from "effect/reactivity/AsyncResult"

import { UBOL_VERSION } from "@/lib/ubol"

import type { ubolAtom } from "../browser-runtime"
import adsHtml from "../fixtures/ads.html?raw"
import type { DemoContext } from "../panels/context"

export const UBOL_FIXTURE_URL = "https://ads.tinybrowser.invalid/"

export function UbolLab(props: { ctx: DemoContext; ubol: typeof ubolAtom }) {
  const ubol = useAtomValue(() => props.ubol)
  const setEnabled = useAtomSet(() => props.ubol, { mode: "promise" })

  const enabled = (): boolean =>
    AsyncResult.match(ubol(), {
      onInitial: () => false,
      onFailure: () => false,
      onSuccess: (success) => success.value !== null,
    })

  const status = (): string => {
    const result = ubol()
    if (result.waiting) return "Installing…"
    return AsyncResult.match(result, {
      onInitial: () => "Not installed",
      onFailure: (failure) => `Install failed: ${Cause.pretty(failure.cause)}`,
      onSuccess: (success) =>
        success.value === null
          ? "Off: the extension is uninstalled"
          : `On: ${success.value.name} ${success.value.version} (${success.value.id})`,
    })
  }

  async function apply(next: boolean): Promise<void> {
    await setEnabled(next)
    await props.ctx.mountHtml(UBOL_FIXTURE_URL, adsHtml)
  }

  onSettled(() => {
    void apply(true)
  })

  return (
    <div class="lab-body">
      <div class="lab-body-head">
        <button
          class="demo-action"
          type="button"
          disabled={!props.ctx.ready() || ubol().waiting}
          aria-pressed={enabled() ? "true" : "false"}
          onClick={() => void apply(!enabled())}
        >
          {enabled() ? "Turn uBlock Origin Lite off" : "Turn uBlock Origin Lite on"}
        </button>
        <button
          class="demo-action"
          type="button"
          disabled={!props.ctx.ready() || ubol().waiting}
          onClick={() => void props.ctx.mountHtml(UBOL_FIXTURE_URL, adsHtml)}
        >
          Run the probes again
        </button>
      </div>
      <p class="lab-note">
        {status()}. The real uBlock Origin Lite {UBOL_VERSION} runs inside the WebAssembly engine
        with its own rulesets, service worker and storage.
      </p>
    </div>
  )
}
