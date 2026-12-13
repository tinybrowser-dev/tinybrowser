// https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-setFileInputFiles
// https://w3c.github.io/webdriver-bidi/#command-input-setFiles
// https://w3c.github.io/webdriver-bidi/#command-webExtension-install

import * as Effect from "effect/Effect";
import * as FileSystem from "effect/FileSystem";
import type * as PlatformError from "effect/PlatformError";
import * as Result from "effect/Result";

import type {
  ExtensionFiles,
  ExtensionReadOutcome,
  FileReadError,
  FileReadOutcome,
} from "./types.js";

function fileReadError(
  path: string,
  error: PlatformError.PlatformError,
): FileReadError {
  if (error.reason._tag === "NotFound") return { tag: "not-found", val: path };
  return { tag: "failed", val: `${path}: ${String(error)}` };
}

export const readFiles = (
  paths: readonly string[],
): Effect.Effect<FileReadOutcome, never, FileSystem.FileSystem> =>
  Effect.gen(function* () {
    const fileSystem = yield* FileSystem.FileSystem;
    const files: Array<[string, Uint8Array]> = [];
    for (const path of paths) {
      const read = yield* Effect.result(fileSystem.readFile(path));
      if (Result.isFailure(read)) {
        return { tag: "err", val: fileReadError(path, read.failure) };
      }
      files.push([path, read.success]);
    }
    return { tag: "ok", val: files };
  });

export const readExtensionDirectory = (
  path: string,
): Effect.Effect<ExtensionReadOutcome, never, FileSystem.FileSystem> =>
  Effect.gen(function* () {
    const fileSystem = yield* FileSystem.FileSystem;
    const root = path === "/" ? "/" : path.replace(/\/+$/, "");
    const join = (relative: string): string =>
      root === "/" ? `/${relative}` : `${root}/${relative}`;
    const listing = yield* Effect.result(
      fileSystem.readDirectory(root, { recursive: true }),
    );
    if (Result.isFailure(listing)) {
      return { tag: "err", val: fileReadError(path, listing.failure) };
    }
    const files: Array<[string, Uint8Array]> = [];
    for (const entry of listing.success) {
      const relative = entry.replaceAll("\\", "/");
      const full = join(relative);
      const info = yield* Effect.result(fileSystem.stat(full));
      if (Result.isFailure(info)) {
        return { tag: "err", val: fileReadError(full, info.failure) };
      }
      if (info.success.type !== "File") continue;
      const read = yield* Effect.result(fileSystem.readFile(full));
      if (Result.isFailure(read)) {
        return { tag: "err", val: fileReadError(full, read.failure) };
      }
      files.push([relative, read.success]);
    }
    const extension: ExtensionFiles = { files, rootPathForId: path };
    return { tag: "ok", val: extension };
  });
