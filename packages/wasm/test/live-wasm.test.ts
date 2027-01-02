import { describe, test, expect, beforeAll, afterAll } from "vitest";

import { spawn, spawnSync } from "node:child_process";
import type { ChildProcess, ChildProcessByStdio } from "node:child_process";
import { createHash, generateKeyPairSync, sign } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import type { IncomingMessage, Server, ServerResponse } from "node:http";
import { createServer as createTcpServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Readable, Writable } from "node:stream";
import { fileURLToPath } from "node:url";

import {
  DomNodeError,
  ExtensionInstallError,
} from "../dist/index.js";
import type {
  DomRect,
  FetchLike,
  FrameEvent,
  LogLevel,
  PromptHandler,
  PromptRequest,
  StepResult,
  StorageState,
  TabState,
} from "../dist/index.js";
import {
  createTinyBrowser,
  headerWebSocket,
} from "../dist/promise/index.js";
import type {
  BrowserTabPromise,
  TinyBrowserPromise,
} from "../dist/promise/index.js";
import { instantiate } from "../dist/wasm/tinybrowser.js";
import {
  browseEnvironment,
  launchLiveBrowser,
  loadCoreModuleBytes,
  tcpReachable,
  waitForListening,
} from "./live-harness.js";
import { waitUntil } from "./test-support.js";

const WASM_DIRECTORY = fileURLToPath(new URL("../dist/wasm/", import.meta.url));
const FONT_PATH = fileURLToPath(
  new URL("../../../crates/renderer/testdata/tiny.ttf", import.meta.url),
);

const LOGIN_PATH = "/login";
const APP_PATH = "/app";
const CHECK_PATH = "/check";
const RESTORE_PATH = "/restore";
const BOOT_PATH = "/boot";
const BOOT_TIMEOUT_PATH = "/boot-timeout";
const BOOT_STATE_PATH = "/boot-state";
const HANG_PATH = "/hang";
const AX_PATH = "/ax";
const BLOCKED_PATH = "/blocked";
const BLOCKED_SCRIPT_PATH = "/blocked.js";
const AD_PAGE_PATH = "/ad-page";
const ADS_SCRIPT_PATH = "/ads.js";
const UBOL_PAGE_PATH = "/ubol-page";
const UBOL_AD_HOST = "doubleclick.net";
const UBOL_WEB_STORE_ID = "ddkjiahejlhfcafbddmgiahcphecmpfh";
// https://developer.chrome.com/docs/webstore/using_webstore_api — the same crx3 endpoint and product version the native Web Store install uses (`net::CHROME_FULL_VERSION`).
const UBOL_CRX_URL =
  `https://clients2.google.com/service/update2/crx?response=redirect&prodversion=152.0.7977.82` +
  `&acceptformat=crx3&x=id%3D${UBOL_WEB_STORE_ID}%26uc`;
const MODULE_PATH = "/module";
const MODULE_SCRIPT_PATH = "/module.js";
const MODULE_CHAIN_PATH = "/module-chain";
const MODULE_CHAIN_A_PATH = "/chain-a.js";
const MODULE_CHAIN_B_PATH = "/chain-b.js";
const MODULE_DYNAMIC_PATH = "/module-dynamic";
const MODULE_DYNAMIC_ROOT_PATH = "/dynamic-root.js";
const MODULE_DYNAMIC_LEAF_PATH = "/dynamic-leaf.js";
const ECHO_PATH = "/echo";
const WORKER_PATH = "/worker";
const MULTI_PATH = "/multi";
const DEFER_PATH = "/defer";
const DEFER_SCRIPT_PATH = "/defer.js";

const AX_HTML = `<!doctype html>
<html>
<head><title>AX Page</title></head>
<body>
<button id="btn">Click</button>
<input id="email" value="hello">
<input id="agree" type="checkbox">
<select id="choice">
  <option value="a">Alpha</option>
  <option value="b">Beta</option>
</select>
<div id="shadow-host"></div>
<div id="box" style="width:50px;height:20px;background:red"></div>
<div style="height:1500px">tall</div>
<iframe srcdoc="<button id='child'>Child</button>"></iframe>
<script>
  const host = document.getElementById("shadow-host");
  const root = host.attachShadow({ mode: "open" });
  const shadow = document.createElement("button");
  shadow.textContent = "Shadow Action";
  shadow.style.display = "block";
  shadow.style.width = "140px";
  shadow.style.height = "32px";
  root.appendChild(shadow);
</script>
</body>
</html>`;

const WORKER_HTML = `<!doctype html>
<html>
<body>
<p id="mark">worker page</p>
<script>
  window.__workerEvents = [];
  const source = \`
    onmessage = (event) => {
      if (event.data === "ping") { postMessage("pong"); return; }
      if (event.data === "timer") { setTimeout(() => postMessage("tick"), 0); return; }
      if (event.data === "fetch") {
        fetch(location.origin + "/echo").then(
          (response) => postMessage("status:" + response.status),
          (error) => postMessage("fetch-error:" + (error && error.message ? error.message : error)),
        );
        return;
      }
      if (event.data === "close") { self.close(); }
      if (event.data === "import-http") {
        try {
          importScripts("https://example.test/imported.js");
          postMessage("import:no-error");
        } catch (error) {
          postMessage("import:" + error.name + ":" +
            (String(error.message).includes("610") ? "issue" : String(error.message)));
        }
        return;
      }
      if (event.data === "sync-xhr") {
        try {
          const xhr = new XMLHttpRequest();
          xhr.open("GET", location.origin + "/echo", false);
          xhr.send();
          postMessage("sync:no-error");
        } catch (error) {
          postMessage("sync:" + error.name + ":" +
            (String(error.message).includes("610") ? "issue" : String(error.message)));
        }
        return;
      }
    };
  \`;
  const worker = new Worker(URL.createObjectURL(new Blob([source], { type: "text/javascript" })));
  worker.onmessage = (event) => { window.__workerEvents.push(event.data); };
  worker.onerror = (event) => { window.__workerEvents.push("error:" + event.message); };
  window.__workerSend = (data) => worker.postMessage(data);

  window.__sharedEvents = [];
  const sharedSource = \`
    onconnect = (event) => {
      const port = event.ports[0];
      port.onmessage = (message) => port.postMessage("shared:" + message.data);
      port.start();
    };
  \`;
  const shared = new SharedWorker(
    URL.createObjectURL(new Blob([sharedSource], { type: "text/javascript" })),
    "tb-live-shared",
  );
  shared.port.onmessage = (event) => { window.__sharedEvents.push(event.data); };
  shared.port.start();
  window.__sharedSend = (data) => shared.port.postMessage(data);
</script>
</body>
</html>`;

const MULTI_HTML = `<!doctype html>
<html>
<body>
<p id="mark">multi</p>
<script>
  window.__msg = null;
  window.__storage = null;
  window.__bc = null;
  addEventListener("message", (event) => {
    window.__msg = event.data;
  });
  addEventListener("storage", (event) => {
    window.__storage = event.key + "=" + event.newValue;
  });
  const channel = new BroadcastChannel("tb-live");
  channel.onmessage = (event) => {
    window.__bc = event.data;
  };
  window.__bcSend = () => channel.postMessage("broadcast-live");
  window.__ready = true;
</script>
</body>
</html>`;

interface LiveServer {
  server: Server;
  baseUrl: string;
  checkCookies: string[];
  requests: string[];
  hangStarted: () => boolean;
  close: () => Promise<void>;
}

let live: LiveServer;

const hangingResponses = new Set<ServerResponse>();

function appHtml(): string {
  return `<!doctype html>
<html>
  <body>
    <script>
      localStorage.setItem("token", "secret-123");
      localStorage.setItem("surrogate", "a\\uD800b");
      sessionStorage.setItem("step", "2");
      window.__idbDone = "pending";
      const open = indexedDB.open("tb_test", 1);
      open.onupgradeneeded = () => {
        open.result.createObjectStore("kv", { keyPath: "id" });
      };
      open.onerror = () => {
        window.__idbDone = "open-error:" + (open.error && open.error.name);
      };
      open.onsuccess = () => {
        const db = open.result;
        const transaction = db.transaction("kv", "readwrite");
        transaction.objectStore("kv").put({ id: "k1", val: "hello-idb" });
        transaction.oncomplete = () => {
          db.close();
          window.__idbDone = "ok";
        };
        transaction.onerror = () => {
          window.__idbDone = "transaction-error:" + (transaction.error && transaction.error.name);
        };
      };
    </script>
  </body>
</html>`;
}

async function startLiveServer(): Promise<LiveServer> {
  const checkCookies: string[] = [];
  const requests: string[] = [];
  let hangStarted = false;

  const server = createServer((request: IncomingMessage, response: ServerResponse) => {
    const url = request.url ?? "/";
    requests.push(url);
    if (url === AX_PATH) {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(AX_HTML);
      return;
    }
    if (url === WORKER_PATH) {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(WORKER_HTML);
      return;
    }
    if (url === MULTI_PATH) {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(MULTI_HTML);
      return;
    }
    if (url === BLOCKED_PATH) {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(
        `<!doctype html><html><body><p id="mark">blocked page</p><script src="${BLOCKED_SCRIPT_PATH}"></script></body></html>`,
      );
      return;
    }
    if (url === BLOCKED_SCRIPT_PATH) {
      response.writeHead(200, { "content-type": "text/javascript" });
      response.end("window.__blockedScript = true;");
      return;
    }
    if (url === AD_PAGE_PATH) {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(
        '<!doctype html><html><body><div id="ad-banner-1" style="width:20px;height:20px;background:red">ad</div>' +
          `<script src="${ADS_SCRIPT_PATH}"></script></body></html>`,
      );
      return;
    }
    if (url === ADS_SCRIPT_PATH) {
      response.writeHead(200, { "content-type": "text/javascript" });
      response.end("window.__adsScript = true;");
      return;
    }
    if (url === UBOL_PAGE_PATH) {
      const host = request.headers.host ?? "127.0.0.1";
      const port = host.slice(host.lastIndexOf(":") + 1);
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(
        '<!doctype html><title>uBOL page</title>' +
          '<div id="ad-banner-1" style="width:20px;height:20px;background:red">ad</div>' +
          `<script src="http://${UBOL_AD_HOST}:${port}${ADS_SCRIPT_PATH}"` +
          ` onerror="document.documentElement.dataset.ad='blocked'"` +
          ` onload="document.documentElement.dataset.ad='loaded'"></script>`,
      );
      return;
    }
    if (url === DEFER_PATH) {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.write(
        '<!doctype html><script>window.__order = [];</script>' +
          `<script defer src="${DEFER_SCRIPT_PATH}"></script>`,
      );
      setTimeout(() => {
        response.write(
          "<script>window.__order.push('inline'); window.__inline = 'yes';" +
            "addEventListener('DOMContentLoaded', () => {" +
            "window.__dcl = window.__order.join(',');" +
            "});</script>",
        );
        response.end("<p id=\"mark\">defer page</p>");
      }, 50);
      return;
    }
    if (url === DEFER_SCRIPT_PATH) {
      response.writeHead(200, { "content-type": "text/javascript" });
      response.end(
        "window.__order.push('defer'); window.__deferSaw = window.__inline;",
      );
      return;
    }
    if (url === MODULE_PATH) {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(
        `<!doctype html><html><body><p id="mark">module page</p><script type="module" src="${MODULE_SCRIPT_PATH}"></script></body></html>`,
      );
      return;
    }
    if (url === MODULE_SCRIPT_PATH) {
      response.writeHead(200, { "content-type": "text/javascript" });
      response.end(
        "document.getElementById('mark').dataset.moduleRan = 'yes';",
      );
      return;
    }
    if (url === MODULE_CHAIN_PATH) {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(
        `<!doctype html><html><body><p id="mark">chain page</p><script type="module" src="${MODULE_CHAIN_A_PATH}"></script></body></html>`,
      );
      return;
    }
    if (url === MODULE_CHAIN_A_PATH) {
      response.writeHead(200, { "content-type": "text/javascript" });
      response.end(
        `import "${MODULE_CHAIN_B_PATH}";\ndocument.getElementById('mark').dataset.a = 'yes';\nwindow.__chainA = 'a';\n`,
      );
      return;
    }
    if (url === MODULE_CHAIN_B_PATH) {
      response.writeHead(200, { "content-type": "text/javascript" });
      response.end(
        "document.getElementById('mark').dataset.b = 'yes';\nwindow.__chainB = 'b';\n",
      );
      return;
    }
    if (url === MODULE_DYNAMIC_PATH) {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(
        `<!doctype html><html><body><p id="mark">dynamic page</p><script type="module" src="${MODULE_DYNAMIC_ROOT_PATH}"></script></body></html>`,
      );
      return;
    }
    if (url === MODULE_DYNAMIC_ROOT_PATH) {
      response.writeHead(200, { "content-type": "text/javascript" });
      response.end(
        `import("${MODULE_DYNAMIC_LEAF_PATH}").then((module) => { document.getElementById('mark').dataset.dynamic = module.value; });\n`,
      );
      return;
    }
    if (url === MODULE_DYNAMIC_LEAF_PATH) {
      response.writeHead(200, { "content-type": "text/javascript" });
      response.end("export const value = 'leaf';\n");
      return;
    }
    if (url === "/timer-probe") {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(
        `<!doctype html><html><body><p id="mark">timer</p><script>window.result = 'pending'; setTimeout("import('/timer-leaf.js').then(function () { window.result = 'ok'; }, function (error) { window.result = 'err:' + error.name; })", 0);</script></body></html>`,
      );
      return;
    }
    if (url === "/timer-leaf.js") {
      response.writeHead(200, { "content-type": "text/javascript" });
      response.end("export const value = 'timer-leaf';\n");
      return;
    }
    if (url === ECHO_PATH) {
      const probe = request.headers["x-probe"] ?? "";
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(
        `<!doctype html><html><body><p id="mark">${String(probe)}</p></body></html>`,
      );
      return;
    }
    if (url === LOGIN_PATH) {
      response.writeHead(302, {
        "set-cookie": [
          "auth=persist-1; HttpOnly; Path=/; Max-Age=3600; SameSite=Lax",
          "sid=sess-2; HttpOnly; Path=/",
        ],
        location: APP_PATH,
      });
      response.end();
      return;
    }
    if (url === APP_PATH) {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(appHtml());
      return;
    }
    if (url === CHECK_PATH) {
      const cookie = request.headers.cookie ?? "";
      checkCookies.push(cookie);
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(
        `<!doctype html><html><body><div id="cookies">${cookie}</div></body></html>`,
      );
      return;
    }
    if (url === RESTORE_PATH) {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(
        '<!doctype html><html><head><title>Restored title</title></head><body><p id="mark">restored page</p></body></html>',
      );
      return;
    }
    if (url === BOOT_PATH) {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(`<!doctype html>
<html>
<body>
<p id="mark">booting</p>
<script>
  addEventListener("load", () => {
    const xhr = new XMLHttpRequest();
    xhr.open("GET", "${BOOT_STATE_PATH}");
    xhr.timeout = 5000;
    xhr.onloadend = () => {
      document.getElementById("mark").textContent = "booted:" + xhr.status;
    };
    xhr.send();
  });
</script>
</body>
</html>`);
      return;
    }
    if (url === BOOT_TIMEOUT_PATH) {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(`<!doctype html>
<html>
<body>
<p id="mark">booting</p>
<script>
  addEventListener("load", () => {
    const xhr = new XMLHttpRequest();
    xhr.open("GET", "${HANG_PATH}");
    xhr.timeout = 300;
    xhr.ontimeout = () => {
      document.getElementById("mark").textContent = "timed-out";
    };
    xhr.send();
  });
</script>
</body>
</html>`);
      return;
    }
    if (url === BOOT_STATE_PATH) {
      setTimeout(() => {
        if (response.destroyed || response.writableEnded) return;
        response.writeHead(200, { "content-type": "text/plain" });
        response.end("state");
      }, 500);
      return;
    }
    if (url === HANG_PATH) {
      hangStarted = true;
      hangingResponses.add(response);
      response.on("close", () => hangingResponses.delete(response));
      return;
    }
    response.writeHead(404, { "content-type": "text/plain" });
    response.end("not found");
  });

  await new Promise<void>((resolve) => {
    server.listen(0, "127.0.0.1", resolve);
  });
  const address = server.address();
  if (address === null || typeof address === "string") {
    throw new Error("live server did not bind a TCP port");
  }

  return {
    server,
    baseUrl: `http://127.0.0.1:${address.port}`,
    checkCookies,
    requests,
    hangStarted: () => hangStarted,
    close: async () => {
      for (const response of [...hangingResponses]) response.destroy();
      hangingResponses.clear();
      server.closeAllConnections();
      await new Promise<void>((resolve) => { server.close(() => resolve()); });
    },
  };
}

interface LaunchOptions {
  loadFonts?: () => Promise<readonly Uint8Array[]>;
  onUserPrompt?: PromptHandler;
  proxy?: string;
  resolve?: readonly string[];
  tlsCa?: readonly string[];
  allowUserScripts?: boolean;
  fetch?: FetchLike;
}

function launchBrowser(
  options: LaunchOptions = {},
): Promise<TinyBrowserPromise> {
  return launchLiveBrowser(WASM_DIRECTORY, options);
}

async function withBrowser<T>(
  run: (browser: TinyBrowserPromise) => Promise<T>,
  options: LaunchOptions = {},
): Promise<T> {
  const browser = await launchBrowser(options);
  try {
    return await run(browser);
  } finally {
    await browser.close();
  }
}

