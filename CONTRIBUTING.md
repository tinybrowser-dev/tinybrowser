# Contributing to tinybrowser

Thanks for your interest in `tinybrowser`.

## Guiding principles

- **Specs are ground truth.** Start from the WHATWG or W3C spec. Follow the exact algorithm order, and cite the spec URL (`// https://...`) at the implementation site.
- **No prose comments in source code.** Rust, JS, and Python code allows only `// SAFETY:` invariants and spec or RFC URL citations. `tools/check` enforces this.
- **Keep the binary small and fast.** Avoid heavy dependencies. Never add a workaround for an upstream engine bug.

Read [AGENTS.md](AGENTS.md) for the full set of engineering invariants.

## Development setup

1. Initialize the required submodules:
   ```sh
   git submodule update --init --depth 1 third_party/html5ever third_party/stylo third_party/vello
   ```
2. Use the pinned nightly toolchain in [rust-toolchain.toml](rust-toolchain.toml), or enter the Nix shell with `nix develop`.
3. Before you open a pull request, run the workspace gate:
   ```sh
   tools/check clippy
   cargo test --workspace
   ```
4. Before you change CDP or Playwright behavior, run the Playwright compatibility gate:
   ```sh
   tools/playwright/run internal-bridge.spec.js
   node tools/playwright/upstream-setup.mjs
   node tools/playwright/upstream-run.mjs
   ```

## Engine forks

Fixes for `third_party/html5ever`, `third_party/stylo` and `third_party/vello`
live on the `tinybrowser-dev/*` forks. [third_party/README.md](third_party/README.md)
documents the fork branches and update workflow.

QuickJS and rquickjs are our own code in `third_party/rquickjs`. Change them in
place and run `tools/check quickjs`.
