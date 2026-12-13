import { defineConfig } from "vitest/config";
import type { Plugin } from "vitest/config";

const wasmModule: Plugin = {
  name: "executor-wasm-module",
  enforce: "pre",
  load(id) {
    if (!id.endsWith(".wasm")) return undefined;
    return `import { readFile } from "node:fs/promises";

const bytes = await readFile(${JSON.stringify(id)});

export default await WebAssembly.compile(bytes);
`;
  },
};

export default defineConfig({
  plugins: [wasmModule],
  test: {
    include: ["test/**/*.test.ts"],
    testTimeout: 30_000,
  },
});
