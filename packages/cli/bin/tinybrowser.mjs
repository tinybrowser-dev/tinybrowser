#!/usr/bin/env node
import { spawn } from "node:child_process";
import { readFileSync } from "node:fs";
import {
  chmod,
  mkdir,
  mkdtemp,
  readFile,
  rename,
  rm,
  stat,
  writeFile,
} from "node:fs/promises";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";

import {
  cachePathFor,
  detectTarget,
  parseSha256Sums,
  verifySha256,
} from "./lib.mjs";

const REPO = "tinybrowser-dev/tinybrowser";
const RELEASE_BASE = `https://github.com/${REPO}/releases/download`;
const PINNED_VERSION = JSON.parse(
  readFileSync(new URL("../package.json", import.meta.url), "utf8"),
).version;
const VERSION_PATTERN = /^[0-9A-Za-z][0-9A-Za-z._+-]*$/;
const nodeRequire = createRequire(import.meta.url);

function resolveVersion(env) {
  const raw = env.TINYBROWSER_VERSION;
  if (!raw) {
    return PINNED_VERSION;
  }
  const version = raw.trim().replace(/^v/, "");
  if (!VERSION_PATTERN.test(version) || version.includes("..")) {
    throw new Error(`invalid TINYBROWSER_VERSION: ${raw}`);
  }
  return version;
}

async function isFile(path) {
  try {
    return (await stat(path)).isFile();
  } catch {
    return false;
  }
}

async function resolveOptionalBinary(descriptor, version) {
  try {
    const packageJsonPath = nodeRequire.resolve(
      `${descriptor.packageName}/package.json`,
    );
    const pkg = JSON.parse(await readFile(packageJsonPath, "utf8"));
    if (pkg.version !== version) {
      return null;
    }
    const binaryPath = join(
      dirname(packageJsonPath),
      "bin",
      descriptor.binaryName,
    );
    return (await isFile(binaryPath)) ? binaryPath : null;
  } catch {
    return null;
  }
}

async function download(url, destination) {
  const response = await fetch(url, { redirect: "follow" });
  if (!response.ok) {
    throw new Error(`failed to download ${url}: HTTP ${response.status}`);
  }
  await writeFile(destination, Buffer.from(await response.arrayBuffer()));
}

function run(command, args) {
  return new Promise((resolve, reject) => {
    const child = spawn(command, args, { stdio: "inherit" });
    let finished = false;
    child.once("error", (error) => {
      if (finished) {
        return;
      }
      finished = true;
      reject(error);
    });
    child.once("exit", (code, signal) => {
      if (finished) {
        return;
      }
      finished = true;
      if (code === 0) {
        resolve();
        return;
      }
      reject(
        new Error(
          signal
            ? `${command} failed with signal ${signal}`
            : `${command} failed with exit code ${code}`,
        ),
      );
    });
  });
}

function powerShellQuote(value) {
  return `'${value.replaceAll("'", "''")}'`;
}

async function extractArchive(archivePath, destination, extension) {
  if (extension === "zip") {
    const script =
      `Expand-Archive -LiteralPath ${powerShellQuote(archivePath)} ` +
      `-DestinationPath ${powerShellQuote(destination)} -Force`;
    await run("powershell.exe", [
      "-NoProfile",
      "-NonInteractive",
      "-Command",
      script,
    ]);
    return;
  }
  await run("tar", ["-xzf", archivePath, "-C", destination]);
}

async function ensureCachedBinary({ version, descriptor, env }) {
  const { triple, archiveExtension, binaryName } = descriptor;
  const cachedBinary = cachePathFor({
    version,
    target: triple,
    binaryName,
    env,
  });
  if (await isFile(cachedBinary)) {
    return cachedBinary;
  }

  const targetDir = dirname(cachedBinary);
  const versionDir = dirname(targetDir);
  await mkdir(versionDir, { recursive: true });
  const tempDir = await mkdtemp(join(versionDir, ".tmp-"));
  const archiveName = `tinybrowser-${version}-${triple}.${archiveExtension}`;
  const releaseUrl = `${RELEASE_BASE}/v${version}`;

  try {
    const archivePath = join(tempDir, archiveName);
    const sumsPath = join(tempDir, "sha256sums.txt");
    process.stderr.write(
      `Downloading tinybrowser ${version} (${triple})...\n`,
    );
    await download(`${releaseUrl}/${archiveName}`, archivePath);
    await download(`${releaseUrl}/sha256sums.txt`, sumsPath);

    const sums = parseSha256Sums(await readFile(sumsPath, "utf8"));
    verifySha256(await readFile(archivePath), sums, archiveName);

    await extractArchive(archivePath, tempDir, archiveExtension);
    const extractedBinary = join(
      tempDir,
      `tinybrowser-${version}-${triple}`,
      binaryName,
    );
    if (!(await isFile(extractedBinary))) {
      throw new Error(
        `archive ${archiveName} did not contain tinybrowser-${version}-${triple}/${binaryName}`,
      );
    }
    await chmod(extractedBinary, 0o755);

    const payloadDir = join(tempDir, "payload");
    await mkdir(payloadDir);
    await rename(extractedBinary, join(payloadDir, binaryName));
    try {
      await rename(payloadDir, targetDir);
    } catch (error) {
      if (!(await isFile(cachedBinary))) {
        throw error;
      }
    }
    return cachedBinary;
  } finally {
    await rm(tempDir, { recursive: true, force: true });
  }
}

function runBinary(binary, args) {
  return new Promise((resolve, reject) => {
    const child = spawn(binary, args, { stdio: "inherit" });
    const signals = ["SIGINT", "SIGTERM", "SIGHUP"];
    const handlers = new Map();
    for (const signal of signals) {
      const handler = () => {
        try {
          child.kill(signal);
        } catch {
          return;
        }
      };
      handlers.set(signal, handler);
      process.on(signal, handler);
    }

    let finished = false;
    const cleanup = () => {
      for (const [signal, handler] of handlers) {
        process.off(signal, handler);
      }
    };
    const finish = () => {
      if (finished) {
        return false;
      }
      finished = true;
      cleanup();
      return true;
    };

    child.once("error", (error) => {
      if (!finish()) {
        return;
      }
      reject(new Error(`failed to run ${binary}: ${error.message}`));
    });
    child.once("exit", (code, signal) => {
      if (!finish()) {
        return;
      }
      if (signal && process.platform !== "win32") {
        process.exitCode = 1;
        process.kill(process.pid, signal);
        return;
      }
      process.exitCode = signal ? 1 : (code ?? 1);
      resolve();
    });
  });
}

async function main() {
  const env = process.env;
  const args = process.argv.slice(2);
  if (env.TINYBROWSER_BINARY) {
    await runBinary(env.TINYBROWSER_BINARY, args);
    return;
  }
  const version = resolveVersion(env);
  const descriptor = detectTarget(process.platform, process.arch, env);
  const optionalBinary =
    version === PINNED_VERSION
      ? await resolveOptionalBinary(descriptor, version)
      : null;
  const binary =
    optionalBinary ??
    (await ensureCachedBinary({ version, descriptor, env }));
  await runBinary(binary, args);
}

main().catch((error) => {
  process.stderr.write(
    `tinybrowser: ${error instanceof Error ? error.message : String(error)}\n`,
  );
  process.exitCode = 1;
});
