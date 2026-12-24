# WPT harness

`tools/wpt/cli.py` is the whole harness. `python3 tools/wpt/cli.py --help`
lists its subcommands: `run in-process`, `run webdriver`, `run test262`,
`score`, `merge`, `timings`, and the rest.

It needs a dev-shell Python, so call it through `nix develop --command`. Every
run builds the wpt-profile binary with cargo. Use `--binary PATH` to run a
prebuilt binary as-is.

```sh
nix develop --command python3 tools/wpt/cli.py run in-process dom/nodes --jobs 8
nix develop --command python3 tools/wpt/cli.py run webdriver dom/events/ --exclude=worker
nix develop --command python3 tools/wpt/cli.py run webdriver --score dom/nodes/ -- --processes 4
nix develop --command python3 tools/wpt/cli.py run test262 test/language --jobs 12
```

Put paths and our flags first. A literal `--` starts upstream flags.
`--exclude=worker` also skips Worker variants. Prove the selection with
`... selftest`.

## Worktrees and pins

A linked worktree may leave `third_party/wpt` uninitialized. The harness then
falls back to the canonical checkout, the first `git worktree list` entry.
`check_pin` still compares that checkout's HEAD with the worktree's gitlink. Use
`--wpt-root` to select a different pin. Use `--allow-pin-mismatch` only when you
know the difference is harmless.

## Tight loop

`--score` prints per-directory buckets. `--save-report` keeps the wptreport.
`rerun` feeds attention-tests back, and excludes TIMEOUTs unless you pass
`--include-timeout`. `--dry-run` lists the selection. `profile` ranks tests by
wall time with `--report`, or runs a path and prints the browser's navigation
and request timeline.

## Test262 lane

`run test262` is the native ECMAScript lane. `tools/wpt-fast` runs each `.js`
file in a fresh QuickJS context with the test262 harness. The lane uses no HTML,
`testharness.js`, wptserve, or WebDriver. The suite is read-only. Strict
variants are a `"use strict";` prefix added in memory. The lane emits a
wptreport with `--report FILE`. `--baseline FILE` diffs the next run against
that report and exits 1 on a regression. The report has no WPT metadata, so
`cli.py` reads every failure in it as unexpected. It is a native baseline, not
a replacement for the full score. Module tests load through QuickJS's module
loader. Import attributes (JSON and text) and `$262.agent` are not implemented
yet. On this machine the 53,640 test262 files take ~27 s wall across 12 jobs
(~2m25s CPU), versus 20,587 s under WebDriver.

## In-process lane

`run in-process` is the testharness, crashtest, and reftest lane. Each file
runs through the real `crates/browser` in the harness process, with an embedded
renderer carrier and no WebDriver or renderer child. Navigation goes through
the browser's fetch pipeline, so cookies, CSP, SRI, ORB, redirects, history,
popups, storage events, and BroadcastChannel are the shipped implementations.
`tools/wpt-harness/src/services.rs` only answers transport requests from the
checkout.

Requests are served from the checkout. The only replaced resource is
`/resources/testharnessreport.js`, a small reporter that sends the result to the
harness once, so a test that then navigates away does not lose it. It also
drops a repeated remote result. A child frame's messages can reach the parent
both live and through testharness's `getmessages` replay, and a second result
would break its pending count. An injected manual clock
(`tools/wpt-harness/src/engine.rs`) jumps over timer waits, so a hung file costs
its harness budget instead of a browser round trip. Budgets match the WebDriver
lane's: 5 s, or 7 s for `<meta name=timeout content=long>`. Both lanes read the
policy in `tools/wpt/timeouts.py`, and `cli.py` passes it to the runner as
`--normal-budget` and `--long-budget`.

Two request kinds are not files. A `.py` path is a wptserve handler, and an
absent path is a 404. `cli.py run in-process` starts the real wptserve on a
loopback port (`tools/wpt/sidecar.py`). The transport forwards both kinds to it,
so the handler runs with its request object, templates, and stash. The
sidecar also installs the rewrites from
`third_party/wpt/tools/serve/serve.py`. That is where an alias such as
`/resources/WebIDLParser.js` -> `/resources/webidl2/lib/webidl2.js` exists, since
the file itself is not in the checkout. The sidecar binds an ephemeral port,
prints it on stdout, and exits when the harness closes its stdin. Without the
sidecar a handler is a network error.

