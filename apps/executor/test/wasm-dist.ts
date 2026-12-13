import { existsSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

export const WASM_DIST_DIR = fileURLToPath(
  new URL("../../../packages/wasm/dist/", import.meta.url),
);
export const WASM_DIRECTORY = join(WASM_DIST_DIR, "wasm");

const REQUIRED = [
  join(WASM_DIST_DIR, "index.js"),
  join(WASM_DIRECTORY, "tinybrowser.js"),
  join(WASM_DIRECTORY, "tinybrowser.core.wasm"),
] as const;

const missing = REQUIRED.filter((file) => !existsSync(file));
export const HAS_WASM_DIST = missing.length === 0;

if (process.env.TINYBROWSER_REQUIRE_WASM_DIST === "1" && !HAS_WASM_DIST) {
  throw new Error(
    `TINYBROWSER_REQUIRE_WASM_DIST=1 but the wasm dist is incomplete: ${missing.join(
      ", ",
    )}. Run bun run build in packages/wasm.`,
  );
}
