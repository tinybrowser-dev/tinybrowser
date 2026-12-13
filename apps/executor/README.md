# Tinybrowser Executor app

The app exposes a headless browser through MCP tools. It runs tinybrowser's
WebAssembly engine inside Executor's `workerd` isolate and stores session state
in the app's SQLite database.

Use it in two modes:

- Stateless: pass `url` and omit `sessionId` to `browse.read`, `browse.snapshot`,
  `browse.extract`, or `browse.screenshot`. The app creates a temporary context,
  returns the result, and discards it without touching session rows.
- Stateful: configure a session, navigate, snapshot, act on refs, and read logs.
  Every call hydrates a fresh context from SQLite and persists the result.

## Tools

| Tool | Kind | Purpose |
| --- | --- | --- |
| `browse.read` | mutation | Return a page as Markdown. Persists state when `sessionId` is set |
| `browse.snapshot` | mutation | Return an accessibility tree with stable refs and a `snapshotId` |
| `browse.extract` | mutation | Return JSON-LD, meta, Open Graph, Twitter, headings, links, forms, and tables |
| `browse.screenshot` | mutation | Return a PNG or JPEG as an MCP image content block |
| `browse.navigate` | mutation | Open a URL, wait for a lifecycle state, and persist the tab |
| `browse.act` | mutation | Run click, fill, select, check, press, hover, scroll, upload, and waitFor actions |
| `browse.back` | mutation | Move back through persisted history |
| `browse.forward` | mutation | Move forward through persisted history |
| `browse.eval` | mutation | Evaluate JavaScript, optionally after a navigation |
| `browse.logs` | mutation | Read console, page-error, and network entries, optionally marking them read |
| `browse.more` | query | Page through a truncated text artifact by handle |
| `sessions.list` | query | List sessions with profiles, tab counts, and cookie counts |
| `sessions.configure` | mutation | Create or update a session profile |
| `sessions.clone` | mutation | Copy a session and its profile into a target id |
| `sessions.get` | query | Inspect metadata, profile, storage counts, and tab summaries |
| `sessions.exportState` | query | Export `storageState`, the profile, and tab states |
| `sessions.importState` | mutation | Import `storageState`, an optional profile, and optional tabs |
| `sessions.delete` | mutation | Delete a session and every row it owns |

`browse.read`, `browse.snapshot`, `browse.extract`, and `browse.screenshot` are
mutations because a stateful call persists cookies, storage, history, logs, and
snapshot refs. Without `sessionId`, they behave as one-shot reads.

`sessionId` is the durable identity. `tabId` defaults to `"main"` and keeps its
own history and sessionStorage. Navigation accepts `waitUntil`, `timeoutMs`, and
`maxSteps`. `browse.navigate` also accepts `userAgent`, `includeSnapshot`, and
`maxChars`.

## Interaction loop

`browse.snapshot` returns `refs` plus a `snapshotId`. Each ref stores a
deterministic `(role, name, nth)` identity, so `browse.act` can re-resolve it on a
fresh Wasm hydration. Pass the `snapshotId` that produced the refs.

```text
sessions.configure -> browse.navigate -> browse.snapshot -> browse.act -> browse.snapshot
```

`browse.act` runs every action on one hydrated tab, so a multi-step form fill
keeps its SPA and form state. It stops at the first failure and returns
`haltedAt`, `error`, `code`, and a fresh snapshot. When the page navigates or
changes, refs go stale and the call returns `stale_snapshot` or `stale_ref`.
Take a new snapshot and retry.

Action inputs:

| Action | Inputs |
| --- | --- |
| `click` | `ref`, `selector`, or `x`/`y`; optional `button`, `doubleClick`, `modifiers` |
| `fill` | `ref` or `selector`, plus `value` |
| `select` | `ref` or `selector`, plus `value`, `label`, or `index` |
| `check` / `uncheck` | `ref` or `selector` |
| `press` | `key`, optional `ref`/`selector`, optional `modifiers` |
| `hover` | `ref`, `selector`, or `x`/`y` |
| `scroll` | `direction` and `amount`, or `ref`/`selector` |
| `upload` | `ref` or `selector`, plus `files` of `{ name, mimeType, base64 }` |
| `waitFor` | `text` or `selector`, optional `timeoutMs` (default 3000) |

Modifiers are `Alt`, `Control`, `Meta`, and `Shift`. `browse.act` dispatches
trusted pointer and key events through the engine, then waits for the quiet
lifecycle with a short idle budget.

## Profiles

`sessions.configure` stores a profile on the session row. Every hydrated tab
applies it before work starts:

