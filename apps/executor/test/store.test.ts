import { describe, test, expect, beforeEach, afterEach } from "vitest";

import { readFile } from "node:fs/promises";
import { DatabaseSync } from "node:sqlite";

import type { StorageCookie, StorageState, TabState } from "@tinybrowser/wasm";

import { appendLogs, cloneSession, configureSession, deleteSession, getSession, hasTab, listSessions, loadSession, loadSessionInfo, loadSnapshotState, readArtifact, readLogs, saveArtifact, saveSessionState, saveSnapshotState } from "../store.js";
import type { SessionProfile, SqlCursor, SqlLike, SqlReaderLike, SqlRow, SqlValue, StoredSnapshot } from "../store.js";

const migrationOne = await readFile(
  new URL("../migrations/0001_tinybrowser.sql", import.meta.url),
  "utf8",
);
const migrationTwo = await readFile(
  new URL("../migrations/0002_profiles_and_artifacts.sql", import.meta.url),
  "utf8",
);
const migrationThree = await readFile(
  new URL("../migrations/0003_device_scale_factor.sql", import.meta.url),
  "utf8",
);
const migrationSql = `${migrationOne}\n${migrationTwo}\n${migrationThree}`;

function toBinding(value: SqlValue): string | number | null | Uint8Array {
  return value instanceof ArrayBuffer ? new Uint8Array(value) : value;
}

function createCursor<Row extends SqlRow>(
  rows: Row[],
  columnNames: readonly string[],
  rowsWritten: number,
): SqlCursor<Row> {
  return {
    columnNames,
    rowsRead: rows.length,
    rowsWritten,
    toArray: () => rows,
    one: () => {
      const row = rows[0];
      if (rows.length !== 1 || row === undefined) {
        throw new Error(`expected one row, got ${rows.length}`);
      }
      return row;
    },
    [Symbol.iterator]: () => rows[Symbol.iterator](),
  };
}

function createSql(db: DatabaseSync): SqlLike {
  const exec = <Row extends SqlRow = SqlRow>(
    query: string,
    ...bindings: SqlValue[]
  ): SqlCursor<Row> => {
    const statement = db.prepare(query);
    const params = bindings.map(toBinding);
    const columnNames = statement.columns().map((column) => column.name);
    if (columnNames.length > 0) {
      const rows = statement.all(...params) as unknown as Row[];
      return createCursor(rows, columnNames, 0);
    }
    const info = statement.run(...params);
    return createCursor<Row>([], columnNames, Number(info.changes));
  };
  const reader: SqlReaderLike = { exec };
  return {
    exec,
    transaction<T>(work: (tx: SqlReaderLike) => T): T {
      db.exec("BEGIN");
      try {
        const result = work(reader);
        db.exec("COMMIT");
        return result;
      } catch (error) {
        db.exec("ROLLBACK");
        throw error;
      }
    },
  };
}

function cookie(
  name: string,
  domain: string,
  overrides: Partial<StorageCookie> = {},
): StorageCookie {
  return {
    name,
    value: `${name}-value`,
    domain,
    path: "/",
    expires: -1,
    httpOnly: false,
    secure: false,
    sameSite: "Lax",
    hostOnly: !domain.startsWith("."),
    ...overrides,
  };
}

function storageFixture(): StorageState {
  return {
    cookies: [
      cookie("sid", ".example.com", {
        value: "session-token",
        expires: 1_900_000_000,
        httpOnly: true,
        secure: true,
        sameSite: "Lax",
        partitionKey: "https://example.com",
      }),
      cookie("theme", "example.com", {
        value: "dark",
        path: "/app",
        sameSite: "Strict",
      }),
      cookie("legacy", "example.com", {
        value: "1",
        expires: 0,
        sameSite: "Lax",
        sameSiteRaw: "Default",
      }),
    ],
    origins: [
      {
        origin: "https://app.example.com",
        localStorage: [{ name: "token", value: "xyz" }],
      },
      {
        origin: "https://example.com",
        localStorage: [
          { name: "a", value: "1" },
          { name: "b", value: "2" },
        ],
      },
    ],
    indexedDB: [
      {
        origin: "https://example.com",
        entries: [
          { key: "db1", value: '{"v":1}' },
          { key: "db2", value: '{"v":2}' },
        ],
      },
    ],
  };
}

