import { describe, test, expect } from "vitest";

import type { BrowserTabPromise } from "@tinybrowser/wasm/promise";

import { extractMarkdown, extractStructured, renderContentBlocks } from "../content.js";
import type { ContentBlock, StructuredExtract } from "../content.js";

function fakeTab(payload: unknown): {
  readonly tab: BrowserTabPromise;
  readonly calls: Array<{ source: string; timeoutMs: number }>;
} {
  const calls: Array<{ source: string; timeoutMs: number }> = [];
  const tab = {
    async evaluate(source: string, options?: { timeoutMs?: number }): Promise<string> {
      const timeoutMs = options?.timeoutMs ?? 0;
      calls.push({ source, timeoutMs });
      return typeof payload === "string" ? payload : JSON.stringify(payload);
    },
  } as unknown as BrowserTabPromise;
  return { tab, calls };
}

function emptyStructured(
  overrides: Partial<StructuredExtract> = {},
): StructuredExtract {
  return {
    jsonLd: [],
    meta: {},
    openGraph: {},
    twitter: {},
    headings: [],
    links: [],
    linksTruncated: false,
    forms: [],
    tables: [],
    ...overrides,
  };
}

describe("markdown extraction", () => {
  test("renders blocks as deterministic markdown with one bounded evaluation", async () => {
    const blocks: ContentBlock[] = [
      {
        type: "heading",
        level: 1,
        segments: [{ text: "Hello world" }],
      },
      {
        type: "paragraph",
        segments: [
          { text: "Read the " },
          { text: "docs", href: "https://example.com/docs" },
          { text: " now." },
        ],
      },
      {
        type: "list",
        ordered: false,
        items: [[{ text: "One" }], [{ text: "Two" }]],
      },
      {
        type: "blockquote",
        segments: [{ text: "Quoted words" }],
      },
      { type: "code", text: "const x = 1;", language: "ts" },
      {
        type: "table",
        headers: ["A", "B"],
        rows: [["1", "2"]],
      },
      { type: "rule" },
    ];
    const { tab, calls } = fakeTab({ blocks });

    const result = await extractMarkdown(tab);

    expect(calls).toHaveLength(1);
    expect(calls[0]?.timeoutMs).toBe(2000);
    expect(calls[0]?.source).toContain("const onlyMain = true;");
    expect(calls[0]?.source).toContain(
      'document.querySelector("main, article, [role=main]")',
    );
    expect(() => new Function(calls[0]?.source ?? "")).not.toThrow();
    expect(result.markdown).toContain("# Hello world");
    expect(result.markdown).toContain(
      "Read the [docs](https://example.com/docs) now.",
    );
    expect(result.markdown).toContain("- One\n- Two");
    expect(result.markdown).toContain("> Quoted words");
    expect(result.markdown).toContain("```ts\nconst x = 1;\n```");
    expect(result.markdown).toContain("| A | B |\n| --- | --- |\n| 1 | 2 |");
    expect(result.markdown.endsWith("---")).toBe(true);
    expect(result.truncated).toBe(false);
    expect(result.fullMarkdown).toBe(result.markdown);
    expect(result.totalChars).toBe(result.fullMarkdown.length);
  });

  test("can skip main-content preference", async () => {
    const { tab, calls } = fakeTab({ blocks: [] });
    await extractMarkdown(tab, { onlyMainContent: false });
    expect(calls[0]?.source).toContain("const onlyMain = false;");
  });

  test("caps long markdown with explicit truncation metadata", async () => {
    const { tab } = fakeTab({
      blocks: [
        {
          type: "paragraph",
          segments: [{ text: "x".repeat(5000) }],
        },
      ],
    });

    const result = await extractMarkdown(tab, { maxChars: 400 });

    expect(result.truncated).toBe(true);
    expect(result.markdown.length).toBeLessThanOrEqual(400);
    expect(result.markdown).toContain("characters truncated");
    expect(result.fullMarkdown.length).toBe(5000);
    expect(result.totalChars).toBe(5000);
  });

  test("rejects malformed extraction payloads", async () => {
    const broken = fakeTab("not json").tab;
    await expect(extractMarkdown(broken)).rejects.toThrow(/invalid JSON/);

    const malformed = fakeTab({ blocks: "nope" }).tab;
    await expect(extractMarkdown(malformed)).rejects.toThrow(/invalid payload/);
  });

  test("renders escaping and fenced code length safely", () => {
    const markdown = renderContentBlocks([
      {
        type: "paragraph",
        segments: [{ text: "a[b] *c* `d`" }],
      },
      { type: "code", text: "outer ``` inner" },
    ]);
    expect(markdown).toContain("a\\[b\\] \\*c\\* \\`d\\`");
    expect(markdown).toContain("````\nouter ``` inner\n````");
  });
});