| Field | Effect |
| --- | --- |
| `userAgent` | Passed to `createUserContext({ identity: { userAgent } })` |
| `viewport` | `width`, `height`, and optional `deviceScaleFactor` (device pixels per CSS pixel, default 1); applied with `tab.setViewport` and `tab.setDeviceScaleFactor`; defaults to 1280x800 |
| `extraHeaders` | Applied with `tab.setExtraHTTPHeaders` |
| `blockedUrls` | Applied with `tab.setBlockedURLs` |
| `initScripts` | Registered with `context.addPreloadScript` |
| `dialogPolicy` | Answers dialogs as accepted (`defaultValue`) or dismissed |

`sessions.list` and `sessions.get` return the profile with tab and cookie
counts. `sessions.clone` copies it. `sessions.exportState` and
`sessions.importState` move it with Playwright-compatible `storageState` and
tinybrowser tab state.

## Logs and artifacts

Each session call records drained console, page-error, and network events in
`tb_logs`. Console duplicates collapse into one row with a count. Header values
for cookies and authorization are redacted. `browse.logs` filters by kind,
pages results, and can mark entries read.

Truncated Markdown, snapshots, and extracted text are stored in `tb_artifacts`
and returned with a `handle`. `browse.more` pages through the artifact. Old
artifacts and logs are pruned with a bounded ring.

## Install

The app pins the framework version the local host reports:

```sh
executor apps framework
# {"version":"0.0.1-beta.148"}
```

`package.json` must use that exact `apps` version. The app also depends on
`@tinybrowser/wasm@^0.0.20`. Install at the repository root:

```sh
bun install
```

Git ignores `node_modules` and lockfiles, and a deploy never includes them. The
CLI sends the directory minus `.git` and `node_modules`.

## Typecheck and test

`bun run typecheck` resolves `@tinybrowser/wasm` through its real `exports`
map, so it needs the package's declarations. Emit them from the repository root,
or run the full Wasm build once:

```sh
cd packages/wasm && bunx tsc -p tsconfig.build.json
# or, for the live tests too:
bun run build:wasm
```

The live act and font tests load the built engine, so they need
`packages/wasm/dist/wasm/` as well. Run the checks from this directory:

```sh
bun run typecheck
bun run test
```

The store tests use Node's in-memory SQLite (`node:sqlite`), and the act tests
use a real Wasm tab.

## Deploy locally

Run deploy commands from the repository root. The local CLI starts the
background Executor host when needed.

```sh
executor apps create --name "Tinybrowser" --files ./apps/executor
executor apps source --app <app-id> | jq -r .revision.commit
executor apps deploy --app <app-id> --commit <first-commit>
```

After the first deploy, save and deploy each revision:

```sh
executor apps commit --app <app-id> --files ./apps/executor \
  --expected <last-commit> --message "Describe the change"
executor apps deploy --app <app-id> --commit <new-commit>
```

A commit saves working source but does not change the running app. Deploy the
`revision.commit` the commit returns, not the `--expected` commit. Executor
applies the migrations in `migrations/` on deploy in one transaction.

## Deploy to Executor Cloud or self-host

Sign in once. Use `--host <origin>` for a self-hosted Executor.

```sh
executor login
# executor login --host https://executor.example.com
```

Then use the same create, commit, and deploy commands. Add
`--organization <organization-id>` when the signed-in default is not the target
organization:

```sh
executor apps create --name "Tinybrowser" --organization <org> \
  --files ./apps/executor
executor apps commit --app <app-id> --organization <org> \
  --files ./apps/executor --expected <last-commit> \
  --message "Describe the change"
executor apps deploy --app <app-id> --organization <org> --commit <new-commit>
```

After a deploy, start a new `execute` session so the agent discovers the new
tools.

Do not deploy this app until the published `@tinybrowser/wasm` ships the Effect
entry (`TinyBrowser.layer`, `makeNetwork`, `makeFetchHttpClient`); 0.0.20 has
the removed `/workers` loaders. The local proof for this milestone is `bun run test`
plus the TypeScript check above.

## Packaged skill

Omit `skills` in `defineApp` to auto-package `skills/`. The app ships
`skills/browser/SKILL.md`, which teaches the stateless and stateful workflows,
the snapshot-act-verify loop, stale-ref recovery, and profile management. Router
`instructions` also publish as generated `tools` skills.

## Runtime design

The app does not instantiate tinybrowser at module scope. The first tool call
creates one shared `TinyBrowser` per isolate and caches the promise. Reusing one
instance keeps a single Wasm linear memory even when Executor runs calls
concurrently.

