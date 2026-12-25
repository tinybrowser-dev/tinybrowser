# CI gating

## PR workflow

1. Work on a branch, push, and watch **Fast CI** (`.github/workflows/ci.yml`) on GitHub. Iterate until it is green.
2. When the PR is ready to merge, run **Full WPT & Corpora** (`.github/workflows/wpt.yml`) by adding the `full-wpt` label.
3. Zero regressions, flakes, or infra failures are allowed across WPT, Blink CDP, and Chromium extensions. If anything fails, fix it and rerun.
4. Once both workflows are green, merge.

## Workflows

- **Fast CI (`.github/workflows/ci.yml`)**: Runs on every PR and push to `main`. Covers JS/TS packages, lints/comments/deny, clippy/fmt, Rust tests, wasm/android cross-checks, ASan/LSan, and Playwright. Every check is binary pass/fail.
- **Full WPT & Corpora (`.github/workflows/wpt.yml`)**: Runs on `main` pushes, PRs labeled `full-wpt`, `merge_group`, and `workflow_dispatch`. Runs WPT, Blink CDP (`tools/cdp-tests/run --all`), and Chromium extensions (`tools/extension-tests/run --all`), then gates against `tinybrowser-wpt-results`.
- **Regression issues (`.github/workflows/wpt-recheck.yml`)**: Runs after `main` WPT runs to update `wpt-regression` and `wpt-flaky` issues.

## Merge queue ruleset

`tools/ci/configure-ruleset.sh` creates or updates the `main-merge-queue` ruleset on `main` (pass `--dry-run` to inspect). Keep its required check names in sync when renaming workflow jobs.
