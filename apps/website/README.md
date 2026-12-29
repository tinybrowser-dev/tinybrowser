# Website

The public site has the home page (`/`), the demos page (`/demos`, with every demo
from `src/demo/labs.ts` stacked on one page), the WPT dashboard (`/wpt`), and the
Cloudflare Worker (`/api/hop`, `/api/demo/*`). The home page opens with the
embedded Wasm demo (`src/demo/DemoApp.tsx`), a Solid island hydrated through
`@astrojs/solid-js`. The demo runs the published `@tinybrowser/wasm` release
pinned in `package.json` (an npm tarball URL, so Bun does not link the
`packages/wasm` workspace), and `src/demo/wasm-assets.ts` hands Vite its core
modules. The page then has one section per main feature
(`src/components/home/`) and the install steps. Every page renders at build time, and `/demo` redirects to `/`.
There is no separate docs route.

Install at the repository root and build from `apps/website/`:

```sh
bun install
cd apps/website
WPT_RESULTS_DIR=../../wpt-results bun run build
```

`WPT_RESULTS_DIR` points at a checkout of
[`tinybrowser-dev/tinybrowser-wpt-results`](https://github.com/tinybrowser-dev/tinybrowser-wpt-results).
When no local checkout exists, `sync:wpt-results` fetches the published JSON
files from GitHub, or falls back to the dashboard's empty state when offline.
To show a new engine, bump the `@tinybrowser/wasm` pin after a release.

## Local dev

```sh
bun run dev
```

`bun run dev` syncs WPT data and starts `alchemy dev` (`Cloudflare.Website.Astro`) on `:4321`. Astro pages hot
reload, and the `/api/*` routes (`/api/hop`, `/api/demo/*`) execute inside a
local `workerd` runtime. The home page demo therefore gets live HTTP hops and
cookies alongside page edits.

## Checks

```sh
bun run check
```

`check` runs contrast, typecheck, lint, format, and build.
`.github/workflows/website.yml` runs `bun run check` too, then Alchemy builds
Astro with its Cloudflare adapter and deploys the Worker and static assets.

| Script             | What it does                                         |
| ------------------ | ---------------------------------------------------- |
| `contrast`         | validates the token pairs in `src/styles/themes.css` |
| `typecheck`        | `astro sync` + `tsc --noEmit`                        |
| `lint`             | oxlint                                               |
| `format`           | oxfmt in check mode. `format:fix` writes             |
| `sync:wpt-results` | copies or fetches WPT results into `public/wpt/data` |
| `build`            | syncs WPT results into `public/`                     |

`@/` is the only path alias. It points at `src/`. Everything else is a relative
import.

## Data the page reads

The dashboard is a static snapshot. `scripts/sync-wpt-results.ts` copies the
record from the results repo into `public/wpt/data` before the Astro build. The
files the page reads are therefore also the files a script can fetch:

| File                | Contents                                               |
| ------------------- | ------------------------------------------------------ |
| `latest.json`       | the newest run: totals, per-folder counters, pin, SHA  |
| `index.json`        | one entry per run: date, SHA, totals                   |
| `regressions.json`  | failure-list diff against the previous run             |
| `failures.jsonl.gz` | every failing test and subtest, one JSON object a line |

`latest.json`, `index.json`, and `regressions.json` come from
`python3 tools/wpt/cli.py publish` in the `CI` workflow
(`.github/workflows/ci.yml`). There is no API version. The shapes above are what
this site consumes, so if a shape changes, the page changes in the same commit.

`totals.subtests` is the pinned revision's corpus count. `merge --corpus` adds
the subtests a run never reported as `subtest_unreported`. A worker variant or a
file that errors before testharness starts therefore still counts in the
denominator and never in the passing count.

A run produced by a different WPT revision is not comparable, so
`regressions.json` reports `comparable: false` and an empty diff across a pin
bump. The report lists new `TIMEOUT`s separately from new failures. They flip
with runner load.

## Deploy

`.github/workflows/website.yml` deploys with
`bunx alchemy deploy --stage prod --yes` on pushes that touch `apps/website/**`.
It also deploys on the completion of a `CI` run on `main` (which may have
published new WPT data) and on `workflow_dispatch`. The stack in `alchemy.run.ts` is a Cloudflare Worker with
static assets, served at `tinybrowser.ericc.ch`.

The workflow needs `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` as repo
secrets. Without the token it still builds the site and skips the deploy.

## Theme

The palette and type scale follow `https://ericc.ch/DESIGN.md`: monochrome,
`light-dark()` token pairs in `src/styles/themes.css`, type carrying the
hierarchy, text-only controls. `src/styles/base.css` is the reset and reading
rhythm. `src/styles/ui.css` has the page's own classes (`.stats`, `.bar`,
`.diff-counts`). There is no Tailwind and no client CSS framework.