async function stepUntil(
  tab: BrowserTabPromise,
  expression: string,
  done: (value: string) => boolean,
  timeoutMs = 2_000,
): Promise<string> {
  return waitUntil(`the tab to reach ${expression}`, timeoutMs, async () => {
    let value = await tab.evaluate(expression);
    if (done(value)) return value;
    await tab.step();
    value = await tab.evaluate(expression);
    return done(value) ? value : undefined;
  });
}

async function settle(tab: BrowserTabPromise, attempts = 200): Promise<void> {
  for (let attempt = 0; attempt < attempts; attempt += 1) {
    if ((await tab.step()).settled) return;
  }
}

async function collectEvents(
  tab: BrowserTabPromise,
  attempts = 20,
): Promise<StepResult["events"]> {
  const events: StepResult["events"] = [];
  return waitUntil("the tab to settle", 2_000, async () => {
    for (let attempt = 0; attempt < attempts; attempt += 1) {
      const step = await tab.step();
      events.push(...step.events);
      if (step.settled && step.delayMs === null) return events;
    }
    return undefined;
  });
}

async function observeEvents(
  tab: BrowserTabPromise,
  onEvent: (event: FrameEvent) => void,
): Promise<() => Promise<void>> {
  const iterator = (await tab.events())[Symbol.asyncIterator]();
  let stopped = false;
  const loop = (async () => {
    while (!stopped) {
      const next = await iterator.next();
      if (next.done) break;
      onEvent(next.value);
    }
  })();
  return async () => {
    stopped = true;
    await iterator.return?.(undefined);
    await loop.catch(() => undefined);
  };
}

async function downloadUbolCrx(): Promise<Uint8Array | null> {
  let response: Response;
  try {
    response = await fetch(UBOL_CRX_URL, { redirect: "follow" });
  } catch {
    return null;
  }
  if (!response.ok) {
    throw new Error(`the Chrome Web Store answered ${response.status}`);
  }
  return new Uint8Array(await response.arrayBuffer());
}

async function ubolPopupMessage(
  popup: BrowserTabPromise,
  request: Record<string, string>,
): Promise<string> {
  await popup.evaluate(`(() => {
    globalThis.__tbUbolReply = 'pending';
    chrome.runtime.sendMessage(${JSON.stringify(request)}).then(
      (value) => { globalThis.__tbUbolReply = JSON.stringify(value) ?? 'undefined'; },
      (error) => {
        globalThis.__tbUbolReply = 'error:' + String(error && error.message ? error.message : error);
      },
    );
  })();`);
  return stepUntil(
    popup,
    "String(globalThis.__tbUbolReply ?? '')",
    (value) => value !== "" && value !== "pending",
    120_000,
  );
}

async function waitForUbolMode(popup: BrowserTabPromise, expected: string): Promise<void> {
  await waitUntil(
    `uBlock Origin Lite to store filtering mode ${expected}`,
    120_000,
    async () => {
      const reply = await ubolPopupMessage(popup, {
        what: "getFilteringMode",
        hostname: "127.0.0.1",
      });
      if (reply.startsWith("error:")) {
        throw new Error(`the uBlock Origin Lite popup answered ${reply}`);
      }
      return reply === expected ? true : undefined;
    },
  );
}

async function waitForUbolCosmeticScript(
  popup: BrowserTabPromise,
  present: boolean,
): Promise<void> {
  await waitUntil(
    `uBlock Origin Lite ${present ? "to register" : "to drop"} css-generic-some`,
    120_000,
    async () => {
      const reply = await ubolPopupMessage(popup, {
        what: "getRegisteredContentScripts",
      });
      if (reply.startsWith("error:")) {
        throw new Error(`the uBlock Origin Lite popup answered ${reply}`);
      }
      const scripts: unknown = JSON.parse(reply);
      if (!Array.isArray(scripts)) {
        throw new Error(`the uBlock Origin Lite popup answered ${reply}`);
      }
      return scripts.includes("css-generic-some") === present ? true : undefined;
    },
  );
}

async function clickUbolLevel(popup: BrowserTabPromise, level: number): Promise<void> {
  const rect = JSON.parse(
    await popup.evaluate(`(() => {
      const el = document.querySelector('.filteringModeSlider span[data-level="${level}"]');
      if (el === null) return 'null';
      const r = el.getBoundingClientRect();
      return JSON.stringify({ x: r.left + r.width / 2, y: r.top + r.height / 2 });
    })()`),
  ) as { x: number; y: number } | null;
  expect(rect).not.toBeNull();
  if (rect === null) return;
  for (const tag of ["pointer-move", "pointer-down", "pointer-up"] as const) {
    await popup.dispatchInput({
      tag,
      val: { x: rect.x, y: rect.y, button: 0 },
    });
  }
  await popup.step();
}

beforeAll(async () => {
  live = await startLiveServer();
});

afterAll(async () => {
  await live.close();
});

describe("live Wasm integration", () => {
  test("rejects network options the wasm surface cannot apply", async () => {
    const cases: Array<[string, LaunchOptions]> = [
      ["proxy", { proxy: "http://proxy.test:8080" }],
      ["resolve", { resolve: ["example.test=127.0.0.1"] }],
      [
        "tlsCa",
        {
          tlsCa: [
            "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n",
          ],
        },
      ],
    ];
    for (const [option, options] of cases) {
      await expect(launchBrowser(options)).rejects.toThrow(
        `${option} is not supported by the wasm surface`,
      );
    }
  });

  test("storageState and tabState round-trip through a brand-new context and tab", async () => {
    await withBrowser(async (browser) => {
      const loginUrl = `${live.baseUrl}${LOGIN_PATH}`;
      const checkUrl = `${live.baseUrl}${CHECK_PATH}`;

      const context = await browser.createUserContext();
      const tab = await context.createTab();

      try {
        const navigation = await tab.navigate(loginUrl, { waitUntil: "load" });
        expect(navigation.ok).toBe(true);
        expect(navigation.reason).toBe("load");
        expect(await tab.url()).toBe(`${live.baseUrl}${APP_PATH}`);

        const idbDone = await stepUntil(
          tab,
          "window.__idbDone",
          (value) => value === "ok",
        );
        expect(idbDone).toBe("ok");

        const savedStorage = await context.exportStorageState();
        const savedTab = await tab.exportTabState();

        const auth = savedStorage.cookies.find((cookie) => cookie.name === "auth");
        expect(auth).toBeDefined();
        expect(auth).toMatchObject({
          name: "auth",
          value: "persist-1",
          path: "/",
          httpOnly: true,
          sameSite: "Lax",
        });
        expect(auth?.expires).toBeGreaterThan(0);

        const sid = savedStorage.cookies.find((cookie) => cookie.name === "sid");
        expect(sid).toBeDefined();
        expect(sid).toMatchObject({
          name: "sid",
          value: "sess-2",
          path: "/",
          httpOnly: true,
        });
        expect(sid?.expires).toBe(-1);

        const origin = savedStorage.origins.find(
          (candidate) => candidate.origin === live.baseUrl,
        );
        expect(origin).toBeDefined();
        expect(origin?.localStorage).toContainEqual({
          name: "token",
          value: "secret-123",
        });
        expect(origin?.localStorage).toContainEqual({
          name: "surrogate",
          value: "a\uD800b",
        });

        const indexedDbOrigin = savedStorage.indexedDB?.find(
          (candidate) => candidate.origin === live.baseUrl,
        );
        expect(indexedDbOrigin).toBeDefined();
        expect(indexedDbOrigin?.entries.length).toBeGreaterThan(0);
        expect(JSON.stringify(indexedDbOrigin?.entries)).toContain("k1");
        expect(JSON.stringify(indexedDbOrigin?.entries)).toContain("hello-idb");

        const sessionOrigin = savedTab.sessionStorage.find(
          (candidate) => candidate.origin === live.baseUrl,
        );
        expect(sessionOrigin).toBeDefined();
        expect(sessionOrigin?.entries).toContainEqual({ key: "step", value: "2" });

        expect(savedTab.history).toContainEqual({
          tag: "remote",
          val: `${live.baseUrl}${APP_PATH}`,
        });
        expect(savedTab.historyIndex).toBe(savedTab.history.length - 1);

        const roundTrippedStorage: StorageState = JSON.parse(
          JSON.stringify(savedStorage),
        );
        const roundTrippedTab: TabState = JSON.parse(JSON.stringify(savedTab));
        expect(roundTrippedStorage).toEqual(savedStorage);
        expect(roundTrippedTab).toEqual(savedTab);
        expect(JSON.stringify(savedStorage)).toContain('"value":"secret-123"');
        expect(JSON.stringify(savedStorage)).not.toContain(String.raw`\"secret-123\"`);
        expect(JSON.stringify(savedTab)).toContain('"value":"2"');
        expect(JSON.stringify(savedTab)).not.toContain(String.raw`\"2\"`);

        await tab.close();
        await context.close();

        const nextContext = await browser.createUserContext({
          storageState: roundTrippedStorage,
        });
        const nextTab = await nextContext.createTab();
        try {
          await nextTab.importTabState(roundTrippedTab);
          const checkNavigation = await nextTab.navigate(checkUrl, {
            waitUntil: "load",
          });
          expect(checkNavigation.ok).toBe(true);
          expect(checkNavigation.reason).toBe("load");

          const receivedCookies = live.checkCookies.at(-1) ?? "";
          expect(receivedCookies).toContain("auth=persist-1");
          expect(receivedCookies).toContain("sid=sess-2");
          expect(
            await nextTab.evaluate("document.getElementById('cookies').textContent"),
          ).toBe(receivedCookies);

          expect(await nextTab.evaluate("localStorage.getItem('token')")).toBe("secret-123");
          expect(
            await nextTab.evaluate(String.raw`localStorage.getItem('surrogate') === 'a\uD800b'`),
          ).toBe("true");
          expect(await nextTab.evaluate("sessionStorage.getItem('step')")).toBe("2");

          await nextTab.evaluate(`(function () {
            window.__idbValue = "pending";
            const open = indexedDB.open("tb_test", 1);
            open.onerror = () => {
              window.__idbValue = "open-error:" + (open.error && open.error.name);
            };
            open.onsuccess = () => {
              const db = open.result;
              const transaction = db.transaction("kv");
              const get = transaction.objectStore("kv").get("k1");
              get.onsuccess = () => {
                db.close();
                window.__idbValue = get.result ? String(get.result.val) : "missing";
              };
              get.onerror = () => {
                window.__idbValue = "get-error";
              };
            };
            return "started";
          })()`);
          const idbValue = await stepUntil(
            nextTab,
            "window.__idbValue",
            (value) => value !== "pending" && value !== "started",
          );
          expect(idbValue).toBe("hello-idb");
        } finally {
          await nextTab.close();
          await nextContext.close();
        }
      } finally {
        await tab.close();
        await context.close();
      }
    });
  });

  test("restoreTabState loads the saved entry without growing history", async () => {
    await withBrowser(async (browser) => {
      const restoreUrl = `${live.baseUrl}${RESTORE_PATH}`;
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      let saved: TabState;
      try {
        const navigation = await tab.navigate(restoreUrl, { waitUntil: "load" });
        expect(navigation.ok).toBe(true);
        expect(await tab.title()).toBe("Restored title");
        saved = await tab.exportTabState();
        expect(saved.url).toBe(restoreUrl);
        expect(saved.historyIndex).toBe(saved.history.length - 1);
      } finally {
        await tab.close();
        await context.close();
      }

      const restoredContext = await browser.createUserContext();
      const restored = await restoredContext.createTab();
      try {
        const result = await restored.restoreTabState(saved, {
          waitUntil: "load",
        });
        expect(result.ok).toBe(true);
        expect(result.reason).toBe("load");
        expect(await restored.url()).toBe(restoreUrl);
        expect(await restored.title()).toBe("Restored title");
        expect(
          await restored.evaluate("document.getElementById('mark').textContent"),
        ).toBe("restored page");

        const after = await restored.exportTabState();
        expect(after.history).toEqual(saved.history);
        expect(after.historyIndex).toBe(saved.historyIndex);
        expect(after.history.length).toBe(saved.history.length);
      } finally {
        await restored.close();
        await restoredContext.close();
      }
    });
  });

  test("restoreTabState settles a boot XHR started after load", async () => {
    await withBrowser(async (browser) => {
      const bootUrl = `${live.baseUrl}${BOOT_PATH}`;
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      let saved: TabState;
      try {
        const navigation = await tab.navigate(bootUrl, { waitUntil: "load" });
        expect(navigation.ok).toBe(true);
        saved = await tab.exportTabState();
      } finally {
        await tab.close();
        await context.close();
      }

      const restoredContext = await browser.createUserContext();
      const restored = await restoredContext.createTab();
      try {
        const result = await restored.restoreTabState(saved);
        expect(result.ok).toBe(true);
        expect(
          await restored.evaluate("document.getElementById('mark').textContent"),
        ).toBe("booted:200");
      } finally {
        await restored.close();
        await restoredContext.close();
      }
    });
  });

  test("restoreTabState pumps a boot XHR until its timeout fires", async () => {
    await withBrowser(async (browser) => {
      const bootUrl = `${live.baseUrl}${BOOT_TIMEOUT_PATH}`;
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      let saved: TabState;
      try {
        const navigation = await tab.navigate(bootUrl, { waitUntil: "load" });
        expect(navigation.ok).toBe(true);
        saved = await tab.exportTabState();
      } finally {
        await tab.close();
        await context.close();
      }

      const restoredContext = await browser.createUserContext();
      const restored = await restoredContext.createTab();
      try {
        const result = await restored.restoreTabState(saved);
        expect(result.ok).toBe(true);
        expect(
          await restored.evaluate("document.getElementById('mark').textContent"),
        ).toBe("timed-out");
      } finally {
        await restored.close();
        await restoredContext.close();
      }
    });
  });

  test("fonts load lazily on render for an already-open tab", async () => {
    let fontCalls = 0;
    await withBrowser(
      async (browser) => {
        const context = await browser.createUserContext();
        const tab = await context.createTab();
        await tab.setContent(
          "<!doctype html><p>before fonts</p>",
          "http://tinybrowser.invalid/",
        );
        try {
          expect(fontCalls).toBe(0);

          const mounted = await tab.setContent(
            "<!doctype html><p>mounted before fonts</p>",
            "http://tinybrowser.invalid/",
          );
          expect(mounted.ok).toBe(true);
          expect(fontCalls).toBe(0);
          expect(await tab.evaluate("6 * 7")).toBe("42");
          expect(await tab.text()).toBe("mounted before fonts");
          expect(fontCalls).toBe(0);

          const first = await tab.render(160, 80);
          expect(fontCalls).toBe(1);
          expect(first.width).toBe(160);
          expect(first.height).toBe(80);
          expect(first.rgba.length).toBe(160 * 80 * 4);

          const second = await tab.render(160, 80);
          expect(fontCalls).toBe(1);
          expect(second.rgba.length).toBe(160 * 80 * 4);
        } finally {
          await tab.close();
          await context.close();
        }
      },
      {
        loadFonts: async () => {
          fontCalls += 1;
          return [readFileSync(FONT_PATH)];
        },
      },
    );
  });

  test("evaluate interrupts an infinite loop and survives a huge timeout", async () => {
    await withBrowser(async (browser) => {
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      await tab.setContent(
        "<!doctype html><p>bounded",
        "http://tb.test/",
      );
      try {
        const started = performance.now();
        let interrupted: unknown;
        try {
          await tab.evaluate("while (true) {}", { timeoutMs: Number(50) });
        } catch (error) {
          interrupted = error;
        }
        const elapsedMs = performance.now() - started;

        expect(interrupted).toBeInstanceOf(Error);
        expect(String(interrupted)).toContain("interrupted");
        expect(elapsedMs).toBeLessThan(500);
        expect(await tab.evaluate("1 + 1")).toBe("2");
        expect(await tab.evaluate("21 + 21", { timeoutMs: Number(Number.MAX_SAFE_INTEGER) })).toBe("42");
      } finally {
        await tab.close();
        await context.close();
      }
    });
  });

  // https://tc39.es/ecma262/#sec-agents — the page must get a catchable RangeError before the host engine runs out of stack.
  test("deep page recursion throws a catchable RangeError and the tab keeps working", async () => {
    const shapes = [
      "f()",
      "[0].forEach(f)",
      "JSON.parse('[0]', f)",
      "f.apply(null, [])",
      "Reflect.apply(f, null, [])",
      "[2, 1].sort(() => (f(), 0))",
      "({ get x() { return f() } }).x",
      "String({ toString: f })",
      "new Proxy({}, { get: f }).x",
    ];
    await withBrowser(async (browser) => {
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      await tab.setContent("<!doctype html><p>deep", "http://tb.test/");
      try {
        for (const shape of shapes) {
          const result = await tab.evaluate(
            `(() => { function f() { return ${shape} } try { f(); return "returned" } catch (error) { return error.name } })()`,
          );
          expect({ shape, result }).toEqual({ shape, result: "RangeError" });
        }
        expect(await tab.evaluate("1 + 1")).toBe("2");
      } finally {
        await tab.close();
        await context.close();
      }
    });
  });

  // https://drafts.csswg.org/css-transitions-1/#starting — the wasm build is the 32-bit one, and the two dropped nodes make the engine reuse their slots for the ones that transition.
  test("a transition on an element in a reused node slot reaches its end value", async () => {
    await withBrowser(async (browser) => {
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      await tab.setContent(
        "<!doctype html><style>p{color:rgb(72,72,72);transition:color .1s}.done p{color:rgb(148,148,148)}</style><body><div></div><ul></ul>",
        "http://transition.test/",
      );
      try {
        await tab.evaluate(
          "const scratch = document.querySelector('div'); scratch.innerHTML = '<i></i><i></i>'; scratch.innerHTML = ''",
        );
        await tab.evaluate(
          "document.querySelector('ul').innerHTML = '<li><p>todo</p></li>'; window.ended = []; document.querySelector('p').addEventListener('transitionend', (event) => ended.push(event.propertyName))",
        );
        expect(await tab.evaluate("getComputedStyle(document.querySelector('p')).color")).toBe("rgb(72, 72, 72)");
        await tab.evaluate("document.querySelector('li').className = 'done'");
        await stepUntil(tab, "String(ended)", (value) => value === "color");
        expect(await tab.evaluate("getComputedStyle(document.querySelector('p')).color")).toBe("rgb(148, 148, 148)");
      } finally {
        await tab.close();
        await context.close();
      }
    });
  });

  test("an AbortSignal stops the pump without cancelling the navigation exchange", async () => {
    await withBrowser(async (browser) => {
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      try {
        const controller = new AbortController();
        const started = performance.now();
        const pending = tab.navigate(`${live.baseUrl}${HANG_PATH}`, {
          signal: controller.signal,
        });

        await waitUntil("the hanging navigation", 2_000, () => live.hangStarted() ? true : undefined);
        expect(browser.bridge.inFlightFor(tab.owner)).toBe(1);

        controller.abort();
        const result = await pending;
        const elapsedMs = performance.now() - started;

        expect(result.ok).toBe(false);
        expect(result.reason).toBe("aborted");
        expect(elapsedMs).toBeLessThan(2_000);
        const owner = tab.owner;
        expect(browser.bridge.inFlightFor(owner)).toBe(1);

        await tab.close();
        expect(browser.bridge.inFlightFor(owner)).toBe(0);
      } finally {
        await tab.close();
        await context.close();
      }
    });
  });
});

