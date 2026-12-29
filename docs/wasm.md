# WebAssembly (`@tinybrowser/wasm`)

`@tinybrowser/wasm` ships the browser engine as a WASI Preview 2 component. It is explicit by design: there is no hidden singleton, no environment detection, and nothing reads the filesystem or globals on your behalf. One process can host independent browsers with different configuration.

## Two entries

- `@tinybrowser/wasm` — **Effect-native API** (`TinyBrowser`, `TinyBrowser.layer`, `TinyBrowser.make`). Every operation on `TinyBrowserService`, `UserContext`, `BrowserTab`, and `BrowserExtension` returns an `Effect` or `Stream`, with `Scope`-managed resource lifecycles, typed tagged errors (`BrowserDisposedError`, `SnapshotError`, `BindError`, `DomNodeError`, `ExtensionInstallError`, `TinyBrowserError`), fiber interruption, and pull-based pixel delta streams (`tab.streamDeltas`). You supply dependencies as Effect layers (`WasmModule`, `Network`, `WebSocketFactory`, `Wasi`, `FileSystem.FileSystem`).
- `@tinybrowser/wasm/promise` — **Promise facade** (`createTinyBrowser`, `restoreTinyBrowser`, `createTinyBrowserFromLayer`). A thin `ManagedRuntime` + `Scope` wrapper over the same Effect core, returning `Promise`s and `AsyncIterable`s.

`effect` ^4.2.1 is a peer dependency.

## What you supply

Every host passes:

