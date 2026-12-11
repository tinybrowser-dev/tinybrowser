# Chromium extension API corpus

Runs Chromium's vendored extension API tests against a tinybrowser
daemon. Each case installs the vendored extension, opens its
`extension_url`, and waits for a `chrome.test` result.

    ./tools/extension-tests/run 'api/favicon/favicon_apitest.cc::FaviconApiTest.Permission'
    ./tools/extension-tests/run --all

Cases come from `RunExtensionTest` calls in the vendored `*apitest*.cc`
files. A case runs only when the body is a plain `RunExtensionTest` call,
the extension is manifest version 3, no background service worker is
needed, the `extension_url` exists, and the page uses only the exposed
`chrome.*` namespaces. Everything else is classified without running.

Each case gets a Node worker, a fresh profile and daemon, and a local
static server for `testServer.port`. Per-case `--timeout` (default
15000ms) and `--jobs` are supported. Results: PASS, FAIL, TIMEOUT, CRASH,
MANIFEST_V2, NO_BACKGROUND, HARNESS_UNSUPPORTED, MISSING_API,
HARNESS_FAILURE. Written to target/extension-test-results.json.

The runner requires `--extension-test-api`, which the daemon exposes as
`chrome.test`. Results and messages arrive as `Tinybrowser.testResult`,
`testMessage`, `testScriptResult`, `testLog`, `testStarted`, and
`testFinished` events.

Snapshot in third_party/chromium-extension-tests: change `REVISION`, run
`./tools/extension-tests/update`. Never edit vendored tests.
