# Opt-level sweep

Measures what a crate's `opt-level` costs in size and buys in render speed.
`.github/workflows/opt-sweep.yml` runs it on demand: one baseline job builds
the current release profile, then one job per crate group and level builds a
variant, times both on the same runner, and the report job writes one table to
the run summary.

```sh
gh workflow run opt-sweep.yml
gh workflow run opt-sweep.yml -f runs=31
```

## Pieces

- `config.sh GROUP LEVEL` prints the `cargo --config` overrides for a group
  (`tiny-skia`, `png`, `image`, `quickjs`, `blur`, `layout`, or `profile` for the whole release
  profile) at level `2`, `3`, `s`, or `z`.
- `build.sh SIZES.json [cargo args]` builds the native release binary and the
  wasm package (`packages/wasm/dist`) and records the native size and the wasm
  core module size, raw and gzipped.
- `bench.mjs --font FONT.ttf --out OUT.json name=DIST ...` renders the 1200x630
  cards in `cards.mjs` through each `@tinybrowser/wasm` build in Node,
  alternating builds on every run, and records the median mount and screenshot
  times per card.
- `report.mjs DIR` turns the per-job results into a Markdown table.

To run one comparison locally, build the baseline, copy `packages/wasm/dist`
aside, build the variant, then bench both:

```sh
tools/opt-sweep/build.sh /tmp/base.json && cp -r packages/wasm/dist /tmp/base-dist
mapfile -t args < <(tools/opt-sweep/config.sh tiny-skia 2)
tools/opt-sweep/build.sh /tmp/head.json "${args[@]}"
node tools/opt-sweep/bench.mjs --font Geist-Regular.ttf --out /tmp/bench.json \
  base=/tmp/base-dist head=packages/wasm/dist
```
