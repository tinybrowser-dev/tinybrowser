import { afterEach, describe, expect, test } from "bun:test";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { createFetchTransport } from "../src/index";
import type { FetchOutcome, FetchRequest, Transport } from "../src/index";
import {
  createBrowserModuleLoader,
  createBrowserWasi,
  createProxyTransport,
} from "../src/browser";
import {
  createNodeModuleLoader,
  createNodeTransport,
  createNodeWasi,
  loadNodeWasmModule,
} from "../src/node";
import {
  CORE_MODULE_NAMES,
  createWorkersModuleLoader,
  createWorkersModules,
  createWorkersTransport,
  createWorkersWasi,
  instantiateWorkers,
} from "../src/workers";
import { createMockModule } from "./mock-engine";

const MINIMAL_WASM = new Uint8Array([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]);

const temporaryDirectories: string[] = [];

afterEach(async () => {
  for (const directory of temporaryDirectories.splice(0)) {
    await rm(directory, { recursive: true, force: true });
  }
});

function okOutcome(): FetchOutcome {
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

function immediateTransport(): Transport {
  return { exchange: async () => okOutcome() };
}

function request(overrides: Partial<FetchRequest> = {}): FetchRequest {
  return {
    id: 1n,
    owner: 1n,
    method: "GET",
    url: "https://example.com/",
    headers: [],
    maxBodyBytes: 1024n,
    ...overrides,
  };
}

describe("runtime entries", () => {
  test("browser loader resolves assets against an explicit base and compiles them", async () => {
    const requested: string[] = [];
    const loader = createBrowserModuleLoader({
      baseUrl: "https://cdn.example/assets/",
      fetch: async (url) => {
        requested.push(url);
        return new Response(MINIMAL_WASM, {
          headers: { "content-type": "application/wasm" },
        });
      },
    });

    const module = await loader("tinybrowser.core.wasm");
    expect(module).toBeInstanceOf(WebAssembly.Module);
    expect(requested).toEqual([
      "https://cdn.example/assets/tinybrowser.core.wasm",
    ]);
  });

  test("browser loader rejects a non-ok asset response", async () => {
    const loader = createBrowserModuleLoader({
      baseUrl: new URL("https://cdn.example/assets/"),
      fetch: async () => new Response("missing", { status: 404 }),
    });

    await expect(loader("tinybrowser.core.wasm")).rejects.toThrow("HTTP 404");
  });

  test("node loader reads the core and companion modules from one directory", async () => {
    const directory = await mkdtemp(join(tmpdir(), "tinybrowser-wasm-test-"));
    temporaryDirectories.push(directory);
    await writeFile(join(directory, "tinybrowser.core.wasm"), MINIMAL_WASM);
    await writeFile(join(directory, "tinybrowser.core2.wasm"), MINIMAL_WASM);

    const loader = createNodeModuleLoader(join(directory, "tinybrowser.core.wasm"));
    expect(await loader("tinybrowser.core.wasm")).toBeInstanceOf(
      WebAssembly.Module,
    );
    expect(await loader("tinybrowser.core2.wasm")).toBeInstanceOf(
      WebAssembly.Module,
    );

    const direct = await loadNodeWasmModule(
      new URL(`file://${join(directory, "tinybrowser.core.wasm")}`),
    );
    expect(direct).toBeInstanceOf(WebAssembly.Module);
  });

  test("workers module names map the three core modules", () => {
    const core = new WebAssembly.Module(MINIMAL_WASM);
    const core2 = new WebAssembly.Module(MINIMAL_WASM);
    const core3 = new WebAssembly.Module(MINIMAL_WASM);

    expect(createWorkersModules({ core, core2, core3 })).toEqual({
      "tinybrowser.core.wasm": core,
      "tinybrowser.core2.wasm": core2,
      "tinybrowser.core3.wasm": core3,
    });
    expect(CORE_MODULE_NAMES).toEqual({
      core: "tinybrowser.core.wasm",
      core2: "tinybrowser.core2.wasm",
      core3: "tinybrowser.core3.wasm",
    });
  });

  test("workers loader resolves core and auxiliary modules synchronously", () => {
    const core = new WebAssembly.Module(MINIMAL_WASM);
    const auxiliary = new WebAssembly.Module(MINIMAL_WASM);
    const loader = createWorkersModuleLoader(core, {
      "tinybrowser.core2.wasm": auxiliary,
    });

    expect(loader("tinybrowser.core.wasm")).toBe(core);
    expect(loader("tinybrowser.core2.wasm")).toBe(auxiliary);
    expect(() => loader("tinybrowser.core3.wasm")).toThrow(
      "missing Wasm module tinybrowser.core3.wasm",
    );
  });

  test("workers transport strips Cloudflare headers by default", async () => {
    let init: RequestInit | undefined;
    const transport = createWorkersTransport({
      fetch: async (_url, next) => {
        init = next;
        return new Response("ok");
      },
    });

    await transport.exchange(
      request({
        headers: [
          { name: "cf-connecting-ip", value: "203.0.113.7" },
          { name: "accept", value: "text/html" },
        ],
      }),
      new AbortController().signal,
    );

    expect([...new Headers(init?.headers).keys()]).toEqual(["accept"]);
  });

  test("node transport uses the injected fetch implementation", async () => {
    let url = "";
    const transport = createNodeTransport({
      fetch: async (input) => {
        url = input;
        return new Response(new Uint8Array(0));
      },
    });

    expect(
      await transport.exchange(request(), new AbortController().signal),
    ).toEqual(okOutcome());
    expect(url).toBe("https://example.com/");
  });

  test("WASI factories expose all interfaces and honour injected clocks", () => {
    const nodeWasi = createNodeWasi({ environment: { HOME: "/tmp" } });
    const workersWasi = createWorkersWasi();
    const browserWasi = createBrowserWasi({
      nowMs: () => 1_000,
      monotonicNs: () => 7n,
    });

    for (const wasi of [nodeWasi, workersWasi, browserWasi]) {
      expect(Object.keys(wasi)).toHaveLength(19);
    }

    const wall = browserWasi["wasi:clocks/wall-clock"];
    const monotonic = browserWasi["wasi:clocks/monotonic-clock"];
    expect(typeof wall?.["now"]).toBe("function");
    expect(typeof monotonic?.["now"]).toBe("function");
    expect(
      (monotonic?.["now"] as () => bigint)(),
    ).toBe(7n);
  });

  test("proxy transport is re-exported from the browser entry point", () => {
    expect(typeof createProxyTransport).toBe("function");
    expect(typeof createFetchTransport).toBe("function");
  });

  test("instantiateWorkers builds a browser from a core module source", async () => {
    const module = createMockModule();
    const browser = await instantiateWorkers({
      instantiate: module.instantiate,
      coreModule: new WebAssembly.Module(MINIMAL_WASM),
      transport: immediateTransport(),
    });
    const context = browser.createUserContext();
    const tab = context.createTab();

    const result = await tab.navigate("https://example.com/");

    expect(result.reason).toBe("load");
    expect(module.state.contexts).toHaveLength(1);
    browser.dispose();
  });

  test("instantiateWorkers accepts a module map and a custom loader", async () => {
    const fromModules = await instantiateWorkers({
      instantiate: createMockModule().instantiate,
      modules: { "tinybrowser.core.wasm": new WebAssembly.Module(MINIMAL_WASM) },
      transport: immediateTransport(),
    });
    fromModules.dispose();

    const module = createMockModule();
    const fromLoader = await instantiateWorkers({
      instantiate: module.instantiate,
      module: () => new WebAssembly.Module(MINIMAL_WASM),
      transport: immediateTransport(),
    });
    fromLoader.dispose();
  });
});