describe("structured extraction", () => {
  test("parses metadata, headings, links, forms, and tables", async () => {
    const payload = {
      jsonLd: [{ "@type": "Article", headline: "Hi" }],
      meta: { description: "Desc", author: "Me" },
      openGraph: { "og:title": "OG" },
      twitter: { "twitter:card": "summary" },
      canonical: "https://example.com/canonical",
      headings: [
        { level: 1, text: "Title" },
        { level: 9, text: "Clamped" },
        { level: 0, text: "" },
      ],
      links: [{ text: "Home", href: "https://example.com/" }],
      linksTruncated: false,
      forms: [
        {
          id: "f1",
          name: "login",
          action: "https://example.com/login",
          method: "post",
          fields: [
            {
              tag: "input",
              type: "email",
              name: "email",
              label: "Email",
              required: true,
              value: "a@b.test",
            },
            { tag: "textarea", name: "note" },
          ],
        },
      ],
      tables: [{ headers: ["A"], rows: [["1"]] }],
    };
    const { tab, calls } = fakeTab(payload);

    const result = await extractStructured(tab);

    expect(calls).toHaveLength(1);
    expect(calls[0]?.timeoutMs).toBe(2000);
    expect(() => new Function(calls[0]?.source ?? "")).not.toThrow();
    expect(result.jsonLd).toEqual([{ "@type": "Article", headline: "Hi" }]);
    expect(result.meta).toEqual({ description: "Desc", author: "Me" });
    expect(result.openGraph).toEqual({ "og:title": "OG" });
    expect(result.twitter).toEqual({ "twitter:card": "summary" });
    expect(result.canonical).toBe("https://example.com/canonical");
    expect(result.headings).toEqual([
      { level: 1, text: "Title" },
      { level: 6, text: "Clamped" },
    ]);
    expect(result.links).toEqual([
      { text: "Home", href: "https://example.com/" },
    ]);
    expect(result.linksTruncated).toBe(false);
    expect(result.forms).toEqual([
      {
        id: "f1",
        name: "login",
        action: "https://example.com/login",
        method: "post",
        fields: [
          {
            tag: "input",
            type: "email",
            name: "email",
            label: "Email",
            required: true,
            value: "a@b.test",
          },
          { tag: "textarea", name: "note", required: false },
        ],
      },
    ]);
    expect(result.tables).toEqual([{ headers: ["A"], rows: [["1"]] }]);
  });

  test("caps jsonLd, links, and tables deterministically", async () => {
    const payload = {
      jsonLd: Array.from({ length: 60 }, (_unused, index) => ({
        id: index,
      })),
      meta: {},
      openGraph: {},
      twitter: {},
      headings: [],
      links: Array.from({ length: 250 }, (_unused, index) => ({
        text: `Link ${index}`,
        href: `https://example.com/${index}`,
      })),
      linksTruncated: false,
      forms: [],
      tables: Array.from({ length: 25 }, (_unused, table) => ({
        headers: [`H${table}`],
        rows: Array.from({ length: 150 }, (_row, index) => [
          `${table}-${index}`,
        ]),
      })),
    };
    const { tab } = fakeTab(payload);

    const result = await extractStructured(tab);

    expect(result.jsonLd).toHaveLength(50);
    expect(result.links).toHaveLength(200);
    expect(result.links[0]?.text).toBe("Link 0");
    expect(result.links[199]?.text).toBe("Link 199");
    expect(result.linksTruncated).toBe(true);
    expect(result.tables).toHaveLength(20);
    expect(result.tables[0]?.rows).toHaveLength(100);
    expect(result.tables[0]?.rows[0]).toEqual(["0-0"]);
    expect(result.tables[19]?.headers).toEqual(["H19"]);
  });

  test("honors the script truncation flag and drops canonical when empty", async () => {
    const { tab } = fakeTab({
      ...emptyStructured(),
      canonical: "",
      links: [],
      linksTruncated: true,
    });
    const result = await extractStructured(tab);
    expect(result.linksTruncated).toBe(true);
    expect("canonical" in result).toBe(false);
  });

  test("rejects malformed structured payloads", async () => {
    const broken = fakeTab("not json").tab;
    await expect(extractStructured(broken)).rejects.toThrow(/invalid JSON/);

    const malformed = fakeTab("[]").tab;
    await expect(extractStructured(malformed)).rejects.toThrow(/invalid payload/);
  });
});
