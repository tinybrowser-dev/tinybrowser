import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  chmodSync,
  copyFileSync,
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
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import {
  PLATFORM_TARGETS,
  cachePathFor,
  detectTarget,
  parseSha256Sums,
  verifySha256,
} from "../bin/lib.mjs";

const LAUNCHER = fileURLToPath(
  new URL("../bin/tinybrowser.mjs", import.meta.url),
);
const LIB = fileURLToPath(new URL("../bin/lib.mjs", import.meta.url));
const CLI_PACKAGE_JSON = fileURLToPath(
  new URL("../package.json", import.meta.url),
);
const PACK_CLI = fileURLToPath(
  new URL("../scripts/pack-cli.mjs", import.meta.url),
);
const CLI_PACKAGE = JSON.parse(readFileSync(CLI_PACKAGE_JSON, "utf8"));
const VERSION = CLI_PACKAGE.version;
const HELLO_SHA256 =
  "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

function targetNamed(packageName) {
  const target = PLATFORM_TARGETS.find(
    (candidate) => candidate.packageName === packageName,
  );
  assert.ok(target, `missing target ${packageName}`);
  return target;
}

function assertTarget(platform, arch, env, packageName) {
  const expected = targetNamed(packageName);
  assert.equal(detectTarget(platform, arch, env), expected);
  assert.deepEqual(detectTarget(platform, arch, env), expected);
}

function hostTarget(t) {
  try {
    return detectTarget(process.platform, process.arch, process.env);
  } catch (error) {
    t.skip(error.message);
    return null;
  }
}

function writeFakeBinary(path, label) {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(
    path,
    [
      "#!/usr/bin/env node",
      `const label = ${JSON.stringify(label)};`,
      "process.stdout.write(JSON.stringify({ label, args: process.argv.slice(2) }));",
      "process.exit(Number(process.env.FAKE_EXIT_CODE ?? '0'));",
      "",
    ].join("\n"),
  );
  chmodSync(path, 0o755);
}

function writeCachedBinary({ cacheHome, version, target, label }) {
  const binaryPath = cachePathFor({
    version,
    target: target.triple,
    binaryName: target.binaryName,
    env: { XDG_CACHE_HOME: cacheHome },
  });
  writeFakeBinary(binaryPath, label);
  return binaryPath;
}

function stageLauncher() {
  const root = mkdtempSync(join(tmpdir(), "tinybrowser-launch-"));
  const launcherDir = join(root, "node_modules", "tinybrowser");
  mkdirSync(join(launcherDir, "bin"), { recursive: true });
  copyFileSync(CLI_PACKAGE_JSON, join(launcherDir, "package.json"));
  copyFileSync(LAUNCHER, join(launcherDir, "bin", "tinybrowser.mjs"));
  copyFileSync(LIB, join(launcherDir, "bin", "lib.mjs"));
  const cacheHome = join(root, "cache");
  mkdirSync(cacheHome, { recursive: true });
  return {
    root,
    cacheHome,
    launcher: join(launcherDir, "bin", "tinybrowser.mjs"),
  };
}

function installOptionalPackage({ root, target, version, label }) {
  const packageDir = join(
    root,
    "node_modules",
    ...target.packageName.split("/"),
  );
  mkdirSync(packageDir, { recursive: true });
  writeFileSync(
    join(packageDir, "package.json"),
    `${JSON.stringify({ name: target.packageName, version }, null, 2)}\n`,
  );
  writeFakeBinary(join(packageDir, "bin", target.binaryName), label);
}

function launcherEnv(extraEnv) {
  const env = { ...process.env };
  delete env.TINYBROWSER_BINARY;
  delete env.TINYBROWSER_VERSION;
  delete env.XDG_CACHE_HOME;
  delete env.LOCALAPPDATA;
  return { ...env, ...extraEnv };
}

function runLauncher(fixture, args, extraEnv = {}) {
  return spawnSync(process.execPath, [fixture.launcher, ...args], {
    encoding: "utf8",
    env: launcherEnv(extraEnv),
  });
}

