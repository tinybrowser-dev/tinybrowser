import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { after, before, describe, test } from "node:test";

const PACKAGE_DIR = fileURLToPath(new URL("..", import.meta.url));
const REPO_DIR = fileURLToPath(new URL("../../..", import.meta.url));
const WASM_DIRECTORY = join(PACKAGE_DIR, "dist/wasm");
const CORE_PATH = join(WASM_DIRECTORY, "tinybrowser.core.wasm");
const HAS_WASM = existsSync(CORE_PATH);

async function loadCoreModules() {
  const names = [
    "tinybrowser.core.wasm",
    "tinybrowser.core2.wasm",
    "tinybrowser.core3.wasm",
  ];
  const entries = await Promise.all(
    names.map(async (name) => [name, await readFile(join(WASM_DIRECTORY, name))]),
  );
  return Object.fromEntries(entries);
}
const PNG_SIGNATURE = [137, 80, 78, 71, 13, 10, 26, 10];

const PLAYWRIGHT_CANDIDATES = [
  process.env.TINYBROWSER_PLAYWRIGHT_CORE,
  join(REPO_DIR, "tools/playwright/node_modules/playwright-core"),
  join(REPO_DIR, ".playwright/packages/playwright-core"),
];

async function loadChromium() {
  for (const directory of PLAYWRIGHT_CANDIDATES) {
    if (directory === undefined) continue;
    if (!existsSync(join(directory, "package.json"))) continue;
    const module = await import(
      pathToFileURL(join(directory, "index.mjs")).href
    );
    return module.chromium;
  }
  return undefined;
}

const chromium = HAS_WASM ? await loadChromium() : undefined;

const REQUIRE_LIVE = process.env.TINYBROWSER_REQUIRE_WASM_DIST === "1";
if (REQUIRE_LIVE && !HAS_WASM) {
  throw new Error(
    "TINYBROWSER_REQUIRE_WASM_DIST=1 but dist/wasm/tinybrowser.core.wasm is not built",
  );
}
if (REQUIRE_LIVE && chromium === undefined) {
  throw new Error(
    "TINYBROWSER_REQUIRE_WASM_DIST=1 but playwright-core is not installed",
  );
}

const PAGE_HTML = `<!doctype html>
<html>
<head><title>Protocol E2E</title></head>
<body>
<button id="go" type="button">Go</button>
<input id="field" type="text" value="">
<div id="out">idle</div>
<script>
  localStorage.setItem("seed", "wasm");
  document.cookie = "session=cookie-value; path=/";
  const field = document.getElementById("field");
  const out = document.getElementById("out");
  field.addEventListener("input", () => {
    out.textContent = "input:" + field.value;
  });
  document.getElementById("go").addEventListener("click", () => {
    out.textContent = "clicked:" + field.value;
  });
</script>
</body>
</html>`;

function startPageServer() {
  const server = createServer((request, response) => {
    if (request.url === "/" || request.url === "/index.html") {
      response.setHeader("content-type", "text/html; charset=utf-8");
      response.end(PAGE_HTML);
      return;
    }
    response.statusCode = 404;
    response.end("not found");
  });
  return new Promise((resolve) => {
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      resolve({
        url: `http://127.0.0.1:${address.port}/`,
        close: () =>
          new Promise((done) => {
            server.close(() => done());
            server.closeAllConnections();
          }),
      });
    });
  });
}

