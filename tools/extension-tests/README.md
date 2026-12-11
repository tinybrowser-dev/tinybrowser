# Chromium extension API corpus

Runs Chromium's vendored extension API tests against a tinybrowser
daemon. Each case installs the vendored extension, opens its
`extension_url`, and waits for a `chrome.test` result.

    ./tools/extension-tests/run 'api/favicon/favicon_apitest.cc::FaviconApiTest.Permission'
    ./tools/extension-tests/run --all

Cases come from `RunExtensionTest` calls in the vendored `*apitest*.cc`
files. The C++ body may use the setup shapes the harness honours:
`StartEmbeddedTestServer()`, `host_resolver()->AddRule(host, address)`
(translated to daemon `--resolve`), `ResultCatcher` declarations, and
`SetCustomArg`. A case runs when the body is otherwise a plain
`RunExtensionTest` call, the extension is manifest version 3, no
background service worker is needed, the `extension_url` exists, and the
page calls `chrome.test.runTests` or notifies a result.

Everything else is classified without running. The classifier prints
the top 30 C++ statements that caused `HARNESS_UNSUPPORTED`, so the next
setup helper to support is visible from the output. `MISSING_API` is
decided at runtime from the failure the extension reports (an undefined
`chrome.*` namespace, an undefined API member, or a missing function),
not from a static scan of its scripts.

Each case gets a Node worker, a fresh profile and daemon, and a local
static server for `testServer.port`. Per-case `--timeout` (default
15000ms) and `--jobs` are supported. Results: PASS, FAIL, TIMEOUT, CRASH,
MANIFEST_V2, NO_BACKGROUND, HARNESS_UNSUPPORTED, MISSING_API,
HARNESS_FAILURE. Written to target/extension-test-results.json.

The runner requires `--extension-test-api`, which the daemon exposes as
`chrome.test`. The worker drives each daemon over a WebDriver BiDi
WebSocket session (`session.new`, `session.subscribe`,
`webExtension.install`, `browsingContext.create`,
`browsingContext.navigate`, `session.end`) and subscribes to the
`tinybrowser:extensionTest` module:

- `tinybrowser:extensionTest.configure`
- `tinybrowser:extensionTest.replyMessage`
- `tinybrowser:extensionTest.sendMessage`
- `tinybrowser:extensionTest.result`
- `tinybrowser:extensionTest.message`
- `tinybrowser:extensionTest.scriptResult`
- `tinybrowser:extensionTest.log`
- `tinybrowser:extensionTest.started`
- `tinybrowser:extensionTest.finished`

Snapshot in third_party/chromium-extension-tests: change `REVISION`, run
`./tools/extension-tests/update`. Never edit vendored tests.
