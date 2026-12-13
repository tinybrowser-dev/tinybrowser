import { afterEach } from "bun:test";

import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as ManagedRuntime from "effect/ManagedRuntime";

import {
  Network,
  TinyBrowser,
  WasmModule,
  Wasi,
  type FetchOutcome,
  type Instantiate,
  type NetworkService,
  type PromptHandler,
  type TinyBrowserOptions,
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

export function hangingNetwork(onAbort: () => void): NetworkService {
  return {
    exchange: (_request, signal) =>
      Effect.callback<FetchOutcome>((resume) => {
        const abort = (): void => {
          onAbort();
          resume(Effect.succeed({ tag: "err", val: "cancelled" }));
        };
        if (signal.aborted) {
          abort();
          return;
        }
        signal.addEventListener("abort", abort, { once: true });
        return Effect.sync(() => {
          signal.removeEventListener("abort", abort);
        });
      }),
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
  onAbort: () => void,
): NetworkService {
  return {
    exchange: (_request, signal) =>
      Effect.callback<FetchOutcome>((resume) => {
        const resolve = (outcome: FetchOutcome): void => {
          resume(Effect.succeed(outcome));
        };
        const timer = setTimeout(() => resolve(okOutcome()), delayMs);
        const abort = (): void => {
          clearTimeout(timer);
          onAbort();
          resolve({ tag: "err", val: "cancelled" });
        };
        if (signal.aborted) {
          abort();
          return;
        }
        signal.addEventListener("abort", abort, { once: true });
        return Effect.sync(() => {
          clearTimeout(timer);
          signal.removeEventListener("abort", abort);
        });
      }),
  };
}

export interface CreateBrowserOptions
  extends Omit<TinyBrowserOptions, "instantiate"> {
  network?: NetworkService;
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
  const { network, ...engineOptions } = options;
  const engine: TinyBrowserOptions = { instantiate, ...engineOptions };
  const layer = TinyBrowser.layer(engine).pipe(
    Layer.provide(WasmModule.layerLoader(unusedModuleLoader)),
    Layer.provide(Layer.succeed(Network, network ?? immediateNetwork())),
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
