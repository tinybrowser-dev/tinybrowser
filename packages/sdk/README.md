# @tinybrowser/sdk

Generated, fully typed [Chrome DevTools Protocol](https://chromedevtools.github.io/devtools-protocol/)
and [WebDriver BiDi](https://w3c.github.io/webdriver-bidi/) clients for
[tinybrowser](https://github.com/tinybrowser-dev/tinybrowser).

- **Effect API** at `@tinybrowser/sdk` (`Cdp`, `Bidi`, typed BiDi error tags for `Effect.catchTag`)
- **Promise API** at `@tinybrowser/sdk/promise`
- Drives both the native daemon over WebSocket and `@tinybrowser/wasm` over in-process Effect sockets

## Install

```sh
npm install @tinybrowser/sdk effect
# or
bun add @tinybrowser/sdk effect
```

Requires `effect` ^4.2.1 as a peer dependency.

## Quickstart

```ts
import { Bidi, Cdp } from "@tinybrowser/sdk/promise"

const cdp = await Cdp.connect({ url: "ws://127.0.0.1:41234/devtools/page/<id>" })
await cdp.Page.navigate({ url: "https://example.com" })
const { result } = await cdp.Runtime.evaluate({
  expression: "document.title",
  returnByValue: true,
})
console.log(result.value)
await cdp.close()

// Or drive @tinybrowser/wasm in-process with no TCP port:
// const cdp = await Cdp.connect(browser.cdpSocket(tab.raw.owner()))
// const bidi = await Bidi.connect(browser.bidiSocket())
```

## Documentation

- [Automation & SDK guide](https://github.com/tinybrowser-dev/tinybrowser/blob/main/docs/automation.md) — Daemon, Playwright/Selenium, Effect & Promise usage, error tags, and in-process Wasm sockets
- [Source map](https://github.com/tinybrowser-dev/tinybrowser/blob/main/docs/README.md#source-map) — Generated client sources and `tools/protocol-codegen`

## Codegen & tests

```sh
bun run generate:protocol       # from repo root: regenerate CDP and BiDi clients
bun run check:protocol-codegen  # fail if generated output is stale
bun run test                    # unit tests against an in-memory socket
bun run test:live               # end-to-end against built packages/wasm/dist
```

## License and credits

MIT. See [LICENSE](https://github.com/tinybrowser-dev/tinybrowser/blob/main/LICENSE),
[NOTICE](https://github.com/tinybrowser-dev/tinybrowser/blob/main/NOTICE), and
[CREDITS.md](https://github.com/tinybrowser-dev/tinybrowser/blob/main/CREDITS.md).