const PNG_SIGNATURE = [137, 80, 78, 71, 13, 10, 26, 10];

function pngDimensions(bytes: Uint8Array): { width: number; height: number } {
  const view = new DataView(
    bytes.buffer,
    bytes.byteOffset,
    bytes.byteLength,
  );
  return { width: view.getUint32(16), height: view.getUint32(20) };
}

function findAx(
  tree: { nodes: Array<{ role: string; name?: string; handle: unknown }> },
  role: string,
  name?: string,
) {
  const node = tree.nodes.find(
    (candidate) =>
      candidate.role === role &&
      (name === undefined || candidate.name === name),
  );
  if (node === undefined) {
    throw new Error(`no ${role}${name === undefined ? "" : ` named ${name}`}`);
  }
  return node.handle as {
    frame: bigint;
    node: bigint;
    documentGeneration: bigint;
  };
}

describe("live Wasm 0.9.0 surface", () => {
  test("AX tree, DOM handles, frames, and stale handles", async () => {
    await withBrowser(async (browser) => {
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      try {
        const mounted = await tab.setContent(AX_HTML, "http://ax.test/", {
          waitUntil: "load",
        });
        expect(mounted.ok).toBe(true);
        await tab.setViewport(800, 600);
        await settle(tab);

        const tree = await tab.getFullAXTree();
        expect(tree.nodes.length).toBeGreaterThan(0);
        expect(tree.mutationEpoch).toBeGreaterThan(0n);

        const textbox = findAx(tree, "textbox");
        const checkbox = findAx(tree, "checkbox");
        const combobox = findAx(tree, "combobox");
        expect(checkbox).toBeDefined();
        expect(combobox).toBeDefined();

        const button = findAx(tree, "button", "Click");
        const shadow = findAx(tree, "button", "Shadow Action");
        expect(shadow.frame).toBe(0n);

        expect((await tab.getFullAXTree({ maxNodes: 3 })).truncated).toBe(true);
        expect((await tab.getFullAXTree({ includeText: false })).nodes.length).toBeLessThan(
          tree.nodes.length,
        );

        const axNode = await tab.getPartialAXTree(button);
        expect(axNode.role).toBe("button");
        expect(axNode.handle).toEqual(button);

        const state = await tab.nodeState(textbox);
        expect(state.tagName).toBe("INPUT");
        expect(state.value).toBe("hello");
        expect(state.visible).toBe(true);
        expect(state.enabled).toBe(true);
        expect(state.editable).toBe(true);
        expect(state.focused).toBe(false);

        const attributes = await tab.nodeAttributes(textbox);
        expect(attributes).toContainEqual(["id", "email"]);
        expect(attributes.some(([name]) => name === "value")).toBe(true);

        const box = await tab.nodeBox(textbox);
        expect(box).not.toBeNull();
        expect(box?.width).toBeGreaterThan(0);
        expect(box?.height).toBeGreaterThan(0);
        const quads = await tab.nodeQuads(textbox);
        expect(quads.length).toBeGreaterThan(0);
        const quad: DomRect | undefined = quads[0];
        expect(quad?.width).toBeGreaterThan(0);

        await tab.scrollIntoView(button);
        await tab.focusNode(textbox);
        expect((await tab.nodeState(textbox)).focused).toBe(true);

        const hit = await tab.hitTest(5, 5);
        expect(hit).not.toBeNull();
        expect(await tab.querySelector("#email")).toEqual(textbox);
        const inputs = await tab.querySelectorAll("input");
        expect(inputs.length).toBe(2);
        expect(
          (await tab.querySelectorAll("option", combobox)).length,
        ).toBeGreaterThan(0);

        const frames = await tab.frames();
        expect(frames[0]).toEqual({ id: 0n, url: "http://ax.test/" });
        const child = frames.find((frame) => frame.id !== 0n);
        expect(child).toBeDefined();
        expect(child?.parent).toBe(0n);
        expect(
          await tab.evaluate("document.body.textContent", { frame: child?.id ?? 0n }),
        ).toBe("Child");

        const size = await tab.contentSize();
        expect(size.height).toBeGreaterThanOrEqual(1200);
        expect(size.width).toBeGreaterThan(0);
        expect((await tab.contentSize(child?.id ?? 0n)).height).toBeGreaterThan(0);

        const generation = await tab.documentGeneration();
        await tab.setContent("<button>Next</button>", "http://ax.test/next", {
          waitUntil: "load",
        });
        expect(await tab.documentGeneration()).not.toBe(generation);

        let stale: unknown;
        try {
          await tab.nodeBox(textbox);
        } catch (error) {
          stale = error;
        }
        expect(stale).toBeInstanceOf(DomNodeError);
        expect((stale as DomNodeError).code).toBe("stale");

        let missing: unknown;
        try {
          await tab.nodeState({
            frame: 0n,
            node: 18_446_744_073_709_551_615n,
            documentGeneration: await tab.documentGeneration(),
          });
        } catch (error) {
          missing = error;
        }
        expect(missing).toBeInstanceOf(DomNodeError);
        expect((missing as DomNodeError).code).toBe("missing");
      } finally {
        await tab.close();
        await context.close();
      }
    });
  });

  test("events, bindings, init scripts, and stop-loading", async () => {
    await withBrowser(async (browser) => {
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      await tab.setContent("<p>events</p>", "http://events.test/");
      try {
        const contextScript = await context.addPreloadScript(
          "window.__contextInit = (window.__contextInit || 0) + 1;",
        );
        expect(typeof contextScript).toBe("bigint");
        const tabScript = await tab.addPreloadScript(
          "window.__tabInit = (window.__tabInit || 0) + 1;",
        );
        expect(typeof tabScript).toBe("bigint");

        const mounted = await tab.setContent(
          "<p>init</p>",
          "http://init.test/",
        );
        expect(mounted.ok).toBe(true);
        expect(await tab.evaluate("window.__contextInit")).toBe("1");
        expect(await tab.evaluate("window.__tabInit")).toBe("1");

        await context.removePreloadScript(contextScript);
        await tab.removePreloadScript(tabScript);
        await tab.setContent("<p>second</p>", "http://init.test/second");
        expect(await tab.evaluate("typeof window.__contextInit")).toBe("undefined");
        expect(await tab.evaluate("typeof window.__tabInit")).toBe("undefined");

        await tab.addBinding("probe");
        await tab.evaluate("console.log('hello-live')");
        await tab.evaluate("probe('payload-live')");
        await tab.evaluate(
          "setTimeout(function () { throw new Error('boom-live') }, 0)",
        );
        const events = await collectEvents(tab);

        const consoleEvent = events.find((event) => event.event.tag === "console");
        expect(consoleEvent).toBeDefined();
        if (consoleEvent?.event.tag === "console") {
          expect(consoleEvent.event.val[0]).toBe("log");
          expect(consoleEvent.event.val[1]).toContain("hello-live");
        }

        const bindingEvent = events.find((event) => event.event.tag === "binding");
        expect(bindingEvent).toBeDefined();
        if (bindingEvent?.event.tag === "binding") {
          expect(bindingEvent.event.val[0]).toBe("probe");
          expect(bindingEvent.event.val[1]).toContain("payload-live");
        }

        const exceptionEvent = events.find(
          (event) => event.event.tag === "exception-thrown",
        );
        expect(exceptionEvent).toBeDefined();
        if (exceptionEvent?.event.tag === "exception-thrown") {
          expect(exceptionEvent.event.val.text).toContain("boom-live");
        }

        await tab.stopLoading();
        const stepped = await tab.step();
        expect(
          stepped.events.some((event) => event.event.tag === "load-stopped"),
        ).toBe(true);
      } finally {
        await tab.close();
        await context.close();
      }
    });
  });

  // https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationStarted
  test("navigation-began reports navigations the embedder starts, reloads included", async () => {
    await withBrowser(async (browser) => {
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      const url = `${live.baseUrl}${AX_PATH}`;
      const began: string[] = [];
      const stopEvents = await observeEvents(tab, (entry) => {
        if (entry.frame === 0n && entry.event.tag === "navigation-began") {
          began.push(entry.event.val);
        }
      });
      try {
        expect((await tab.navigate(url)).ok).toBe(true);
        expect((await tab.reload()).ok).toBe(true);
        await waitUntil("navigation-began events", 2_000, () =>
          began.length >= 2 ? true : undefined,
        );
        expect(began).toEqual([url, url]);
      } finally {
        await tab.close();
        await stopEvents();
        await context.close();
      }
    });
  });

  // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigation-must-be-a-replace
  test("the first navigation replaces the initial about:blank entry", async () => {
    await withBrowser(async (browser) => {
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      try {
        expect((await tab.navigate(`${live.baseUrl}${AX_PATH}`)).ok).toBe(true);
        expect(await tab.evaluate("String(history.length)")).toBe("1");
        expect(await tab.canGoBack()).toBe(false);
        expect((await tab.navigate(`${live.baseUrl}${APP_PATH}`)).ok).toBe(true);
        expect(await tab.evaluate("String(history.length)")).toBe("2");
        expect(await tab.canGoBack()).toBe(true);
      } finally {
        await tab.close();
        await context.close();
      }
    });
  });

  // https://html.spec.whatwg.org/multipage/document-sequences.html#creating-a-new-browsing-context
  test("the initial about:blank document reports no load lifecycle", async () => {
    await withBrowser(async (browser) => {
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      const lifecycle: string[] = [];
      const stopEvents = await observeEvents(tab, (entry) => {
        if (entry.frame !== 0n) return;
        const tag = entry.event.tag;
        if (tag === "dom-content-loaded" || tag === "load" || tag === "navigated") {
          lifecycle.push(tag);
        }
      });
      try {
        tab.raw.render(64, 64);
        await settle(tab);
        expect(lifecycle).toEqual([]);
        expect((await tab.navigate(`${live.baseUrl}${AX_PATH}`)).ok).toBe(true);
        await waitUntil("navigation lifecycle events", 2_000, () =>
          lifecycle.includes("navigated") && lifecycle.includes("load")
            ? true
            : undefined,
        );
        expect(lifecycle).toContain("navigated");
        expect(lifecycle).toContain("load");
      } finally {
        await tab.close();
        await stopEvents();
        await context.close();
      }
    });
  });

  test("screenshot formats and render preserving the live viewport", async () => {
    await withBrowser(async (browser) => {
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      await tab.setContent(
        "<!doctype html><html><body style='margin:0;background:#ff0000'>" +
          "<div style='width:400px;height:300px;background:#00ff00'></div>" +
          "</body></html>",
        "http://shot.test/",
      );
      try {
        await tab.setViewport(320, 240);
        await settle(tab);

        const png = await tab.captureScreenshot({ width: 100, height: 80 });
        expect(Array.from(png.subarray(0, 8))).toEqual(PNG_SIGNATURE);
        expect(pngDimensions(png)).toEqual({ width: 100, height: 80 });

        const jpeg = await tab.captureScreenshot({
          width: 64,
          height: 48,
          format: { tag: "jpeg", quality: 75 },
        });
        expect(Array.from(jpeg.subarray(0, 2))).toEqual([0xff, 0xd8]);

        const clipped = await tab.captureScreenshot({
          width: 100,
          height: 80,
          clip: { x: 10, y: 5, width: 20, height: 15 },
          omitBackground: true,
        });
        expect(pngDimensions(clipped)).toEqual({ width: 20, height: 15 });

        expect((await tab.captureScreenshot({ width: 100, height: 80 })).length).toBeGreaterThan(
          24,
        );

        expect(await tab.evaluate("String(window.innerWidth)")).toBe("320");
        const rendered = await tab.render(80, 60);
        expect(rendered.width).toBe(80);
        expect(rendered.height).toBe(60);
        expect(rendered.rgba.length).toBe(80 * 60 * 4);
        expect(await tab.evaluate("String(window.innerWidth)")).toBe("320");
      } finally {
        await tab.close();
        await context.close();
      }
    });
  });

  test("device scale factor scales the live viewport captures", async () => {
    await withBrowser(async (browser) => {
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      await tab.setContent(
        "<!doctype html><html><body style='margin:0;background:#ff0000'>" +
          "<style>@media (resolution: 2dppx){body{background:#0000ff}}</style>" +
          "</body></html>",
        "http://dsf.test/",
      );
      try {
        await tab.setViewport(160, 120);
        await tab.setDeviceScaleFactor(2);
        await settle(tab);

        expect(await tab.deviceScaleFactor()).toBe(2);
        expect(await tab.evaluate("String(window.devicePixelRatio)")).toBe("2");
        expect(
          await tab.evaluate("String(matchMedia('(resolution: 2dppx)').matches)"),
        ).toBe("true");

        const rendered = await tab.render(160, 120);
        expect(rendered.width).toBe(320);
        expect(rendered.height).toBe(240);
        expect(rendered.rgba.length).toBe(320 * 240 * 4);

        const png = await tab.captureScreenshot({ width: 160, height: 120 });
        expect(pngDimensions(png)).toEqual({ width: 320, height: 240 });
        const clipped = await tab.captureScreenshot({
          width: 160,
          height: 120,
          clip: { x: 10, y: 5, width: 20, height: 15 },
        });
        expect(pngDimensions(clipped)).toEqual({ width: 40, height: 30 });

        await tab.setDeviceScaleFactor(1);
        expect(await tab.evaluate("String(window.devicePixelRatio)")).toBe("1");
        expect(pngDimensions(await tab.captureScreenshot({ width: 160, height: 120 }))).toEqual(
          { width: 160, height: 120 },
        );
        await expect(tab.setDeviceScaleFactor(0)).rejects.toThrow();
      } finally {
        await tab.close();
        await context.close();
      }
    });
  });

  test("extra headers, blocked URLs, and cache controls", async () => {
    await withBrowser(async (browser) => {
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      try {
        await tab.setExtraHTTPHeaders([{ name: "x-probe", value: "on" }]);
        const echoed = await tab.navigate(`${live.baseUrl}${ECHO_PATH}`, {
          waitUntil: "load",
        });
        expect(echoed.ok).toBe(true);
        expect(
          await tab.evaluate("document.getElementById('mark').textContent"),
        ).toBe("on");
        await tab.setExtraHTTPHeaders([]);

        const before = live.requests.length;
        await tab.setBlockedURLs([`${live.baseUrl}${BLOCKED_SCRIPT_PATH}`]);
        const blockedPage = await tab.navigate(`${live.baseUrl}${BLOCKED_PATH}`, {
          waitUntil: "load",
        });
        expect(blockedPage.ok).toBe(true);
        await settle(tab);
        expect(await tab.evaluate("typeof window.__blockedScript")).toBe("undefined");
        expect(live.requests.slice(before)).not.toContain(
          BLOCKED_SCRIPT_PATH,
        );

        await tab.setBlockedURLs([`${live.baseUrl}${BLOCKED_PATH}`]);
        const blockedNavigation = await tab.navigate(
          `${live.baseUrl}${BLOCKED_PATH}`,
        );
        expect(blockedNavigation.ok).toBe(false);
        await tab.setBlockedURLs([]);

        await context.clearCache();
        await context.setCacheDisabled(true);
        const disabled = await tab.navigate(`${live.baseUrl}${ECHO_PATH}`, {
          waitUntil: "load",
        });
        expect(disabled.ok).toBe(true);
        await context.setCacheDisabled(false);
      } finally {
        await tab.close();
        await context.close();
      }
    });
  });

  // https://html.spec.whatwg.org/multipage/scripting.html#list-of-scripts-that-will-execute-when-the-document-has-finished-parsing
  test("a deferred script runs after a later inline script in a chunked response", async () => {
    await withBrowser(async (browser) => {
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      try {
        const navigation = await tab.navigate(`${live.baseUrl}${DEFER_PATH}`, {
          waitUntil: "load",
          timeoutMs: 5_000,
        });
        expect(navigation.ok).toBe(true);
        expect(navigation.reason).toBe("load");
        expect(await tab.evaluate("window.__order.join(',')")).toBe("inline,defer");
        expect(await tab.evaluate("window.__deferSaw")).toBe("yes");
        expect(await tab.evaluate("window.__dcl")).toBe("inline,defer");
        expect(await tab.evaluate("document.getElementById('mark').textContent")).toBe(
          "defer page",
        );
      } finally {
        await tab.close();
        await context.close();
      }
    });
  });

  test("an external module script does not stall navigation", async () => {
    await withBrowser(async (browser) => {
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      try {
        const navigation = await tab.navigate(`${live.baseUrl}${MODULE_PATH}`, {
          waitUntil: "load",
          timeoutMs: 5_000,
        });
        expect(navigation.ok).toBe(true);
        expect(navigation.reason).toBe("load");
        expect(navigation.elapsedMs).toBeLessThan(5_000);
        expect(await tab.evaluate("document.getElementById('mark').textContent")).toBe(
          "module page",
        );
        expect(
          await tab.evaluate("document.getElementById('mark').dataset.moduleRan"),
        ).toBe("yes");
      } finally {
        await tab.close();
        await context.close();
      }
    });
  });

  test("a static module import chain runs every module", async () => {
    await withBrowser(async (browser) => {
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      try {
        const navigation = await tab.navigate(
          `${live.baseUrl}${MODULE_CHAIN_PATH}`,
          { waitUntil: "load", timeoutMs: 5_000 },
        );
        expect(navigation.ok).toBe(true);
        expect(navigation.reason).toBe("load");
        expect(await tab.evaluate("window.__chainA")).toBe("a");
        expect(await tab.evaluate("window.__chainB")).toBe("b");
        expect(await tab.evaluate("document.getElementById('mark').dataset.a")).toBe(
          "yes",
        );
        expect(await tab.evaluate("document.getElementById('mark').dataset.b")).toBe(
          "yes",
        );
      } finally {
        await tab.close();
        await context.close();
      }
    });
  });

  test("a dynamic import resolves after the module script runs", async () => {
    await withBrowser(async (browser) => {
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      try {
        const navigation = await tab.navigate(
          `${live.baseUrl}${MODULE_DYNAMIC_PATH}`,
          { waitUntil: "load", timeoutMs: 5_000 },
        );
        expect(navigation.ok).toBe(true);
        const value = await stepUntil(
          tab,
          "document.getElementById('mark').dataset.dynamic || ''",
          (result) => result === "leaf",
        );
        expect(value).toBe("leaf");
      } finally {
        await tab.close();
        await context.close();
      }
    });
  });

  test("a timer-string dynamic import resolves", async () => {
    await withBrowser(async (browser) => {
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      try {
        await tab.navigate(`${live.baseUrl}/timer-probe`, {
          waitUntil: "load",
          timeoutMs: 5_000,
        });
        const value = await stepUntil(
          tab,
          "window.result || 'missing'",
          (result) => result !== "pending" && result !== "missing",
        );
        expect(value).toBe("ok");
      } finally {
        await tab.close();
        await context.close();
      }
    });
  });

  test("input modifiers, touch, file input, and user prompts", async () => {
    const prompts: PromptRequest[] = [];
    await withBrowser(
      async (browser) => {
        const context = await browser.createUserContext();
        const tab = await context.createTab();
        await tab.setContent(
          `<!doctype html><html><body>
           <input id="keys">
           <input id="file" type="file">
           <div id="box" style="width:200px;height:100px;background:#cccccc"></div>
           <script>
             window.__key = null;
             window.__touch = null;
             window.__files = null;
             document.getElementById("keys").addEventListener("keydown", function (event) {
               window.__key = event.key + ":" + event.shiftKey + ":" + event.isTrusted;
             });
             document.addEventListener("pointerdown", function (event) {
               window.__touch = event.pointerType + ":" + event.isTrusted;
             }, true);
             document.getElementById("file").addEventListener("change", function (event) {
               const files = event.target.files;
               window.__files = files.length + ":" + files[0].name + ":" + files[0].type;
             });
           </script>
           </body></html>`,
          "http://input.test/",
        );
        try {
          const keys = await tab.querySelector("#keys");
          expect(keys).not.toBeNull();
          if (keys !== null) await tab.focusNode(keys);
          await tab.dispatchInput({
            tag: "key-down",
            val: { key: "A", modifiers: 8 },
          });
          await tab.dispatchInput({
            tag: "key-up",
            val: { key: "A", modifiers: 8 },
          });
          await tab.step();
          expect(await tab.evaluate("String(window.__key)")).toBe("A:true:true");

          await tab.dispatchInput({
            tag: "touch-start",
            val: { x: 40, y: 80, button: 0 },
          });
          await tab.dispatchInput({
            tag: "touch-end",
            val: { x: 40, y: 80, button: 0 },
          });
          await tab.step();
          expect(await tab.evaluate("String(window.__touch)")).toBe("touch:true");

          await tab.setFileInputFiles("#file", [
            {
              name: "note.txt",
              data: new TextEncoder().encode("hello"),
              mimeType: "text/plain",
              lastModified: 5n,
            },
          ]);
          await tab.step();
          expect(await tab.evaluate("String(window.__files)")).toBe(
            "1:note.txt:text/plain",
          );

          expect(await tab.evaluate("prompt('Question', 'seed')")).toBe("typed-live");
          expect(await tab.evaluate("confirm('Continue?')")).toBe("true");
          expect(await tab.evaluate("alert('Notice'); 'after'")).toBe("after");
          expect(prompts.map((prompt) => prompt.kind)).toEqual([
            "prompt",
            "confirm",
            "alert",
          ]);
          expect(prompts[0]).toMatchObject({
            frame: 0n,
            kind: "prompt",
            message: "Question",
            defaultValue: "seed",
          });
          expect(prompts[1]?.defaultValue).toBeUndefined();
          expect(prompts[2]?.message).toBe("Notice");

          await tab.setPromptHandler(() => ({ tag: "dismissed" }));
          expect(await tab.evaluate("prompt('Again', 'x')")).toBe("");
        } finally {
          await tab.close();
          await context.close();
        }
      },
      {
        onUserPrompt: (prompt) => {
          prompts.push(prompt);
          switch (prompt.kind) {
            case "alert":
              return { tag: "accepted", val: undefined };
            case "confirm":
              return { tag: "accepted", val: "" };
            case "prompt":
              return { tag: "accepted", val: "typed-live" };
            default: {
              const exhaustive: never = prompt.kind;
              return exhaustive;
            }
          }
        },
      },
    );
  });

  test("window.open, cross-tab messaging, storage events, and close", async () => {
    await withBrowser(async (browser) => {
      const context = await browser.createUserContext();
      const opener = await context.createTab();
      try {
        const opened = await opener.navigate(`${live.baseUrl}${MULTI_PATH}`, {
          waitUntil: "load",
        });
        expect(opened.ok).toBe(true);

        await opener.evaluate("window.__child = window.open('/multi', 'child'); 1");
        const tabs = await context.takeOpenedTabs();
        expect(tabs).toHaveLength(1);
        const entry = tabs[0];
        expect(entry).toBeDefined();
        if (entry === undefined) throw new Error("missing opened tab");
        expect(typeof entry.id).toBe("bigint");
        const openerId = await opener.windowId();
        expect(typeof openerId).toBe("bigint");
        expect(entry.opener).toBe(openerId ?? undefined);
        expect(await entry.tab.windowId()).toBe(entry.id);
        expect(await entry.tab.windowOpener()).toBe(openerId);
        expect(await context.takeOpenedTabs()).toEqual([]);

        const popup = entry.tab;
        const ready = await stepUntil(
          popup,
          "String(window.__ready)",
          (value) => value === "true",
        );
        expect(ready).toBe("true");

        await opener.evaluate("window.__child.postMessage('hello-live', '*')");
        await popup.step();
        expect(await popup.evaluate("String(window.__msg)")).toBe("hello-live");

        await opener.evaluate("window.__bcSend()");
        await popup.step();
        expect(await popup.evaluate("String(window.__bc)")).toBe("broadcast-live");

        await opener.evaluate("localStorage.setItem('live-key', 'live-value')");
        await popup.step();
        expect(await popup.evaluate("String(window.__storage)")).toBe(
          "live-key=live-value",
        );

        await popup.evaluate("window.close()");
        // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-window-close — the close is a queued task, so it can still be waiting when the script returns.
        await waitUntil("the popup to close", 2_000, async () => {
          if (await popup.isClosed()) return true;
          await popup.step();
          return (await popup.isClosed()) ? true : undefined;
        });
        expect(await context.takeClosedTabs()).toContain(entry.id);
        expect(await context.takeClosedTabs()).toEqual([]);

        await opener.evaluate("window.open('/multi', 'detached', 'noopener')");
        const detachedEntry = (await context.takeOpenedTabs())[0];
        expect(detachedEntry).toBeDefined();
        expect(detachedEntry?.opener).toBeUndefined();
        if (detachedEntry !== undefined) {
          expect(await detachedEntry.tab.windowOpener()).toBeNull();
          await stepUntil(
            detachedEntry.tab,
            "String(window.__ready)",
            (value) => value === "true",
          );
          expect(
            await detachedEntry.tab.evaluate("String(window.opener === null)"),
          ).toBe("true");
          await detachedEntry.tab.close();
        }
      } finally {
        await opener.close();
        await context.close();
      }
    });
  });

  test("a dedicated worker answers messages, fires timers, fetches, and closes", async () => {
    await withBrowser(async (browser) => {
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      try {
        const navigation = await tab.navigate(`${live.baseUrl}${WORKER_PATH}`, {
          waitUntil: "load",
        });
        expect(navigation.ok).toBe(true);
        await settle(tab);

        const sent = await tab.evaluate("window.__workerSend('ping'); 'sent'");
        expect(sent).toBe("sent");
        expect(
          await stepUntil(
            tab,
            "window.__workerEvents.join(',')",
            (value) => value === "pong",
          ),
        ).toBe("pong");

        await tab.evaluate("window.__workerSend('timer')");
        expect(
          await stepUntil(
            tab,
            "window.__workerEvents.join(',')",
            (value) => value === "pong,tick",
          ),
        ).toBe("pong,tick");

        await tab.evaluate("window.__workerSend('fetch')");
        expect(
          await stepUntil(
            tab,
            "window.__workerEvents.join(',')",
            (value) => value === "pong,tick,status:200",
          ),
        ).toBe("pong,tick,status:200");

        await tab.evaluate("window.__workerSend('close'); window.__workerSend('ping')");
        await settle(tab);
        expect(await tab.evaluate("window.__workerEvents.join(',')")).toBe(
          "pong,tick,status:200",
        );

        await tab.evaluate("window.__sharedSend('ping')");
        expect(
          await stepUntil(
            tab,
            "window.__sharedEvents.join(',')",
            (value) => value === "shared:ping",
          ),
        ).toBe("shared:ping");
      } finally {
        await tab.close();
        await context.close();
      }
    });
  });

  // https://github.com/tinybrowser-dev/tinybrowser/issues/610 — the cooperative surface cannot block its one thread on the network, so it names the feature and the tracking issue
  test("a wasm worker rejects blocking network features with the issue link", async () => {
    await withBrowser(async (browser) => {
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      try {
        const navigation = await tab.navigate(`${live.baseUrl}${WORKER_PATH}`, {
          waitUntil: "load",
        });
        expect(navigation.ok).toBe(true);
        await settle(tab);

        await tab.evaluate("window.__workerSend('import-http')");
        expect(
          await stepUntil(
            tab,
            "window.__workerEvents.join(',')",
            (value) => value.startsWith("import:"),
          ),
        ).toBe("import:NetworkError:issue");

        await tab.evaluate("window.__workerSend('sync-xhr')");
        expect(
          await stepUntil(
            tab,
            "window.__workerEvents.join(',')",
            (value) => value.includes("sync:"),
          ),
        ).toBe("import:NetworkError:issue,sync:NetworkError:issue");
      } finally {
        await tab.close();
        await context.close();
      }
    });
  });
});

