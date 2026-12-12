# @tinybrowser/sdk

Typed [Chrome DevTools Protocol](https://chromedevtools.github.io/devtools-protocol/)
clients for tinybrowser. Every domain, command, event and type in the protocol is
generated from the vendored protocol files, including experimental and deprecated
members (marked with `@experimental` and `@deprecated` JSDoc tags).

The Effect API lives at the package root and the Promise API at
`@tinybrowser/sdk/promise`. The Promise API is a thin wrapper over the same
Effect client; both speak CDP over an Effect `Socket`.

## Install

```sh
bun add @tinybrowser/sdk effect
```

`effect` ^4.2.1 is a peer dependency.

## Effect API

```ts
import * as Effect from "effect/Effect"
import * as Socket from "effect/socket/Socket"
import { Cdp } from "@tinybrowser/sdk"

const program = Effect.gen(function* () {
  const cdp = yield* Cdp
  const navigation = yield* cdp.Page.navigate({ url: "https://example.com" })
  const title = yield* cdp.Runtime.evaluate({
    expression: "document.title",
    returnByValue: true,
  })
  return { navigation, title: title.result.value }
})

const result = await Effect.runPromise(
  Effect.scoped(program.pipe(Effect.provide(Cdp.layer), Effect.provide(socketLayer))),
)
```

`Cdp.create` and `Cdp.layer` need a `Socket.Socket`, for example
`Socket.layerWebSocket(url).pipe(Layer.provide(Socket.layerWebSocketConstructorGlobal))`.
Calls fail with `CdpError`, which carries the protocol error `code`, the
`method`, and the `message`. Results are decoded with the generated schema, and
an invalid result is a defect.

`cdp.close()` rejects in-flight and later calls with `CdpError` and is
idempotent. The scope finalizer calls it too, so a scoped program releases the
connection when it ends.

Events are a `Stream` scoped to the session the client was created for:

```ts
const loaded = cdp.events("Page.loadEventFired")
yield* Stream.runHead(loaded)
```

`cdp.session(sessionId)` returns a client whose calls carry that `sessionId`
and whose `events` only see events for it.

## Promise API

```ts
import { Cdp } from "@tinybrowser/sdk/promise"

const cdp = await Cdp.connect({ url: "ws://127.0.0.1:9222/devtools/page/1" })
// or: await Cdp.connect(socket)

const navigation = await cdp.Page.navigate({ url: "https://example.com" })
const evaluated = await cdp.Runtime.evaluate({
  expression: "document.title",
  returnByValue: true,
})

for await (const event of cdp.events("Page.loadEventFired")) {
  console.log(event.timestamp)
}

await cdp.close()
```

`Cdp.connect({ url })` builds a WebSocket socket with the global `WebSocket`
constructor. `close()` rejects in-flight and later calls with `CdpError` and is
idempotent. The interface also implements `Symbol.asyncDispose`.

## With `@tinybrowser/wasm`

`@tinybrowser/wasm` exposes an in-process CDP socket, so a wasm browser can be
driven with the same clients:

```ts
import { Cdp } from "@tinybrowser/sdk/promise"

const browser = await createTinyBrowser({ /* ... */ })
const tab = browser.createUserContext().createTab()
const cdp = await Cdp.connect(browser.cdpSocket(tab.raw.owner()))
```

The socket is an Effect `Socket`; `@tinybrowser/wasm` imports only `effect`, not
this package.

## Generated code

`src/generated/cdp.ts` (schemas plus the Effect client) and
`src/promise/generated/cdp.ts` (Promise wrapper) are generated from
`vendor/devtools-protocol`. Do not edit them by hand.

```sh
bun run generate         # rewrite the generated files
bun run check:generated  # fail when the committed output is stale
```

## Tests

```sh
bun test            # unit tests against an in-memory socket
bun run test:live   # end-to-end through a built @tinybrowser/wasm dist
```

The live test needs `packages/wasm/dist` and is excluded from `check` and CI.
