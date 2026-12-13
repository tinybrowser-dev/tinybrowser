import { describe, test, expect } from "vitest";

import {
  compileLocatorScript,
  parseSelector,
  toTextMatchSpec,
} from "../src/playwright-selectors.js";
import type {
  LocatorOperation,
  LocatorStep,
  TextMatchSpec,
} from "../src/playwright-selectors.js";

function stringSpec(value: string, exact = false): TextMatchSpec {
  return { kind: "string", value, exact };
}

function regexSpec(source: string, flags = ""): TextMatchSpec {
  return { kind: "regex", source, flags };
}

describe("toTextMatchSpec", () => {
  test("wraps strings with the exact flag", () => {
    expect(toTextMatchSpec("Hello")).toEqual(stringSpec("Hello"));
    expect(toTextMatchSpec("Hello", true)).toEqual(stringSpec("Hello", true));
  });

  test("preserves regular expression source and flags", () => {
    expect(toTextMatchSpec(/Hello\s+World/gi)).toEqual(
      regexSpec(String.raw`Hello\s+World`, "gi"),
    );
  });
});

describe("parseSelector", () => {
  test("keeps bare selectors as css steps", () => {
    expect(parseSelector("div.card > button")).toEqual([
      { kind: "css", selector: "div.card > button" },
    ]);
    expect(parseSelector("css=button.primary")).toEqual([
      { kind: "css", selector: "button.primary" },
    ]);
    expect(parseSelector("css=a=b")).toEqual([{ kind: "css", selector: "a=b" }]);
    expect(parseSelector("data-testid=submit")).toEqual([
      { kind: "css", selector: "data-testid=submit" },
    ]);
  });

  test("parses substring text selectors", () => {
    expect(parseSelector("text=Log in")).toEqual([
      { kind: "text", text: stringSpec("Log in") },
    ]);
  });

  test("parses quoted text selectors as exact", () => {
    expect(parseSelector('text="Log in"')).toEqual([
      { kind: "text", text: stringSpec("Log in", true) },
    ]);
    expect(parseSelector("text='Log in'")).toEqual([
      { kind: "text", text: stringSpec("Log in", true) },
    ]);
    expect(parseSelector(String.raw`text='Log \'in\''`)).toEqual([
      { kind: "text", text: stringSpec("Log 'in'", true) },
    ]);
    expect(parseSelector(String.raw`text="foo\"bar"`)).toEqual([
      { kind: "text", text: stringSpec('foo"bar', true) },
    ]);
  });

  test("parses regular expression text selectors", () => {
    expect(parseSelector(String.raw`text=/Log\s*in/i`)).toEqual([
      { kind: "text", text: regexSpec(String.raw`Log\s*in`, "i") },
    ]);
    expect(parseSelector(String.raw`text=/[/]/`)).toEqual([
      { kind: "text", text: regexSpec("[/]") },
    ]);
  });

  test("parses nth indexes", () => {
    expect(parseSelector("nth=0")).toEqual([{ kind: "nth", index: 0 }]);
    expect(parseSelector("nth=12")).toEqual([{ kind: "nth", index: 12 }]);
    expect(parseSelector("nth=-1")).toEqual([{ kind: "nth", index: -1 }]);
  });

  test("rejects non-integer nth indexes", () => {
    expect(() => parseSelector("nth=1.5")).toThrow();
    expect(() => parseSelector("nth=abc")).toThrow();
    expect(() => parseSelector("nth=")).toThrow();
  });

  test("parses role steps with options", () => {
    expect(parseSelector("role=button")).toEqual([
      { kind: "role", role: "button" },
    ]);
    expect(parseSelector('role=button[name="Save"]')).toEqual([
      {
        kind: "role",
        role: "button",
        options: { name: stringSpec("Save") },
      },
    ]);
    expect(parseSelector("role=button[name=/save/i]")).toEqual([
      {
        kind: "role",
        role: "button",
        options: { name: regexSpec("save", "i") },
      },
    ]);
    expect(parseSelector("role=button[name=Save][exact=true]")).toEqual([
      {
        kind: "role",
        role: "button",
        options: { name: stringSpec("Save", true) },
      },
    ]);
    expect(
      parseSelector(
        "role=checkbox[checked=true][disabled=false][selected=true][pressed=false][expanded=true]",
      ),
    ).toEqual([
      {
        kind: "role",
        role: "checkbox",
        options: {
          checked: true,
          disabled: false,
          selected: true,
          pressed: false,
          expanded: true,
        },
      },
    ]);
    expect(parseSelector("role=heading[level=2]")).toEqual([
      { kind: "role", role: "heading", options: { level: 2 } },
    ]);
    expect(parseSelector("role=button[name=/save now/]")).toEqual([
      {
        kind: "role",
        role: "button",
        options: { name: regexSpec("save now") },
      },
    ]);
  });

  test("rejects invalid role options", () => {
    expect(() => parseSelector("role=button[checked=maybe]")).toThrow();
    expect(() => parseSelector("role=button[level=x]")).toThrow();
    expect(() => parseSelector("role=button[name]")).toThrow();
    expect(() => parseSelector("role=button[name=x][unknown=true]")).toThrow();
    expect(() => parseSelector("role=")).toThrow();
    expect(() => parseSelector("role=button[name=x")).toThrow();
  });

  test("splits top-level chains without splitting quoted or bracketed text", () => {
    expect(parseSelector('div >> text="a >> b"')).toEqual([
      { kind: "css", selector: "div" },
      { kind: "text", text: stringSpec("a >> b", true) },
    ]);
    expect(
      parseSelector('css=[data-x="a>>b"] >> role=button[name="x >> y"]'),
    ).toEqual([
      { kind: "css", selector: '[data-x="a>>b"]' },
      {
        kind: "role",
        role: "button",
        options: { name: stringSpec("x >> y") },
      },
    ]);
    expect(parseSelector("button >> nth=2 >> text=Foo")).toEqual([
      { kind: "css", selector: "button" },
      { kind: "nth", index: 2 },
      { kind: "text", text: stringSpec("Foo") },
    ]);
    expect(parseSelector("css=div:is(.a, .b) >> nth=-1")).toEqual([
      { kind: "css", selector: "div:is(.a, .b)" },
      { kind: "nth", index: -1 },
    ]);
  });

  test("rejects empty selectors and empty chain segments", () => {
    expect(() => parseSelector("")).toThrow();
    expect(() => parseSelector("   ")).toThrow();
    expect(() => parseSelector("div >> ")).toThrow();
    expect(() => parseSelector(">> div")).toThrow();
    expect(() => parseSelector("div >> >> span")).toThrow();
  });

  test("rejects an empty css selector", () => {
    expect(() => parseSelector("css=")).toThrow();
  });
});

