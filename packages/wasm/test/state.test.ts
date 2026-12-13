import { describe, test, expect } from "vitest";

import {
  cookieFromWit,
  cookieToWit,
  decodeDomString,
  encodeDomString,
  parseStorageState,
  parseTabState,
  StateConversionError,
  storageStateFromWit,
  storageStateToWit,
  tabStateFromWit,
  tabStateToWit,
} from "../src/index";
import type { StorageCookie, StorageState, TabState } from "../src/index";

const sessionCookie: StorageCookie = {
  name: "session",
  value: "abc123",
  domain: "example.com",
  path: "/",
  expires: -1,
  httpOnly: true,
  secure: true,
  sameSite: "Lax",
  hostOnly: true,
};

const persistentCookie: StorageCookie = {
  name: "pref",
  value: "dark",
  domain: ".example.com",
  path: "/app",
  expires: 1_893_456_000,
  httpOnly: false,
  secure: true,
  sameSite: "None",
  hostOnly: false,
  partitionKey: "https://site.example",
};

const fullState: StorageState = {
  cookies: [sessionCookie, persistentCookie],
  origins: [
    {
      origin: "https://example.com",
      localStorage: [{ name: "theme", value: "dark" }],
    },
  ],
  indexedDB: [
    {
      origin: "https://example.com",
      entries: [{ key: "users", value: "[]" }],
    },
  ],
};

describe("storage state", () => {
  test("round-trips the Playwright shape through WIT records", () => {
    const wit = storageStateToWit(fullState);

    expect(wit.cookies).toHaveLength(2);
    expect(wit.cookies[0]?.expires).toBeUndefined();
    expect(wit.cookies[0]?.domain).toBe("example.com");
    expect(wit.cookies[1]?.domain).toBe("example.com");
    expect(wit.cookies[1]?.expires).toBe(1_893_456_000n);
    expect(wit.cookies[1]?.partitionKey).toBe("https://site.example");
    expect(wit.localStorage).toEqual([
      {
        origin: "https://example.com",
        entries: [{ key: '"theme"', value: '"dark"' }],
      },
    ]);
    expect(wit.indexedDb).toEqual([
      {
        origin: "https://example.com",
        entries: [{ key: "users", value: "[]" }],
      },
    ]);

    expect(storageStateFromWit(wit)).toEqual(fullState);
  });

  test("DOMString-encodes localStorage while indexedDB stays raw", () => {
    const special = 'quote " backslash \\ newline \n tab \t lone \uD800';
    const state: StorageState = {
      cookies: [],
      origins: [
        {
          origin: "https://example.com",
          localStorage: [{ name: special, value: special }],
        },
      ],
      indexedDB: [
        {
          origin: "https://example.com",
          entries: [{ key: special, value: special }],
        },
      ],
    };

    const wit = storageStateToWit(state);

    expect(wit.localStorage[0]?.entries).toEqual([
      { key: JSON.stringify(special), value: JSON.stringify(special) },
    ]);
    expect(wit.indexedDb[0]?.entries).toEqual([
      { key: special, value: special },
    ]);
    expect(storageStateFromWit(wit)).toEqual(state);
  });

  test("decodes normal, quoted, newline, and lone surrogate DOMStrings", () => {
    expect(encodeDomString("plain")).toBe('"plain"');
    expect(decodeDomString('"plain"')).toBe("plain");

    expect(encodeDomString('say "hi"')).toBe(String.raw`"say \"hi\""`);
    expect(decodeDomString(String.raw`"say \"hi\""`)).toBe('say "hi"');

    expect(encodeDomString("line\nbreak")).toBe(String.raw`"line\nbreak"`);
    expect(decodeDomString(String.raw`"line\nbreak"`)).toBe("line\nbreak");

    expect(encodeDomString("\uD800")).toBe(String.raw`"\ud800"`);
    expect(decodeDomString(String.raw`"\ud800"`)).toBe("\uD800");

    expect(encodeDomString("\uDC00")).toBe(String.raw`"\udc00"`);
    expect(decodeDomString(String.raw`"\udc00"`)).toBe("\uDC00");
  });

  test("decodes legacy unencoded storage fixtures unchanged", () => {
    const legacy = storageStateFromWit({
      cookies: [],
      localStorage: [
        {
          origin: "https://example.com",
          entries: [{ key: "theme", value: "dark" }],
        },
      ],
      indexedDb: [],
    });

    expect(legacy.origins[0]?.localStorage).toEqual([
      { name: "theme", value: "dark" },
    ]);
    expect(decodeDomString("theme")).toBe("theme");
    expect(decodeDomString("123")).toBe("123");
    expect(decodeDomString('{"step":1}')).toBe('{"step":1}');
  });

  test("maps session cookies between -1 and an absent WIT expires", () => {
    const wit = cookieToWit(sessionCookie);
    expect(wit.expires).toBeUndefined();
    expect(wit.hostOnly).toBe(true);
    expect(cookieFromWit(wit)).toEqual(sessionCookie);

    expect(cookieFromWit({ ...wit, expires: 0n }).expires).toBe(0);
  });

  test("maps SameSite Default through sameSiteRaw", () => {
    const wit = {
      name: "legacy",
      value: "1",
      domain: "example.com",
      path: "/",
      hostOnly: true,
      secure: false,
      httpOnly: false,
      sameSite: "Default",
    };
    const cookie = cookieFromWit(wit);
    expect(cookie.sameSite).toBe("Lax");
    expect(cookie.sameSiteRaw).toBe("Default");
    expect(cookieToWit(cookie).sameSite).toBe("Default");
  });

  test("derives hostOnly from the leading domain dot", () => {
    const parsed = parseStorageState({
      cookies: [
        {
          name: "domain",
          value: "1",
          domain: ".example.com",
          path: "/",
          expires: -1,
          httpOnly: false,
          secure: false,
          sameSite: "Lax",
        },
        {
          name: "host",
          value: "2",
          domain: "example.com",
          path: "/",
          expires: -1,
          httpOnly: false,
          secure: false,
          sameSite: "Lax",
        },
      ],
      origins: [],
    });
    expect(parsed.cookies[0]?.hostOnly).toBe(false);
    expect(parsed.cookies[1]?.hostOnly).toBe(true);
    expect(parsed.cookies[0]?.domain).toBe(".example.com");

    const wit = storageStateToWit(parsed);
    expect(wit.cookies[0]?.domain).toBe("example.com");
    expect(wit.cookies[1]?.domain).toBe("example.com");

    expect(cookieFromWit({ ...wit.cookies[0]!, domain: "example.com" }).domain).toBe(
      ".example.com",
    );
    expect(cookieFromWit({ ...wit.cookies[1]!, domain: ".example.com" }).domain).toBe(
      "example.com",
    );
  });

  test("accepts a Playwright state without indexedDB", () => {
    const parsed = parseStorageState({
      cookies: [],
      origins: [
        { origin: "https://example.com", localStorage: [{ name: "a", value: "b" }] },
      ],
    });
    expect(parsed.indexedDB).toBeUndefined();

    const wit = storageStateToWit(parsed);
    expect(wit.indexedDb).toEqual([]);
    expect(storageStateFromWit(wit).indexedDB).toEqual([]);
  });

  test("rejects invalid cookie fields with a path", () => {
    expect(() =>
      parseStorageState({
        cookies: [
          {
            name: "bad",
            value: "1",
            domain: "example.com",
            path: "/",
            expires: 1.5,
            httpOnly: false,
            secure: false,
            sameSite: "Lax",
          },
        ],
        origins: [],
      }),
    ).toThrow(StateConversionError);

    expect(() =>
      parseStorageState({
        cookies: [
          {
            name: "bad",
            value: "1",
            domain: "example.com",
            path: "/",
            expires: -1,
            httpOnly: false,
            secure: false,
            sameSite: "Sometimes",
          },
        ],
        origins: [],
      }),
    ).toThrow(StateConversionError);
  });
});

