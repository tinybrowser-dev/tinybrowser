import * as Clock from "effect/Clock";
import * as Context from "effect/Context";
import * as Data from "effect/Data";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Queue from "effect/Queue";
import * as Stream from "effect/Stream";

export type WasiImports = Record<string, Record<string, unknown>>;

export interface WasiSinks {
  stdout?: (text: string) => void;
  stderr?: (text: string) => void;
}

export interface WasiService {
  readonly imports: WasiImports;
}

export interface MinimalWasiOptions {
  clock?: Clock.Clock;
  nowMs?: () => number;
  monotonicNs?: () => bigint;
  getRandomValues?: (bytes: Uint8Array<ArrayBuffer>) => void;
  onStdout?: (text: string) => void;
  onStderr?: (text: string) => void;
  onExit?: (code: number) => void;
  environment?: Record<string, string>;
  arguments?: string[];
  initialCwd?: string;
}

export class WasiExitError extends Data.TaggedError("WasiExitError")<{
  readonly code: number;
}> {
  constructor(code: number) {
    super({ code });
    this.message = `WASI process exited with code ${code}`;
  }
}

class WasiPollable {
  block(): void {}
  ready(): boolean {
    return true;
  }
  [Symbol.dispose](): void {}
}

class WasiInputStream {
  read(_len: bigint): Uint8Array {
    throw { tag: "closed" };
  }
  blockingRead(_len: bigint): Uint8Array {
    throw { tag: "closed" };
  }
  skip(_len: bigint): bigint {
    throw { tag: "closed" };
  }
  blockingSkip(_len: bigint): bigint {
    throw { tag: "closed" };
  }
  subscribe(): WasiPollable {
    return new WasiPollable();
  }
  [Symbol.dispose](): void {}
}

class WasiOutputStream {
  readonly #writeText: (text: string) => void;
  readonly #decoder = new TextDecoder();
  #permit = 0n;

  constructor(writeText: (text: string) => void) {
    this.#writeText = writeText;
  }

  checkWrite(): bigint {
    this.#permit = 1_000_000n;
    return this.#permit;
  }

  write(contents: Uint8Array): void {
    const length = BigInt(contents.byteLength);
    if (length > this.#permit) {
      throw new RangeError("stream write exceeds the permit from checkWrite");
    }
    this.#permit -= length;
    const text = this.#decoder.decode(contents, { stream: true });
    if (text.length > 0) this.#writeText(text);
  }

  blockingWriteAndFlush(contents: Uint8Array): void {
    this.write(contents);
    this.blockingFlush();
  }

  flush(): void {
    this.#permit = 0n;
    const text = this.#decoder.decode();
    if (text.length > 0) this.#writeText(text);
  }

  blockingFlush(): void {
    this.flush();
  }

  subscribe(): WasiPollable {
    return new WasiPollable();
  }

  [Symbol.dispose](): void {
    this.flush();
  }
}

class WasiError extends Data.TaggedError("WasiError")<{}> {
  constructor(message?: string) {
    super();
    if (message !== undefined) this.message = message;
  }

  toDebugString(): string {
    return this.message;
  }
}

class WasiDescriptor {
  [Symbol.dispose](): void {}
}

class WasiTerminalInput {
  [Symbol.dispose](): void {}
}

class WasiTerminalOutput {
  [Symbol.dispose](): void {}
}

function requireNowMs(read: () => number): number {
  const ms = read();
  if (!Number.isFinite(ms) || ms < 0) {
    throw new RangeError(
      "nowMs must return non-negative finite Unix milliseconds",
    );
  }
  return ms;
}

function requireMonotonicNs(read: () => bigint): bigint {
  const ns = read();
  if (ns < 0n) {
    throw new RangeError("monotonicNs must return non-negative nanoseconds");
  }
  return ns;
}

function lengthToNumber(length: bigint): number {
  if (length < 0n || length > BigInt(Number.MAX_SAFE_INTEGER)) {
    throw new RangeError("WASI length does not fit a JavaScript allocation");
  }
  return Number(length);
}

function defaultGetRandomValues(bytes: Uint8Array<ArrayBuffer>): void {
  crypto.getRandomValues(bytes);
}

