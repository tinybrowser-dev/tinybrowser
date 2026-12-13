import { readFile } from "node:fs/promises";
import { join } from "node:path";

import { headerWebSocket } from "../dist/index.js";
import type { FetchLike, WasiSinks } from "../dist/index.js";
import { createTinyBrowser } from "../dist/promise/index.js";
import type { TinyBrowserOptions, TinyBrowserPromise } from "../dist/promise/index.js";
import { instantiate } from "../dist/wasm/tinybrowser.js";

export const CORE_MODULES = [
  "tinybrowser.core.wasm",
  "tinybrowser.core2.wasm",
  "tinybrowser.core3.wasm",
] as const;

export type LiveLaunchOptions = Partial<TinyBrowserOptions> & {
  wasi?: WasiSinks;
  fetch?: FetchLike;
};

export async function launchLiveBrowser(
  directory: string,
  options: LiveLaunchOptions = {},
): Promise<TinyBrowserPromise> {
  const modules = await Promise.all(
    CORE_MODULES.map(
      async (name) =>
        [name, await readFile(join(directory, name))] as const,
    ),
  );
  return createTinyBrowser({
    instantiate,
    module: { bytes: Object.fromEntries(modules) },
    fetch: globalThis.fetch,
    webSocket: headerWebSocket,
    files: {},
    ...options,
  });
}
