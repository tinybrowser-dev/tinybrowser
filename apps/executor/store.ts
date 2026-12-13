import type {
  HistoryEntry,
  IndexedDbOrigin,
  SameSitePolicy,
  StorageCookie,
  StorageEntry,
  StorageOrigin,
  StorageOriginEntry,
  StorageState,
  TabSessionStorageOrigin,
  TabState,
} from "@tinybrowser/wasm";

export type SqlValue = string | number | null | ArrayBuffer;

export interface SqlRow {
  readonly [column: string]: SqlValue;
}

export interface SqlCursor<Row extends SqlRow = SqlRow> {
  readonly columnNames: readonly string[];
  readonly rowsRead: number;
  readonly rowsWritten: number;
  toArray(): Row[];
  one(): Row;
  [Symbol.iterator](): Iterator<Row>;
}

export interface SqlReaderLike {
  exec<Row extends SqlRow = SqlRow>(
    query: string,
    ...bindings: SqlValue[]
  ): SqlCursor<Row>;
}

export interface SqlLike extends SqlReaderLike {
  transaction<T>(work: (tx: SqlReaderLike) => T): T;
}

export type DialogPolicy = "dismiss" | "accept";

interface SessionProfileHeader {
  readonly name: string;
  readonly value: string;
}

interface SessionViewport {
  readonly width: number;
  readonly height: number;
  readonly deviceScaleFactor?: number;
}

export interface SessionProfile {
  readonly label?: string;
  readonly userAgent?: string;
  readonly viewport?: SessionViewport;
  readonly extraHeaders?: ReadonlyArray<SessionProfileHeader>;
  readonly blockedUrls?: readonly string[];
  readonly initScripts?: readonly string[];
  readonly dialogPolicy?: DialogPolicy;
}

export interface StoredSession {
  readonly id: string;
  readonly userAgent: string | null;
  readonly createdAt: number;
  readonly updatedAt: number;
  readonly profile: SessionProfile;
}

export interface SessionSummary {
  readonly id: string;
  readonly createdAt: number;
  readonly updatedAt: number;
  readonly tabCount: number;
  readonly cookieCount: number;
  readonly profile: SessionProfile;
}

export interface TabSummary {
  readonly tabId: string;
  readonly url: string;
  readonly historyIndex: number;
  readonly historyLength: number;
  readonly updatedAt: number;
}

interface StoredTab {
  readonly tabId: string;
  readonly state: TabState;
  readonly updatedAt: number;
}

export interface SessionSnapshot {
  readonly session: StoredSession;
  readonly storageState: StorageState;
  readonly tabs: readonly StoredTab[];
}

export interface SessionInfo {
  readonly session: StoredSession;
  readonly profile: SessionProfile;
  readonly cookieCount: number;
  readonly localStorageOrigins: readonly string[];
  readonly indexedDbOrigins: readonly string[];
  readonly localStorageEntryCount: number;
  readonly indexedDbEntryCount: number;
  readonly tabs: readonly TabSummary[];
}

export interface SaveSessionInput {
  readonly sessionId: string;
  readonly storageState: StorageState;
  readonly tab?: {
    readonly tabId: string;
    readonly state: TabState;
  };
  readonly userAgent?: string;
  readonly now?: number;
}

export interface DeleteSessionResult {
  readonly deleted: boolean;
  readonly cookies: number;
  readonly localStorage: number;
  readonly indexedDb: number;
  readonly tabs: number;
  readonly history: number;
  readonly sessionStorage: number;
  readonly snapshots: number;
  readonly logs: number;
  readonly artifacts: number;
}

interface SessionRow extends SqlRow {
  readonly id: string;
  readonly user_agent: string | null;
  readonly label: string | null;
  readonly viewport_width: number | null;
  readonly viewport_height: number | null;
  readonly device_scale_factor: number | null;
  readonly extra_headers_json: string | null;
  readonly blocked_urls_json: string | null;
  readonly init_scripts_json: string | null;
  readonly dialog_policy: string | null;
  readonly created_at: number;
  readonly updated_at: number;
}

interface CookieRow extends SqlRow {
  readonly name: string;
  readonly value: string;
  readonly domain: string;
  readonly path: string;
  readonly expires: number;
  readonly http_only: number;
  readonly secure: number;
  readonly same_site: string;
  readonly host_only: number;
  readonly same_site_raw: string | null;
  readonly partition_key: string | null;
}

interface LocalStorageRow extends SqlRow {
  readonly origin: string;
  readonly name: string;
  readonly value: string;
}

interface IndexedDbRow extends SqlRow {
  readonly origin: string;
  readonly key: string;
  readonly value: string;
}

interface TabRow extends SqlRow {
  readonly tab_id: string;
  readonly url: string;
  readonly history_index: number;
  readonly updated_at: number;
}

interface TabSummaryRow extends TabRow {
  readonly history_length: number;
}

interface HistoryRow extends SqlRow {
  readonly kind: string;
  readonly url: string;
  readonly html: string | null;
}

interface SessionStorageRow extends SqlRow {
  readonly origin: string;
  readonly key: string;
  readonly value: string;
}

interface OriginRow extends SqlRow {
  readonly origin: string;
}

interface SessionSummaryRow extends SessionRow {
  readonly tab_count: number;
  readonly cookie_count: number;
}

interface ArtifactRow extends SqlRow {
  readonly id: string;
  readonly kind: string;
  readonly content: string;
}

interface SnapshotRow extends SqlRow {
  readonly snapshot_id: string;
  readonly url: string;
  readonly doc_generation: string;
  readonly refs_json: string;
  readonly seen_keys_json: string;
  readonly created_at: number;
}

interface LogRow extends SqlRow {
  readonly id: number;
  readonly kind: string;
  readonly level: string;
  readonly text: string;
  readonly count: number;
  readonly read_at: number | null;
  readonly created_at: number;
}

interface CountRow extends SqlRow {
  readonly count: number;
}

