import { execFileSync } from "node:child_process";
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
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const PACKAGE_DIR = resolve(import.meta.dirname, "..");
const REPO_DIR = resolve(PACKAGE_DIR, "../..");
const DIST_DIR = join(PACKAGE_DIR, "dist");
const WASM_DIR = join(DIST_DIR, "wasm");
const DEFAULT_COMPONENT = join(
  REPO_DIR,
  "target/wasm32-wasip2/release/tinybrowser_wasm.wasm",
);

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
    let componentArtifact = componentPath;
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
      componentArtifact = optimized;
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
    cpSync(componentArtifact, join(WASM_DIR, "tinybrowser.component.wasm"));

    const entryPath = join(WASM_DIR, "tinybrowser.js");
    const entrySource = readFileSync(entryPath, "utf8");
    const brokenFallback =
      'if (typeof FinalizationRegistry > "u") return { unregister() {} };';
    if (entrySource.includes(brokenFallback)) {
      writeFileSync(
        entryPath,
        entrySource.replace(
          brokenFallback,
          'if (typeof FinalizationRegistry > "u") return { register() {}, unregister() {} };',
        ),
      );
    }

    for (const coreModule of coreModules) {
      writeFileSync(
        join(WASM_DIR, `${coreModule}.d.ts`),
        WASM_MODULE_DECLARATION,
      );
    }

    const entrySize = statSync(join(WASM_DIR, "tinybrowser.js")).size;
    const coreSize = statSync(join(WASM_DIR, "tinybrowser.core.wasm")).size;
    const componentSize = statSync(
      join(WASM_DIR, "tinybrowser.component.wasm"),
    ).size;
    const auxModules = coreModules.filter(
      (name) => name !== "tinybrowser.core.wasm",
    );
    console.log(
      `build-wasm: wasm ready (entry ${sizeLabel(entrySize)}, core ${sizeLabel(coreSize)}, component ${sizeLabel(componentSize)}, aux ${auxModules.length})`,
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