function emptyStorage(): StorageState {
  return { cookies: [], origins: [], indexedDB: [] };
}

function tabFixture(): TabState {
  return {
    url: "https://example.com/next",
    history: [
      { tag: "remote", val: "https://example.com/start" },
      {
        tag: "local",
        val: ["https://example.com/local", "<html><body>local</body></html>"],
      },
      { tag: "remote", val: "https://example.com/next" },
    ],
    historyIndex: 2,
    sessionStorage: [
      {
        origin: "https://app.example.com",
        entries: [{ key: "k3", value: "v3" }],
      },
      {
        origin: "https://example.com",
        entries: [
          { key: "k1", value: "v1" },
          { key: "k2", value: "v2" },
        ],
      },
    ],
  };
}

function profileFixture(): SessionProfile {
  return {
    label: "Login flow",
    userAgent: "TinyProfile/1.0",
    viewport: { width: 1024, height: 768, deviceScaleFactor: 2 },
    extraHeaders: [{ name: "X-Test", value: "yes" }],
    blockedUrls: ["https://ads.example/*"],
    initScripts: ["window.__init = true;"],
    dialogPolicy: "accept",
  };
}

function snapshotFixture(): StoredSnapshot {
  return {
    snapshotId: "snap-1",
    url: "https://example.com/",
    docGeneration: "7",
    refs: [
      {
        ref: "e1",
        role: "button",
        name: "Save",
        states: ["disabled"],
        frame: "0",
        node: "4",
        documentGeneration: "7",
        nth: 0,
        fingerprint: "button\u0000save\u00000\u0000\u0000disabled\u0000",
      },
    ],
    seenFingerprints: ["button\u0000save\u00000\u0000\u0000disabled\u0000"],
    createdAt: 1000,
  };
}

