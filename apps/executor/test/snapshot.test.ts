import { describe, test, expect } from "vitest";

import type {
  AxNode,
  AxProperty,
  AxTree,
  NodeHandle,
} from "@tinybrowser/wasm";
import type { BrowserTabPromise } from "@tinybrowser/wasm/promise";

import { collectScrollMetrics, formatSnapshot } from "../snapshot.js";
import type { ScrollMetrics, SnapshotResult } from "../snapshot.js";
import type { StoredSnapshot } from "../store.js";

interface NodeSpec {
  readonly role: string;
  readonly name?: string;
  readonly value?: string;
  readonly properties?: AxProperty[];
  readonly ignored?: boolean;
  readonly children?: readonly NodeSpec[];
}

function flag(name: string, value = true): AxProperty {
  return { name, value: { tag: "flag", val: value } };
}

function text(name: string, value: string): AxProperty {
  return { name, value: { tag: "text", val: value } };
}

function integer(name: string, value: number): AxProperty {
  return { name, value: { tag: "integer", val: BigInt(value) } };
}

function buildTree(specs: readonly NodeSpec[]): AxTree {
  const nodes: AxNode[] = [];
  let nextNode = 1;
  const build = (spec: NodeSpec, parent: NodeHandle | undefined): AxNode => {
    const handle: NodeHandle = {
      frame: 0n,
      node: BigInt(nextNode),
      documentGeneration: 1n,
    };
    nextNode += 1;
    const node: AxNode = {
      handle,
      ignored: spec.ignored === true,
      role: spec.role,
      ...(spec.name === undefined ? {} : { name: spec.name }),
      ...(spec.value === undefined ? {} : { value: spec.value }),
      properties: spec.properties ?? [],
      ...(parent === undefined ? {} : { parent }),
      children: [],
    };
    nodes.push(node);
    for (const childSpec of spec.children ?? []) {
      const child = build(childSpec, handle);
      node.children.push(child.handle);
    }
    return node;
  };
  const roots = specs.map((spec) => build(spec, undefined));
  const root = roots[0];
  return {
    ...(root === undefined ? {} : { root: root.handle }),
    nodes,
    truncated: false,
    mutationEpoch: 1n,
  };
}

function scrollFixture(overrides: Partial<ScrollMetrics> = {}): ScrollMetrics {
  return {
    x: 0,
    y: 0,
    viewportWidth: 1280,
    viewportHeight: 720,
    pageWidth: 1280,
    pageHeight: 720,
    ...overrides,
  };
}

function toPrevious(result: SnapshotResult): StoredSnapshot {
  return {
    snapshotId: result.snapshotId,
    url: result.url,
    docGeneration: result.docGeneration,
    refs: result.refs,
    seenFingerprints: result.seenFingerprints,
    createdAt: 1,
  };
}

function snapshotOf(
  tree: AxTree,
  overrides: Partial<{
    url: string;
    title: string;
    scroll: ScrollMetrics;
    previous: StoredSnapshot;
  }> = {},
  options: { maxChars?: number; interactiveOnly?: boolean } = {},
): SnapshotResult {
  return formatSnapshot(
    {
      tree,
      url: overrides.url ?? "https://example.com/",
      title: overrides.title ?? "Example",
      scroll: overrides.scroll ?? scrollFixture(),
      ...(overrides.previous === undefined
        ? {}
        : { previous: overrides.previous }),
    },
    options,
  );
}

function basicTree(): AxTree {
  return buildTree([
    {
      role: "RootWebArea",
      children: [
        {
          role: "heading",
          name: "Welcome",
          properties: [integer("level", 1)],
        },
        {
          role: "paragraph",
          children: [{ role: "StaticText", name: "Everything you need." }],
        },
        { role: "button", name: "Save", properties: [flag("focusable")] },
        {
          role: "textbox",
          name: "Email",
          value: "a@b.test",
          properties: [flag("editable")],
        },
        {
          role: "link",
          name: "Docs",
          properties: [text("url", "https://example.com/docs")],
        },
      ],
    },
  ]);
}

