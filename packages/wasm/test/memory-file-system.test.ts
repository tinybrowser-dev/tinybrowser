import { describe, expect, test } from "vitest";

import * as ByteSize from "effect/ByteSize";
import * as Effect from "effect/Effect";
import * as FileSystem from "effect/FileSystem";
import * as PlatformError from "effect/PlatformError";

import { MemoryFileSystem } from "../src/index";

const encoder = new TextEncoder();
const decoder = new TextDecoder();

const TREE = {
  "/extension/manifest.json": encoder.encode('{"name":"live"}'),
  "/extension/popup/popup.html": encoder.encode("<p>open</p>"),
  "/extension/popup/nested/page.html": encoder.encode("<p>nested</p>"),
};

function notFound(error: PlatformError.PlatformError): boolean {
  return PlatformError.isPlatformError(error) && error.reason._tag === "NotFound";
}

describe("MemoryFileSystem", () => {
  test("reads a registered file and refuses every other path", async () => {
    const fileSystem = MemoryFileSystem.make(TREE);
    const bytes = await Effect.runPromise(
      fileSystem.readFile("/extension/manifest.json"),
    );
    expect(decoder.decode(bytes)).toBe('{"name":"live"}');

    const missing = await Effect.runPromise(
      Effect.flip(fileSystem.readFile("/extension/missing.json")),
    );
    expect(notFound(missing)).toBe(true);

    const directory = await Effect.runPromise(
      Effect.flip(fileSystem.readFile("/extension/popup")),
    );
    expect(notFound(directory)).toBe(true);
  });

  test("lists a directory flat and recursively", async () => {
    const fileSystem = MemoryFileSystem.make(TREE);
    expect(
      await Effect.runPromise(fileSystem.readDirectory("/extension")),
    ).toEqual(["manifest.json", "popup"]);
    expect(
      await Effect.runPromise(
        fileSystem.readDirectory("/extension", { recursive: true }),
      ),
    ).toEqual(["manifest.json", "popup", "popup/nested", "popup/nested/page.html", "popup/popup.html"]);
    expect(
      await Effect.runPromise(fileSystem.readDirectory("/")),
    ).toEqual(["extension"]);
    const missing = await Effect.runPromise(
      Effect.flip(fileSystem.readDirectory("/absent")),
    );
    expect(notFound(missing)).toBe(true);
  });

  test("stats files and directories with their size", async () => {
    const fileSystem = MemoryFileSystem.make(TREE);
    const file = await Effect.runPromise(
      fileSystem.stat("/extension/manifest.json"),
    );
    expect(file.type).toBe("File");
    expect(ByteSize.toBigInt(file.size)).toBe(
      BigInt(encoder.encode('{"name":"live"}').length),
    );

    const directory = await Effect.runPromise(
      fileSystem.stat("/extension/popup"),
    );
    expect(directory.type).toBe("Directory");
    expect(ByteSize.toBigInt(directory.size)).toBe(0n);

    const missing = await Effect.runPromise(
      Effect.flip(fileSystem.stat("/absent")),
    );
    expect(notFound(missing)).toBe(true);
  });

  test("answers exists and access from the registered paths", async () => {
    const fileSystem = MemoryFileSystem.make(TREE);
    expect(
      await Effect.runPromise(fileSystem.exists("/extension/manifest.json")),
    ).toBe(true);
    expect(await Effect.runPromise(fileSystem.exists("/extension"))).toBe(true);
    expect(await Effect.runPromise(fileSystem.exists("/absent"))).toBe(false);

    await Effect.runPromise(fileSystem.access("/extension/manifest.json", {}));
    const denied = await Effect.runPromise(
      Effect.flip(fileSystem.access("/extension/manifest.json", { writable: true })),
    );
    expect(denied.reason._tag).toBe("PermissionDenied");
  });

  test("serves the tree through its layer", async () => {
    const bytes = await Effect.runPromise(
      Effect.flatMap(FileSystem.FileSystem, (fileSystem) =>
        fileSystem.readFile("/extension/popup/popup.html"),
      ).pipe(Effect.provide(MemoryFileSystem.layer(TREE))),
    );
    expect(decoder.decode(bytes)).toBe("<p>open</p>");
  });

  test("rejects a relative key and names the layer", () => {
    expect(() =>
      MemoryFileSystem.layer({ "extension/manifest.json": encoder.encode("{}") }),
    ).toThrowError(/MemoryFileSystem\.layer.*absolute POSIX/);
  });

  test("copies the input map and its bytes", async () => {
    const manifest = encoder.encode('{"name":"live"}');
    const files: Record<string, Uint8Array> = {
      "/extension/manifest.json": manifest,
    };
    const fileSystem = MemoryFileSystem.make(files);

    manifest[0] = 0;
    files["/extension/later.json"] = encoder.encode("later");

    expect(
      decoder.decode(
        await Effect.runPromise(
          fileSystem.readFile("/extension/manifest.json"),
        ),
      ),
    ).toBe('{"name":"live"}');
    expect(await Effect.runPromise(fileSystem.exists("/extension/later.json"))).toBe(
      false,
    );
  });
});
