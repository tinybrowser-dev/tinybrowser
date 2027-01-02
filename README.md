# tinybrowser

[![Sponsor](https://img.shields.io/github/sponsors/ericc-ch?label=Sponsor&logo=GitHub)](https://github.com/sponsors/ericc-ch) [![Ko-fi](https://img.shields.io/badge/Ko--fi-Sponsor-ff5e5b?logo=kofi&logoColor=white)](https://ko-fi.com/ericc_ch)

A pretty tiny browser you can embed anywhere.

It speaks the Chrome DevTools Protocol and W3C WebDriver (Classic and BiDi), so
Playwright and Selenium can drive it. It also compiles to WebAssembly, which is
how the [live demo](https://tinybrowser.ericc.ch/) runs inside your browser.

- [WebAssembly](docs/wasm.md): runs in Cloudflare Workers, Node, Bun, and browsers.
- [Snapshots](docs/snapshots.md): save a running browser to bytes, then restore or fork it later.
- [Automation](docs/automation.md): Playwright, Selenium, or the typed SDK.
- [Extensions](docs/extensions.md): Manifest V3, from the Chrome Web Store, a `.crx`, or a folder.

tinybrowser is experimental:

- Not every Web API is implemented yet. The [WPT page](https://tinybrowser.ericc.ch/wpt)
  shows current coverage.
- JavaScript runs on QuickJS-ng with no JIT, so JS-heavy pages are slower than
  on V8.
- One browser is one OS process, so sites inside it are not walled off from each
  other. Run one browser per user. The sandbox around it is Linux only and not
  battle-tested.
- Rendering is headless, one-shot screenshots only.

## Sponsors

Sponsored by:

<a href="https://neon.com">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/neon-logo-dark-color-safe-area.svg">
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/neon-logo-light-color-safe-area.svg">
    <img alt="Sponsored by Neon" src="docs/assets/neon-logo-light-color-safe-area.svg" height="44">
  </picture>
</a>

## Install

WebAssembly SDK:

```sh
npm install @tinybrowser/wasm
# or
bun add @tinybrowser/wasm
```

Native binary:

```sh
# macOS and Linux
curl -fsSL https://raw.githubusercontent.com/tinybrowser-dev/tinybrowser/main/install.sh | sh

# Windows (PowerShell)
irm https://raw.githubusercontent.com/tinybrowser-dev/tinybrowser/main/install.ps1 | iex

# npm launcher
npx tinybrowser --help
```

See [docs/installation.md](docs/installation.md) for platforms, `@tinybrowser/sdk`, environment overrides, and building from source.

## Quickstart

### WebAssembly (`@tinybrowser/wasm`)

```js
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

### Native daemon & Playwright

```sh
tinybrowser daemon start
# {"profile":"default","pid":12345,"host":"127.0.0.1","port":41234,"url":"http://127.0.0.1:41234"}
```

```js
import { chromium } from "playwright-core"

const browser = await chromium.connectOverCDP("http://127.0.0.1:41234")
const page = browser.contexts()[0].pages()[0]
await page.goto("https://example.com")
console.log(await page.title())
```

## Documentation

| Guide | Covers |
| --- | --- |
| [docs/README.md](docs/README.md) | Documentation index and master source map |
| [docs/installation.md](docs/installation.md) | Packages, native installers, platforms, building from source |
| [docs/wasm.md](docs/wasm.md) | Embedding in Node, Bun, Cloudflare Workers, and browsers; Effect & Promise APIs |
| [docs/snapshots.md](docs/snapshots.md) | Linear-memory snapshots for serverless/cloning, plus portable `storageState` & `tabState` |
| [docs/automation.md](docs/automation.md) | Daemon, Playwright/Selenium over CDP & WebDriver (Classic + BiDi), `@tinybrowser/sdk` |
| [docs/extensions.md](docs/extensions.md) | Manifest V3 extensions on native CLI and Wasm, explicit permission grants |

Packages in this repository: [`@tinybrowser/wasm`](packages/wasm/README.md),
[`@tinybrowser/sdk`](packages/sdk/README.md), [`tinybrowser`](packages/cli/README.md),
and the reference Workers app in [`apps/executor`](apps/executor/README.md).
Contributor docs live in [CONTRIBUTING.md](CONTRIBUTING.md) and [`docs/internal/`](docs/internal/).

## License and credits

MIT licensed ([LICENSE](LICENSE)). Third-party notices are in [NOTICE](NOTICE),
and acknowledgements are in [CREDITS.md](CREDITS.md).