type CountableTable =
  | "tb_cookies"
  | "tb_local_storage"
  | "tb_indexed_db"
  | "tb_tabs"
  | "tb_tab_history"
  | "tb_session_storage"
  | "tb_snapshots"
  | "tb_logs"
  | "tb_artifacts";

function parseSameSite(value: string): SameSitePolicy {
  switch (value) {
    case "Strict":
    case "Lax":
    case "None":
      return value;
    default:
      throw new Error(`invalid cookie same-site: ${value}`);
  }
}

function parseSameSiteRaw(value: string | null): "Default" | undefined {
  if (value === null) return undefined;
  if (value === "Default") return "Default";
  throw new Error(`invalid raw cookie same-site: ${value}`);
}

function parseDialogPolicy(value: string): DialogPolicy {
  switch (value) {
    case "dismiss":
    case "accept":
      return value;
    default:
      throw new Error(`invalid dialog policy: ${value}`);
  }
}

function parseJsonArray(
  value: string,
  field: string,
): readonly unknown[] {
  let parsed: unknown;
  try {
    parsed = JSON.parse(value);
  } catch {
    throw new Error(`invalid ${field} JSON`);
  }
  if (!Array.isArray(parsed)) {
    throw new Error(`invalid ${field} JSON: expected an array`);
  }
  return parsed;
}

function parseStringArray(value: string, field: string): readonly string[] {
  return parseJsonArray(value, field).map((entry) => {
    if (typeof entry !== "string") {
      throw new Error(`invalid ${field} JSON: expected strings`);
    }
    return entry;
  });
}

function parseHeaders(value: string): ReadonlyArray<SessionProfileHeader> {
  return parseJsonArray(value, "extra headers").map((entry) => {
    if (
      entry === null ||
      typeof entry !== "object" ||
      !("name" in entry) ||
      !("value" in entry) ||
      typeof entry.name !== "string" ||
      typeof entry.value !== "string"
    ) {
      throw new Error("invalid extra headers JSON: expected name/value pairs");
    }
    return { name: entry.name, value: entry.value };
  });
}

function sessionProfile(row: SessionRow): SessionProfile {
  const hasViewport =
    row.viewport_width !== null && row.viewport_height !== null;
  return {
    ...(row.label === null ? {} : { label: row.label }),
    ...(row.user_agent === null ? {} : { userAgent: row.user_agent }),
    ...(hasViewport
      ? {
          viewport: {
            width: Number(row.viewport_width),
            height: Number(row.viewport_height),
            ...(row.device_scale_factor === null
              ? {}
              : { deviceScaleFactor: Number(row.device_scale_factor) }),
          },
        }
      : {}),
    ...(row.extra_headers_json === null
      ? {}
      : { extraHeaders: parseHeaders(row.extra_headers_json) }),
    ...(row.blocked_urls_json === null
      ? {}
      : {
          blockedUrls: parseStringArray(
            row.blocked_urls_json,
            "blocked urls",
          ),
        }),
    ...(row.init_scripts_json === null
      ? {}
      : {
          initScripts: parseStringArray(
            row.init_scripts_json,
            "init scripts",
          ),
        }),
    ...(row.dialog_policy === null
      ? {}
      : { dialogPolicy: parseDialogPolicy(row.dialog_policy) }),
  };
}

function storedSession(row: SessionRow): StoredSession {
  return {
    id: row.id,
    userAgent: row.user_agent,
    createdAt: row.created_at,
    updatedAt: row.updated_at,
    profile: sessionProfile(row),
  };
}

function readSession(
  sql: SqlReaderLike,
  sessionId: string,
): StoredSession | undefined {
  const rows = sql
    .exec<SessionRow>(
      "SELECT id, user_agent, label, viewport_width, viewport_height, device_scale_factor, extra_headers_json, blocked_urls_json, init_scripts_json, dialog_policy, created_at, updated_at FROM tb_sessions WHERE id = ?",
      sessionId,
    )
    .toArray();
  const row = rows[0];
  if (row === undefined) return undefined;
  return storedSession(row);
}

export function getSession(
  sql: SqlReaderLike,
  sessionId: string,
): StoredSession | undefined {
  return readSession(sql, sessionId);
}

export function loadStorageState(
  sql: SqlReaderLike,
  sessionId: string,
): StorageState {
  const cookies = sql
    .exec<CookieRow>(
      "SELECT name, value, domain, path, expires, http_only, secure, same_site, host_only, same_site_raw, partition_key FROM tb_cookies WHERE session_id = ? ORDER BY idx",
      sessionId,
    )
    .toArray()
    .map((row): StorageCookie => {
      const sameSiteRaw = parseSameSiteRaw(row.same_site_raw);
      return {
        name: row.name,
        value: row.value,
        domain: row.domain,
        path: row.path,
        expires: row.expires,
        httpOnly: row.http_only !== 0,
        secure: row.secure !== 0,
        sameSite: parseSameSite(row.same_site),
        hostOnly: row.host_only !== 0,
        ...(sameSiteRaw === undefined ? {} : { sameSiteRaw }),
        ...(row.partition_key === null
          ? {}
          : { partitionKey: row.partition_key }),
      };
    });

  const localStorageRows = sql
    .exec<LocalStorageRow>(
      "SELECT origin, name, value FROM tb_local_storage WHERE session_id = ? ORDER BY origin, name",
      sessionId,
    )
    .toArray();
  const origins: StorageOrigin[] = [];
  for (const row of localStorageRows) {
    const entry: StorageOriginEntry = { name: row.name, value: row.value };
    const last = origins[origins.length - 1];
    if (last !== undefined && last.origin === row.origin) {
      last.localStorage.push(entry);
    } else {
      origins.push({ origin: row.origin, localStorage: [entry] });
    }
  }

  const indexedDbRows = sql
    .exec<IndexedDbRow>(
      "SELECT origin, key, value FROM tb_indexed_db WHERE session_id = ? ORDER BY origin, key",
      sessionId,
    )
    .toArray();
  const indexedDB: IndexedDbOrigin[] = [];
  for (const row of indexedDbRows) {
    const entry: StorageEntry = { key: row.key, value: row.value };
    const last = indexedDB[indexedDB.length - 1];
    if (last !== undefined && last.origin === row.origin) {
      last.entries.push(entry);
    } else {
      indexedDB.push({ origin: row.origin, entries: [entry] });
    }
  }

  return { cookies, origins, indexedDB };
}