describe("live Wasm extensions", () => {
  // https://w3c.github.io/webdriver-bidi/#module-webExtension
  test("installs an unpacked extension, loads its page, and triggers its popup", async () => {
    await withBrowser(async (browser) => {
      const encoder = new TextEncoder();
      const extension = await browser.installExtension(
        {
          type: "files",
          rootPathForId: "/extensions/live-popup",
          files: {
            "manifest.json": encoder.encode(
              JSON.stringify({
                manifest_version: 3,
                name: "Live Popup",
                version: "1.0",
                action: { default_popup: "popup.html" },
              }),
            ),
            "popup.html": encoder.encode(
              "<!doctype html><title>Live Popup</title><p id=popup>open</p>",
            ),
          },
        },
        { grant: { permissions: [], hostPermissions: [] } },
      );
      expect(extension.name).toBe("Live Popup");
      expect(extension.version).toBe("1.0");
      expect(extension.lifetime).toBe("persistent");
      expect(extension.source).toBe("unpacked");
      expect((await browser.getExtensions()).map((listed) => listed.id)).toEqual([
        extension.id,
      ]);

      const context = await browser.createUserContext();
      const tab = await context.createTab();
      try {
        const navigation = await tab.navigate(
          `chrome-extension://${extension.id}/popup.html`,
          { waitUntil: "load" },
        );
        expect(navigation.ok).toBe(true);
        expect(await tab.title()).toBe("Live Popup");
        expect(await tab.evaluate("document.getElementById('popup').textContent")).toBe(
          "open",
        );

        const popup = await extension.triggerAction(tab);
        expect(popup).not.toBeNull();
        expect(await popup?.url()).toBe(
          `chrome-extension://${extension.id}/popup.html`,
        );
        expect(await popup?.title()).toBe("Live Popup");
        expect(await context.takeOpenedTabs()).toEqual([]);
        await popup?.close();

        await extension.uninstall();
        expect(await browser.getExtensions()).toEqual([]);
      } finally {
        await tab.close();
        await context.close();
      }
    });
  });

  // https://developer.chrome.com/docs/extensions/develop/concepts/service-workers/lifecycle — an MV3 background worker evaluates its script and answers chrome.runtime.sendMessage from an extension page
  test("an MV3 background service worker answers a popup message", async () => {
    await withBrowser(async (browser) => {
      const encoder = new TextEncoder();
      const extension = await browser.installExtension(
        {
          type: "files",
          rootPathForId: "/extensions/live-worker",
          files: {
            "manifest.json": encoder.encode(
              JSON.stringify({
                manifest_version: 3,
                name: "Live Worker",
                version: "1.0",
                permissions: ["storage"],
                background: { service_worker: "worker.js" },
                action: { default_popup: "popup.html" },
              }),
            ),
            "worker.js": encoder.encode(
              'importScripts("lib.js");\n' +
                'chrome.storage.local.set({ background: __libLabel("ran") });\n' +
                "chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {\n" +
                '  sendResponse({ reply: "background:" + message });\n' +
                "  return true;\n" +
                "});\n",
            ),
            "lib.js": encoder.encode(
              'globalThis.__libLabel = (value) => "lib:" + value;\n',
            ),
            "dedicated.js": encoder.encode(
              'importScripts("lib.js");\n' +
                'onmessage = () => postMessage(__libLabel("worker"));\n',
            ),
            "popup.html": encoder.encode(
              '<!doctype html><title>Live Worker</title><script src="popup.js"></script>',
            ),
            "popup.js": encoder.encode(
              'window.__reply = "pending";\n' +
                'const workerReply = new Promise((resolve, reject) => {\n' +
                '  const worker = new Worker("dedicated.js");\n' +
                "  worker.onmessage = (event) => resolve(event.data);\n" +
                '  worker.onerror = (event) => reject(new Error(event.message));\n' +
                '  worker.postMessage("go");\n' +
                "});\n" +
                "Promise.all([\n" +
                '  chrome.runtime.sendMessage("ping"),\n' +
                '  chrome.storage.local.get("background"),\n' +
                "  workerReply,\n" +
                "]).then(([reply, state, workerReply]) => {\n" +
                "  window.__reply = JSON.stringify({ reply, state, workerReply });\n" +
                "}, (error) => { window.__reply = \"error:\" + error.message; });\n",
            ),
          },
        },
        { grant: "declared" },
      );

      const context = await browser.createUserContext();
      const popup = await context.createTab();
      try {
        const navigation = await popup.navigate(
          `chrome-extension://${extension.id}/popup.html`,
          { waitUntil: "load" },
        );
        expect(navigation.ok).toBe(true);
        const reply = await stepUntil(
          popup,
          "String(window.__reply)",
          (value) => !value.startsWith("pending"),
        );
        expect(JSON.parse(reply)).toEqual({
          reply: { reply: "background:ping" },
          state: { background: "lib:ran" },
          workerReply: "lib:worker",
        });
        await extension.uninstall();
      } finally {
        await popup.close();
        await context.close();
      }
    });
  });

  // https://developer.chrome.com/docs/extensions/reference/api/tabs — tabs.query and the action badge run inside an extension page in the same Wasm browser.
  test("runs chrome.tabs.query and the action badge in an extension page", async () => {
    await withBrowser(async (browser) => {
      const encoder = new TextEncoder();
      const extension = await browser.installExtension(
        {
          type: "files",
          rootPathForId: "/extensions/live-tabs",
          files: {
            "manifest.json": encoder.encode(
              JSON.stringify({
                manifest_version: 3,
                name: "Live Tabs",
                version: "1.0",
                permissions: ["tabs"],
                action: { default_title: "Live Action" },
              }),
            ),
            "page.html": encoder.encode(
              '<!doctype html><title>Live Tabs</title><script src="page.js"></script>',
            ),
            "page.js": encoder.encode(`
globalThis.probe = undefined;
(async () => {
  const tabs = await chrome.tabs.query({});
  await chrome.action.setBadgeText({ text: '7' });
  await chrome.action.setBadgeBackgroundColor({ color: '#00ff00' });
  globalThis.probe = {
    ids: tabs.map((tab) => tab.id),
    urls: tabs.map((tab) => (tab.url === undefined ? null : tab.url)),
    badge: await chrome.action.getBadgeText({}),
  };
})().catch((error) => {
  globalThis.probe = { failed: String(error) };
});
`),
          },
        },
        { grant: "declared" },
      );
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      try {
        const navigation = await tab.navigate(
          `chrome-extension://${extension.id}/page.html`,
          { waitUntil: "load" },
        );
        expect(navigation.ok).toBe(true);

        const raw = await stepUntil(
          tab,
          "globalThis.probe === undefined ? '' : JSON.stringify(globalThis.probe)",
          (value) => value !== "",
        );
        const probe = JSON.parse(raw) as {
          ids: number[];
          urls: Array<string | null>;
          badge: string;
        };
        expect(probe.ids.length).toBeGreaterThan(0);
        expect(probe.urls[0]).toBe(
          `chrome-extension://${extension.id}/page.html`,
        );
        expect(probe.badge).toBe("7");

        const view = await extension.actionView(tab);
        expect(view.badgeText).toBe("7");
        expect(view.badgeBackgroundColor).toEqual(
          new Uint8Array([0, 255, 0, 255]),
        );
        expect(view.title).toBe("Live Action");
      } finally {
        await tab.close();
        await context.close();
      }
    });
  });

  // https://developer.chrome.com/docs/extensions/reference/api/debugger — the extension debugger is a CDP session on one tab, and the cookies namespace reads the page jar.
  test("drives a tab through chrome.debugger and reads chrome.cookies", async () => {
    await withBrowser(async (browser) => {
      const encoder = new TextEncoder();
      const extension = await browser.installExtension(
        {
          type: "files",
          rootPathForId: "/extensions/live-debugger",
          files: {
            "manifest.json": encoder.encode(
              JSON.stringify({
                manifest_version: 3,
                name: "Live Debugger",
                version: "1.0",
                permissions: ["debugger", "cookies"],
                host_permissions: ["https://cookies.test/*"],
              }),
            ),
            "page.html": encoder.encode(
              '<!doctype html><title>Live Debugger</title><script src="page.js"></script>',
            ),
            "page.js": encoder.encode(`
globalThis.probe = undefined;
(async () => {
  const targets = await chrome.debugger.getTargets();
  const own = targets.find((target) => target.tabId !== undefined);
  await chrome.debugger.attach({ tabId: own.tabId }, '1.3');
  const evaluated = await chrome.debugger.sendCommand(
    { tabId: own.tabId },
    'Runtime.evaluate',
    { expression: '6 * 7', returnByValue: true },
  );
  await chrome.debugger.detach({ tabId: own.tabId });
  await chrome.cookies.set({ url: 'https://cookies.test/', name: 'a', value: '1' });
  const cookie = await chrome.cookies.get({ url: 'https://cookies.test/', name: 'a' });
  const removed = await chrome.cookies.remove({ url: 'https://cookies.test/', name: 'a' });
  globalThis.probe = {
    value: evaluated.result.value,
    cookie: cookie === null ? null : cookie.value,
    removed: removed !== null,
  };
})().catch((error) => {
  globalThis.probe = { failed: String(error) };
});
`),
          },
        },
        { grant: "declared" },
      );
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      try {
        const navigation = await tab.navigate(
          `chrome-extension://${extension.id}/page.html`,
          { waitUntil: "load" },
        );
        expect(navigation.ok).toBe(true);

        const raw = await stepUntil(
          tab,
          "globalThis.probe === undefined ? '' : JSON.stringify(globalThis.probe)",
          (value) => value !== "",
        );
        const probe = JSON.parse(raw) as {
          value: number;
          cookie: string | null;
          removed: boolean;
        };
        expect(probe.value).toBe(42);
        expect(probe.cookie).toBe("1");
        expect(probe.removed).toBe(true);
      } finally {
        await tab.close();
        await context.close();
      }
    });
  });

  test("refuses a manifest that asks for more than the explicit grant", async () => {
    await withBrowser(async (browser) => {
      const encoder = new TextEncoder();
      let error: unknown;
      try {
        await browser.installExtension(
          {
            type: "files",
            rootPathForId: "/extensions/live-grant",
            files: {
              "manifest.json": encoder.encode(
                JSON.stringify({
                  manifest_version: 3,
                  name: "Needs Storage",
                  version: "1.0",
                  permissions: ["storage"],
                }),
              ),
            },
          },
          { grant: { permissions: [], hostPermissions: [] } },
        );
      } catch (error_) {
        error = error_;
      }
      expect(error).toBeInstanceOf(ExtensionInstallError);
      if (error instanceof ExtensionInstallError) {
        expect(error.code).toBe("missing-permissions");
        expect(error.missingPermissions).toEqual(["storage"]);
        expect(error.missingHostPermissions).toEqual([]);
        expect(error.message).toBe(
          "the grant does not cover what the manifest requires: API permissions [storage]",
        );
      }
      expect(await browser.getExtensions()).toEqual([]);
    });
  });

  test("grants exactly what the manifest declares when asked", async () => {
    await withBrowser(async (browser) => {
      const encoder = new TextEncoder();
      const extension = await browser.installExtension(
        {
          type: "files",
          rootPathForId: "/extensions/live-declared",
          files: {
            "manifest.json": encoder.encode(
              JSON.stringify({
                manifest_version: 3,
                name: "Declared Grant",
                version: "1.0",
                permissions: ["storage"],
                host_permissions: ["https://declared.test/*"],
              }),
            ),
          },
        },
        { grant: "declared" },
      );
      expect(extension.name).toBe("Declared Grant");
      expect(extension.lifetime).toBe("persistent");
      expect((await browser.getExtensions()).map((listed) => listed.id)).toEqual([
        extension.id,
      ]);
      await extension.uninstall();
      expect(await browser.getExtensions()).toEqual([]);
    });
  });

  test("a dynamic declarativeNetRequest rule blocks a subresource", async () => {
    await withBrowser(async (browser) => {
      const encoder = new TextEncoder();
      const extension = await browser.installExtension(
        {
          type: "files",
          rootPathForId: "/extensions/live-dnr",
          files: {
            "manifest.json": encoder.encode(
              JSON.stringify({
                manifest_version: 3,
                name: "Live DNR",
                version: "1.0",
                permissions: ["declarativeNetRequest"],
                host_permissions: ["<all_urls>"],
                action: { default_popup: "popup.html" },
              }),
            ),
            "popup.html": encoder.encode(
              "<!doctype html><title>Live DNR</title>",
            ),
          },
        },
        { grant: "declared" },
      );

      const context = await browser.createUserContext();
      const popup = await context.createTab();
      const tab = await context.createTab();
      try {
        const navigation = await popup.navigate(
          `chrome-extension://${extension.id}/popup.html`,
          { waitUntil: "load" },
        );
        expect(navigation.ok).toBe(true);

        const plain = await tab.navigate(`${live.baseUrl}${BLOCKED_PATH}`, {
          waitUntil: "load",
        });
        expect(plain.ok).toBe(true);
        await settle(tab);
        expect(await tab.evaluate("String(window.__blockedScript)")).toBe("true");

        await popup.evaluate(`(() => {
          window.__dnr = "pending";
          const namespace = chrome.declarativeNetRequest;
          const present = typeof namespace === "object" && namespace !== null;
          namespace
            .updateDynamicRules({
              addRules: [{
                id: 1,
                action: { type: "block" },
                condition: {
                  urlFilter: "${BLOCKED_SCRIPT_PATH}",
                  resourceTypes: ["script"],
                },
              }],
            })
            .then(() => namespace.getDynamicRules())
            .then((rules) => {
              window.__dnr = JSON.stringify({ present, rules });
            })
            .catch((error) => {
              window.__dnr = "error:" + error.message;
            });
        })();`);
        const state = await stepUntil(
          popup,
          "String(window.__dnr)",
          (value) => value !== "pending",
        );
        expect(JSON.parse(state)).toEqual({
          present: true,
          rules: [
            {
              id: 1,
              action: { type: "block" },
              condition: {
                urlFilter: BLOCKED_SCRIPT_PATH,
                resourceTypes: ["script"],
              },
            },
          ],
        });

        const before = live.requests.length;
        const blocked = await tab.navigate(`${live.baseUrl}${BLOCKED_PATH}`, {
          waitUntil: "load",
        });
        expect(blocked.ok).toBe(true);
        await settle(tab);
        expect(await tab.evaluate("typeof window.__blockedScript")).toBe("undefined");
        expect(live.requests.slice(before)).not.toContain(
          BLOCKED_SCRIPT_PATH,
        );
      } finally {
        await tab.close();
        await popup.close();
        await context.close();
      }
    });
  });

  test("an extension page injects a function into a tab through chrome.scripting", async () => {
    await withBrowser(async (browser) => {
      const encoder = new TextEncoder();
      const extension = await browser.installExtension(
        {
          type: "files",
          rootPathForId: "/extensions/live-scripting",
          files: {
            "manifest.json": encoder.encode(
              JSON.stringify({
                manifest_version: 3,
                name: "Live Scripting",
                version: "1.0",
                permissions: ["scripting"],
                host_permissions: ["http://scripting.test/*"],
              }),
            ),
            "page.html": encoder.encode("<!doctype html><title>Scripting</title>"),
          },
        },
        { grant: "declared" },
      );

      const context = await browser.createUserContext();
      const page = await context.createTab();
      const target = await context.createTab();
      try {
        const extensionPage = await page.navigate(
          `chrome-extension://${extension.id}/page.html`,
          { waitUntil: "load" },
        );
        expect(extensionPage.ok).toBe(true);
        const targetPage = await target.setContent(
          "<!doctype html><title>Target</title><p id=target>target</p>",
          "http://scripting.test/",
          { waitUntil: "load" },
        );
        expect(targetPage.ok).toBe(true);

        await page.evaluate(`(() => {
          window.__scripting = "pending";
          (async () => {
            for (let id = 1; id < 32; id++) {
              try {
                const results = await chrome.scripting.executeScript({
                  target: { tabId: id },
                  func: () => ({ href: location.href, title: document.title }),
                });
                const [first] = results;
                if (first !== undefined && first.result !== null &&
                    first.result.href === "http://scripting.test/") {
                  window.__scripting = JSON.stringify(first);
                  return;
                }
              } catch (error) {}
            }
            window.__scripting = "missing";
          })();
        })();`);
        const state = await stepUntil(
          page,
          "String(window.__scripting)",
          (value) => value !== "pending",
        );
        expect(JSON.parse(state)).toEqual({
          documentId: expect.any(String),
          frameId: 0,
          result: { href: "http://scripting.test/", title: "Target" },
        });
      } finally {
        await target.close();
        await page.close();
        await context.close();
      }
    });
  });

  test("user scripts need the embedder toggle", async () => {
    await withBrowser(async (browser) => {
      const encoder = new TextEncoder();
      const extension = await browser.installExtension(
        {
          type: "files",
          rootPathForId: "/extensions/live-user-scripts",
          files: {
            "manifest.json": encoder.encode(
              JSON.stringify({
                manifest_version: 3,
                name: "Live User Scripts",
                version: "1.0",
                permissions: ["userScripts"],
                host_permissions: ["http://scripting.test/*"],
              }),
            ),
            "page.html": encoder.encode("<!doctype html><title>User scripts</title>"),
          },
        },
        { grant: "declared" },
      );

      const context = await browser.createUserContext();
      const page = await context.createTab();
      try {
        await page.navigate(`chrome-extension://${extension.id}/page.html`, {
          waitUntil: "load",
        });
        await page.evaluate(`(() => {
          window.__userScripts = "pending";
          chrome.userScripts
            .register([{ id: "live", matches: ["http://scripting.test/*"], js: [{ code: "1" }] }])
            .then(() => { window.__userScripts = "registered"; })
            .catch((error) => { window.__userScripts = error.message; });
        })();`);
        const state = await stepUntil(
          page,
          "String(window.__userScripts)",
          (value) => value !== "pending",
        );
        expect(state).toContain("userScripts API is not available");
      } finally {
        await page.close();
        await context.close();
      }
    });
  });

  test("the embedder toggle enables user scripts", async () => {
    await withBrowser(async (browser) => {
      const encoder = new TextEncoder();
      const extension = await browser.installExtension(
        {
          type: "files",
          rootPathForId: "/extensions/live-user-scripts-on",
          files: {
            "manifest.json": encoder.encode(
              JSON.stringify({
                manifest_version: 3,
                name: "Live User Scripts On",
                version: "1.0",
                permissions: ["userScripts"],
                host_permissions: ["http://scripting.test/*"],
              }),
            ),
            "page.html": encoder.encode("<!doctype html><title>User scripts on</title>"),
          },
        },
        { grant: "declared" },
      );

      const context = await browser.createUserContext();
      const page = await context.createTab();
      const target = await context.createTab();
      try {
        await page.navigate(`chrome-extension://${extension.id}/page.html`, {
          waitUntil: "load",
        });
        await target.setContent("<!doctype html><title>Target</title>", "http://scripting.test/", {
          waitUntil: "load",
        });
        await page.evaluate(`(() => {
          window.__userScripts = "pending";
          (async () => {
            await chrome.userScripts.register([{
              id: "live",
              matches: ["http://scripting.test/*"],
              js: [{ code: 'document.documentElement.dataset.userScript = "yes";' }],
            }]);
            for (let id = 1; id < 32; id++) {
              try {
                await chrome.userScripts.execute({
                  target: { tabId: id },
                  js: [{ code: 'document.documentElement.dataset.userExecute = "yes";' }],
                });
              } catch (error) {}
            }
            window.__userScripts = "done";
          })().catch((error) => { window.__userScripts = "error:" + error.message; });
        })();`);
        const state = await stepUntil(
          page,
          "String(window.__userScripts)",
          (value) => value !== "pending",
        );
        expect(state).toBe("done");
        expect(
          await target.evaluate(
            "document.documentElement.dataset.userExecute",
          ),
        ).toBe("yes");
      } finally {
        await target.close();
        await page.close();
        await context.close();
      }
    }, { allowUserScripts: true });
  });

  // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#property-declarative_net_request — the browser enables a static rule resource at install, so uBOL's shipped rulesets filter without a background worker.
  test("a static declarativeNetRequest rule resource blocks a subresource", async () => {
    await withBrowser(async (browser) => {
      const encoder = new TextEncoder();
      const extension = await browser.installExtension(
        {
          type: "files",
          rootPathForId: "/extensions/live-static-dnr",
          files: {
            "manifest.json": encoder.encode(
              JSON.stringify({
                manifest_version: 3,
                name: "Live Static DNR",
                version: "1.0",
                permissions: ["declarativeNetRequest"],
                host_permissions: ["<all_urls>"],
                declarative_net_request: {
                  rule_resources: [
                    { id: "main", enabled: true, path: "rules.json" },
                  ],
                },
              }),
            ),
            "rules.json": encoder.encode(
              JSON.stringify([
                {
                  id: 1,
                  priority: 1,
                  action: { type: "block" },
                  condition: {
                    urlFilter: ADS_SCRIPT_PATH,
                    resourceTypes: ["script"],
                  },
                },
              ]),
            ),
            "page.html": encoder.encode(
              '<!doctype html><title>Live Static DNR</title><script src="page.js"></script>',
            ),
            "page.js": encoder.encode(`
globalThis.probe = undefined;
chrome.declarativeNetRequest.getEnabledRulesets().then(
  (rulesets) => { globalThis.probe = JSON.stringify(rulesets); },
  (error) => { globalThis.probe = 'error:' + error.message; },
);
`),
          },
        },
        { grant: "declared" },
      );

      const context = await browser.createUserContext();
      const page = await context.createTab();
      const target = await context.createTab();
      try {
        const extensionPage = await page.navigate(
          `chrome-extension://${extension.id}/page.html`,
          { waitUntil: "load" },
        );
        expect(extensionPage.ok).toBe(true);
        expect(
          await stepUntil(
            page,
            "String(globalThis.probe ?? '')",
            (value) => value !== "",
          ),
        ).toBe('["main"]');

        const navigation = await target.navigate(
          `${live.baseUrl}${AD_PAGE_PATH}`,
          { waitUntil: "load" },
        );
        expect(navigation.ok).toBe(true);
        await settle(target);
        expect(await target.evaluate("typeof window.__adsScript")).toBe("undefined");
        expect(live.requests).not.toContain(ADS_SCRIPT_PATH);
      } finally {
        await target.close();
        await page.close();
        await context.close();
      }
    });
  });

  // https://developer.chrome.com/docs/extensions/reference/api/storage — uBOL keeps its settings in storage.local and its per-tab state in storage.session.
  test("chrome.storage.local and chrome.storage.session round-trip in an extension page", async () => {
    await withBrowser(async (browser) => {
      const encoder = new TextEncoder();
      const extension = await browser.installExtension(
        {
          type: "files",
          rootPathForId: "/extensions/live-storage",
          files: {
            "manifest.json": encoder.encode(
              JSON.stringify({
                manifest_version: 3,
                name: "Live Storage",
                version: "1.0",
                permissions: ["storage"],
              }),
            ),
            "page.html": encoder.encode(
              '<!doctype html><title>Live Storage</title><script src="page.js"></script>',
            ),
            "page.js": encoder.encode(`
globalThis.probe = undefined;
(async () => {
  await chrome.storage.local.set({ filteringLevel: 3, host: 'example.test' });
  const local = await chrome.storage.local.get('filteringLevel');
  const keys = (await chrome.storage.local.getKeys()).sort();
  await chrome.storage.session.set({ tabLevels: { 1: 2 } });
  await chrome.storage.session.setAccessLevel({ accessLevel: 'TRUSTED_CONTEXTS' });
  const session = await chrome.storage.session.get('tabLevels');
  await chrome.storage.local.remove('host');
  const remaining = (await chrome.storage.local.getKeys()).sort();
  globalThis.probe = JSON.stringify({ local, keys, session, remaining });
})().catch((error) => {
  globalThis.probe = 'error:' + error.message;
});
`),
          },
        },
        { grant: "declared" },
      );

      const context = await browser.createUserContext();
      const page = await context.createTab();
      try {
        const navigation = await page.navigate(
          `chrome-extension://${extension.id}/page.html`,
          { waitUntil: "load" },
        );
        expect(navigation.ok).toBe(true);
        const raw = await stepUntil(
          page,
          "String(globalThis.probe ?? '')",
          (value) => value !== "",
        );
        expect(JSON.parse(raw)).toEqual({
          local: { filteringLevel: 3 },
          keys: ["filteringLevel", "host"],
          session: { tabLevels: { 1: 2 } },
          remaining: ["filteringLevel"],
        });
      } finally {
        await page.close();
        await context.close();
      }
    });
  });

  // https://developer.chrome.com/docs/extensions/reference/api/scripting#method-registerContentScripts — uBOL registers its cosmetic filters as a document_start content script.
  test("a registered content script stylesheet hides a matching element", async () => {
    await withBrowser(async (browser) => {
      const encoder = new TextEncoder();
      const extension = await browser.installExtension(
        {
          type: "files",
          rootPathForId: "/extensions/live-cosmetic",
          files: {
            "manifest.json": encoder.encode(
              JSON.stringify({
                manifest_version: 3,
                name: "Live Cosmetic",
                version: "1.0",
                permissions: ["scripting"],
                host_permissions: ["<all_urls>"],
              }),
            ),
            "cosmetic.css": encoder.encode(
              "#ad-banner-1 { display: none !important; }",
            ),
            "page.html": encoder.encode(
              '<!doctype html><title>Live Cosmetic</title><script src="page.js"></script>',
            ),
            "page.js": encoder.encode(`
globalThis.register = undefined;
globalThis.unregister = undefined;
globalThis.probe = undefined;
globalThis.register = async () => {
  await chrome.scripting.registerContentScripts([{
    id: 'cosmetic',
    matches: ['http://127.0.0.1/*'],
    css: ['cosmetic.css'],
    runAt: 'document_start',
  }]);
};
globalThis.unregister = async () => {
  await chrome.scripting.unregisterContentScripts();
};
globalThis.probe = 'ready';
`),
          },
        },
        { grant: "declared" },
      );

      const context = await browser.createUserContext();
      const page = await context.createTab();
      const target = await context.createTab();
      try {
        const extensionPage = await page.navigate(
          `chrome-extension://${extension.id}/page.html`,
          { waitUntil: "load" },
        );
        expect(extensionPage.ok).toBe(true);
        expect(
          await stepUntil(
            page,
            "String(globalThis.probe ?? '')",
            (value) => value !== "",
          ),
        ).toBe("ready");

        await page.evaluate(`(() => {
          globalThis.__state = 'pending';
          globalThis.register().then(
            () => { globalThis.__state = 'ok'; },
            (error) => { globalThis.__state = 'error:' + error.message; },
          );
        })();`);
        expect(
          await stepUntil(
            page,
            "String(globalThis.__state)",
            (value) => value !== "pending",
          ),
        ).toBe("ok");

        const filtered = await target.navigate(
          `${live.baseUrl}${AD_PAGE_PATH}`,
          { waitUntil: "load" },
        );
        expect(filtered.ok).toBe(true);
        expect(
          await stepUntil(
            target,
            "getComputedStyle(document.getElementById('ad-banner-1')).display",
            (value) => value === "none",
          ),
        ).toBe("none");

        await page.evaluate(`(() => {
          globalThis.__state = 'pending';
          globalThis.unregister().then(
            () => { globalThis.__state = 'ok'; },
            (error) => { globalThis.__state = 'error:' + error.message; },
          );
        })();`);
        expect(
          await stepUntil(
            page,
            "String(globalThis.__state)",
            (value) => value !== "pending",
          ),
        ).toBe("ok");

        const unfiltered = await target.navigate(
          `${live.baseUrl}${AD_PAGE_PATH}`,
          { waitUntil: "load" },
        );
        expect(unfiltered.ok).toBe(true);
        expect(
          await target.evaluate(
            "getComputedStyle(document.getElementById('ad-banner-1')).display",
          ),
        ).not.toBe("none");
      } finally {
        await target.close();
        await page.close();
        await context.close();
      }
    });
  });

  test("a uBlock Origin Lite shaped extension blocks, hides, and turns off for the site", async () => {
    await withBrowser(async (browser) => {
      const encoder = new TextEncoder();
      const extension = await browser.installExtension(
        {
          type: "files",
          rootPathForId: "/extensions/live-ubol",
          files: {
            "manifest.json": encoder.encode(
              JSON.stringify({
                manifest_version: 3,
                name: "Live uBOL",
                version: "1.0",
                permissions: [
                  "declarativeNetRequest",
                  "scripting",
                  "storage",
                  "tabs",
                ],
                host_permissions: ["<all_urls>"],
                background: { service_worker: "worker.js" },
                action: { default_popup: "popup.html" },
                declarative_net_request: {
                  rule_resources: [
                    { id: "main", enabled: true, path: "rules.json" },
                  ],
                },
              }),
            ),
            "rules.json": encoder.encode(
              JSON.stringify([
                {
                  id: 1,
                  priority: 1,
                  action: { type: "block" },
                  condition: {
                    urlFilter: ADS_SCRIPT_PATH,
                    resourceTypes: ["script"],
                  },
                },
              ]),
            ),
            "worker.js": encoder.encode(`
async function setFilteringMode(host, level) {
  const removeRuleIds = [8000000];
  if (level === 0) {
    await chrome.declarativeNetRequest.updateDynamicRules({
      removeRuleIds,
      addRules: [{
        id: 8000000,
        priority: 100,
        action: { type: 'allowAllRequests' },
        condition: { requestDomains: [host], resourceTypes: ['main_frame'] },
      }],
    });
    await chrome.scripting.unregisterContentScripts();
  } else {
    await chrome.declarativeNetRequest.updateDynamicRules({ removeRuleIds });
    await chrome.scripting.registerContentScripts([{
      id: 'cosmetic',
      matches: ['http://' + host + '/*'],
      css: ['cosmetic.css'],
      runAt: 'document_start',
    }]);
  }
  await chrome.storage.local.set({ filteringLevel: level });
  return level;
}

chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {
  if (message.what === 'getFilteringLevel') {
    chrome.storage.local.get('filteringLevel').then(
      ({ filteringLevel }) => sendResponse(filteringLevel ?? 2),
      (error) => sendResponse('error:' + error.message),
    );
    return true;
  }
  if (message.what === 'setFilteringMode') {
    setFilteringMode(message.host, message.level).then(
      sendResponse,
      (error) => sendResponse('error:' + error.message),
    );
    return true;
  }
  return false;
});
`),
            "cosmetic.css": encoder.encode(
              "#ad-banner-1 { display: none !important; }",
            ),
            "popup.html": encoder.encode(
              '<!doctype html><title>Live uBOL</title><p id="hostname"></p><p id="level"></p><script src="popup.js"></script>',
            ),
            "popup.js": encoder.encode(`
(async () => {
  const tabs = await chrome.tabs.query({});
  const tab = tabs.find((candidate) =>
    typeof candidate.url === 'string' && candidate.url.startsWith('http://'),
  );
  globalThis.host = tab === undefined ? '' : new URL(tab.url).hostname;
  document.getElementById('hostname').textContent = globalThis.host;
  globalThis.getFilteringLevel = async () => {
    const level = await chrome.runtime.sendMessage({ what: 'getFilteringLevel' });
    document.getElementById('level').textContent = String(level);
    return level;
  };
  globalThis.setFilteringMode = async (level) => {
    const result = await chrome.runtime.sendMessage({
      what: 'setFilteringMode',
      host: globalThis.host,
      level,
    });
    document.getElementById('level').textContent = String(result);
    return result;
  };
  await globalThis.getFilteringLevel();
})();
`),
          },
        },
        { grant: "declared" },
      );

      const context = await browser.createUserContext();
      const popup = await context.createTab();
      const first = await context.createTab();
      try {
        const beforeFirst = live.requests.length;
        await first.navigate(`${live.baseUrl}${AD_PAGE_PATH}`, {
          waitUntil: "load",
        });
        await settle(first);
        expect(await first.evaluate("String(window.__adsScript)")).toBe("undefined");
        expect(live.requests.slice(beforeFirst)).not.toContain(ADS_SCRIPT_PATH);

        await popup.navigate(`chrome-extension://${extension.id}/popup.html`, {
          waitUntil: "load",
        });
        const host = await stepUntil(
          popup,
          "String(globalThis.host ?? '')",
          (value) => value !== "",
        );
        expect(host).toBe("127.0.0.1");

        await popup.evaluate(`(() => {
          globalThis.__mode = "pending";
          globalThis.setFilteringMode(3).then(
            (level) => { globalThis.__mode = String(level); },
            (error) => { globalThis.__mode = "error:" + error.message; },
          );
        })();`);
        expect(
          await stepUntil(
            popup,
            "String(globalThis.__mode)",
            (value) => value !== "pending",
          ),
        ).toBe("3");

        const filtered = await context.createTab();
        try {
          await filtered.navigate(`${live.baseUrl}${AD_PAGE_PATH}`, {
            waitUntil: "load",
          });
          await settle(filtered);
          expect(await filtered.evaluate("String(window.__adsScript)")).toBe(
            "undefined",
          );
          expect(
            await stepUntil(
              filtered,
              "getComputedStyle(document.getElementById('ad-banner-1')).display",
              (value) => value === "none",
            ),
          ).toBe("none");
        } finally {
          await filtered.close();
        }

        await popup.evaluate(`(() => {
          globalThis.__mode = "pending";
          globalThis.setFilteringMode(0).then(
            (level) => { globalThis.__mode = String(level); },
            (error) => { globalThis.__mode = "error:" + error.message; },
          );
        })();`);
        expect(
          await stepUntil(
            popup,
            "String(globalThis.__mode)",
            (value) => value !== "pending",
          ),
        ).toBe("0");

        const unfiltered = await context.createTab();
        try {
          const beforeUnfiltered = live.requests.length;
          await unfiltered.navigate(`${live.baseUrl}${AD_PAGE_PATH}`, {
            waitUntil: "load",
          });
          await settle(unfiltered);
          expect(await unfiltered.evaluate("String(window.__adsScript)")).toBe(
            "true",
          );
          expect(live.requests.slice(beforeUnfiltered)).toContain(
            ADS_SCRIPT_PATH,
          );
          expect(
            await unfiltered.evaluate(
              "getComputedStyle(document.getElementById('ad-banner-1')).display",
            ),
          ).not.toBe("none");
        } finally {
          await unfiltered.close();
        }
      } finally {
        await first.close();
        await popup.close();
        await context.close();
      }
    });
  });

  // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest — the real uBlock Origin Lite installs from its crx3 archive, blocks an ad request with its shipped rulesets, hides a generic ad element in complete mode, and turns filtering off for the site from its popup.
  test(
    "uBlock Origin Lite from the Web Store blocks ads, hides elements, and turns filtering off",
    async (context) => {
      const crx = await downloadUbolCrx();
      if (crx === null) {
        context.skip("clients2.google.com is unreachable");
        return;
      }
      const adRequests: string[] = [];
      const fetchAdHost: FetchLike = (input, init) => {
        const url = new URL(typeof input === "string" ? input : input.href);
        if (url.hostname !== UBOL_AD_HOST) return globalThis.fetch(input, init);
        adRequests.push(url.href);
        const local = new URL(`${url.pathname}${url.search}`, live.baseUrl);
        return globalThis.fetch(local, init);
      };
      await withBrowser(
        async (browser) => {
          const extension = await browser.installExtension(
            { type: "archive", bytes: crx },
            { grant: "declared" },
          );
          expect(extension.id).toBe(UBOL_WEB_STORE_ID);
          expect(extension.name).toBe("uBlock Origin Lite");
          expect(extension.source).toBe("archive");

          const context = await browser.createUserContext();
          const tab = await context.createTab();
          try {
            const first = await tab.navigate(`${live.baseUrl}${UBOL_PAGE_PATH}`, {
              waitUntil: "load",
              timeoutMs: 60_000,
            });
            expect(first.ok).toBe(true);
            expect(
              await stepUntil(
                tab,
                "String(document.documentElement.dataset.ad ?? '')",
                (value) => value === "blocked",
                60_000,
              ),
            ).toBe("blocked");
            expect(adRequests).toEqual([]);

            const popup = await extension.triggerAction(tab);
            expect(popup).not.toBeNull();
            if (popup === null) return;
            try {
              await popup.waitForIdle({ timeoutMs: 60_000 });
              const level = await stepUntil(
                popup,
                "String(document.querySelector('.filteringModeSlider')?.dataset.level ?? '')",
                (value) => value !== "",
                60_000,
              );
              expect(["0", "1", "2", "3"]).toContain(level);
              expect(
                await popup.evaluate("document.querySelector('#hostname').textContent"),
              ).toBe("127.0.0.1");

              await clickUbolLevel(popup, 3);
              await waitForUbolMode(popup, "3");
              await waitForUbolCosmeticScript(popup, true);

              const filtered = await tab.navigate(`${live.baseUrl}${UBOL_PAGE_PATH}`, {
                waitUntil: "load",
                timeoutMs: 60_000,
              });
              expect(filtered.ok).toBe(true);
              expect(
                await stepUntil(
                  tab,
                  "String(document.documentElement.dataset.ad ?? '')",
                  (value) => value === "blocked",
                  60_000,
                ),
              ).toBe("blocked");
              expect(
                await stepUntil(
                  tab,
                  "getComputedStyle(document.getElementById('ad-banner-1')).display",
                  (value) => value === "none",
                  60_000,
                ),
              ).toBe("none");
              expect(adRequests).toEqual([]);

              await clickUbolLevel(popup, 0);
              await waitForUbolMode(popup, "0");
              await waitForUbolCosmeticScript(popup, false);

              const unfiltered = await tab.navigate(`${live.baseUrl}${UBOL_PAGE_PATH}`, {
                waitUntil: "load",
                timeoutMs: 60_000,
              });
              expect(unfiltered.ok).toBe(true);
              expect(
                await stepUntil(
                  tab,
                  "String(document.documentElement.dataset.ad ?? '')",
                  (value) => value === "loaded",
                  60_000,
                ),
              ).toBe("loaded");
              expect(adRequests.length).toBeGreaterThan(0);
              expect(
                await tab.evaluate(
                  "getComputedStyle(document.getElementById('ad-banner-1')).display",
                ),
              ).not.toBe("none");
            } finally {
              await popup.close();
            }
          } finally {
            await tab.close();
            await context.close();
          }
        },
        { fetch: fetchAdHost },
      );
    },
    300_000,
  );
});

