# Manifest V3 Extensions

tinybrowser runs Manifest V3 extensions on both the native binary and `@tinybrowser/wasm`.

**Invariant: nothing is granted implicitly.** Every install requires an explicit grant covering what the manifest declares — either all declared permissions (`--grant-declared` / `grant: "declared"`) or an explicit list. Missing permissions fail the install.

## Native CLI

Install from the Chrome Web Store (ID or URL), a `.crx` archive, or an unpacked directory:

```sh
# uBlock Origin Lite
tinybrowser extension install --web-store ddkjiahejlhfcafbddmgiahcphecmpfh --grant-declared
tinybrowser extension list --json
tinybrowser daemon start
```

- **Stopped profile** → installs persistently into the profile.
- **Running daemon** → installs for the current session.
- **Explicit grants**: pass `--grant-declared` or repeat `--grant <PERM>`.
- **Action popups**: `tinybrowser extension trigger-action <id> --tab <target-id>`.
- **Uninstall**: `tinybrowser extension uninstall <id>`.

Live CI tests install and run uBlock Origin Lite (native + Wasm), Dark Reader (native), and OpenCode Browse (native) directly from the Chrome Web Store.

## WebAssembly (`@tinybrowser/wasm`)

Install from `.crx` bytes or an in-memory file map:

```ts
const extension = await browser.installExtension(
  {
    type: "files",
    files: { "manifest.json": manifest, "popup.html": popup },
    rootPathForId: "/ext/example",
  },
  {
    grant: {
      permissions: ["storage"],
      hostPermissions: ["https://example.test/*"],
    },
  },
)

await tab.navigate(`chrome-extension://${extension.id}/popup.html`)
const popup = await extension.triggerAction(tab) // BrowserTabPromise tied to `tab`, or null
await extension.uninstall()
```

- `source` is `{ type: "archive", bytes }` or `{ type: "files", files, rootPathForId }`.
- `grant` is `"declared"` or `{ permissions, hostPermissions }`.
- `browser.getExtensions()` returns installed `BrowserExtension` handles (`id`, `name`, `version`, `lifetime`, `source`, `triggerAction(tab)`, `uninstall()`).
- WebDriver BiDi `webExtension.install` with `extensionData: { type: "path", path }` walks the directory through your `FileSystem.FileSystem` layer.
- Because the Wasm surface does not read archives from disk or fetch the Web Store, `archivePath` and `webStore` are rejected with `unsupported operation` naming the option and the `wasm` surface.
- Install failures throw `ExtensionInstallError` with `code`: `"missing-permissions"` (with `missingPermissions` and `missingHostPermissions`), `"invalid-package"`, or `"persist"`.

## Source pointers

| Need | Source |
| --- | --- |
| CLI extension subcommands and flags | [`src/cli.rs`](../src/cli.rs) (or `tinybrowser extension --help`) |
| Extension runtime, permissions, and Chrome APIs | [`crates/extensions/`](../crates/extensions/) |
| Wasm `installExtension` and error types | [`packages/wasm/src/driver.ts`](../packages/wasm/src/driver.ts), [`packages/wasm/src/types.ts`](../packages/wasm/src/types.ts) |
