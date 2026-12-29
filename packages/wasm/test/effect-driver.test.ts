import { describe, test, expect } from "vitest";

import * as Duration from "effect/Duration";
import * as Effect from "effect/Effect";
import * as Fiber from "effect/Fiber";
import * as Stream from "effect/Stream";

import {
  BrowserDisposedError,
  DomNodeError,
  ExtensionInstallError,
  TinyBrowserError,
} from "../src/index";
import type {
  BrowserExtension,
  BrowserTab,
  FrameEvent,
  RenderedDelta,
  UserContext,
} from "../src/index";
import {
  createBrowser,
  hangingNetwork,
  runWithEffectBrowser,
} from "./browser-harness";

describe("Effect-native TinyBrowser", () => {
  test("auto-disposes contexts, tabs, and extensions when their scopes close", async () => {
    let capturedContext: UserContext | undefined;
    let capturedTab: BrowserTab | undefined;
    let capturedExtension: BrowserExtension | undefined;

    await runWithEffectBrowser({}, (browser) =>
      Effect.gen(function* () {
        yield* Effect.scoped(
          Effect.gen(function* () {
            const context = yield* browser.createUserContext();
            const tab = yield* context.createTab;
            const extension = yield* browser.installExtension(
              {
                type: "files",
                files: { "manifest.json": new Uint8Array([1]) },
                rootPathForId: "/tmp/ext",
              },
              { grant: "declared" },
            );
            capturedContext = context;
            capturedTab = tab;
            capturedExtension = extension;
            expect(yield* context.isDisposed).toBe(false);
            expect(yield* tab.isDisposed).toBe(false);
            expect(yield* extension.isUninstalled).toBe(false);
          }),
        );

        expect(yield* capturedTab!.isDisposed).toBe(true);
        expect(yield* capturedContext!.isDisposed).toBe(true);
        expect(yield* capturedExtension!.isUninstalled).toBe(true);
        expect(yield* browser.getExtensions).toEqual([]);

        const tabError = yield* Effect.flip(capturedTab!.url);
        expect(tabError).toBeInstanceOf(BrowserDisposedError);
        const contextError = yield* Effect.flip(capturedContext!.userAgent);
        expect(contextError).toBeInstanceOf(BrowserDisposedError);
      }),
    );
  });

  test("surfaces typed errors in the Effect error channel", async () => {
    await runWithEffectBrowser(
      {
        extensionInstallError: {
          tag: "invalid-package",
          val: "corrupt archive",
        },
      },
      (browser, module) =>
        Effect.gen(function* () {
          const context = yield* browser.createUserContext();
          const tab = yield* context.createTab;

          module.state.domError = { tag: "stale" };
          const domError = yield* Effect.flip(
            tab.nodeBox({ frame: 0n, node: 1n, documentGeneration: 1n }),
          );
          expect(domError).toBeInstanceOf(DomNodeError);
          expect(domError._tag).toBe("DomNodeError");

          const installError = yield* Effect.flip(
            browser.installExtension(
              { type: "archive", bytes: new Uint8Array([1, 2]) },
              { grant: "declared" },
            ),
          );
          expect(installError).toBeInstanceOf(ExtensionInstallError);
          expect(installError._tag).toBe("ExtensionInstallError");

          const invalidError = yield* Effect.flip(tab.render(0, 100));
          expect(invalidError).toBeInstanceOf(TinyBrowserError);
          expect(invalidError._tag).toBe("TinyBrowserError");
        }),
    );
  });

  test("interrupts navigate cleanly when the fiber is interrupted", async () => {
    let fetchAborted = false;
    await runWithEffectBrowser(
      { network: true, neverLoad: true, stepDelay: 5n },
      (browser) =>
        Effect.gen(function* () {
          const context = yield* browser.createUserContext();
          const tab = yield* context.createTab;
          const fiber = yield* Effect.forkChild(
            tab.navigate("https://example.com/", { timeout: "10 seconds" }),
          );
          yield* Effect.sleep("20 millis");
          yield* Fiber.interrupt(fiber);
          expect(fetchAborted).toBe(false);
          expect(browser.bridge.inFlightFor(tab.owner)).toBe(1);
        }),
      {
        network: hangingNetwork(() => {
          fetchAborted = true;
        }),
      },
    );
    expect(fetchAborted).toBe(true);
  });

  test("broadcasts tab events to multiple Effect Stream subscribers", async () => {
    await runWithEffectBrowser({ gotoFragment: true }, (browser) =>
      Effect.gen(function* () {
        const context = yield* browser.createUserContext();
        const tab = yield* context.createTab;

        const firstStream = yield* tab.subscribeEvents;
        const secondStream = yield* tab.subscribeEvents;
        const first = yield* Effect.forkChild(
          firstStream.pipe(Stream.take(1), Stream.runCollect),
        );
        const second = yield* Effect.forkChild(
          secondStream.pipe(Stream.take(1), Stream.runCollect),
        );

        const result = yield* tab.navigate("https://example.com/#section");
        expect(result.ok).toBe(true);

        const [firstEvents, secondEvents] = yield* Effect.all([
          Fiber.join(first),
          Fiber.join(second),
        ]);
        expect(firstEvents.map((entry: FrameEvent) => entry.event.tag)).toEqual([
          "history-updated",
        ]);
        expect(secondEvents.map((entry: FrameEvent) => entry.event.tag)).toEqual(
          ["history-updated"],
        );
      }),
    );
  });

  test("pulls raw pixel deltas on demand via Stream and skips empty frames when configured", async () => {
    await runWithEffectBrowser({}, (browser, module) =>
      Effect.gen(function* () {
        const context = yield* browser.createUserContext();
        const tab = yield* context.createTab;

        let calls = 0;
        const originalRenderDelta = tab.raw.renderDelta.bind(tab.raw);
        tab.raw.renderDelta = (width, height): RenderedDelta => {
          calls += 1;
          if (calls === 2) {
            return {
              width,
              height,
              fullFrame: false,
              scrollDx: 0,
              scrollDy: 0,
              patches: [],
            };
          }
          return originalRenderDelta(width, height);
        };

        const rawPulls = yield* tab
          .streamDeltas(4, 4)
          .pipe(Stream.take(2), Stream.runCollect);
        expect(rawPulls).toHaveLength(2);
        expect(rawPulls[0]?.fullFrame).toBe(true);
        expect(rawPulls[1]?.patches).toEqual([]);
        expect(calls).toBe(2);

        calls = 0;
        const nonEmptyPulls = yield* tab
          .streamDeltas(4, 4, {
            skipEmpty: true,
            interval: Duration.millis(2),
          })
          .pipe(Stream.take(2), Stream.runCollect);
        expect(nonEmptyPulls).toHaveLength(2);
        expect(nonEmptyPulls.every((delta) => delta.fullFrame)).toBe(true);
        expect(calls).toBe(3);
        expect(module.state.tabs).toHaveLength(1);
      }),
    );
  });

  test("exposes pull-based streamDeltas as AsyncIterable on the Promise facade", async () => {
    const { browser } = await createBrowser();
    const context = await browser.createUserContext();
    const tab = await context.createTab();

    const received: RenderedDelta[] = [];
    for await (const delta of tab.streamDeltas(4, 4)) {
      received.push(delta);
      if (received.length === 2) break;
    }

    expect(received).toHaveLength(2);
    expect(received[0]?.width).toBe(4);
    expect(received[0]?.height).toBe(4);
    await browser.close();
  });

  test("caches Effect loadFonts across concurrent renders", async () => {
    let loads = 0;
    await runWithEffectBrowser(
      {},
      (browser, module) =>
        Effect.gen(function* () {
          const context = yield* browser.createUserContext();
          const tab = yield* context.createTab;
          yield* Effect.all([tab.render(2, 2), tab.renderDelta(2, 2)], {
            concurrency: "unbounded",
          });
          expect(loads).toBe(1);
          expect(module.state.fonts).toHaveLength(1);
        }),
      {
        loadFonts: Effect.gen(function* () {
          yield* Effect.sleep("5 millis");
          loads += 1;
          return [new Uint8Array([9])];
        }),
      },
    );
  });
});
