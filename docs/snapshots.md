# Snapshots & State

tinybrowser supports two persistence mechanisms:

- **Linear-memory snapshots** — freeze a live Wasm browser (user contexts, tabs, DOM, JS heap, pending timers, cookies, Web Storage) into bytes and rehydrate or fan out clones in milliseconds. Designed for serverless scale-to-zero and instant branching. Tied to the exact engine `buildId`.
- **Portable JSON state** (`storageState` & `tabState`) — plain JSON cookies, Web Storage, IndexedDB, URL, and history. Survives engine upgrades and fits in SQLite or KV stores.

## Linear-memory snapshots

```ts
const snapshot = await browser.prepareSnapshot({
  mode: "live-tabs",
  inFlightIo: "abort-pending",
  dropRenderCaches: false,
})
await browser.unfreezeSnapshot() // or leave frozen / close

const clone = await restoreTinyBrowser({
  ...hostOptions,
  snapshot,
  restore: {
    clock: { kind: "keep-frozen" },
    rng: { kind: "reseed-from-host" },
  },
})

const context = await clone.bindUserContext(snapshot.manifest.userContexts[0].id)
const [tabId] = await context.tabIds()
const tab = await context.bindTab(tabId)
```

Run `bun run demo:snapshot` in `packages/wasm` to see [`examples/snapshot-demo.ts`](../packages/wasm/examples/snapshot-demo.ts) save a snapshot to disk in one process and rehydrate five clones in another.

### `prepareSnapshot` options

| Option | Values |
| --- | --- |
| `mode` | `"boot-only"` refuses open contexts/tabs. `"live-tabs"` keeps them. |
| `inFlightIo` | `"fail-if-pending"` refuses while any fetch, WebSocket, or file read is in flight. `"abort-pending"` fails each like a dropped network (`TypeError` for fetch, close code `1006` for WebSocket) and records counts in `manifest.abortedIo`. |
| `dropRenderCaches` | Must be `false` for now (`true` throws `Unsupported`). |

### `restore` options

| Option | Values |
| --- | --- |
| `clock` | `"keep-frozen"` preserves remaining timer delays; `"advance-to-host"` jumps to host time (overdue timers fire on first step); `"set-explicit"` sets `Date.now()` to `epochMillis`. Guest monotonic time never goes backwards. |
| `rng` | `"keep-frozen"` replays `Math.random()` identically across clones; `"reseed-from-host"` gives fresh entropy per clone; `"set-seed"` (`u64`) is reproducible across runs. `crypto.getRandomValues()` always uses host entropy. |
| `logLevel` | Overrides the clone's log level. |

### Invariants

- **Close protocol sessions first.** Both modes refuse open CDP and WebDriver sessions (they belong to host sockets); open new sessions after restore.
- **Frozen browsers do no work.** Every call on a frozen browser, context, or tab throws `SnapshotError` (`BrowserFrozen`) until `unfreezeSnapshot()`.
- **Exact build match.** `BrowserSnapshot` carries `buildId` (SHA-256 of the core module). Restoring into a different build fails with `BuildMismatch` before writing memory.
- **Re-bind handles after restore.** A restored engine has no JS handles yet. Discover IDs with `userContextIds()` / `context.tabIds()` (or `manifest.userContexts`) and bind with `bindUserContext(id)` / `bindTab(id)` (idempotent; unknown IDs throw `BindError`). Re-attach host-side prompt handlers and frame-event listeners on the bound objects.
- **Explicit disposal.** Contexts and tabs close only on `close()`, `dispose()`, or `using` — never via garbage collection.
- **Virtual clock.** Custom `Wasi` services receive the guest clock via `makeImports(clock)` and must read time only from it; a host monotonic clock behind the snapshot fails restore with `ClockWentBackwards`.
- **Serialization.** Store `snapshot.memory` as raw bytes and encode `manifest` + `clock` with `Schema.toCodecJson` over `SnapshotManifestSchema` and `GuestClockReadingSchema`.

## Portable JSON state

Use `storageState` and `tabState` when state must survive engine rebuilds or live in a database:

```ts
const context = await browser.createUserContext({ storageState })
const tab = await context.createTab()
await tab.restoreTabState(tabState)

const nextStorage = await context.exportStorageState()
const nextTab = await tab.exportTabState()
```

- `storageState` matches Playwright's shape (`cookies`, `origins`, optional `indexedDB`). Cookies use Unix seconds (`expires: -1` for session cookies); a leading dot in `domain` marks a domain cookie; `hostOnly` and `sameSiteRaw` (`"Default"`) are preserved.
- `restoreTabState` imports history + `sessionStorage` and reloads the saved entry without growing history (defaults to `waitUntil: "quiet"`).
- `parseStorageState` and `parseTabState` validate unknown input and throw `StateConversionError` with the failing path.

## Source pointers

| Need | Source |
| --- | --- |
| Snapshot freeze, restore, clock/RNG handling, handle binding | [`packages/wasm/src/driver.ts`](../packages/wasm/src/driver.ts) |
| `BrowserSnapshot`, schemas, and state conversion types | [`packages/wasm/src/types.ts`](../packages/wasm/src/types.ts) |
| End-to-end multi-process snapshot & clone example | [`packages/wasm/examples/snapshot-demo.ts`](../packages/wasm/examples/snapshot-demo.ts) |
| Portable state persisted in SQLite on Cloudflare Workers | [`apps/executor/store.ts`](../apps/executor/store.ts) |