export function loadTabState(
  sql: SqlReaderLike,
  sessionId: string,
  tabId: string,
): TabState | undefined {
  const tabRows = sql
    .exec<TabRow>(
      "SELECT tab_id, url, history_index, updated_at FROM tb_tabs WHERE session_id = ? AND tab_id = ?",
      sessionId,
      tabId,
    )
    .toArray();
  const tab = tabRows[0];
  if (tab === undefined) return undefined;

  const history = sql
    .exec<HistoryRow>(
      "SELECT kind, url, html FROM tb_tab_history WHERE session_id = ? AND tab_id = ? ORDER BY idx",
      sessionId,
      tabId,
    )
    .toArray()
    .map((row): HistoryEntry => {
      switch (row.kind) {
        case "remote":
          return { tag: "remote", val: row.url };
        case "local":
          return { tag: "local", val: [row.url, row.html ?? ""] };
        default:
          throw new Error(`invalid tab history kind: ${row.kind}`);
      }
    });

  const sessionStorageRows = sql
    .exec<SessionStorageRow>(
      "SELECT origin, key, value FROM tb_session_storage WHERE session_id = ? AND tab_id = ? ORDER BY origin, key",
      sessionId,
      tabId,
    )
    .toArray();
  const sessionStorage: TabSessionStorageOrigin[] = [];
  for (const row of sessionStorageRows) {
    const entry: StorageEntry = { key: row.key, value: row.value };
    const last = sessionStorage[sessionStorage.length - 1];
    if (last !== undefined && last.origin === row.origin) {
      last.entries.push(entry);
    } else {
      sessionStorage.push({ origin: row.origin, entries: [entry] });
    }
  }

  return {
    url: tab.url,
    history,
    historyIndex: tab.history_index,
    sessionStorage,
  };
}

export function hasTab(
  sql: SqlReaderLike,
  sessionId: string,
  tabId: string,
): boolean {
  return (
    sql
      .exec(
        "SELECT 1 AS present FROM tb_tabs WHERE session_id = ? AND tab_id = ?",
        sessionId,
        tabId,
      )
      .toArray().length > 0
  );
}

export function listTabs(
  sql: SqlReaderLike,
  sessionId: string,
): TabSummary[] {
  return sql
    .exec<TabSummaryRow>(
      "SELECT t.tab_id, t.url, t.history_index, t.updated_at, (SELECT COUNT(*) FROM tb_tab_history h WHERE h.session_id = t.session_id AND h.tab_id = t.tab_id) AS history_length FROM tb_tabs t WHERE t.session_id = ? ORDER BY t.tab_id",
      sessionId,
    )
    .toArray()
    .map((row) => ({
      tabId: row.tab_id,
      url: row.url,
      historyIndex: row.history_index,
      historyLength: row.history_length,
      updatedAt: row.updated_at,
    }));
}

export function loadSession(
  sql: SqlReaderLike,
  sessionId: string,
): SessionSnapshot | undefined {
  const session = readSession(sql, sessionId);
  if (session === undefined) return undefined;

  const tabs: StoredTab[] = [];
  for (const summary of listTabs(sql, sessionId)) {
    const state = loadTabState(sql, sessionId, summary.tabId);
    if (state !== undefined) {
      tabs.push({
        tabId: summary.tabId,
        state,
        updatedAt: summary.updatedAt,
      });
    }
  }

  return {
    session,
    storageState: loadStorageState(sql, sessionId),
    tabs,
  };
}

function countRows(
  sql: SqlReaderLike,
  table: CountableTable,
  sessionId: string,
): number {
  return Number(
    sql
      .exec<CountRow>(`SELECT COUNT(*) AS count FROM ${table} WHERE session_id = ?`, sessionId)
      .one().count,
  );
}

export function loadSessionInfo(
  sql: SqlReaderLike,
  sessionId: string,
): SessionInfo | undefined {
  const session = readSession(sql, sessionId);
  if (session === undefined) return undefined;

  const localStorageOrigins = sql
    .exec<OriginRow>(
      "SELECT DISTINCT origin FROM tb_local_storage WHERE session_id = ? ORDER BY origin",
      sessionId,
    )
    .toArray()
    .map((row) => row.origin);
  const indexedDbOrigins = sql
    .exec<OriginRow>(
      "SELECT DISTINCT origin FROM tb_indexed_db WHERE session_id = ? ORDER BY origin",
      sessionId,
    )
    .toArray()
    .map((row) => row.origin);

  return {
    session,
    profile: session.profile,
    cookieCount: countRows(sql, "tb_cookies", sessionId),
    localStorageOrigins,
    indexedDbOrigins,
    localStorageEntryCount: countRows(sql, "tb_local_storage", sessionId),
    indexedDbEntryCount: countRows(sql, "tb_indexed_db", sessionId),
    tabs: listTabs(sql, sessionId),
  };
}

function replaceStorage(
  tx: SqlReaderLike,
  sessionId: string,
  state: StorageState,
): void {
  tx.exec("DELETE FROM tb_cookies WHERE session_id = ?", sessionId);
  tx.exec("DELETE FROM tb_local_storage WHERE session_id = ?", sessionId);
  tx.exec("DELETE FROM tb_indexed_db WHERE session_id = ?", sessionId);

  for (const [idx, cookie] of state.cookies.entries()) {
    tx.exec(
      "INSERT INTO tb_cookies (session_id, idx, name, value, domain, path, expires, http_only, secure, same_site, host_only, same_site_raw, partition_key) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
      sessionId,
      idx,
      cookie.name,
      cookie.value,
      cookie.domain,
      cookie.path,
      cookie.expires,
      cookie.httpOnly ? 1 : 0,
      cookie.secure ? 1 : 0,
      cookie.sameSite,
      (cookie.hostOnly ?? !cookie.domain.startsWith(".")) ? 1 : 0,
      cookie.sameSiteRaw ?? null,
      cookie.partitionKey ?? null,
    );
  }

  for (const origin of state.origins) {
    for (const entry of origin.localStorage) {
      tx.exec(
        "INSERT INTO tb_local_storage (session_id, origin, name, value) VALUES (?, ?, ?, ?)",
        sessionId,
        origin.origin,
        entry.name,
        entry.value,
      );
    }
  }

  for (const origin of state.indexedDB ?? []) {
    for (const entry of origin.entries) {
      tx.exec(
        "INSERT INTO tb_indexed_db (session_id, origin, key, value) VALUES (?, ?, ?, ?)",
        sessionId,
        origin.origin,
        entry.key,
        entry.value,
      );
    }
  }
}

