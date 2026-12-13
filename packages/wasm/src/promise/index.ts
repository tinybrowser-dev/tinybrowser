import * as Layer from "effect/Layer";
import * as ManagedRuntime from "effect/ManagedRuntime";
import * as FetchHttpClient from "effect/http/FetchHttpClient";
import type * as HttpClient from "effect/http/HttpClient";

import type { FetchLike } from "../transport.js";
import type { Instantiate } from "../types.js";
import {
  TinyBrowserService,
  type TinyBrowser,
  type TinyBrowserLayerOptions,
} from "../driver.js";
import { Network } from "../network.js";
import { WasmModule } from "../wasm-module.js";
import { Wasi, type WasiSinks } from "../wasi.js";

export type ModuleSource =
  | { readonly bytes: Readonly<Record<string, Uint8Array>> }
  | { readonly url: string | URL }
  | { readonly modules: Readonly<Record<string, WebAssembly.Module>> };

export interface TinyBrowserPromiseOptions extends TinyBrowserLayerOptions {
  readonly module: ModuleSource;
  readonly wasi?: WasiSinks;
  readonly fetch: FetchLike;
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
  const { module, wasi, fetch, ...engine } = options;
  const http = FetchHttpClient.layer.pipe(
    Layer.provide(
      Layer.succeed(
        FetchHttpClient.Fetch,
        fetch as unknown as typeof globalThis.fetch,
      ),
    ),
    Layer.provide(
      Layer.succeed(FetchHttpClient.RequestInit, {
        redirect: "manual",
        cache: "no-store",
      }),
    ),
  );
  const layer = TinyBrowserService.layer(engine).pipe(
    Layer.provide(moduleLayer(module)),
    Layer.provide(Network.layer()),
    Layer.provide(Wasi.layer(wasi ?? {})),
    Layer.provide(http),
  );
  const runtime = ManagedRuntime.make(layer);
  try {
    const browser = await runtime.runPromise(TinyBrowserService);
    const close = (): Promise<void> => runtime.dispose();
    return Object.assign(browser, {
      close,
      [Symbol.asyncDispose]: close,
    }) as TinyBrowserPromise;
  } catch (error) {
    await runtime.dispose();
    throw error;
  }
}

export type { TinyBrowser, WasmModule, Wasi };
export type { Instantiate };
