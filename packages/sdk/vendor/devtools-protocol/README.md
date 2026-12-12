# Vendored Chrome DevTools Protocol

`browser_protocol.json` and `js_protocol.json` are copied unchanged from the
Chrome DevTools Protocol repository.

- Repository: https://github.com/ChromeDevTools/devtools-protocol
- Tag: `v0.0.1770789`
- Commit: `1b97eb9c58ea55175768ffd82ce8f1155a9dd10c`
- `browser_protocol.json` SHA256: `7a80e0f6feba28131060966c4fc57a39495efc0d9a209f2462f51ffee9d5bc04`
- `js_protocol.json` SHA256: `cd77c2c629bd3ca2901ea6634ba8a29fdfd4fff35d0ec63d6f21904007b5a0a6`

`scripts/generate.ts` reads these files and writes `src/generated/cdp.ts` and
`src/promise/generated/cdp.ts`. Both generated files are committed, and
`bun run check:generated` fails when they differ from a fresh generation.

To move to a newer protocol, replace both JSON files, update this file with the
new tag, commit, and checksums, then run `bun run generate` and review the diff.
