import { afterAll, beforeAll, describe, expect, setDefaultTimeout, test } from "bun:test";
import { existsSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import type { BrowserTab, TinyBrowser } from "@tinybrowser/wasm";
import type { TinyBrowserPromise } from "@tinybrowser/wasm/promise";

import { executorFonts } from "../fonts.js";

setDefaultTimeout(30_000);

const WASM_DIST_DIR = fileURLToPath(
  new URL("../../../packages/wasm/dist/", import.meta.url),
);
const WASM_DIRECTORY = join(WASM_DIST_DIR, "wasm");
const HAS_WASM_DIST =
  existsSync(join(WASM_DIST_DIR, "index.js")) &&
  existsSync(join(WASM_DIRECTORY, "tinybrowser.js")) &&
  existsSync(join(WASM_DIRECTORY, "tinybrowser.core.wasm"));

const SCRIPT_SAMPLES = [
  ["latin", "\u00e9"],
  ["latin-ext", "\u0141"],
  ["greek", "\u0395\u03bb\u03bb\u03b7\u03bd\u03b9\u03ba\u03ac"],
  ["cyrillic", "\u041a\u0438\u0440\u0438\u043b\u043b\u0438\u0446\u0430"],
  ["vietnamese", "\u1ec7"],
  ["ipa", "\u0259\u0283\u0292"],
] as const;

const FONT_COUNT = 10;

async function createBrowser(withFonts: boolean): Promise<TinyBrowserPromise> {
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
  return createTinyBrowser({
    instantiate,
    module: { bytes },
    fetch: globalThis.fetch,
    ...(withFonts ? { fonts: executorFonts() } : {}),
  });
}

function settle(tab: BrowserTab): void {
  for (let attempt = 0; attempt < 200; attempt += 1) {
    if (tab.step().settled) return;
  }
}

async function inkPixels(tab: BrowserTab): Promise<number> {
  const frame = await tab.render(240, 80);
  let ink = 0;
  for (let offset = 0; offset < frame.rgba.length; offset += 4) {
    const red = frame.rgba[offset] ?? 255;
    const green = frame.rgba[offset + 1] ?? 255;
    const blue = frame.rgba[offset + 2] ?? 255;
    const alpha = frame.rgba[offset + 3] ?? 0;
    if (alpha > 0 && (red < 200 || green < 200 || blue < 200)) {
      ink += 1;
    }
  }
  return ink;
}

async function renderSample(
  browser: TinyBrowser,
  text: string,
): Promise<number> {
  const context = browser.createUserContext();
  const tab = context.createTab();
  await tab.setContent(
    '<!doctype html><html><body style="margin:0;background:#ffffff;color:#000000;font-size:48px">' +
      text +
      "</body></html>",
    "http://tinybrowser.invalid/",
  );
  try {
    settle(tab);
    return await inkPixels(tab);
  } finally {
    tab.dispose();
    context.dispose();
  }
}

test("bundles WOFF2 data for every required script", async () => {
  const fonts = executorFonts();
  expect(fonts).toHaveLength(FONT_COUNT);
  for (const font of fonts) {
    expect(Array.from(font.subarray(0, 4))).toEqual([0x77, 0x4f, 0x46, 0x32]);
    expect(font.byteLength).toBeGreaterThan(5_000);
  }
});

describe.if(HAS_WASM_DIST)("bundled font coverage", () => {
  let withFonts: TinyBrowserPromise;
  let withoutFonts: TinyBrowserPromise;

  beforeAll(async () => {
    [withFonts, withoutFonts] = await Promise.all([
      createBrowser(true),
      createBrowser(false),
    ]);
  });

  afterAll(async () => {
    await withFonts.close();
    await withoutFonts.close();
  });

  test("renders every required script and the fallback font does not", async () => {
    for (const [name, text] of SCRIPT_SAMPLES) {
      const rendered = await renderSample(withFonts, text);
      expect(rendered, name).toBeGreaterThan(0);
      const fallback = await renderSample(withoutFonts, text);
      expect(fallback, name).toBe(0);
    }
  });
});
