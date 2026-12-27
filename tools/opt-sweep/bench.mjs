import { readFileSync, writeFileSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { pathToFileURL } from "node:url";

import { CARDS } from "./cards.mjs";

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    font: { type: "string" },
    runs: { type: "string", default: "15" },
    warmup: { type: "string", default: "3" },
    out: { type: "string" },
  },
});

if (values.font === undefined || values.out === undefined || positionals.length === 0) {
  console.error("usage: node bench.mjs --font FONT.ttf --out result.json name=packages/wasm/dist [name=dist ...]");
  process.exit(2);
}

const font = new Uint8Array(readFileSync(values.font));
const runs = Number(values.runs);
const warmup = Number(values.warmup);

async function open(dist) {
  const at = (file) => pathToFileURL(join(resolve(dist), file)).href;
  const { createTinyBrowser } = await import(at("promise/index.js"));
  const { domWebSocket } = await import(at("web-socket.js"));
  const { instantiate } = await import(at("wasm/tinybrowser.js"));
  const names = [
    "tinybrowser.core.wasm",
    "tinybrowser.core2.wasm",
    "tinybrowser.core3.wasm",
  ];
  const modules = await Promise.all(
    names.map(async (name) => [
      name,
      new Uint8Array(await readFile(join(resolve(dist), "wasm", name))),
    ]),
  );
  const browser = await createTinyBrowser({
    instantiate,
    module: { bytes: Object.fromEntries(modules) },
    fetch: globalThis.fetch,
    webSocket: domWebSocket,
    files: {},
    fonts: [font],
  });
  const tab = browser.createUserContext().createTab();
  tab.setViewport(1200, 630);
  return tab;
}

async function render(tab, html) {
  const start = performance.now();
  await tab.setContent(html, "https://og.example/", { waitUntil: "load" });
  const mounted = performance.now();
  await tab.captureScreenshot({ width: 1200, height: 630 });
  return [mounted - start, performance.now() - mounted];
}

function median(list) {
  const sorted = [...list].sort((a, b) => a - b);
  return sorted[sorted.length >> 1];
}

const variants = [];
for (const spec of positionals) {
  const at = spec.indexOf("=");
  variants.push({ name: spec.slice(0, at), tab: await open(spec.slice(at + 1)) });
}

const result = Object.fromEntries(variants.map((v) => [v.name, {}]));
for (const [card, html] of Object.entries(CARDS)) {
  const samples = Object.fromEntries(variants.map((v) => [v.name, { mount: [], shot: [] }]));
  for (let i = 0; i < warmup; i++) for (const v of variants) await render(v.tab, html(i));
  for (let i = 0; i < runs; i++) {
    const order = i % 2 === 0 ? variants : [...variants].reverse();
    for (const v of order) {
      const [mount, shot] = await render(v.tab, html(100 + i));
      samples[v.name].mount.push(mount);
      samples[v.name].shot.push(shot);
    }
  }
  for (const v of variants) {
    result[v.name][card] = {
      mount: Number(median(samples[v.name].mount).toFixed(2)),
      shot: Number(median(samples[v.name].shot).toFixed(2)),
    };
  }
  console.log(card, variants.map((v) => `${v.name} ${result[v.name][card].mount}+${result[v.name][card].shot}`).join("  "));
}

writeFileSync(values.out, `${JSON.stringify(result, null, 2)}\n`);
process.exit(0);
