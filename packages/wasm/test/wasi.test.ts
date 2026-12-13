import { describe, test, expect } from "vitest";

import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as TestClock from "effect/testing/TestClock";

import {
  createMinimalWasi,
  WASI_IMPORT_NAMES,
  Wasi,
  WasiExitError,
} from "../src/index";
import type { WasiImports } from "../src/index";

interface OutputStreamLike {
  checkWrite(): bigint;
  write(bytes: Uint8Array): void;
  blockingFlush(): void;
}

interface InputStreamLike {
  read(len: bigint): Uint8Array;
}

interface PollableLike {
  block(): void;
}

const EXPECTED_WASI_IMPORTS = [
  "wasi:cli/environment",
  "wasi:cli/exit",
  "wasi:cli/stderr",
  "wasi:cli/stdin",
  "wasi:cli/stdout",
  "wasi:cli/terminal-input",
  "wasi:cli/terminal-output",
  "wasi:cli/terminal-stderr",
  "wasi:cli/terminal-stdin",
  "wasi:cli/terminal-stdout",
  "wasi:clocks/monotonic-clock",
  "wasi:clocks/wall-clock",
  "wasi:filesystem/preopens",
  "wasi:filesystem/types",
  "wasi:io/error",
  "wasi:io/poll",
  "wasi:io/streams",
  "wasi:random/insecure-seed",
  "wasi:random/random",
];

function iface(wasi: WasiImports, name: string): Record<string, unknown> {
  const value = wasi[name];
  if (value === undefined) throw new Error(`missing WASI interface ${name}`);
  return value;
}

function fn(
  members: Record<string, unknown>,
  name: string,
): (...args: unknown[]) => unknown {
  const value = members[name];
  if (typeof value !== "function") {
    throw new Error(`missing WASI function ${name}`);
  }
  return value as (...args: unknown[]) => unknown;
}

function captureThrow(run: () => unknown): unknown {
  try {
    run();
  } catch (error) {
    return error;
  }
  throw new Error("expected the call to throw");
}