function replaceTab(
  tx: SqlReaderLike,
  sessionId: string,
  tabId: string,
  state: TabState,
  now: number,
): void {
  tx.exec(
    "DELETE FROM tb_tabs WHERE session_id = ? AND tab_id = ?",
    sessionId,
    tabId,
  );
  tx.exec(
    "DELETE FROM tb_tab_history WHERE session_id = ? AND tab_id = ?",
    sessionId,
    tabId,
  );
  tx.exec(
    "DELETE FROM tb_session_storage WHERE session_id = ? AND tab_id = ?",
    sessionId,
    tabId,
  );

  tx.exec(
    "INSERT INTO tb_tabs (session_id, tab_id, url, history_index, updated_at) VALUES (?, ?, ?, ?, ?)",
    sessionId,
    tabId,
    state.url,
    state.historyIndex,
    now,
  );

  for (const [idx, entry] of state.history.entries()) {
    switch (entry.tag) {
      case "remote":
        tx.exec(
          "INSERT INTO tb_tab_history (session_id, tab_id, idx, kind, url, html) VALUES (?, ?, ?, ?, ?, ?)",
          sessionId,
          tabId,
          idx,
          "remote",
          entry.val,
          null,
        );
        break;
      case "local":
        tx.exec(
          "INSERT INTO tb_tab_history (session_id, tab_id, idx, kind, url, html) VALUES (?, ?, ?, ?, ?, ?)",
          sessionId,
          tabId,
          idx,
          "local",
          entry.val[0],
          entry.val[1],
        );
        break;
      default: {
        const exhaustive: never = entry;
        return exhaustive;
      }
    }
  }

  for (const origin of state.sessionStorage) {
    for (const entry of origin.entries) {
      tx.exec(
        "INSERT INTO tb_session_storage (session_id, tab_id, origin, key, value) VALUES (?, ?, ?, ?, ?)",
        sessionId,
        tabId,
        origin.origin,
        entry.key,
        entry.value,
      );
    }
  }
}

export function saveSessionState(
  sql: SqlLike,
  input: SaveSessionInput,
): StoredSession {
  const now = input.now ?? Date.now();
  return sql.transaction((tx) => {
    const existing = readSession(tx, input.sessionId);
    if (existing === undefined) {
      tx.exec(
        "INSERT INTO tb_sessions (id, user_agent, created_at, updated_at) VALUES (?, ?, ?, ?)",
        input.sessionId,
        input.userAgent ?? null,
        now,
        now,
      );
    } else {
      tx.exec(
        "UPDATE tb_sessions SET user_agent = COALESCE(?, user_agent), updated_at = ? WHERE id = ?",
        input.userAgent ?? null,
        now,
        input.sessionId,
      );
    }

    replaceStorage(tx, input.sessionId, input.storageState);
    if (input.tab !== undefined) {
      replaceTab(tx, input.sessionId, input.tab.tabId, input.tab.state, now);
    }

    const saved = readSession(tx, input.sessionId);
    if (saved === undefined) {
      throw new Error(`session ${input.sessionId} was not saved`);
    }
    return saved;
  });
}

function clearSessionRows(tx: SqlReaderLike, sessionId: string): void {
  tx.exec("DELETE FROM tb_cookies WHERE session_id = ?", sessionId);
  tx.exec("DELETE FROM tb_local_storage WHERE session_id = ?", sessionId);
  tx.exec("DELETE FROM tb_indexed_db WHERE session_id = ?", sessionId);
  tx.exec("DELETE FROM tb_tab_history WHERE session_id = ?", sessionId);
  tx.exec("DELETE FROM tb_session_storage WHERE session_id = ?", sessionId);
  tx.exec("DELETE FROM tb_tabs WHERE session_id = ?", sessionId);
  tx.exec("DELETE FROM tb_snapshots WHERE session_id = ?", sessionId);
  tx.exec("DELETE FROM tb_logs WHERE session_id = ?", sessionId);
  tx.exec("DELETE FROM tb_artifacts WHERE session_id = ?", sessionId);
  tx.exec("DELETE FROM tb_sessions WHERE id = ?", sessionId);
}

export function deleteSession(
  sql: SqlLike,
  sessionId: string,
): DeleteSessionResult {
  return sql.transaction((tx) => {
    const session = readSession(tx, sessionId);
    if (session === undefined) {
      return {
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
      };
    }

    const result: DeleteSessionResult = {
      deleted: true,
      cookies: countRows(tx, "tb_cookies", sessionId),
      localStorage: countRows(tx, "tb_local_storage", sessionId),
      indexedDb: countRows(tx, "tb_indexed_db", sessionId),
      tabs: countRows(tx, "tb_tabs", sessionId),
      history: countRows(tx, "tb_tab_history", sessionId),
      sessionStorage: countRows(tx, "tb_session_storage", sessionId),
      snapshots: countRows(tx, "tb_snapshots", sessionId),
      logs: countRows(tx, "tb_logs", sessionId),
      artifacts: countRows(tx, "tb_artifacts", sessionId),
    };

    clearSessionRows(tx, sessionId);

    return result;
  });
}

