import { createHash } from "node:crypto";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";

const BUILD_FROM_SOURCE =
  "https://github.com/tinybrowser-dev/tinybrowser#building-from-source";

const ARM64 = new Set(["arm64", "aarch64"]);

function describeTarget({
  packageName,
  os,
  cpu,
  triple,
  archiveExtension,
  binaryName,
  label,
}) {
  return Object.freeze({
    packageName,
    os,
    cpu,
    triple,
    archiveExtension,
    binaryName,
    label,
  });
}

export const PLATFORM_TARGETS = Object.freeze([
  describeTarget({
    packageName: "@tinybrowser/cli-linux-x64",
    os: "linux",
    cpu: "x64",
    triple: "x86_64-unknown-linux-musl",
    archiveExtension: "tar.gz",
    binaryName: "tinybrowser",
    label: "Linux x64",
  }),
  describeTarget({
    packageName: "@tinybrowser/cli-win32-x64",
    os: "win32",
    cpu: "x64",
    triple: "x86_64-pc-windows-msvc",
    archiveExtension: "zip",
    binaryName: "tinybrowser.exe",
    label: "Windows x64",
  }),
  describeTarget({
    packageName: "@tinybrowser/cli-android-arm64",
    os: "android",
    cpu: "arm64",
    triple: "aarch64-linux-android",
    archiveExtension: "tar.gz",
    binaryName: "tinybrowser",
    label: "Android/Termux arm64",
  }),
]);

export function detectTarget(
  platform = process.platform,
  arch = process.arch,
  env = process.env,
) {
  const termux =
    platform === "linux" && ARM64.has(arch) && Boolean(env.TERMUX_VERSION);
  const resolvedPlatform =
    platform === "android" || termux ? "android" : platform;
  const resolvedCpu = ARM64.has(arch) ? "arm64" : arch;
  const target = PLATFORM_TARGETS.find(
    (candidate) =>
      candidate.os === resolvedPlatform && candidate.cpu === resolvedCpu,
  );
  if (target) {
    return target;
  }
  const supported = PLATFORM_TARGETS.map((candidate) => candidate.label).join(
    ", ",
  );
  throw new Error(
    `no prebuilt tinybrowser binary for ${platform}/${arch} ` +
      `(supported: ${supported}). ` +
      `Build from source: ${BUILD_FROM_SOURCE}`,
  );
}

export function parseSha256Sums(text) {
  const sums = new Map();
  for (const rawLine of text.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line) {
      continue;
    }
    const match = /^([0-9a-fA-F]{64})\s+\*?(.+)$/.exec(line);
    if (!match) {
      continue;
    }
    sums.set(match[2].trim(), match[1].toLowerCase());
  }
  return sums;
}

export function verifySha256(data, sums, filename) {
  const expected = sums.get(filename);
  if (!expected) {
    throw new Error(`checksum entry not found for ${filename}`);
  }
  const actual = createHash("sha256").update(data).digest("hex");
  if (actual !== expected) {
    throw new Error(
      `checksum mismatch for ${filename} (expected ${expected}, got ${actual})`,
    );
  }
  return actual;
}

export function cachePathFor({
  version,
  target,
  binaryName,
  platform = process.platform,
  env = process.env,
  home = homedir(),
}) {
  const cacheRoot =
    platform === "win32"
      ? env.LOCALAPPDATA || tmpdir()
      : env.XDG_CACHE_HOME || join(home, ".cache");
  return join(cacheRoot, "tinybrowser", `v${version}`, target, binaryName);
}