describe("live Wasm time zone", () => {
  test("Date and Intl use the host zone by default", async () => {
    await withBrowser(async (browser) => {
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      try {
        await tab.setContent("<!doctype html><title>zone</title>", "http://zone.test/", {
          waitUntil: "load",
        });
        expect(await tab.evaluate("new Date(0).getTimezoneOffset()")).toBe(
          String(new Date(0).getTimezoneOffset()),
        );
      } finally {
        await tab.close();
        await context.close();
      }
    });
  });

  test("an explicit context time zone backs Date and Intl", async () => {
    await withBrowser(async (browser) => {
      const context = await browser.createUserContext({ timeZone: "Asia/Jakarta" });
      const tab = await context.createTab();
      try {
        await tab.setContent("<!doctype html><title>zone</title>", "http://zone.test/", {
          waitUntil: "load",
        });
        expect(await tab.evaluate("new Date(0).getTimezoneOffset()")).toBe("-420");
        expect(await tab.evaluate("new Date(0).toString()")).toBe(
          "Thu Jan 01 1970 07:00:00 GMT+0700",
        );
        expect(await tab.evaluate("new Date(2026, 11, 5).toISOString()")).toBe(
          "2026-12-04T17:00:00.000Z",
        );
        expect(await tab.evaluate("Intl.DateTimeFormat().resolvedOptions().timeZone")).toBe(
          "Asia/Jakarta",
        );
      } finally {
        await tab.close();
        await context.close();
      }
    });
  });
});