`executorFonts` supplies ten Noto Sans WOFF2 subsets: Latin, Latin Extended,
Greek, Cyrillic, and Vietnamese at weights 400 and 700. Latin Extended carries
the IPA Extensions block, so IPA transcription renders too. The app embeds the
font bytes as base64 text in `font-data.ts` because Executor accepts binary app
files only under `ui/public/`, and its bundler resolves `.wasm` imports but not
`.woff2` imports. Run `tools/embed-executor-fonts` to regenerate the data after
changing the pinned package version in the script.

The shared `TinyBrowser` receives the fonts as `fonts` when it is created, so
every call lays out text with the same metrics. `browse.snapshot` boxes and
`browse.act` coordinates match what `browse.screenshot` paints, whichever call
an isolate serves first. Decoding runs once per isolate.

Each call still has its own `ctx.fetch` and `ctx.signal`. The browser host is a
`TinyBrowser.layer` with `WasmModule.layerModules` over the imported core
modules, `Wasi.layer`, and a `Network` service that routes by owner: every
registered tab owner maps to an `HttpClient` from `makeFetchHttpClient` bound to
that call's `ctx.fetch`, and `makeNetwork` adds the Workers defaults, including
`stripCloudflareHeaders`. The host removes the map entry when the tab and
context are disposed. This keeps every network hop tied to the call that started
it without `AsyncLocalStorage` and without re-instantiating the engine. Bodies
are capped at 4 MiB.

The app uses the Effect entry, not `/promise`, because only the Effect entry
lets the host provide its own `Network`: the per-owner routing needs the
`FetchRequest.owner` that `NetworkService.exchange` receives.

`withSessionTab` hydrates a fresh `UserContext` and `BrowserTab`, applies the
session profile, imports `storageState` and tab state, and optionally reloads the
current entry. On exit it drains logs, exports storage and tab state, and persists
both in one synchronous transaction. Nothing awaits inside `ctx.sql.transaction`.
Same-session calls are last-write-wins, so use one session per concurrent worker
when that matters.

`withEphemeralTab` creates a fresh context and tab for one-shot calls, runs the
work, and disposes both in `finally`. It never reads or writes SQLite.

The schema keeps each cookie, storage entry, history entry, sessionStorage entry,
snapshot ref, log entry, and artifact in its own row. That way no normalized row
approaches Durable Object SQLite's 2 MB per-value limit.

## Source pointers

| Need | Source |
| --- | --- |
| Tool schemas and handlers | [apps/executor/index.ts](https://github.com/tinybrowser-dev/tinybrowser/blob/main/apps/executor/index.ts) |
| Context hydration, profiles, ephemeral tabs, logs, snapshots | [apps/executor/browser.ts](https://github.com/tinybrowser-dev/tinybrowser/blob/main/apps/executor/browser.ts) |
| Batch action runner and stale-ref contract | [apps/executor/act.ts](https://github.com/tinybrowser-dev/tinybrowser/blob/main/apps/executor/act.ts) |
| Accessibility snapshot formatting and ref resolution | [apps/executor/snapshot.ts](https://github.com/tinybrowser-dev/tinybrowser/blob/main/apps/executor/snapshot.ts) |
| Markdown and structured extraction | [apps/executor/content.ts](https://github.com/tinybrowser-dev/tinybrowser/blob/main/apps/executor/content.ts) |
| Screenshot image content output | [apps/executor/screenshot.ts](https://github.com/tinybrowser-dev/tinybrowser/blob/main/apps/executor/screenshot.ts) |
| Bundled fonts | [apps/executor/fonts.ts](https://github.com/tinybrowser-dev/tinybrowser/blob/main/apps/executor/fonts.ts) and [font-data.ts](https://github.com/tinybrowser-dev/tinybrowser/blob/main/apps/executor/font-data.ts) |
| SQLite persistence and transactions | [apps/executor/store.ts](https://github.com/tinybrowser-dev/tinybrowser/blob/main/apps/executor/store.ts) and [migrations](https://github.com/tinybrowser-dev/tinybrowser/blob/main/apps/executor/migrations) |
| Navigation option mapping and eval gating | [apps/executor/navigation.ts](https://github.com/tinybrowser-dev/tinybrowser/blob/main/apps/executor/navigation.ts) |
| Packaged agent skill | [apps/executor/skills/browser/SKILL.md](https://github.com/tinybrowser-dev/tinybrowser/blob/main/apps/executor/skills/browser/SKILL.md) |
| Wasm driver and WIT contract | [packages/wasm/README.md](https://github.com/tinybrowser-dev/tinybrowser/blob/main/packages/wasm/README.md) and [browser.wit](https://github.com/tinybrowser-dev/tinybrowser/blob/main/crates/wasm/wit/browser.wit) |
| Full project documentation | [tinybrowser.ericc.ch/#documentation](https://tinybrowser.ericc.ch/#documentation) |
