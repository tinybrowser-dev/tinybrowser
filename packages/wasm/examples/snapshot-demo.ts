import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { zstdCompressSync } from "node:zlib";

import { NodeFileSystem, NodeRuntime } from "@effect/platform-node";
import * as Console from "effect/Console";
import * as Context from "effect/Context";
import * as DateTime from "effect/DateTime";
import * as Duration from "effect/Duration";
import * as Effect from "effect/Effect";
import * as FileSystem from "effect/FileSystem";
import * as Layer from "effect/Layer";
import * as Schema from "effect/Schema";
import {
  GuestClockReadingSchema,
  MemoryFileSystem,
  Network,
  SnapshotManifestSchema,
  TinyBrowser,
  WasmModule,
  Wasi,
  WebSocketFactory,
  fetchHttpClientLayer,
  headerWebSocket,
} from "@tinybrowser/wasm";
import type {
  BrowserSnapshot,
  BrowserTab,
  RestoreSnapshotOptions,
  TinyBrowserService,
} from "@tinybrowser/wasm";
import { instantiate } from "@tinybrowser/wasm/instantiate";

const WASM_DIRECTORY = fileURLToPath(new URL("../dist/wasm/", import.meta.url));
const CORE_MODULES = [
  "tinybrowser.core.wasm",
  "tinybrowser.core2.wasm",
  "tinybrowser.core3.wasm",
] as const;
const CLONE_COUNT = 5;
const PAGE_URL = "https://notes.demo.test/";
const PAGE = `<!doctype html>
<title>Notes</title>
<h1 id="clicks">0</h1>
<ul id="notes"></ul>
<script>
  const state = { clicks: 0, notes: [] };
  document.cookie = "theme=dark; path=/";
  globalThis.reminder = null;
  setTimeout(() => { globalThis.reminder = "fired"; document.title = "Notes (reminder)"; }, 1500);
  globalThis.app = {
    click() {
      state.clicks += 1;
      document.getElementById("clicks").textContent = String(state.clicks);
      return state.clicks;
    },
    add(text) {
      state.notes.push(text);
      const item = document.createElement("li");
      item.textContent = text;
      document.getElementById("notes").append(item);
      localStorage.setItem("notes", JSON.stringify(state.notes));
      return state.notes.length;
    },
    view() {
      return {
        clicks: state.clicks,
        notes: [...state.notes],
        domItems: document.querySelectorAll("#notes li").length,
        title: document.title,
        localStorage: JSON.parse(localStorage.getItem("notes") ?? "[]"),
        cookie: document.cookie,
        reminder: globalThis.reminder,
        random: Math.random().toFixed(6),
      };
    },
  };
</script>`;

const PageView = Schema.Struct({
  clicks: Schema.Number,
  notes: Schema.Array(Schema.String),
  domItems: Schema.Number,
  title: Schema.String,
  localStorage: Schema.Array(Schema.String),
  cookie: Schema.String,
  reminder: Schema.NullOr(Schema.String),
  random: Schema.String,
});
type PageView = typeof PageView.Type;

const SavedSnapshot = Schema.fromJsonString(
  Schema.toCodecJson(
    Schema.Struct({
      manifest: SnapshotManifestSchema,
      clock: GuestClockReadingSchema,
      buildId: Schema.String,
    }),
  ),
);

const engineEnvironment = Effect.gen(function* () {
  const fs = yield* FileSystem.FileSystem;
  const modules = yield* Effect.forEach(CORE_MODULES, (name) =>
    Effect.map(fs.readFile(join(WASM_DIRECTORY, name)), (bytes) => [name, bytes] as const),
  );
  return Layer.mergeAll(
    WasmModule.layerBytes(Object.fromEntries(modules)),
    Network.layer(),
    WebSocketFactory.layer(headerWebSocket),
    MemoryFileSystem.layer({}),
    Wasi.layer(),
  ).pipe(Layer.provide(fetchHttpClientLayer(globalThis.fetch)));
});

function millis(duration: Duration.Duration): string {
  return `${Duration.toMillis(duration).toFixed(0)} ms`;
}

function mib(bytes: number): string {
  return `${(bytes / 1024 / 1024).toFixed(1)} MiB`;
}

