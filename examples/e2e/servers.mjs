import { readFileSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";

import { instantiate } from "@tinybrowser/wasm/instantiate";
import { serveCdp } from "@tinybrowser/wasm/node";
import { createTinyBrowser } from "@tinybrowser/wasm/promise";

export const APP_PORT = 5173;
export const CDP_PORT = 9222;

const INDEX_HTML = readFileSync(
  new URL("./app/index.html", import.meta.url),
  "utf8",
);
const APP_JS = readFileSync(new URL("./app/app.js", import.meta.url), "utf8");

const ROUTES = new Map([
  ["/", ["text/html; charset=utf-8", INDEX_HTML]],
  ["/index.html", ["text/html; charset=utf-8", INDEX_HTML]],
  ["/app.js", ["text/javascript; charset=utf-8", APP_JS]],
]);

export function startApp() {
  const server = createServer((request, response) => {
    const route = ROUTES.get(request.url ?? "");
    if (route === undefined) {
      response.writeHead(404).end("not found");
      return;
    }
    const [contentType, body] = route;
    response.writeHead(200, { "content-type": contentType });
    response.end(body);
  });
  return new Promise((resolve) => {
    server.listen(APP_PORT, () => {
      console.log(`todo app on http://localhost:${APP_PORT}/`);
      resolve({
        close: () =>
          new Promise((done) => {
            server.close(() => done());
            server.closeAllConnections();
          }),
      });
    });
  });
}

async function loadCoreModules() {
  const files = ["core.wasm", "core2.wasm", "core3.wasm"];
  const entries = await Promise.all(
    files.map(async (file) => {
      const url = new URL(import.meta.resolve(`@tinybrowser/wasm/${file}`));
      return [`tinybrowser.${file}`, new Uint8Array(await readFile(url))];
    }),
  );
  return Object.fromEntries(entries);
}

export async function startBrowser() {
  const browser = await createTinyBrowser({
    instantiate,
    module: { bytes: await loadCoreModules() },
    fetch: globalThis.fetch,
    wasi: {
      stdout: (text) => console.log("[tinybrowser]", text),
      stderr: (text) => console.error("[tinybrowser]", text),
    },
  });
  const cdp = await serveCdp(browser, { port: CDP_PORT });
  console.log(`tinybrowser CDP on ${cdp.url}`);
  return {
    close: async () => {
      await cdp.close();
      await browser.close();
    },
  };
}
