import { createUniqueId } from "solid-js"

import { MAX_VIEWPORT_WIDTH, type UserAgentPreset } from "../engine"
import { ariaBool } from "../ui"

interface SettingsPanelProps {
  ready: boolean
  viewportWidth: number
  viewportHeight: number
  onViewportWidth: (width: number) => void
  onScroll: (deltaY: number) => void
  inspectEnabled: boolean
  onInspect: () => void
  paintDiffEnabled: boolean
  onPaintDiff: () => void
  loopPaused: boolean
  onLoop: () => void
  onStep: () => void
  uaPreset: UserAgentPreset
  onUserAgent: (preset: UserAgentPreset) => void
}

export function SettingsPanel(props: SettingsPanelProps) {
  const viewportWidthId = createUniqueId()

  return (
    <>
      <div class="lab-control-row">
        <label class="lab-row-label" for={viewportWidthId}>
          Viewport
        </label>
        <div class="lab-group lab-vp-controls" role="group" aria-label="Viewport size">
          <input
            id={viewportWidthId}
            type="range"
            min={320}
            max={MAX_VIEWPORT_WIDTH}
            step={20}
            value={props.viewportWidth}
            disabled={!props.ready}
            aria-label="Viewport width"
            onInput={(event) =>
              props.onViewportWidth(Number.parseInt(event.currentTarget.value, 10))
            }
          />
          <span class="demo-label">
            {props.viewportWidth}×{props.viewportHeight}
          </span>
          <button type="button" disabled={!props.ready} onClick={() => props.onScroll(-240)}>
            Scroll up
          </button>
          <button type="button" disabled={!props.ready} onClick={() => props.onScroll(240)}>
            Scroll down
          </button>
        </div>
      </div>

      <div class="lab-control-row">
        <span class="lab-row-label">Overlays</span>
        <div class="lab-group" role="group" aria-label="Overlays">
          <button
            type="button"
            disabled={!props.ready}
            aria-pressed={ariaBool(props.inspectEnabled)}
            onClick={() => props.onInspect()}
          >
            Element inspector
          </button>
          <button
            type="button"
            disabled={!props.ready}
            aria-pressed={ariaBool(props.paintDiffEnabled)}
            onClick={() => props.onPaintDiff()}
          >
            Paint diff
          </button>
        </div>
      </div>

      <div class="lab-control-row">
        <span class="lab-row-label">Event loop</span>
        <div class="lab-group" role="group" aria-label="Event loop">
          <button
            type="button"
            disabled={!props.ready}
            aria-pressed={ariaBool(props.loopPaused)}
            onClick={() => props.onLoop()}
          >
            {props.loopPaused ? "Paused" : "Running"}
          </button>
          <button type="button" disabled={!props.ready} onClick={() => props.onStep()}>
            Step 1 tick
          </button>
        </div>
      </div>

      <div class="lab-control-row">
        <span class="lab-row-label">User agent</span>
        <div class="lab-group" role="group" aria-label="User agent">
          <button
            type="button"
            disabled={!props.ready}
            aria-pressed={ariaBool(props.uaPreset === "tinybrowser")}
            onClick={() => props.onUserAgent("tinybrowser")}
          >
            tinybrowser
          </button>
          <button
            type="button"
            disabled={!props.ready}
            aria-pressed={ariaBool(props.uaPreset === "chrome")}
            onClick={() => props.onUserAgent("chrome")}
          >
            Chrome
          </button>
        </div>
      </div>
    </>
  )
}
