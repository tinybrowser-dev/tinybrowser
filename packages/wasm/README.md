# @tinybrowser/wasm

[![Sponsor](https://img.shields.io/github/sponsors/ericc-ch?label=Sponsor&logo=GitHub)](https://github.com/sponsors/ericc-ch) [![Ko-fi](https://img.shields.io/badge/Ko--fi-Sponsor-ff5e5b?logo=kofi&logoColor=white)](https://ko-fi.com/ericc_ch)

WebAssembly driver for [tinybrowser](https://github.com/tinybrowser-dev/tinybrowser)
(`tinybrowser:browser@0.9.0`, WASI Preview 2). Embed a browser in Cloudflare
Workers, Node, Bun, or a web page.

- **Explicit by design**: no hidden singletons, no environment detection, and no
  implicit disk or network reads. Pass your own module source, `fetch`,
  WebSocket factory, filesystem, and WASI sinks.
- **Two entries**: Effect API at `@tinybrowser/wasm` (`TinyBrowser.layer`) and
  Promise API at `@tinybrowser/wasm/promise` (`createTinyBrowser`), built on the
  same layer.

## Install

```sh
npm install @tinybrowser/wasm effect
# or
bun add @tinybrowser/wasm effect
```

Requires Node 22+ (or Bun, Workers, or a modern browser) and `effect` ^4.2.1.

## Quickstart (Node / Bun)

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

## Exports

| Entry | Contents |
| --- | --- |
| `@tinybrowser/wasm` | Effect-native API: `TinyBrowser`, `WasmModule`, `Network`, `ProxyHttpClient`, `ProxyWebSocket`, `Wasi`, `MemoryFileSystem`, scoped contexts/tabs/extensions, `Stream` events & pixel deltas, state & snapshot schemas |
| `@tinybrowser/wasm/promise` | Platform-agnostic Promise facade (`createTinyBrowser`, `restoreTinyBrowser`, `createTinyBrowserFromLayer`) |
| `@tinybrowser/wasm/promise/node` | Node HTTP server helpers (`serveCdp`, `serveWebDriver`; requires `@effect/platform-node`) |
| `@tinybrowser/wasm/wasi` | WASI shim and asset URLs |
| `@tinybrowser/wasm/instantiate` | Generated component `instantiate` function |
| `@tinybrowser/wasm/core.wasm` | Main core Wasm module (`core2.wasm`, `core3.wasm` are companion modules) |

## Documentation

Full guides and source pointers live in the repository's `docs/`:

- [WebAssembly guide](https://github.com/tinybrowser-dev/tinybrowser/blob/main/docs/wasm.md) — Node, Bun, Cloudflare Workers, browsers, Effect vs Promise, navigation, screenshots, fonts
- [Snapshots & state](https://github.com/tinybrowser-dev/tinybrowser/blob/main/docs/snapshots.md) — Linear-memory snapshots for serverless/cloning, virtual clock & RNG, `storageState` & `tabState`
- [Automation & SDK](https://github.com/tinybrowser-dev/tinybrowser/blob/main/docs/automation.md) — `serveCdp`, `serveWebDriver`, in-process sockets with `@tinybrowser/sdk`
- [Extensions](https://github.com/tinybrowser-dev/tinybrowser/blob/main/docs/extensions.md) — MV3 extensions and explicit permission grants
- [Source map](https://github.com/tinybrowser-dev/tinybrowser/blob/main/docs/README.md#source-map) — Direct pointers to `browser.wit`, `driver.ts`, `types.ts`, and `network.ts`

## License and credits

MIT. See [LICENSE](https://github.com/tinybrowser-dev/tinybrowser/blob/main/LICENSE),
[NOTICE](https://github.com/tinybrowser-dev/tinybrowser/blob/main/NOTICE), and
[CREDITS.md](https://github.com/tinybrowser-dev/tinybrowser/blob/main/CREDITS.md).
