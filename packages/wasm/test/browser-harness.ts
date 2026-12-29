import { afterEach } from "vitest";

import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as ManagedRuntime from "effect/ManagedRuntime";
import type * as Scope from "effect/Scope";

import {
  MemoryFileSystem,
  Network,
  TinyBrowser,
  TinyBrowserError,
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
  TinyBrowserService,
  WebSocketConnect,
} from "../src/index.js";
import { createTinyBrowserFromLayer } from "../src/promise/index.js";
import type { TinyBrowserPromise } from "../src/promise/index.js";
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
  extends Omit<TinyBrowserOptions, "instantiate" | "loadFonts"> {
  loadFonts?: () => Promise<ReadonlyArray<Uint8Array>>;
  network?: NetworkService;
  webSocket?: WebSocketConnect;
  files?: Readonly<Record<string, Uint8Array>>;
}

export interface CreateEffectBrowserOptions
  extends Omit<TinyBrowserOptions, "instantiate"> {
  network?: NetworkService;
  webSocket?: WebSocketConnect;
  files?: Readonly<Record<string, Uint8Array>>;
}

const closers: Array<() => Promise<void>> = [];

afterEach(async () => {
  for (const close of closers.splice(0)) {
    await close();
  }
});

export function buildBrowserLayer(
  instantiate: Instantiate,
  options: CreateEffectBrowserOptions = {},
): Layer.Layer<TinyBrowser, TinyBrowserError> {
  const { network, webSocket, files, ...engineOptions } = options;
  const engine: TinyBrowserOptions = { instantiate, ...engineOptions };
  return TinyBrowser.layer(engine).pipe(
    Layer.provide(WasmModule.layerLoader(unusedModuleLoader)),
    Layer.provide(Layer.succeed(Network, network ?? immediateNetwork())),
    Layer.provide(WebSocketFactory.layer(webSocket ?? headerWebSocket)),
    Layer.provide(MemoryFileSystem.layer(files ?? {})),
    Layer.provide(Wasi.layer()),
  );
}

export async function launchBrowser(
  instantiate: Instantiate,
  options: CreateBrowserOptions = {},
): Promise<TinyBrowserPromise> {
  const { loadFonts, ...rest } = options;
  const loadFontsEffect =
    loadFonts === undefined
      ? undefined
      : Effect.tryPromise({
          try: () => loadFonts(),
          catch: (cause) =>
            new TinyBrowserError({
              message: `failed to load fonts: ${String(cause)}`,
            }),
        });
  const layer = buildBrowserLayer(instantiate, {
    ...rest,
    ...(loadFontsEffect === undefined ? {} : { loadFonts: loadFontsEffect }),
  });
  const browser = await createTinyBrowserFromLayer(layer);
  closers.push(() => browser.close());
  return browser;
}

export async function createBrowser(
  scenario: MockScenario = {},
  options: CreateBrowserOptions = {},
): Promise<{
  browser: TinyBrowserPromise;
  module: ReturnType<typeof createMockModule>;
}> {
  const module = createMockModule(scenario);
  const browser = await launchBrowser(module.instantiate, options);
  return { browser, module };
}

export function runWithEffectBrowser<A, E>(
  scenario: MockScenario,
  program: (
    browser: TinyBrowserService,
    module: ReturnType<typeof createMockModule>,
  ) => Effect.Effect<A, E, Scope.Scope>,
  options: CreateEffectBrowserOptions = {},
): Promise<A> {
  const module = createMockModule(scenario);
  const layer = buildBrowserLayer(module.instantiate, options);
  const runtime = ManagedRuntime.make(layer);
  closers.push(() => runtime.dispose());
  return runtime.runPromise(
    Effect.scoped(
      Effect.flatMap(TinyBrowser, (browser) => program(browser, module)),
    ),
  );
}