const MAX_VIEWPORT_DIMENSION = 4096;
const MAX_SESSION_LIST = 200;
const ARTIFACT_MAX_BYTES = 1_500_000;
const ARTIFACT_RETENTION = 64;
const ARTIFACT_DEFAULT_PAGE = 20_000;
const LOG_RETENTION = 200;
const LOG_DEFAULT_PAGE_SIZE = 50;

export interface CloneSessionOptions {
  readonly includeTabs?: boolean;
  readonly overwrite?: boolean;
}

function validateViewport(
  viewport: SessionViewport,
  previousDeviceScaleFactor: number | undefined,
): SessionViewport {
  if (
    !Number.isInteger(viewport.width) ||
    viewport.width < 1 ||
    viewport.width > MAX_VIEWPORT_DIMENSION
  ) {
    throw new Error(
      `viewport width must be an integer between 1 and ${MAX_VIEWPORT_DIMENSION}, got ${viewport.width}`,
    );
  }
  if (
    !Number.isInteger(viewport.height) ||
    viewport.height < 1 ||
    viewport.height > MAX_VIEWPORT_DIMENSION
  ) {
    throw new Error(
      `viewport height must be an integer between 1 and ${MAX_VIEWPORT_DIMENSION}, got ${viewport.height}`,
    );
  }
  const deviceScaleFactor =
    viewport.deviceScaleFactor ?? previousDeviceScaleFactor;
  if (
    deviceScaleFactor !== undefined &&
    (!Number.isFinite(deviceScaleFactor) || deviceScaleFactor <= 0)
  ) {
    throw new Error(
      `viewport device scale factor must be a positive number, got ${deviceScaleFactor}`,
    );
  }
  return {
    width: viewport.width,
    height: viewport.height,
    ...(deviceScaleFactor === undefined ? {} : { deviceScaleFactor }),
  };
}

function validateHeaders(
  headers: ReadonlyArray<SessionProfileHeader>,
): ReadonlyArray<SessionProfileHeader> {
  return headers.map((header) => {
    if (header.name.trim().length === 0) {
      throw new Error("header name must not be empty");
    }
    return { name: header.name, value: header.value };
  });
}

function mergeProfile(
  existing: SessionProfile | undefined,
  input: SessionProfile,
): SessionProfile {
  const profile: {
    label?: string;
    userAgent?: string;
    viewport?: SessionViewport;
    extraHeaders?: ReadonlyArray<SessionProfileHeader>;
    blockedUrls?: readonly string[];
    initScripts?: readonly string[];
    dialogPolicy?: DialogPolicy;
  } = {};
  const label = input.label === undefined ? existing?.label : input.label;
  if (label !== undefined) profile.label = label;
  const userAgent =
    input.userAgent === undefined ? existing?.userAgent : input.userAgent;
  if (userAgent !== undefined) profile.userAgent = userAgent;
  const viewport =
    input.viewport === undefined
      ? existing?.viewport
      : validateViewport(
          input.viewport,
          existing?.viewport?.deviceScaleFactor,
        );
  if (viewport !== undefined) profile.viewport = viewport;
  const extraHeaders =
    input.extraHeaders === undefined
      ? existing?.extraHeaders
      : validateHeaders(input.extraHeaders);
  if (extraHeaders !== undefined) profile.extraHeaders = extraHeaders;
  const blockedUrls =
    input.blockedUrls === undefined ? existing?.blockedUrls : input.blockedUrls;
  if (blockedUrls !== undefined) profile.blockedUrls = blockedUrls;
  const initScripts =
    input.initScripts === undefined ? existing?.initScripts : input.initScripts;
  if (initScripts !== undefined) profile.initScripts = initScripts;
  const dialogPolicy =
    input.dialogPolicy === undefined
      ? existing?.dialogPolicy
      : parseDialogPolicy(input.dialogPolicy);
  if (dialogPolicy !== undefined) profile.dialogPolicy = dialogPolicy;
  return profile;
}

interface ProfileColumns {
  readonly userAgent: string | null;
  readonly label: string | null;
  readonly viewportWidth: number | null;
  readonly viewportHeight: number | null;
  readonly deviceScaleFactor: number | null;
  readonly extraHeadersJson: string | null;
  readonly blockedUrlsJson: string | null;
  readonly initScriptsJson: string | null;
  readonly dialogPolicy: string | null;
}

function profileColumns(profile: SessionProfile): ProfileColumns {
  return {
    userAgent: profile.userAgent ?? null,
    label: profile.label ?? null,
    viewportWidth: profile.viewport?.width ?? null,
    viewportHeight: profile.viewport?.height ?? null,
    deviceScaleFactor: profile.viewport?.deviceScaleFactor ?? null,
    extraHeadersJson:
      profile.extraHeaders === undefined
        ? null
        : JSON.stringify(profile.extraHeaders),
    blockedUrlsJson:
      profile.blockedUrls === undefined
        ? null
        : JSON.stringify(profile.blockedUrls),
    initScriptsJson:
      profile.initScripts === undefined
        ? null
        : JSON.stringify(profile.initScripts),
    dialogPolicy: profile.dialogPolicy ?? null,
  };
}

export function listSessions(
  sql: SqlReaderLike,
  limit = 50,
): SessionSummary[] {
  const size = Number.isFinite(limit)
    ? Math.min(Math.max(Math.trunc(limit), 1), MAX_SESSION_LIST)
    : 50;
  return sql
    .exec<SessionSummaryRow>(
      "SELECT s.id, s.user_agent, s.label, s.viewport_width, s.viewport_height, s.device_scale_factor, s.extra_headers_json, s.blocked_urls_json, s.init_scripts_json, s.dialog_policy, s.created_at, s.updated_at, (SELECT COUNT(*) FROM tb_tabs t WHERE t.session_id = s.id) AS tab_count, (SELECT COUNT(*) FROM tb_cookies c WHERE c.session_id = s.id) AS cookie_count FROM tb_sessions s ORDER BY s.updated_at DESC, s.id ASC LIMIT ?",
      size,
    )
    .toArray()
    .map((row) => {
      const session = storedSession(row);
      return {
        id: session.id,
        createdAt: session.createdAt,
        updatedAt: session.updatedAt,
        tabCount: Number(row.tab_count),
        cookieCount: Number(row.cookie_count),
        profile: session.profile,
      };
    });
}