- `instantiate` — generated loader from `@tinybrowser/wasm/instantiate`
- `module` — core module bytes (`{ bytes }`), a base URL (`{ url }`), or precompiled `WebAssembly.Module` values (`WasmModule.layerModules`)
- `fetch` / `Network` — HTTP transport for page requests
- `webSocket` / `WebSocketFactory` — page WebSocket connector:
  - `headerWebSocket` on **Node / Bun** (sends the engine's `Origin` and `Cookie` headers)
  - `domWebSocket` on **browsers / Deno / Workers** (DOM constructor; cannot set `Origin` or `Cookie` without a relay)
- `files` / `FileSystem.FileSystem` — answers protocol file reads (`DOM.setFileInputFiles`, BiDi `input.setFiles`, BiDi `webExtension.install` with `path`). Use `NodeFileSystem.layer`, `BunFileSystem.layer`, or `MemoryFileSystem.layer(files)` (absolute POSIX paths; relative keys throw `TypeError`).
- `wasi` / `Wasi` — stdout/stderr sinks (or `Wasi.layerLogger`)

Keep `tinybrowser.core.wasm`, `tinybrowser.core2.wasm`, and `tinybrowser.core3.wasm` together when loading from disk or a URL.

## Node & Bun

```ts
import { readFile } from "node:fs/promises"

import { instantiate } from "@tinybrowser/wasm/instantiate"
import { createTinyBrowser, headerWebSocket } from "@tinybrowser/wasm/promise"

const coreUrl = new URL(import.meta.resolve("@tinybrowser/wasm/core.wasm"))
const names = ["tinybrowser.core.wasm", "tinybrowser.core2.wasm", "tinybrowser.core3.wasm"]
const bytes = Object.fromEntries(
  await Promise.all(names.map(async (name) => [name, await readFile(new URL(name, coreUrl))])),
)

await using browser = await createTinyBrowser({
  instantiate,
  module: { bytes },
  fetch,
  webSocket: headerWebSocket,
  files: {},
})

const context = await browser.createUserContext()
const tab = await context.createTab()
const result = await tab.navigate("https://example.com/", { waitUntil: "networkidle" })
console.log(result.ok, result.reason, await tab.title())
```

## Cloudflare Workers

Import the `.wasm` subpaths as precompiled `WebAssembly.Module` values (they ship their own TypeScript declarations):

```ts
import coreWasm from "@tinybrowser/wasm/core.wasm"
import core2Wasm from "@tinybrowser/wasm/core2.wasm"
import core3Wasm from "@tinybrowser/wasm/core3.wasm"
import * as Effect from "effect/Effect"
import * as Layer from "effect/Layer"

import { instantiate } from "@tinybrowser/wasm/instantiate"
import {
  MemoryFileSystem,
  Network,
  TinyBrowser,
  Wasi,
  WasmModule,
  WebSocketFactory,
  domWebSocket,
  fetchHttpClientLayer,
} from "@tinybrowser/wasm"

export default {
  async fetch() {
    const layer = TinyBrowser.layer({ instantiate }).pipe(
      Layer.provide(
        WasmModule.layerModules({
          "tinybrowser.core.wasm": coreWasm,
          "tinybrowser.core2.wasm": core2Wasm,
          "tinybrowser.core3.wasm": core3Wasm,
        }),
      ),
      Layer.provide(
        Network.layer({ stripCloudflareHeaders: true }).pipe(
          Layer.provide(fetchHttpClientLayer(fetch)),
        ),
      ),
      Layer.provide(WebSocketFactory.layer(domWebSocket)),
      Layer.provide(MemoryFileSystem.layer({})),
      Layer.provide(Wasi.layer()),
    )

    const title = await Effect.runPromise(
      Effect.scoped(
        Effect.gen(function* () {
          const browser = yield* TinyBrowser
          const context = yield* browser.createUserContext()
          const tab = yield* context.createTab
          yield* tab.navigate("https://example.com/")
          return yield* tab.title
        }),
      ).pipe(Effect.provide(layer)),
    )
    return new Response(title)
  },
}
```

**Invariants for `workerd`:**
- Build the layer lazily inside `fetch()`, never at module scope (`workerd` forbids `crypto.getRandomValues` during global evaluation).
- Pass `Network.layer({ stripCloudflareHeaders: true })` to drop `cf-*` request headers.
- To share one Wasm instance across concurrent requests with per-request `ctx.fetch`, provide a custom `Network` service routing by `request.owner` (see [`apps/executor/browser.ts`](../apps/executor/browser.ts)).

## Browsers

A page cannot make unrestricted cross-origin requests or send `Origin`/`Cookie` on WebSockets, so wrap `Network` and `WebSocketFactory` with `ProxyHttpClient.layer({ endpoint })` and `ProxyWebSocket.layer({ endpoint })`, and load the core modules with `WasmModule.layerUrl(new URL("/wasm/", location.href))`.

Reference relay implementations live in [`apps/website/src/pages/api/hop.ts`](../apps/website/src/pages/api/hop.ts) and [`apps/website/src/pages/api/hop-ws.ts`](../apps/website/src/pages/api/hop-ws.ts), sharing wire codecs from [`packages/wasm/src/hop-wire.ts`](../packages/wasm/src/hop-wire.ts) and [`packages/wasm/src/web-socket-relay.ts`](../packages/wasm/src/web-socket-relay.ts).

## Navigation, rendering, and fonts

### `waitUntil` modes

| Mode | Resolves when |
| --- | --- |
| `load` | Document's `load` event fired (default for `navigate`, `setContent`, `traverseHistory`, `reload`) |
| `domcontentloaded` | `DOMContentLoaded` fired |
| `networkidle` | No in-flight fetches for 500 ms |
| `quiet` | No in-flight fetches, and `load` fired or 350 ms elapsed since commit (default for `restoreTabState`, `waitForIdle`) |

`NavigationResult.ok` is `true` only when the requested `waitUntil` condition was met (`false` for `timeout`, `aborted`, `step-cap`, `navigation-failed`). A timeout or `AbortSignal` stops waiting without aborting in-flight page `fetch()` calls; call `tab.stopLoading()` or dispose the tab to stop them explicitly.

### Viewport, rendering, pixel deltas, and fonts

- `tab.setViewport(width, height)` persists across subsequent navigations.
- `tab.setDeviceScaleFactor(value)` (positive finite, default `1`) drives `devicePixelRatio`, `resolution` media queries, `srcset`, and scaled `render()` / `renderDelta()` / `captureScreenshot()` output (screenshot clips remain in CSS pixels).
- `tab.renderDelta(width, height)` pulls raw RGBA tile deltas (scroll shifts plus changed patches; empty `patches` on unchanged frames). `tab.streamDeltas(width, height, { interval?, skipEmpty? })` exposes a pull-based Effect `Stream` (or `AsyncIterable` in `@tinybrowser/wasm/promise`) with backpressure.
- The engine embeds a 5.2 KiB Basic Latin sans-serif fallback font. Pass WOFF2 subsets via `fonts` at creation or `loadFonts` before the first `render()` / `renderDelta()` / `captureScreenshot()` so layout metrics match the first paint.

### Options & surface checks

Engine options (`profile`, `identity`, `userAgent`, `logLevel`, `rendererRequestTimeoutMs`, `serviceWorkerIdleTimeoutMs`, `jsHeapLimitMib`, `allowUserScripts`) share validation with the native daemon. `identity` is `"tinybrowser"`, `"chrome"`, or `{ userAgent }`. `jsHeapLimitMib` (32 to 4095, default 1024) caps the JS heap that all windows of one renderer share; it reserves nothing. Because the Wasm surface has no native socket, `proxy`, `resolve`, and `tlsCa` are rejected with an error naming the option and the `wasm` surface.

## Source pointers

| Need | Source |
| --- | --- |
| Exact WIT interface: types, resources, host imports | [`crates/wasm/wit/browser.wit`](../crates/wasm/wit/browser.wit) |
| Navigation pump, `waitUntil`, Effect services, engine loop | [`packages/wasm/src/driver.ts`](../packages/wasm/src/driver.ts) |
| Public TypeScript types and raw WIT bindings | [`packages/wasm/src/types.ts`](../packages/wasm/src/types.ts) |
| Promise API (`createTinyBrowser`, `restoreTinyBrowser`) | [`packages/wasm/src/promise/index.ts`](../packages/wasm/src/promise/index.ts) |
| `Network`, `fetchHttpClientLayer`, `ProxyHttpClient`, `ProxyWebSocket` | [`packages/wasm/src/network.ts`](../packages/wasm/src/network.ts) |
| `WasmModule` layers and `MemoryFileSystem` | [`packages/wasm/src/wasm-module.ts`](../packages/wasm/src/wasm-module.ts), [`packages/wasm/src/memory-file-system.ts`](../packages/wasm/src/memory-file-system.ts) |
| Minimal WASI shims and virtual clock | [`packages/wasm/src/wasi.ts`](../packages/wasm/src/wasi.ts) |