const stepCases: readonly (readonly LocatorStep[])[] = [
  [{ kind: "css", selector: "div.card" }],
  [
    {
      kind: "role",
      role: "button",
      options: {
        name: stringSpec("Save", true),
        checked: true,
        disabled: false,
        selected: false,
        pressed: false,
        expanded: true,
        level: 2,
      },
    },
  ],
  [{ kind: "text", text: regexSpec("hello", "i") }],
  [{ kind: "label", text: stringSpec("Name", true) }],
  [{ kind: "placeholder", text: stringSpec("Name") }],
  [{ kind: "alt", text: stringSpec("Logo") }],
  [{ kind: "title", text: stringSpec("Tip") }],
  [
    {
      kind: "testid",
      testId: stringSpec("submit", true),
      attribute: "data-testid",
    },
  ],
  [
    {
      kind: "filter",
      options: {
        hasText: stringSpec("row"),
        hasNotText: stringSpec("deleted"),
        has: [{ kind: "css", selector: "span" }],
        hasNot: [{ kind: "text", text: stringSpec("hidden") }],
      },
    },
  ],
  [{ kind: "nth", index: -1 }],
  parseSelector(
    'div >> role=button[name="Save"] >> text="Submit" >> nth=0',
  ),
];

const operations: readonly LocatorOperation[] = [
  { kind: "count" },
  { kind: "allTextContents" },
  { kind: "allInnerTexts" },
  { kind: "inspect", strict: true },
  { kind: "inspect", strict: false },
  { kind: "getAttribute", name: "data-x", strict: true },
  {
    kind: "preparePointer",
    strict: true,
    requireEnabled: true,
    scroll: true,
  },
  {
    kind: "preparePointer",
    strict: false,
    requireEnabled: false,
    scroll: false,
  },
  { kind: "prepareFill", strict: true, mode: "select-all" },
  { kind: "prepareFill", strict: false, mode: "caret-end" },
  { kind: "dispatchChange", strict: true },
  {
    kind: "selectOption",
    strict: true,
    values: [{ value: "one" }, { label: "Two" }, { index: 2 }],
  },
  { kind: "focus", strict: true },
  { kind: "scrollIntoView", strict: false },
  {
    kind: "evaluate",
    strict: true,
    fnSource: "(element, arg) => arg",
    argJson: '{"ok":true}',
  },
  {
    kind: "evaluateAll",
    fnSource: "(elements, arg) => elements.length",
    argJson: "null",
  },
];

describe("compileLocatorScript", () => {
  test("emits a syntax-valid IIFE for every step and operation", () => {
    for (const steps of stepCases) {
      for (const operation of operations) {
        const script = compileLocatorScript(steps, operation);
        expect(script.startsWith("(() => {")).toBe(true);
        expect(script.endsWith("})()")).toBe(true);
        expect(script).toContain("JSON.stringify");
        expect(() => new Function(script)).not.toThrow();
      }
    }
  });

  test("embeds the steps and operation payloads", () => {
    const steps: readonly LocatorStep[] = [
      { kind: "css", selector: "main" },
      { kind: "nth", index: -1 },
    ];
    const script = compileLocatorScript(steps, { kind: "count" });
    expect(script).toContain('"kind":"css"');
    expect(script).toContain('"selector":"main"');
    expect(script).toContain('"kind":"nth"');
    expect(script).toContain('"index":-1');
    expect(script).toContain('"kind":"count"');
  });
});