export function configureSession(
  sql: SqlLike,
  sessionId: string,
  profile: SessionProfile,
): SessionInfo {
  if (sessionId.length === 0) {
    throw new Error("session id must not be empty");
  }
  const now = Date.now();
  return sql.transaction((tx) => {
    const existing = readSession(tx, sessionId);
    const merged = mergeProfile(existing?.profile, profile);
    const columns = profileColumns(merged);
    if (existing === undefined) {
      tx.exec(
        "INSERT INTO tb_sessions (id, user_agent, label, viewport_width, viewport_height, device_scale_factor, extra_headers_json, blocked_urls_json, init_scripts_json, dialog_policy, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        sessionId,
        columns.userAgent,
        columns.label,
        columns.viewportWidth,
        columns.viewportHeight,
        columns.deviceScaleFactor,
        columns.extraHeadersJson,
        columns.blockedUrlsJson,
        columns.initScriptsJson,
        columns.dialogPolicy,
        now,
        now,
      );
    } else {
      tx.exec(
        "UPDATE tb_sessions SET user_agent = ?, label = ?, viewport_width = ?, viewport_height = ?, device_scale_factor = ?, extra_headers_json = ?, blocked_urls_json = ?, init_scripts_json = ?, dialog_policy = ?, updated_at = ? WHERE id = ?",
        columns.userAgent,
        columns.label,
        columns.viewportWidth,
        columns.viewportHeight,
        columns.deviceScaleFactor,
        columns.extraHeadersJson,
        columns.blockedUrlsJson,
        columns.initScriptsJson,
        columns.dialogPolicy,
        now,
        sessionId,
      );
    }

    const info = loadSessionInfo(tx, sessionId);
    if (info === undefined) {
      throw new Error(`session ${sessionId} was not saved`);
    }
    return info;
  });
}

export function cloneSession(
  sql: SqlLike,
  sourceSessionId: string,
  targetSessionId: string,
  options: CloneSessionOptions = {},
): SessionInfo {
  if (sourceSessionId === targetSessionId) {
    throw new Error("clone target must differ from the source session");
  }
  return sql.transaction((tx) => {
    const source = readSession(tx, sourceSessionId);
    if (source === undefined) {
      throw new Error(`session not found: ${sourceSessionId}`);
    }
    const target = readSession(tx, targetSessionId);
    if (target !== undefined) {
      if (options.overwrite !== true) {
        throw new Error(`session already exists: ${targetSessionId}`);
      }
      clearSessionRows(tx, targetSessionId);
    }

    const now = Date.now();
    tx.exec(
      "INSERT INTO tb_sessions (id, user_agent, label, viewport_width, viewport_height, device_scale_factor, extra_headers_json, blocked_urls_json, init_scripts_json, dialog_policy, created_at, updated_at) SELECT ?, user_agent, label, viewport_width, viewport_height, device_scale_factor, extra_headers_json, blocked_urls_json, init_scripts_json, dialog_policy, ?, ? FROM tb_sessions WHERE id = ?",
      targetSessionId,
      now,
      now,
      sourceSessionId,
    );
    tx.exec(
      "INSERT INTO tb_cookies (session_id, idx, name, value, domain, path, expires, http_only, secure, same_site, host_only, same_site_raw, partition_key) SELECT ?, idx, name, value, domain, path, expires, http_only, secure, same_site, host_only, same_site_raw, partition_key FROM tb_cookies WHERE session_id = ? ORDER BY idx",
      targetSessionId,
      sourceSessionId,
    );
    tx.exec(
      "INSERT INTO tb_local_storage (session_id, origin, name, value) SELECT ?, origin, name, value FROM tb_local_storage WHERE session_id = ? ORDER BY origin, name",
      targetSessionId,
      sourceSessionId,
    );
    tx.exec(
      "INSERT INTO tb_indexed_db (session_id, origin, key, value) SELECT ?, origin, key, value FROM tb_indexed_db WHERE session_id = ? ORDER BY origin, key",
      targetSessionId,
      sourceSessionId,
    );

    if (options.includeTabs !== false) {
      tx.exec(
        "INSERT INTO tb_tabs (session_id, tab_id, url, history_index, updated_at) SELECT ?, tab_id, url, history_index, updated_at FROM tb_tabs WHERE session_id = ? ORDER BY tab_id",
        targetSessionId,
        sourceSessionId,
      );
      tx.exec(
        "INSERT INTO tb_tab_history (session_id, tab_id, idx, kind, url, html) SELECT ?, tab_id, idx, kind, url, html FROM tb_tab_history WHERE session_id = ? ORDER BY tab_id, idx",
        targetSessionId,
        sourceSessionId,
      );
      tx.exec(
        "INSERT INTO tb_session_storage (session_id, tab_id, origin, key, value) SELECT ?, tab_id, origin, key, value FROM tb_session_storage WHERE session_id = ? ORDER BY tab_id, origin, key",
        targetSessionId,
        sourceSessionId,
      );
    }

    const info = loadSessionInfo(tx, targetSessionId);
    if (info === undefined) {
      throw new Error(`session ${targetSessionId} was not saved`);
    }
    return info;
  });
}

export interface SaveArtifactInput {
  readonly sessionId?: string;
  readonly kind: string;
  readonly content: string;
}

export interface SavedArtifact {
  readonly handle: string;
  readonly totalChars: number;
}

export interface ArtifactChunk {
  readonly handle: string;
  readonly kind: string;
  readonly chunk: string;
  readonly offset: number;
  readonly nextOffset?: number;
  readonly totalChars: number;
  readonly done: boolean;
}

