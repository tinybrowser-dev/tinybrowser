import { describe, expect, test } from "bun:test";
import { existsSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import type { NavigationResult } from "@tinybrowser/wasm";

import {
  evalNavigationOptions,
  evalPage,
  pageOutput,
  type EvalTarget,
} from "../navigation.js";

const WASM_DIST_DIR = fileURLToPath(
  new URL("../../../packages/wasm/dist/", import.meta.url),
);
const HAS_WASM_DIST =
  existsSync(join(WASM_DIST_DIR, "index.js")) &&
  existsSync(join(WASM_DIST_DIR, "wasm", "tinybrowser.js")) &&
  existsSync(join(WASM_DIST_DIR, "wasm", "tinybrowser.core.wasm"));

interface NativeOperation {
  readonly kind: "query" | "mutation";
  readonly description?: string;
  readonly annotations?: Record<string, boolean>;
  readonly input: { readonly fields?: Readonly<Record<string, unknown>> };
  readonly output?: unknown;
}

interface NativeRouter {
  readonly kind: "router";
  readonly meta?: {
    readonly title?: string;
    readonly description?: string;
    readonly instructions?: string;
  };
  readonly children: Readonly<Record<string, NativeRouter | NativeOperation>>;
}

async function appRouter(): Promise<NativeRouter> {
  const { default: app } = await import("../index.js");
  const definition = await (
    app as unknown as {
      evaluate: (context: unknown) => Promise<{ tools: unknown }>;
    }
  ).evaluate({ accounts: {} });
  const symbol = Object.getOwnPropertySymbols(
    definition.tools as object,
  ).find((candidate) => String(candidate).includes("Router"));
  if (symbol === undefined) {
    throw new Error("app router declaration is missing its native symbol");
  }
  const router = (definition.tools as Record<symbol, NativeRouter>)[symbol];
  if (router === undefined) {
    throw new Error("app router declaration has no native router");
  }
  return router;
}

function operations(
  root: NativeRouter,
): Map<string, NativeOperation> {
  const found = new Map<string, NativeOperation>();
  const walk = (
    node: NativeRouter | NativeOperation,
    path: string,
  ): void => {
    if (node.kind === "router") {
      for (const [key, child] of Object.entries(node.children)) {
        walk(child, path.length === 0 ? key : `${path}.${key}`);
      }
      return;
    }
    found.set(path, node);
  };
  walk(root, "");
  return found;
}

function routers(root: NativeRouter): Map<string, NativeRouter> {
  const found = new Map<string, NativeRouter>();
  const walk = (node: NativeRouter | NativeOperation, path: string): void => {
    if (node.kind !== "router") return;
    if (path.length > 0) found.set(path, node);
    for (const [key, child] of Object.entries(node.children)) {
      walk(child, path.length === 0 ? key : `${path}.${key}`);
    }
  };
  walk(root, "");
  return found;
}

function navigationResult(
  overrides: Partial<NavigationResult> = {},
): NavigationResult {
  return {
    ok: true,
    reason: "load",
    url: "https://example.com/",
    steps: 2,
    idleSteps: 1,
    elapsedMs: 10,
    ...overrides,
  };
}

function recordingTarget(): {
  calls: Array<{ source: string; timeoutMs: number }>;
  target: EvalTarget;
} {
  const calls: Array<{ source: string; timeoutMs: number }> = [];
  return {
    calls,
    target: {
      evaluate(source, options) {
        const timeoutMs = options?.timeoutMs ?? 0;
        calls.push({ source, timeoutMs });
        return `${source}:${timeoutMs}`;
      },
    },
  };
}

describe.if(HAS_WASM_DIST)("app router", () => {
  test("exposes every browse and sessions operation", async () => {
    const found = operations(await appRouter());
    expect([...found.keys()].sort()).toEqual(
      [
        "browse.act",
        "browse.back",
        "browse.eval",
        "browse.extract",
        "browse.forward",
        "browse.logs",
        "browse.more",
        "browse.navigate",
        "browse.read",
        "browse.screenshot",
        "browse.snapshot",
        "sessions.clone",
        "sessions.configure",
        "sessions.delete",
        "sessions.exportState",
        "sessions.get",
        "sessions.importState",
        "sessions.list",
      ].sort(),
    );
  });

  test("publishes router instructions for agents", async () => {
    const root = await appRouter();
    const groups = routers(root);
    expect(root.meta?.instructions).toContain("browse.snapshot");
    expect(groups.get("browse")?.meta?.instructions).toContain(
      "stale_snapshot",
    );
    expect(groups.get("sessions")?.meta?.instructions).toContain(
      "storageState",
    );
  });

  test("declares input and output schemas with the expected fields", async () => {
    const found = operations(await appRouter());
    const navigate = found.get("browse.navigate");
    expect(navigate?.kind).toBe("mutation");
    expect(Object.keys(navigate?.input.fields ?? {})).toEqual(
      expect.arrayContaining([
        "sessionId",
        "tabId",
        "url",
        "waitUntil",
        "includeSnapshot",
        "maxChars",
      ]),
    );
    expect(navigate?.output).toBeDefined();

    const act = found.get("browse.act");
    expect(act?.kind).toBe("mutation");
    expect(Object.keys(act?.input.fields ?? {})).toEqual(
      expect.arrayContaining(["sessionId", "snapshotId", "actions", "maxChars"]),
    );

    const read = found.get("browse.read");
    expect(Object.keys(read?.input.fields ?? {})).toEqual(
      expect.arrayContaining(["url", "sessionId", "onlyMainContent", "maxChars"]),
    );

    const configure = found.get("sessions.configure");
    expect(Object.keys(configure?.input.fields ?? {})).toEqual(
      expect.arrayContaining([
        "sessionId",
        "label",
        "userAgent",
        "viewport",
        "extraHeaders",
        "blockedUrls",
        "initScripts",
        "dialogPolicy",
      ]),
    );

    for (const [name, operation] of found) {
      expect(operation.input, `${name} input`).toBeDefined();
      expect(operation.output, `${name} output`).toBeDefined();
      expect(operation.description, `${name} description`).toBeTruthy();
    }
  });

  test("marks read-only and destructive operations accurately", async () => {
    const found = operations(await appRouter());
    expect(found.get("sessions.get")?.kind).toBe("query");
    expect(found.get("sessions.exportState")?.kind).toBe("query");
    expect(found.get("sessions.list")?.kind).toBe("query");
    expect(found.get("browse.more")?.annotations?.readOnlyHint).toBe(true);
    expect(found.get("sessions.delete")?.annotations?.destructiveHint).toBe(
      true,
    );
    expect(found.get("sessions.clone")?.annotations?.destructiveHint).toBe(
      true,
    );
  });
});

describe("browse eval", () => {
  test("maps waitUntil and navigationTimeoutMs without the eval budget", () => {
    const controller = new AbortController();
    const options = evalNavigationOptions(
      {
        waitUntil: "networkidle",
        evalTimeoutMs: 9,
        navigationTimeoutMs: 1_234,
      },
      controller.signal,
    );

    expect(options).toEqual({
      waitUntil: "networkidle",
      timeoutMs: 1_234,
      signal: controller.signal,
    });
  });

  test("leaves the navigation budget unset when only an eval budget is given", () => {
    const controller = new AbortController();
    const options = evalNavigationOptions(
      { evalTimeoutMs: 9 },
      controller.signal,
    );

    expect("timeoutMs" in options).toBe(false);
    expect("waitUntil" in options).toBe(false);
    expect(options.signal).toBe(controller.signal);
  });

  test("evaluates with the default budget when no navigation happened", () => {
    const { calls, target } = recordingTarget();

    const output = evalPage(target, { script: "1 + 1" }, undefined);

    expect(calls).toEqual([{ source: "1 + 1", timeoutMs: 5000 }]);
    expect(output).toEqual({ result: "1 + 1:5000" });
  });

  test("evaluates with the eval budget and keeps a successful navigation", () => {
    const { calls, target } = recordingTarget();

    const output = evalPage(
      target,
      { script: "document.title", evalTimeoutMs: 250 },
      navigationResult({ idleSteps: 7 }),
    );

    expect(calls).toEqual([{ source: "document.title", timeoutMs: 250 }]);
    expect(output.result).toBe("document.title:250");
    expect(output.navigation).toEqual({
      ok: true,
      reason: "load",
      url: "https://example.com/",
      steps: 2,
      idleSteps: 7,
      elapsedMs: 10,
    });
  });

  test("skips evaluation when navigation fails and keeps the navigation error", () => {
    const { calls, target } = recordingTarget();

    const output = evalPage(
      target,
      { script: "document.title" },
      navigationResult({
        ok: false,
        reason: "navigation-failed",
        error: "boom",
      }),
    );

    expect(calls).toEqual([]);
    expect("result" in output).toBe(false);
    expect(output.navigation?.ok).toBe(false);
    expect(output.navigation?.reason).toBe("navigation-failed");
    expect(output.navigation?.error).toBe("boom");
  });

  test("passes idleSteps through the page output", () => {
    const output = pageOutput(
      "session",
      "main",
      { url: "https://example.com/", title: "Example", text: "Hello" },
      navigationResult({ idleSteps: 5 }),
    );

    expect(output.idleSteps).toBe(5);
    expect(output.steps).toBe(2);
  });
});