const RENDER_HTML = `<!doctype html>
<body style="margin:0;width:400px;height:200px;background:linear-gradient(135deg,#1e3a8a,#7c3aed)">
<h1 id="title">card</h1>
<script>
  requestAnimationFrame(() => {});
  setTimeout(() => {}, 100000);
  addEventListener("click", () => {});
  new MutationObserver(() => {}).observe(document.body, { childList: true });
  new Promise(() => {}).then(() => {});
</script>
<script type="module" src="data:text/javascript,("></script>
<script type="module">
  import data from "data:application/json,{}" with { type: "json" };
  document.getElementById("title").textContent = "module ran";
</script>
</body>`;

const NESTED_INPUT = readFileSync(
  fileURLToPath(new URL("../../../tests/browser/nested_input.js", import.meta.url)),
  "utf8",
);

// https://infra.spec.whatwg.org/#algorithm-limits
describe("live Wasm nested input", () => {
  test.each([
    ["scripts", 300],
    ["styles", 20_000],
    ["quadratic", 1000],
    ["markup", 40],
    ["boxes", 50],
    ["drawings", 100],
  ])("nested %s cannot overflow the stack", async (group, levels) => {
    await withBrowser(async (browser) => {
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      await tab.setContent("<!doctype html><body>", "http://nested.test/");
      await tab.evaluate(`${NESTED_INPUT};0`);
      const names: string[] = JSON.parse(
        await tab.evaluate(`JSON.stringify(nestedInputs("${group}"))`),
      );
      expect(names.length).toBeGreaterThan(0);
      for (const name of names) {
        await tab.evaluate(
          `globalThis.outcome = "pending";
           feedNestedInput("${group}", "${name}", ${levels}).then((value) => { outcome = value; });
           0`,
        );
        await stepUntil(tab, "outcome", (value) => value !== "pending", 20_000);
        if (group === "boxes" || group === "drawings") {
          await tab.captureScreenshot({ width: 400, height: 200 });
        }
      }
      await tab.close();
      await context.close();
    });
  }, 120_000);
});