describe("tab state", () => {
  const tabState: TabState = {
    url: "https://example.com/next",
    history: [
      { tag: "remote", val: "https://example.com/" },
      { tag: "local", val: ['{"step":1}', "https://example.com/next"] },
    ],
    historyIndex: 1,
    sessionStorage: [
      {
        origin: "https://example.com",
        entries: [{ key: "flow", value: "checkout" }],
      },
    ],
  };

  test("round-trips history and session storage", () => {
    const wit = tabStateToWit(tabState);
    expect(wit.history).toEqual(tabState.history);
    expect(wit.sessionStorage[0]?.entries).toEqual([
      { key: '"flow"', value: '"checkout"' },
    ]);
    expect(tabStateFromWit(wit)).toEqual(tabState);
  });

  test("DOMString-encodes sessionStorage and decodes legacy fixtures", () => {
    const special = 'flow "next"\n\uD800';
    const state: TabState = {
      url: "https://example.com/",
      history: [{ tag: "remote", val: "https://example.com/" }],
      historyIndex: 0,
      sessionStorage: [
        {
          origin: "https://example.com",
          entries: [{ key: special, value: special }],
        },
      ],
    };

    const wit = tabStateToWit(state);
    expect(wit.sessionStorage[0]?.entries).toEqual([
      { key: JSON.stringify(special), value: JSON.stringify(special) },
    ]);
    expect(tabStateFromWit(wit)).toEqual(state);

    const legacy = tabStateFromWit({
      url: "https://example.com/",
      history: [{ tag: "remote", val: "https://example.com/" }],
      historyIndex: 0,
      sessionStorage: [
        {
          origin: "https://example.com",
          entries: [{ key: "flow", value: "checkout" }],
        },
      ],
    });
    expect(legacy.sessionStorage[0]?.entries).toEqual([
      { key: "flow", value: "checkout" },
    ]);
  });

  test("rejects an out-of-range history index", () => {
    expect(() =>
      parseTabState({
        url: "https://example.com/",
        history: [],
        historyIndex: 1,
        sessionStorage: [],
      }),
    ).toThrow(StateConversionError);

    expect(() =>
      parseTabState({
        url: "https://example.com/",
        history: [{ tag: "remote", val: "https://example.com/" }],
        historyIndex: 1,
        sessionStorage: [],
      }),
    ).toThrow(StateConversionError);
  });
});
