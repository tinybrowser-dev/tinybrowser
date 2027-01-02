import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const PACKAGE_DIR = resolve(import.meta.dirname, "..");
const REPO_DIR = resolve(PACKAGE_DIR, "../..");
const DIST_DIR = join(PACKAGE_DIR, "dist");
const WASM_DIR = join(DIST_DIR, "wasm");
const DEFAULT_COMPONENT = join(
  REPO_DIR,
  "target/wasm32-wasip2/release/tinybrowser_wasm.wasm",
);

const ALLOWED_WASI_IMPORTS = new Set([
  "wasi:cli/environment#get-environment",
  "wasi:cli/exit#exit",
  "wasi:cli/exit#exit-with-code",
  "wasi:cli/stderr#get-stderr",
  "wasi:cli/stdin#get-stdin",
  "wasi:cli/stdout#get-stdout",
  "wasi:cli/terminal-input#[resource-drop]terminal-input",
  "wasi:cli/terminal-output#[resource-drop]terminal-output",
  "wasi:cli/terminal-stderr#get-terminal-stderr",
  "wasi:cli/terminal-stdin#get-terminal-stdin",
  "wasi:cli/terminal-stdout#get-terminal-stdout",
  "wasi:clocks/monotonic-clock#now",
  "wasi:clocks/monotonic-clock#subscribe-duration",
  "wasi:clocks/wall-clock#now",
  "wasi:filesystem/preopens#get-directories",
  "wasi:filesystem/types#[method]descriptor.append-via-stream",
  "wasi:filesystem/types#[method]descriptor.get-flags",
  "wasi:filesystem/types#[method]descriptor.metadata-hash",
  "wasi:filesystem/types#[method]descriptor.metadata-hash-at",
  "wasi:filesystem/types#[method]descriptor.open-at",
  "wasi:filesystem/types#[method]descriptor.read-via-stream",
  "wasi:filesystem/types#[method]descriptor.stat",
  "wasi:filesystem/types#[method]descriptor.stat-at",
  "wasi:filesystem/types#[method]descriptor.write-via-stream",
  "wasi:filesystem/types#[resource-drop]descriptor",
  "wasi:io/error#[resource-drop]error",
  "wasi:io/poll#[method]pollable.block",
  "wasi:io/poll#[resource-drop]pollable",
  "wasi:io/poll#poll",
  "wasi:io/streams#[method]input-stream.read",
  "wasi:io/streams#[method]input-stream.subscribe",
  "wasi:io/streams#[method]output-stream.blocking-flush",
  "wasi:io/streams#[method]output-stream.check-write",
  "wasi:io/streams#[method]output-stream.subscribe",
  "wasi:io/streams#[method]output-stream.write",
  "wasi:io/streams#[resource-drop]input-stream",
  "wasi:io/streams#[resource-drop]output-stream",
  "wasi:random/insecure-seed#insecure-seed",
  "wasi:random/random#get-random-bytes",
  "wasi:random/random#get-random-u64",
]);

function stripWasiVersion(moduleName: string): string {
  const at = moduleName.indexOf("@");
  return at >= 0 ? moduleName.slice(0, at) : moduleName;
}

function verifyCoreWasmSurface(corePath: string): void {
  const module = new WebAssembly.Module(readFileSync(corePath));
  const imports = WebAssembly.Module.imports(module);
  const nonFunctionImports = imports.filter((entry) => entry.kind !== "function");
  if (nonFunctionImports.length > 0) {
    throw new Error(
      `build-wasm: unexpected non-function imports in core wasm: ${nonFunctionImports.map((entry) => `${entry.module}#${entry.name} (${entry.kind})`).join(", ")}`,
    );
  }
  const unexpectedWasi = imports
    .filter((entry) => entry.module.startsWith("wasi:"))
    .map((entry) => `${stripWasiVersion(entry.module)}#${entry.name}`)
    .filter((key) => !ALLOWED_WASI_IMPORTS.has(key));
  if (unexpectedWasi.length > 0) {
    throw new Error(
      `build-wasm: unexpected WASI imports in core wasm: ${unexpectedWasi.join(", ")}`,
    );
  }
  const exportedMemories = WebAssembly.Module.exports(module).filter(
    (entry) => entry.kind === "memory",
  );
  if (exportedMemories.length !== 1) {
    throw new Error(
      `build-wasm: expected 1 exported linear memory in core wasm, found ${exportedMemories.length}`,
    );
  }
}

