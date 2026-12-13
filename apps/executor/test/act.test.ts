import { afterAll, beforeAll, describe, expect, setDefaultTimeout, test } from "bun:test";
import { existsSync } from "node:fs";
import { createServer } from "node:http";
import type { IncomingMessage, Server, ServerResponse } from "node:http";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import type { BrowserTab, TinyBrowser } from "@tinybrowser/wasm";
import type { TinyBrowserPromise } from "@tinybrowser/wasm/promise";

import { parseActions, runActions } from "../act.js";
import { collectScrollMetrics, formatSnapshot } from "../snapshot.js";
import type { StoredRefEntry, StoredSnapshot } from "../store.js";

setDefaultTimeout(30_000);

const WASM_DIST_DIR = fileURLToPath(
  new URL("../../../packages/wasm/dist/", import.meta.url),
);
const WASM_DIRECTORY = join(WASM_DIST_DIR, "wasm");
const HAS_WASM_DIST =
  existsSync(join(WASM_DIST_DIR, "index.js")) &&
  existsSync(join(WASM_DIRECTORY, "tinybrowser.js")) &&
  existsSync(join(WASM_DIRECTORY, "tinybrowser.core.wasm"));

const APP_PATH = "/app";
const OTHER_PATH = "/other";
const TALL_PATH = "/tall";

const APP_HTML = `<!doctype html>
<html>
<head><title>Act Page</title></head>
<body>
<button id="increment">Increment</button>
<button id="async">Load later</button>
<p id="count">0</p>
<input id="name" value="">
<input id="keys">
<input id="agree" type="checkbox">
<select id="choice">
  <option value="a">Alpha</option>
  <option value="b">Beta</option>
  <option value="c">Gamma</option>
</select>
<button id="hoverbox" style="width:160px;height:48px;background:#dddddd">Hover target</button>
<input id="upload" type="file">
<div id="late"></div>
<div style="height:1200px">tall</div>
<script>
  window.__count = 0;
  window.__fill = null;
  window.__change = null;
  window.__key = null;
  window.__hover = null;
  window.__select = null;
  window.__checked = null;
  window.__upload = null;
  const count = document.getElementById("count");
  document.getElementById("increment").addEventListener("click", () => {
    window.__count += 1;
    count.textContent = String(window.__count);
  });
  document.getElementById("async").addEventListener("click", () => {
    setTimeout(() => {
      document.getElementById("late").textContent = "ready now";
    }, 50);
  });
  const name = document.getElementById("name");
  name.addEventListener("input", () => { window.__fill = name.value; });
  name.addEventListener("change", () => { window.__change = name.value; });
  const keys = document.getElementById("keys");
  keys.addEventListener("keydown", (event) => {
    window.__key = event.key + ":" + event.shiftKey + ":" + event.isTrusted;
  });
  const hoverbox = document.getElementById("hoverbox");
  hoverbox.addEventListener("pointerenter", () => { window.__hover = "entered"; });
  hoverbox.addEventListener("mouseover", () => { window.__hover = "over"; });
  const agree = document.getElementById("agree");
  agree.addEventListener("change", () => { window.__checked = agree.checked; });
  const choice = document.getElementById("choice");
  choice.addEventListener("change", () => { window.__select = choice.value; });
  const upload = document.getElementById("upload");
  upload.addEventListener("change", () => {
    const file = upload.files[0];
    window.__upload = upload.files.length + ":" + file.name + ":" + file.type;
  });
</script>
</body>
</html>`;

const OTHER_HTML = `<!doctype html>
<html><head><title>Other</title></head><body><p>other page</p></body></html>`;

const TALL_HTML = `<!doctype html>
<html><head><title>Tall</title></head><body>
<div style="height:3000px;background:#eeeeee">tall</div>
</body></html>`;

interface LiveServer {
  server: Server;
  baseUrl: string;
  close(): Promise<void>;
}

let live: LiveServer;
let browser: TinyBrowserPromise;

