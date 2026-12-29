# Documentation

Concise guides for embedding and automating tinybrowser. Each guide covers the
mental model, key invariants, and minimal usage, then points to source code as
the canonical reference.

## Guides

- [Installation](installation.md) — WebAssembly/SDK packages, native binary, platforms, environment overrides, building from source
- [WebAssembly](wasm.md) — Embedding `@tinybrowser/wasm` in Node, Bun, Cloudflare Workers, and browsers
- [Snapshots & State](snapshots.md) — Linear-memory snapshots for serverless/cloning, plus portable `storageState` and `tabState`
- [Automation & SDK](automation.md) — Native daemon, Playwright/Selenium over CDP & WebDriver (Classic + BiDi), Wasm protocol servers, and `@tinybrowser/sdk`
- [Extensions](extensions.md) — Manifest V3 extensions on native CLI and WebAssembly, explicit permission grants

## Source map

| Need | Source |
| --- | --- |
| Exact WIT contract: types, resources, host imports | [`crates/wasm/wit/browser.wit`](../crates/wasm/wit/browser.wit) |
| Wasm driver: `waitUntil`, pump budgets, snapshots, Effect services | [`packages/wasm/src/driver.ts`](../packages/wasm/src/driver.ts) |
| Public TypeScript types and raw WIT bindings | [`packages/wasm/src/types.ts`](../packages/wasm/src/types.ts) |
| Promise wrapper and Node `serveCdp` / `serveWebDriver` | [`packages/wasm/src/promise/index.ts`](../packages/wasm/src/promise/index.ts), [`packages/wasm/src/promise/node.ts`](../packages/wasm/src/promise/node.ts) |
| `HttpClient` transport, hop proxy, WebSocket relay | [`packages/wasm/src/network.ts`](../packages/wasm/src/network.ts), [`packages/wasm/src/web-socket-relay.ts`](../packages/wasm/src/web-socket-relay.ts) |
| Wasm module loading and in-memory `FileSystem` | [`packages/wasm/src/wasm-module.ts`](../packages/wasm/src/wasm-module.ts), [`packages/wasm/src/memory-file-system.ts`](../packages/wasm/src/memory-file-system.ts) |
| Snapshot save and multi-clone restore example | [`packages/wasm/examples/snapshot-demo.ts`](../packages/wasm/examples/snapshot-demo.ts) |
| Every CLI subcommand, flag, and error | [`src/cli.rs`](../src/cli.rs) (or `tinybrowser --help`) |
| npm CLI launcher, target mapping, SHA-256 fallback, cache | [`packages/cli/bin/tinybrowser.mjs`](../packages/cli/bin/tinybrowser.mjs), [`packages/cli/bin/lib.mjs`](../packages/cli/bin/lib.mjs) |
| Generated typed CDP & WebDriver BiDi clients | [`packages/sdk/src/`](../packages/sdk/src/), [`tools/protocol-codegen/`](../tools/protocol-codegen/) |
| Reference Workers + SQLite app | [`apps/executor/README.md`](../apps/executor/README.md), [`apps/executor/index.ts`](../apps/executor/index.ts) |
| Live Web Platform Tests coverage and failures | <https://tinybrowser.ericc.ch/wpt> |

Contributor docs live in [`docs/internal/`](internal/) and [`CONTRIBUTING.md`](../CONTRIBUTING.md).