function restoredTab(browser: TinyBrowserService) {
  return Effect.gen(function* () {
    const [contextId] = yield* browser.userContextIds;
    if (contextId === undefined) {
      return yield* Effect.die("no user context in the snapshot");
    }
    const context = yield* browser.bindUserContext(contextId);
    const [tabId] = yield* context.tabIds;
    if (tabId === undefined) {
      return yield* Effect.die("no tab in the snapshot");
    }
    return yield* context.bindTab(tabId);
  });
}

function readView(tab: BrowserTab) {
  return Effect.gen(function* () {
    for (let step = 0; step < 3; step += 1) yield* tab.step;
    const raw = yield* tab.evaluate("JSON.stringify(app.view())");
    return yield* Schema.decodeUnknownEffect(Schema.fromJsonString(PageView))(raw);
  });
}

function guestNow(tab: BrowserTab) {
  return Effect.map(tab.evaluate("Date.now()"), (raw) =>
    DateTime.formatIso(DateTime.makeUnsafe(Number(raw))),
  );
}

const save = Effect.fn("save")(function* (directory: string, snapshot: BrowserSnapshot) {
  const fs = yield* FileSystem.FileSystem;
  yield* fs.makeDirectory(directory, { recursive: true });
  yield* fs.writeFile(join(directory, "memory.bin"), snapshot.memory);
  const meta = yield* Schema.encodeEffect(SavedSnapshot)({
    manifest: snapshot.manifest,
    clock: snapshot.clock,
    buildId: Buffer.from(snapshot.buildId).toString("hex"),
  });
  yield* fs.writeFileString(join(directory, "snapshot.json"), meta);
});

const load = Effect.fn("load")(function* (directory: string) {
  const fs = yield* FileSystem.FileSystem;
  const meta = yield* Schema.decodeUnknownEffect(SavedSnapshot)(
    yield* fs.readFileString(join(directory, "snapshot.json")),
  );
  const memory = yield* fs.readFile(join(directory, "memory.bin"));
  const snapshot: BrowserSnapshot = {
    manifest: meta.manifest,
    clock: meta.clock,
    buildId: new Uint8Array(Buffer.from(meta.buildId, "hex")),
    memory,
  };
  return snapshot;
});

const source = Effect.fn("source")(function* (directory: string) {
  yield* Console.log("== process A: boot, use, snapshot ==");
  const environment = yield* engineEnvironment;
  const [boot, services] = yield* Effect.timed(
    Layer.build(TinyBrowser.layer({ instantiate }).pipe(Layer.provide(environment))),
  );
  const browser = Context.get(services, TinyBrowser);
  yield* Console.log(`cold boot                ${millis(boot)}`);

  const context = yield* browser.createUserContext();
  const tab = yield* context.createTab;
  const [pageLoad] = yield* Effect.timed(
    tab.setContent(PAGE, PAGE_URL, { waitUntil: "load" }),
  );
  yield* Console.log(`first page load          ${millis(pageLoad)}`);
  for (let click = 0; click < 3; click += 1) yield* tab.evaluate("app.click()");
  yield* tab.evaluate('app.add("buy milk")');
  yield* tab.evaluate('app.add("ship snapshots")');
  yield* Console.log("page state before freeze", yield* readView(tab));

  const [prepare, snapshot] = yield* Effect.timed(
    TinyBrowser.prepareSnapshot({
      mode: "live-tabs",
      inFlightIo: "abort-pending",
      dropRenderCaches: false,
    }).pipe(Effect.provide(services)),
  );
  const compressed = zstdCompressSync(snapshot.memory);
  yield* Console.log(`prepareSnapshot          ${millis(prepare)}`);
  yield* Console.log(
    `snapshot size            ${mib(snapshot.memory.byteLength)} raw, ${mib(compressed.byteLength)} zstd`,
  );
  yield* Console.log("manifest", snapshot.manifest);
  yield* save(directory, snapshot);
  yield* Console.log(`saved to                 ${directory}`);

  yield* TinyBrowser.unfreezeSnapshot().pipe(Effect.provide(services));
  yield* tab.evaluate('app.add("only in process A")');
  yield* Console.log("source keeps running     ", (yield* readView(tab)).notes);
}, Effect.scoped);