describe("minimal WASI", () => {
  test("implements all 19 interfaces the component imports", () => {
    const wasi = createMinimalWasi();
    expect(Object.keys(wasi).sort()).toEqual([...EXPECTED_WASI_IMPORTS].sort());
    expect(WASI_IMPORT_NAMES.length).toBe(19);
  });

  test("reads injected wall and monotonic clocks", () => {
    const wasi = createMinimalWasi({
      nowMs: () => 1_700_000_001_250,
      monotonicNs: () => 123n,
    });
    const wall = iface(wasi, "wasi:clocks/wall-clock");
    expect(fn(wall, "now")()).toEqual({
      seconds: 1_700_000_001n,
      nanoseconds: 250_000_000,
    });
    expect(fn(wall, "resolution")()).toEqual({
      seconds: 0n,
      nanoseconds: 1_000_000,
    });

    const monotonic = iface(wasi, "wasi:clocks/monotonic-clock");
    expect(fn(monotonic, "now")()).toBe(123n);
    expect(fn(monotonic, "resolution")()).toBe(1_000_000n);
  });

  test("the layer reads both clocks from the Effect Clock", async () => {
    const result = await Effect.runPromise(
      Effect.gen(function* () {
        const wasi = yield* Wasi;
        yield* TestClock.adjust("1250 millis");
        return {
          wall: fn(
            iface(wasi.imports, "wasi:clocks/wall-clock"),
            "now",
          )(),
          monotonic: fn(
            iface(wasi.imports, "wasi:clocks/monotonic-clock"),
            "now",
          )(),
        };
      }).pipe(
        Effect.provide(Layer.provideMerge(Wasi.layer(), TestClock.layer())),
      ),
    );

    expect(result.wall).toEqual({
      seconds: 1n,
      nanoseconds: 250_000_000,
    });
    expect(result.monotonic).toBe(1_250_000_000n);
  });

  test("fills random bytes through the injected generator", () => {
    let next = 1;
    const wasi = createMinimalWasi({
      getRandomValues: (bytes) => {
        bytes.fill(next);
        next += 1;
      },
    });
    const random = iface(wasi, "wasi:random/random");
    expect(Array.from(fn(random, "getRandomBytes")(4n) as Uint8Array)).toEqual([
      1, 1, 1, 1,
    ]);
    expect(fn(random, "getRandomU64")()).toBe(0x0202020202020202n);
    expect(fn(iface(wasi, "wasi:random/insecure-seed"), "insecureSeed")()).toEqual(
      [0x0303030303030303n, 0x0303030303030303n],
    );
  });

  test("writes stdout and stderr through explicit callbacks", () => {
    const stdout: string[] = [];
    const stderr: string[] = [];
    const wasi = createMinimalWasi({
      onStdout: (text) => stdout.push(text),
      onStderr: (text) => stderr.push(text),
    });
    const encoder = new TextEncoder();
    const out = fn(
      iface(wasi, "wasi:cli/stdout"),
      "getStdout",
    )() as OutputStreamLike;
    out.checkWrite();
    out.write(encoder.encode("hello"));
    out.write(encoder.encode(" world\n"));
    out.blockingFlush();

    const err = fn(
      iface(wasi, "wasi:cli/stderr"),
      "getStderr",
    )() as OutputStreamLike;
    err.checkWrite();
    err.write(encoder.encode("boom"));
    err.blockingFlush();

    expect(stdout.join("")).toBe("hello world\n");
    expect(stderr.join("")).toBe("boom");
  });

  test("serves environment, arguments, cwd, and exit", () => {
    const exitCodes: number[] = [];
    const wasi = createMinimalWasi({
      environment: { LANG: "C" },
      arguments: ["--flag"],
      initialCwd: "/tmp",
      onExit: (code) => exitCodes.push(code),
    });
    const environment = iface(wasi, "wasi:cli/environment");
    expect(fn(environment, "getEnvironment")()).toEqual([["LANG", "C"]]);
    expect(fn(environment, "getArguments")()).toEqual(["--flag"]);
    expect(fn(environment, "initialCwd")()).toBe("/tmp");

    const exit = iface(wasi, "wasi:cli/exit");
    expect(() => fn(exit, "exit")({ tag: "ok" })).toThrow(WasiExitError);
    expect(() => fn(exit, "exitWithCode")(7)).toThrow(WasiExitError);
    expect(exitCodes).toEqual([0, 7]);
  });

  test("stubs io, filesystem, and terminal resources", () => {
    const wasi = createMinimalWasi();
    const stdin = fn(
      iface(wasi, "wasi:cli/stdin"),
      "getStdin",
    )() as InputStreamLike;
    expect(captureThrow(() => stdin.read(1n))).toEqual({ tag: "closed" });

    const monotonic = iface(wasi, "wasi:clocks/monotonic-clock");
    const first = fn(
      monotonic,
      "subscribeDuration",
    )(0n) as PollableLike;
    const second = fn(
      monotonic,
      "subscribeInstant",
    )(1n) as PollableLike;
    expect(() => first.block()).not.toThrow();

    const poll = fn(iface(wasi, "wasi:io/poll"), "poll")([
      first,
      second,
    ]) as Uint32Array;
    expect(Array.from(poll)).toEqual([0, 1]);

    const preopens = iface(wasi, "wasi:filesystem/preopens");
    expect(fn(preopens, "getDirectories")()).toEqual([]);
    expect(
      typeof iface(wasi, "wasi:filesystem/types").Descriptor,
    ).toBe("function");

    expect(
      fn(iface(wasi, "wasi:cli/terminal-stdin"), "getTerminalStdin")(),
    ).toBeUndefined();
    expect(
      fn(iface(wasi, "wasi:cli/terminal-stdout"), "getTerminalStdout")(),
    ).toBeUndefined();
    expect(
      fn(iface(wasi, "wasi:cli/terminal-stderr"), "getTerminalStderr")(),
    ).toBeUndefined();
  });
});
