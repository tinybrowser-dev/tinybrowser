import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as ManagedRuntime from "effect/ManagedRuntime";
import * as Scope from "effect/Scope";
import type * as FileSystem from "effect/FileSystem";
import type * as HttpClient from "effect/http/HttpClient";

import type { Instantiate, InstantiateCore } from "../instantiate.js";
import { TinyBrowser, TinyBrowserError } from "../driver.js";
import type {
  CreateUserContextOptions,
  ExtensionGrant,
  ExtensionInfo,
  ExtensionInstallErrorCode,
  ExtensionInstallSource,
  ExtensionLifetime,
  ExtensionSourceKind,
  InstallExtensionOptions,
  RestoreTinyBrowserOptions,
  TinyBrowserOptions,
  TinyBrowserService,
} from "../driver.js";
import { fetchHttpClientLayer, Network } from "../network.js";
import type { FetchLike } from "../network.js";
import type { WebSocketConnect } from "../types.js";
import { MemoryFileSystem } from "../memory-file-system.js";
import { WasmModule } from "../wasm-module.js";
import { Wasi } from "../wasi.js";
import type { WasiSinks } from "../wasi.js";
import { WebSocketFactory } from "../web-socket.js";
import { BindError, SnapshotError } from "../snapshot.js";
import type {
  BindErrorReason,
  BrowserSnapshot,
  ClockRestorePolicy,
  GuestClockReading,
  InFlightIoCounts,
  InFlightIoPolicy,
  OpenResourcesCounts,
  PrepareSnapshotOptions,
  RestoreSnapshotOptions,
  RngRestorePolicy,
  SnapshotErrorReason,
  SnapshotManifest,
  SnapshotMode,
  SnapshotUserContext,
} from "../snapshot.js";
import { wrapTinyBrowser } from "./facade.js";
import type {
  BrowserExtensionPromise,
  BrowserTabPromise,
  OpenedTabPromise,
  PromiseBudgetOptions,
  PromiseEvaluateOptions,
  PromiseIdleOptions,
  PromiseNavigationOptions,
  PromiseStreamDeltasOptions,
  TinyBrowserPromise,
  UserContextPromise,
} from "./facade.js";

export type ModuleSource =
  | { readonly bytes: Readonly<Record<string, Uint8Array>> }
  | { readonly url: string | URL }
  | { readonly modules: Readonly<Record<string, WebAssembly.Module>> };

export interface TinyBrowserPromiseHostOptions {
  readonly module: ModuleSource;
  readonly wasi?: WasiSinks | undefined;
  readonly fetch: FetchLike;
  readonly webSocket: WebSocketConnect;
  readonly files: Readonly<Record<string, Uint8Array>>;
}

export interface TinyBrowserPromiseOptions
  extends Omit<TinyBrowserOptions, "loadFonts">,
    TinyBrowserPromiseHostOptions {
  readonly loadFonts?: () => Promise<ReadonlyArray<Uint8Array>>;
}

export interface RestoreTinyBrowserPromiseOptions
  extends Omit<RestoreTinyBrowserOptions, "loadFonts">,
    TinyBrowserPromiseHostOptions {
  readonly loadFonts?: () => Promise<ReadonlyArray<Uint8Array>>;
}

function toLoadFontsEffect(
  loadFonts: (() => Promise<ReadonlyArray<Uint8Array>>) | undefined,
): Effect.Effect<ReadonlyArray<Uint8Array>, TinyBrowserError> | undefined {
  if (loadFonts === undefined) return undefined;
  return Effect.tryPromise({
    try: () => loadFonts(),
    catch: (cause) =>
      new TinyBrowserError({
        message: `failed to load fonts: ${String(cause)}`,
      }),
  });
}

function moduleLayer(
  module: ModuleSource,
): Layer.Layer<WasmModule, never, HttpClient.HttpClient> {
  if ("bytes" in module) return WasmModule.layerBytes(module.bytes);
  if ("url" in module) return WasmModule.layerUrl(module.url);
  return WasmModule.layerModules(module.modules);
}