function extractTarball(tarball, destination) {
  mkdirSync(destination, { recursive: true });
  const result = spawnSync("tar", ["-xzf", tarball, "-C", destination], {
    encoding: "utf8",
  });
  assert.equal(result.status, 0, result.stderr);
  return join(destination, "package");
}

function readJson(path) {
  return JSON.parse(readFileSync(path, "utf8"));
}

function tarballNameFor(packageName, version) {
  return `${packageName.replace("@", "").replace("/", "-")}-${version}.tgz`;
}

test("detectTarget maps Linux x64", () => {
  assertTarget(
    "linux",
    "x64",
    {},
    "@tinybrowser/cli-linux-x64",
  );
});

test("detectTarget maps macOS arm64", () => {
  assertTarget(
    "darwin",
    "arm64",
    {},
    "@tinybrowser/cli-darwin-arm64",
  );
});

test("detectTarget maps Windows x64", () => {
  assertTarget(
    "win32",
    "x64",
    {},
    "@tinybrowser/cli-win32-x64",
  );
});

test("detectTarget maps Android arm64", () => {
  assertTarget(
    "android",
    "arm64",
    {},
    "@tinybrowser/cli-android-arm64",
  );
});

test("detectTarget maps Termux arm64", () => {
  assertTarget(
    "linux",
    "arm64",
    { TERMUX_VERSION: "0.118.3" },
    "@tinybrowser/cli-android-arm64",
  );
});

test("detectTarget ignores TERMUX_VERSION on Linux x64", () => {
  assertTarget(
    "linux",
    "x64",
    { TERMUX_VERSION: "0.118.3" },
    "@tinybrowser/cli-linux-x64",
  );
});

test("PLATFORM_TARGETS lists four frozen, unique targets", () => {
  assert.equal(PLATFORM_TARGETS.length, 4);
  assert.ok(Object.isFrozen(PLATFORM_TARGETS));
  assert.equal(
    new Set(PLATFORM_TARGETS.map((target) => target.packageName)).size,
    4,
  );
  assert.equal(
    new Set(PLATFORM_TARGETS.map((target) => target.triple)).size,
    4,
  );
  for (const target of PLATFORM_TARGETS) {
    assert.ok(Object.isFrozen(target));
    assert.deepEqual(Object.keys(target).sort(), [
      "archiveExtension",
      "binaryName",
      "cpu",
      "label",
      "os",
      "packageName",
      "triple",
    ]);
  }
});

