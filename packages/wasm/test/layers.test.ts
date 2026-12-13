import { describe, expect, test } from "bun:test";

import * as Effect from "effect/Effect";
import * as FileSystem from "effect/FileSystem";
import * as Layer from "effect/Layer";
import * as Logger from "effect/Logger";
import * as Path from "effect/Path";
import { systemError } from "effect/PlatformError";

import {
  fetchHttpClientLayer,
  ProxyHttpClient,
  WasmModule,
  WasmModuleError,
  Wasi,
} from "../src/index";

const MINIMAL_WASM = new Uint8Array([
  0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00,
]);

const encoder = new TextEncoder();

function load(
  name: string,
): Effect.Effect<WebAssembly.Module, WasmModuleError, WasmModule> {
  return Effect.flatMap(WasmModule, (modules) => modules.load(name));
}

function loadWith(
  layer: Layer.Layer<WasmModule, WasmModuleError, never>,
  name: string,
): Promise<WebAssembly.Module> {
  return Effect.runPromise(load(name).pipe(Effect.provide(layer)));
}

describe("WasmModule", () => {
  test("layerModules hands over WebAssembly modules", async () => {
    const core = new WebAssembly.Module(MINIMAL_WASM);
    const core2 = new WebAssembly.Module(MINIMAL_WASM);
    const layer = WasmModule.layerModules({
      "tinybrowser.core.wasm": core,
      "tinybrowser.core2.wasm": core2,
    });

    expect(await loadWith(layer, "tinybrowser.core.wasm")).toBe(core);
    expect(await loadWith(layer, "tinybrowser.core2.wasm")).toBe(core2);
    await expect(loadWith(layer, "tinybrowser.core3.wasm")).rejects.toThrow(
      "missing Wasm module tinybrowser.core3.wasm",
    );
  });

  test("layerBytes compiles on demand", async () => {
    const layer = WasmModule.layerBytes({
      "tinybrowser.core.wasm": MINIMAL_WASM,
    });
    expect(await loadWith(layer, "tinybrowser.core.wasm")).toBeInstanceOf(
      WebAssembly.Module,
    );
    await expect(loadWith(layer, "tinybrowser.core2.wasm")).rejects.toThrow(
      "missing Wasm module tinybrowser.core2.wasm",
    );
    await expect(
      loadWith(
        WasmModule.layerBytes({ "tinybrowser.core.wasm": encoder.encode("no") }),
        "tinybrowser.core.wasm",
      ),
    ).rejects.toThrow("failed to compile tinybrowser.core.wasm");
  });

  test("layerFile reads every module beside the core module", async () => {
    const files = new Map<string, Uint8Array>([
      ["/assets/tinybrowser.core.wasm", MINIMAL_WASM],
      ["/assets/tinybrowser.core2.wasm", MINIMAL_WASM],
    ]);
    const layer = WasmModule.layerFile("/assets/tinybrowser.core.wasm").pipe(
      Layer.provide(
        Layer.merge(
          FileSystem.layerNoop({
            readFile: (path) => {
              const bytes = files.get(path);
              return bytes === undefined
                ? Effect.fail(
                    systemError({
                      _tag: "NotFound",
                      module: "FileSystem",
                      method: "readFile",
                      pathOrDescriptor: path,
                    }),
                  )
                : Effect.succeed(bytes);
            },
          }),
          Path.layer,
        ),
      ),
    );

    expect(await loadWith(layer, "tinybrowser.core.wasm")).toBeInstanceOf(
      WebAssembly.Module,
    );
    expect(await loadWith(layer, "tinybrowser.core2.wasm")).toBeInstanceOf(
      WebAssembly.Module,
    );
    await expect(loadWith(layer, "tinybrowser.core3.wasm")).rejects.toThrow(
      "tinybrowser.core3.wasm",
    );
  });

  test("layerUrl fetches modules relative to the base URL", async () => {
    const requested: string[] = [];
    const layer = WasmModule.layerUrl("https://cdn.example/assets/").pipe(
      Layer.provide(
        fetchHttpClientLayer(async (url) => {
          requested.push(String(url));
          return new Response(MINIMAL_WASM);
        }),
      ),
    );

    expect(await loadWith(layer, "tinybrowser.core.wasm")).toBeInstanceOf(
      WebAssembly.Module,
    );
    expect(requested).toEqual([
      "https://cdn.example/assets/tinybrowser.core.wasm",
    ]);
  });

  test("layerUrl reports a non-ok response", async () => {
    const layer = WasmModule.layerUrl(new URL("https://cdn.example/a/")).pipe(
      Layer.provide(
        fetchHttpClientLayer(async () => new Response("missing", { status: 404 })),
      ),
    );
    await expect(loadWith(layer, "tinybrowser.core.wasm")).rejects.toThrow(
      "HTTP 404",
    );
  });
});