describe("live Wasm memory", () => {
  test("rendering in a fresh context and disposing it returns the memory", async () => {
    const memories: WebAssembly.Memory[] = [];
    const browser = await createTinyBrowser({
      module: { bytes: await loadCoreModuleBytes(WASM_DIRECTORY) },
      fetch: globalThis.fetch,
      webSocket: headerWebSocket,
      files: {},
      instantiate: (getCoreModule, imports) =>
        instantiate(getCoreModule, imports, async (core, coreImports) => {
          const instance = await WebAssembly.instantiate(core, coreImports);
          for (const value of Object.values(instance.exports)) {
            if (value instanceof WebAssembly.Memory) memories.push(value);
          }
          return instance;
        }),
    });
    const bytes = () => memories.reduce((total, memory) => total + memory.buffer.byteLength, 0);
    const render = async () => {
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      await tab.setViewport(400, 200);
      await tab.setContent(RENDER_HTML, "https://card.test/", { waitUntil: "load" });
      expect(await tab.evaluate("document.getElementById('title').textContent")).toBe("module ran");
      await tab.captureScreenshot({ width: 400, height: 200 });
      await tab.close();
      await context.close();
    };
    try {
      expect(memories.length).toBeGreaterThan(0);
      for (let warmup = 0; warmup < 3; warmup += 1) await render();
      const before = bytes();
      for (let round = 0; round < 20; round += 1) await render();
      expect(bytes() - before).toBeLessThan(4 * 1024 * 1024);
    } finally {
      await browser.close();
    }
  }, 120_000);
});


const STATELESS_WASI_IMPORTS = new Set([
  "wasi:cli/environment#get-environment",
  "wasi:clocks/monotonic-clock#now",
  "wasi:clocks/wall-clock#now",
  "wasi:random/insecure-seed#insecure-seed",
  "wasi:random/random#get-random-bytes",
  "wasi:random/random#get-random-u64",
]);

const ALLOWED_CORE_WASI_IMPORTS = new Set([
  ...STATELESS_WASI_IMPORTS,
  "wasi:cli/exit#exit",
  "wasi:cli/exit#exit-with-code",
  "wasi:cli/stderr#get-stderr",
  "wasi:cli/stdin#get-stdin",
  "wasi:cli/stdout#get-stdout",
  "wasi:cli/terminal-input#[resource-drop]terminal-input",
  "wasi:cli/terminal-output#[resource-drop]terminal-output",
  "wasi:cli/terminal-stderr#get-terminal-stderr",
  "wasi:cli/terminal-stdin#get-terminal-stdin",
  "wasi:cli/terminal-stdout#get-terminal-stdout",
  "wasi:clocks/monotonic-clock#subscribe-duration",
  "wasi:filesystem/preopens#get-directories",
  "wasi:filesystem/types#[method]descriptor.append-via-stream",
  "wasi:filesystem/types#[method]descriptor.get-flags",
  "wasi:filesystem/types#[method]descriptor.metadata-hash",
  "wasi:filesystem/types#[method]descriptor.metadata-hash-at",
  "wasi:filesystem/types#[method]descriptor.open-at",
  "wasi:filesystem/types#[method]descriptor.read-via-stream",
  "wasi:filesystem/types#[method]descriptor.stat",
  "wasi:filesystem/types#[method]descriptor.stat-at",
  "wasi:filesystem/types#[method]descriptor.write-via-stream",
  "wasi:filesystem/types#[resource-drop]descriptor",
  "wasi:io/error#[resource-drop]error",
  "wasi:io/poll#[method]pollable.block",
  "wasi:io/poll#[resource-drop]pollable",
  "wasi:io/poll#poll",
  "wasi:io/streams#[method]input-stream.read",
  "wasi:io/streams#[method]input-stream.subscribe",
  "wasi:io/streams#[method]output-stream.blocking-flush",
  "wasi:io/streams#[method]output-stream.check-write",
  "wasi:io/streams#[method]output-stream.subscribe",
  "wasi:io/streams#[method]output-stream.write",
  "wasi:io/streams#[resource-drop]input-stream",
  "wasi:io/streams#[resource-drop]output-stream",
]);

function stripWasiVersion(moduleName: string): string {
  const at = moduleName.indexOf("@");
  return at >= 0 ? moduleName.slice(0, at) : moduleName;
}

describe("live Wasm logging", () => {
  test("routes guest logs through onLog and honors logLevel", async () => {
    const debugLogs: Array<{ level: LogLevel; message: string }> = [];
    const debugBrowser = await launchLiveBrowser(WASM_DIRECTORY, {
      logLevel: "debug",
      onLog: (level, message) => {
        debugLogs.push({ level, message });
      },
    });
    try {
      const context = await debugBrowser.createUserContext();
      const tab = await context.createTab();
      try {
        await tab.setContent(
          "<!doctype html><title>log</title><script>console.log(\"hi\")</script>",
          "https://log.test/",
          { waitUntil: "load" },
        );
      } finally {
        await tab.close();
        await context.close();
      }
    } finally {
      await debugBrowser.close();
    }
    expect(debugLogs.length).toBeGreaterThan(0);
    for (const entry of debugLogs) {
      expect(["trace", "debug", "info", "warn", "error"]).toContain(entry.level);
      expect(entry.message.length).toBeGreaterThan(0);
    }

    const errorLogs: Array<{ level: LogLevel; message: string }> = [];
    const errorBrowser = await launchLiveBrowser(WASM_DIRECTORY, {
      logLevel: "error",
      onLog: (level, message) => {
        errorLogs.push({ level, message });
      },
    });
    try {
      const context = await errorBrowser.createUserContext();
      const tab = await context.createTab();
      try {
        await tab.setContent("<!doctype html><title>quiet</title>", "https://quiet.test/", {
          waitUntil: "load",
        });
      } finally {
        await tab.close();
        await context.close();
      }
    } finally {
      await errorBrowser.close();
    }
    expect(errorLogs.filter((entry) => entry.level !== "error")).toEqual([]);
  });
});

describe("live Wasm WASI surface", () => {
  test("core module imports only expected WASI functions and exposes one linear memory", () => {
    const core = new WebAssembly.Module(
      readFileSync(join(WASM_DIRECTORY, "tinybrowser.core.wasm")),
    );
    const imports = WebAssembly.Module.imports(core);
    expect(imports.filter((entry) => entry.kind !== "function")).toEqual([]);
    const unexpectedWasi = imports
      .filter((entry) => entry.module.startsWith("wasi:"))
      .map((entry) => `${stripWasiVersion(entry.module)}#${entry.name}`)
      .filter((key) => !ALLOWED_CORE_WASI_IMPORTS.has(key));
    expect(unexpectedWasi).toEqual([]);
    const memories = WebAssembly.Module.exports(core).filter(
      (entry) => entry.kind === "memory",
    );
    expect(memories.length).toBe(1);
  });

  test("live session invokes only stateless WASI imports", async () => {
    const calledWasi = new Set<string>();
    const logs: Array<{ level: LogLevel; message: string }> = [];
    const browser = await createTinyBrowser({
      module: { bytes: await loadCoreModuleBytes(WASM_DIRECTORY) },
      fetch: globalThis.fetch,
      webSocket: headerWebSocket,
      files: {},
      logLevel: "debug",
      onLog: (level, message) => {
        logs.push({ level, message });
      },
      loadFonts: async () => [readFileSync(FONT_PATH)],
      instantiate: (getCoreModule, imports) =>
        instantiate(getCoreModule, imports, async (core, coreImports) => {
          if (coreImports === undefined) return WebAssembly.instantiate(core);
          const wrapped: WebAssembly.Imports = {};
          for (const [moduleName, entries] of Object.entries(coreImports)) {
            if (!moduleName.startsWith("wasi:")) {
              wrapped[moduleName] = entries;
              continue;
            }
            const normalized = stripWasiVersion(moduleName);
            const wrappedEntries: Record<string, WebAssembly.ImportValue> = {};
            for (const [name, value] of Object.entries(entries as Record<string, WebAssembly.ImportValue>)) {
              if (typeof value === "function") {
                wrappedEntries[name] = (...args: unknown[]) => {
                  calledWasi.add(`${normalized}#${name}`);
                  return (value as (...params: unknown[]) => unknown)(...args);
                };
              } else {
                wrappedEntries[name] = value;
              }
            }
            wrapped[moduleName] = wrappedEntries;
          }
          return WebAssembly.instantiate(core, wrapped);
        }),
    });
    try {
      const context = await browser.createUserContext();
      const tab = await context.createTab();
      try {
        await tab.setViewport(320, 180);
        await tab.setContent(
          `<!doctype html>
          <body style="margin:0;width:320px;height:180px;background:#112233">
          <p id="out"></p>
          <script>
            const bytes = new Uint8Array(16);
            crypto.getRandomValues(bytes);
            const t0 = Date.now();
            const p0 = performance.now();
            const r = Math.random();
            console.log("wasi-audit", t0, p0, r);
            setTimeout(() => {
              document.getElementById("out").textContent = String(bytes.length);
            }, 0);
          </script>
          </body>`,
          "https://wasi-audit.test/",
          { waitUntil: "load" },
        );
        expect(
          await stepUntil(
            tab,
            "document.getElementById(\"out\").textContent",
            (value) => value === "16",
          ),
        ).toBe("16");
        const png = await tab.captureScreenshot({ width: 320, height: 180 });
        expect(png.byteLength).toBeGreaterThan(0);
      } finally {
        await tab.close();
        await context.close();
      }
    } finally {
      await browser.close();
    }

    expect(logs.length).toBeGreaterThan(0);
    expect(calledWasi.size).toBeGreaterThan(0);
    const statefulCalls = [...calledWasi].filter(
      (key) => !STATELESS_WASI_IMPORTS.has(key),
    );
    expect(statefulCalls).toEqual([]);
  }, 60_000);
});


const BROWSER_MCP_EXTENSION = process.env.TINYBROWSER_BROWSER_MCP_EXTENSION;

function readExtensionFiles(root: string): Record<string, Uint8Array> {
  const files: Record<string, Uint8Array> = {};
  const walk = (relative: string): void => {
    for (const entry of readdirSync(join(root, relative), {
      withFileTypes: true,
    })) {
      const path = relative === "" ? entry.name : `${relative}/${entry.name}`;
      if (entry.isDirectory()) {
        walk(path);
      } else if (entry.isFile()) {
        files[path] = new Uint8Array(readFileSync(join(root, path)));
      }
    }
  };
  walk("");
  return files;
}

describe("live Wasm Browser MCP", () => {
  // https://w3c.github.io/webcrypto/#SubtleCrypto-method-verify
  // https://w3c.github.io/webcrypto/#SubtleCrypto-method-digest
  test("installs the extension, covers its chrome surface, and drives its background worker", async () => {
    if (BROWSER_MCP_EXTENSION === undefined) {
      console.log(
        "skipping live Wasm Browser MCP: set TINYBROWSER_BROWSER_MCP_EXTENSION to the unpacked extension directory",
      );
      return;
    }
    await withBrowser(async (browser) => {
      const encoder = new TextEncoder();
      const extension = await browser.installExtension(
        {
          type: "files",
          rootPathForId: "/extensions/browser-mcp",
          files: readExtensionFiles(BROWSER_MCP_EXTENSION),
        },
        { grant: "declared" },
      );
      expect(extension.version).toBe("2.2.3");
      expect(extension.source).toBe("unpacked");
      expect(extension.name).toContain("Browser MCP");

      const { publicKey, privateKey } = generateKeyPairSync("ec", {
        namedCurve: "P-256",
      });
      const spki = publicKey
        .export({ type: "spki", format: "der" })
        .toString("base64");
      const data = encoder.encode("browser-mcp-pair-v1");
      const signature = sign("sha256", data, {
        key: privateKey,
        dsaEncoding: "ieee-p1363",
      }).toString("base64");
      const dataBase64 = Buffer.from(data).toString("base64");

      const surface = await browser.installExtension(
        {
          type: "files",
          rootPathForId: "/extensions/mcp-surface",
          files: {
            "manifest.json": encoder.encode(
              JSON.stringify({
                manifest_version: 3,
                name: "MCP Surface",
                version: "1.0",
                permissions: ["tabs"],
              }),
            ),
            "page.html": encoder.encode(
              '<!doctype html><title>MCP Surface</title><script src="page.js"></script>',
            ),
            "page.js": encoder.encode(`
globalThis.probe = undefined;
(async () => {
  const fromBase64 = (text) => Uint8Array.from(atob(text), (ch) => ch.charCodeAt(0));
  const toBase64 = (bytes) => btoa(String.fromCharCode(...bytes));
  const key = await crypto.subtle.importKey('spki', fromBase64(${JSON.stringify(spki)}), { name: 'ECDSA', namedCurve: 'P-256' }, false, ['verify']);
  const data = fromBase64(${JSON.stringify(dataBase64)});
  const signature = fromBase64(${JSON.stringify(signature)});
  const valid = await crypto.subtle.verify({ name: 'ECDSA', hash: 'SHA-256' }, key, signature, data);
  const tampered = signature.slice();
  tampered[tampered.length - 1] ^= 1;
  const invalid = await crypto.subtle.verify({ name: 'ECDSA', hash: 'SHA-256' }, key, tampered, data);
  const digest = toBase64(new Uint8Array(await crypto.subtle.digest('SHA-256', data)));
  const tabs = await chrome.tabs.query({ currentWindow: true });
  const groupId = await chrome.tabs.group({ tabIds: tabs.map((tab) => tab.id) });
  const windows = await chrome.windows.getAll({ populate: true });
  const current = await chrome.windows.getCurrent();
  globalThis.probe = {
    valid,
    invalid,
    digest,
    tabCount: tabs.length,
    groupId,
    windowCount: windows.length,
    windowIds: windows.map((window) => window.id),
    currentWindowId: current.id,
    fileAccess: await chrome.extension.isAllowedFileSchemeAccess(),
    incognitoAccess: await chrome.extension.isAllowedIncognitoAccess(),
  };
})().catch((error) => {
  globalThis.probe = { failed: String(error) };
});
`),
          },
        },
        { grant: "declared" },
      );

      const context = await browser.createUserContext();
      const tab = await context.createTab();
      try {
        const navigation = await tab.navigate(
          `chrome-extension://${surface.id}/page.html`,
          { waitUntil: "load" },
        );
        expect(navigation.ok).toBe(true);
        const raw = await stepUntil(
          tab,
          "globalThis.probe === undefined ? '' : JSON.stringify(globalThis.probe)",
          (value) => value !== "",
        );
        const probe = JSON.parse(raw) as {
          failed?: string;
          valid: boolean;
          invalid: boolean;
          digest: string;
          tabCount: number;
          groupId: number;
          windowCount: number;
          windowIds: number[];
          currentWindowId: number;
          fileAccess: boolean;
          incognitoAccess: boolean;
        };
        expect(probe.failed).toBeUndefined();
        expect(probe.valid).toBe(true);
        expect(probe.invalid).toBe(false);
        expect(probe.digest).toBe(
          createHash("sha256").update(data).digest("base64"),
        );
        expect(probe.tabCount).toBeGreaterThan(0);
        expect(probe.groupId).toBeGreaterThanOrEqual(0);
        expect(probe.windowCount).toBe(probe.windowIds.length);
        expect(probe.windowIds).toContain(probe.currentWindowId);
        expect(probe.fileAccess).toBe(false);
        expect(probe.incognitoAccess).toBe(false);
      } finally {
        await tab.close();
        await context.close();
      }

      const workerContext = await browser.createUserContext();
      const popup = await workerContext.createTab();
      try {
        const navigation = await popup.navigate(
          `chrome-extension://${extension.id}/popup.html`,
          { waitUntil: "load" },
        );
        expect(navigation.ok).toBe(true);
        await popup.evaluate(`
globalThis.workerProbe = undefined;
try {
  chrome.runtime.sendMessage({ browserControl: 'getBrowserControl' }).then(
    (reply) => {
      globalThis.workerProbe = JSON.stringify({ ok: true, reply });
    },
    (error) => {
      globalThis.workerProbe = JSON.stringify({ ok: false, error: String(error) });
    },
  );
} catch (error) {
  globalThis.workerProbe = JSON.stringify({ ok: false, error: String(error) });
}
'started'
`);
        const raw = await stepUntil(
          popup,
          "globalThis.workerProbe === undefined ? '' : globalThis.workerProbe",
          (value) => value !== "",
          20_000,
        );
        if (raw === "") throw new Error("the popup never settled its runtime message");
        const probe = JSON.parse(raw) as {
          ok: boolean;
          error?: string;
          reply?: {
            ok?: boolean;
            output?: {
              apps?: unknown[];
              connection?: { state?: string };
              paused?: boolean;
            };
          };
        };
        expect(probe.error).toBeUndefined();
        expect(probe.ok).toBe(true);
        expect(probe.reply?.ok).toBe(true);
        expect(Array.isArray(probe.reply?.output?.apps)).toBe(true);
        expect(probe.reply?.output?.paused).toBe(false);
        expect(probe.reply?.output?.connection?.state?.length).toBeGreaterThan(0);
      } finally {
        await popup.close();
        await workerContext.close();
      }
    });
  }, 120_000);
});