test("detectTarget rejects unsupported platforms with an actionable message", () => {
  const unsupported = [
    ["linux", "arm64"],
    ["linux", "ia32"],
    ["darwin", "x64"],
    ["win32", "arm64"],
    ["android", "x64"],
    ["freebsd", "x64"],
  ];
  const labels = PLATFORM_TARGETS.map((target) => target.label).join(", ");
  for (const [platform, arch] of unsupported) {
    assert.throws(
      () => detectTarget(platform, arch, {}),
      (error) => {
        assert.match(error.message, /no prebuilt tinybrowser binary/);
        assert.match(error.message, new RegExp(`${platform}/${arch}`));
        assert.ok(error.message.includes(labels));
        for (const target of PLATFORM_TARGETS) {
          assert.ok(error.message.includes(target.label));
        }
        assert.match(error.message, /#building-from-source/);
        return true;
      },
    );
  }
});

test("parseSha256Sums parses text, binary, CRLF, and blank lines", () => {
  const sums = parseSha256Sums(
    [
      `${HELLO_SHA256.toUpperCase()}  tinybrowser-0.0.9-x86_64-unknown-linux-musl.tar.gz`,
      "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef *tinybrowser-0.0.9-x86_64-pc-windows-msvc.zip",
      "",
      "not a checksum line",
    ].join("\r\n"),
  );
  assert.equal(sums.size, 2);
  assert.equal(
    sums.get("tinybrowser-0.0.9-x86_64-unknown-linux-musl.tar.gz"),
    HELLO_SHA256,
  );
  assert.equal(
    sums.get("tinybrowser-0.0.9-x86_64-pc-windows-msvc.zip"),
    "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
  );
});

test("verifySha256 accepts a matching checksum", () => {
  const filename = "tinybrowser-0.0.9-aarch64-apple-darwin.tar.gz";
  const sums = parseSha256Sums(`${HELLO_SHA256}  ${filename}\n`);
  assert.equal(
    verifySha256(Buffer.from("hello"), sums, filename),
    HELLO_SHA256,
  );
});

test("verifySha256 rejects a mismatched checksum", () => {
  const filename = "tinybrowser-0.0.9-aarch64-apple-darwin.tar.gz";
  const sums = parseSha256Sums(`${HELLO_SHA256}  ${filename}\n`);
  assert.throws(
    () => verifySha256(Buffer.from("tampered"), sums, filename),
    /checksum mismatch/,
  );
});

test("verifySha256 rejects a missing checksum entry", () => {
  const sums = parseSha256Sums(`${HELLO_SHA256}  other.tar.gz\n`);
  assert.throws(
    () => verifySha256(Buffer.from("hello"), sums, "missing.tar.gz"),
    /checksum entry not found/,
  );
});

test("cachePathFor uses XDG_CACHE_HOME on Unix", () => {
  assert.equal(
    cachePathFor({
      version: "0.0.9",
      target: "x86_64-unknown-linux-musl",
      binaryName: "tinybrowser",
      platform: "linux",
      env: { XDG_CACHE_HOME: "/tmp/tinybrowser-xdg" },
      home: "/home/tester",
    }),
    join(
      "/tmp/tinybrowser-xdg",
      "tinybrowser",
      "v0.0.9",
      "x86_64-unknown-linux-musl",
      "tinybrowser",
    ),
  );
});

test("cachePathFor falls back to ~/.cache on Unix", () => {
  assert.equal(
    cachePathFor({
      version: "0.0.9",
      target: "aarch64-apple-darwin",
      binaryName: "tinybrowser",
      platform: "darwin",
      env: {},
      home: "/Users/tester",
    }),
    join(
      "/Users/tester",
      ".cache",
      "tinybrowser",
      "v0.0.9",
      "aarch64-apple-darwin",
      "tinybrowser",
    ),
  );
});

test("cachePathFor uses LOCALAPPDATA on Windows", () => {
  assert.equal(
    cachePathFor({
      version: "0.0.9",
      target: "x86_64-pc-windows-msvc",
      binaryName: "tinybrowser.exe",
      platform: "win32",
      env: { LOCALAPPDATA: String.raw`C:\Users\tester\AppData\Local` },
    }),
    join(
      String.raw`C:\Users\tester\AppData\Local`,
      "tinybrowser",
      "v0.0.9",
      "x86_64-pc-windows-msvc",
      "tinybrowser.exe",
    ),
  );
});

test("cachePathFor falls back to the OS temp directory on Windows", () => {
  assert.equal(
    cachePathFor({
      version: "0.0.9",
      target: "x86_64-pc-windows-msvc",
      binaryName: "tinybrowser.exe",
      platform: "win32",
      env: {},
    }),
    join(
      tmpdir(),
      "tinybrowser",
      "v0.0.9",
      "x86_64-pc-windows-msvc",
      "tinybrowser.exe",
    ),
  );
});

test("launcher runs the installed optional package binary", (t) => {
  if (process.platform === "win32") {
    t.skip("the fixture binary uses a POSIX shebang");
    return;
  }
  const target = hostTarget(t);
  if (!target) {
    return;
  }
  const fixture = stageLauncher();
  try {
    installOptionalPackage({
      root: fixture.root,
      target,
      version: VERSION,
      label: "optional",
    });
    const args = ["daemon", "start", "two words", "--port=4444"];
    const result = runLauncher(fixture, args, {
      XDG_CACHE_HOME: fixture.cacheHome,
      FAKE_EXIT_CODE: "3",
    });
    assert.equal(result.status, 3, result.stderr);
    assert.equal(result.stderr, "");
    assert.deepEqual(JSON.parse(result.stdout), { label: "optional", args });
    assert.deepEqual(readdirSync(fixture.cacheHome), []);
  } finally {
    rmSync(fixture.root, { recursive: true, force: true });
  }
});

test("TINYBROWSER_BINARY overrides the installed optional package", (t) => {
  if (process.platform === "win32") {
    t.skip("the fixture binary uses a POSIX shebang");
    return;
  }
  const target = hostTarget(t);
  if (!target) {
    return;
  }
  const fixture = stageLauncher();
  try {
    installOptionalPackage({
      root: fixture.root,
      target,
      version: VERSION,
      label: "optional",
    });
    const override = join(fixture.root, "fake-override");
    writeFakeBinary(override, "override");
    const args = ["--help"];
    const result = runLauncher(fixture, args, {
      TINYBROWSER_BINARY: override,
      XDG_CACHE_HOME: fixture.cacheHome,
    });
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stderr, "");
    assert.deepEqual(JSON.parse(result.stdout), { label: "override", args });
    assert.deepEqual(readdirSync(fixture.cacheHome), []);
  } finally {
    rmSync(fixture.root, { recursive: true, force: true });
  }
});

