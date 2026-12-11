# Chromium extension API tests

This directory is a vendored snapshot of Chromium's extension API test
corpus. It is test input and is not included in the tinybrowser binary.

- Revision: see `REVISION`
- Upstream: <https://chromium.googlesource.com/chromium/src/>
- `api_test/` comes from
  `https://chromium.googlesource.com/chromium/src/+archive/$REVISION/chrome/test/data/extensions/api_test.tar.gz`
- `apitest/api/` holds the `*apitest*.cc` files from
  `https://chromium.googlesource.com/chromium/src/+archive/$REVISION/chrome/browser/extensions/api.tar.gz`
- `apitest/top/` holds the top-level `*apitest*.cc` files from
  `https://chromium.googlesource.com/chromium/src/+archive/$REVISION/chrome/browser/extensions.tar.gz`
- `LICENSE` is Chromium's license at the same revision
- Update: set `REVISION`, update the pin recorded in
  `../../third_party/README.md`, then run `./tools/extension-tests/update`

Do not edit vendored tests or expected output. Runner-specific policy belongs
under `tools/extension-tests/`.
