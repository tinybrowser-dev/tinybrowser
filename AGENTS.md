# Tinybrowser

We are building the smallest, lightest, and fastest embeddable browser.
Maximize web spec conformance per byte.

- WHATWG specs are ground truth. Start every implementation and review from the spec. Follow exact algorithm order and cite the spec URL (`// https://...` or `/// <https://...>`) at the implementation site.
- Heavily reference mature engines. Read Chromium or Firefox source code via online code search or raw GitHub URLs. Never clone the repositories. When the spec and a shipped browser disagree, state the disagreement in a 1-line comment attached to the spec URL and follow the browser that matches the spec algorithm.
- No prose comments. Only `// SAFETY:` invariants and spec or RFC URL citations (plus a 1-line spec disagreement or UA-defined constant note attached to the URL) are permitted in code; enforced by `tools/check`.
- Breaking changes, churn, and rewrites are always welcome. When code fights you, zoom out and fix the architectural design. Do not work or patch around it.
- Simplicity is not brevity. A naive short version that skips edge cases is simplistic, not simple. Write the obvious version, even when it takes more lines, and never drop a spec branch or an error path to keep a change small.
- No lint silencing. Fix the underlying design flaw instead of suppressing compiler or lint diagnostics.
- Handwritten `unsafe` is prohibited unless runtime safety is proven (`// SAFETY:` invariant, `tools/check asan` in CI and `tools/check valgrind` locally) and no safe alternative is as simple, clear, or fast.
- Let upstream bugs fail honestly. Never build tinybrowser workarounds for upstream engine bugs; track gaps as GitHub issues.
- Keep feedback loop fast. Cargo tests cover tinybrowser internals only (`cargo test --workspace`); never test web-platform spec conformance in cargo tests. Run the smallest slice that answers the question (single files or directories, never full suites). Never run long or whole-suite test runs without explicit approval.
- A WPT timeout is a failure. The harness budget (`tools/wpt/timeouts.py`) is the speed standard, so a test that cannot finish inside it is too slow and is a work item. Profile and fix the slow path; never raise a budget, pass `--skip-timeout`, or exclude a directory to hide a hang.
- Commit messages should also record decisions.
- Throwaway experiments belong in `/tmp/`.

## Upstream

- Never open a pull request to upstream for any reason. This is absolute: no upstream PR, no fork-to-upstream PR, no "small patch they would want". Fixes for `DioxusLabs/blitz`, `servo/html5ever`, `DelSkayn/rquickjs`, and `quickjs-ng/quickjs` stay commits on `tinybrowser-dev/*` forks (`git log upstream/<branch>..HEAD` is the live patch list).
- Keep fork changes small and self-contained so pulling from upstream stays straightforward. Do not chase micro-wins, compile or size tricks, or large fork rewrites. Every fork commit needs a spec or crash reason in its commit message. Track unfixed engine gaps and feature work as GitHub issues.
- On fork syncs, upstream wins conflicts: take upstream's shape and re-apply the fork patch on top of it, even where the fork had fixed the code upstream rewrites. The fork carries fixes upstream has not taken yet, not a competing design.

## Disk

