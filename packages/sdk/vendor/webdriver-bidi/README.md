# Vendored WebDriver BiDi CDDL

`all.cddl`, `local.cddl` and `remote.cddl` are the spec's CDDL modules,
generated from `index.bs` with the repository's own generator
(`scripts/cddl/generate.js`). They are not edited by hand.

- Repository: https://github.com/w3c/webdriver-bidi
- Commit: `2a0e1a95f427da4678296283e023beb3723fd3e9`
- `index.bs` SHA256: `6dd00e2def2f7e046f7aebf2f5cd27fac4404bc8f3e15ff4e6cd1aabe11a8500`
- `all.cddl` SHA256: `8db2022e6f41a92636bb080b00bf2dec71ddbd8fe034464388283401c6238ada`
- `local.cddl` SHA256: `56ec08e365955e8730838ad79acb68c1dcecc81edf6e4a315d56c4397a16c3d6`
- `remote.cddl` SHA256: `1dedc259c3496d117ef7db2d49c0217c621874c821fb90471d8c825d0bba8e75`

`tinybrowser.cddl` is our CDDL module for the `tinybrowser:` vendor commands
and events implemented by the Rust WebDriver BiDi core, written in the same
style as the spec modules. Its `tinybrowser.CommandData` and
`tinybrowser.EventData` groups extend the spec's command and event unions.

`scripts/generate.ts` reads `all.cddl` and `tinybrowser.cddl`, resolves the
command and event unions, and writes `src/generated/bidi.ts`,
`src/generated/bidi-errors.ts` and `src/promise/generated/bidi.ts`. All three
generated files are committed, and `bun run check:generated` fails when they
differ from a fresh generation.

To move to a newer spec commit, download `index.bs` at that commit, run the
repository's `scripts/cddl/generate.js` on it, replace the three spec CDDL
files, update the commit and checksums in this file, then run
`bun run generate` and review the diff.