test("TINYBROWSER_VERSION bypasses the installed optional package", (t) => {
  if (process.platform === "win32") {
    t.skip("the fixture binary uses a POSIX shebang");
    return;
  }
  const target = hostTarget(t);
  if (!target) {
    return;
  }
  const fixture = stageLauncher();
  try {
    installOptionalPackage({
      root: fixture.root,
      target,
      version: VERSION,
      label: "optional",
    });
    writeCachedBinary({
      cacheHome: fixture.cacheHome,
      version: "0.0.1",
      target,
      label: "cached-0.0.1",
    });
    const args = ["daemon", "stop"];
    const result = runLauncher(fixture, args, {
      TINYBROWSER_VERSION: "0.0.1",
      XDG_CACHE_HOME: fixture.cacheHome,
    });
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stderr, "");
    assert.deepEqual(JSON.parse(result.stdout), {
      label: "cached-0.0.1",
      args,
    });
  } finally {
    rmSync(fixture.root, { recursive: true, force: true });
  }
});

test("launcher skips an optional package with a different version", (t) => {
  if (process.platform === "win32") {
    t.skip("the fixture binary uses a POSIX shebang");
    return;
  }
  const target = hostTarget(t);
  if (!target) {
    return;
  }
  const fixture = stageLauncher();
  try {
    installOptionalPackage({
      root: fixture.root,
      target,
      version: "9.9.9",
      label: "optional",
    });
    writeCachedBinary({
      cacheHome: fixture.cacheHome,
      version: VERSION,
      target,
      label: "cached-pinned",
    });
    const args = ["--version"];
    const result = runLauncher(fixture, args, {
      XDG_CACHE_HOME: fixture.cacheHome,
    });
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stderr, "");
    assert.deepEqual(JSON.parse(result.stdout), {
      label: "cached-pinned",
      args,
    });
  } finally {
    rmSync(fixture.root, { recursive: true, force: true });
  }
});

test("launcher falls back to the cache when the optional package is missing", (t) => {
  if (process.platform === "win32") {
    t.skip("the fixture binary uses a POSIX shebang");
    return;
  }
  const target = hostTarget(t);
  if (!target) {
    return;
  }
  const fixture = stageLauncher();
  try {
    writeCachedBinary({
      cacheHome: fixture.cacheHome,
      version: VERSION,
      target,
      label: "cached-pinned",
    });
    const args = ["--help"];
    const result = runLauncher(fixture, args, {
      XDG_CACHE_HOME: fixture.cacheHome,
    });
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stderr, "");
    assert.deepEqual(JSON.parse(result.stdout), {
      label: "cached-pinned",
      args,
    });
  } finally {
    rmSync(fixture.root, { recursive: true, force: true });
  }
});