function truncateArtifactContent(content: string): string {
  if (content.length * 4 <= ARTIFACT_MAX_BYTES) return content;
  let bytes = 0;
  let index = 0;
  while (index < content.length) {
    const code = content.charCodeAt(index);
    let width: number;
    if (code < 0x80) width = 1;
    else if (code < 0x800) width = 2;
    else if (code >= 0xd800 && code <= 0xdbff) {
      width = 4;
      index += 1;
    } else width = 3;
    if (bytes + width > ARTIFACT_MAX_BYTES) break;
    bytes += width;
    index += 1;
  }
  return content.slice(0, index);
}

export function saveArtifact(
  sql: SqlLike,
  input: SaveArtifactInput,
): SavedArtifact {
  const content = truncateArtifactContent(input.content);
  const handle = crypto.randomUUID();
  const now = Date.now();
  return sql.transaction((tx) => {
    tx.exec(
      "INSERT INTO tb_artifacts (id, session_id, kind, content, created_at) VALUES (?, ?, ?, ?, ?)",
      handle,
      input.sessionId ?? null,
      input.kind,
      content,
      now,
    );
    tx.exec(
      "DELETE FROM tb_artifacts WHERE rowid NOT IN (SELECT rowid FROM tb_artifacts ORDER BY created_at DESC, rowid DESC LIMIT ?)",
      ARTIFACT_RETENTION,
    );
    return { handle, totalChars: content.length };
  });
}

export function readArtifact(
  sql: SqlReaderLike,
  handle: string,
  offset = 0,
  limit = ARTIFACT_DEFAULT_PAGE,
): ArtifactChunk | undefined {
  const row = sql
    .exec<ArtifactRow>(
      "SELECT id, kind, content FROM tb_artifacts WHERE id = ?",
      handle,
    )
    .toArray()[0];
  if (row === undefined) return undefined;
  const totalChars = row.content.length;
  const start = Number.isFinite(offset)
    ? Math.min(Math.max(Math.trunc(offset), 0), totalChars)
    : 0;
  const size = Number.isFinite(limit)
    ? Math.min(Math.max(Math.trunc(limit), 1), ARTIFACT_MAX_BYTES)
    : ARTIFACT_DEFAULT_PAGE;
  const chunk = row.content.slice(start, start + size);
  const nextOffset = start + chunk.length;
  const done = nextOffset >= totalChars;
  return {
    handle: row.id,
    kind: row.kind,
    chunk,
    offset: start,
    ...(done ? {} : { nextOffset }),
    totalChars,
    done,
  };
}

export interface StoredRefEntry {
  readonly ref: string;
  readonly role: string;
  readonly name?: string;
  readonly value?: string;
  readonly states: string[];
  readonly frame: string;
  readonly node: string;
  readonly documentGeneration: string;
  readonly nth: number;
  readonly fingerprint: string;
}

export interface StoredSnapshot {
  readonly snapshotId: string;
  readonly url: string;
  readonly docGeneration: string;
  readonly refs: StoredRefEntry[];
  readonly seenFingerprints: string[];
  readonly createdAt: number;
}

function asRecord(value: unknown, field: string): Record<string, unknown> {
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    throw new Error(`invalid ${field} JSON: expected an object`);
  }
  return value as Record<string, unknown>;
}

function requiredString(
  record: Record<string, unknown>,
  key: string,
  field: string,
): string {
  const value = record[key];
  if (typeof value !== "string") {
    throw new Error(`invalid ${field} JSON: ${key} must be a string`);
  }
  return value;
}

function optionalString(
  record: Record<string, unknown>,
  key: string,
  field: string,
): string | undefined {
  const value = record[key];
  if (value === undefined) return undefined;
  if (typeof value !== "string") {
    throw new Error(`invalid ${field} JSON: ${key} must be a string`);
  }
  return value;
}

function requiredNumber(
  record: Record<string, unknown>,
  key: string,
  field: string,
): number {
  const value = record[key];
  if (typeof value !== "number" || !Number.isInteger(value)) {
    throw new Error(`invalid ${field} JSON: ${key} must be an integer`);
  }
  return value;
}

function requiredStringArray(
  record: Record<string, unknown>,
  key: string,
  field: string,
): string[] {
  const value = record[key];
  if (!Array.isArray(value)) {
    throw new Error(`invalid ${field} JSON: ${key} must be an array`);
  }
  return value.map((entry) => {
    if (typeof entry !== "string") {
      throw new Error(`invalid ${field} JSON: ${key} must contain strings`);
    }
    return entry;
  });
}

function parseRefEntry(value: unknown): StoredRefEntry {
  const record = asRecord(value, "snapshot ref");
  const name = optionalString(record, "name", "snapshot ref");
  const storedValue = optionalString(record, "value", "snapshot ref");
  return {
    ref: requiredString(record, "ref", "snapshot ref"),
    role: requiredString(record, "role", "snapshot ref"),
    ...(name === undefined ? {} : { name }),
    ...(storedValue === undefined ? {} : { value: storedValue }),
    states: requiredStringArray(record, "states", "snapshot ref"),
    frame: requiredString(record, "frame", "snapshot ref"),
    node: requiredString(record, "node", "snapshot ref"),
    documentGeneration: requiredString(
      record,
      "documentGeneration",
      "snapshot ref",
    ),
    nth: requiredNumber(record, "nth", "snapshot ref"),
    fingerprint: requiredString(record, "fingerprint", "snapshot ref"),
  };
}

export function saveSnapshotState(
  sql: SqlLike,
  sessionId: string,
  tabId: string,
  snapshot: StoredSnapshot,
): void {
  sql.transaction((tx) => {
    tx.exec(
      "INSERT OR REPLACE INTO tb_snapshots (session_id, tab_id, snapshot_id, url, doc_generation, refs_json, seen_keys_json, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
      sessionId,
      tabId,
      snapshot.snapshotId,
      snapshot.url,
      snapshot.docGeneration,
      JSON.stringify(snapshot.refs),
      JSON.stringify(snapshot.seenFingerprints),
      snapshot.createdAt,
    );
  });
}