const OPENCODE_BROWSE_ID = "mfnicocicmmlkpjnaffgihfjhdgjkdjg";
const OPENCODE_BROWSE_VERSION = "0.4.0";
const OPENCODE_BROWSE_MCP_PROTOCOL = "2026-07-28";

function freeBrowsePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const tryPort = (port: number): void => {
      if (port > 19997) {
        reject(new Error("no free browse relay port in 19990..=19997"));
        return;
      }
      const server = createTcpServer();
      server.once("error", () => tryPort(port + 1));
      server.listen(port, "127.0.0.1", () => {
        server.close(() => resolve(port));
      });
    };
    tryPort(19990);
  });
}

class OutputLines {
  readonly history: string[] = [];
  readonly #lines: string[] = [];
  readonly #waiters: Array<() => void> = [];
  #closed = false;

  constructor(stream: Readable) {
    this.#read(stream).catch(() => undefined);
  }

  async #read(stream: Readable): Promise<void> {
    const decoder = new TextDecoder();
    let buffer = "";
    try {
      for await (const chunk of stream) {
        buffer += decoder.decode(chunk, { stream: true });
        for (;;) {
          const index = buffer.indexOf("\n");
          if (index < 0) break;
          this.#push(buffer.slice(0, index));
          buffer = buffer.slice(index + 1);
        }
      }
    } finally {
      if (buffer !== "") this.#push(buffer);
      this.#closed = true;
      this.#wake();
    }
  }

  #push(line: string): void {
    const clean = line.endsWith("\r") ? line.slice(0, -1) : line;
    this.history.push(clean);
    this.#lines.push(clean);
    this.#wake();
  }

  #wake(): void {
    for (const wake of this.#waiters.splice(0)) wake();
  }

  async next(timeoutMs: number): Promise<string> {
    const deadline = performance.now() + timeoutMs;
    for (;;) {
      const line = this.#lines.shift();
      if (line !== undefined) return line;
      if (this.#closed) throw new Error("the process closed its output");
      const remaining = deadline - performance.now();
      if (remaining <= 0) throw new Error("timed out waiting for a line of output");
      await new Promise<void>((resolve) => {
        const timer = setTimeout(resolve, Math.min(remaining, 50));
        this.#waiters.push(() => {
          clearTimeout(timer);
          resolve();
        });
      });
    }
  }

  async waitFor(needle: string, timeoutMs: number): Promise<string> {
    const deadline = performance.now() + timeoutMs;
    for (;;) {
      const line = await this.next(Math.max(1, deadline - performance.now()));
      if (line.includes(needle)) return line;
      if (performance.now() >= deadline) {
        throw new Error(
          `timed out waiting for ${needle}; output:\n${this.history.join("\n")}`,
        );
      }
    }
  }
}

function installBrowse(home: string): string {
  const prefix = join(home, "npm");
  const cached = join(home, "browse-binary");
  if (existsSync(cached)) return cached;
  const installed = spawnSync(
    "npm",
    [
      "install",
      "--prefix",
      prefix,
      "--no-audit",
      "--no-fund",
      "--loglevel=error",
      `@opencode/browse@${OPENCODE_BROWSE_VERSION}`,
    ],
    {
      env: {
        ...browseEnvironment(home, 19_990),
        npm_config_cache: join(home, "npm-cache"),
        npm_config_update_notifier: "false",
      },
      stdio: ["ignore", "ignore", "pipe"],
    },
  );
  if (installed.status !== 0) {
    throw new Error(
      `npm install @opencode/browse@${OPENCODE_BROWSE_VERSION} failed: ${installed.stderr.toString()}`,
    );
  }
  const native = join(
    prefix,
    "node_modules/@opencode/browse-linux-x64/bin/browse",
  );
  if (existsSync(native)) return native;
  const launcher = join(prefix, "node_modules/.bin/browse");
  if (!existsSync(launcher)) {
    throw new Error("the npm install has no browse executable");
  }
  return launcher;
}

async function downloadBrowseExtension(): Promise<Uint8Array> {
  const query = encodeURIComponent(`id=${OPENCODE_BROWSE_ID}&uc`);
  const response = await fetch(
    `https://clients2.google.com/service/update2/crx?response=redirect&prodversion=125.0&acceptformat=crx2,crx3&x=${query}`,
    { redirect: "follow" },
  );
  if (!response.ok) {
    throw new Error(`the Chrome Web Store answered ${response.status}`);
  }
  return new Uint8Array(await response.arrayBuffer());
}

class BrowseMcpClient {
  readonly #child: ChildProcessByStdio<Writable, Readable, null>;
  readonly #lines: OutputLines;
  #nextId = 1;

  constructor(binary: string, env: Record<string, string>) {
    this.#child = spawn(binary, ["mcp"], {
      env,
      stdio: ["pipe", "pipe", "ignore"],
    });
    this.#lines = new OutputLines(this.#child.stdout);
  }

  meta(): Record<string, unknown> {
    return {
      "io.modelcontextprotocol/protocolVersion": OPENCODE_BROWSE_MCP_PROTOCOL,
      "io.modelcontextprotocol/clientCapabilities": {},
      "io.modelcontextprotocol/clientInfo": { name: "opencode", version: "wasm-test" },
    };
  }

  async request(
    method: string,
    params: Record<string, unknown>,
  ): Promise<Record<string, unknown>> {
    const id = this.#nextId;
    this.#nextId += 1;
    const line = `${JSON.stringify({ jsonrpc: "2.0", id, method, params })}\n`;
    await new Promise<void>((resolve, reject) => {
      this.#child.stdin.write(line, (error) => {
        if (error === null || error === undefined) resolve();
        else reject(error);
      });
    });
    for (;;) {
      const line = await this.#lines.next(60_000);
      if (line.trim() === "") continue;
      let message: Record<string, unknown>;
      try {
        message = JSON.parse(line) as Record<string, unknown>;
      } catch {
        continue;
      }
      if (message.id !== id) continue;
      if (message.error !== undefined) {
        throw new Error(`${method} failed: ${JSON.stringify(message.error)}`);
      }
      return message.result as Record<string, unknown>;
    }
  }

  async call(tool: string, args: Record<string, unknown>): Promise<Record<string, unknown>> {
    const result = await this.request("tools/call", {
      name: tool,
      arguments: args,
      _meta: this.meta(),
    });
    if (result.isError === true) {
      throw new Error(`${tool} failed: ${JSON.stringify(result)}`);
    }
    return result;
  }

  async text(tool: string, args: Record<string, unknown>): Promise<string> {
    const result = await this.call(tool, args);
    const content = result.content as Array<Record<string, unknown>> | undefined;
    const text = content?.[0]?.text;
    if (typeof text !== "string") {
      throw new Error(`${tool} returned no text: ${JSON.stringify(result)}`);
    }
    return text;
  }

  async json(tool: string, args: Record<string, unknown>): Promise<Record<string, any>> {
    return JSON.parse(await this.text(tool, args)) as Record<string, any>;
  }

  dispose(): void {
    this.#child.kill();
  }
}

function snapshotRef(snapshot: string, needle: string): string {
  const line = snapshot
    .split("\n")
    .find((candidate) => candidate.includes(needle));
  if (line === undefined) throw new Error(`no ${needle} in the snapshot:\n${snapshot}`);
  const start = line.indexOf("[ref=");
  if (start < 0) throw new Error(`no ref on the ${needle} line: ${line}`);
  const rest = line.slice(start + 5);
  const end = rest.indexOf("]");
  if (end < 0) throw new Error(`an unterminated ref on the ${needle} line: ${line}`);
  return rest.slice(0, end);
}

interface McpTarget {
  readonly baseUrl: string;
  readonly apiHits: () => number;
  readonly stop: () => void;
}

async function startMcpTarget(): Promise<McpTarget> {
  let apiHits = 0;
  const page = `<!doctype html><title>Browse MCP target</title>
<h1>Browse MCP target</h1>
<label>Your name <input id="name" aria-label="Your name"></label>
<button id="save" type="button">Save answer</button>
<p id="api">loading</p>
<p id="out"></p>
<script>
  document.getElementById('save').addEventListener('click', () => {
    document.getElementById('out').textContent = 'saved ' + document.getElementById('name').value;
  });
  fetch('/api/data').then((response) => response.json()).then((data) => {
    document.getElementById('api').textContent = data.value;
  });
</script>`;
  const server = createServer((request, response) => {
    const path = new URL(request.url ?? "/", "http://127.0.0.1").pathname;
    if (path === "/api/data") {
      apiHits += 1;
      response.setHeader("content-type", "application/json");
      response.end(JSON.stringify({ value: "from the api" }));
      return;
    }
    response.setHeader("content-type", "text/html");
    response.end(page);
  });
  await new Promise<void>((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolve);
  });
  const address = server.address();
  if (address === null || typeof address === "string") {
    throw new Error("the MCP target server has no port");
  }
  return {
    baseUrl: `http://127.0.0.1:${address.port}/`,
    apiHits: () => apiHits,
    stop: () => {
      server.closeAllConnections();
      server.close();
    },
  };
}

async function pollMcp<T>(
  produce: () => Promise<T>,
  done: (value: T) => boolean,
  timeoutMs: number,
  label: string,
): Promise<T> {
  return waitUntil(`the MCP probe for ${label}`, timeoutMs, async () => {
    try {
      const value = await produce();
      return done(value) ? value : undefined;
    } catch {
      return undefined;
    }
  });
}

// https://developer.chrome.com/docs/extensions/reference/api/debugger — the OpenCode Browse extension pairs with the pinned npm relay and its MCP server drives the browser through chrome.debugger, so the wasm browser has to answer the CDP the relay sends and serve a real page.
describe("live Wasm OpenCode Browse", () => {
  test(
    "pairs with the browse relay and drives a page through MCP",
    async () => {
      if (!(await tcpReachable("clients2.google.com", 443))) {
        console.log(
          "skipping the live Wasm OpenCode Browse flow: clients2.google.com:443 is unreachable",
        );
        return;
      }
      if (!(await tcpReachable("registry.npmjs.org", 443))) {
        console.log(
          "skipping the live Wasm OpenCode Browse flow: registry.npmjs.org:443 is unreachable",
        );
        return;
      }

      const home = mkdtempSync(join(tmpdir(), "tinybrowser-wasm-browse-"));
      for (const directory of ["data", "config", "state", "cache", "run", "files", "browse"]) {
        mkdirSync(join(home, directory), { recursive: true });
      }
      let serve: ChildProcess | undefined;
      let pair: ChildProcessByStdio<null, Readable, null> | undefined;
      let mcp: BrowseMcpClient | undefined;
      let browser: TinyBrowserPromise | undefined;
      let target: McpTarget | undefined;
      let pumping = false;
      let pumpTask: Promise<void> | undefined;
      try {
        const binary = installBrowse(home);
        const port = await freeBrowsePort();
        const env = browseEnvironment(home, port);
        serve = spawn(binary, ["serve"], {
          env,
          stdio: ["ignore", "ignore", "ignore"],
        });
        await waitForListening(port, 60_000);

        pair = spawn(binary, ["pair", "--wait-seconds", "180"], {
          env,
          stdio: ["ignore", "pipe", "ignore"],
        });
        const pairLines = new OutputLines(pair.stdout);
        const codeLine = await pairLines.waitFor("Pairing code: ", 90_000);
        const code = /[0-9A-Z]{4}-[0-9A-Z]{4}/.exec(codeLine)?.[0];
        if (code === undefined) {
          throw new Error(`no pairing code in ${JSON.stringify(codeLine)}`);
        }

        const archive = await downloadBrowseExtension();
        const live = await launchLiveBrowser(WASM_DIRECTORY, {
          loadFonts: async () => [readFileSync(FONT_PATH)],
        });
        browser = live;
        const extension = await live.installExtension(
          { type: "archive", bytes: archive },
          { grant: "declared" },
        );
        expect(extension.id).toBe(OPENCODE_BROWSE_ID);
        expect(extension.version).toMatch(/^\d+\.\d+\.\d+/);
        expect(extension.source).toBe("archive");

        const context = await live.createUserContext();
        const tab = await context.createTab();
        const onboarding = await tab.navigate(
          `chrome-extension://${extension.id}/onboarding.html#code=${code}&port=${port}`,
          { waitUntil: "load" },
        );
        expect(onboarding.ok).toBe(true);

        let paired = false;
        let pairingFailure: unknown;
        void pairLines.waitFor("✓ Paired", 180_000).then(
          () => {
            paired = true;
          },
          (error: unknown) => {
            pairingFailure = error;
          },
        );
        await waitUntil("the browse relay to pair", 110_000, async () => {
          if (pairingFailure !== undefined) throw pairingFailure;
          if (paired) return true;
          await live.step();
          return undefined;
        });

        pumping = true;
        pumpTask = (async () => {
          while (pumping) {
            await live.step();
            await new Promise((resolve) => { setTimeout(resolve, 5); });
          }
        })();

        mcp = new BrowseMcpClient(binary, env);
        const discover = await mcp.request("server/discover", {
          _meta: mcp.meta(),
        });
        expect(discover.resultType).toBe("complete");
        const tools = await mcp.request("tools/list", { _meta: mcp.meta() });
        const names = (tools.tools as Array<{ name: string }>).map(
          (tool) => tool.name,
        );
        for (const tool of [
          "navigate",
          "snapshot",
          "click",
          "type",
          "screenshot",
          "network",
          "eval",
        ]) {
          expect(names).toContain(tool);
        }

        const status = await pollMcp(
          () => mcp!.json("status", {}),
          (value) => value.connected === true,
          60_000,
          "the paired browse extension",
        );
        expect(status.pairingState).toBe("connected");

        target = await startMcpTarget();
        const pageUrl = target.baseUrl;
        const opened = await mcp.json("navigate", { url: pageUrl });
        expect(typeof opened.tab).toBe("number");
        expect(opened.url).toBe(pageUrl);
        const page = opened.tab;

        const network = await mcp.json("network", {
          tab: page,
          action: "start",
          urlFilter: "/api/",
        });
        expect(network.active).toBe(true);
        const reloaded = await mcp.json("navigate", { tab: page, url: pageUrl });
        expect(reloaded.tab).toBe(page);
        const captured = await mcp.json("network", { tab: page, action: "stop" });
        const exchanges = captured.exchanges as Array<Record<string, any>>;
        const api = exchanges.find((exchange) =>
          String(exchange.request?.url ?? "").endsWith("/api/data"),
        );
        expect(api?.response?.status).toBe(200);

        const snapshot = await mcp.text("snapshot", { tab: page });
        expect(snapshot).toContain("Browse MCP target");
        const name = snapshotRef(snapshot, '"Your name"');
        const save = snapshotRef(snapshot, '"Save answer"');
        await mcp.json("type", { tab: page, ref: name, text: "Ada" });
        await mcp.json("click", { tab: page, ref: save });

        const state = await pollMcp(
          () =>
            mcp!.json("eval", {
              tab: page,
              expression:
                "({out: document.getElementById('out').textContent, name: document.getElementById('name').value, api: document.getElementById('api').textContent})",
              world: "main",
            }),
          (value) => value.out === "saved Ada" && value.api === "from the api",
          30_000,
          "the clicked button and the page's API response",
        );
        expect(state.name).toBe("Ada");
        expect(state.api).toBe("from the api");
        expect(target.apiHits()).toBeGreaterThanOrEqual(2);

        const shot = await mcp.call("screenshot", { tab: page, format: "png" });
        const content = shot.content as Array<Record<string, unknown>>;
        const image = content.find((item) => item.type === "image");
        expect(image?.mimeType).toBe("image/png");
        const bytes = Buffer.from(String(image?.data ?? ""), "base64");
        expect(bytes.subarray(0, 4)).toEqual(
          Buffer.from([0x89, 0x50, 0x4e, 0x47]),
        );

        const closed = await mcp.json("tabs", { action: "close", tab: page });
        expect(Array.isArray(closed.closed)).toBe(true);
        expect((closed.closed as unknown[]).length).toBeGreaterThan(0);
      } finally {
        pumping = false;
        if (pumpTask !== undefined) await pumpTask;
        mcp?.dispose();
        pair?.kill();
        serve?.kill();
        await browser?.close();
        target?.stop();
        rmSync(home, { recursive: true, force: true });
      }
    },
    300_000,
  );
});