const restoreClone = Effect.fn("restoreClone")(function* (
  snapshot: BrowserSnapshot,
  restore: RestoreSnapshotOptions,
) {
  const environment = yield* engineEnvironment;
  const [elapsed, services] = yield* Effect.timed(
    Layer.build(
      TinyBrowser.layerFromSnapshot({ instantiate, snapshot, restore }).pipe(
        Layer.provide(environment),
      ),
    ),
  );
  const tab = yield* restoredTab(Context.get(services, TinyBrowser));
  return { elapsed, tab };
});

const rehydrate = Effect.fn("rehydrate")(function* (directory: string) {
  yield* Console.log(`\n== process B (pid ${process.pid}): load from disk, rehydrate ==`);
  const snapshot = yield* load(directory);
  const frozen: RestoreSnapshotOptions = {
    clock: { kind: "keep-frozen" },
    rng: { kind: "keep-frozen" },
  };
  const clones = yield* Effect.forEach(
    Array.from({ length: CLONE_COUNT }, (_, index) => index),
    () => restoreClone(snapshot, frozen),
  );
  const restoreMs = clones
    .map((clone) => Duration.toMillis(clone.elapsed))
    .sort((left, right) => left - right);
  yield* Console.log(
    `restore x${CLONE_COUNT}               median ${restoreMs[Math.floor(CLONE_COUNT / 2)]?.toFixed(0)} ms (min ${restoreMs[0]?.toFixed(0)}, max ${restoreMs.at(-1)?.toFixed(0)})`,
  );
  const views = yield* Effect.forEach(clones, (clone) => readView(clone.tab));
  yield* Console.log("clone 1 state", views[0]);
  yield* Console.log(
    "Math.random() per clone (rng keep-frozen: identical)",
    views.map((view) => view.random),
  );

  const [first, second, third] = clones;
  if (first === undefined || second === undefined || third === undefined) {
    return yield* Effect.die("expected three clones");
  }
  yield* first.tab.evaluate('app.add("only in clone 1")');
  yield* second.tab.evaluate("app.click()");
  yield* Console.log("after diverging:");
  yield* Console.log("  clone 1 notes ", (yield* readView(first.tab)).notes);
  yield* Console.log("  clone 2 clicks", (yield* readView(second.tab)).clicks);
  yield* Console.log("  clone 3 notes ", (yield* readView(third.tab)).notes);
  yield* Console.log(
    `  clone 3 clock  ${yield* guestNow(third.tab)} (keep-frozen: the moment process A froze), reminder ${String(views[2]?.reminder)}`,
  );

  const host = yield* restoreClone(snapshot, {
    clock: { kind: "advance-to-host" },
    rng: { kind: "reseed-from-host" },
  });
  yield* Console.log(
    `advance-to-host + reseed-from-host: clock ${yield* guestNow(host.tab)}, random ${(yield* readView(host.tab)).random}`,
  );

  for (const run of [1, 2]) {
    const seeded = yield* restoreClone(snapshot, {
      clock: { kind: "set-explicit", epochMillis: Date.UTC(2030, 0, 1) },
      rng: { kind: "set-seed", seed: 42n },
    });
    const view = yield* readView(seeded.tab);
    yield* Console.log(
      `set-explicit 2030 + set-seed 42 #${run}: clock ${guestNow(seeded.tab)}, random ${view.random}, reminder ${String(view.reminder)}, title "${view.title}"`,
    );
  }
}, Effect.scoped);

const main = Effect.gen(function* () {
  const [mode, directory] = process.argv.slice(2);
  if (mode === "rehydrate" && directory !== undefined) {
    return yield* rehydrate(directory);
  }
  const fs = yield* FileSystem.FileSystem;
  const target =
    directory ??
    join(yield* fs.makeTempDirectory({ directory: tmpdir(), prefix: "tinybrowser-snapshot-" }), "notes");
  yield* source(target);
  const child = spawnSync(process.execPath, [import.meta.filename, "rehydrate", target], {
    stdio: "inherit",
  });
  if (child.status !== 0) {
    return yield* Effect.die(`process B exited with ${String(child.status)}`);
  }
});

NodeRuntime.runMain(main.pipe(Effect.provide(NodeFileSystem.layer)));