async function startServer(): Promise<LiveServer> {
  const server = createServer(
    (request: IncomingMessage, response: ServerResponse) => {
      const url = request.url ?? "/";
      if (url === APP_PATH) {
        response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
        response.end(APP_HTML);
        return;
      }
      if (url === OTHER_PATH) {
        response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
        response.end(OTHER_HTML);
        return;
      }
      if (url === TALL_PATH) {
        response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
        response.end(TALL_HTML);
        return;
      }
      response.writeHead(404, { "content-type": "text/plain" });
      response.end("not found");
    },
  );
  await new Promise<void>((resolve) => {
    server.listen(0, "127.0.0.1", resolve);
  });
  const address = server.address();
  if (address === null || typeof address === "string") {
    throw new Error("test server did not bind a TCP port");
  }
  return {
    server,
    baseUrl: `http://127.0.0.1:${address.port}`,
    close: async () => {
      server.closeAllConnections();
      await new Promise<void>((resolve) => server.close(() => resolve()));
    },
  };
}

function snapshotStored(tab: BrowserTab): StoredSnapshot {
  const tree = tab.getFullAXTree({
    includeIgnored: false,
    includeText: true,
    maxNodes: 2000,
    includeFrames: true,
  });
  const scroll = collectScrollMetrics(tab);
  const result = formatSnapshot({
    tree,
    url: tab.url(),
    title: tab.title(),
    scroll,
  });
  return {
    snapshotId: result.snapshotId,
    url: result.url,
    docGeneration: result.docGeneration,
    refs: result.refs,
    seenFingerprints: result.seenFingerprints,
    createdAt: Date.now(),
  };
}

function refFor(
  snapshot: StoredSnapshot,
  role: string,
  name: string,
  nth = 0,
): string {
  const entry = snapshot.refs.find(
    (candidate) =>
      candidate.role === role &&
      (candidate.name ?? "") === name &&
      candidate.nth === nth,
  );
  if (entry === undefined) {
    throw new Error(
      `no ref for ${role} ${JSON.stringify(name)} nth ${nth}`,
    );
  }
  return entry.ref;
}

function fakeRef(
  snapshot: StoredSnapshot,
  ref: string,
  name: string,
): StoredRefEntry {
  const base = snapshot.refs[0];
  if (base === undefined) throw new Error("snapshot has no refs");
  return { ...base, ref, name, nth: 99 };
}

async function openApp(): Promise<{ tab: BrowserTab; context: ReturnType<TinyBrowser["createUserContext"]> }> {
  const context = browser.createUserContext();
  const tab = context.createTab();
  const navigation = await tab.navigate(`${live.baseUrl}${APP_PATH}`, {
    waitUntil: "load",
  });
  expect(navigation.ok).toBe(true);
  return { tab, context };
}

describe("act parsing", () => {
  test("rejects unknown actions and missing select matchers", () => {
    expect(() => parseActions([{ op: "bogus" }])).toThrow(
      /unsupported action op/,
    );
    expect(() =>
      parseActions([{ op: "select", ref: "e1" }]),
    ).toThrow(/value, label, or index/);
    expect(() => parseActions([{ op: "waitFor" }])).toThrow(
      /text or selector/,
    );
  });
});

