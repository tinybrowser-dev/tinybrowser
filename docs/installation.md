# Installation

## WebAssembly & SDK

```sh
npm install @tinybrowser/wasm
# or
bun add @tinybrowser/wasm
```

Typed CDP and WebDriver BiDi client (requires `effect` ^4.2.1 as a peer dependency):

```sh
npm install @tinybrowser/sdk effect
# or
bun add @tinybrowser/sdk effect
```

`@tinybrowser/wasm` requires Node 22+ (or Bun, Cloudflare Workers, or a modern browser) and `effect` ^4.2.1.

## Native binary

macOS and Linux:

```sh
curl -fsSL https://raw.githubusercontent.com/tinybrowser-dev/tinybrowser/main/install.sh | sh
```

Windows (PowerShell):

```powershell
irm https://raw.githubusercontent.com/tinybrowser-dev/tinybrowser/main/install.ps1 | iex
```

npm launcher (installs the matching platform binary via `optionalDependencies`):

```sh
npx tinybrowser --help
npx tinybrowser daemon start

# or globally
npm install -g tinybrowser
```

Prebuilt archives and `sha256sums.txt` for every release are on [GitHub Releases](https://github.com/tinybrowser-dev/tinybrowser/releases).

## Supported native platforms

| Platform | Target triple | npm optional package |
| --- | --- | --- |
| Linux x64 | `x86_64-unknown-linux-musl` | `@tinybrowser/cli-linux-x64` |
| Windows x64 | `x86_64-pc-windows-msvc` | `@tinybrowser/cli-win32-x64` |
| Android / Termux arm64 | `aarch64-linux-android` | `@tinybrowser/cli-android-arm64` |

macOS builds are paused. The last release with a macOS arm64 binary is 0.0.28: `install.sh` installs that version on macOS, and `npm install -g tinybrowser@0.0.28` still works. For a newer version, [build from source](#building-from-source).

When optional dependencies are disabled (`--no-optional`), `TINYBROWSER_VERSION` selects another release, or Termux reports Linux, the npm launcher downloads the release archive, verifies its SHA-256 against `sha256sums.txt`, and caches it atomically under `$XDG_CACHE_HOME/tinybrowser` (or `%LOCALAPPDATA%\tinybrowser`).

### npm launcher environment overrides

| Variable | Effect |
| --- | --- |
| `TINYBROWSER_VERSION` | Release tag to download (with or without leading `v`). Overrides the bundled optional package when it differs. |
| `TINYBROWSER_BINARY` | Path to a local `tinybrowser` binary to run directly. |
| `XDG_CACHE_HOME` | Cache root on Linux and macOS (default `~/.cache`). |
| `LOCALAPPDATA` | Cache root on Windows (default OS temp dir). |

## Building from source

```sh
git clone https://github.com/tinybrowser-dev/tinybrowser
cd tinybrowser
git submodule update --init third_party/rquickjs third_party/html5ever third_party/stylo
git -C third_party/rquickjs submodule update --init sys/quickjs
nix develop          # or rustup; rust-toolchain.toml selects the pinned nightly
cargo build --release
```

The release profile requires the pinned nightly (`build-std`, `force-unwind-tables=no`). To rebuild the WebAssembly component and package:

```sh
cargo build -p tinybrowser-wasm --target wasm32-wasip2 --release
bun install
cd packages/wasm && bun run build
```

Set `WASM_OPT_LEVEL=0` to skip `wasm-opt`, or `TINYBROWSER_WASM_PATH` to point at a different component.

## Source pointers

- Install scripts: [`install.sh`](../install.sh), [`install.ps1`](../install.ps1)
- npm launcher & target detection: [`packages/cli/bin/tinybrowser.mjs`](../packages/cli/bin/tinybrowser.mjs), [`packages/cli/bin/lib.mjs`](../packages/cli/bin/lib.mjs)
- CLI flags & subcommands: [`src/cli.rs`](../src/cli.rs) (or `tinybrowser --help`)
- Contributor setup: [`CONTRIBUTING.md`](../CONTRIBUTING.md)