The selection comes from the checkout's `MANIFEST.json`, the same manifest the
WebDriver lane uses. So "a test" means what upstream says it means: testharness,
crashtest, and reftest items, with the URL and `timeout` the manifest records.
Multi-global tests run through wptserve's `.any.html` and `.window.html`
wrappers, rendered from the source's `// META:` lines. Testdriver items belong
to the WebDriver lane because `testdriver.js` needs a session, so this lane
always excludes them. `cli.py run webdriver --exclude-in-process` runs exactly
the complement: the testdriver files plus the generated wrappers this lane
cannot render (service worker, shared worker, module, shadow realm).

`--total-chunks N --this-chunk K` splits by a hash of the test's source path.
That keeps every variant of one source together and spreads the work evenly.
CI uses `--shards N --shard FIRST-LAST` instead: the same selection is split
by measured duration into N path sets, and one job runs several sets at once
(see "CI shards" below).

## Reftests in-process

A reftest mounts the test, fires the harness's `TestRendered` event after load,
waits for `reftest-wait` to clear, and renders at 800x600. It then mounts each
reference the manifest lists and compares raw RGBA buffers (`==` and `!=`, with
the manifest's `fuzzy` bounds). PNG encoding and decoding would be pure overhead
when both sides render here. This matches the WebDriver lane's reftest executor
on the same build. A 600-test random sample agreed on 599, and the one difference
was an APNG animation test that the WebDriver lane times out and this lane
fails.

## Origins and subresources

The origin comes from the test's filename flags, as wptrunner's
`server_protocol` reads them. `.https.` and `.serviceworker.` tests mount at
`https://web-platform.test:8443`, and `.h2.` tests mount at port 9000, so
secure-context tests see the context they were written for. A `.sub.` document
(main page or subresource) expands with the same template language and HTML
escaping wptserve uses. `{{ports[...]}}` follows wptrunner's port table.

Against the WebDriver lane on the same build, a 2,195-test random sample agreed
on 94.9% of verdicts and passed 1,148 versus 1,150 tests. Most disagreements were
one lane timing out where the other finished, plus files that need a real
browser session (popups, service workers). Those files are the WebDriver lane's
half of the split.

## Aborts and journals

The lane has no result cache, so every run executes the selection. It is fast
because the engine is in-process and the clock is paused, not because an earlier
verdict is reused. The runner journals every file, which keeps one file in
flight, so `--jobs` is accepted but ignored. The same 420-test slice is ~38 s
journalled versus ~11 s at 12 jobs without a journal. CI pays that cost so an
abort costs one verdict instead of every in-flight sibling. A truncated file is
never mistaken for a verdict. testharness reports `interrupted` when the engine
cuts a script short. The runner gives each file one drain with its whole budget
instead of a short slice.

A file can end the process instead of returning a verdict. Layout can recurse
until the stack overflows, a `QuickJS` assertion aborts, and a page can spin in
a drain that never yields. The harness writes a journal line before each file
and another with its verdict (`--journal PATH`). So `cli.py run in-process` runs
it again after such an abort. It reports the finished files from the journal and
runs only the rest. A file that was in flight becomes an ERROR, or a TIMEOUT
when the watchdog cut a file that stopped returning. A journalled attempt runs
one file at a time, so the in-flight set is exactly the file that died and no
sibling pays for it. Each attempt must finish at least one more file, so a
harness that dies before its first verdict fails the run instead of looping. The
in-process watchdog allows every file its budget plus 30 s before it ends the
attempt. That is far above the slowest real file and below a stack overflow on
the deepest page.

One process does not run a whole chunk. The engine keeps ~5 MB per file alive
(glibc arena fragmentation). `cli.py` therefore splits the selection into
windows of 600 files and starts a fresh harness process for each. The journal
carries the verdicts across windows, so a window boundary re-runs nothing and
loses nothing. The window is a memory bound, not a result cache. Every file
still runs exactly once per invocation. A sharded run keeps the same window
because each of its harness processes journals, and a journal keeps one file in
flight whatever `--jobs` says.

Known gap: an async listener that leaves a host object borrowed makes rquickjs
panic with `AlreadyBorrowed` in `Class::borrow_mut`. rquickjs converts that
panic into a script exception, so the run still finishes and writes its report.
It is an engine re-entrancy bug to fix, not a harness one.

## CI shards

CI has a fixed runner budget, so each job keeps all of its CPUs busy instead
of owning one chunk. `--shards N` splits a lane's selection into N path sets
of similar modelled wall time; `--shard FIRST-LAST` runs the named ones. A job
owns twelve shards and hands them to a pool of three harness processes, each with
its own journal and report; a process takes the next shard when it finishes, so
a shard that runs long costs one tail rather than the job's wall time. The cli
then merges the job's reports with `wpt-report merge`. The WebDriver lane runs
one shard per job by writing an `--include-file` for wptrunner, which already
work-steals inside `--processes`.

Three processes is the measured budget of a four-vCPU runner. A pinned-CPU
slice of 73 files capped 7 of them at four processes against 5 alone, and summed
per-test time rose 26% (69.9 s against 55.4 s); three processes capped 5, the
same as one, and cost 5% (58.4 s). The fourth CPU stays with the wptserve
sidecar, so a file never runs beside the server on a core it needs. Twelve
shards per job gives every process four rounds and leaves a slow shard a small
tail.

The weights come from `tools/wpt/timing.json.gz`, a checked-in table built from
one scored run by `cli.py timings --in-process REPORT... --webdriver REPORT...`.
A path's weight is the sum of its query variants, because a path selects
every variant of its file (the harness matches paths without the query); an
`/encoding` decoder file with eighteen variants costs whichever shard runs it
for all eighteen, and taking only the largest variant made one shard 12x its
modelled weight. Paths over 100 ms are listed; everything else gets the lane's
average fast path. A test missing from the table (a new WPT directory, a bumped
pin) therefore still has a weight and is still run: weights decide balance
only, never membership. Use the `wpt-report-*` artifacts for the command;
`wpt-merged`'s `merged.json` has no lane labels.

The split is a tree cut: a directory heavier than the target share becomes its
children plus the tests that sit directly in it. The leaves are packed
longest-first into the lightest shard. A shard is therefore a list of directory
prefixes and exact test URLs. Every job computes the plan from its own listing
(`wpt-harness --list` or `wptrunner --list-tests-json`), so all jobs agree, and
`run in-process` re-lists each shard before running it and refuses to start
when the plan and the checkout disagree.

## Serving files

The host serves files the way wptserve does. The content-type table comes from
`wptserve.constants`, which `cli.py` hands over. Headers follow wptserve's
`load_headers` order: `__dir__` then the file, with `.sub.headers` before
`.headers`, and templates expanded. The host renders `.any.html` and
`.window.html` documents from their sources. `document.cookie` goes through the
browser's own jar (`crates/cookies`). A document mounted from disk stores the
`Set-Cookie` fields of its `.headers` file the way a fetched navigation does.
The query-param `pipe` pipeline implements `header(Name, Value)`, `sub`, and
`trickle(...)`: the response body streams in the authored delays and byte
segments, with each file's cumulative delay capped at the default file timeout
(`tools/wpt/timeouts.py`) so a trickle cannot outrun the harness budget. A `.py` path is forwarded to a real wptserve
process (`tools/wpt/sidecar.py`). `domains[...]` accepts the configured Unicode
subdomain spellings and expands them to their IDNA form, as `wptserve` does.
Popups open as tabs of the hosted browser. `testdriver.js` files belong to the
WebDriver lane.

## Fetch core

**The lane runs the real browser.** The host starts a `Browser` in this process
and gives it an in-memory `net::Transport` that maps `web-platform.test`,
`www1.web-platform.test`, `:8443`, and the other wptserve hosts to the checkout.
Everything above that transport is the shipped code: response tainting, CORS and
preflight, the no-CORS request guards, redirect policy, `Sec-Fetch-*`, referrer
selection, cookies, the HTTP cache, and Opaque Response Blocking. A file that
asserts a cross-origin `fetch` fails with `TypeError`, or that a `no-cors`
response is `opaque`, therefore measures the same policy the native browser
does. Those files belong in the parity numbers.

## Results and scoring

A conformance change is a failure-list diff. `failures` prints the canonical
list of a `--score` log. `baseline` runs both sides in a detached worktree and
exits 1 on new failures. `--skip-timeout` is for metadata-expected TIMEOUTs in
dev only, and `score` and `overnight` refuse it. `overnight` needs explicit
approval. Timeout policy (DEFAULT, LONG, and EXTRA seconds) lives in
`tools/wpt/timeouts.py`.

`merge --summary-out run.json` writes the compact record of a CI run: totals,
per-area counters, per-subtest outcome tallies, and the failure list with the
diagnostic message dropped. It comes from the same classifier as the printed
table, so the two cannot disagree. The 335 MB merged wptreport is a debug
artifact. The record is the hand-off. `tools/wpt/verdict-cases.json` pins the
verdict rule of `tools/wpt-report` and how `regression_issue.py` sorts a retried
failure, and `cli.py selftest` runs both.

**A subtest that did not run is a failure.** `NOTRUN` and `PRECONDITION_FAILED`
count as not passing in the verdict, the failure list, and the "fail" colour of
the published chart, the way wpt.fyi scores them. Chrome runs those subtests, so
hiding them would raise the score without fixing anything. Only `SKIP` stays out
of the count. The record keeps a counter per status, and a status or counter
`tools/wpt-report` does not know is an error.

`corpus --revision REV --out corpus.json.gz` writes Chrome's per-test subtest
totals from wpt.fyi. `merge --corpus corpus.json.gz` fills the gap between those
totals and what the run reported with `subtest_unreported`. The denominator then
comes from the pinned revision's corpus, and a test that never reports counts as
not passing. Without the map the denominator is only what reported. The CI score
job fetches the map and warns instead of failing when wpt.fyi is unavailable.

`publish --record run.json --data DIR` adds the run to `history.jsonl.gz`, which
keeps the last ten scored runs: commit, date, the files the run measured, and
its failures. `regressions.json` is the difference against that window. A failure
is flaky, not a regression, when the window shows the test flipping: a retry
disagreed, or the test failed the same way, and passed, more than once in turn. A
test that failed, was fixed, and has passed in every run since is a regression
when it fails again, however recent the fix is. A failure in a
file no run of the window measured is newly measured, not a regression. A
different WPT revision starts a fresh window, and publish says the diff is
incomparable instead of reporting phantom fixes. The history lists failures, so
a subtest it does not name passed or did not exist. Its first failure is a
regression when fewer subtests of the file pass than in the last run that
measured it, and newly measured otherwise. `latest.json` is the record
without its failure and infrastructure lists, `index.json` is the history chart,
and `failures.jsonl.gz` holds the failure list because a full run has ~100k rows
and a JSON member that size would make every commit huge. Publish also gives
every index point at the current WPT revision the same corpus denominator. An
older point then cannot show a fall that only changed the denominator.
`regression-state` merges each run's verified regressions into
`regressions-issue.json`, the open set the `wpt-regression` issue renders, so the
carried state is a file in the results repo instead of a hidden issue body line.
A missing file means no carried records, and the command says so before it
starts from an empty set.

## CI workflows

Four workflows split fast feedback, conformance, and platform checks:

- `.github/workflows/ci.yml` runs on every push to `main` and every pull
  request: `tools/check lint` and JS packages always run; when changed paths
  reach the engine (listed in the `changes` job), it also runs `tools/check build`,
  `cargo test --workspace`, wasm and Android cross-checks, ASan/LSan, and
  Playwright. `third_party/blitz tests` runs when the Blitz submodule,
  `Cargo.lock`, or CI config changes.
- `.github/workflows/sandbox.yml` runs macOS and Windows clippy plus
  `child::sandbox` tests on platform-sensitive path changes and nightly.
- `.github/workflows/wpt.yml` runs the full WPT suite on pushes to `main` that
  touch engine or WPT paths, on pull requests carrying the `full-wpt` label
  (create it once with `gh label create full-wpt` if missing), and on
  `workflow_dispatch`. On pull requests and manual dispatches, the job summary
  holds the regression summary against the published history without pushing
  (pull requests from forks get a read-only token and no secrets).

On pushes to `main`, `wpt.yml` publishes the record to
`tinybrowser-dev/tinybrowser-wpt-results`. The plan job downloads that repo's
`history.jsonl.gz` once and every harness and WebDriver chunk reuses it. A chunk
retries only a file whose result is new against the runs of the same WPT
revision in that history; a status already seen is not retried, and a file no
history run measured is. With no usable history the chunk logs that and retries
nothing. Each selected file is retried up to three more times in a fresh
harness process; identical outcomes keep the failure, and different outcomes
become `FLAKY` rather than a regression. A file that hits the fixed
infrastructure list (`renderer unavailable: ...` including the renderer budget,
a dead harness process, and `navigation failed: Failed` inside a chunk that also
reported one of those) is `INFRA`: the harness restarts with a fresh engine and
runs the file once. A file past its own wall-clock budget
(`harness budget elapsed`) or cut by the watchdog is a `TIMEOUT`, a real result
that goes through the normal retry, expectation, and history path. INFRA is
never a regression and never a fix. A chunk with more than `WPT_MAX_INFRA` (25)
INFRA results fails its job with the count and three example files per cause.
`wpt: score & publish` uploads the regression report on every run, pull
requests included, as the `wpt-regressions-report` artifact: `report.txt` (the
same text as the run summary) and `regressions.json` (the diff against the
published history). Read it with
`gh run download <run id> -n wpt-regressions-report`. On `main` pushes it also
uploads the published `regressions.json` as the `wpt-regressions` artifact,
which `wpt-recheck.yml` reads.

`.github/workflows/wpt-recheck.yml` runs after every `main` WPT run, cancelled
ones included, and maintains exactly one issue labelled `wpt-regression`,
editing its body in place. The body lists the open verified regressions from
`regressions-issue.json`, then a harness-health table grouping INFRA results by
CI chunk and cause. The issue closes when the list is empty; a later run opens a
new one. The `wpt-flaky` issue is a rendered view of the published history: one
row per file, ranked by how many runs in the window saw it change, with the
first and last run and the last failure. It keeps no state, so a row disappears
when the file leaves the window; it closes when no flaky file remains. Both
bodies are capped by their rendered size: the top rows are listed and an
overflow line counts the rest and links `regressions.json` or
`regressions-issue.json` in the results repo (also the `wpt-regressions`
artifact). No issue body carries a hidden data line. A newer push to `main`
cancels the run still in progress, so a burst of merges costs one run.

`workflow_dispatch` on any branch runs every suite like a push to `main` and
prints the diff against the published `main` baseline in the job summary.

## Train runs

To land several pull requests at once, merge them onto an integration branch
and dispatch CI on that branch:

```sh
gh workflow run wpt.yml --ref integration-wave
```

Read the regression diff in the run summary. Bisect only when the diff shows a
regression, then fast-forward `main` onto the integration branch. One dispatch
costs one full run instead of one per pull request, and the diff is against the
last scored `main` commit.

## Timeouts

A test file whose own timers outlast `DEFAULT_TIMEOUT` cannot be sped up from
the engine. `referrer-policy/css-integration/svg/` sleeps 800 ms per subtest
(nine serially) before it checks anything. `SLOW_TEST_PREFIXES` in
`tinybrowser_wpt.py` gives those directories `SLOW_TEST_TIMEOUT`, still below
testharness.js's 10 s clock so the runner kill lands first. That list is only
for waits written into test code, never for a slow engine path. An entry whose
reason expired falls back to the default budget and its files fail visibly. A
file that outruns its whole budget is `TIMEOUT` with `harness budget elapsed`,
never `INFRA`: it stays measured, retried, and compared across history, so a
slow engine path cannot hide in the harness-health table.

wdspec files have no in-page clock, so `SLOW_WDSPEC_PREFIXES` gives the two
`perform_actions/pointer_mouse_drag.py` files (BiDi and classic)
`SLOW_WDSPEC_TIMEOUT`, because they author 9.5 s and 10 s of `duration` sleeps
across 21 subtests that the engine must now honour in wall-clock time. They
follow the same rule as `SLOW_TEST_PREFIXES`: test-authored waits only, never a
slow engine path. Drop an entry when the file fits the long budget again.

## Enabled and blocked suites

Enabled: testharness (multi-window, same-site frames), crashtest, reftest
(screenshot compare, 800x600), test262 (generated wrappers), wdspec (WebDriver
Classic and BiDi over `run webdriver`), HTTPS (`--ssl-type=openssl`, with WSS
unrun), and testdriver (click, keys, cookies, and rect). aamtest is a red
foundation.

Testharness files run over WebDriver Classic. A file that loads
`testdriver.js?feature=bidi` (or `feature=extensions`, or lives under
`web-extensions/`) runs over a BiDi session instead, so its `test_driver.bidi`
calls reach the browser. This copies Chrome's wptrunner rule
(`browsers/chrome.py`): `TinyBrowser.settings` reports the choice per test, and
wptrunner relaunches the browser when it changes.

Blocked on engine, not harness: XPath (no `document.evaluate`), PDF printing (no
backend), per-tab focus and visibility, the BiDi emulation overrides, user
activation bless (~340), and Web Bluetooth (~350). print-reftest is unregistered.

## Conventions

Metadata lives in `tools/wpt/metadata`. An expected FAIL is allowed only for an
understood gap, names the reason, and is deleted as soon as the test passes. An
entry that suppresses a test the engine can pass is a bug, not a baseline.
wdspec has no metadata entries today, so the score counts every classic and BiDi
failure instead of hiding it. The Playwright gate
(`tools/playwright/pw-expectations.json`) is strict in the other direction.
`upstream-run.mjs` exits non-zero on a regression or on an unexpected pass, so
an entry that is no longer needed fails the gate instead of staying. Cargo tests
cover internals only.
