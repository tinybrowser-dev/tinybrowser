import { describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, statSync } from "node:fs";
import { createServer } from "node:http";
import type { Server } from "node:http";
import { createServer as createTcpServer, Socket } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import { createTinyBrowser } from "../dist/index.js";
import type { TinyBrowser } from "../dist/index.js";
import {
  createNodeModuleLoader,
  createNodeTransport,
  createNodeWasi,
  serveWebDriver,
} from "../dist/node.js";
import type { WebDriverServerHandle } from "../dist/node.js";
import { instantiate } from "../dist/wasm/tinybrowser.js";

const WASM_DIRECTORY = fileURLToPath(new URL("../dist/wasm/", import.meta.url));
const FONT_PATH = fileURLToPath(
  new URL("../../../crates/renderer/testdata/tiny.ttf", import.meta.url),
);

const PAGE = Buffer.from(
  `<!doctype html><title>Browse BiDi live</title><h1>Browse BiDi live</h1>
<button id=go>Press</button>
<input id=name aria-label="Your name">
<select id=choice aria-label="Choice"><option value=a>Alpha</option><option value=b>Beta</option></select>
<input id=file type=file aria-label="File">
<div id=hover style="width:100px;height:100px;background:blue">hover</div>
<div style="height:2000px">tall</div><p id=bottom>Bottom</p>
<script>
document.getElementById("go").addEventListener("click", () => { document.title = "Pressed"; });
document.getElementById("name").addEventListener("keydown", (event) => { document.body.dataset.key = event.key; });
document.getElementById("hover").addEventListener("mouseover", () => { document.body.dataset.hovered = "yes"; });
console.log("page-ready");
</script>`,
);

const TWO = Buffer.from("<!doctype html><title>Two</title><h1>Two</h1>");
const JSON_BODY = Buffer.from('{"ok":true}');
const PIXEL = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==",
  "base64",
);

interface BrowseResult {
  readonly code: number;
  readonly stdout: string;
  readonly stderr: string;
  readonly text: string;
}

interface TestServer {
  readonly baseUrl: string;
  close(): Promise<void>;
}

function startServer(): Promise<TestServer> {
  const server: Server = createServer((request, response) => {
    const path = request.url ?? "/";
    if (path === "/two") {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(TWO);
      return;
    }
    if (path === "/data.json") {
      response.writeHead(200, { "content-type": "application/json" });
      response.end(JSON_BODY);
      return;
    }
    if (path === "/pixel.png") {
      response.writeHead(200, { "content-type": "image/png" });
      response.end(PIXEL);
      return;
    }
    if (path === "/upload") {
      const chunks: Buffer[] = [];
      request.on("data", (chunk: Buffer) => {
        chunks.push(chunk);
      });
      request.on("end", () => {
        response.writeHead(200, { "content-type": "text/plain" });
        response.end(Buffer.concat(chunks));
      });
      return;
    }
    response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
    response.end(PAGE);
  });
  return new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      server.off("error", reject);
      const address = server.address();
      if (address === null || typeof address === "string") {
        reject(new Error("the test server has no address"));
        return;
      }
      resolve({
        baseUrl: `http://127.0.0.1:${address.port}`,
        close: () =>
          new Promise<void>((done) => {
            server.closeAllConnections();
            server.close(() => done());
          }),
      });
    });
  });
}

function tcpReachable(host: string, port: number): Promise<boolean> {
  return new Promise((resolve) => {
    const socket = new Socket();
    let settled = false;
    const finish = (reached: boolean): void => {
      if (settled) return;
      settled = true;
      socket.destroy();
      resolve(reached);
    };
    socket.setTimeout(2_000);
    socket.once("connect", () => finish(true));
    socket.once("timeout", () => finish(false));
    socket.once("error", () => finish(false));
    socket.connect(port, host);
  });
}

function freePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const server = createTcpServer();
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      if (address === null || typeof address === "string") {
        server.close();
        reject(new Error("no free port"));
        return;
      }
      const port = address.port;
      server.close(() => resolve(port));
    });
  });
}

