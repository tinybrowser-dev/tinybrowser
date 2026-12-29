import { readFile } from "node:fs/promises";
import { Socket } from "node:net";
import { join } from "node:path";

import { headerWebSocket } from "../dist/index.js";
import { createTinyBrowser, restoreTinyBrowser } from "../dist/promise/index.js";
import type {
  BrowserSnapshot,
  RestoreSnapshotOptions,
  RestoreTinyBrowserPromiseOptions,
  TinyBrowserPromise,
  TinyBrowserPromiseOptions,
} from "../dist/promise/index.js";
import { instantiate } from "../dist/wasm/tinybrowser.js";
import { waitUntil } from "./test-support.js";

export const CORE_MODULES = [
  "tinybrowser.core.wasm",
  "tinybrowser.core2.wasm",
  "tinybrowser.core3.wasm",
] as const;

export type LiveLaunchOptions = Partial<
  Omit<TinyBrowserPromiseOptions, "instantiate" | "module" | "webSocket" | "files">
>;

export async function loadCoreModuleBytes(
  directory: string,
): Promise<Record<string, Uint8Array>> {
  const modules = await Promise.all(
    CORE_MODULES.map(
      async (name) =>
        [name, await readFile(join(directory, name))] as const,
    ),
  );
  return Object.fromEntries(modules);
}

export type LiveRestoreOptions = Partial<
  Omit<
    RestoreTinyBrowserPromiseOptions,
    "instantiate" | "module" | "webSocket" | "files" | "snapshot" | "restore"
  >
> & {
  snapshot: BrowserSnapshot;
  restore: RestoreSnapshotOptions;
};

export async function restoreLiveBrowser(
  directory: string,
  options: LiveRestoreOptions,
): Promise<TinyBrowserPromise> {
  const bytes = await loadCoreModuleBytes(directory);
  return restoreTinyBrowser({
    instantiate,
    module: { bytes },
    fetch: globalThis.fetch,
    webSocket: headerWebSocket,
    files: {},
    ...options,
  });
}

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

export function tcpReachable(host: string, port: number): Promise<boolean> {
  return new Promise((resolve) => {
    const socket = new Socket();
    let settled = false;
    const finish = (reached: boolean): void => {
      if (settled) return;
      settled = true;
      socket.destroy();
      resolve(reached);
    };
    socket.setTimeout(2_000);
    socket.once("connect", () => finish(true));
    socket.once("timeout", () => finish(false));
    socket.once("error", () => finish(false));
    socket.connect(port, host);
  });
}

export async function waitForListening(
  port: number,
  timeoutMs: number,
): Promise<void> {
  await waitUntil(`the browse relay to listen on ${port}`, timeoutMs, async () =>
    (await tcpReachable("127.0.0.1", port)) ? true : undefined,
  );
}

export function browseEnvironment(
  home: string,
  port: number,
): Record<string, string> {
  const env: Record<string, string> = {};
  for (const [name, value] of Object.entries(process.env)) {
    if (value !== undefined) env[name] = value;
  }
  return {
    ...env,
    HOME: home,
    XDG_DATA_HOME: join(home, "data"),
    XDG_CONFIG_HOME: join(home, "config"),
    XDG_STATE_HOME: join(home, "state"),
    XDG_CACHE_HOME: join(home, "cache"),
    XDG_RUNTIME_DIR: join(home, "run"),
    OPENCODE_BROWSER_HOME: join(home, "browse"),
    OPENCODE_BROWSER_PORT: String(port),
    OPENCODE_BROWSER_AUTOSTART: "0",
    OPENCODE_BROWSER_AUTO_UPDATE: "off",
    OPENCODE_BROWSER_UPDATE_CHECK: "0",
    OPENCODE_BROWSER_FILE_ROOTS: join(home, "files"),
  };
}
