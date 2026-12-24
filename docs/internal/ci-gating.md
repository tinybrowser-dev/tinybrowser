# CI gating and the merge queue

CI is split into two distinct layers:

1. **Fast CI (`.github/workflows/ci.yml`)** runs binary pass/fail checks on every pull request (including stacked PRs) and every push to `main`.
2. **Full WPT & Corpora (`.github/workflows/wpt.yml`)** is the single owner of `tinybrowser-wpt-results`, historical regression/flake gating, and issue tracking. It runs on pushes to `main` (path-filtered), on pull requests carrying the `full-wpt` label, on `merge_group`, and on `workflow_dispatch`.

## Fast CI (`.github/workflows/ci.yml`)

Triggers: `push` to `main`, `pull_request` (all branches), `merge_group`, and `workflow_dispatch`. Concurrency cancels in-progress runs on `pull_request` only so pushes to `main` always finish.

On `merge_group` and `workflow_dispatch` the change detector reports `engine=true` and `blitz=true`, so every check runs.

- Always runs: `js packages, executor & website` (version parity, CLI tests, wasm check + `tear` models, protocol-codegen, SDK/CLI packaging checks, executor tests, website check) and `lint (idl, comments, js, python, deps)`.
- When `engine=true`: `rust clippy & fmt`, `rust tests`, `cross-compile (wasm, android)`, `rust tests (asan & lsan, ...)` across `units`, `browser-1`, `browser-2`, and `playwright: build, bridge isolation and upstream suite`.
- When `blitz=true`: `third_party/blitz tests`.

All of these suites are expected to pass 100%, so any failing test fails its job directly without publishing to `tinybrowser-wpt-results`.

## Full WPT & Corpora (`.github/workflows/wpt.yml`)

Triggers: `push` to `main` (path-filtered, including `tools/cdp-tests`, `tools/extension-tests`, `third_party/blink-cdp`, and `third_party/chromium-extension-tests`), `pull_request` with the `full-wpt` label, `merge_group` (always), and `workflow_dispatch`. Concurrency cancels in-progress runs on `pull_request` only.

Two extra jobs reuse the `tinybrowser-wpt` artifact from `build-browser-wpt`:

- `wpt: blink cdp corpus` runs `tools/cdp-tests/run --all` and records the `cdp-corpus` suite (`suite-report-cdp-corpus`).
- `wpt: chromium extension corpus` runs `tools/extension-tests/run --all` and records the `extension-corpus` suite (`suite-report-extension-corpus`).

`wpt: score & publish` needs both corpus jobs plus the WPT chunks. It publishes each record into a scratch clone of `tinybrowser-wpt-results` (WPT at the root, corpora under `suites/`) and runs `check-gate --fail-on-regression --fail-on-flake --fail-on-infra` for `wpt`, `cdp-corpus`, and `extension-corpus`. On a push to `main` the job publishes the updated history and uploads its artifacts first, then fails if any suite regressed, flaked, or hit infrastructure failures. On `pull_request` and `merge_group` the same failure fails the job directly.

## Regression and flake issues (`.github/workflows/wpt-recheck.yml`)

Runs after completed `WPT` workflow runs on `main` pushes, downloads the `wpt-regressions` artifact, clones `tinybrowser-wpt-results`, and calls `regression-issue` with `--suites-dir results-history/suites` so the `wpt-regression` and `wpt-flaky` issues track WPT alongside `cdp-corpus` and `extension-corpus`.

## Configuring an optional merge queue ruleset

`tools/ci/configure-ruleset.sh` idempotently creates or updates the `main-merge-queue` ruleset on `main` using `gh` (requires admin rights).

    ./tools/ci/configure-ruleset.sh --dry-run
    ./tools/ci/configure-ruleset.sh --repo tinybrowser-dev/tinybrowser

`--dry-run` prints the exact JSON payload without calling the API. The repository defaults to `$GH_REPO`, else the `origin` remote.

The required check names are the workflows' job display names. Renaming a job breaks its required check until the list in `tools/ci/configure-ruleset.sh` is updated in the same change.
