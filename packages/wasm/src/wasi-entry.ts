export {
  createMinimalWasi,
  WASI_IMPORT_NAMES,
  WasiExitError,
} from "./wasi.js";
export type { MinimalWasiOptions, WasiImports } from "./wasi.js";

export const coreWasmUrl = new URL(
  "./wasm/tinybrowser.core.wasm",
  import.meta.url,
);