test("pack-cli produces the platform packages and the launcher", (t) => {
  if (process.platform === "win32") {
    t.skip("the test extracts tarballs with tar");
    return;
  }
  const root = mkdtempSync(join(tmpdir(), "tinybrowser-pack-test-"));
  try {
    const binariesDir = join(root, "binaries");
    const outDir = join(root, "out");
    for (const target of PLATFORM_TARGETS) {
      writeFakeBinary(
        join(binariesDir, target.triple, target.binaryName),
        target.triple,
      );
    }

    const result = spawnSync(
      process.execPath,
      [PACK_CLI, "--binaries-dir", binariesDir, "--out-dir", outDir],
      { encoding: "utf8" },
    );
    assert.equal(result.status, 0, result.stderr);

    const expected = [
      tarballNameFor("tinybrowser", VERSION),
      ...PLATFORM_TARGETS.map((target) =>
        tarballNameFor(target.packageName, VERSION),
      ),
    ];
    const packed = readdirSync(outDir)
      .filter((name) => name.endsWith(".tgz"))
      .sort();
    assert.deepEqual(packed, [...expected].sort());
    for (const name of expected) {
      assert.ok(result.stdout.includes(name), `stdout does not list ${name}`);
    }

    for (const [index, target] of PLATFORM_TARGETS.entries()) {
      const packageDir = extractTarball(
        join(outDir, expected[index + 1]),
        join(root, `extract-${index}`),
      );
      const pkg = readJson(join(packageDir, "package.json"));
      assert.equal(pkg.name, target.packageName);
      assert.equal(pkg.version, VERSION);
      assert.deepEqual(pkg.os, [target.os]);
      assert.deepEqual(pkg.cpu, [target.cpu]);
      assert.equal(pkg.libc, undefined);
      assert.equal(pkg.bin, undefined);
      assert.deepEqual(pkg.files, [
        "bin/",
        "README.md",
        "LICENSE",
        "NOTICE",
        "CREDITS.md",
      ]);
      for (const file of [
        "package.json",
        join("bin", target.binaryName),
        "README.md",
        "LICENSE",
        "NOTICE",
        "CREDITS.md",
      ]) {
        assert.ok(
          existsSync(join(packageDir, file)),
          `${target.packageName} is missing ${file}`,
        );
      }
      const binaryMode = statSync(
        join(packageDir, "bin", target.binaryName),
      ).mode;
      assert.notEqual(binaryMode & 0o111, 0);
    }

    const metaDir = extractTarball(
      join(outDir, expected[0]),
      join(root, "extract-meta"),
    );
    const meta = readJson(join(metaDir, "package.json"));
    assert.deepEqual(
      meta.optionalDependencies,
      Object.fromEntries(
        PLATFORM_TARGETS.map((target) => [target.packageName, VERSION]),
      ),
    );
    for (const file of [
      join("bin", "tinybrowser.mjs"),
      join("bin", "lib.mjs"),
      "README.md",
      "LICENSE",
      "NOTICE",
      "CREDITS.md",
    ]) {
      assert.ok(
        existsSync(join(metaDir, file)),
        `tinybrowser is missing ${file}`,
      );
    }
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("pack-cli fails when a platform binary is missing", (t) => {
  if (process.platform === "win32") {
    t.skip("the test extracts tarballs with tar");
    return;
  }
  const root = mkdtempSync(join(tmpdir(), "tinybrowser-pack-missing-"));
  try {
    const binariesDir = join(root, "binaries");
    const outDir = join(root, "out");
    const missing = PLATFORM_TARGETS[1];
    for (const target of PLATFORM_TARGETS) {
      if (target === missing) {
        continue;
      }
      writeFakeBinary(
        join(binariesDir, target.triple, target.binaryName),
        target.triple,
      );
    }

    const result = spawnSync(
      process.execPath,
      [PACK_CLI, "--binaries-dir", binariesDir, "--out-dir", outDir],
      { encoding: "utf8" },
    );
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /missing/);
    assert.ok(result.stderr.includes(missing.triple));
    assert.ok(result.stderr.includes(missing.binaryName));
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("pack-cli rejects missing and unknown flags", () => {
  const missing = spawnSync(process.execPath, [PACK_CLI], {
    encoding: "utf8",
  });
  assert.notEqual(missing.status, 0);
  assert.match(missing.stderr, /--binaries-dir/);

  const unknown = spawnSync(process.execPath, [PACK_CLI, "--nope", "value"], {
    encoding: "utf8",
  });
  assert.notEqual(unknown.status, 0);
  assert.match(unknown.stderr, /unknown argument: --nope/);
});
