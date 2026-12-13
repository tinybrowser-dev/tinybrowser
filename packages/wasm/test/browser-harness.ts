import { afterEach } from "vitest";

import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as ManagedRuntime from "effect/ManagedRuntime";

import {
  MemoryFileSystem,
  Network,
  TinyBrowser,
  WasmModule,
  Wasi,
  WebSocketFactory,
  headerWebSocket,
} from "../src/index.js";
import type {
  FetchOutcome,
  Instantiate,
  NetworkService,
  TinyBrowserOptions,
  WebSocketConnect,
} from "../src/index.js";
import { createMockModule, unusedModuleLoader } from "./mock-engine.js";
import type { MockScenario } from "./mock-engine.js";

export function okOutcome(): FetchOutcome {
  return {
    tag: "ok",
    val: {
      status: 200,
      http2: false,
      headers: [],
      body: new Uint8Array(0),
    },
  };
}

export function immediateNetwork(): NetworkService {
  return { exchange: () => Effect.succeed(okOutcome()) };
}

export function hangingNetwork(onInterrupt: () => void): NetworkService {
  return {
    exchange: () =>
      Effect.never.pipe(Effect.onInterrupt(() => Effect.sync(onInterrupt))),
  };
}

export function delayedNetwork(delayMs: number): NetworkService {
  return {
    exchange: () =>
      Effect.promise(
        () =>
          new Promise<FetchOutcome>((resolve) => {
            setTimeout(() => resolve(okOutcome()), delayMs);
          }),
      ),
  };
}

export function abortableDelayedNetwork(
  delayMs: number,
  onInterrupt: () => void,
): NetworkService {
  return {
    exchange: () =>
      Effect.sleep(delayMs).pipe(
        Effect.map(() => okOutcome()),
        Effect.onInterrupt(() => Effect.sync(onInterrupt)),
      ),
  };
}

export interface CreateBrowserOptions
  extends Omit<TinyBrowserOptions, "instantiate"> {
  network?: NetworkService;
  webSocket?: WebSocketConnect;
  files?: Readonly<Record<string, Uint8Array>>;
}

const runtimes: Array<{ dispose(): Promise<void> }> = [];

afterEach(async () => {
  for (const runtime of runtimes.splice(0)) {
    await runtime.dispose();
  }
});

export async function launchBrowser(
  instantiate: Instantiate,
  options: CreateBrowserOptions = {},
): Promise<TinyBrowser> {
  const { network, webSocket, files, ...engineOptions } = options;
  const engine: TinyBrowserOptions = { instantiate, ...engineOptions };
  const layer = TinyBrowser.layer(engine).pipe(
    Layer.provide(WasmModule.layerLoader(unusedModuleLoader)),
    Layer.provide(Layer.succeed(Network, network ?? immediateNetwork())),
    Layer.provide(WebSocketFactory.layer(webSocket ?? headerWebSocket)),
    Layer.provide(MemoryFileSystem.layer(files ?? {})),
    Layer.provide(Wasi.layer()),
  );
  const runtime = ManagedRuntime.make(layer);
  runtimes.push(runtime);
  return runtime.runPromise(TinyBrowser);
}

export async function createBrowser(
  scenario: MockScenario = {},
  options: CreateBrowserOptions = {},
): Promise<{
  browser: TinyBrowser;
  module: ReturnType<typeof createMockModule>;
}> {
  const module = createMockModule(scenario);
  const browser = await launchBrowser(module.instantiate, options);
  return { browser, module };
}
