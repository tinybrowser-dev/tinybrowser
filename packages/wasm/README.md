# @tinybrowser/wasm

[![Sponsor](https://img.shields.io/github/sponsors/ericc-ch?label=Sponsor&logo=GitHub)](https://github.com/sponsors/ericc-ch) [![Ko-fi](https://img.shields.io/badge/Ko--fi-Sponsor-ff5e5b?logo=kofi&logoColor=white)](https://ko-fi.com/ericc_ch)

An explicit Effect-first JavaScript driver for the `tinybrowser:browser@0.9.0`
WebAssembly component. The engine host is a set of Effect services and layers,
and the Promise entry runs that same layer on a `ManagedRuntime`. The driver
fetches, compiles, and instantiates nothing until you ask for it, and it takes
every input as a value you pass in.

Part of [tinybrowser](https://github.com/tinybrowser-dev/tinybrowser). See
<https://tinybrowser.ericc.ch> for the project and its live demo.

## Install

```sh
npm install @tinybrowser/wasm
# or
bun add @tinybrowser/wasm
```

The package ships the transpiled JavaScript glue, the component, and its core
modules. When the Rust component changes, rebuild them from this repository:

```sh
cargo build -p tinybrowser-wasm --target wasm32-wasip2 --release
bun install
cd packages/wasm
bun run build
```

`bun run build` transpiles with
[`jco`](https://github.com/bytecodealliance/jco), optionally optimizes the
component with `wasm-opt`, and compiles the TypeScript sources into `dist/`.
Set `WASM_OPT_LEVEL=0` to skip `wasm-opt`. Set `TINYBROWSER_WASM_PATH` to point
at a different component.

## Two entries

- `@tinybrowser/wasm` is the Effect API. `TinyBrowser.layer` builds the host,
  and you provide the engine's dependencies as layers.
- `@tinybrowser/wasm/promise` is the Promise API, built on a `ManagedRuntime`
  over the same layer. It takes plain values, including an in-memory file map.

`effect` is a required peer dependency. There are no per-platform subpaths: the
platform comes from the Effect platform layers you provide, such as
`fetchHttpClientLayer`, `NodeFileSystem.layer`, or an `@effect/platform-*`
`HttpClient`.

## What you supply

There is no hidden singleton and no environment detection. You pass:

- `instantiate`: the component's generated `instantiate` function.
- a module source: bytes for each core module, a base URL to fetch them from, or
  `WebAssembly.Module` values.
- `fetch`: the HTTP implementation the engine uses (Promise API).
- `webSocket`: the WebSocket constructor factory the engine uses for page
  sockets (Promise API).
- `files`: the in-memory file map protocol file reads answer from (Promise API).
- WASI sinks: `{ stdout, stderr }` (Promise API), or `Wasi.layerLogger` to send
  them through Effect's `Logger`.

The Effect API takes the same pieces as services: `WasmModule`, `Network`,
`WebSocketFactory`, `Wasi`, and `FileSystem.FileSystem`. One process can host
independent browsers with different configuration.

Two WebSocket factories are exported. `headerWebSocket` uses the
`{ headers: { Origin, Cookie }, protocols }` constructor form that Bun and Node
accept, so the engine's handshake reaches the server unchanged. `domWebSocket`
uses the DOM constructor, which takes only the URL and subprotocols; browsers,
Deno, and Workers cannot send the engine's `Origin` or `Cookie` through it. A
browser embedder that needs those headers wraps the page factory with
`ProxyWebSocket.layer`, which moves the handshake through a relay it controls.
Import either factory from `@tinybrowser/wasm` or `@tinybrowser/wasm/promise`.

## File system

`TinyBrowser.layer` requires Effect's `FileSystem.FileSystem`. The engine reads
every path the protocols take: CDP `DOM.setFileInputFiles`, BiDi
`input.setFiles`, and BiDi `webExtension.install` with `extensionData` type
`path`. There is no default and no fallback, so provide the implementation the
host has:

| Host | Layer |
| --- | --- |
| Node | `NodeFileSystem.layer` from `@effect/platform-node` |
| Bun | `BunFileSystem.layer` from `@effect/platform-bun` |
| Browser, Worker, or a host without disk access | `MemoryFileSystem.layer(files)` |
| Anything else | your own `FileSystem.FileSystem` |

`MemoryFileSystem` is exported from the package root. `MemoryFileSystem.layer(files)`
serves an absolute-path map of `Uint8Array` values, derives directories from the
keys, and keeps every write `NotFound`. Paths are absolute POSIX paths; a
relative key throws a `TypeError` naming the layer. The map and its bytes are
copied when the layer is built.

A protocol file upload names a path, and the host reads it:

```ts
const browser = await createTinyBrowser({
  instantiate,
  module: { bytes },
  fetch,
  webSocket: headerWebSocket,
  files: { "/uploads/note.txt": new TextEncoder().encode("hello") },
});

// CDP
await page.send("DOM.setFileInputFiles", {
  nodeId,
  files: ["/uploads/note.txt"],
});

// BiDi
await bidi.send("input.setFiles", {
  context,
  element: sharedId,
  files: ["/uploads/note.txt"],
});
```

The same map answers BiDi `webExtension.install` with `extensionData: { type:
"path", path: "/extensions/live" }`: the host walks the directory recursively
and sends every regular file with its relative path.

## Node

```ts
import { readFile } from "node:fs/promises";

import { instantiate } from "@tinybrowser/wasm/instantiate";
import {
  createTinyBrowser,
  headerWebSocket,
} from "@tinybrowser/wasm/promise";

const coreUrl = new URL(import.meta.resolve("@tinybrowser/wasm/core.wasm"));
const names = [
  "tinybrowser.core.wasm",
  "tinybrowser.core2.wasm",
  "tinybrowser.core3.wasm",
];
const bytes = Object.fromEntries(
  await Promise.all(
    names.map(async (name) => [name, await readFile(new URL(name, coreUrl))]),
  ),
);

const browser = await createTinyBrowser({
  instantiate,
  module: { bytes },
  fetch,
  webSocket: headerWebSocket,
  files: {},
  wasi: { stdout: (text) => console.log("[tinybrowser]", text) },
});

const context = browser.createUserContext({
  identity: { userAgent: "my-agent/1.0" },
});
const tab = context.createTab();

const result = await tab.navigate("https://example.com/", {
  waitUntil: "load",
  timeoutMs: 20_000,
});

console.log(result.reason, tab.title(), tab.url());

await browser.close();
```

`module` also accepts `{ url }`, which fetches each core module relative to that
URL through the HttpClient you provide. Nothing reads the filesystem
implicitly, so a Node caller reads the bytes or supplies `WebAssembly.Module`
values itself. `close()` (or `await using browser`) disposes the runtime, which
disposes the engine.

`identity` is `"tinybrowser"` (the default), `"chrome"`, or
`{ userAgent: "..." }` for a literal `User-Agent` value. The two presets move
the `User-Agent` header, the client hints, and the `navigator` values together;
a custom string sets only the header.

The engine options are `profile` (default `"default"`), `identity`, `userAgent`,
`proxy`, `resolve`, `tlsCa`, `logLevel` (default `"info"`),
`rendererRequestTimeoutMs`, `serviceWorkerIdleTimeoutMs`, `jsHeapLimitMib`, and
`allowUserScripts` (default `false`). `jsHeapLimitMib` (32 to 4095, default 1024)
caps the JS heap that all windows of one renderer share; it reserves nothing. Validation and defaults match `tinybrowser daemon serve`. The
wasm surface has no native socket, so `proxy`, `resolve`, and `tlsCa` are
accepted by the type and rejected with an error naming the option and the
`wasm` surface.

## CDP and WebDriver servers

Two servers expose a browser over the Chrome DevTools Protocol and WebDriver
(Classic HTTP plus BiDi). Both are route layers on Effect's `HttpRouter`, so the
platform owns the socket, the HTTP parser, and WebSocket framing. `browser` is a
`TinyBrowser` or the matching core adapter.

The Promise entry starts one on Node and returns the bound address:

```ts
import { serveCdp, serveWebDriver } from "@tinybrowser/wasm/promise";

const cdp = await serveCdp(browser, { port: 9222 });
console.log(cdp.url, cdp.wsEndpoint);

const driver = await serveWebDriver(browser, { port: 4444 });
console.log(driver.url);

await cdp.close();
await driver.close();
```

`host` defaults to `127.0.0.1`, `port` to an ephemeral port.
`maxMessageBytes` caps one WebSocket message (8 MiB by default) and
`maxBodyBytes` caps one WebDriver Classic request body (2 MiB by default). The
WebDriver engine asks for shutdown with `Browser.close`; the Promise handle then
disposes its runtime.

The Effect entry takes the platform yourself, so the same routes run on any
`HttpServer`:

```ts
import { NodeHttpServer } from "@effect/platform-node";
import { Layer } from "effect";
import { HttpRouter } from "effect/http";
import { createServer } from "node:http";
import { layerCdpRoutes, layerWebDriverRoutes } from "@tinybrowser/wasm";

const CdpServer = HttpRouter.serve(layerCdpRoutes(browser), {
  disableLogger: true,
  disableListenLog: true,
}).pipe(
  Layer.provide(
    NodeHttpServer.layer(() => createServer(), { host: "127.0.0.1", port: 9222 }),
  ),
);
```

`layerWebDriverRoutes` also provides `WebDriverServing`, whose `stopped` effect
completes when the engine asks to stop. Both servers reject non-loopback `Host`
headers, any `Origin`, and browser `Sec-Fetch-*` metadata, the same guards as
the native servers.

## Browser

A browser page cannot call cross-origin HTTP directly, so the engine talks to
the hop proxy in the website (`apps/website/src/pages/api/hop.ts`). Proxy mode
is `ProxyHttpClient.layer`, so the host is the Effect API:

```ts
import * as Layer from "effect/Layer";
import * as ManagedRuntime from "effect/ManagedRuntime";

import { instantiate } from "@tinybrowser/wasm/instantiate";
import {
  fetchHttpClientLayer,
  MemoryFileSystem,
  Network,
  ProxyHttpClient,
  ProxyWebSocket,
  TinyBrowser,
  WasmModule,
  Wasi,
  WebSocketFactory,
  domWebSocket,
} from "@tinybrowser/wasm";

const layer = TinyBrowser.layer({ instantiate }).pipe(
  Layer.provide(WasmModule.layerUrl(new URL("/wasm/", location.href))),
  Layer.provide(
    Network.layer().pipe(
      Layer.provide(
        ProxyHttpClient.layer({ endpoint: "/api/hop" }).pipe(
          Layer.provide(fetchHttpClientLayer(fetch)),
        ),
      ),
    ),
  ),
  Layer.provide(
    ProxyWebSocket.layer({ endpoint: "/api/hop-ws" }).pipe(
      Layer.provide(WebSocketFactory.layer(domWebSocket)),
    ),
  ),
  Layer.provide(MemoryFileSystem.layer({})),
  Layer.provide(Wasi.layer()),
);

const runtime = ManagedRuntime.make(layer);
const browser = await runtime.runPromise(TinyBrowser);
const tab = browser.createUserContext().createTab();
await tab.navigate("https://example.com/");
await runtime.dispose();
```

Copy the contents of `dist/wasm/` to the `baseUrl` you pass. A relative hop or
relay endpoint resolves against the page origin; outside a page, pass an
absolute URL.

## Workers

```ts
import coreWasm from "@tinybrowser/wasm/core.wasm";
import core2Wasm from "@tinybrowser/wasm/core2.wasm";
import core3Wasm from "@tinybrowser/wasm/core3.wasm";
import * as Layer from "effect/Layer";
import * as ManagedRuntime from "effect/ManagedRuntime";

import { instantiate } from "@tinybrowser/wasm/instantiate";
import {
  fetchHttpClientLayer,
  MemoryFileSystem,
  Network,
  TinyBrowser,
  WasmModule,
  Wasi,
  WebSocketFactory,
  domWebSocket,
} from "@tinybrowser/wasm";

export default {
  async fetch(request) {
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
    );
    const runtime = ManagedRuntime.make(layer);
    const browser = await runtime.runPromise(TinyBrowser);

    const tab = browser.createUserContext().createTab();
    await tab.navigate("https://example.com/");
    const title = tab.title();
    await runtime.dispose();
    return new Response(title);
  },
};
```

The `.wasm` subpath imports ship their own `WebAssembly.Module` declarations, so
`moduleResolution: nodenext` projects typecheck without a global `*.wasm` shim.

In `workerd`, build the layer lazily inside a request handler, not at module
scope. `workerd` forbids `crypto.getRandomValues` during global evaluation, and
the WASI shim may use it while instantiating.

Workers cannot read the response headers a page request carries beyond the
engine's own; `Network.layer({ stripCloudflareHeaders: true })` drops `cf-*`
request headers, the same default the old Workers transport had.

## State

Storage and history are plain JSON-serializable values. Persist them wherever
you like. The driver never writes to disk or `localStorage` on its own.

```ts
const context = browser.createUserContext({ storageState });
const tab = context.createTab();
await tab.restoreTabState(tabState);

// Later:
const nextStorage = context.exportStorageState();
const nextTab = tab.exportTabState();
```

`storageState` matches the Playwright shape: `cookies`, `origins`, and an
optional `indexedDB`. Cookies use Unix seconds and `expires: -1` for session
cookies. A leading dot in `domain` encodes a domain cookie. `hostOnly` is
included in exported cookies. `sameSite: "Default"` is preserved through the
`sameSiteRaw` field.

Web Storage keys and values are ordinary JavaScript strings in both directions.
The engine stores them DOMString-encoded so lone UTF-16 surrogates survive the
trip through Rust. `encodeDomString` and `decodeDomString` do that conversion,
and `localStorage()` and `sessionStorage()` decode before returning. The driver
stores `indexedDB` entries verbatim.

Both `parseStorageState` and `parseTabState` validate unknown input and throw
`StateConversionError` with the exact failing path.

## Snapshots

A snapshot freezes a running browser and copies its Wasm linear memory. A
restore writes that memory into a fresh engine instance, in this process or
another one. Everything inside the engine comes back: user contexts, tabs, DOM,
the JS heap, pending timers, cookies, and Web Storage. `bun run demo:snapshot`
runs [examples/snapshot-demo.ts](examples/snapshot-demo.ts), which saves a
snapshot to disk in one process and rehydrates five clones in a second one.

```ts
const snapshot = browser.prepareSnapshot({
  mode: "live-tabs",
  inFlightIo: "abort-pending",
  dropRenderCaches: false,
});
browser.unfreezeSnapshot(); // or keep it frozen, or close it

const clone = await restoreTinyBrowser({
  ...hostOptions,
  snapshot,
  restore: {
    clock: { kind: "keep-frozen" },
    rng: { kind: "reseed-from-host" },
  },
});
const context = clone.bindUserContext(snapshot.manifest.userContexts[0].id);
const tab = context.bindTab(context.tabIds()[0]);
```

`prepareSnapshot` options:

| Option | Values |
| --- | --- |
| `mode` | `boot-only` refuses any open user context or tab. `live-tabs` keeps them. Both refuse open CDP and WebDriver sessions, because those belong to host sockets. Close them first and open new ones after restore. |
| `inFlightIo` | `fail-if-pending` refuses while a fetch, WebSocket, or file read is in flight. `abort-pending` fails each one the way a dropped network would (the fetch rejects with a `TypeError`, the WebSocket closes with code 1006) before freezing. The counts are in `manifest.abortedIo`. |
| `dropRenderCaches` | Must be `false` for now. `true` is refused as `Unsupported`. |

While frozen, every call on the browser, its contexts, and its tabs throws
`SnapshotError` with reason `BrowserFrozen`, and the engine does no work.

`restore` options:

| Option | Values |
| --- | --- |
| `clock` | `keep-frozen` starts the guest clock at the moment of the snapshot, so a timer keeps its remaining delay. `advance-to-host` moves the guest clock forward to host time, so overdue timers fire on the first step. `set-explicit` with `epochMillis` sets `Date.now()` to that time. Guest monotonic time never goes backwards. |
| `rng` | `keep-frozen` replays the same `Math.random()` sequence in every clone. `reseed-from-host` gives each clone fresh entropy. `set-seed` with a `u64` seed is reproducible across clones and runs. `crypto.getRandomValues()` always reads host entropy, so it differs in every clone. |
| `logLevel` | Overrides the engine log level of the clone. |

A restored engine has no JS handles to its contexts and tabs. List them with
`userContextIds()` and `context.tabIds()` (or read `manifest.userContexts`),
then bind them with `bindUserContext(id)` and `bindTab(id)`. Binding the same
id twice returns the same object. An unknown id throws `BindError`. Prompt
handlers and frame-event listeners live on the host side, so set them again on
the bound objects.

Contexts and tabs close only when asked: `close()`, `dispose()`, or `using`.
Garbage collection of a handle never closes anything.

`BrowserSnapshot` holds `memory`, `manifest`, `buildId` (SHA-256 of the core
module), and `clock` (the guest clock at freeze time). A restore refuses a
snapshot taken by a different build (`BuildMismatch`) before it writes any
memory. To store a snapshot, write `memory` as bytes and encode the rest with
`Schema.toCodecJson` over `SnapshotManifestSchema` and
`GuestClockReadingSchema`, as the demo does.

The guest clock is virtual per engine instance. A custom `Wasi` service gets
it through `makeImports(clock)` and must read time only from it. If a host's
monotonic clock runs behind the snapshot, the engine refuses the restore with
`ClockWentBackwards`.

## Navigation

`navigate`, `setContent`, `traverseHistory`, `reload`, and `restoreTabState` return a
`NavigationResult`:

```ts
interface NavigationResult {
  ok: boolean;
  reason:
    | "load"
    | "domcontentloaded"
    | "networkidle"
    | "quiet"
    | "fragment"
    | "timeout"
    | "aborted"
    | "step-cap"
    | "navigation-failed";
  url: string;
  steps: number;
  idleSteps: number;
  elapsedMs: number;
  error?: string;
  status?: number;
  headers?: FetchHeader[];
}
```

A network navigation fills `status` and `headers` from the response it mounted.
`tab.lastResponse()` returns the same metadata as `{ url, status, headers }`, or
`null` when the current document was mounted locally.

`ok` is true only when the driver reached the requested `waitUntil` condition.
It is false for `timeout`, `aborted`, `step-cap`, and `navigation-failed`. A
fragment navigation resolves immediately with reason `fragment` and no
`status` or `headers`, like a same-document `page.goto` in Playwright. A
timeout or an `AbortSignal` stops waiting without touching the page's
in-flight `fetch()` calls
(<https://fetch.spec.whatwg.org/#fetch-method>). A new navigation replaces the
previous navigation and aborts the old document's requests, and
`tab.stopLoading()` or disposing the tab stops its requests explicitly.
`waitForIdle` pumps the event loop without issuing a new navigation.

`reload` refetches or remounts the current history entry without changing
history. `restoreTabState` imports a `TabState` and then calls `reload` on it.
The restored tab then shows the saved page, and history does not grow by one
entry. `restoreTabState` defaults to `quiet` rather than `load`: a resumed
context is disposed by its caller, so the restore waits for the page's own
post-load boot, including a boot request's timeout, before it returns. Pass
`waitUntil: "load"` to stop at the load event instead.

Lower-level controls are available when the high-level pump does not fit:
`tab.step()`, `tab.raw`, `tab.dispatchInput()`, `tab.lastResponse()`,
`tab.addPreloadScript()`, `tab.setViewport()`, `tab.evaluate()`, and
`tab.evaluate(source, { timeoutMs })`.

`addPreloadScript(script)` runs `script` before every document the context or tab
mounts. A tab runs the context scripts first, then its own scripts, then the
document's own scripts.

`setViewport(width, height)` keeps the size for later documents. The tab applies
the stored viewport to every mount until the next call changes it.

`setDeviceScaleFactor(value)` sets the tab's device pixels per CSS pixel. It
must be a positive finite number and defaults to `1`. The factor drives
`window.devicePixelRatio`, `resolution` media queries, and `srcset` density
selection. `render()` and `captureScreenshot()` output is scaled by it and rounded to
device pixels; screenshot clips stay in CSS pixels.

`dispatchInput` accepts `pointer-move`, `pointer-down`, `pointer-up`,
`double-click`, `wheel`, `key-down`, `key-up`, and `insert-text`. A
`double-click` sends a full click sequence with `clickCount` 1 and 2, so dblclick
handlers fire.

## Fonts

The engine embeds a 5.2 KiB Basic Latin sans-serif fallback font so layout and
ASCII screenshots work without passing `fonts`; any font registered through
`fonts` or `loadFonts` takes priority ahead of it. Pass WOFF2 subsets the host
can decode. `loadFonts` runs once, before the first `render()` or `screenshot()`;
text laid out before that uses the fallback metrics, so pass `fonts` when layout
must match the first paint. A host whose bundler cannot import font files can
embed the bytes as base64 text and decode them, as `apps/executor/fonts.ts` does.

## Extensions

Install MV3 extensions from an archive or an in-memory file map. The grant is
explicit: nothing is granted implicitly, and an install fails if the manifest
asks for more than the grant allows. Pass `grant: "declared"` to grant exactly
what the manifest declares, or list both arrays explicitly.

```ts
const extension = browser.installExtension(
  { type: "files", files: { "manifest.json": manifest, "popup.html": popup } , rootPathForId: "/ext/example" },
  { grant: { permissions: ["storage"], hostPermissions: ["https://example.test/*"] } },
);

await tab.navigate(`chrome-extension://${extension.id}/popup.html`);
const popup = extension.triggerAction(tab); // a BrowserTab tied to `tab`, or null with no default_popup
extension.uninstall();
```

`installExtension` accepts `{ type: "archive", bytes }` or `{ type: "files",
files, rootPathForId }`. `browser.getExtensions()` returns
`BrowserExtension[]`; each has `id`, `name`, `version`, `lifetime`, `source`,
`triggerAction(tab)`, and `uninstall()`. `lifetime` is `"persistent"` or
`"session"`; `source` is `"unpacked"`, `"archive"`, or `"webStore"`. The
extension lives in the in-memory profile the embedder controls. An installed
extension page is reachable at `chrome-extension://<id>/<page>` through
`tab.navigate`. WebDriver BiDi `webExtension.install` with `extensionData` type
`path` reads the directory through the required `FileSystem.FileSystem`, so the
host must be able to reach it. The wasm surface does not read extension
archives or the Web Store, so `archivePath` and `webStore` are rejected with
`unsupported operation` naming the option and the surface; send `base64` or an
in-memory file map instead.
Install failures throw `ExtensionInstallError` with a `code` of
`"missing-permissions"` (plus `missingPermissions` and
`missingHostPermissions`), `"invalid-package"`, or `"persist"`.

## Network

`Network.layer(options)` is the engine's HTTP transport, built on Effect's
`HttpClient`. `fetchHttpClientLayer(fetch)` provides a fetch-backed
`HttpClient` with `redirect: "manual"` and `cache: "no-store"`:

```ts
const layer = TinyBrowser.layer({ instantiate }).pipe(
  Layer.provide(Network.layer().pipe(Layer.provide(fetchHttpClientLayer(fetch)))),
);
```

`Network.layer` keeps the engine's request and response rules:

- strips `host`, `connection`, `content-length`, `transfer-encoding`,
  `keep-alive`, `upgrade`, and optionally `cf-*` request headers
- strips `content-encoding` and `content-length` from responses and keeps
  `Set-Cookie` lines separate
- enforces `maxBodyBytes` by cancelling the response stream
- maps failures to `dns`, `connect`, `tls`, `timeout`, `limit`, `queue-full`, or
  `cancelled`
- never adds `b3` or `traceparent` to a page request

`onHopStart` and `onHopSettled` receive each exchange for logging or metrics.
`validateUrl` is the last chance to reject a URL before any network call.
`stripCloudflareHeaders: true` drops `cf-*` request headers.

### WebSockets

`WebSocketFactory.layer(connect)` provides the factory the engine calls to open
a page `WebSocket`. The handshake carries the engine's `Origin`, optional
`Cookie`, and subprotocols. Pass `headerWebSocket` on Bun and Node, and
`domWebSocket` in a browser, Deno, or Worker. `domWebSocket` cannot send the
`Origin` or `Cookie` because the DOM constructor accepts only the URL and
subprotocols; wrap it with `ProxyWebSocket.layer` and a relay endpoint to move
the handshake through your server. A factory that throws settles the engine's
socket with the `connect` error.

`makeFetchHttpClient(fetch)` returns the same fetch-backed `HttpClient` as a
value, and `makeNetwork(client, options)` returns a `NetworkService` for a
client you pick yourself. A host that routes each tab through a different
`fetch` provides its own `Network`:

```ts
Layer.succeed(Network, {
  exchange: (request) => {
    const client = clients.get(request.owner);
    return client === undefined
      ? Effect.succeed({ tag: "err", val: "cancelled" })
      : makeNetwork(client, { maxBodyBytes: 4 * 1024 * 1024 }).exchange(request);
  },
});
```

`ProxyHttpClient.layer({ endpoint })` wraps another `HttpClient` and posts one
JSON hop request per exchange to your endpoint, decoding the binary frame
response from `apps/website/src/pages/api/hop.ts`. It expects
`application/octet-stream` and maps framed `error` metadata back to the
component's error variants. The frame code lives in
`packages/wasm/src/hop-wire.ts`, and the website re-exports it from
`apps/website/src/lib/hop-wire.ts`. The endpoint is absolute outside a browser;
inside a page a relative endpoint resolves against the page origin.

`ProxyWebSocket.layer({ endpoint })` wraps the real `WebSocketFactory` and
opens one relay socket per page socket to your endpoint. After the relay opens,
it sends the engine's target URL, subprotocols, `Origin`, and `Cookie` as one
JSON message, waits for the relay's protocol and extensions reply, then passes
frames and closes through unchanged. The endpoint accepts `http:` or `https:`
(mapped to `ws:` or `wss:`) and `ws:` or `wss:`, is absolute outside a browser,
and resolves a relative endpoint against the page origin inside one. The relay
lives in `apps/website/src/pages/api/hop-ws.ts`, and both sides share the
message codec from `packages/wasm/src/web-socket-relay.ts`.

## Exports

| Entry | Contents |
| --- | --- |
| `@tinybrowser/wasm` | Effect API: `TinyBrowser`, `WasmModule`, `Network`, `ProxyHttpClient`, `ProxyWebSocket`, `Wasi`, `MemoryFileSystem`, and state conversion |
| `@tinybrowser/wasm/promise` | Promise API over one `ManagedRuntime`, plus `serveCdp` and `serveWebDriver` |
| `@tinybrowser/wasm/wasi` | WASI shim and asset URLs |
| `@tinybrowser/wasm/instantiate` | generated `instantiate` function |
| `@tinybrowser/wasm/core.wasm` | main core Wasm module |
| `@tinybrowser/wasm/core2.wasm`, `core3.wasm` | small companion core modules |

The core API is intentionally verbose. A convenience helper that would hide a
fetch, a global, or a choice about the environment does not belong there.

## Source pointers

| Need | Source |
| --- | --- |
| Full WIT contract (resources, types, host imports) | [crates/wasm/wit/browser.wit](https://github.com/tinybrowser-dev/tinybrowser/blob/main/crates/wasm/wit/browser.wit) |
| Navigation pump, `waitUntil` modes, and wakeups | [packages/wasm/src/driver.ts](https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/wasm/src/driver.ts) |
| Public TypeScript types and raw WIT bindings | [packages/wasm/src/types.ts](https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/wasm/src/types.ts) |
| Effect services and the engine step loop | [packages/wasm/src/driver.ts](https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/wasm/src/driver.ts) |
| `HttpClient`-backed fetch and hop proxy | [packages/wasm/src/network.ts](https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/wasm/src/network.ts) |
| Module loading layers | [packages/wasm/src/wasm-module.ts](https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/wasm/src/wasm-module.ts) |
| In-memory `FileSystem` for protocol file reads | [packages/wasm/src/memory-file-system.ts](https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/wasm/src/memory-file-system.ts) |
| Promise surface | [packages/wasm/src/promise/index.ts](https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/wasm/src/promise/index.ts) |
| Minimal WASI shims | [packages/wasm/src/wasi.ts](https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/wasm/src/wasi.ts) |
| Full project documentation and live demo | [tinybrowser.ericc.ch/#documentation](https://tinybrowser.ericc.ch/#documentation) |

## License and credits

MIT. See
[LICENSE](https://github.com/tinybrowser-dev/tinybrowser/blob/main/LICENSE),
[NOTICE](https://github.com/tinybrowser-dev/tinybrowser/blob/main/NOTICE), and
[CREDITS.md](https://github.com/tinybrowser-dev/tinybrowser/blob/main/CREDITS.md).
The source lives at
[tinybrowser-dev/tinybrowser](https://github.com/tinybrowser-dev/tinybrowser),
and the project site is <https://tinybrowser.ericc.ch>.
