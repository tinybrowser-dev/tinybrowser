import { execFileSync } from "node:child_process";
import { cpSync, mkdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

const EXECUTOR_MAX_SOURCE_BYTES = 2_000_000;
const APP_DIR = resolve(import.meta.dirname, "..");

function parseOutDir(argv: readonly string[]): string {
  const index = argv.indexOf("--out");
  const value = index >= 0 ? argv[index + 1] : undefined;
  if (value === undefined || value.trim() === "") {
    throw new Error("usage: stage-deploy.ts --out <dir>");
  }
  return resolve(value);
}

interface PackageManifest {
  readonly name: string;
  readonly version: string;
  readonly description?: string;
  readonly dependencies: Record<string, string>;
}

const outDir = parseOutDir(process.argv.slice(2));
const entryPath = join(APP_DIR, "index.ts");
const outEntry = join(outDir, "index.ts");

rmSync(outDir, { recursive: true, force: true });
mkdirSync(outDir, { recursive: true });

execFileSync(
  "bun",
  [
    "build",
    entryPath,
    "--target=browser",
    "--minify",
    "--external=apps",
    "--external=apps/*",
    "--external=@tinybrowser/wasm/dist/wasm/*.wasm",
    `--outfile=${outEntry}`,
  ],
  { stdio: "inherit", cwd: APP_DIR },
);

const bundledBytes = statSync(outEntry).size;
if (bundledBytes > EXECUTOR_MAX_SOURCE_BYTES) {
  throw new Error(
    `stage-deploy: bundled index.ts is ${bundledBytes} bytes (limit ${EXECUTOR_MAX_SOURCE_BYTES})`,
  );
}

const manifest = JSON.parse(
  readFileSync(join(APP_DIR, "package.json"), "utf8"),
) as PackageManifest;
const appsVersion = manifest.dependencies["apps"];
const wasmRange = manifest.dependencies["@tinybrowser/wasm"];
if (appsVersion === undefined || wasmRange === undefined) {
  throw new Error("stage-deploy: apps/executor/package.json must declare apps and @tinybrowser/wasm");
}

const stagedManifest = {
  name: manifest.name,
  version: manifest.version,
  ...(manifest.description === undefined ? {} : { description: manifest.description }),
  private: true,
  type: "module",
  dependencies: {
    apps: appsVersion,
    "@tinybrowser/wasm": wasmRange,
  },
};
writeFileSync(
  join(outDir, "package.json"),
  `${JSON.stringify(stagedManifest, null, 2)}\n`,
);

for (const asset of ["migrations", "skills", "README.md"]) {
  cpSync(join(APP_DIR, asset), join(outDir, asset), { recursive: true });
}

console.log(
  `stage-deploy: ready in ${outDir} (index.ts ${(bundledBytes / 1024).toFixed(1)} KiB, no effect dep)`,
);