describe("snapshot", () => {
  test("assigns compact refs and renders a page header", () => {
    const result = snapshotOf(basicTree(), {
      scroll: scrollFixture({ y: 120, pageHeight: 2000 }),
    });

    expect(result.refs.map((entry) => entry.ref)).toEqual(["e1", "e2", "e3"]);
    expect(result.refs.map((entry) => entry.role)).toEqual([
      "button",
      "textbox",
      "link",
    ]);
    expect(result.refs[0]).toMatchObject({
      role: "button",
      name: "Save",
      nth: 0,
      frame: "0",
      node: "5",
    });
    expect(result.refs[1]?.value).toBe("a@b.test");
    expect(result.text).toContain(
      "[page] Example | https://example.com/ | viewport 1280x720 | scroll: 120px above, 1160px below (42%)",
    );
    expect(result.text).toContain("# Welcome");
    expect(result.text).toContain("Everything you need.");
    expect(result.text).toContain('[e1] button "Save"');
    expect(result.text).toContain('[e2] textbox "Email" = "a@b.test"');
    expect(result.text).toContain(
      '[e3] link "Docs" url="https://example.com/docs"',
    );
    expect(result.truncated.text).toBe(false);
    expect(result.truncated.totalRefs).toBe(3);
    expect(result.fullText).toBe(result.text);
  });

  test("marks newly appeared refs with a star on the same document", () => {
    const first = snapshotOf(basicTree());
    const resolved = basicTree();
    const root = resolved.nodes[0];
    if (root === undefined) throw new Error("tree missing root");
    const confirm: AxNode = {
      handle: { frame: 0n, node: 99n, documentGeneration: 1n },
      ignored: false,
      role: "button",
      name: "Confirm",
      properties: [],
      parent: root.handle,
      children: [],
    };
    resolved.nodes.push(confirm);
    root.children.push(confirm.handle);

    const second = snapshotOf(resolved, { previous: toPrevious(first) });
    const confirmRef = second.refs.find((entry) => entry.name === "Confirm");
    if (confirmRef === undefined) throw new Error("confirm ref missing");
    expect(second.text).toContain(`*[${confirmRef.ref}] button "Confirm"`);
    expect(second.text).toContain('[e1] button "Save"');
    expect(second.text).not.toContain('*[e1] button "Save"');

    const moved = snapshotOf(resolved, {
      previous: toPrevious(first),
      url: "https://example.com/next",
    });
    expect(moved.text).not.toContain(`*[${confirmRef.ref}]`);
    expect(moved.text).toContain('[e4] button "Confirm"');

    const reloadedTree: AxTree = {
      nodes: resolved.nodes.map((node) => ({
        ...node,
        handle: { ...node.handle, documentGeneration: 2n },
      })),
      ...(resolved.root === undefined
        ? {}
        : { root: { ...resolved.root, documentGeneration: 2n } }),
      truncated: resolved.truncated,
      mutationEpoch: 2n,
    };
    const reloaded = snapshotOf(reloadedTree, {
      previous: toPrevious(first),
    });
    expect(reloaded.text).not.toContain(`*[${confirmRef.ref}]`);
  });

  test("collapses static text contained in a control name", () => {
    const tree = buildTree([
      {
        role: "button",
        name: "Submit",
        properties: [flag("focusable")],
        children: [{ role: "StaticText", name: "Submit" }],
      },
    ]);
    const result = snapshotOf(tree);
    const occurrences = result.text.match(/Submit/g) ?? [];
    expect(occurrences).toHaveLength(1);
    expect(result.text).toContain('[e1] button "Submit"');
  });

  test("summarizes select options instead of dumping every option", () => {
    const tree = buildTree([
      {
        role: "combobox",
        name: "Country",
        value: "us",
        properties: [flag("expanded")],
        children: Array.from({ length: 8 }, (_unused, index) => ({
          role: "option",
          name: `Option ${index + 1}`,
          properties: [flag("focusable")],
        })),
      },
    ]);
    const result = snapshotOf(tree);
    expect(result.refs).toHaveLength(9);
    expect(result.text).toContain(
      '[e1] combobox "Country" = "us" [expanded] options: Option 1, Option 2, Option 3, Option 4, Option 5, Option 6, … +2 more',
    );
    expect(result.text).not.toContain("Option 7");
    expect(result.text).not.toContain("Option 8");
    expect(result.text).not.toContain("[e2] option");
  });

  test("drops headings and static text for interactive-only snapshots", () => {
    const result = snapshotOf(basicTree(), {}, { interactiveOnly: true });
    expect(result.text).not.toContain("# Welcome");
    expect(result.text).not.toContain("Everything you need.");
    expect(result.text).toContain('[e1] button "Save"');
    expect(result.text).toContain('[e3] link "Docs"');
  });

  test("keeps the header and the bottom dialog buttons when truncating", () => {
    const filler = Array.from({ length: 80 }, (_unused, index) => ({
      role: "StaticText",
      name: `Paragraph ${index + 1} with enough text to fill the snapshot.`,
    }));
    const tree = buildTree([
      {
        role: "RootWebArea",
        children: [...filler, { role: "button", name: "Cancel" }],
      },
    ]);
    const result = snapshotOf(tree, {}, { maxChars: 500 });

    expect(result.truncated.text).toBe(true);
    expect(result.truncated.omittedLines).toBeGreaterThan(0);
    expect(result.fullText.length).toBe(result.truncated.totalChars);
    expect(result.text.length).toBeLessThanOrEqual(500);
    expect(result.text).toContain("lines truncated");
    expect(result.text).toContain(
      "[page] Example | https://example.com/ | viewport 1280x720",
    );
    expect(result.text).toContain("Paragraph 1 with");
    expect(result.text).toContain('[e1] button "Cancel"');
    expect(result.text.trimEnd().endsWith('[e1] button "Cancel"')).toBe(true);
  });

  test("collects scroll metrics with one bounded evaluation", async () => {
    const calls: Array<{ source: string; timeoutMs: number }> = [];
    const tab = {
      async evaluate(source: string, options?: { timeoutMs?: number }): Promise<string> {
        const timeoutMs = options?.timeoutMs ?? 0;
        calls.push({ source, timeoutMs });
        return JSON.stringify({
          x: 0,
          y: 120,
          viewportWidth: 800,
          viewportHeight: 600,
          pageWidth: 800,
          pageHeight: 2000,
        });
      },
    } as unknown as BrowserTabPromise;

    expect(await collectScrollMetrics(tab)).toEqual({
      x: 0,
      y: 120,
      viewportWidth: 800,
      viewportHeight: 600,
      pageWidth: 800,
      pageHeight: 2000,
    });
    expect(calls).toHaveLength(1);
    expect(calls[0]?.timeoutMs).toBe(1000);
    expect(calls[0]?.source).toContain("documentElement");
  });

  test("rejects invalid scroll metric payloads", async () => {
    const tab = {
      async evaluate(): Promise<string> {
        return JSON.stringify({
          x: 0,
          y: "nope",
          viewportWidth: 800,
          viewportHeight: 600,
          pageWidth: 800,
          pageHeight: 2000,
        });
      },
    } as unknown as BrowserTabPromise;
    await expect(collectScrollMetrics(tab)).rejects.toThrow(/invalid y/);

    const broken = {
      async evaluate(): Promise<string> {
        return "not json";
      },
    } as unknown as BrowserTabPromise;
    await expect(collectScrollMetrics(broken)).rejects.toThrow(/invalid JSON/);
  });

  test("produces a stable snapshot id for the same document", () => {
    const first = snapshotOf(basicTree());
    const second = snapshotOf(basicTree());
    expect(first.snapshotId).toBe(second.snapshotId);
    expect(first.snapshotId.startsWith("snap_")).toBe(true);
  });
});
