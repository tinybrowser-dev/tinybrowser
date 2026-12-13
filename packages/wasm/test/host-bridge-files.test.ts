import { describe, expect, test } from "vitest";

import * as Effect from "effect/Effect";
import * as FileSystem from "effect/FileSystem";

import { readExtensionDirectory, readFiles } from "../src/file-reads";
import { HostBridge } from "../src/host-bridge";
import { MemoryFileSystem } from "../src/memory-file-system";
import type {
  ExtensionReadOutcome,
  FileReadOutcome,
  RawBrowser,
} from "../src/types";
import { waitUntil } from "./test-support";

const encoder = new TextEncoder();

function run<A>(
  fileSystem: FileSystem.FileSystem,
  effect: Effect.Effect<A, never, FileSystem.FileSystem>,
): Promise<A> {
  return Effect.runPromise(Effect.provideService(effect, FileSystem.FileSystem, fileSystem));
}

interface RecordingBridge {
  readonly bridge: HostBridge;
  readonly files: Array<{ id: bigint; outcome: FileReadOutcome }>;
  readonly extensions: Array<{ id: bigint; outcome: ExtensionReadOutcome }>;
  readonly errors: unknown[];
  readonly loops: () => number;
}

function boundBridge(fileSystem: FileSystem.FileSystem): RecordingBridge {
  const files: Array<{ id: bigint; outcome: FileReadOutcome }> = [];
  const extensions: Array<{ id: bigint; outcome: ExtensionReadOutcome }> = [];
  const errors: unknown[] = [];
  let loops = 0;
  const bridge = new HostBridge({
    exchange: () => Promise.reject(new Error("the file bridge starts no fetches")),
    cancelExchange: () => {},
    webSocket: () => {
      throw new Error("the file bridge starts no websockets");
    },
    readFiles: (_id, paths) => run(fileSystem, readFiles(paths)),
    readExtension: (_id, path) => run(fileSystem, readExtensionDirectory(path)),
    onLoopWake: () => {
      loops += 1;
    },
    onError: (error) => {
      errors.push(error);
    },
  });
  bridge.bind({
    completeFileRead: (id: bigint, outcome: FileReadOutcome) => {
      files.push({ id, outcome });
      return true;
    },
    completeExtensionRead: (id: bigint, outcome: ExtensionReadOutcome) => {
      extensions.push({ id, outcome });
      return true;
    },
  } as unknown as RawBrowser);
  return { bridge, files, extensions, errors, loops: () => loops };
}

describe("HostBridge file reads", () => {
  test("answers a file read from the provided filesystem", async () => {
    const recorded = boundBridge(
      MemoryFileSystem.make({ "/uploads/note.txt": encoder.encode("hello") }),
    );
    expect(recorded.bridge.readFiles(3n, ["/uploads/note.txt"])).toBe(true);
    const answer = await waitUntil(
      "the file read",
      1_000,
      () => recorded.files[0],
    );
    expect(answer.id).toBe(3n);
    expect(answer.outcome).toEqual({
      tag: "ok",
      val: [["/uploads/note.txt", encoder.encode("hello")]],
    });
    expect(recorded.loops()).toBe(1);
    expect(recorded.errors).toEqual([]);
  });

  test("reports a missing path as not-found", async () => {
    const recorded = boundBridge(MemoryFileSystem.make({}));
    expect(recorded.bridge.readFiles(4n, ["/uploads/missing.txt"])).toBe(true);
    const answer = await waitUntil(
      "the missing file",
      1_000,
      () => recorded.files[0],
    );
    expect(answer.outcome).toEqual({
      tag: "err",
      val: { tag: "not-found", val: "/uploads/missing.txt" },
    });
    expect(recorded.loops()).toBe(1);
  });

  test("reads an unpacked extension directory and its relative files", async () => {
    const recorded = boundBridge(
      MemoryFileSystem.make({
        "/extensions/live/manifest.json": encoder.encode("{}"),
        "/extensions/live/popup/popup.html": encoder.encode("<p>open</p>"),
      }),
    );
    expect(recorded.bridge.readExtensionDirectory(5n, "/extensions/live")).toBe(
      true,
    );
    const answer = await waitUntil(
      "the extension read",
      1_000,
      () => recorded.extensions[0],
    );
    expect(answer.id).toBe(5n);
    expect(answer.outcome).toEqual({
      tag: "ok",
      val: {
        files: [
          ["manifest.json", encoder.encode("{}")],
          ["popup/popup.html", encoder.encode("<p>open</p>")],
        ],
        rootPathForId: "/extensions/live",
      },
    });
    expect(recorded.loops()).toBe(1);
  });

  test("reports a missing extension directory as not-found", async () => {
    const recorded = boundBridge(MemoryFileSystem.make({}));
    expect(
      recorded.bridge.readExtensionDirectory(6n, "/extensions/absent"),
    ).toBe(true);
    const answer = await waitUntil(
      "the missing extension",
      1_000,
      () => recorded.extensions[0],
    );
    expect(answer.outcome).toEqual({
      tag: "err",
      val: { tag: "not-found", val: "/extensions/absent" },
    });
  });

  test("refuses a second read with the same id", async () => {
    const recorded = boundBridge(
      MemoryFileSystem.make({ "/uploads/note.txt": encoder.encode("hello") }),
    );
    expect(recorded.bridge.readFiles(7n, ["/uploads/note.txt"])).toBe(true);
    expect(recorded.bridge.readFiles(7n, ["/uploads/note.txt"])).toBe(false);
    expect(recorded.bridge.readExtensionDirectory(7n, "/extensions")).toBe(
      false,
    );
    await waitUntil("the file read", 1_000, () => recorded.files[0]);
  });
});