async function postJson(url, body) {
  const response = await fetch(url, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  const text = await response.text();
  return { status: response.status, body: text.length === 0 ? null : JSON.parse(text) };
}

async function httpJson(url, method = "GET") {
  const response = await fetch(url, { method });
  const text = await response.text();
  return { status: response.status, body: text.length === 0 ? null : JSON.parse(text) };
}

function openBidiSocket(url) {
  return new Promise((resolve, reject) => {
    const socket = new WebSocket(url);
    const pending = new Map();
    let nextId = 1;
    socket.addEventListener("message", (event) => {
      const message = JSON.parse(event.data);
      const waiter = pending.get(message.id);
      if (waiter !== undefined) {
        pending.delete(message.id);
        waiter(message);
      }
    });
    socket.addEventListener("error", () => reject(new Error("bidi socket error")));
    socket.addEventListener("open", () => {
      resolve({
        send(method, params = {}) {
          const id = nextId;
          nextId += 1;
          return new Promise((done) => {
            pending.set(id, done);
            socket.send(JSON.stringify({ id, method, params }));
          });
        },
        close() {
          socket.close();
        },
      });
    });
  });
}

const skip = HAS_WASM ? false : "dist/wasm/tinybrowser.core.wasm is not built";
const skipPlaywright =
  chromium === undefined ? "playwright-core is not installed" : skip;

describe("live protocol end to end", () => {
  let live;
  let browser;
  let serveCdp;
  let serveWebDriver;
  let createTinyBrowser;
  let headerWebSocket;
  let instantiate;

  before(async () => {
    if (HAS_WASM) {
      const promise = await import("../dist/promise/index.js");
      const wasm = await import("../dist/wasm/tinybrowser.js");
      ({ serveCdp, serveWebDriver } = promise);
      ({ createTinyBrowser, headerWebSocket } = promise);
      ({ instantiate } = wasm);
      live = await startPageServer();
      browser = await createTinyBrowser({
        instantiate,
        module: { bytes: await loadCoreModules() },
        fetch: globalThis.fetch,
        webSocket: headerWebSocket,
      });
    }
  });

  after(async () => {
    if (browser !== undefined) await browser.close();
    if (live !== undefined) await live.close();
  });

  test("real Playwright drives the Wasm component over CDP", { skip: skipPlaywright }, async () => {
    const cdp = await serveCdp(browser);
    let remote;
    try {
      remote = await chromium.connectOverCDP(cdp.url);
      const contexts = remote.contexts();
      assert.equal(contexts.length > 0, true, "a default context exists");
      const context = contexts[0];
      const page = await context.newPage();

      const response = await page.goto(live.url, { waitUntil: "load" });
      assert.equal(response?.status?.(), 200);
      assert.equal(await page.title(), "Protocol E2E");

      await page.fill("#field", "hello wasm");
      await page.click("#go");
      const state = await page.evaluate(() => ({
        text: document.getElementById("out").textContent,
        input: document.getElementById("field").value,
        storage: localStorage.getItem("seed"),
        cookie: document.cookie,
      }));
      assert.deepEqual(state, {
        text: "clicked:hello wasm",
        input: "hello wasm",
        storage: "wasm",
        cookie: "session=cookie-value",
      });

      const image = await page.screenshot();
      assert.deepEqual(Array.from(image.subarray(0, 8)), PNG_SIGNATURE);
      assert.equal(image.readUInt32BE(16) > 0, true);
      assert.equal(image.readUInt32BE(20) > 0, true);

      await page.close();
      await remote.close();
      remote = undefined;
    } finally {
      if (remote !== undefined) await remote.close();
      await cdp.close();
    }
  });

  test("WebDriver Classic and BiDi answer on one server", { skip }, async () => {
    const driver = await serveWebDriver(browser);
    try {
      const initial = await httpJson(`${driver.url}/status`);
      assert.equal(initial.status, 200);
      assert.equal(initial.body.value.ready, true);

      const created = await postJson(`${driver.url}/session`, {
        capabilities: { alwaysMatch: { browserName: "tinybrowser" } },
      });
      assert.equal(created.status, 200);
      const sessionId = created.body.value.sessionId;
      assert.equal(typeof sessionId, "string");

      const session = `${driver.url}/session/${sessionId}`;
      const navigated = await postJson(`${session}/url`, { url: live.url });
      assert.equal(navigated.status, 200);

      const title = await httpJson(`${session}/title`);
      assert.equal(title.status, 200);
      assert.equal(title.body.value, "Protocol E2E");

      const bidi = await openBidiSocket(
        `ws://127.0.0.1:${driver.port}/session/${sessionId}`,
      );
      try {
        const status = await bidi.send("session.status");
        assert.equal(status.result.ready, true);
        const tree = await bidi.send("browsingContext.getTree");
        assert.equal(tree.result.contexts.length >= 1, true);
      } finally {
        bidi.close();
      }

      const deleted = await httpJson(session, "DELETE");
      assert.equal(deleted.status, 200);

      const afterDelete = await httpJson(`${driver.url}/status`);
      assert.equal(afterDelete.body.value.ready, true);
    } finally {
      await driver.close();
    }
  });
});