export function createMinimalWasi(
  options: MinimalWasiOptions = {},
): WasiImports {
  const clock = options.clock ?? Clock.Clock.defaultValue();
  const readNowMs = options.nowMs ?? (() => clock.currentTimeMillisUnsafe());
  const readMonotonicNs =
    options.monotonicNs ?? (() => clock.monotonicTimeNanosUnsafe());
  const getRandomValues = options.getRandomValues ?? defaultGetRandomValues;
  const onStdout = options.onStdout ?? (() => {});
  const onStderr = options.onStderr ?? (() => {});
  const onExit = options.onExit;
  const environment = { ...(options.environment ?? {}) };
  const argumentsList = [...(options.arguments ?? [])];
  const initialCwd = options.initialCwd ?? "/";

  const stdout = new WasiOutputStream(onStdout);
  const stderr = new WasiOutputStream(onStderr);
  const stdin = new WasiInputStream();

  const exit = (status: { tag: "ok" | "err" }): never => {
    const code = status.tag === "ok" ? 0 : 1;
    if (onExit !== undefined) onExit(code);
    throw new WasiExitError(code);
  };

  const exitWithCode = (statusCode: number): never => {
    if (onExit !== undefined) onExit(statusCode);
    throw new WasiExitError(statusCode);
  };

  const getRandomU64 = (): bigint => {
    const bytes = new Uint8Array(8);
    getRandomValues(bytes);
    return new DataView(bytes.buffer).getBigUint64(0, true);
  };

  return {
    "wasi:cli/environment": {
      getEnvironment: () => Object.entries(environment),
      getArguments: () => [...argumentsList],
      initialCwd: () => initialCwd,
    },
    "wasi:cli/exit": { exit, exitWithCode },
    "wasi:cli/stderr": { getStderr: () => stderr },
    "wasi:cli/stdin": { getStdin: () => stdin },
    "wasi:cli/stdout": { getStdout: () => stdout },
    "wasi:cli/terminal-input": { TerminalInput: WasiTerminalInput },
    "wasi:cli/terminal-output": { TerminalOutput: WasiTerminalOutput },
    "wasi:cli/terminal-stderr": { getTerminalStderr: () => undefined },
    "wasi:cli/terminal-stdin": { getTerminalStdin: () => undefined },
    "wasi:cli/terminal-stdout": { getTerminalStdout: () => undefined },
    "wasi:clocks/monotonic-clock": {
      now: () => requireMonotonicNs(readMonotonicNs),
      resolution: () => 1_000_000n,
      subscribeInstant: () => new WasiPollable(),
      subscribeDuration: () => new WasiPollable(),
    },
    "wasi:clocks/wall-clock": {
      now: () => {
        const ms = requireNowMs(readNowMs);
        return {
          seconds: BigInt(Math.floor(ms / 1_000)),
          nanoseconds: Math.floor(ms % 1_000) * 1_000_000,
        };
      },
      resolution: () => ({ seconds: 0n, nanoseconds: 1_000_000 }),
    },
    "wasi:filesystem/preopens": {
      getDirectories: () => [] as Array<[WasiDescriptor, string]>,
    },
    "wasi:filesystem/types": { Descriptor: WasiDescriptor },
    "wasi:io/error": { Error: WasiError },
    "wasi:io/poll": {
      Pollable: WasiPollable,
      poll: (pollables: WasiPollable[]) =>
        Uint32Array.from(pollables, (_pollable, index) => index),
    },
    "wasi:io/streams": {
      InputStream: WasiInputStream,
      OutputStream: WasiOutputStream,
    },
    "wasi:random/insecure-seed": {
      insecureSeed: () => {
        const bytes = new Uint8Array(16);
        getRandomValues(bytes);
        const view = new DataView(bytes.buffer);
        return [view.getBigUint64(0, true), view.getBigUint64(8, true)];
      },
    },
    "wasi:random/random": {
      getRandomBytes: (length: bigint) => {
        const bytes = new Uint8Array(lengthToNumber(length));
        getRandomValues(bytes);
        return bytes;
      },
      getRandomU64,
    },
  };
}

export class Wasi extends Context.Service<Wasi, WasiService>()(
  "@tinybrowser/wasm/Wasi",
) {
  static layer(options: WasiSinks = {}): Layer.Layer<Wasi> {
    return Layer.effect(
      Wasi,
      Effect.map(Clock.Clock, (clock) => ({
        imports: createMinimalWasi({
          clock,
          ...(options.stdout === undefined
            ? {}
            : { onStdout: options.stdout }),
          ...(options.stderr === undefined
            ? {}
            : { onStderr: options.stderr }),
        }),
      })),
    );
  }

  static readonly layerLogger: Layer.Layer<Wasi> = Layer.effect(
    Wasi,
    Effect.gen(function* () {
      const clock = yield* Clock.Clock;
      const messages = yield* Queue.unbounded<{
        readonly level: "info" | "warning";
        readonly text: string;
      }>();
      yield* Effect.forkScoped(
        Stream.fromQueue(messages).pipe(
          Stream.runForEach((message) =>
            message.level === "info"
              ? Effect.logInfo(message.text)
              : Effect.logWarning(message.text),
          ),
        ),
      );
      return {
        imports: createMinimalWasi({
          clock,
          onStdout: (text) => {
            Queue.offerUnsafe(messages, { level: "info", text });
          },
          onStderr: (text) => {
            Queue.offerUnsafe(messages, { level: "warning", text });
          },
        }),
      };
    }),
  );
}

export const WASI_IMPORT_NAMES = [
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
] as const;