const UNUSED_PROMISING_WRAPPER =
  /try \{\s*guardCannotLeave\(_jcoThreadLookupContext, 0, WebAssembly\.promising\(exports1(?:\.cabi_realloc|\["cabi_post_[^"]+"\])\), ![01]\);\s*\} catch \{\}/g;

// https://github.com/bytecodealliance/jco — jco builds a suspending wrapper for every clean-up export and drops the result, which costs about 9 ms each at every instantiation.
function withoutUnusedWrappers(source: string): string {
  const stripped = source.replaceAll(UNUSED_PROMISING_WRAPPER, "");
  if (stripped === source) {
    throw new Error(
      "build-wasm: jco's unused clean-up wrappers were not found; update or remove withoutUnusedWrappers",
    );
  }
  if (/WebAssembly\.promising\(exports1(?:\.cabi_|\["cabi_)/.test(stripped)) {
    throw new Error(
      "build-wasm: jco still wraps a clean-up export with WebAssembly.promising",
    );
  }
  return stripped;
}

function withWorkingFinalizationFallback(source: string): string {
  return source.replace(
    'if (typeof FinalizationRegistry > "u") return { unregister() {} };',
    'if (typeof FinalizationRegistry > "u") return { register() {}, unregister() {} };',
  );
}

const BUILD_ID_SECTION = "tinybrowser:build-id";

function unsignedLeb128(value: number): number[] {
  const bytes: number[] = [];
  let remaining = value;
  do {
    let byte = remaining & 0x7f;
    remaining >>>= 7;
    if (remaining !== 0) byte |= 0x80;
    bytes.push(byte);
  } while (remaining !== 0);
  return bytes;
}

// https://webassembly.github.io/spec/core/binary/modules.html#custom-section
function customSection(name: string, payload: Uint8Array): Uint8Array {
  const nameBytes = new TextEncoder().encode(name);
  const content = [
    ...unsignedLeb128(nameBytes.byteLength),
    ...nameBytes,
    ...payload,
  ];
  return Uint8Array.from([0x00, ...unsignedLeb128(content.length), ...content]);
}

function stampBuildId(corePath: string): string {
  const core = readFileSync(corePath);
  const existing = WebAssembly.Module.customSections(
    new WebAssembly.Module(core),
    BUILD_ID_SECTION,
  );
  if (existing.length !== 0) {
    throw new Error(`build-wasm: ${corePath} already has a ${BUILD_ID_SECTION} section`);
  }
  const digest = createHash("sha256").update(core).digest();
  writeFileSync(
    corePath,
    Buffer.concat([core, customSection(BUILD_ID_SECTION, digest)]),
  );
  const stamped = WebAssembly.Module.customSections(
    new WebAssembly.Module(readFileSync(corePath)),
    BUILD_ID_SECTION,
  );
  const [section] = stamped;
  if (
    stamped.length !== 1 ||
    section === undefined ||
    !Buffer.from(section).equals(digest)
  ) {
    throw new Error(`build-wasm: ${BUILD_ID_SECTION} section did not round-trip`);
  }
  return digest.toString("hex");
}

function firstExisting(candidates: Array<string | undefined>): string | undefined {
  for (const candidate of candidates) {
    if (candidate !== undefined && existsSync(candidate)) return candidate;
  }
  return undefined;
}

function sizeLabel(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${(bytes / 1024 / 1024).toFixed(2)} MiB`;
}

const configuredComponent = (process.env.TINYBROWSER_WASM_PATH ?? "").trim();
const componentPath = resolve(
  PACKAGE_DIR,
  configuredComponent === "" ? DEFAULT_COMPONENT : configuredComponent,
);
const required = process.env.TINYBROWSER_WASM_REQUIRED === "1";
const optLevel = (process.env.WASM_OPT_LEVEL ?? "-O2").trim();
const skipOpt = new Set(["", "0", "none", "off"]).has(optLevel.toLowerCase());

const jco = firstExisting([
  process.env.JCO_BIN,
  join(PACKAGE_DIR, "node_modules/.bin/jco"),
  join(REPO_DIR, "node_modules/.bin/jco"),
  join(REPO_DIR, "apps/website/node_modules/.bin/jco"),
]);
const wasmOpt = firstExisting([
  process.env.WASM_OPT_BIN,
  join(PACKAGE_DIR, "node_modules/.bin/wasm-opt"),
  join(PACKAGE_DIR, "node_modules/binaryen/bin/wasm-opt"),
  join(REPO_DIR, "node_modules/.bin/wasm-opt"),
  join(REPO_DIR, "node_modules/binaryen/bin/wasm-opt"),
  join(REPO_DIR, "apps/website/node_modules/.bin/wasm-opt"),
  join(REPO_DIR, "apps/website/node_modules/binaryen/bin/wasm-opt"),
]);
if (required && !skipOpt && wasmOpt === undefined) {
  throw new Error(
    "build-wasm: missing wasm-opt while TINYBROWSER_WASM_REQUIRED=1; run `bun install` at the repository root (jco depends on binaryen)",
  );
}
const tsc = firstExisting([
  join(PACKAGE_DIR, "node_modules/.bin/tsc"),
  join(REPO_DIR, "node_modules/.bin/tsc"),
]);

const WASM_MODULE_DECLARATION =
  "declare const wasmModule: WebAssembly.Module;\nexport default wasmModule;\n";

if (tsc === undefined) {
  throw new Error(
    "build-wasm: missing tsc; run `bun install` at the repository root",
  );
}

rmSync(DIST_DIR, { recursive: true, force: true });
mkdirSync(WASM_DIR, { recursive: true });

if (!existsSync(componentPath)) {
  if (required) {
    throw new Error(`build-wasm: missing component at ${componentPath}`);
  }
  console.warn(`build-wasm: missing ${componentPath}`);
  console.warn(
    "  build it with: cargo build -p tinybrowser-wasm --target wasm32-wasip2 --release",
  );
} else if (jco === undefined) {
  if (required) {
    throw new Error("build-wasm: missing jco; run `bun install`");
  }
  console.warn("build-wasm: missing jco; skipping Wasm transpilation");
} else {
  const workDir = mkdtempSync(join(tmpdir(), "tinybrowser-wasm-pkg-"));
  try {
    let transpileInput = componentPath;
    if (!skipOpt && wasmOpt !== undefined) {
      const optimized = join(workDir, "tinybrowser_opt.wasm");
      console.log(`build-wasm: optimizing component with wasm-opt ${optLevel}`);
      execFileSync(
        jco,
        [
          "opt",
          componentPath,
          "-o",
          optimized,
          "--wasm-opt-bin",
          wasmOpt,
          "--",
          optLevel,
          "--all-features",
          "--disable-compact-imports",
          "--strip-debug",
        ],
        { stdio: "inherit" },
      );
      transpileInput = optimized;
    } else if (!skipOpt) {
      console.warn(
        "build-wasm: wasm-opt is unavailable; shipping the unoptimized component",
      );
    }

    const transpiledDir = join(workDir, "transpiled");
    console.log("build-wasm: transpiling component with jco");
    execFileSync(
      jco,
      [
        "transpile",
        transpileInput,
        "-o",
        transpiledDir,
        "--name",
        "tinybrowser",
        "--instantiation",
        "async",
        "--no-wasi-shim",
        "--base64-cutoff",
        "1048576",
      ],
      { stdio: "inherit" },
    );

    const coreModules = readdirSync(transpiledDir).filter(
      (name) => name.startsWith("tinybrowser.core") && name.endsWith(".wasm"),
    );
    const missingCoreModules = [
      "tinybrowser.core.wasm",
      "tinybrowser.core2.wasm",
      "tinybrowser.core3.wasm",
    ].filter((name) => !coreModules.includes(name));
    if (missingCoreModules.length > 0) {
      throw new Error(
        `build-wasm: missing ${missingCoreModules.join(", ")}; got ${coreModules.join(", ")}`,
      );
    }

    cpSync(transpiledDir, WASM_DIR, { recursive: true });

    const entryPath = join(WASM_DIR, "tinybrowser.js");
    writeFileSync(
      entryPath,
      withWorkingFinalizationFallback(
        withoutUnusedWrappers(readFileSync(entryPath, "utf8")),
      ),
    );

    for (const coreModule of coreModules) {
      writeFileSync(
        join(WASM_DIR, `${coreModule}.d.ts`),
        WASM_MODULE_DECLARATION,
      );
    }

    verifyCoreWasmSurface(join(WASM_DIR, "tinybrowser.core.wasm"));
    const buildId = stampBuildId(join(WASM_DIR, "tinybrowser.core.wasm"));
    console.log(`build-wasm: build id ${buildId}`);

    const entrySize = statSync(join(WASM_DIR, "tinybrowser.js")).size;
    const coreSize = statSync(join(WASM_DIR, "tinybrowser.core.wasm")).size;
    const auxModules = coreModules.filter(
      (name) => name !== "tinybrowser.core.wasm",
    );
    console.log(
      `build-wasm: wasm ready (entry ${sizeLabel(entrySize)}, core ${sizeLabel(coreSize)}, aux ${auxModules.length})`,
    );
  } finally {
    rmSync(workDir, { recursive: true, force: true });
  }
}

console.log("build-wasm: compiling TypeScript");
execFileSync(tsc, ["-p", join(PACKAGE_DIR, "tsconfig.build.json")], {
  stdio: "inherit",
  cwd: PACKAGE_DIR,
});
for (const file of ["LICENSE", "NOTICE", "CREDITS.md"]) {
  cpSync(join(REPO_DIR, file), join(PACKAGE_DIR, file));
}
console.log(`build-wasm: ready in ${DIST_DIR}`);
