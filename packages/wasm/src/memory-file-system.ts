import * as ByteSize from "effect/ByteSize";
import * as Effect from "effect/Effect";
import * as FileSystem from "effect/FileSystem";
import * as Layer from "effect/Layer";
import * as Option from "effect/Option";
import * as PlatformError from "effect/PlatformError";

interface Tree {
  readonly files: ReadonlyMap<string, Uint8Array>;
  readonly directories: ReadonlySet<string>;
}

function notFound(method: string, path: string): PlatformError.PlatformError {
  return PlatformError.systemError({
    _tag: "NotFound",
    module: "FileSystem",
    method,
    pathOrDescriptor: path,
  });
}

function normalize(path: string): string {
  const trimmed = path.replace(/\/+$/, "");
  return trimmed === "" ? "/" : trimmed;
}

function absolute(path: string, caller: string): string {
  if (!path.startsWith("/")) {
    throw new TypeError(
      `${caller}: file keys must be absolute POSIX paths, got ${JSON.stringify(path)}`,
    );
  }
  return normalize(path);
}

function build(
  files: Readonly<Record<string, Uint8Array>>,
  caller: string,
): Tree {
  const contents = new Map<string, Uint8Array>();
  const directories = new Set<string>(["/"]);
  for (const [key, bytes] of Object.entries(files)) {
    const path = absolute(key, caller);
    contents.set(path, new Uint8Array(bytes));
    let separator = path.lastIndexOf("/");
    while (separator > 0) {
      const parent = path.slice(0, separator);
      if (directories.has(parent)) break;
      directories.add(parent);
      separator = parent.lastIndexOf("/");
    }
  }
  return { files: contents, directories };
}

function info(type: "File" | "Directory", size: number): FileSystem.File.Info {
  return {
    type,
    mtime: Option.none(),
    atime: Option.none(),
    birthtime: Option.none(),
    dev: 0n,
    ino: Option.none(),
    mode: type === "Directory" ? 0o755 : 0o644,
    nlink: Option.none(),
    uid: Option.none(),
    gid: Option.none(),
    rdev: Option.none(),
    size: ByteSize.bytes(size),
    blksize: Option.none(),
    blocks: Option.none(),
  };
}

function entries(tree: Tree, directory: string, recursive: boolean): string[] {
  const prefix = directory === "/" ? "/" : `${directory}/`;
  const names = new Set<string>();
  const collect = (path: string): void => {
    if (path === directory || !path.startsWith(prefix)) return;
    const relative = path.slice(prefix.length);
    const separator = relative.indexOf("/");
    names.add(recursive || separator === -1 ? relative : relative.slice(0, separator));
  };
  for (const path of tree.files.keys()) collect(path);
  for (const path of tree.directories) collect(path);
  return [...names].sort();
}

function fileSystem(tree: Tree): FileSystem.FileSystem {
  return FileSystem.makeNoop({
    readFile: (path) => {
      const bytes = tree.files.get(normalize(path));
      return bytes === undefined
        ? Effect.fail(notFound("readFile", path))
        : Effect.succeed(new Uint8Array(bytes));
    },
    readDirectory: (path, options) => {
      const directory = normalize(path);
      return tree.directories.has(directory)
        ? Effect.succeed(entries(tree, directory, options?.recursive === true))
        : Effect.fail(notFound("readDirectory", path));
    },
    stat: (path) => {
      const resolved = normalize(path);
      const bytes = tree.files.get(resolved);
      if (bytes !== undefined) return Effect.succeed(info("File", bytes.length));
      return tree.directories.has(resolved)
        ? Effect.succeed(info("Directory", 0))
        : Effect.fail(notFound("stat", path));
    },
    exists: (path) => {
      const resolved = normalize(path);
      return Effect.succeed(
        tree.files.has(resolved) || tree.directories.has(resolved),
      );
    },
    access: (path, options) => {
      const resolved = normalize(path);
      if (!tree.files.has(resolved) && !tree.directories.has(resolved)) {
        return Effect.fail(notFound("access", path));
      }
      return options?.writable === true
        ? Effect.fail(
            PlatformError.systemError({
              _tag: "PermissionDenied",
              module: "FileSystem",
              method: "access",
              pathOrDescriptor: path,
              description: "MemoryFileSystem is read-only",
            }),
          )
        : Effect.void;
    },
  });
}

export const MemoryFileSystem = {
  layer(
    files: Readonly<Record<string, Uint8Array>>,
  ): Layer.Layer<FileSystem.FileSystem> {
    return Layer.succeed(
      FileSystem.FileSystem,
      fileSystem(build(files, "MemoryFileSystem.layer")),
    );
  },
  make(files: Readonly<Record<string, Uint8Array>>): FileSystem.FileSystem {
    return fileSystem(build(files, "MemoryFileSystem.make"));
  },
};
