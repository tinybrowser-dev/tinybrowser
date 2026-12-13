import { describe, test, expect, beforeAll, afterAll } from "vitest";

import { readFile as readTextFile, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import type { IncomingMessage, Server, ServerResponse } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import type { StorageState } from "../dist/index.js";
import type { TinyBrowserPromise } from "../dist/promise/index.js";
import {
  createPlaywright,
  PlaywrightStrictModeError,
} from "../dist/playwright.js";
import type {
  PlaywrightBrowser,
  PlaywrightContext,
  PlaywrightPage,
} from "../dist/playwright.js";
import { launchLiveBrowser } from "./live-harness.js";

const WASM_DIRECTORY = fileURLToPath(new URL("../dist/wasm/", import.meta.url));
const PNG_SIGNATURE = [137, 80, 78, 71, 13, 10, 26, 10];

interface LiveWindow extends Window {
  __order: string[];
  __events: string[];
  __shadowClicked: boolean;
  __lateClicked: boolean;
  __dblTrusted: boolean;
}

const FEATURES_HTML = `<!doctype html>
<html>
<head><title>Features</title></head>
<body>
<label for="name">Name</label>
<input id="name" type="text">
<input id="agree" type="checkbox">
<select id="choice">
  <option value="a">Alpha</option>
  <option value="b">Beta</option>
</select>
<button id="shift" type="button">Shift</button>
<button id="boom" type="button">Boom</button>
<button id="confirm" type="button">Confirm</button>
<button id="open" type="button">Open</button>
<iframe id="frame" src="/frame" style="width:200px;height:100px"></iframe>
<input id="file" type="file">
<div id="tall" style="height:1600px">tall</div>
<script>
  document.getElementById("shift").addEventListener("click", (event) => {
    window.__shift = event.shiftKey;
  });
  document.getElementById("boom").addEventListener("click", () => {
    setTimeout(() => { throw new Error("boom"); }, 0);
  });
  document.getElementById("confirm").addEventListener("click", () => {
    document.title = confirm("sure") ? "yes" : "no";
  });
  document.getElementById("open").addEventListener("click", () => {
    window.open("/popup", "_blank");
  });
  document.body.addEventListener("pointerdown", (event) => {
    if (event.pointerType === "touch") window.__touch = true;
  });
  console.log("feature-console", 7);
</script>
</body>
</html>`;

interface LiveServer {
  server: Server;
  baseUrl: string;
  close: () => Promise<void>;
}

const FORM_PATH = "/form";
const NEXT_PATH = "/next";
const API_PATH = "/api";
const CHECK_PATH = "/check";
const MISSING_PATH = "/missing";
const FEATURES_PATH = "/features";
const FRAME_PATH = "/frame";
const POPUP_PATH = "/popup";
const HEADERS_PATH = "/headers";

const FORM_HTML = `<!doctype html>
<html>
<head><title>Demo Page</title></head>
<body>
<form id="demo-form">
<h2>Demo Form</h2>
<img alt="Logo">
<span title="Help tip">tip</span>
<label for="email">Email</label>
<input id="email" type="text" placeholder="you@example.com" value="prefilled">
<div data-testid="status">ready</div>
<button id="submit" type="button">Submit Form</button>
<a id="next-link" href="/next">Next Page</a>
<div id="items">
  <div class="item">Item A</div>
  <div class="item">Item B</div>
  <div class="item">Item C</div>
</div>
<div id="trio">
  <button type="button">Dup</button>
  <button type="button">Dup</button>
  <button type="button">Dup</button>
</div>
<div id="shadow-host"></div>
<input id="agree" type="checkbox">
<select id="choice">
  <option value="a">Alpha</option>
  <option value="b">Beta</option>
  <option value="c">Gamma</option>
</select>
<input id="keys" type="text">
<input id="after-tab" type="text">
<button id="dbl-target" type="button">Double</button>
<div id="dbl-out"></div>
<div id="click-result"></div>
<div id="late-slot"></div>
<div id="box" style="width:120px;height:40px;background:#3366cc"></div>
</form>
<script>
  window.__order = window.__order || [];
  window.__order.push("inline");
  window.__events = [];
  const email = document.getElementById("email");
  email.addEventListener("input", () => window.__events.push("email:input:" + email.value));
  email.addEventListener("change", () => window.__events.push("email:change:" + email.value));
  document.getElementById("submit").addEventListener("click", () => {
    document.getElementById("click-result").textContent = "clicked";
  });
  const choice = document.getElementById("choice");
  choice.addEventListener("change", () => window.__events.push("select:change:" + choice.value));
  const dbl = document.getElementById("dbl-target");
  dbl.addEventListener("dblclick", (event) => {
    window.__dblTrusted = event.isTrusted;
    document.getElementById("dbl-out").textContent = "dbl";
  });
  const host = document.getElementById("shadow-host");
  const root = host.attachShadow({ mode: "open" });
  const shadowButton = document.createElement("button");
  shadowButton.textContent = "Shadow Action";
  shadowButton.style.display = "block";
  shadowButton.style.width = "140px";
  shadowButton.style.height = "32px";
  shadowButton.addEventListener("click", () => {
    window.__shadowClicked = true;
  });
  root.appendChild(shadowButton);
  setTimeout(() => {
    const late = document.createElement("button");
    late.textContent = "Late Button";
    late.type = "button";
    late.style.display = "block";
    late.style.width = "120px";
    late.style.height = "32px";
    late.addEventListener("click", () => {
      window.__lateClicked = true;
    });
    document.getElementById("late-slot").appendChild(late);
  }, 40);
</script>
</body>
</html>`;

let live: LiveServer;
let engine: TinyBrowserPromise | undefined;
let browser: PlaywrightBrowser | undefined;

async function startLiveServer(): Promise<LiveServer> {
  const server = createServer((request: IncomingMessage, response: ServerResponse) => {
    const url = request.url ?? "/";
    if (url === FORM_PATH) {
      response.writeHead(200, {
        "content-type": "text/html; charset=utf-8",
        "x-tb-test": "ok",
        "set-cookie": "session=abc; Path=/; SameSite=Lax",
      });
      response.end(FORM_HTML);
      return;
    }
    if (url === NEXT_PATH) {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(
        '<!doctype html><html><head><title>Next Page</title></head><body><p id="mark">next page</p></body></html>',
      );
      return;
    }
    if (url === API_PATH) {
      response.writeHead(200, { "content-type": "application/json" });
      response.end(JSON.stringify({ ok: true, count: 7 }));
      return;
    }
    if (url === FEATURES_PATH) {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(FEATURES_HTML);
      return;
    }
    if (url === FRAME_PATH) {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(
        '<!doctype html><html><head><title>Frame Title</title></head><body><p id="ft">frame text</p></body></html>',
      );
      return;
    }
    if (url === POPUP_PATH) {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end('<!doctype html><html><body><p id="pt">popup</p></body></html>');
      return;
    }
    if (url === HEADERS_PATH) {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(
        `<!doctype html><html><body><p id="h">${request.headers["x-probe"] ?? "none"}</p></body></html>`,
      );
      return;
    }
    if (url === CHECK_PATH) {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(
        `<!doctype html><html><body><div id="cookies">${request.headers.cookie ?? ""}</div></body></html>`,
      );
      return;
    }
    response.writeHead(404, { "content-type": "text/plain" });
    response.end("not found");
  });
  await new Promise<void>((resolve) => { server.listen(0, "127.0.0.1", resolve); });
  const address = server.address();
  if (address === null || typeof address === "string") {
    throw new Error("live server did not bind a TCP port");
  }
  return {
    server,
    baseUrl: `http://127.0.0.1:${address.port}`,
    close: async () => {
      server.closeAllConnections();
      await new Promise<void>((resolve) => { server.close(() => resolve()); });
    },
  };
}

function requireBrowser(): PlaywrightBrowser {
  if (browser === undefined) throw new Error("playwright browser is not running");
  return browser;
}

async function withPage(
  run: (page: PlaywrightPage, context: PlaywrightContext) => Promise<void>,
): Promise<void> {
  const context = await requireBrowser().newContext();
  const page = await context.newPage();
  try {
    await run(page, context);
  } finally {
    await context.close();
  }
}

async function readPng(bytes: Uint8Array): Promise<{ width: number; height: number }> {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const signature = Array.from(bytes.slice(0, 8));
  expect(signature).toEqual(PNG_SIGNATURE);
  const trailer = String.fromCharCode(...bytes.slice(bytes.byteLength - 8));
  expect(trailer).toContain("IEND");
  return { width: view.getUint32(16), height: view.getUint32(20) };
}

beforeAll(async () => {
  live = await startLiveServer();
  engine = await launchLiveBrowser(WASM_DIRECTORY);
  browser = createPlaywright(engine, {
    defaultTimeoutMs: 10_000,
    defaultNavigationTimeoutMs: 15_000,
    readFile: async (path) => await readTextFile(path, "utf8"),
  });
});

afterAll(async () => {
  if (browser !== undefined) await browser.close();
  else await engine?.close();
  if (live !== undefined) await live.close();
});

describe("live Wasm Playwright", () => {
  test(
    "goto returns a real response, a 404, and null for about:blank",
    async () => {
      await withPage(async (page) => {
        const response = await page.goto(`${live.baseUrl}${FORM_PATH}`);
        if (response === null) throw new Error("expected a response");
        expect(response.status()).toBe(200);
        expect(response.ok()).toBe(true);
        expect(response.url()).toBe(`${live.baseUrl}${FORM_PATH}`);
        expect(response.headerValue("x-tb-test")).toBe("ok");

        const missing = await page.goto(`${live.baseUrl}${MISSING_PATH}`);
        if (missing === null) throw new Error("expected a response");
        expect(missing.status()).toBe(404);
        expect(missing.ok()).toBe(false);

        expect(await page.goto("about:blank")).toBeNull();
        expect(page.url()).toBe("about:blank");
      });
    },
    30_000,
  );

  test(
    "the viewport survives navigation",
    async () => {
      await withPage(async (page) => {
        await page.setViewportSize({ width: 1024, height: 640 });
        await page.goto(`${live.baseUrl}${FORM_PATH}`);
        const size = await page.evaluate(() => ({
          w: window.innerWidth,
          h: window.innerHeight,
        }));
        expect(size).toEqual({ w: 1024, h: 640 });
      });
    },
    30_000,
  );

  test(
    "context and page init scripts run before inline scripts",
    async () => {
      await withPage(async (page, context) => {
        await context.addInitScript(() => {
          const state = (window as unknown as LiveWindow).__order;
          (window as unknown as LiveWindow).__order = state ?? [];
          (window as unknown as LiveWindow).__order.push("ctx");
        });
        await page.addInitScript(() => {
          const state = (window as unknown as LiveWindow).__order;
          (window as unknown as LiveWindow).__order = state ?? [];
          (window as unknown as LiveWindow).__order.push("page");
        });
        await page.goto(`${live.baseUrl}${FORM_PATH}`);
        const order = await page.evaluate(
          () => (window as unknown as LiveWindow).__order,
        );
        expect(order).toEqual(["ctx", "page", "inline"]);
      });
    },
    30_000,
  );

  test(
    "locators select by role, label, placeholder, test id, alt text, title, and text",
    async () => {
      await withPage(async (page) => {
        await page.goto(`${live.baseUrl}${FORM_PATH}`);

        expect(
          await page
            .getByRole("heading", { name: "Demo Form", level: 2 })
            .textContent(),
        ).toBe("Demo Form");
        expect(await page.getByLabel("Email").inputValue()).toBe("prefilled");
        expect(await page.getByPlaceholder("you@example.com").inputValue()).toBe(
          "prefilled",
        );
        expect(await page.getByTestId("status").textContent()).toBe("ready");
        expect(await page.getByAltText("Logo").count()).toBe(1);
        expect(await page.getByTitle("Help tip").count()).toBe(1);
        expect(await page.getByText("Submit Form").textContent()).toBe(
          "Submit Form",
        );
      });
    },
    30_000,
  );

  test(
    "locator chaining, text selectors, filtering, first, last, and nth work",
    async () => {
      await withPage(async (page) => {
        await page.goto(`${live.baseUrl}${FORM_PATH}`);

        expect(await page.locator("form >> button").count()).toBeGreaterThan(0);
        expect(await page.locator("form >> button").first().textContent()).toBe(
          "Submit Form",
        );
        expect(await page.locator("text=Submit Form").textContent()).toBe(
          "Submit Form",
        );
        expect(
          await page.locator(".item").filter({ hasText: "Item B" }).textContent(),
        ).toBe("Item B");
        expect(await page.locator(".item").first().textContent()).toBe("Item A");
        expect(await page.locator(".item").last().textContent()).toBe("Item C");
        expect(await page.locator(".item").nth(1).textContent()).toBe("Item B");
      });
    },
    30_000,
  );

  test(
    "open shadow roots are searched and clicked",
    async () => {
      await withPage(async (page) => {
        await page.goto(`${live.baseUrl}${FORM_PATH}`);
        const button = page.getByRole("button", { name: "Shadow Action" });
        expect(await button.count()).toBe(1);
        await button.click();
        expect(
          await page.evaluate(
            () => (window as unknown as LiveWindow).__shadowClicked,
          ),
        ).toBe(true);
      });
    },
    30_000,
  );

  test(
    "strict mode rejects multiple matches with the match count",
    async () => {
      await withPage(async (page) => {
        await page.goto(`${live.baseUrl}${FORM_PATH}`);
        const locator = page.getByRole("button", { name: "Dup" });
        expect(await locator.count()).toBe(3);
        let error: unknown;
        try {
          await locator.click();
        } catch (error_) {
          error = error_;
        }
        expect(error).toBeInstanceOf(PlaywrightStrictModeError);
        expect((error as PlaywrightStrictModeError).count).toBe(3);
      });
    },
    30_000,
  );

  test(
    "fill and clear replace the value and fire input plus change",
    async () => {
      await withPage(async (page) => {
        await page.goto(`${live.baseUrl}${FORM_PATH}`);
        const input = page.locator("#email");
        await input.fill("replaced@example.com");
        expect(await input.inputValue()).toBe("replaced@example.com");
        const events = await page.evaluate(
          () => (window as unknown as LiveWindow).__events,
        );
        expect(events).toContain("email:input:replaced@example.com");
        expect(events).toContain("email:change:replaced@example.com");
        await input.clear();
        expect(await input.inputValue()).toBe("");
      });
    },
    30_000,
  );

  test(
    "check and uncheck toggle a real checkbox",
    async () => {
      await withPage(async (page) => {
        await page.goto(`${live.baseUrl}${FORM_PATH}`);
        const checkbox = page.locator("#agree");
        await checkbox.check();
        expect(await checkbox.isChecked()).toBe(true);
        await checkbox.uncheck();
        expect(await checkbox.isChecked()).toBe(false);
      });
    },
    30_000,
  );

  test(
    "selectOption accepts a value and a label and fires change",
    async () => {
      await withPage(async (page) => {
        await page.goto(`${live.baseUrl}${FORM_PATH}`);
        const select = page.locator("#choice");
        expect(await select.selectOption("b")).toEqual(["b"]);
        expect(await select.inputValue()).toBe("b");
        expect(await select.selectOption({ label: "Gamma" })).toEqual(["c"]);
        expect(await select.inputValue()).toBe("c");
        const events = await page.evaluate(
          () => (window as unknown as LiveWindow).__events,
        );
        expect(events).toContain("select:change:b");
        expect(events).toContain("select:change:c");
      });
    },
    30_000,
  );

  test(
    "click runs handlers and a link click navigates",
    async () => {
      await withPage(async (page) => {
        await page.goto(`${live.baseUrl}${FORM_PATH}`);
        await page.getByRole("button", { name: "Submit Form" }).click();
        expect(await page.locator("#click-result").textContent()).toBe(
          "clicked",
        );
        await page.locator("#next-link").click();
        expect(page.url()).toBe(`${live.baseUrl}${NEXT_PATH}`);
        expect(await page.locator("#mark").textContent()).toBe("next page");
      });
    },
    30_000,
  );

  test(
    "dblclick dispatches a trusted double click",
    async () => {
      await withPage(async (page) => {
        await page.goto(`${live.baseUrl}${FORM_PATH}`);
        await page.locator("#dbl-target").dblclick();
        expect(await page.locator("#dbl-out").textContent()).toBe("dbl");
        expect(
          await page.evaluate(
            () => (window as unknown as LiveWindow).__dblTrusted,
          ),
        ).toBe(true);
      });
    },
    30_000,
  );

  test(
    "press moves focus and pressSequentially types into the input",
    async () => {
      await withPage(async (page) => {
        await page.goto(`${live.baseUrl}${FORM_PATH}`);
        await page.locator("#keys").press("Tab");
        expect(
          await page.evaluate(() => document.activeElement?.id ?? ""),
        ).toBe("after-tab");
        await page.locator("#keys").pressSequentially("abc");
        expect(await page.locator("#keys").inputValue()).toBe("abc");
      });
    },
    30_000,
  );

  test(
    "auto-waiting finds a button inserted after a timer",
    async () => {
      await withPage(async (page) => {
        await page.goto(`${live.baseUrl}${FORM_PATH}`);
        await page.getByRole("button", { name: "Late Button" }).click();
        expect(
          await page.evaluate(
            () => (window as unknown as LiveWindow).__lateClicked,
          ),
        ).toBe(true);
      });
    },
    30_000,
  );

  test(
    "evaluate runs sync and async functions with arguments",
    async () => {
      await withPage(async (page) => {
        await page.goto(`${live.baseUrl}${FORM_PATH}`);
        expect(await page.evaluate((n: number) => n * 2, 21)).toBe(42);
        expect(await page.evaluate(() => undefined)).toBeUndefined();
        expect(
          await page.evaluate(
            async (url: string) => (await fetch(url)).json(),
            `${live.baseUrl}${API_PATH}`,
          ),
        ).toEqual({ ok: true, count: 7 });
      });
    },
    30_000,
  );

  test(
    "page and locator screenshots are real cropped PNGs",
    async () => {
      await withPage(async (page) => {
        await page.setViewportSize({ width: 640, height: 480 });
        await page.goto(`${live.baseUrl}${FORM_PATH}`);
        const full = await page.screenshot();
        expect(full).toBeInstanceOf(Uint8Array);
        const fullSize = await readPng(full);
        expect(fullSize).toEqual({ width: 640, height: 480 });
        const cropped = await page.locator("#box").screenshot();
        const croppedSize = await readPng(cropped);
        expect(croppedSize.width).toBeLessThan(fullSize.width);
        expect(croppedSize.height).toBeLessThan(fullSize.height);
        expect(croppedSize.width).toBeGreaterThanOrEqual(100);
        expect(croppedSize.height).toBeGreaterThanOrEqual(30);
      });
    },
    30_000,
  );

  test(
    "goBack, goForward, and reload return real responses",
    async () => {
      await withPage(async (page) => {
        await page.goto(`${live.baseUrl}${FORM_PATH}`);
        await page.locator("#next-link").click();
        expect(page.url()).toBe(`${live.baseUrl}${NEXT_PATH}`);

        const back = await page.goBack();
        if (back === null) throw new Error("expected a back response");
        expect(back.status()).toBe(200);
        expect(back.url()).toBe(`${live.baseUrl}${FORM_PATH}`);
        expect(page.url()).toBe(`${live.baseUrl}${FORM_PATH}`);

        const forward = await page.goForward();
        if (forward === null) throw new Error("expected a forward response");
        expect(forward.status()).toBe(200);
        expect(forward.url()).toBe(`${live.baseUrl}${NEXT_PATH}`);
        expect(page.url()).toBe(`${live.baseUrl}${NEXT_PATH}`);

        const reload = await page.reload();
        if (reload === null) throw new Error("expected a reload response");
        expect(reload.status()).toBe(200);
        expect(reload.url()).toBe(`${live.baseUrl}${NEXT_PATH}`);
        expect(page.url()).toBe(`${live.baseUrl}${NEXT_PATH}`);
      });
    },
    30_000,
  );

  test(
    "storageState carries cookies and localStorage into a new context",
    async () => {
      await withPage(async (page, context) => {
        await page.goto(`${live.baseUrl}${FORM_PATH}`);
        await page.evaluate(() => localStorage.setItem("seed", "stored"));
        const state: StorageState = await context.storageState();
        expect(
          state.cookies.some(
            (cookie) => cookie.name === "session" && cookie.value === "abc",
          ),
        ).toBe(true);
        const origin = state.origins.find(
          (candidate) => candidate.origin === live.baseUrl,
        );
        expect(origin).toBeDefined();
        expect(origin?.localStorage).toContainEqual({
          name: "seed",
          value: "stored",
        });

        const restored = await requireBrowser().newContext({
          storageState: state,
        });
        const restoredPage = await restored.newPage();
        try {
          await restoredPage.goto(`${live.baseUrl}${FORM_PATH}`);
          expect(
            await restoredPage.evaluate(() => localStorage.getItem("seed")),
          ).toBe("stored");
          await restoredPage.goto(`${live.baseUrl}${CHECK_PATH}`);
          const cookies = await restoredPage.evaluate(
            () => document.getElementById("cookies")?.textContent ?? "",
          );
          expect(cookies).toContain("session=abc");
        } finally {
          await restored.close();
        }
      });
    },
    30_000,
  );

  test(
    "events report console, pageerror, load, domcontentloaded and dialog",
    async () => {
      await withPage(async (page) => {
        const messages: string[] = [];
        const errors: string[] = [];
        let loads = 0;
        let domContentLoaded = 0;
        page.on("console", (message) => messages.push(message.text()));
        page.on("pageerror", (error) => errors.push(error.message));
        page.on("load", () => {
          loads += 1;
        });
        page.on("domcontentloaded", () => {
          domContentLoaded += 1;
        });
        await page.goto(`${live.baseUrl}${FEATURES_PATH}`);
        await page.waitForTimeout(100);
        expect(
          messages.some((message) => message.includes("feature-console")),
        ).toBe(true);
        expect(loads).toBeGreaterThan(0);
        expect(domContentLoaded).toBeGreaterThan(0);

        await page.locator("#boom").click();
        await page.waitForTimeout(100);
        expect(errors.some((message) => message.includes("boom"))).toBe(true);

        const dialogs: Array<[string, string]> = [];
        page.on("dialog", (dialog) => {
          dialogs.push([dialog.type(), dialog.message()]);
          void dialog.accept();
        });
        await page.locator("#confirm").click();
        await page.waitForTimeout(50);
        expect(dialogs).toEqual([["confirm", "sure"]]);
        expect(await page.title()).toBe("yes");
      });
    },
    30_000,
  );

  test(
    "popups are pages on the context with an opener and a close event",
    async () => {
      await withPage(async (page, context) => {
        await page.goto(`${live.baseUrl}${FEATURES_PATH}`);
        const popupPromise = page.waitForEvent("popup");
        await page.locator("#open").click();
        const popup = await popupPromise;
        expect(popup.opener()).toBe(page);
        expect(context.pages()).toContain(popup);
        await page.waitForTimeout(200);
        await popup.waitForLoadState("load");
        expect(popup.url()).toBe(`${live.baseUrl}${POPUP_PATH}`);
        const closed = new Promise<void>((resolve) => {
          popup.on("close", () => resolve());
        });
        await popup.close();
        await closed;
        expect(context.pages()).not.toContain(popup);
      });
    },
    30_000,
  );

  test(
    "frames expose url, parent, children, title, evaluate and content",
    async () => {
      await withPage(async (page) => {
        const attached = page.waitForEvent("frameattached");
        await page.goto(`${live.baseUrl}${FEATURES_PATH}`);
        expect(await attached).toBeDefined();
        const main = page.mainFrame();
        const child = page.frame({ url: `${live.baseUrl}${FRAME_PATH}` });
        if (child === null) throw new Error("expected a child frame");
        expect(page.frames().length).toBe(2);
        expect(main.childFrames()).toContain(child);
        expect(child.parentFrame()).toBe(main);
        expect(await child.title()).toBe("Frame Title");
        expect(
          await child.evaluate(
            () => document.getElementById("ft")?.textContent ?? "",
          ),
        ).toBe("frame text");
        expect(await child.content()).toContain("frame text");
      });
    },
    30_000,
  );

  test(
    "exposeBinding and exposeFunction bridge page calls",
    async () => {
      await withPage(async (page) => {
        await page.goto(`${live.baseUrl}${FEATURES_PATH}`);
        await page.exposeFunction("add", (left, right) => {
          return Number(left) + Number(right);
        });
        await page.exposeBinding("triple", (_source, value) => {
          return Number(value) * 3;
        });
        expect(
          await page.evaluate(
            () => (window as unknown as { add: (a: number, b: number) => Promise<number> }).add(2, 3),
          ),
        ).toBe(5);
        expect(
          await page.evaluate(
            () => (window as unknown as { triple: (value: number) => Promise<number> }).triple(4),
          ),
        ).toBe(12);
      });
    },
    30_000,
  );

  test(
    "extra HTTP headers reach the server from the context and the page",
    async () => {
      await withPage(async (page, context) => {
        await context.setExtraHTTPHeaders({ "x-probe": "context" });
        const second = await context.newPage();
        try {
          await second.goto(`${live.baseUrl}${HEADERS_PATH}`);
          expect(await second.locator("#h").textContent()).toBe("context");
        } finally {
          await second.close();
        }
        await page.setExtraHTTPHeaders({ "x-probe": "page" });
        await page.goto(`${live.baseUrl}${HEADERS_PATH}`);
        expect(await page.locator("#h").textContent()).toBe("page");
      });
    },
    30_000,
  );

  test(
    "setInputFiles uploads and clears through page and locator",
    async () => {
      await withPage(async (page) => {
        await page.goto(`${live.baseUrl}${FEATURES_PATH}`);
        const payload = {
          name: "probe.txt",
          mimeType: "text/plain",
          buffer: new TextEncoder().encode("probe"),
        };
        await page.setInputFiles("#file", payload);
        expect(
          await page.evaluate(
            () =>
              (document.getElementById("file") as HTMLInputElement | null)
                ?.files?.length ?? 0,
          ),
        ).toBe(1);
        await page.locator("#file").setInputFiles([]);
        expect(
          await page.evaluate(
            () =>
              (document.getElementById("file") as HTMLInputElement | null)
                ?.files?.length ?? 0,
          ),
        ).toBe(0);
      });
    },
    30_000,
  );

  test(
    "modifiers and the touchscreen dispatch trusted input",
    async () => {
      await withPage(async (page) => {
        await page.goto(`${live.baseUrl}${FEATURES_PATH}`);
        await page
          .getByRole("button", { name: "Shift" })
          .click({ modifiers: ["Shift"] });
        expect(
          await page.evaluate(
            () => (window as unknown as { __shift?: boolean }).__shift,
          ),
        ).toBe(true);
        await page.touchscreen.tap(10, 10);
        expect(
          await page.evaluate(
            () => (window as unknown as { __touch?: boolean }).__touch,
          ),
        ).toBe(true);
      });
    },
    30_000,
  );

  test(
    "ariaSnapshot describes the page and a locator",
    async () => {
      await withPage(async (page) => {
        await page.goto(`${live.baseUrl}${FEATURES_PATH}`);
        expect(await page.ariaSnapshot()).toContain('- button "Shift"');
        expect(
          await page.getByRole("button", { name: "Shift" }).ariaSnapshot(),
        ).toBe('- button "Shift"');
      });
    },
    30_000,
  );

  test(
    "screenshots support jpeg, full page and clip",
    async () => {
      await withPage(async (page) => {
        await page.setViewportSize({ width: 640, height: 480 });
        await page.goto(`${live.baseUrl}${FEATURES_PATH}`);
        const jpeg = await page.screenshot({ type: "jpeg", quality: 50 });
        expect(Array.from(jpeg.slice(0, 2))).toEqual([0xff, 0xd8]);
        const full = await page.screenshot({ fullPage: true });
        expect((await readPng(full)).height).toBeGreaterThan(480);
        const clip = await page.screenshot({
          clip: { x: 0, y: 0, width: 40, height: 50 },
        });
        expect(await readPng(clip)).toEqual({ width: 40, height: 50 });
      });
    },
    30_000,
  );

  test(
    "role locators fill, check, select and screenshot through engine handles",
    async () => {
      await withPage(async (page) => {
        await page.goto(`${live.baseUrl}${FEATURES_PATH}`);
        await page.getByRole("textbox", { name: "Name" }).fill("Ada");
        expect(await page.locator("#name").inputValue()).toBe("Ada");
        await page.getByRole("checkbox").check();
        expect(await page.locator("#agree").isChecked()).toBe(true);
        expect(await page.getByRole("combobox").selectOption("b")).toEqual([
          "b",
        ]);
        expect(await page.locator("#choice").inputValue()).toBe("b");
        const shot = await page
          .getByRole("button", { name: "Shift" })
          .screenshot();
        expect(shot).toBeInstanceOf(Uint8Array);
      });
    },
    30_000,
  );

  test(
    "addInitScript accepts content, a path and a disposable",
    async () => {
      await withPage(async (page) => {
        await page.addInitScript({ content: "window.__content = 1" });
        const disposable = await page.addInitScript(() => {
          (window as unknown as { __disposed?: number }).__disposed = 1;
        });
        await disposable.dispose();
        const path = join(tmpdir(), `tb-init-${Date.now()}.js`);
        await writeFile(path, "window.__fromPath = 1");
        try {
          await page.addInitScript({ path });
          await page.goto(`${live.baseUrl}${FEATURES_PATH}`);
          const values = await page.evaluate(() => {
            const target = window as unknown as {
              __content?: number;
              __disposed?: number;
              __fromPath?: number;
            };
            return [target.__content, target.__fromPath, target.__disposed];
          });
          expect(values as unknown[]).toEqual([1, 1, null]);
        } finally {
          await rm(path);
        }
      });
    },
    30_000,
  );
});
