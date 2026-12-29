import { spawnSync } from "node:child_process";
import {
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";

const PACKAGE_DIR = resolve(import.meta.dirname, "..");
const DIST_DIR = join(PACKAGE_DIR, "dist");
const REQUIRED_DIST_FILES = [
  "index.js",
  "promise/index.js",
  "promise/node.js",
  "wasi-entry.js",
];

function resolvePackageRoot(specifier: string): string {
  const requireFromPackage = createRequire(join(PACKAGE_DIR, "package.json"));
  return dirname(requireFromPackage.resolve(`${specifier}/package.json`));
}

for (const relativePath of REQUIRED_DIST_FILES) {
  const fullPath = join(DIST_DIR, relativePath);
  if (!existsSync(fullPath)) {
    throw new Error(
      `check-browser-bundle: missing ${fullPath}; build packages/wasm declarations first`,
    );
  }
}

const workdir = mkdtempSync(join(tmpdir(), "tinybrowser-wasm-browser-bundle-"));
try {
  const nodeModulesDir = join(workdir, "node_modules");
  const wasmScopeDir = join(nodeModulesDir, "@tinybrowser");
  const wasmTargetDir = join(wasmScopeDir, "wasm");
  mkdirSync(wasmTargetDir, { recursive: true });

  cpSync(join(PACKAGE_DIR, "package.json"), join(wasmTargetDir, "package.json"));
  cpSync(DIST_DIR, join(wasmTargetDir, "dist"), { recursive: true });
  symlinkSync(resolvePackageRoot("effect"), join(nodeModulesDir, "effect"), "dir");

  const entryPath = join(workdir, "entry.ts");
  const outDir = join(workdir, "out");
  writeFileSync(
    entryPath,
    [
      'export * as core from "@tinybrowser/wasm";',
      'export * as promise from "@tinybrowser/wasm/promise";',
      'export * as wasi from "@tinybrowser/wasm/wasi";',
      "",
    ].join("\n"),
  );

  const result = spawnSync(
    "bun",
    ["build", entryPath, "--target=browser", `--outdir=${outDir}`],
    { cwd: workdir, encoding: "utf8" },
  );
  if (result.status !== 0) {
    process.stderr.write(result.stdout);
    process.stderr.write(result.stderr);
    throw new Error(
      `check-browser-bundle: bun build --target=browser failed with status ${String(result.status)}`,
    );
  }

  const combinedOutput = `${result.stdout}\n${result.stderr}`;
  if (combinedOutput.includes("Browser polyfill for module")) {
    process.stderr.write(combinedOutput);
    throw new Error(
      "check-browser-bundle: browser bundle pulled in a Node builtin polyfill",
    );
  }

  const bundleText = readFileSync(join(outDir, "entry.js"), "utf8");
  const forbidden = ["@effect/platform-node", 'from "node:', "from 'node:"];
  for (const token of forbidden) {
    if (bundleText.includes(token)) {
      throw new Error(
        `check-browser-bundle: browser bundle contains forbidden reference ${token}`,
      );
    }
  }

  console.log(
    `check-browser-bundle: ok (${bundleText.length} bytes, no Node imports)`,
  );
} finally {
  rmSync(workdir, { recursive: true, force: true });
}