describe("store", () => {
  let db: DatabaseSync;
  let sql: SqlLike;

  beforeEach(() => {
    db = new DatabaseSync(":memory:");
    db.exec(migrationSql);
    sql = createSql(db);
  });

  afterEach(() => {
    db.close();
  });

  test("applies all migrations to real SQLite", () => {
    const tables = db
      .prepare(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'tb_%' ORDER BY name",
      )
      .all() as unknown as Array<{ name: string }>;
    expect(tables.map((row) => row.name)).toEqual([
      "tb_artifacts",
      "tb_cookies",
      "tb_indexed_db",
      "tb_local_storage",
      "tb_logs",
      "tb_session_storage",
      "tb_sessions",
      "tb_snapshots",
      "tb_tab_history",
      "tb_tabs",
    ]);

    const indexes = db
      .prepare(
        "SELECT name FROM sqlite_master WHERE type = 'index' AND name LIKE 'tb_%' ORDER BY name",
      )
      .all() as unknown as Array<{ name: string }>;
    expect(indexes.map((row) => row.name)).toEqual([
      "tb_artifacts_by_created",
      "tb_cookies_by_domain",
      "tb_indexed_db_by_origin",
      "tb_local_storage_by_origin",
      "tb_logs_by_session_tab",
      "tb_session_storage_by_tab",
      "tb_tab_history_by_tab",
      "tb_tabs_by_session",
    ]);

    const columns = db
      .prepare("PRAGMA table_info(tb_sessions)")
      .all() as unknown as Array<{ name: string }>;
    const names = columns.map((row) => row.name);
    for (const column of [
      "label",
      "viewport_width",
      "viewport_height",
      "device_scale_factor",
      "extra_headers_json",
      "blocked_urls_json",
      "init_scripts_json",
      "dialog_policy",
    ]) {
      expect(names).toContain(column);
    }
  });

  test("round-trips storageState, tabState, and session metadata", () => {
    const storageState = storageFixture();
    const tabState = tabFixture();

    const saved = saveSessionState(sql, {
      sessionId: "s1",
      userAgent: "TinyTest/1.0",
      storageState,
      tab: { tabId: "main", state: tabState },
      now: 1000,
    });
    expect(saved).toEqual({
      id: "s1",
      userAgent: "TinyTest/1.0",
      createdAt: 1000,
      updatedAt: 1000,
      profile: { userAgent: "TinyTest/1.0" },
    });

    const snapshot = loadSession(sql, "s1");
    expect(snapshot).not.toBeUndefined();
    if (snapshot === undefined) throw new Error("session missing");
    expect(snapshot.storageState).toEqual(storageState);
    expect(snapshot.tabs).toEqual([
      { tabId: "main", state: tabState, updatedAt: 1000 },
    ]);
    expect(hasTab(sql, "s1", "main")).toBe(true);
    expect(hasTab(sql, "s1", "missing")).toBe(false);

    const info = loadSessionInfo(sql, "s1");
    expect(info).not.toBeUndefined();
    if (info === undefined) throw new Error("session info missing");
    expect(info.profile).toEqual({ userAgent: "TinyTest/1.0" });
    expect(info.cookieCount).toBe(3);
    expect(info.localStorageOrigins).toEqual([
      "https://app.example.com",
      "https://example.com",
    ]);
    expect(info.indexedDbOrigins).toEqual(["https://example.com"]);
    expect(info.localStorageEntryCount).toBe(3);
    expect(info.indexedDbEntryCount).toBe(2);
    expect(info.tabs).toEqual([
      {
        tabId: "main",
        url: "https://example.com/next",
        historyIndex: 2,
        historyLength: 3,
        updatedAt: 1000,
      },
    ]);
  });

  test("replaces storage and history while keeping session identity", () => {
    saveSessionState(sql, {
      sessionId: "s1",
      userAgent: "TinyTest/1.0",
      storageState: storageFixture(),
      tab: { tabId: "main", state: tabFixture() },
      now: 1000,
    });

    const replacement: StorageState = {
      cookies: [cookie("only", "example.com")],
      origins: [
        {
          origin: "https://example.com",
          localStorage: [{ name: "only", value: "1" }],
        },
      ],
      indexedDB: [],
    };
    const replacementTab: TabState = {
      url: "https://example.com/only",
      history: [{ tag: "remote", val: "https://example.com/only" }],
      historyIndex: 0,
      sessionStorage: [],
    };

    saveSessionState(sql, {
      sessionId: "s1",
      storageState: replacement,
      tab: { tabId: "main", state: replacementTab },
      now: 2000,
    });

    const snapshot = loadSession(sql, "s1");
    expect(snapshot).not.toBeUndefined();
    if (snapshot === undefined) throw new Error("session missing");
    expect(snapshot.session).toEqual({
      id: "s1",
      userAgent: "TinyTest/1.0",
      createdAt: 1000,
      updatedAt: 2000,
      profile: { userAgent: "TinyTest/1.0" },
    });
    expect(snapshot.storageState).toEqual(replacement);
    expect(snapshot.tabs).toEqual([
      { tabId: "main", state: replacementTab, updatedAt: 2000 },
    ]);
  });

  test("updates one tab without deleting another tab", () => {
    saveSessionState(sql, {
      sessionId: "s1",
      storageState: storageFixture(),
      tab: { tabId: "main", state: tabFixture() },
      now: 1000,
    });

    const secondTab: TabState = {
      url: "https://second.example.com/",
      history: [{ tag: "remote", val: "https://second.example.com/" }],
      historyIndex: 0,
      sessionStorage: [
        {
          origin: "https://second.example.com",
          entries: [{ key: "second", value: "1" }],
        },
      ],
    };
    saveSessionState(sql, {
      sessionId: "s1",
      storageState: storageFixture(),
      tab: { tabId: "second", state: secondTab },
      now: 2000,
    });

    let snapshot = loadSession(sql, "s1");
    expect(snapshot).not.toBeUndefined();
    if (snapshot === undefined) throw new Error("session missing");
    expect(snapshot.tabs.map((tab) => tab.tabId)).toEqual(["main", "second"]);
    expect(snapshot.tabs[0]?.state).toEqual(tabFixture());
    expect(snapshot.tabs[1]?.state).toEqual(secondTab);

    const updatedMain: TabState = {
      ...tabFixture(),
      historyIndex: 1,
    };
    saveSessionState(sql, {
      sessionId: "s1",
      storageState: storageFixture(),
      tab: { tabId: "main", state: updatedMain },
      now: 3000,
    });

    snapshot = loadSession(sql, "s1");
    expect(snapshot).not.toBeUndefined();
    if (snapshot === undefined) throw new Error("session missing");
    expect(snapshot.tabs.map((tab) => tab.tabId)).toEqual(["main", "second"]);
    expect(snapshot.tabs[0]?.state).toEqual(updatedMain);
    expect(snapshot.tabs[1]?.state).toEqual(secondTab);
  });

  test("deletes a session and every row it owns", () => {
    saveSessionState(sql, {
      sessionId: "s1",
      storageState: storageFixture(),
      tab: { tabId: "main", state: tabFixture() },
      now: 1000,
    });

    const result = deleteSession(sql, "s1");
    expect(result).toEqual({
      deleted: true,
      cookies: 3,
      localStorage: 3,
      indexedDb: 2,
      tabs: 1,
      history: 3,
      sessionStorage: 3,
      snapshots: 0,
      logs: 0,
      artifacts: 0,
    });
    expect(getSession(sql, "s1")).toBeUndefined();
    expect(loadSession(sql, "s1")).toBeUndefined();

    expect(deleteSession(sql, "s1")).toEqual({
      deleted: false,
      cookies: 0,
      localStorage: 0,
      indexedDb: 0,
      tabs: 0,
      history: 0,
      sessionStorage: 0,
      snapshots: 0,
      logs: 0,
      artifacts: 0,
    });
  });

  test("keeps sessions isolated when several are written around each other", () => {
    const first: StorageState = {
      cookies: [cookie("shared", "one.test", { value: "one" })],
      origins: [
        {
          origin: "https://shared.test",
          localStorage: [{ name: "shared", value: "one" }],
        },
      ],
      indexedDB: [],
    };
    const second: StorageState = {
      cookies: [cookie("shared", "two.test", { value: "two" })],
      origins: [
        {
          origin: "https://shared.test",
          localStorage: [{ name: "shared", value: "two" }],
        },
      ],
      indexedDB: [],
    };
    const firstTab: TabState = {
      ...tabFixture(),
      url: "https://one.test/",
    };
    const secondTab: TabState = {
      ...tabFixture(),
      url: "https://two.test/",
    };

    saveSessionState(sql, {
      sessionId: "one",
      storageState: first,
      tab: { tabId: "main", state: firstTab },
      now: 1000,
    });
    saveSessionState(sql, {
      sessionId: "two",
      storageState: second,
      tab: { tabId: "main", state: secondTab },
      now: 2000,
    });

    expect(loadSession(sql, "one")?.storageState).toEqual(first);
    expect(loadSession(sql, "two")?.storageState).toEqual(second);
    expect(loadSession(sql, "one")?.tabs[0]?.state).toEqual(firstTab);
    expect(loadSession(sql, "two")?.tabs[0]?.state).toEqual(secondTab);

    const updatedFirst: StorageState = {
      cookies: [cookie("shared-updated", "one.test", { value: "one" })],
      origins: [],
      indexedDB: [],
    };
    saveSessionState(sql, {
      sessionId: "one",
      storageState: updatedFirst,
      tab: { tabId: "main", state: firstTab },
      now: 3000,
    });

    expect(loadSession(sql, "one")?.storageState).toEqual(updatedFirst);
    expect(loadSession(sql, "two")?.storageState).toEqual(second);

    deleteSession(sql, "two");
    expect(loadSession(sql, "one")?.storageState).toEqual(updatedFirst);
    expect(loadSession(sql, "two")).toBeUndefined();
  });

  test("rolls back a failed replacement", () => {
    saveSessionState(sql, {
      sessionId: "s1",
      userAgent: "TinyTest/1.0",
      storageState: storageFixture(),
      tab: { tabId: "main", state: tabFixture() },
      now: 1000,
    });
    const before = loadSession(sql, "s1");
    expect(before).not.toBeUndefined();

    const duplicate: StorageState = {
      cookies: [],
      origins: [
        {
          origin: "https://duplicate.test",
          localStorage: [
            { name: "same", value: "1" },
            { name: "same", value: "2" },
          ],
        },
      ],
      indexedDB: [],
    };

    expect(() =>
      saveSessionState(sql, {
        sessionId: "s1",
        storageState: duplicate,
        tab: { tabId: "main", state: tabFixture() },
        now: 2000,
      }),
    ).toThrow();

    expect(loadSession(sql, "s1")).toEqual(before);
  });

  test("configures, merges, and lists session profiles", () => {
    const configured = configureSession(sql, "profile", profileFixture());
    expect(configured.profile).toEqual(profileFixture());
    expect(configured.session.profile).toEqual(profileFixture());
    expect(configured.session.userAgent).toBe("TinyProfile/1.0");

    const merged = configureSession(sql, "profile", {
      label: "Renamed",
      viewport: { width: 1280, height: 720 },
    });
    expect(merged.profile).toEqual({
      ...profileFixture(),
      label: "Renamed",
      viewport: { width: 1280, height: 720, deviceScaleFactor: 2 },
    });

    saveSessionState(sql, {
      sessionId: "profile",
      storageState: storageFixture(),
      tab: { tabId: "main", state: tabFixture() },
      now: 2000,
    });
    expect(getSession(sql, "profile")?.profile).toEqual(merged.profile);

    saveSessionState(sql, {
      sessionId: "later",
      storageState: emptyStorage(),
      now: 1000,
    });
    const sessions = listSessions(sql);
    expect(sessions.map((session) => session.id)).toEqual(["profile", "later"]);
    expect(sessions[0]?.tabCount).toBe(1);
    expect(sessions[0]?.cookieCount).toBe(3);
    expect(sessions[0]?.profile).toEqual(merged.profile);
    expect(sessions[1]?.tabCount).toBe(0);
    expect(sessions[1]?.cookieCount).toBe(0);
    expect(sessions[1]?.profile).toEqual({});
    expect(listSessions(sql, 1).map((session) => session.id)).toEqual([
      "profile",
    ]);
    expect(listSessions(sql, 0).map((session) => session.id)).toEqual([
      "profile",
    ]);
    expect(listSessions(sql, 10_000)).toHaveLength(2);
  });

  test("rejects invalid profile settings", () => {
    expect(() =>
      configureSession(sql, "bad", { viewport: { width: 0, height: 720 } }),
    ).toThrow(/viewport width/);
    expect(() =>
      configureSession(sql, "bad", { viewport: { width: 800, height: 5000 } }),
    ).toThrow(/viewport height/);
    expect(() =>
      configureSession(sql, "bad", {
        viewport: { width: 800, height: 600, deviceScaleFactor: 0 },
      }),
    ).toThrow(/device scale factor/);
    expect(() =>
      configureSession(sql, "bad", {
        viewport: { width: 800, height: 600, deviceScaleFactor: Number.NaN },
      }),
    ).toThrow(/device scale factor/);
    expect(() =>
      configureSession(sql, "bad", {
        extraHeaders: [{ name: "   ", value: "x" }],
      }),
    ).toThrow(/header name/);
    expect(() =>
      configureSession(sql, "bad", {
        dialogPolicy: "prompt" as unknown as "dismiss",
      }),
    ).toThrow(/dialog policy/);
    expect(getSession(sql, "bad")).toBeUndefined();
  });

  test("clones profile and storage without touching the source", () => {
    saveSessionState(sql, {
      sessionId: "source",
      userAgent: "TinyClone/1.0",
      storageState: storageFixture(),
      tab: { tabId: "main", state: tabFixture() },
      now: 1000,
    });
    configureSession(sql, "source", {
      label: "Source",
      viewport: { width: 900, height: 700, deviceScaleFactor: 2 },
      extraHeaders: [{ name: "X-Clone", value: "1" }],
      blockedUrls: ["https://blocked.example/*"],
      initScripts: ["window.__clone = 1;"],
      dialogPolicy: "dismiss",
    });
    const sourceBefore = loadSession(sql, "source");
    expect(sourceBefore).not.toBeUndefined();

    const cloned = cloneSession(sql, "source", "target");
    expect(cloned.profile).toEqual({
      label: "Source",
      userAgent: "TinyClone/1.0",
      viewport: { width: 900, height: 700, deviceScaleFactor: 2 },
      extraHeaders: [{ name: "X-Clone", value: "1" }],
      blockedUrls: ["https://blocked.example/*"],
      initScripts: ["window.__clone = 1;"],
      dialogPolicy: "dismiss",
    });
    expect(loadSession(sql, "target")?.storageState).toEqual(storageFixture());
    expect(loadSession(sql, "target")?.tabs).toEqual(sourceBefore?.tabs);
    expect(loadSession(sql, "source")).toEqual(sourceBefore);

    expect(() => cloneSession(sql, "source", "target")).toThrow(
      /already exists/,
    );
    expect(() =>
      cloneSession(sql, "missing", "other"),
    ).toThrow(/session not found/);
    expect(() => cloneSession(sql, "source", "source")).toThrow(
      /must differ/,
    );

    const overwritten = cloneSession(sql, "source", "target", {
      overwrite: true,
    });
    expect(overwritten.profile).toEqual(cloned.profile);

    cloneSession(sql, "source", "storage-only", { includeTabs: false });
    expect(loadSession(sql, "storage-only")?.storageState).toEqual(
      storageFixture(),
    );
    expect(loadSession(sql, "storage-only")?.tabs).toEqual([]);
  });

  test("pages artifacts and prunes the oldest rows", () => {
    const saved = saveArtifact(sql, {
      sessionId: "s1",
      kind: "text",
      content: "abcdefghij",
    });
    expect(saved.totalChars).toBe(10);
    expect(saved.handle.length).toBeGreaterThan(0);

    const first = readArtifact(sql, saved.handle, 0, 4);
    expect(first).toEqual({
      handle: saved.handle,
      kind: "text",
      chunk: "abcd",
      offset: 0,
      nextOffset: 4,
      totalChars: 10,
      done: false,
    });
    const second = readArtifact(sql, saved.handle, 4, 4);
    expect(second?.chunk).toBe("efgh");
    expect(second?.nextOffset).toBe(8);
    const last = readArtifact(sql, saved.handle, 8, 4);
    expect(last?.chunk).toBe("ij");
    expect(last?.done).toBe(true);
    expect("nextOffset" in (last ?? {})).toBe(false);
    expect(readArtifact(sql, saved.handle, 99, 4)?.chunk).toBe("");
    expect(readArtifact(sql, "missing")).toBeUndefined();

    const handles: string[] = [];
    for (let index = 0; index < 70; index += 1) {
      handles.push(
        saveArtifact(sql, {
          sessionId: "s1",
          kind: "text",
          content: `artifact-${index}`,
        }).handle,
      );
    }
    expect(handles).toHaveLength(70);
    expect(readArtifact(sql, handles[0] ?? "")).toBeUndefined();
    expect(readArtifact(sql, handles[5] ?? "")).toBeUndefined();
    expect(readArtifact(sql, handles[6] ?? "")?.chunk).toBe("artifact-6");
    expect(readArtifact(sql, handles[69] ?? "")?.chunk).toBe("artifact-69");
    const count = db
      .prepare("SELECT COUNT(*) AS count FROM tb_artifacts")
      .get() as { count: number };
    expect(count.count).toBe(64);

    const unicode = saveArtifact(sql, {
      kind: "text",
      content: "é".repeat(1_000_000),
    });
    expect(unicode.totalChars).toBe(750_000);
    expect(readArtifact(sql, unicode.handle, 0, 5)?.chunk).toBe("ééééé");
  });

  test("saves and replaces snapshot diff state", () => {
    const snapshot = snapshotFixture();
    saveSnapshotState(sql, "s1", "main", snapshot);
    expect(loadSnapshotState(sql, "s1", "main")).toEqual(snapshot);
    expect(loadSnapshotState(sql, "s1", "other")).toBeUndefined();
    expect(loadSnapshotState(sql, "other", "main")).toBeUndefined();

    const replacement: StoredSnapshot = {
      ...snapshot,
      snapshotId: "snap-2",
      refs: [],
      seenFingerprints: ["next"],
      createdAt: 2000,
    };
    saveSnapshotState(sql, "s1", "main", replacement);
    expect(loadSnapshotState(sql, "s1", "main")).toEqual(replacement);
  });

  test("appends logs with grouping, redaction, and a bounded ring", () => {
    appendLogs(sql, "s1", "main", [
      { kind: "console", level: "log", text: "hello" },
      { kind: "console", level: "log", text: "hello" },
      { kind: "console", level: "log", text: "hello" },
      {
        kind: "network",
        level: "info",
        text: "GET /api\nCookie: session=abc\nSet-Cookie: id=1\nAuthorization: Bearer secret",
      },
      { kind: "console", level: "warn", text: "different" },
      { kind: "console", level: "log", text: "hello" },
    ]);

    const page = readLogs(sql, "s1", "main");
    expect(page.total).toBe(4);
    expect(page.entries.map((entry) => entry.count)).toEqual([3, 1, 1, 1]);
    const network = page.entries[1];
    expect(network?.kind).toBe("network");
    expect(network?.text).toContain("Cookie: [redacted]");
    expect(network?.text).toContain("Set-Cookie: [redacted]");
    expect(network?.text).toContain("Authorization: [redacted]");
    expect(network?.text).not.toContain("session=abc");
    expect(network?.text).not.toContain("secret");

    for (let index = 0; index < 250; index += 1) {
      appendLogs(sql, "s1", "main", [
        { kind: "pageerror", level: "error", text: `error-${index}` },
      ]);
    }
    const bounded = readLogs(sql, "s1", "main", { pageSize: 200 });
    expect(bounded.total).toBe(200);
    expect(bounded.entries[0]?.text).toBe("error-50");
    expect(bounded.entries[199]?.text).toBe("error-249");
  });

  test("reads logs with filters, pagination, and mark-read", () => {
    for (let index = 0; index < 5; index += 1) {
      appendLogs(sql, "s1", "main", [
        { kind: "console", level: "log", text: `entry-${index}` },
      ]);
    }
    appendLogs(sql, "s1", "main", [
      { kind: "pageerror", level: "error", text: "boom" },
    ]);

    const first = readLogs(sql, "s1", "main", {
      kind: "console",
      pageSize: 2,
      pageIndex: 0,
    });
    expect(first.total).toBe(5);
    expect(first.entries.map((entry) => entry.text)).toEqual([
      "entry-0",
      "entry-1",
    ]);
    expect(first.hasMore).toBe(true);

    const last = readLogs(sql, "s1", "main", {
      kind: "console",
      pageSize: 2,
      pageIndex: 2,
    });
    expect(last.entries.map((entry) => entry.text)).toEqual(["entry-4"]);
    expect(last.hasMore).toBe(false);

    expect(readLogs(sql, "s1", "main", { kind: "pageerror" }).total).toBe(1);

    const marked = readLogs(sql, "s1", "main", {
      pageSize: 10,
      markRead: true,
    });
    expect(marked.entries).toHaveLength(6);
    expect(marked.entries.every((entry) => entry.readAt !== null)).toBe(true);
    expect(readLogs(sql, "s1", "main", { unreadOnly: true }).total).toBe(0);
  });

  test("deletes snapshots, logs, and artifacts with the session", () => {
    saveSessionState(sql, {
      sessionId: "s1",
      storageState: storageFixture(),
      tab: { tabId: "main", state: tabFixture() },
      now: 1000,
    });
    saveSnapshotState(sql, "s1", "main", snapshotFixture());
    appendLogs(sql, "s1", "main", [
      { kind: "console", level: "log", text: "hello" },
    ]);
    saveArtifact(sql, { sessionId: "s1", kind: "text", content: "artifact" });
    saveArtifact(sql, { kind: "text", content: "global" });

    const result = deleteSession(sql, "s1");
    expect(result.snapshots).toBe(1);
    expect(result.logs).toBe(1);
    expect(result.artifacts).toBe(1);
    expect(loadSnapshotState(sql, "s1", "main")).toBeUndefined();
    expect(readLogs(sql, "s1", "main").total).toBe(0);
    const remaining = db
      .prepare("SELECT COUNT(*) AS count FROM tb_artifacts")
      .get() as { count: number };
    expect(remaining.count).toBe(1);
  });
});