- Build outputs live in mbx's managed target directory: `target` is a symlink
  into `/mnt/ssd/mbx/targets` (`flake.nix` puts mbx's cargo wrapper first).
  mbx keeps the store and the managed targets under an 80 GiB budget and
  collects the least recently used.
- Never point builds at `$HOME`, `/tmp`, or any path on the root filesystem:
  builds are tens of GB and home is not scratch space. Do not set
  `CARGO_TARGET_DIR` either; that turns managed targets off and puts the
  outputs back in a directory nothing collects.
- If `/mnt/ssd` is full, or any build says `No space left on device`, let mbx
  reclaim before anything else:

      mbx gc --dry-run   # preview
      mbx gc             # collect to the budget, and past it when the disk is low

  `cargo clean` only removes this checkout's target. A cold rebuild is cheaper
  than a full disk. Do not "fix" it by moving the target directory to home.

- Check `df -h /mnt/ssd` before a long build, test, or WPT run. Below ~10G
  free, run `mbx gc` first.
- Linked worktrees live on `/mnt/ssd` too: `~/.t3/worktrees` is a link to
  `/mnt/ssd/t3-worktrees`. Never create a worktree elsewhere on the root
  filesystem. `tools/worktree-init` refuses to run below 10 GiB free.
- A linked worktree stays a source checkout. Do not run `bun install`,
  `tools/playwright/upstream-setup.mjs`, or a local WPT suite there unless the
  task cannot be verified on CI; push and let GitHub Actions verify instead.

## Size and release

- Size is an important constraint, but never remove a feature to gain smaller size.
- No binary packing. No compressor, stub, or self-extractor step (nothing UPX-like).
- The toolchain is pinned nightly (`rust-toolchain.toml`) for `[profile.release] rustflags` and in-tree std. Release invariants live in `Cargo.toml` and `build.rs` with their size reason: `panic = "abort"`, `force-unwind-tables=no`, `[unstable] build-std`. If you change one, re-measure it. See `docs/adr/0005-abort-on-panic-without-unwind-tables.md`.
- Release never unwinds. Design for it: no cleanup may depend on `Drop` after a panic, never use `catch_unwind` on a production path, and a child process must not outlive its parent (`crates/browser/src/child/mod.rs` exits on channel EOF).
- A panic must leave a record. The panic hook writes synchronously to the log file before the abort (`crates/logging/src/crash.rs`); the async log queue is lost on abort. Keep crash-path code panic-free.

## Method

- Measure the ceiling before designing. Prove what a change can win (stub the code out, read `.text`, count call sites) before writing it.
- Data over code. Generated glue becomes tables plus shared funnels: monomorphize per IDL type, never per member.
- Parity gates every refactor. WPT before and after must match exactly: same pass, unexp, timeout, and crash counts. Any release-binary change gets a WPT smoke run with `--binary`.
- After fixing a bug that no type, check, or test covers, run the `harden-repo` skill so it cannot regress.
- Delete stale config when its reason expires. Workarounds are removed with the reason recorded in the commit, not left to rot.

## Types and boundaries

- APIs are explicit, public and private alike. No magic and no implicit
  behavior: a function does what its name and signature say, and every
  trigger, decision, or side effect is visible at the call site as a named
  type, enum variant, parameter, or return value. Never signal through a
  flag in shared state that another layer reads later. Verbose and long is
  fine; hidden is not.

- The browser is the trust boundary. It decides from state it owns. A
  renderer message is a claim to check, never an answer.
- Parse once into a type. Never stringify a typed value to parse it again, and
  a type with a parser deserializes through that parser at the wire.
- Design types so invalid states cannot exist: `Option<ContextName>` is the
  only "no name", never `""`.
- No `_ =>` on a closed enum. A missing answer is an error, not a default.
- A change that makes "one X" deletes every other X in the same change, fork
  included, and adds a guard to `tools/check` when a grep can see it.
- Prefer the upstream crate or spec table over a hand copy; when a copy stays,
  record the reason in the commit message or a GitHub issue.
- A test names the mutation that makes it fail, and the commit says it was
  checked.

## Pointers

- **Docs style**: Write all technical documentation for AI agents as well as humans in Google Technical Writing style (active voice, condition before action, sentence-case headings, pointer-first references to source files instead of restating them). Follow the four-tier hierarchy: CLI `--help` (`src/cli.rs`) covers only the CLI and links to `https://tinybrowser.ericc.ch/#documentation`; root `README.md` is the concise GitHub overview linking to the website; the website (`apps/website/src/pages/index.astro`) holds the main cheatsheet and links straight to canonical source files; package and app READMEs (`packages/*/README.md`, `apps/*/README.md`) are self-contained and include source pointers.
- **The gate**: `tools/check clippy` is what a local change must pass. It runs
  `tools/check lint` and then `tools/check build`. CI
  (`.github/workflows/ci.yml`) runs `lint` on every push and `build` when the
  changed paths reach the engine. `tools/check` uses `nix develop` when
  available and the installed toolchain otherwise, so the same script runs in
  CI.
- **Architecture decisions**: Read `docs/adr/` for hard-to-reverse architectural invariants (IPC boundary, realm-free DOM layer, Rust and JS state ownership, WebIDL codegen funnels, OS-thread dedicated workers, abort-on-panic release profile, one manager with process and embedded carriers).
- **Engine forks and submodules**: Read `third_party/README.md` for submodule maintenance, fork branches, and update workflows.
- **Linked worktrees**: Run `tools/worktree-init` after `git worktree add`. It shares submodule objects with the canonical checkout and leaves WPT to the harness's canonical-checkout fallback. See `third_party/README.md`. Do not initialize a linked worktree with a bare `git submodule update --init --recursive`, because it clones object stores and unused upstream test fixtures again.
- **WPT and conformance harness**: Read `tools/wpt/README.md` for test runners, scoring, and failure diffing. Check `.github/workflows/wpt.yml` runs (`gh run list --workflow=wpt.yml`) for regressions.
- **Priorities and gaps**: Read `docs/priorities.md` for ranked tiers. Open engine and feature gaps live in GitHub issues.
