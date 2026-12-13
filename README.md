# tinybrowser

[![Sponsor](https://img.shields.io/github/sponsors/ericc-ch?label=Sponsor&logo=GitHub)](https://github.com/sponsors/ericc-ch) [![Ko-fi](https://img.shields.io/badge/Ko--fi-Sponsor-ff5e5b?logo=kofi&logoColor=white)](https://ko-fi.com/ericc_ch)

A pretty tiny browser you can embed anywhere.

It speaks the Chrome DevTools Protocol and W3C WebDriver (Classic and BiDi), so
Playwright and Selenium can drive it. It also compiles to WebAssembly, which is
how the [live demo](https://tinybrowser.ericc.ch/) runs inside your browser.

tinybrowser is experimental:

- Not every Web API is implemented yet. The [WPT page](https://tinybrowser.ericc.ch/wpt)
  shows current coverage.
- JavaScript runs on QuickJS-ng with no JIT, so JS-heavy pages are slower than
  on V8.
- There is no out-of-process iframe isolation yet, and OS sandboxing is not
  battle-tested.
- Rendering is headless, one-shot screenshots only.

Full documentation: <https://tinybrowser.ericc.ch/#documentation>

## Install

WebAssembly SDK:

```sh
npm install @tinybrowser/wasm
# or
bun add @tinybrowser/wasm
```

macOS and Linux:

```sh
curl -fsSL https://raw.githubusercontent.com/tinybrowser-dev/tinybrowser/main/install.sh | sh
```

Windows (PowerShell):

```powershell
irm https://raw.githubusercontent.com/tinybrowser-dev/tinybrowser/main/install.ps1 | iex
```

npm:

```sh
npx tinybrowser --help
npx tinybrowser daemon start

# or install globally
npm install -g tinybrowser
```

Archives for every platform are on
[GitHub Releases](https://github.com/tinybrowser-dev/tinybrowser/releases).

## WebAssembly

`@tinybrowser/wasm` ships as a WASI Preview 2 component. You pass the
component, the core module bytes, the WASI sinks, the `fetch` the engine uses,
and the in-memory file map protocol file reads answer from. Nothing reads the
filesystem or a global on your behalf.

```js
import { readFile } from "node:fs/promises"

import { instantiate } from "@tinybrowser/wasm/instantiate"
import { createTinyBrowser, headerWebSocket } from "@tinybrowser/wasm/promise"

const core = new URL(import.meta.resolve("@tinybrowser/wasm/core.wasm"))
const names = [
  "tinybrowser.core.wasm",
  "tinybrowser.core2.wasm",
  "tinybrowser.core3.wasm",
]
const bytes = Object.fromEntries(
  await Promise.all(names.map(async (name) => [name, await readFile(new URL(name, core))])),
)

const browser = await createTinyBrowser({
  instantiate,
  module: { bytes },
  fetch,
  webSocket: headerWebSocket,
  files: {},
})

const tab = browser.createUserContext().createTab()
const result = await tab.navigate("https://example.com/", { waitUntil: "networkidle" })

console.log(result.ok, result.reason, tab.title())
await browser.close()
```

`headerWebSocket` opens page sockets with the `{ headers, protocols }`
constructor form Bun and Node accept, so the engine's `Origin` and `Cookie`
reach the server. Browsers, Deno, and Workers pass `domWebSocket` instead, which
uses the DOM constructor and cannot set either header; an embedder that needs
them supplies a factory that goes through its own relay.

The same engine is available as Effect services: `TinyBrowser.layer`,
`WasmModule`, `Network`, `WebSocketFactory`, `Wasi`, and Effect's
`FileSystem.FileSystem` for protocol file reads. The Promise entry is a
`ManagedRuntime` over that layer.

The `waitUntil` modes and the full API are in
[packages/wasm/README.md](packages/wasm/README.md) and on the
[website](https://tinybrowser.ericc.ch/#documentation).

## Daemon

Start the daemon. It prints its endpoint as JSON:

```sh
tinybrowser daemon start
# {"profile":"default","pid":12345,"host":"127.0.0.1","port":41234,"url":"http://127.0.0.1:41234"}

tinybrowser daemon status
tinybrowser daemon stop
```

Open a tab with the DevTools HTTP endpoint:

```sh
curl -X PUT "http://127.0.0.1:41234/json/new?https://example.com/"
```

To connect Playwright over CDP, pass the printed URL to
`chromium.connectOverCDP`:

```js
import { chromium } from "playwright-core"

const browser = await chromium.connectOverCDP("http://127.0.0.1:41234")
const page = browser.contexts()[0].pages()[0]
await page.goto("https://example.com")
console.log(await page.title())
```

For WebDriver Classic, send `POST /session` to the same port. For BiDi, connect
to `ws://127.0.0.1:<port>/session`.

## Source reference

| Need                                                                   | File                                                                                    |
| ---------------------------------------------------------------------- | --------------------------------------------------------------------------------------- |
| Exact WIT interface: types, resources, host imports                    | [`crates/wasm/wit/browser.wit`](crates/wasm/wit/browser.wit)                            |
| Wasm driver internals: `waitUntil`, pump budgets, wakeups, public types | [`packages/wasm/src/driver.ts`](packages/wasm/src/driver.ts), [`types.ts`](packages/wasm/src/types.ts) |
| Browser loader, Workers loader, hop proxy, storage state schemas       | [`packages/wasm/README.md`](packages/wasm/README.md)                                    |
| Every CLI subcommand, flag, environment variable, and path             | [`src/cli.rs`](src/cli.rs) or `tinybrowser --help`                                      |
| npm CLI platform packages, target mapping, SHA-256 fallback, cache     | [`packages/cli/README.md`](packages/cli/README.md)                                      |
| Hosted Executor MCP app: Cloudflare Workers, SQLite persistence        | [`apps/executor/README.md`](apps/executor/README.md)                                    |
| Web Platform Tests coverage and failing tests                          | <https://tinybrowser.ericc.ch/wpt>                                                      |

## Building from source

```sh
git clone https://github.com/tinybrowser-dev/tinybrowser
cd tinybrowser
git submodule update --init third_party/blitz third_party/rquickjs third_party/html5ever
git -C third_party/rquickjs submodule update --init sys/quickjs
nix develop          # or rustup; rust-toolchain.toml selects the pinned nightly
cargo build --release
```

The release profile needs the pinned nightly (`build-std`,
`force-unwind-tables=no`). The WPT harness also needs `third_party/wpt`; see
[tools/wpt/README.md](tools/wpt/README.md). Before you change engine code, read
[CONTRIBUTING.md](CONTRIBUTING.md).

## License and credits

MIT licensed ([LICENSE](LICENSE)). Third-party notices are in [NOTICE](NOTICE),
and acknowledgements are in [CREDITS.md](CREDITS.md).
