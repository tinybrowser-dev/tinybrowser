import { defineConfig, mergeConfig } from "vitest/config";

import base from "./vitest.config.ts";

export default mergeConfig(
  base,
  defineConfig({
    test: {
      exclude: [
        "test/live-wasm.test.ts",
        "test/live-playwright.test.ts",
        "test/live-bidi-wasm.test.ts",
      ],
    },
  }),
);
