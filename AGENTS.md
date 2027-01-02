# Tinybrowser

We are building the smallest, lightest, and fastest browser for infrastructure: ultra-low resource usage, cheap to run at scale, and fast to snapshot and rehydrate without losing state.

- Follow the WHATWG specs. Start every change and every review from the spec. Follow the algorithm steps in order, and put the spec link in a comment where you write the code (`// https://...`).
- See how Chromium and Firefox do it, using online code search or raw GitHub links. Don't clone them. If the spec and a browser disagree, add a one-line note next to the spec link and follow the browser that matches the spec.
- No prose comments in code. The only comments allowed are `// SAFETY:` invariants and spec or RFC links, plus a one-line note next to a link. `tools/check` enforces this.
- Big changes and rewrites are welcome. If the code fights you, fix the design. Don't patch around it.
- Simple doesn't mean short. Handle every spec step and every error case, even if it takes more lines.
- Don't silence compiler or lint warnings. Fix the cause.
- Turn review findings into checks. When a review catches a mistake that can happen again, add a check that catches it in the same PR as the fix: a clippy setting, an Effect diagnostic, an oxlint or ast-grep rule (`tools/check lint`), or an E2E test. Every check fails CI.
- If a finding can't be checked by a tool (a design choice, a missing spec step), say so in the review. Don't flag the same kind of mistake twice by hand.
- To exempt code from a check, list it in that check's config file with a one-line reason. Never silence it inline.
- Don't write `unsafe` by hand unless you prove it is safe (a `// SAFETY:` note, `tools/check asan` in CI, `tools/check valgrind` locally) and no safe version is as simple, clear, or fast.
- Size matters, but never drop a feature to save bytes, and never pack the binary (nothing UPX-like).
- Don't work around bugs in upstream engines. Fix them in our fork or open a GitHub issue.
- No unit tests for helpers, parsers, or bookkeeping. Verify with E2E browser tests (`tests/browser`) and the conformance suites (WPT, Blink CDP, Playwright, Chromium extensions, test262). An in-crate test is allowed only for memory, process, or security behavior those suites cannot reach: the whole-engine tests LeakSanitizer runs, the OS sandbox, renderer isolation, profile files and locks, untrusted archives, and real sockets. `tools/check lint` (`rust-no-unit-tests`) enforces this; a new exemption needs a reason in that rule's `ignore-reasons`.
- A stack overflow or running out of memory ends the whole browser, and no lint can find them. Code that recurses over page input needs a depth limit. Add its deeply nested input to `tests/browser/nested_input.js`.
- Keep tests fast. `cargo test --workspace` tests our own code only. Never test spec conformance there. Run the smallest set of tests that answers your question. Ask before running a long test run or a full suite.
- A WPT test that runs past its time limit (`tools/wpt/timeouts.py`) has failed. Profile and fix the slow path. Never raise the limit, pass `--skip-timeout`, or skip a folder to hide it.
- `tools/check clippy` must pass before you commit.
- After a refactor, WPT results must match the results from before, exactly.
- Write your decisions in the commit message.
- One browser is one OS process. Each browsing context group and site of a user context runs on its own renderer thread. Never mix two customers in one process: the process and the sandbox around it (`src/sandbox.rs`) are the security boundary, and sites inside one browser are not walled off from each other.
- A panic ends one renderer or the whole browser. A renderer thread, its worker threads and the thread pools that renderers share call `rt::contain_panics_on_this_thread`: a panic there unwinds and ends that renderer, and its tab shows as crashed. On any other thread, or while the thread holds an `rt::SyncMutex` or writes an `rt::SyncRwLock`, the panic hook aborts the process, because shared browser state may be half updated. Use `rt::RendererMutex` for data that only one renderer and its workers can reach. A change that spans two locks must leave a harmless state if it stops in between. Cleanup a renderer needs after a panic goes in `Drop`. Only a pool that several renderers share may use `catch_unwind`, to hand the panic to the renderer that owns the work.
- A panic must be logged. The panic hook writes to the log file synchronously (`crates/logging/src/crash.rs`), because the async log queue is lost. Crash-path code must never panic.
- Build each feature as a transport-free core: typed messages in, typed messages out, no sockets, processes, or files (`crates/cdp` is the example). The CLI and `@tinybrowser/wasm` both use that core through the same options type and the same checks. If a surface can't support an option, it rejects it with an error that names the option and the surface.
- Design both public and internal APIs explicit, verbose, zero magic, no hidden behavior.

## Forks

- Never open a pull request to an upstream project. No exceptions. Our fixes to `servo/html5ever`, `servo/stylo`, and `linebender/vello` stay as commits in our `tinybrowser-dev/*` forks. `git log upstream/<branch>..HEAD` lists them.
- Keep fork changes small so pulling from upstream stays easy. No micro-optimizations and no big rewrites in forks. Every fork commit message gives a spec reason or a crash reason. Track unfixed engine bugs and missing features as GitHub issues.
- QuickJS and rquickjs are not forks anymore. They live in `third_party/rquickjs`, we own them, and we do not sync them with upstream. Change them like our own code, big rewrites included. Run `tools/check quickjs` after every change, and port an upstream fix by hand when we need it.
- When you sync a fork, upstream wins every conflict: take upstream's code and re-apply our patch on top, even if upstream rewrote code we had fixed.

## Where to look

- Forks and submodules: `third_party/README.md`.
- New worktree: run `tools/worktree-init` after `git worktree add`. Don't use `git submodule update --init --recursive`, because it downloads everything again.
- WPT runner and scores: `tools/wpt/README.md`. To find regressions, check CI runs with `gh run list --workflow=wpt.yml`.
- Priorities: `docs/internal/priorities.md`. Open bugs and missing features are GitHub issues.