export async function createTinyBrowserFromLayer<E>(
  layer: Layer.Layer<TinyBrowser, E>,
): Promise<TinyBrowserPromise> {
  const runtime = ManagedRuntime.make(layer);
  try {
    const [browser, rootScope] = await runtime.runPromise(
      Effect.all([TinyBrowser, Scope.make()]),
    );
    return wrapTinyBrowser(runtime, browser, rootScope);
  } catch (error) {
    await runtime.dispose();
    throw error;
  }
}

async function runBrowserLayer<E>(
  browserLayer: Layer.Layer<
    TinyBrowser,
    E,
    WasmModule | Network | Wasi | WebSocketFactory | FileSystem.FileSystem
  >,
  host: TinyBrowserPromiseHostOptions,
): Promise<TinyBrowserPromise> {
  const layer = browserLayer.pipe(
    Layer.provide(moduleLayer(host.module)),
    Layer.provide(Network.layer()),
    Layer.provide(WebSocketFactory.layer(host.webSocket)),
    Layer.provide(MemoryFileSystem.layer(host.files)),
    Layer.provide(Wasi.layer(host.wasi ?? {})),
    Layer.provide(fetchHttpClientLayer(host.fetch)),
  );
  return createTinyBrowserFromLayer(layer);
}

export async function createTinyBrowser(
  options: TinyBrowserPromiseOptions,
): Promise<TinyBrowserPromise> {
  const { module, wasi, fetch, webSocket, files, loadFonts, ...engine } =
    options;
  const loadFontsEffect = toLoadFontsEffect(loadFonts);
  return runBrowserLayer(
    TinyBrowser.layer({
      ...engine,
      ...(loadFontsEffect === undefined ? {} : { loadFonts: loadFontsEffect }),
    }),
    {
      module,
      wasi,
      fetch,
      webSocket,
      files,
    },
  );
}

export async function restoreTinyBrowser(
  options: RestoreTinyBrowserPromiseOptions,
): Promise<TinyBrowserPromise> {
  const { module, wasi, fetch, webSocket, files, loadFonts, ...restoreOptions } =
    options;
  const loadFontsEffect = toLoadFontsEffect(loadFonts);
  return runBrowserLayer(
    TinyBrowser.layerFromSnapshot({
      ...restoreOptions,
      ...(loadFontsEffect === undefined ? {} : { loadFonts: loadFontsEffect }),
    }),
    {
      module,
      wasi,
      fetch,
      webSocket,
      files,
    },
  );
}

export { BindError, SnapshotError, TinyBrowserError };
export type {
  BindErrorReason,
  BrowserExtensionPromise,
  BrowserSnapshot,
  BrowserTabPromise,
  ClockRestorePolicy,
  CreateUserContextOptions,
  ExtensionGrant,
  ExtensionInfo,
  ExtensionInstallErrorCode,
  ExtensionInstallSource,
  ExtensionLifetime,
  ExtensionSourceKind,
  GuestClockReading,
  InFlightIoCounts,
  InFlightIoPolicy,
  InstallExtensionOptions,
  Instantiate,
  InstantiateCore,
  OpenResourcesCounts,
  OpenedTabPromise,
  PrepareSnapshotOptions,
  PromiseBudgetOptions,
  PromiseEvaluateOptions,
  PromiseIdleOptions,
  PromiseNavigationOptions,
  PromiseStreamDeltasOptions,
  RestoreSnapshotOptions,
  RestoreTinyBrowserOptions,
  RngRestorePolicy,
  SnapshotErrorReason,
  SnapshotManifest,
  SnapshotMode,
  SnapshotUserContext,
  TinyBrowserOptions,
  TinyBrowserPromise,
  TinyBrowserService,
  UserContextPromise,
};
export type {
  LogHandler,
  LogLevel,
  WebSocketConnect,
  WebSocketHandshake,
  WebSocketLike,
} from "../types.js";
export { WebSocketFactory, domWebSocket, headerWebSocket } from "../web-socket.js";

export { serveCdp, serveWebDriver } from "./serve.js";
export type {
  CdpPromiseServeTarget,
  CdpServeTarget,
  CdpServerHandle,
  ServeOptions,
  WebDriverPromiseServeTarget,
  WebDriverServeOptions,
  WebDriverServeTarget,
  WebDriverServerHandle,
} from "./serve.js";