export function loadSnapshotState(
  sql: SqlReaderLike,
  sessionId: string,
  tabId: string,
): StoredSnapshot | undefined {
  const row = sql
    .exec<SnapshotRow>(
      "SELECT snapshot_id, url, doc_generation, refs_json, seen_keys_json, created_at FROM tb_snapshots WHERE session_id = ? AND tab_id = ?",
      sessionId,
      tabId,
    )
    .toArray()[0];
  if (row === undefined) return undefined;
  const refs = parseJsonArray(row.refs_json, "snapshot refs").map(parseRefEntry);
  const seenFingerprints = [
    ...parseStringArray(row.seen_keys_json, "snapshot seen keys"),
  ];
  return {
    snapshotId: row.snapshot_id,
    url: row.url,
    docGeneration: row.doc_generation,
    refs,
    seenFingerprints,
    createdAt: row.created_at,
  };
}

export type LogKind = "console" | "pageerror" | "network";

export interface LogEntryInput {
  readonly kind: LogKind;
  readonly level: string;
  readonly text: string;
}

export interface StoredLogEntry {
  readonly id: number;
  readonly kind: LogKind;
  readonly level: string;
  readonly text: string;
  readonly count: number;
  readonly readAt: number | null;
  readonly createdAt: number;
}

export interface ReadLogsOptions {
  readonly kind?: LogKind;
  readonly unreadOnly?: boolean;
  readonly markRead?: boolean;
  readonly pageSize?: number;
  readonly pageIndex?: number;
}

export interface LogPage {
  readonly entries: StoredLogEntry[];
  readonly total: number;
  readonly pageIndex: number;
  readonly pageSize: number;
  readonly hasMore: boolean;
}

function parseLogKind(value: string): LogKind {
  switch (value) {
    case "console":
    case "pageerror":
    case "network":
      return value;
    default:
      throw new Error(`invalid log kind: ${value}`);
  }
}

function redactHeaderValues(text: string): string {
  return text.replace(
    /\b(cookie|set-cookie|authorization)([ \t]*:[ \t]*)([^\r\n]*)/gi,
    (_match: string, name: string, separator: string) =>
      `${name}${separator}[redacted]`,
  );
}

function storedLogEntry(row: LogRow): StoredLogEntry {
  return {
    id: Number(row.id),
    kind: parseLogKind(row.kind),
    level: row.level,
    text: row.text,
    count: Number(row.count),
    readAt: row.read_at === null ? null : Number(row.read_at),
    createdAt: Number(row.created_at),
  };
}

export function appendLogs(
  sql: SqlLike,
  sessionId: string,
  tabId: string,
  entries: readonly LogEntryInput[],
): void {
  if (entries.length === 0) return;
  const now = Date.now();
  sql.transaction((tx) => {
    for (const entry of entries) {
      const text = redactHeaderValues(entry.text);
      if (entry.kind === "console") {
        const last = tx
          .exec<LogRow>(
            "SELECT id, kind, level, text, count, read_at, created_at FROM tb_logs WHERE session_id = ? AND tab_id = ? ORDER BY id DESC LIMIT 1",
            sessionId,
            tabId,
          )
          .toArray()[0];
        if (
          last !== undefined &&
          last.kind === "console" &&
          last.level === entry.level &&
          last.text === text
        ) {
          tx.exec(
            "UPDATE tb_logs SET count = count + 1, read_at = NULL WHERE id = ?",
            last.id,
          );
          continue;
        }
      }
      tx.exec(
        "INSERT INTO tb_logs (session_id, tab_id, kind, level, text, count, read_at, created_at) VALUES (?, ?, ?, ?, ?, 1, NULL, ?)",
        sessionId,
        tabId,
        entry.kind,
        entry.level,
        text,
        now,
      );
    }
    tx.exec(
      "DELETE FROM tb_logs WHERE session_id = ? AND tab_id = ? AND id NOT IN (SELECT id FROM tb_logs WHERE session_id = ? AND tab_id = ? ORDER BY id DESC LIMIT ?)",
      sessionId,
      tabId,
      sessionId,
      tabId,
      LOG_RETENTION,
    );
  });
}

export function readLogs(
  sql: SqlLike,
  sessionId: string,
  tabId: string,
  options: ReadLogsOptions = {},
): LogPage {
  const pageSize = Number.isFinite(options.pageSize ?? LOG_DEFAULT_PAGE_SIZE)
    ? Math.min(
        Math.max(Math.trunc(options.pageSize ?? LOG_DEFAULT_PAGE_SIZE), 1),
        LOG_RETENTION,
      )
    : LOG_DEFAULT_PAGE_SIZE;
  const pageIndex = Number.isFinite(options.pageIndex ?? 0)
    ? Math.max(Math.trunc(options.pageIndex ?? 0), 0)
    : 0;
  const filters: string[] = ["session_id = ?", "tab_id = ?"];
  const bindings: SqlValue[] = [sessionId, tabId];
  if (options.kind !== undefined) {
    filters.push("kind = ?");
    bindings.push(parseLogKind(options.kind));
  }
  if (options.unreadOnly === true) filters.push("read_at IS NULL");
  const where = filters.join(" AND ");
  return sql.transaction((tx) => {
    const total = Number(
      tx
        .exec<CountRow>(
          `SELECT COUNT(*) AS count FROM tb_logs WHERE ${where}`,
          ...bindings,
        )
        .one().count,
    );
    const rows = tx
      .exec<LogRow>(
        `SELECT id, kind, level, text, count, read_at, created_at FROM tb_logs WHERE ${where} ORDER BY id ASC LIMIT ? OFFSET ?`,
        ...bindings,
        pageSize,
        pageIndex * pageSize,
      )
      .toArray();
    let entries = rows.map(storedLogEntry);
    if (options.markRead === true && entries.length > 0) {
      const now = Date.now();
      for (const entry of entries) {
        tx.exec("UPDATE tb_logs SET read_at = ? WHERE id = ?", now, entry.id);
      }
      entries = entries.map((entry) => ({ ...entry, readAt: now }));
    }
    return {
      entries,
      total,
      pageIndex,
      pageSize,
      hasMore: pageIndex * pageSize + entries.length < total,
    };
  });
}