describe.if(HAS_WASM_DIST)("live act actions", () => {
  beforeAll(async () => {
    const [{ createTinyBrowser }, { instantiate }] = await Promise.all([
      import("@tinybrowser/wasm/promise"),
      import("@tinybrowser/wasm/instantiate"),
    ]);
    const { readFile } = await import("node:fs/promises");
    const names = [
      "tinybrowser.core.wasm",
      "tinybrowser.core2.wasm",
      "tinybrowser.core3.wasm",
    ];
    const bytes = Object.fromEntries(
      await Promise.all(
        names.map(
          async (name) =>
            [name, new Uint8Array(await readFile(join(WASM_DIRECTORY, name)))] as const,
        ),
      ),
    );
    live = await startServer();
    browser = await createTinyBrowser({
      instantiate,
      module: { bytes },
      fetch: globalThis.fetch,
    });
  });

  afterAll(async () => {
    await browser.close();
    await live.close();
  });
  test("clicks by ref, selector, and modifier-free pointer", async () => {
    const { tab, context } = await openApp();
    try {
      const snapshot = snapshotStored(tab);
      const byRef = await runActions(
        tab,
        [{ op: "click", ref: refFor(snapshot, "button", "Increment") }],
        { snapshotId: snapshot.snapshotId, storedSnapshot: snapshot },
      );
      expect(byRef.ok).toBe(true);
      expect(byRef.executed).toBe(1);
      expect(tab.evaluate("String(window.__count)")).toBe("1");

      const bySelector = await runActions(tab, [
        { op: "click", selector: "#increment" },
      ]);
      expect(bySelector.ok).toBe(true);
      expect(tab.evaluate("String(window.__count)")).toBe("2");
    } finally {
      tab.dispose();
      context.dispose();
    }
  });

  test("fills a field and presses a modified key", async () => {
    const { tab, context } = await openApp();
    try {
      const snapshot = snapshotStored(tab);
      const result = await runActions(
        tab,
        [
          {
            op: "fill",
            ref: refFor(snapshot, "textbox", ""),
            value: "Ada",
          },
          {
            op: "press",
            ref: refFor(snapshot, "textbox", "", 1),
            key: "Enter",
            modifiers: ["Shift"],
          },
        ],
        { snapshotId: snapshot.snapshotId, storedSnapshot: snapshot },
      );
      expect(result.ok).toBe(true);
      expect(result.executed).toBe(2);
      expect(tab.evaluate("String(window.__fill)")).toBe("Ada");
      expect(tab.evaluate("String(window.__change)")).toBe("Ada");
      expect(tab.evaluate("String(window.__key)")).toBe("Enter:true:true");
    } finally {
      tab.dispose();
      context.dispose();
    }
  });

  test("selects options by label and index", async () => {
    const { tab, context } = await openApp();
    try {
      const snapshot = snapshotStored(tab);
      const combobox = refFor(snapshot, "combobox", "");
      const result = await runActions(
        tab,
        [
          { op: "select", ref: combobox, label: "Beta" },
          { op: "select", ref: combobox, index: 2 },
        ],
        { snapshotId: snapshot.snapshotId, storedSnapshot: snapshot },
      );
      expect(result.ok).toBe(true);
      expect(result.executed).toBe(2);
      expect(tab.evaluate("String(window.__select)")).toBe("c");
    } finally {
      tab.dispose();
      context.dispose();
    }
  });

  test("checks and unchecks only when the state changes", async () => {
    const { tab, context } = await openApp();
    try {
      const snapshot = snapshotStored(tab);
      const checkbox = refFor(snapshot, "checkbox", "on");
      const checked = await runActions(
        tab,
        [
          { op: "check", ref: checkbox },
          { op: "check", ref: checkbox },
        ],
        { snapshotId: snapshot.snapshotId, storedSnapshot: snapshot },
      );
      expect(checked.ok).toBe(true);
      expect(tab.evaluate("String(window.__checked)")).toBe("true");

      const unchecked = await runActions(
        tab,
        [{ op: "uncheck", ref: checkbox }],
        { snapshotId: snapshot.snapshotId, storedSnapshot: snapshot },
      );
      expect(unchecked.ok).toBe(true);
      expect(tab.evaluate("String(window.__checked)")).toBe("false");
    } finally {
      tab.dispose();
      context.dispose();
    }
  });

  test("hovers a node and scrolls the viewport", async () => {
    const { tab, context } = await openApp();
    try {
      const snapshot = snapshotStored(tab);
      const hovered = await runActions(
        tab,
        [
          {
            op: "hover",
            ref: refFor(snapshot, "button", "Hover target"),
          },
        ],
        { snapshotId: snapshot.snapshotId, storedSnapshot: snapshot },
      );
      expect(hovered.ok).toBe(true);
      expect(hovered.executed).toBe(1);

      const scrolled = await runActions(tab, [
        { op: "scroll", direction: "down", amount: 4 },
      ]);
      expect(scrolled.ok).toBe(true);
      expect(Number(tab.evaluate("String(window.scrollY)"))).toBeGreaterThan(0);
    } finally {
      tab.dispose();
      context.dispose();
    }
  });

  test("uploads a decoded base64 file", async () => {
    const { tab, context } = await openApp();
    try {
      const snapshot = snapshotStored(tab);
      const result = await runActions(
        tab,
        [
          {
            op: "upload",
            ref: refFor(snapshot, "button", ""),
            files: [
              {
                name: "note.txt",
                mimeType: "text/plain",
                base64: btoa("hello"),
              },
            ],
          },
        ],
        { snapshotId: snapshot.snapshotId, storedSnapshot: snapshot },
      );
      expect(result.ok).toBe(true);
      expect(tab.evaluate("String(window.__upload)")).toBe(
        "1:note.txt:text/plain",
      );
    } finally {
      tab.dispose();
      context.dispose();
    }
  });

  test("waits for text produced after a click", async () => {
    const { tab, context } = await openApp();
    try {
      const snapshot = snapshotStored(tab);
      const result = await runActions(
        tab,
        [
          { op: "click", ref: refFor(snapshot, "button", "Load later") },
          { op: "waitFor", text: "ready now", timeoutMs: 2000 },
        ],
        { snapshotId: snapshot.snapshotId, storedSnapshot: snapshot },
      );
      expect(result.ok).toBe(true);
      expect(result.executed).toBe(2);
      expect(tab.text()).toContain("ready now");
    } finally {
      tab.dispose();
      context.dispose();
    }
  });

  test("rejects stale snapshots and stale refs", async () => {
    const { tab, context } = await openApp();
    try {
      const snapshot = snapshotStored(tab);
      const increment = refFor(snapshot, "button", "Increment");
      const navigation = await tab.navigate(`${live.baseUrl}${OTHER_PATH}`, {
        waitUntil: "load",
      });
      expect(navigation.ok).toBe(true);

      const staleSnapshot = await runActions(
        tab,
        [{ op: "click", ref: increment }],
        { snapshotId: snapshot.snapshotId, storedSnapshot: snapshot },
      );
      expect(staleSnapshot.ok).toBe(false);
      expect(staleSnapshot.code).toBe("stale_snapshot");
      expect(staleSnapshot.executed).toBe(0);

      await tab.navigate(`${live.baseUrl}${APP_PATH}`, { waitUntil: "load" });
      const current = snapshotStored(tab);
      const missing = {
        ...current,
        refs: [fakeRef(current, "e999", "Does Not Exist")],
      };
      const staleRef = await runActions(
        tab,
        [{ op: "click", ref: "e999" }],
        { snapshotId: current.snapshotId, storedSnapshot: missing },
      );
      expect(staleRef.ok).toBe(false);
      expect(staleRef.code).toBe("stale_ref");

      const noSnapshot = await runActions(tab, [
        { op: "click", ref: refFor(current, "button", "Increment") },
      ]);
      expect(noSnapshot.ok).toBe(false);
      expect(noSnapshot.code).toBe("stale_snapshot");
    } finally {
      tab.dispose();
      context.dispose();
    }
  });

  test("stops on the first failed action", async () => {
    const { tab, context } = await openApp();
    try {
      const snapshot = snapshotStored(tab);
      const increment = refFor(snapshot, "button", "Increment");
      const result = await runActions(
        tab,
        [
          { op: "click", ref: increment },
          { op: "click", ref: "e999" },
          { op: "click", ref: increment },
        ],
        { snapshotId: snapshot.snapshotId, storedSnapshot: snapshot },
      );
      expect(result.ok).toBe(false);
      expect(result.executed).toBe(1);
      expect(result.haltedAt).toBe(1);
      expect(result.code).toBe("stale_ref");
      expect(tab.evaluate("String(window.__count)")).toBe("1");
    } finally {
      tab.dispose();
      context.dispose();
    }
  });
});