async function waitForListening(port: number, timeoutMs: number): Promise<void> {
  const deadline = performance.now() + timeoutMs;
  while (!(await tcpReachable("127.0.0.1", port))) {
    if (performance.now() >= deadline) {
      throw new Error(`the browse relay never listened on ${port}`);
    }
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
}

function browseEnvironment(home: string, port: number): Record<string, string> {
  const env: Record<string, string> = {};
  for (const [name, value] of Object.entries(process.env)) {
    if (value !== undefined) env[name] = value;
  }
  return {
    ...env,
    HOME: home,
    XDG_DATA_HOME: join(home, "data"),
    XDG_CONFIG_HOME: join(home, "config"),
    XDG_STATE_HOME: join(home, "state"),
    XDG_CACHE_HOME: join(home, "cache"),
    XDG_RUNTIME_DIR: join(home, "run"),
    OPENCODE_BROWSER_HOME: join(home, "browse"),
    OPENCODE_BROWSER_PORT: String(port),
    OPENCODE_BROWSER_AUTOSTART: "0",
    OPENCODE_BROWSER_AUTO_UPDATE: "off",
    OPENCODE_BROWSER_UPDATE_CHECK: "0",
    OPENCODE_BROWSER_FILE_ROOTS: join(home, "files"),
  };
}

class Browse {
  readonly #binary: string;
  readonly #env: Record<string, string>;

  constructor(binary: string, env: Record<string, string>) {
    this.#binary = binary;
    this.#env = env;
  }

  async run(args: readonly string[]): Promise<BrowseResult> {
    const child = Bun.spawn({
      cmd: [this.#binary, ...args],
      env: this.#env,
      stdin: "ignore",
      stdout: "pipe",
      stderr: "pipe",
    });
    const [stdout, stderr, code] = await Promise.all([
      new Response(child.stdout).text(),
      new Response(child.stderr).text(),
      child.exited,
    ]);
    return { code, stdout, stderr, text: stdout + stderr };
  }

  async ok(args: readonly string[]): Promise<string> {
    const result = await this.run(args);
    expect(result.code, `browse ${args.join(" ")}\n${result.text}`).toBe(0);
    return result.stdout;
  }

  async json(args: readonly string[]): Promise<Record<string, any>> {
    const stdout = await this.ok(args);
    return parseJsonOutput(stdout);
  }
}

function parseJsonOutput(text: string): Record<string, any> {
  const lines = text.trim().split("\n");
  for (let index = 0; index < lines.length; index += 1) {
    try {
      const value: unknown = JSON.parse(lines.slice(index).join("\n"));
      if (value !== null && typeof value === "object") {
        return value as Record<string, any>;
      }
    } catch {}
  }
  throw new Error(`expected JSON from browse:\n${text}`);
}

function isRelayProcess(pid: number): boolean {
  try {
    return readFileSync(`/proc/${pid}/cmdline`).includes("browse\u0000serve");
  } catch {
    return false;
  }
}

function processAlive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

async function stopRelay(port: number): Promise<void> {
  let pid = 0;
  try {
    const response = await fetch(`http://127.0.0.1:${port}/version`);
    const version = (await response.json()) as { pid?: unknown };
    if (typeof version.pid === "number") pid = version.pid;
  } catch {
    return;
  }
  if (pid <= 0 || !isRelayProcess(pid)) return;
  for (const signal of ["SIGTERM", "SIGKILL"] as const) {
    if (!processAlive(pid)) return;
    process.kill(pid, signal);
    const deadline = performance.now() + 5_000;
    while (processAlive(pid) && performance.now() < deadline) {
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
  }
}

// https://w3c.github.io/webdriver-bidi/ — browse's Firefox-family driver speaks WebDriver BiDi to a browser it connects to. The wasm browser has to answer every command browse's driver sends without an extension.
describe("live Wasm OpenCode Browse over WebDriver BiDi", () => {
  test(
    "drives the wasm browser with the browse CLI",
    async () => {
      if (process.env.TINYBROWSER_BROWSE_LIVE !== "1") {
        console.log(
          "skipping the live Wasm browse BiDi flow: set TINYBROWSER_BROWSE_LIVE=1",
        );
        return;
      }
      const binary = process.env.BROWSE_BIN ?? "browse";
      const version = Bun.spawnSync({
        cmd: [binary, "--version"],
        stdin: "ignore",
        stdout: "ignore",
        stderr: "ignore",
      });
      if (version.exitCode !== 0) {
        console.log(
          "skipping the live Wasm browse BiDi flow: put the @opencode/browse binary on PATH or set BROWSE_BIN",
        );
        return;
      }

      const home = mkdtempSync(join(tmpdir(), "tinybrowser-wasm-bidi-"));
      for (const directory of ["data", "config", "state", "cache", "run", "files", "browse"]) {
        mkdirSync(join(home, directory), { recursive: true });
      }
      const port = await freePort();
      const env = browseEnvironment(home, port);
      const server = await startServer();
      const page = `${server.baseUrl}/`;
      let relay: ReturnType<typeof Bun.spawn> | undefined;
      let browser: TinyBrowser | undefined;
      let driver: WebDriverServerHandle | undefined;
      try {
        browser = await createTinyBrowser({
          instantiate,
          module: createNodeModuleLoader(
            join(WASM_DIRECTORY, "tinybrowser.core.wasm"),
          ),
          wasi: createNodeWasi(),
          transport: createNodeTransport(),
          loadFonts: async () => [readFileSync(FONT_PATH)],
        });
        driver = await serveWebDriver(browser);
        relay = Bun.spawn({
          cmd: [binary, "serve"],
          env,
          stdin: "ignore",
          stdout: "ignore",
          stderr: "ignore",
        });
        await waitForListening(port, 60_000);

        const browse = new Browse(binary, env);
        const connected = await browse.ok([
          "firefox",
          "--url",
          `ws://127.0.0.1:${driver.port}/session`,
        ]);
        expect(connected).toContain("Connected");

        const opened = await browse.json(["navigate", "--timeout", "10000", page]);
        expect(typeof opened.tab).toBe("number");
        expect(opened.url).toBe(page);
        expect(opened.title).toBe("Browse BiDi live");
        const tab = String(opened.tab);

        expect(await browse.ok(["eval", "--tab", tab, "document.title"])).toContain(
          "Browse BiDi live",
        );
        const listed = await browse.json(["tabs"]);
        expect(
          (listed.tabs as Array<{ tab: number }>).some((entry) => String(entry.tab) === tab),
        ).toBe(true);

        const snapshot = await browse.ok(["snapshot", "--tab", tab]);
        expect(snapshot).toContain('button "Press"');
        const pressRef = /button "Press" \[ref=(e\d+)\]/.exec(snapshot)?.[1];
        expect(pressRef).toBeDefined();

        await browse.ok([
          "click",
          "--tab",
          tab,
          "--ref",
          pressRef ?? "e1",
        ]);
        expect(
          await browse.ok(["eval", "--tab", tab, "document.title"]),
        ).toContain("Pressed");

        await browse.ok(["fill", "--tab", tab, "--selector", "#name", "Ada"]);
        expect(
          await browse.ok([
            "eval",
            "--tab",
            tab,
            "document.querySelector('#name').value",
          ]),
        ).toContain("Ada");
        await browse.ok([
          "type",
          "--tab",
          tab,
          "--selector",
          "#name",
          " Lovelace",
        ]);
        expect(
          await browse.ok([
            "eval",
            "--tab",
            tab,
            "document.querySelector('#name').value",
          ]),
        ).toContain("Ada Lovelace");
        await browse.ok(["select", "--tab", tab, "--selector", "#choice", "b"]);
        expect(
          await browse.ok([
            "eval",
            "--tab",
            tab,
            "document.querySelector('#choice').value",
          ]),
        ).toContain('"b"');
        await browse.ok(["press", "--tab", tab, "--selector", "#name", "Enter"]);
        expect(
          await browse.ok(["eval", "--tab", tab, "document.body.dataset.key"]),
        ).toContain("Enter");
        await browse.ok(["hover", "--tab", tab, "--selector", "#hover"]);
        expect(
          await browse.ok(["eval", "--tab", tab, "document.body.dataset.hovered"]),
        ).toContain("yes");
        await browse.ok(["scroll", "--tab", tab, "bottom"]);
        expect(
          Number(
            (
              await browse.ok([
                "eval",
                "--tab",
                tab,
                "String(Math.round(scrollY))",
              ])
            ).replaceAll('"', "").trim(),
          ),
        ).toBeGreaterThan(100);
        await browse.ok(["wait_for", "--tab", tab, "--text", "Bottom"]);

        await browse.ok(["emulate", "--tab", tab, "--offline"]);
        expect(
          await browse.ok([
            "eval",
            "--tab",
            tab,
            "fetch('/data.json').then(r => r.text()).then(() => 'online').catch(() => 'offline')",
          ]),
        ).toContain('"offline"');
        await browse.ok(["emulate", "--tab", tab, "--offline", "false"]);
        expect(
          await browse.ok([
            "eval",
            "--tab",
            tab,
            "fetch('/data.json').then(r => r.text()).then(() => 'online').catch(() => 'offline')",
          ]),
        ).toContain('"online"');

        await browse.ok(["emulate", "--tab", tab, "--colorScheme", "dark"]);
        expect(
          await browse.ok([
            "eval",
            "--tab",
            tab,
            "String(matchMedia('(prefers-color-scheme: dark)').matches)",
          ]),
        ).toContain("true");
        await browse.ok(["emulate", "--tab", tab, "--reducedMotion", "reduce"]);
        expect(
          await browse.ok([
            "eval",
            "--tab",
            tab,
            "String(matchMedia('(prefers-reduced-motion: reduce)').matches)",
          ]),
        ).toContain("true");
        const geolocation = await browse.json([
          "emulate",
          "--tab",
          tab,
          "--geolocation",
          '{"latitude":48.1,"longitude":11.5}',
        ]);
        expect(geolocation.applied).toMatchObject({ geolocation: { latitude: 48.1 } });

        await browse.ok(["console", tab, "start"]);
        await browse.ok(["eval", "--tab", tab, "console.log('hello-console'); 'logged'"]);
        const consoleRead = await browse.json(["console", tab, "read"]);
        expect(JSON.stringify(consoleRead)).toContain("hello-console");
        await browse.ok(["console", tab, "stop"]);

        await browse.ok(["network", tab, "start"]);
        expect(
          await browse.ok([
            "eval",
            "--tab",
            tab,
            "document.cookie = 'a=1'; Promise.all([fetch('/data.json').then(r => r.text()), fetch('/upload', {method: 'POST', headers: {'Content-Type': 'application/x-www-form-urlencoded'}, body: 'hello=world'}).then(r => r.text()), new Promise(resolve => { const image = new Image(); image.onload = resolve; image.onerror = resolve; image.src = '/pixel.png'; })]).then(() => 'fetched')",
          ]),
        ).toContain("fetched");
        const capture = await browse.json(["network", tab, "stop"]);
        const exchanges = capture.exchanges as Array<Record<string, any>>;
        const exchange = (suffix: string): Record<string, any> => {
          const found = exchanges.find((entry) =>
            String(entry.request?.url ?? "").endsWith(suffix),
          );
          expect(found, `the network capture has ${suffix}`).toBeDefined();
          return found as Record<string, any>;
        };
        // https://w3c.github.io/webdriver-bidi/#command-network-getData — response and request bodies come back as text.
        expect(exchange("/data.json").response.body.text).toBe('{"ok":true}');
        expect(exchange("/upload").request.body.text).toBe("hello=world");
        // https://w3c.github.io/webdriver-bidi/#type-network-RequestData — the events name the headers and destination the network stack sends.
        expect(exchange("/pixel.png").request.resourceType).toBe("Image");
        const requestHeaders = exchange("/data.json").request.headers as Array<
          Record<string, string>
        >;
        const header = (name: string): string | undefined =>
          requestHeaders.find(
            (entry) => String(entry.name ?? "").toLowerCase() === name,
          )?.value;
        expect(header("user-agent")).toContain("tinybrowser");
        expect(header("accept")).toBeDefined();
        expect(header("cookie")).toStartWith("a=");

        const shots = join(home, "files");
        const viewport = await browse.json([
          "screenshot",
          "--tab",
          tab,
          "--output",
          join(shots, "viewport.png"),
        ]);
        expect(viewport.width).toBeGreaterThan(0);
        expect(viewport.height).toBeGreaterThan(0);
        const full = await browse.json([
          "screenshot",
          "--tab",
          tab,
          "--fullPage",
          "--output",
          join(shots, "full.png"),
        ]);
        expect(full.height).toBeGreaterThan(viewport.height);
        const element = await browse.json([
          "screenshot",
          "--tab",
          tab,
          "--selector",
          "#hover",
          "--output",
          join(shots, "element.png"),
        ]);
        expect(element.width).toBeGreaterThan(0);
        expect(element.height).toBeGreaterThan(0);
        for (const name of ["viewport.png", "full.png", "element.png"]) {
          expect(statSync(join(shots, name)).size).toBeGreaterThan(0);
        }

        const upload = await browse.json([
          "upload",
          "--tab",
          tab,
          "--selector",
          "#file",
          "--files",
          JSON.stringify({
            name: "note.txt",
            data: Buffer.from("hello upload").toString("base64"),
          }),
        ]);
        expect(upload.via).toBe("copy");
        expect(
          await browse.ok([
            "eval",
            "--tab",
            tab,
            "document.querySelector('#file').files[0].name",
          ]),
        ).toContain("note.txt");

        await browse.ok(["navigate", "--tab", tab, `${server.baseUrl}/two`]);
        expect(await browse.ok(["eval", "--tab", tab, "document.title"])).toContain(
          "Two",
        );
        await browse.ok(["navigate", "--tab", tab, "--action", "back"]);
        expect(await browse.ok(["eval", "--tab", tab, "document.title"])).toContain(
          "Browse BiDi live",
        );
        await browse.ok(["navigate", "--tab", tab, "--action", "forward"]);
        expect(await browse.ok(["eval", "--tab", tab, "document.title"])).toContain(
          "Two",
        );
        await browse.ok(["navigate", "--tab", tab, "--action", "reload"]);
        expect(await browse.ok(["eval", "--tab", tab, "document.title"])).toContain(
          "Two",
        );

        await browse.ok(["emulate", "--tab", tab, "--userAgent", "tinybrowser-live/1.0"]);
        await browse.ok(["navigate", "--tab", tab, "--action", "reload"]);
        expect(
          await browse.ok(["eval", "--tab", tab, "navigator.userAgent"]),
        ).toContain("tinybrowser-live/1.0");

        // https://html.spec.whatwg.org/multipage/document-lifecycle.html#navigate-ua-inline — a refused connection ends the navigation instead of leaving the tab loading.
        const refusedAt = performance.now();
        const refused = await browse.run([
          "navigate",
          "http://127.0.0.1:1/",
          "--tab",
          tab,
          "--timeout",
          "5000",
        ]);
        expect(refused.code).not.toBe(0);
        expect(refused.text).toContain("failed");
        expect(performance.now() - refusedAt).toBeLessThan(10_000);

        const before = await browse.json(["tabs"]);
        const mainWindow = (
          before.tabs as Array<{ tab: number; window?: number }>
        ).find((entry) => String(entry.tab) === tab)?.window;
        const extra = await browse.json(["tabs", "new", "--url", `${server.baseUrl}/two`]);
        expect(typeof extra.tab).toBe("number");
        expect(String(extra.tab)).not.toBe(tab);
        await browse.ok(["tabs", "close", "--tab", String(extra.tab)]);
        const windowed = await browse.json([
          "tabs",
          "new",
          "--newWindow",
          "--url",
          `${server.baseUrl}/two`,
        ]);
        expect(typeof windowed.tab).toBe("number");
        expect(windowed.window).not.toBe(mainWindow);
        await browse.ok(["tabs", "close", "--tab", String(windowed.tab)]);

        const recordingPath = join(shots, "recording.mkv");
        const started = await browse.json([
          "recording",
          tab,
          "start",
          "--path",
          recordingPath,
          "--frameRate",
          "30",
        ]);
        expect(started.recording).toBe(true);
        await new Promise((resolve) => setTimeout(resolve, 1_200));
        const stopped = await browse.json(["recording", tab, "stop"]);
        expect(stopped.frameCount).toBeGreaterThan(0);
        expect(stopped.bytes).toBeGreaterThan(0);
        expect(statSync(recordingPath).size).toBe(stopped.bytes);

        const closed = await browse.ok(["tabs", "close", "--tab", tab]);
        expect(closed).toContain(tab);
      } finally {
        relay?.kill();
        await stopRelay(port);
        relay?.kill();
        await driver?.close();
        browser?.dispose();
        await server.close();
      }
    },
    300_000,
  );
});
