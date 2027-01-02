# Automation & SDK

tinybrowser speaks **Chrome DevTools Protocol (CDP)** and **W3C WebDriver (Classic and BiDi)** on both the native daemon and `@tinybrowser/wasm`. Standard clients like Playwright, Selenium, and `@tinybrowser/sdk` drive it without custom adapters.

## Native daemon

Start one daemon per profile. It waits until bound and a renderer is ready, then prints its endpoint as JSON:

```sh
tinybrowser daemon start
# {"profile":"default","pid":12345,"host":"127.0.0.1","port":41234,"url":"http://127.0.0.1:41234"}

tinybrowser daemon status
tinybrowser daemon stop
```

Use `tinybrowser daemon serve` for foreground / supervisor mode. The single loopback port serves:

- **DevTools HTTP**: e.g. `PUT /json/new?https://example.com/`
- **CDP WebSocket**: `/devtools/browser/...` and `/devtools/page/<id>`
- **WebDriver Classic**: `POST /session`
- **WebDriver BiDi**: `ws://127.0.0.1:<port>/session`

### Playwright (CDP)

```js
import { chromium } from "playwright-core"

const browser = await chromium.connectOverCDP("http://127.0.0.1:41234")
const page = browser.contexts()[0].pages()[0]
await page.goto("https://example.com")
console.log(await page.title())
```

A working connection says nothing about the web APIs a page needs. If a test depends on a certain DOM or CSS feature, run it in Chromium too, and look the feature up on the [Web Platform Tests dashboard](https://tinybrowser.ericc.ch/wpt/).

### Selenium (WebDriver Classic / BiDi)

Point any WebDriver client at `http://127.0.0.1:<port>` (`POST /session` for Classic, `ws://127.0.0.1:<port>/session` for BiDi).

## Protocol servers on WebAssembly

`@tinybrowser/wasm` exposes the same CDP and WebDriver routes on Effect's `HttpRouter`:

```ts
import { serveCdp, serveWebDriver } from "@tinybrowser/wasm/promise/node"

const cdp = await serveCdp(browser, { port: 9222 })
const driver = await serveWebDriver(browser, { port: 4444 })
console.log(cdp.wsEndpoint, driver.url)

await cdp.close()
await driver.close()
```

With the Effect API, mount `layerCdpRoutes(browser)` or `layerWebDriverRoutes(browser)` on any `HttpServer`. Both servers enforce the same loopback `Host`, `Origin`, and `Sec-Fetch-*` guards as the native daemon.

## Typed SDK (`@tinybrowser/sdk`)

`@tinybrowser/sdk` provides generated, fully typed CDP and WebDriver BiDi clients — Effect API at the package root, Promise API at `@tinybrowser/sdk/promise`.

### Promise API

```ts
import { Bidi, Cdp } from "@tinybrowser/sdk/promise"

const cdp = await Cdp.connect({ url: "ws://127.0.0.1:41234/devtools/page/<id>" })
await cdp.Page.navigate({ url: "https://example.com" })
const { result } = await cdp.Runtime.evaluate({ expression: "document.title", returnByValue: true })
console.log(result.value)
await cdp.close()

const bidi = await Bidi.connect({ url: "ws://127.0.0.1:41234/session" })
await bidi.session["new"]({ capabilities: {} })
for await (const event of bidi.events("browsingContext.load")) {
  console.log(event.url)
}
await bidi.close()
```

### Driving `@tinybrowser/wasm` in-process

Pass the engine's in-process Effect `Socket` directly to `Cdp` or `Bidi` with no TCP port:

```ts
const cdp = await Cdp.connect(await browser.cdpSocket(tab.owner))
const bidi = await Bidi.connect(await browser.bidiSocket())
```

### Effect API & error handling

- `Cdp.layer` / `Bidi.layer` consume a `Socket.Socket` and scope event streams (`cdp.events(name)`, `bidi.events(name)`).
- CDP calls fail with `CdpError` (`code`, `method`, `message`).
- Every WebDriver BiDi error code is a tagged error (`no such frame` → `NoSuchFrame`, `invalid argument` → `InvalidArgument`), so `Effect.catchTag` works directly.
- `Bidi` sends nothing implicitly: call `session["new"]`, `session.subscribe`, and `session.end` explicitly.

## Source pointers

| Need | Source |
| --- | --- |
| All CLI daemon commands, flags, and defaults | [`src/cli.rs`](../src/cli.rs) (or `tinybrowser daemon --help`) |
| Native CDP & WebDriver server implementation | [`crates/cdp/`](../crates/cdp/), [`crates/webdriver/`](../crates/webdriver/), [`crates/server/`](../crates/server/) |
| Wasm `serveCdp` / `serveWebDriver` and route layers | [`packages/wasm/src/promise/node.ts`](../packages/wasm/src/promise/node.ts) |
| Generated CDP & BiDi clients and error tags | [`packages/sdk/src/`](../packages/sdk/src/), [`tools/protocol-codegen/`](../tools/protocol-codegen/) |
