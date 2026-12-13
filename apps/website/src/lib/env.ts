/**
 * Build-time environment knobs and artifact paths for the website.
 *
 * Every script and build-time module reads its paths here so there is a single
 * source of truth for environment variables and directory layout:
 *
 * - `WPT_RESULTS_DIR`: path to a local checkout of
 *   `tinybrowser-dev/tinybrowser-wpt-results`. Defaults to `../../wpt-results`
 *   (where CI checks it out). When absent locally, `scripts/sync-wpt-results.ts`
 *   fetches the published JSON files from `WPT_RESULTS_RAW_BASE` into
 *   `WPT_PUBLIC_DATA_DIR`.
 */
import { existsSync } from "node:fs"
import { dirname, join, resolve } from "node:path"
import { fileURLToPath } from "node:url"

import { UBOL_PUBLIC_PATH, UBOL_VERSION } from "./ubol.ts"

function findWebsiteDir(start: string): string {
  let dir = start
  while (!existsSync(join(dir, "astro.config.mjs"))) {
    const parent = dirname(dir)
    if (parent === dir) {
      throw new Error(`Could not locate astro.config.mjs from ${start}`)
    }
    dir = parent
  }
  return dir
}

export const WEBSITE_DIR = findWebsiteDir(dirname(fileURLToPath(import.meta.url)))

export const WPT_RESULTS_DIR = resolve(
  WEBSITE_DIR,
  process.env.WPT_RESULTS_DIR ?? "../../wpt-results",
)
export const WPT_PUBLIC_DATA_DIR = join(WEBSITE_DIR, "public/wpt/data")
export const WPT_RESULTS_RAW_BASE =
  "https://raw.githubusercontent.com/tinybrowser-dev/tinybrowser-wpt-results/main"

export const UBOL_ARCHIVE_URL = `https://github.com/uBlockOrigin/uBOL-home/releases/download/${UBOL_VERSION}/uBOLite_${UBOL_VERSION}.chromium.zip`
export const UBOL_ARCHIVE_SHA256 =
  "6e2ed87cd6b6eb7570105260a705dd365a7ce082f7087bc52997b530b5d1f13c"
export const UBOL_PUBLIC_FILE = join(WEBSITE_DIR, "public", UBOL_PUBLIC_PATH)
