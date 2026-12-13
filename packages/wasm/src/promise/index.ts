import * as Layer from "effect/Layer";
import * as ManagedRuntime from "effect/ManagedRuntime";
import type * as HttpClient from "effect/http/HttpClient";

import type { Instantiate } from "../instantiate.js";

import { TinyBrowserService } from "../driver.js";
import type { TinyBrowser, TinyBrowserOptions } from "../driver.js";
import { fetchHttpClientLayer, Network } from "../network.js";
import type { FetchLike } from "../network.js";
import type { WebSocketConnect } from "../types.js";
import { MemoryFileSystem } from "../memory-file-system.js";
import { WasmModule } from "../wasm-module.js";
import { Wasi } from "../wasi.js";
import type { WasiSinks } from "../wasi.js";
import { WebSocketFactory } from "../web-socket.js";

export type ModuleSource =
  | { readonly bytes: Readonly<Record<string, Uint8Array>> }
  | { readonly url: string | URL }
  | { readonly modules: Readonly<Record<string, WebAssembly.Module>> };

export interface TinyBrowserPromiseOptions extends TinyBrowserOptions {
  readonly module: ModuleSource;
  readonly wasi?: WasiSinks;
  readonly fetch: FetchLike;
  readonly webSocket: WebSocketConnect;
  readonly files: Readonly<Record<string, Uint8Array>>;
}

export interface TinyBrowserPromise extends TinyBrowser {
  close(): Promise<void>;
  [Symbol.asyncDispose](): Promise<void>;
}

function moduleLayer(
  module: ModuleSource,
): Layer.Layer<WasmModule, never, HttpClient.HttpClient> {
  if ("bytes" in module) return WasmModule.layerBytes(module.bytes);
  if ("url" in module) return WasmModule.layerUrl(module.url);
  return WasmModule.layerModules(module.modules);
}

export async function createTinyBrowser(
  options: TinyBrowserPromiseOptions,
): Promise<TinyBrowserPromise> {
  const { module, wasi, fetch, webSocket, files, ...engine } = options;
  const layer = TinyBrowserService.layer(engine).pipe(
    Layer.provide(moduleLayer(module)),
    Layer.provide(Network.layer()),
    Layer.provide(WebSocketFactory.layer(webSocket)),
    Layer.provide(MemoryFileSystem.layer(files)),
    Layer.provide(Wasi.layer(wasi ?? {})),
    Layer.provide(fetchHttpClientLayer(fetch)),
  );
  const runtime = ManagedRuntime.make(layer);
  const close = (): Promise<void> => runtime.dispose();
  const dispose = (): void => {
    void close();
  };
  try {
    const browser = await runtime.runPromise(TinyBrowserService);
    return Object.assign(browser, {
      close,
      [Symbol.dispose]: dispose,
      [Symbol.asyncDispose]: close,
    }) as TinyBrowserPromise;
  } catch (error) {
    await close();
    throw error;
  }
}

export type { Instantiate, TinyBrowser, TinyBrowserOptions };
export type { WebSocketConnect, WebSocketHandshake, WebSocketLike } from "../types.js";
export { WebSocketFactory, domWebSocket, headerWebSocket } from "../web-socket.js";

export { serveCdp, serveWebDriver } from "./serve.js";
export type {
  CdpServerHandle,
  ServeOptions,
  WebDriverServeOptions,
  WebDriverServerHandle,
} from "./serve.js";
