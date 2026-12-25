# tinybrowser

[![Sponsor](https://img.shields.io/github/sponsors/ericc-ch?label=Sponsor&logo=GitHub)](https://github.com/sponsors/ericc-ch) [![Ko-fi](https://img.shields.io/badge/Ko--fi-Sponsor-ff5e5b?logo=kofi&logoColor=white)](https://ko-fi.com/ericc_ch)

The npm launcher for the native [tinybrowser](https://tinybrowser.ericc.ch)
binary. Installs the matching `@tinybrowser/cli-<platform>` optional dependency
for your OS and CPU with no build step, with SHA-256-verified fallback downloads
from GitHub Releases.

## Usage

```sh
npx tinybrowser --help
npx tinybrowser daemon start

# or install globally
npm install -g tinybrowser
```

For embedding in Node, Bun, Cloudflare Workers, or browsers via WebAssembly,
use [`@tinybrowser/wasm`](https://www.npmjs.com/package/@tinybrowser/wasm).

## Documentation

- [Installation guide](https://github.com/tinybrowser-dev/tinybrowser/blob/main/docs/installation.md) — Supported platforms, `TINYBROWSER_VERSION` / `TINYBROWSER_BINARY` overrides, cache paths, building from source
- [Automation & SDK guide](https://github.com/tinybrowser-dev/tinybrowser/blob/main/docs/automation.md) — Daemon lifecycle, Playwright/Selenium over CDP & WebDriver (Classic + BiDi)
- [Extensions guide](https://github.com/tinybrowser-dev/tinybrowser/blob/main/docs/extensions.md) — Installing and managing Manifest V3 extensions
- [Source map](https://github.com/tinybrowser-dev/tinybrowser/blob/main/docs/README.md#source-map) — Direct pointers to `packages/cli/bin/tinybrowser.mjs` and `src/cli.rs`

## License and credits

MIT. See [LICENSE](https://github.com/tinybrowser-dev/tinybrowser/blob/main/LICENSE),
[NOTICE](https://github.com/tinybrowser-dev/tinybrowser/blob/main/NOTICE), and
[CREDITS.md](https://github.com/tinybrowser-dev/tinybrowser/blob/main/CREDITS.md).
