import * as Context from "effect/Context";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Schema from "effect/Schema";
import * as FileSystem from "effect/FileSystem";
import * as Path from "effect/Path";
import * as HttpClient from "effect/http/HttpClient";

import type { CoreModuleLoader } from "./types.js";

export const CORE_MODULE_NAMES = {
  core: "tinybrowser.core.wasm",
  core2: "tinybrowser.core2.wasm",
  core3: "tinybrowser.core3.wasm",
} as const;

export const CORE_MODULE_NAME = CORE_MODULE_NAMES.core;

export class WasmModuleError extends Schema.TaggedError<
  WasmModuleError,
  { readonly brand: unique symbol }
>()("WasmModuleError", {
  message: Schema.String,
  moduleName: Schema.String,
}) {}

export interface WasmModuleService {
  readonly load: (
    name: string,
  ) => Effect.Effect<WebAssembly.Module, WasmModuleError>;
}

function compile(
  name: string,
  bytes: Uint8Array,
): Effect.Effect<WebAssembly.Module, WasmModuleError> {
  return Effect.tryPromise({
    try: () => WebAssembly.compile(bytes),
    catch: (cause) =>
      new WasmModuleError({
        moduleName: name,
        message: `failed to compile ${name}: ${String(cause)}`,
      }),
  });
}

function missing(name: string): WasmModuleError {
  return new WasmModuleError({
    moduleName: name,
    message: `missing Wasm module ${name}`,
  });
}

function fromModules(
  modules: Readonly<Record<string, WebAssembly.Module>>,
): WasmModuleService {
  return {
    load: (name) => {
      const found = modules[name];
      return found === undefined
        ? Effect.fail(missing(name))
        : Effect.succeed(found);
    },
  };
}

function fromBytes(
  modules: Readonly<Record<string, Uint8Array>>,
): WasmModuleService {
  return {
    load: (name) => {
      const found = modules[name];
      return found === undefined
        ? Effect.fail(missing(name))
        : compile(name, found);
    },
  };
}

function fromLoader(loader: CoreModuleLoader): WasmModuleService {
  return {
    load: (name) =>
      Effect.tryPromise({
        try: async () => await loader(name),
        catch: (cause) =>
          new WasmModuleError({
            moduleName: name,
            message: `failed to load ${name}: ${String(cause)}`,
          }),
      }),
  };
}

export class WasmModule extends Context.Service<WasmModule, WasmModuleService>()(
  "@tinybrowser/wasm/WasmModule",
) {
  static layerModules(
    modules: Readonly<Record<string, WebAssembly.Module>>,
  ): Layer.Layer<WasmModule> {
    return Layer.succeed(WasmModule, fromModules(modules));
  }

  static layerBytes(
    modules: Readonly<Record<string, Uint8Array>>,
  ): Layer.Layer<WasmModule> {
    return Layer.succeed(WasmModule, fromBytes(modules));
  }

  static layerLoader(loader: CoreModuleLoader): Layer.Layer<WasmModule> {
    return Layer.succeed(WasmModule, fromLoader(loader));
  }

  static layerFile(
    source: string | URL,
  ): Layer.Layer<WasmModule, WasmModuleError, FileSystem.FileSystem | Path.Path> {
    return Layer.effect(
      WasmModule,
      Effect.gen(function* () {
        const fileSystem = yield* FileSystem.FileSystem;
        const pathService = yield* Path.Path;
        const resolved = yield* Effect.gen(function* () {
          if (source instanceof URL) return yield* pathService.fromFileUrl(source);
          if (source.startsWith("file:")) {
            return yield* pathService.fromFileUrl(new URL(source));
          }
          return source;
        }).pipe(
          Effect.mapError(
            (cause) =>
              new WasmModuleError({
                moduleName: CORE_MODULE_NAME,
                message: `failed to resolve ${String(source)}: ${String(cause)}`,
              }),
          ),
        );
        const directory = pathService.dirname(resolved);
        return {
          load: (name) =>
            Effect.gen(function* () {
              const bytes = yield* fileSystem.readFile(
                pathService.join(directory, name),
              ).pipe(
                Effect.mapError(
                  (cause) =>
                    new WasmModuleError({
                      moduleName: name,
                      message: `failed to read ${name}: ${String(cause)}`,
                    }),
                ),
              );
              return yield* compile(name, bytes);
            }),
        } satisfies WasmModuleService;
      }),
    );
  }

  static layerUrl(
    baseUrl: string | URL,
  ): Layer.Layer<WasmModule, never, HttpClient.HttpClient> {
    return Layer.effect(
      WasmModule,
      Effect.gen(function* () {
        const client = yield* HttpClient.HttpClient;
        const base = baseUrl instanceof URL ? baseUrl.href : baseUrl;
        return {
          load: (name) =>
            Effect.gen(function* () {
              const url = new URL(name, base).href;
              const response = yield* client.get(url).pipe(
                Effect.mapError(
                  (cause) =>
                    new WasmModuleError({
                      moduleName: name,
                      message: `failed to fetch ${url}: ${String(cause)}`,
                    }),
                ),
              );
              if (response.status < 200 || response.status >= 300) {
                return yield* new WasmModuleError({
                  moduleName: name,
                  message: `failed to fetch ${url}: HTTP ${response.status}`,
                });
              }
              const bytes = new Uint8Array(yield* response.arrayBuffer.pipe(
                Effect.mapError(
                  (cause) =>
                    new WasmModuleError({
                      moduleName: name,
                      message: `failed to read ${url}: ${String(cause)}`,
                    }),
                ),
              ));
              return yield* compile(name, bytes);
            }),
        } satisfies WasmModuleService;
      }),
    );
  }
}