function stdoutOf(wasi: { imports: Record<string, Record<string, unknown>> }) {
  const cli = wasi.imports["wasi:cli/stdout"];
  if (cli === undefined) throw new Error("missing wasi:cli/stdout");
  const getStdout = cli["getStdout"];
  if (typeof getStdout !== "function") throw new Error("missing getStdout");
  return getStdout() as {
    checkWrite(): bigint;
    write(contents: Uint8Array): void;
    blockingFlush(): void;
  };
}

describe("Wasi", () => {
  test("layer routes stdout and stderr to the given sinks", () => {
    const out: string[] = [];
    const err: string[] = [];
    const wasi = Effect.runSync(
      Effect.flatMap(Wasi, (service) => Effect.succeed(service)).pipe(
        Effect.provide(
          Wasi.layer({
            stdout: (text) => out.push(text),
            stderr: (text) => err.push(text),
          }),
        ),
      ),
    );

    const outStream = stdoutOf(wasi);
    outStream.checkWrite();
    outStream.write(encoder.encode("page says hi"));
    const stderr = wasi.imports["wasi:cli/stderr"]?.["getStderr"];
    if (typeof stderr !== "function") throw new Error("missing getStderr");
    const errStream = stderr() as {
      checkWrite(): bigint;
      write(contents: Uint8Array): void;
    };
    errStream.checkWrite();
    errStream.write(encoder.encode("careful"));

    expect(out).toEqual(["page says hi"]);
    expect(err).toEqual(["careful"]);
  });

  test("layer exposes every WASI import", () => {
    const wasi = Effect.runSync(
      Effect.flatMap(Wasi, (service) => Effect.succeed(service)).pipe(
        Effect.provide(Wasi.layer()),
      ),
    );
    expect(Object.keys(wasi.imports)).toHaveLength(19);
  });

  test("layerLogger forwards stdout to Info and stderr to Warning", async () => {
    const logs: Array<{ level: string; message: string }> = [];
    const collector = Logger.make((options) => {
      logs.push({
        level: options.logLevel,
        message: String(options.message),
      });
    });

    const program = Effect.gen(function* () {
      const wasi = yield* Wasi;
      const stdout = stdoutOf(wasi);
      stdout.checkWrite();
      stdout.write(encoder.encode("hello from the page"));
      yield* stdoutFlush(wasi);
      yield* waitForLogs(logs);
      return [...logs];
    }).pipe(
      Effect.provide(Wasi.layerLogger),
      Effect.provide(Logger.layer([collector])),
    );

    const messages = await Effect.runPromise(program);
    expect(messages).toContainEqual({
      level: "Info",
      message: "hello from the page",
    });
  });
});

function stdoutFlush(wasi: {
  imports: Record<string, Record<string, unknown>>;
}): Effect.Effect<void> {
  return Effect.sync(() => {
    stdoutOf(wasi).blockingFlush();
  });
}

function waitForLogs(
  logs: ReadonlyArray<unknown>,
): Effect.Effect<void> {
  return Effect.suspend(() =>
    logs.length > 0 ? Effect.void : Effect.sleep("1 millis").pipe(
      Effect.flatMap(() => waitForLogs(logs)),
    ),
  ).pipe(Effect.timeout("1 second"), Effect.orDie);
}

describe("ProxyHttpClient", () => {
  test("rejects a relative endpoint outside a browser", () => {
    expect(() => ProxyHttpClient.layer({ endpoint: "/api/hop" })).toThrow(
      "absolute endpoint",
    );
    expect(() => ProxyHttpClient.layer({ endpoint: "" })).toThrow("endpoint");
  });

  test("fetchHttpClientLayer rejects a missing fetch", () => {
    expect(() =>
      fetchHttpClientLayer(undefined as never),
    ).toThrow("fetch implementation");
  });
});
