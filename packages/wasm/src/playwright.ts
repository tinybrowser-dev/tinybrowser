import type {
  UserContext,
  BrowserTab,
  CreateUserContextOptions,
  IdleOptions,
  NavigationOptions,
  TinyBrowser,
} from "./driver.js";
import {
  ariaSnapshot,
  axFlag,
  axIntegerProperty,
  axNodeText,
  axTristate,
  handleKey,
  matchesTextSpec,
  normalizeRole,
  sameHandle,
} from "./playwright-ax.js";
import { mapKeyToWebDriver, parseKeyChord } from "./playwright-keys.js";
import {
  compileLocatorScript,
  parseSelector,
  toTextMatchSpec,
} from "./playwright-selectors.js";
import type {
  FilterStepOptions,
  LocatorOperation,
  LocatorStep,
  RoleStepOptions,
  TextMatchSpec,
} from "./playwright-selectors.js";
import { DomNodeError } from "./types.js";
import type {
  AxNode,
  ContentSize,
  FetchHeader,
  FrameEvent,
  FrameInfo,
  NavigationResponse,
  NavigationResult,
  NodeHandle,
  NodeState,
  PromptOutcome,
  SameSitePolicy,
  ScreenshotClip,
  ScreenshotRequest,
  StepResult,
  StorageCookie,
  StorageState,
  UploadFile,
  WaitUntil,
} from "./types.js";

const DEFAULT_TIMEOUT_MS = 30_000;
const DEFAULT_NAVIGATION_TIMEOUT_MS = 30_000;
const DEFAULT_TEST_ID_ATTRIBUTE = "data-testid";
const DEFAULT_VIEWPORT: ViewportSize = { width: 1280, height: 720 };
const DEFAULT_DEVICE_SCALE_FACTOR = 1;

function validateDeviceScaleFactor(value: number): number {
  if (!Number.isFinite(value) || value <= 0) {
    throw new PlaywrightError("deviceScaleFactor must be a positive number");
  }
  return value;
}

const AUTO_WAIT_INTERVAL_MS = 25;
const SETTLE_INTERVAL_MS = 10;
const EVALUATE_POLL_INTERVAL_MS = 10;
const RETRYABLE_LOCATOR_KINDS: ReadonlySet<string> = new Set<string>([
  "missing",
  "hidden",
  "disabled",
  "zero-box",
]);

type MouseButton = "left" | "middle" | "right";

interface SelectOptionDescriptor {
  value?: string;
  label?: string;
  index?: number;
}

interface PointerTarget {
  x: number;
  y: number;
  width: number;
  height: number;
  cx: number;
  cy: number;
  checked: boolean;
  tag: string;
  type: string;
}

interface InspectValue {
  tag: string;
  type: string;
  visible: boolean;
  enabled: boolean;
  checked: boolean;
  value: string | null;
  textContent: string;
  innerText: string;
  innerHTML: string;
  box: BoundingBox | null;
}

type LocatorOutcome =
  | { ok: true; value: unknown }
  | { ok: false; kind: string; message: string; count?: number };

type EvaluateOutcome =
  | { state: "done"; value: unknown }
  | { state: "pending" }
  | { state: "error"; message: string; name: string };

interface PageTimeoutOptions {
  timeout?: number;
  signal?: AbortSignal;
}

let evaluateSequence = 0;

function nextEvaluateId(): string {
  evaluateSequence += 1;
  return `tb-eval-${evaluateSequence}`;
}

function nowMs(): number {
  return performance.now();
}

export class PlaywrightError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "PlaywrightError";
  }
}

export class PlaywrightTimeoutError extends PlaywrightError {
  constructor(message: string) {
    super(message);
    this.name = "PlaywrightTimeoutError";
  }
}

export class PlaywrightNavigationError extends PlaywrightError {
  readonly result: NavigationResult;

  constructor(message: string, result: NavigationResult) {
    super(message);
    this.name = "PlaywrightNavigationError";
    this.result = result;
  }
}

export class PlaywrightStrictModeError extends PlaywrightError {
  readonly count: number;

  constructor(message: string, count: number) {
    super(message);
    this.name = "PlaywrightStrictModeError";
    this.count = count;
  }
}

export interface ViewportSize {
  width: number;
  height: number;
}

export interface CreatePlaywrightOptions {
  defaultTimeoutMs?: number;
  defaultNavigationTimeoutMs?: number;
  testIdAttribute?: string;
  defaultViewport?: ViewportSize | null;
  readFile?: (path: string) => Promise<string>;
}

export interface PlaywrightContextOptions {
  userAgent?: string;
  timezoneId?: string;
  storageState?: StorageState;
  viewport?: ViewportSize | null;
  deviceScaleFactor?: number;
}

export interface PlaywrightGotoOptions {
  waitUntil?: WaitUntil;
  timeout?: number;
  signal?: AbortSignal;
}

export type PlaywrightModifier =
  | "Alt"
  | "Control"
  | "ControlOrMeta"
  | "Meta"
  | "Shift";

export interface PlaywrightActionOptions {
  timeout?: number;
  force?: boolean;
  signal?: AbortSignal;
  modifiers?: readonly PlaywrightModifier[];
}

export interface PlaywrightClickOptions extends PlaywrightActionOptions {
  button?: "left" | "middle" | "right";
  clickCount?: number;
}

export interface PlaywrightWaitForOptions {
  state?: "attached" | "detached" | "visible" | "hidden";
  timeout?: number;
  signal?: AbortSignal;
}

export interface PlaywrightScreenshotOptions {
  type?: "png" | "jpeg";
  quality?: number;
  clip?: ScreenshotClip;
  fullPage?: boolean;
  omitBackground?: boolean;
  timeout?: number;
}

export interface PlaywrightRoleOptions {
  name?: string | RegExp;
  exact?: boolean;
  checked?: boolean;
  disabled?: boolean;
  selected?: boolean;
  pressed?: boolean;
  expanded?: boolean;
  level?: number;
  includeHidden?: boolean;
}

export interface FilePayload {
  name: string;
  mimeType: string;
  buffer: Uint8Array;
  lastModified?: number;
}

export type FilePayloads = FilePayload | readonly FilePayload[] | readonly [];

export interface PlaywrightKeyboardOptions {
  modifiers?: readonly PlaywrightModifier[];
  delay?: number;
}

export interface PlaywrightMouseOptions {
  button?: "left" | "middle" | "right";
  modifiers?: readonly PlaywrightModifier[];
}

export interface PlaywrightInitScript {
  path?: string;
  content?: string;
}

export interface PlaywrightDisposable {
  dispose(): Promise<void>;
}

export interface PlaywrightTextOptions {
  exact?: boolean;
}

export interface PlaywrightFilterOptions {
  hasText?: string | RegExp;
  hasNotText?: string | RegExp;
  has?: PlaywrightLocator;
  hasNot?: PlaywrightLocator;
}

export type SelectOptionInput =
  | string
  | { value?: string; label?: string; index?: number }
  | readonly (string | { value?: string; label?: string; index?: number })[];

export interface BoundingBox {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface AddCookieInput {
  name: string;
  value: string;
  url?: string;
  domain?: string;
  path?: string;
  expires?: number;
  httpOnly?: boolean;
  secure?: boolean;
  sameSite?: SameSitePolicy;
}

export class PlaywrightResponse {
  readonly result: NavigationResult;
  readonly #response: NavigationResponse;

  constructor(response: NavigationResponse, result: NavigationResult) {
    this.#response = {
      url: response.url,
      status: response.status,
      headers: response.headers.map((header) => ({
        name: header.name,
        value: header.value,
      })),
    };
    this.result = result;
  }

  url(): string {
    return this.#response.url;
  }

  status(): number {
    return this.#response.status;
  }

  ok(): boolean {
    return this.#response.status >= 200 && this.#response.status <= 299;
  }

  headers(): Record<string, string> {
    const grouped = new Map<string, string[]>();
    for (const header of this.#response.headers) {
      const name = header.name.toLowerCase();
      const values = grouped.get(name);
      if (values === undefined) grouped.set(name, [header.value]);
      else values.push(header.value);
    }
    const record: Record<string, string> = {};
    for (const [name, values] of grouped) {
      record[name] = values.join(name === "set-cookie" ? "\n" : ", ");
    }
    return record;
  }

  allHeaders(): FetchHeader[] {
    return this.#response.headers.map((header) => ({
      name: header.name,
      value: header.value,
    }));
  }

  headerValue(name: string): string | null {
    return this.headers()[name.toLowerCase()] ?? null;
  }
}

function serializeInitScript(
  script: string | ((arg?: unknown) => unknown),
  arg?: unknown,
): string {
  if (typeof script === "string") return script;
  return `(${script.toString()})(${JSON.stringify(arg)})`;
}

async function initScriptSource(
  script: string | ((arg?: unknown) => unknown) | PlaywrightInitScript,
  arg: unknown,
  readFile: ((path: string) => Promise<string>) | undefined,
): Promise<string> {
  if (typeof script === "string" || typeof script === "function") {
    return serializeInitScript(script, arg);
  }
  if (script.content !== undefined) return script.content;
  if (script.path !== undefined) {
    if (readFile === undefined) {
      throw new PlaywrightError(
        "addInitScript({ path }) requires a readFile option",
      );
    }
    return readFile(script.path);
  }
  throw new PlaywrightError(
    "Either path or content property must be present",
  );
}

function bindingKey(name: string): string {
  return `__tb_binding_${name}`;
}

function toFetchHeaders(headers: Record<string, string>): FetchHeader[] {
  return Object.entries(headers).map(([name, value]) => ({ name, value }));
}

function toUploadFiles(files: FilePayloads): UploadFile[] {
  if (!Array.isArray(files)) {
    return [toUploadFile(files as FilePayload)];
  }
  return (files as readonly FilePayload[]).map(toUploadFile);
}

function toUploadFile(file: FilePayload): UploadFile {
  return {
    name: file.name,
    data: file.buffer,
    mimeType: file.mimeType,
    lastModified: BigInt(file.lastModified ?? Date.now()),
  };
}

function cookieKey(cookie: StorageCookie): string {
  return `${cookie.domain}\n${cookie.path}\n${cookie.name}`;
}

function defaultCookiePath(pathname: string): string {
  if (pathname === "" || !pathname.startsWith("/")) return "/";
  const separator = pathname.lastIndexOf("/");
  return separator <= 0 ? "/" : pathname.slice(0, separator);
}

function pathMatches(requestPath: string, cookiePath: string): boolean {
  if (cookiePath === "/") return requestPath.startsWith("/");
  if (requestPath === cookiePath) return true;
  if (!requestPath.startsWith(cookiePath)) return false;
  return cookiePath.endsWith("/") || requestPath.charAt(cookiePath.length) === "/";
}

function cookieMatchesUrl(cookie: StorageCookie, rawUrl: string): boolean {
  const url = new URL(rawUrl);
  const host = url.hostname.toLowerCase();
  const domain = cookie.domain.toLowerCase();
  const hostOnly = cookie.hostOnly ?? !domain.startsWith(".");
  const base = domain.startsWith(".") ? domain.slice(1) : domain;
  const domainMatches = hostOnly
    ? host === base
    : host === base || host.endsWith(`.${base}`);
  if (!domainMatches) return false;
  if (!pathMatches(url.pathname, cookie.path)) return false;
  if (cookie.secure && url.protocol !== "https:" && url.protocol !== "wss:") {
    return false;
  }
  return true;
}

function toStorageCookie(input: AddCookieInput): StorageCookie {
  let domain = input.domain;
  let path = input.path;
  if (input.url !== undefined) {
    const url = new URL(input.url);
    if (domain === undefined) domain = url.hostname;
    if (path === undefined) path = defaultCookiePath(url.pathname);
  }
  if (domain === undefined || domain.length === 0) {
    throw new PlaywrightError("cookie requires a domain or a url");
  }
  return {
    name: input.name,
    value: input.value,
    domain,
    path: path ?? "/",
    expires: input.expires ?? -1,
    httpOnly: input.httpOnly ?? false,
    secure: input.secure ?? false,
    sameSite: input.sameSite ?? "Lax",
    hostOnly: !domain.startsWith("."),
  };
}

function textSpecLabel(spec: TextMatchSpec): string {
  return spec.kind === "string"
    ? spec.value
    : `/${spec.source}/${spec.flags}`;
}

function stepLabel(step: LocatorStep): string {
  switch (step.kind) {
    case "css":
      return step.selector;
    case "role":
      return `role=${step.role}`;
    case "text":
      return `text=${textSpecLabel(step.text)}`;
    case "label":
      return `label=${textSpecLabel(step.text)}`;
    case "placeholder":
      return `placeholder=${textSpecLabel(step.text)}`;
    case "alt":
      return `alt=${textSpecLabel(step.text)}`;
    case "title":
      return `title=${textSpecLabel(step.text)}`;
    case "testid":
      return `testid=${textSpecLabel(step.testId)}`;
    case "nth":
      return `nth=${step.index}`;
    case "filter":
      return "filter";
    default: {
      const exhaustive: never = step;
      return exhaustive;
    }
  }
}

function describeSteps(steps: readonly LocatorStep[]): string {
  return steps.map(stepLabel).join(" >> ");
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function expectRecord(value: unknown, what: string): Record<string, unknown> {
  if (!isRecord(value)) {
    throw new PlaywrightError(`locator: malformed ${what} result`);
  }
  return value;
}

function expectNumber(record: Record<string, unknown>, key: string): number {
  const value = record[key];
  if (typeof value !== "number") {
    throw new PlaywrightError(`locator: malformed ${key}`);
  }
  return value;
}

function expectString(record: Record<string, unknown>, key: string): string {
  const value = record[key];
  if (typeof value !== "string") {
    throw new PlaywrightError(`locator: malformed ${key}`);
  }
  return value;
}

function expectBoolean(record: Record<string, unknown>, key: string): boolean {
  const value = record[key];
  if (typeof value !== "boolean") {
    throw new PlaywrightError(`locator: malformed ${key}`);
  }
  return value;
}

function expectBox(value: unknown): BoundingBox | null {
  if (value === null || value === undefined) return null;
  const record = expectRecord(value, "box");
  return {
    x: expectNumber(record, "x"),
    y: expectNumber(record, "y"),
    width: expectNumber(record, "width"),
    height: expectNumber(record, "height"),
  };
}

function pointerTarget(value: unknown): PointerTarget {
  const record = expectRecord(value, "pointer");
  return {
    x: expectNumber(record, "x"),
    y: expectNumber(record, "y"),
    width: expectNumber(record, "width"),
    height: expectNumber(record, "height"),
    cx: expectNumber(record, "cx"),
    cy: expectNumber(record, "cy"),
    checked: expectBoolean(record, "checked"),
    tag: expectString(record, "tag"),
    type: expectString(record, "type"),
  };
}

function inspectValue(value: unknown): InspectValue {
  const record = expectRecord(value, "inspect");
  const rawValue = record.value;
  return {
    tag: expectString(record, "tag"),
    type: expectString(record, "type"),
    visible: expectBoolean(record, "visible"),
    enabled: expectBoolean(record, "enabled"),
    checked: expectBoolean(record, "checked"),
    value: typeof rawValue === "string" ? rawValue : null,
    textContent: expectString(record, "textContent"),
    innerText: expectString(record, "innerText"),
    innerHTML: expectString(record, "innerHTML"),
    box: expectBox(record.box),
  };
}

function numberValue(value: unknown): number {
  if (typeof value !== "number") {
    throw new PlaywrightError("locator: malformed count");
  }
  return value;
}

function stringArray(value: unknown): string[] {
  if (!Array.isArray(value)) {
    throw new PlaywrightError("locator: malformed string list");
  }
  const result: string[] = [];
  for (const item of value) {
    if (typeof item !== "string") {
      throw new PlaywrightError("locator: malformed string list");
    }
    result.push(item);
  }
  return result;
}

function parseLocatorOutcome(value: unknown): LocatorOutcome {
  const record = expectRecord(value, "locator");
  if (record.ok === true) return { ok: true, value: record.value };
  const kind = typeof record.kind === "string" ? record.kind : "error";
  const message =
    typeof record.message === "string" ? record.message : "locator failed";
  const count = typeof record.count === "number" ? record.count : undefined;
  return count === undefined
    ? { ok: false, kind, message }
    : { ok: false, kind, message, count };
}

function locatorError(
  steps: readonly LocatorStep[],
  outcome: { ok: false; kind: string; message: string; count?: number },
): PlaywrightError {
  const message = `locator ${describeSteps(steps)}: ${outcome.message}`;
  if (outcome.kind === "strict") {
    return new PlaywrightStrictModeError(message, outcome.count ?? 0);
  }
  return new PlaywrightError(message);
}

function parseEvaluateOutcome(raw: string): EvaluateOutcome {
  const record = expectRecord(JSON.parse(raw), "evaluate");
  if (record.state === "pending") return { state: "pending" };
  if (record.state === "error") {
    return {
      state: "error",
      message:
        typeof record.message === "string"
          ? record.message
          : "evaluate failed in the page",
      name: typeof record.name === "string" ? record.name : "Error",
    };
  }
  if (record.state === "done") return { state: "done", value: record.value };
  throw new PlaywrightError("evaluate: malformed page result");
}

function evaluatePageError(outcome: {
  message: string;
  name: string;
}): Error {
  const error = new Error(outcome.message);
  error.name = outcome.name;
  return error;
}

function buildEvaluateScript(
  call: string,
  argLiteral: string,
  id: string,
): string {
  return `(() => {
const slot = (globalThis.__tbPwEval = globalThis.__tbPwEval || Object.create(null));
const id = ${JSON.stringify(id)};
const arg = ${argLiteral};
const settle = function (value) {
  if (value === undefined) return { state: "done" };
  try {
    return { state: "done", value: JSON.parse(JSON.stringify(value)) };
  } catch (error) {
    return {
      state: "error",
      message: "evaluate result is not serializable",
      name: "Error",
    };
  }
};
const fail = function (error) {
  const message =
    error && error.message !== undefined ? String(error.message) : String(error);
  const name = error && error.name !== undefined ? String(error.name) : "Error";
  return { state: "error", message: message, name: name };
};
try {
  const result = ${call};
  if (result && typeof result.then === "function") {
    result.then(
      function (value) { slot[id] = settle(value); },
      function (error) { slot[id] = fail(error); }
    );
    return JSON.stringify({ state: "pending", id: id });
  }
  return JSON.stringify(settle(result));
} catch (error) {
  return JSON.stringify(fail(error));
}
})()`;
}

function buildEvaluatePollScript(id: string): string {
  return `(() => {
const slot = globalThis.__tbPwEval;
if (!slot) return JSON.stringify({ state: "pending" });
const id = ${JSON.stringify(id)};
const entry = slot[id];
if (entry === undefined) return JSON.stringify({ state: "pending" });
delete slot[id];
return JSON.stringify(entry);
})()`;
}

function isSelectOptionDescriptor(
  value: unknown,
): value is SelectOptionDescriptor {
  if (!isRecord(value)) return false;
  if (value.value !== undefined && typeof value.value !== "string") return false;
  if (value.label !== undefined && typeof value.label !== "string") return false;
  if (value.index !== undefined && typeof value.index !== "number") return false;
  return true;
}

function selectOptionList(
  values: SelectOptionInput,
): (string | SelectOptionDescriptor)[] {
  const candidate: unknown = values;
  if (typeof candidate === "string") return [candidate];
  if (Array.isArray(candidate)) {
    const list: (string | SelectOptionDescriptor)[] = [];
    for (const item of candidate) {
      if (typeof item === "string") {
        list.push(item);
      } else if (isSelectOptionDescriptor(item)) {
        list.push({ ...item });
      } else {
        throw new PlaywrightError("selectOption: invalid option descriptor");
      }
    }
    return list;
  }
  if (isSelectOptionDescriptor(candidate)) return [{ ...candidate }];
  throw new PlaywrightError("selectOption: invalid option descriptor");
}

function normalizeSelectOptions(
  values: SelectOptionInput,
): SelectOptionDescriptor[] {
  return selectOptionList(values).map((item) =>
    typeof item === "string" ? { value: item } : { ...item },
  );
}

function mouseButtonCode(button: MouseButton | undefined): number {
  switch (button) {
    case "right":
      return 2;
    case "middle":
      return 1;
    case "left":
    case undefined:
      return 0;
    default: {
      const exhaustive: never = button;
      return exhaustive;
    }
  }
}

function roleStepOptions(
  options: PlaywrightRoleOptions | undefined,
): RoleStepOptions {
  const result: RoleStepOptions = {};
  if (options?.name !== undefined) {
    result.name = toTextMatchSpec(options.name, options.exact ?? false);
  }
  if (options?.checked !== undefined) result.checked = options.checked;
  if (options?.disabled !== undefined) result.disabled = options.disabled;
  if (options?.selected !== undefined) result.selected = options.selected;
  if (options?.pressed !== undefined) result.pressed = options.pressed;
  if (options?.expanded !== undefined) result.expanded = options.expanded;
  if (options?.level !== undefined) result.level = options.level;
  if (options?.includeHidden !== undefined) {
    result.includeHidden = options.includeHidden;
  }
  return result;
}

function modifierMask(
  modifiers: readonly PlaywrightModifier[] | undefined,
): number {
  let mask = 0;
  for (const modifier of modifiers ?? []) {
    switch (modifier) {
      case "Alt":
        mask |= 1;
        break;
      case "Control":
      case "ControlOrMeta":
        mask |= 2;
        break;
      case "Meta":
        mask |= 4;
        break;
      case "Shift":
        mask |= 8;
        break;
      default: {
        const exhaustive: never = modifier;
        return exhaustive;
      }
    }
  }
  return mask;
}

function delay(milliseconds: number): Promise<void> {
  if (milliseconds <= 0) return Promise.resolve();
  return new Promise((resolve) => { setTimeout(resolve, milliseconds); });
}

class RetryableLocatorError extends PlaywrightError {
  readonly kind: string;

  constructor(kind: string, message: string) {
    super(message);
    this.name = "RetryableLocatorError";
    this.kind = kind;
  }
}

function isRetryableDomError(error: unknown): boolean {
  return (
    error instanceof DomNodeError &&
    (error.code === "stale" || error.code === "missing")
  );
}

function dedupeHandles(handles: readonly NodeHandle[]): NodeHandle[] {
  const seen = new Set<string>();
  const result: NodeHandle[] = [];
  for (const handle of handles) {
    const key = handleKey(handle);
    if (seen.has(key)) continue;
    seen.add(key);
    result.push(handle);
  }
  return result;
}

function roleNodeMatches(
  node: AxNode,
  role: string,
  options: RoleStepOptions | undefined,
): boolean {
  if (normalizeRole(node.role) !== normalizeRole(role)) return false;
  if (node.ignored && options?.includeHidden !== true) return false;
  if (
    options?.name !== undefined &&
    !matchesTextSpec(options.name, node.name ?? "")
  ) {
    return false;
  }
  if (
    options?.level !== undefined &&
    axIntegerProperty(node, "level") !== options.level
  ) {
    return false;
  }
  if (
    options?.checked !== undefined &&
    axTristate(node, "checked") !== (options.checked ? "true" : "false")
  ) {
    return false;
  }
  if (
    options?.selected !== undefined &&
    axTristate(node, "selected") !== (options.selected ? "true" : "false")
  ) {
    return false;
  }
  if (
    options?.pressed !== undefined &&
    axTristate(node, "pressed") !== (options.pressed ? "true" : "false")
  ) {
    return false;
  }
  if (
    options?.expanded !== undefined &&
    axTristate(node, "expanded") !== (options.expanded ? "true" : "false")
  ) {
    return false;
  }
  if (
    options?.disabled !== undefined &&
    axFlag(node, "disabled") !== options.disabled
  ) {
    return false;
  }
  return true;
}

function roleHandles(
  tab: BrowserTab,
  scope: NodeHandle | undefined,
  step: { role: string; options?: RoleStepOptions },
): NodeHandle[] {
  const tree = tab.getFullAXTree({
    ...(scope === undefined ? {} : { root: scope }),
    includeIgnored: step.options?.includeHidden ?? false,
    includeText: false,
    includeFrames: false,
    maxNodes: 0,
  });
  const handles: NodeHandle[] = [];
  for (const node of tree.nodes) {
    if (scope !== undefined && sameHandle(node.handle, scope)) continue;
    if (roleNodeMatches(node, step.role, step.options)) {
      handles.push(node.handle);
    }
  }
  return handles;
}

function nodeAttribute(
  tab: BrowserTab,
  handle: NodeHandle,
  name: string,
): string | undefined {
  const lower = name.toLowerCase();
  for (const [key, value] of tab.nodeAttributes(handle)) {
    if (key.toLowerCase() === lower) return value;
  }
  return undefined;
}

function attributeHandles(
  tab: BrowserTab,
  scope: NodeHandle | undefined,
  name: string,
  spec: TextMatchSpec,
): NodeHandle[] {
  const handles: NodeHandle[] = [];
  for (const handle of tab.querySelectorAll("*", scope)) {
    const value = nodeAttribute(tab, handle, name);
    if (value !== undefined && matchesTextSpec(spec, value)) {
      handles.push(handle);
    }
  }
  return handles;
}

function textHandles(
  tab: BrowserTab,
  scope: NodeHandle | undefined,
  spec: TextMatchSpec,
): NodeHandle[] {
  const tree = tab.getFullAXTree({
    ...(scope === undefined ? {} : { root: scope }),
    includeIgnored: false,
    includeText: true,
    includeFrames: false,
    maxNodes: 0,
  });
  const handles: NodeHandle[] = [];
  for (const node of tree.nodes) {
    if (normalizeRole(node.role) !== "statictext") continue;
    if (!matchesTextSpec(spec, node.name ?? "")) continue;
    if (node.parent === undefined) continue;
    handles.push(node.parent);
  }
  return handles;
}

const LABEL_ROLES: ReadonlySet<string> = new Set<string>([
  "textbox",
  "searchbox",
  "combobox",
  "listbox",
  "checkbox",
  "radio",
  "spinbutton",
  "slider",
  "meter",
  "progressbar",
  "output",
  "button",
]);

function labelHandles(
  tab: BrowserTab,
  scope: NodeHandle | undefined,
  spec: TextMatchSpec,
): NodeHandle[] {
  const tree = tab.getFullAXTree({
    ...(scope === undefined ? {} : { root: scope }),
    includeIgnored: false,
    includeText: false,
    includeFrames: false,
    maxNodes: 0,
  });
  const handles: NodeHandle[] = [];
  for (const node of tree.nodes) {
    if (scope !== undefined && sameHandle(node.handle, scope)) continue;
    const role = normalizeRole(node.role);
    if (!LABEL_ROLES.has(role)) continue;
    if (
      role === "button" &&
      nodeAttribute(tab, node.handle, "aria-label") === undefined &&
      nodeAttribute(tab, node.handle, "aria-labelledby") === undefined
    ) {
      continue;
    }
    if (matchesTextSpec(spec, node.name ?? "")) handles.push(node.handle);
  }
  return handles;
}

function subtreeText(tab: BrowserTab, handle: NodeHandle): string {
  const tree = tab.getFullAXTree({
    root: handle,
    includeIgnored: true,
    includeText: true,
    includeFrames: false,
    maxNodes: 0,
  });
  return axNodeText(
    tree.nodes.filter(
      (node) => node.role === "StaticText" && !sameHandle(node.handle, handle),
    ),
  );
}

function handleMatchesFilter(
  tab: BrowserTab,
  handle: NodeHandle,
  options: FilterStepOptions,
): boolean {
  const text = subtreeText(tab, handle);
  if (options.hasText !== undefined && !matchesTextSpec(options.hasText, text)) {
    return false;
  }
  if (
    options.hasNotText !== undefined &&
    matchesTextSpec(options.hasNotText, text)
  ) {
    return false;
  }
  if (
    options.has !== undefined &&
    resolveHandleSteps(tab, options.has, [handle]).length === 0
  ) {
    return false;
  }
  if (
    options.hasNot !== undefined &&
    resolveHandleSteps(tab, options.hasNot, [handle]).length > 0
  ) {
    return false;
  }
  return true;
}

function resolveHandleSteps(
  tab: BrowserTab,
  steps: readonly LocatorStep[],
  initial: Array<NodeHandle | undefined>,
): NodeHandle[] {
  let current: Array<NodeHandle | undefined> = [...initial];
  for (const step of steps) {
    switch (step.kind) {
      case "css":
        current = dedupeHandles(
          current.flatMap((scope) => tab.querySelectorAll(step.selector, scope)),
        );
        break;
      case "role":
        current = dedupeHandles(
          current.flatMap((scope) => roleHandles(tab, scope, step)),
        );
        break;
      case "testid":
        current = dedupeHandles(
          current.flatMap((scope) =>
            attributeHandles(tab, scope, step.attribute, step.testId),
          ),
        );
        break;
      case "placeholder":
        current = dedupeHandles(
          current.flatMap((scope) =>
            attributeHandles(tab, scope, "placeholder", step.text),
          ),
        );
        break;
      case "alt":
        current = dedupeHandles(
          current.flatMap((scope) =>
            attributeHandles(tab, scope, "alt", step.text),
          ),
        );
        break;
      case "title":
        current = dedupeHandles(
          current.flatMap((scope) =>
            attributeHandles(tab, scope, "title", step.text),
          ),
        );
        break;
      case "text":
        current = dedupeHandles(
          current.flatMap((scope) => textHandles(tab, scope, step.text)),
        );
        break;
      case "label":
        current = dedupeHandles(
          current.flatMap((scope) => labelHandles(tab, scope, step.text)),
        );
        break;
      case "nth": {
        const index = step.index < 0 ? current.length + step.index : step.index;
        const selected = current[index];
        current = selected === undefined ? [] : [selected];
        break;
      }
      case "filter":
        current = current.filter(
          (handle): handle is NodeHandle =>
            handle !== undefined &&
            handleMatchesFilter(tab, handle, step.options),
        );
        break;
      default: {
        const exhaustive: never = step;
        return exhaustive;
      }
    }
    if (current.length === 0) return [];
  }
  return dedupeHandles(
    current.filter((handle): handle is NodeHandle => handle !== undefined),
  );
}

interface RemoteConsoleArg {
  type?: string;
  value?: unknown;
  className?: string;
  description?: string;
  unserializableValue?: string;
}

function consoleArgText(argument: RemoteConsoleArg): string {
  switch (argument.type) {
    case "string":
      return typeof argument.value === "string" ? argument.value : "";
    case "number":
    case "boolean":
    case "bigint":
    case "undefined":
    case "null":
      return String(argument.value);
    case "object":
      return argument.className ?? "Object";
    case "function":
      return argument.description ?? "function";
    default:
      if (argument.unserializableValue !== undefined) {
        return argument.unserializableValue;
      }
      return typeof argument.value === "string"
        ? argument.value
        : JSON.stringify(argument.value ?? "");
  }
}

export class ConsoleMessageArg {
  readonly #raw: RemoteConsoleArg;

  constructor(raw: RemoteConsoleArg) {
    this.#raw = raw;
  }

  jsonValue(): unknown {
    return this.#raw.value;
  }

  toString(): string {
    return consoleArgText(this.#raw);
  }
}

export class ConsoleMessage {
  readonly #type: string;
  readonly #text: string;
  readonly #args: ConsoleMessageArg[];
  readonly #page: PlaywrightPage;

  constructor(
    type: string,
    serialized: string,
    page: PlaywrightPage,
  ) {
    this.#type = type;
    this.#page = page;
    let parsed: unknown;
    try {
      parsed = JSON.parse(serialized);
    } catch {
      parsed = undefined;
    }
    if (!Array.isArray(parsed)) {
      this.#args = [];
      this.#text = serialized;
      return;
    }
    this.#args = parsed.map(
      (entry: unknown) =>
        new ConsoleMessageArg(
          typeof entry === "object" && entry !== null
            ? (entry as RemoteConsoleArg)
            : { value: entry },
        ),
    );
    this.#text = this.#args.map((argument) => argument.toString()).join(" ");
  }

  type(): string {
    return this.#type;
  }

  text(): string {
    return this.#text;
  }

  args(): ConsoleMessageArg[] {
    return [...this.#args];
  }

  page(): PlaywrightPage {
    return this.#page;
  }
}

export class PlaywrightDialog {
  readonly #kind: "alert" | "confirm" | "prompt";
  readonly #message: string;
  readonly #defaultValue: string;
  #outcome: PromptOutcome | undefined;

  constructor(
    kind: "alert" | "confirm" | "prompt",
    message: string,
    defaultValue: string,
  ) {
    this.#kind = kind;
    this.#message = message;
    this.#defaultValue = defaultValue;
  }

  type(): "alert" | "confirm" | "prompt" {
    return this.#kind;
  }

  message(): string {
    return this.#message;
  }

  defaultValue(): string {
    return this.#defaultValue;
  }

  async accept(promptText?: string): Promise<void> {
    const value =
      this.#kind === "alert"
        ? undefined
        : this.#kind === "confirm"
          ? ""
          : (promptText ?? this.#defaultValue);
    this.#outcome = { tag: "accepted", val: value };
  }

  async dismiss(): Promise<void> {
    this.#outcome = { tag: "dismissed" };
  }

  outcome(): PromptOutcome | undefined {
    return this.#outcome;
  }
}

type Listener<Argument> = (argument: Argument) => void;

class Emitter<Events extends object> {
  readonly #listeners = new Map<keyof Events, Set<Listener<never>>>();

  on<Name extends keyof Events>(
    event: Name,
    listener: Listener<Events[Name]>,
  ): this {
    let listeners = this.#listeners.get(event);
    if (listeners === undefined) {
      listeners = new Set();
      this.#listeners.set(event, listeners);
    }
    listeners.add(listener as Listener<never>);
    return this;
  }

  once<Name extends keyof Events>(
    event: Name,
    listener: Listener<Events[Name]>,
  ): this {
    const wrapper = (argument: Events[Name]): void => {
      this.off(event, wrapper);
      listener(argument);
    };
    return this.on(event, wrapper);
  }

  off<Name extends keyof Events>(
    event: Name,
    listener: Listener<Events[Name]>,
  ): this {
    this.#listeners.get(event)?.delete(listener as Listener<never>);
    return this;
  }

  removeAllListeners(event?: keyof Events): this {
    if (event === undefined) this.#listeners.clear();
    else this.#listeners.delete(event);
    return this;
  }

  listenerCount(event: keyof Events): number {
    return this.#listeners.get(event)?.size ?? 0;
  }

  protected emit<Name extends keyof Events>(
    event: Name,
    argument: Events[Name],
  ): void {
    const listeners = this.#listeners.get(event);
    if (listeners === undefined) return;
    for (const listener of [...listeners]) {
      (listener as Listener<Events[Name]>)(argument);
    }
  }
}

function urlMatches(
  target: string | RegExp | ((url: URL) => boolean),
  current: string,
): boolean {
  let parsed: URL;
  try {
    parsed = new URL(current);
  } catch {
    parsed = new URL(current, "about:blank");
  }
  if (typeof target === "function") return target(parsed);
  if (target instanceof RegExp) {
    target.lastIndex = 0;
    return target.test(parsed.href);
  }
  if (target.includes("*")) {
    const pattern = target
      .split("*")
      .map((part) => part.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"))
      .join(".*");
    return new RegExp(`^${pattern}$`).test(parsed.href);
  }
  try {
    return new URL(target, parsed.href).href === parsed.href;
  } catch {
    return target === current;
  }
}

export class PlaywrightBrowser {
  readonly raw: TinyBrowser;
  readonly #defaultTimeoutMs: number;
  readonly #defaultNavigationTimeoutMs: number;
  readonly #testIdAttribute: string;
  readonly #defaultViewport: ViewportSize | null;
  readonly #readFile: ((path: string) => Promise<string>) | undefined;
  readonly #contexts = new Set<PlaywrightContext>();
  #closed = false;

  constructor(engine: TinyBrowser, options: CreatePlaywrightOptions = {}) {
    this.raw = engine;
    this.#defaultTimeoutMs = options.defaultTimeoutMs ?? DEFAULT_TIMEOUT_MS;
    this.#defaultNavigationTimeoutMs =
      options.defaultNavigationTimeoutMs ?? DEFAULT_NAVIGATION_TIMEOUT_MS;
    this.#testIdAttribute =
      options.testIdAttribute ?? DEFAULT_TEST_ID_ATTRIBUTE;
    this.#defaultViewport =
      options.defaultViewport === undefined
        ? { ...DEFAULT_VIEWPORT }
        : options.defaultViewport === null
          ? null
          : { ...options.defaultViewport };
    this.#readFile = options.readFile;
  }

  async newContext(
    options: PlaywrightContextOptions = {},
  ): Promise<PlaywrightContext> {
    return this.#newContext(options, false);
  }

  async newPage(
    options: PlaywrightContextOptions = {},
  ): Promise<PlaywrightPage> {
    return this.#newContext(options, true).newPage();
  }

  contexts(): PlaywrightContext[] {
    return [...this.#contexts].filter((context) => !context.isClosed());
  }

  isClosed(): boolean {
    return this.#closed || this.raw.isDisposed();
  }

  async close(): Promise<void> {
    if (this.#closed) return;
    this.#closed = true;
    for (const context of [...this.#contexts]) await context.close();
    this.#contexts.clear();
    this.raw.dispose();
  }

  #newContext(
    options: PlaywrightContextOptions,
    closeWhenEmpty: boolean,
  ): PlaywrightContext {
    if (this.isClosed()) throw new PlaywrightError("browser is closed");
    const createOptions: CreateUserContextOptions = {};
    if (options.userAgent !== undefined) {
      createOptions.identity = { userAgent: options.userAgent };
    }
    if (options.timezoneId !== undefined) {
      createOptions.timeZone = options.timezoneId;
    }
    if (options.storageState !== undefined) {
      createOptions.storageState = options.storageState;
    }
    const viewport =
      options.viewport === undefined
        ? this.#defaultViewport === null
          ? null
          : { ...this.#defaultViewport }
        : options.viewport === null
          ? null
          : { ...options.viewport };
    const deviceScaleFactor =
      options.deviceScaleFactor === undefined
        ? DEFAULT_DEVICE_SCALE_FACTOR
        : validateDeviceScaleFactor(options.deviceScaleFactor);
    let context: PlaywrightContext;
    context = new PlaywrightContext(this.raw.createUserContext(createOptions), {
      defaultTimeoutMs: this.#defaultTimeoutMs,
      defaultNavigationTimeoutMs: this.#defaultNavigationTimeoutMs,
      testIdAttribute: this.#testIdAttribute,
      viewport,
      deviceScaleFactor,
      closeWhenEmpty,
      onClose: () => {
        this.#contexts.delete(context);
      },
      ...(this.#readFile === undefined ? {} : { readFile: this.#readFile }),
    });
    this.#contexts.add(context);
    return context;
  }
}

export function createPlaywright(
  engine: TinyBrowser,
  options: CreatePlaywrightOptions = {},
): PlaywrightBrowser {
  return new PlaywrightBrowser(engine, options);
}

export interface ContextEventMap {
  page: PlaywrightPage;
  close: PlaywrightContext;
}

export class PlaywrightContext extends Emitter<ContextEventMap> {
  readonly raw: UserContext;
  readonly #defaultTimeoutMs: number;
  readonly #defaultNavigationTimeoutMs: number;
  readonly #testIdAttribute: string;
  readonly #viewport: ViewportSize | null;
  readonly #deviceScaleFactor: number;
  readonly #closeWhenEmpty: boolean;
  readonly #onClose: () => void;
  readonly #readFile: ((path: string) => Promise<string>) | undefined;
  readonly #pages = new Set<PlaywrightPage>();
  readonly #windows = new Map<bigint, PlaywrightPage>();
  #extraHeaders: FetchHeader[] = [];
  #closed = false;

  constructor(
    raw: UserContext,
    init: {
      defaultTimeoutMs: number;
      defaultNavigationTimeoutMs: number;
      testIdAttribute: string;
      viewport: ViewportSize | null;
      deviceScaleFactor: number;
      closeWhenEmpty: boolean;
      onClose: () => void;
      readFile?: (path: string) => Promise<string>;
    },
  ) {
    super();
    this.raw = raw;
    this.#defaultTimeoutMs = init.defaultTimeoutMs;
    this.#defaultNavigationTimeoutMs = init.defaultNavigationTimeoutMs;
    this.#testIdAttribute = init.testIdAttribute;
    this.#viewport = init.viewport === null ? null : { ...init.viewport };
    this.#deviceScaleFactor = init.deviceScaleFactor;
    this.#closeWhenEmpty = init.closeWhenEmpty;
    this.#onClose = init.onClose;
    this.#readFile = init.readFile;
  }

  async newPage(): Promise<PlaywrightPage> {
    this.#assertOpen();
    const rawTab = this.raw.createTab();
    return this.#createPage(rawTab, null);
  }

  pages(): PlaywrightPage[] {
    this.materializeOpenedTabs();
    this.drainClosedTabs();
    return [...this.#pages].filter((page) => !page.isClosed());
  }

  async setExtraHTTPHeaders(headers: Record<string, string>): Promise<void> {
    this.#assertOpen();
    this.#extraHeaders = toFetchHeaders(headers);
    for (const page of this.#pages) {
      page.raw.setExtraHTTPHeaders(this.#extraHeaders);
    }
  }

  override on<Name extends keyof ContextEventMap>(
    event: Name,
    listener: Listener<ContextEventMap[Name]>,
  ): this {
    return super.on(event, listener);
  }

  override once<Name extends keyof ContextEventMap>(
    event: Name,
    listener: Listener<ContextEventMap[Name]>,
  ): this {
    return super.once(event, listener);
  }

  override off<Name extends keyof ContextEventMap>(
    event: Name,
    listener: Listener<ContextEventMap[Name]>,
  ): this {
    return super.off(event, listener);
  }

  waitForEvent<Name extends keyof ContextEventMap>(
    event: Name,
    options: { timeout?: number; predicate?: (argument: ContextEventMap[Name]) => boolean } = {},
  ): Promise<ContextEventMap[Name]> {
    const timeoutMs = options.timeout ?? this.#defaultTimeoutMs;
    return new Promise<ContextEventMap[Name]>((resolve, reject) => {
      let settled = false;
      const cleanup = (): void => {
        this.off(event, listener);
        clearTimeout(timer);
      };
      const listener = (argument: ContextEventMap[Name]): void => {
        if (settled) return;
        if (options.predicate !== undefined && !options.predicate(argument)) return;
        settled = true;
        cleanup();
        resolve(argument);
      };
      const timer = setTimeout(() => {
        if (settled) return;
        settled = true;
        cleanup();
        reject(
          new PlaywrightTimeoutError(
            `context.waitForEvent(${String(event)}) timed out after ${timeoutMs}ms`,
          ),
        );
      }, timeoutMs);
      this.on(event, listener);
    });
  }

  async cookies(urls?: string | readonly string[]): Promise<StorageCookie[]> {
    this.#assertOpen();
    const cookies = this.raw.getCookies();
    if (urls === undefined) return cookies;
    const targets = typeof urls === "string" ? [urls] : urls;
    if (targets.length === 0) return [];
    return cookies.filter((cookie) =>
      targets.some((url) => cookieMatchesUrl(cookie, url)),
    );
  }

  async addCookies(cookies: readonly AddCookieInput[]): Promise<void> {
    this.#assertOpen();
    const state = this.raw.exportStorageState();
    const merged = new Map<string, StorageCookie>();
    for (const cookie of state.cookies) {
      merged.set(cookieKey(cookie), cookie);
    }
    for (const input of cookies) {
      const cookie = toStorageCookie(input);
      merged.set(cookieKey(cookie), cookie);
    }
    const next: StorageState = {
      cookies: [...merged.values()],
      origins: state.origins,
    };
    if (state.indexedDB !== undefined) next.indexedDB = state.indexedDB;
    this.raw.importStorageState(next);
  }

  async clearCookies(): Promise<void> {
    this.#assertOpen();
    this.raw.deleteCookies();
  }

  async storageState(): Promise<StorageState> {
    this.#assertOpen();
    return this.raw.exportStorageState();
  }

  async addInitScript(
    script: string | ((arg?: unknown) => unknown) | PlaywrightInitScript,
    arg?: unknown,
  ): Promise<PlaywrightDisposable> {
    this.#assertOpen();
    const source = await initScriptSource(script, arg, this.#readFile);
    const id = this.raw.addPreloadScript(source);
    return {
      dispose: async (): Promise<void> => {
        if (!this.isClosed()) this.raw.removePreloadScript(id);
      },
    };
  }

  isClosed(): boolean {
    return this.#closed || this.raw.isDisposed();
  }

  async close(): Promise<void> {
    if (this.#closed) return;
    this.#closed = true;
    for (const page of [...this.#pages]) await page.close();
    this.#pages.clear();
    this.#windows.clear();
    this.raw.dispose();
    this.emit("close", this);
    this.#onClose();
  }

  materializeOpenedTabs(): void {
    if (this.isClosed()) return;
    let opened;
    try {
      opened = this.raw.takeOpenedTabs();
    } catch {
      return;
    }
    for (const entry of opened) {
      const opener =
        entry.opener === undefined
          ? null
          : (this.#windows.get(entry.opener) ?? null);
      const page = this.#createPage(entry.tab, opener);
      if (opener !== null) opener.emitPopup(page);
    }
  }

  drainClosedTabs(): void {
    if (this.isClosed()) return;
    let closed: bigint[];
    try {
      closed = this.raw.takeClosedTabs();
    } catch {
      return;
    }
    for (const id of closed) {
      const page = this.#windows.get(id);
      if (page === undefined) continue;
      page.markClosed();
    }
  }

  registerPage(page: PlaywrightPage, windowId: bigint | null): void {
    this.#pages.add(page);
    if (windowId !== null) this.#windows.set(windowId, page);
    this.emit("page", page);
  }

  forgetPage(page: PlaywrightPage): void {
    this.#pages.delete(page);
    for (const [windowId, candidate] of this.#windows) {
      if (candidate === page) this.#windows.delete(windowId);
    }
    if (this.#closeWhenEmpty && this.#pages.size === 0) void this.close();
  }

  #createPage(rawTab: BrowserTab, opener: PlaywrightPage | null): PlaywrightPage {
    rawTab.setDeviceScaleFactor(this.#deviceScaleFactor);
    if (this.#viewport !== null) {
      rawTab.setViewport(this.#viewport.width, this.#viewport.height);
    }
    if (this.#extraHeaders.length > 0) {
      rawTab.setExtraHTTPHeaders(this.#extraHeaders);
    }
    const page = new PlaywrightPage(rawTab, {
      context: this,
      defaultTimeoutMs: this.#defaultTimeoutMs,
      defaultNavigationTimeoutMs: this.#defaultNavigationTimeoutMs,
      testIdAttribute: this.#testIdAttribute,
      viewport: this.#viewport === null ? null : { ...this.#viewport },
      opener,
      ...(this.#readFile === undefined ? {} : { readFile: this.#readFile }),
    });
    let windowId: bigint | null = null;
    try {
      windowId = rawTab.windowId();
    } catch {
      windowId = null;
    }
    this.registerPage(page, windowId);
    return page;
  }

  #assertOpen(): void {
    if (this.isClosed()) throw new PlaywrightError("context is closed");
  }
}

export interface BindingSource {
  context: PlaywrightContext;
  page: PlaywrightPage;
  frame: PlaywrightFrame;
}

export interface PageEventMap {
  close: PlaywrightPage;
  console: ConsoleMessage;
  dialog: PlaywrightDialog;
  domcontentloaded: PlaywrightPage;
  frameattached: PlaywrightFrame;
  framedetached: PlaywrightFrame;
  load: PlaywrightPage;
  pageerror: Error;
  popup: PlaywrightPage;
}

export interface PlaywrightFrameOptions {
  parent?: bigint;
  url: string;
}

export class PlaywrightFrame {
  readonly #page: PlaywrightPage;
  readonly #id: bigint;
  #parent: bigint | undefined;
  #url: string;
  #detached = false;

  constructor(page: PlaywrightPage, id: bigint) {
    this.#page = page;
    this.#id = id;
    this.#url = "about:blank";
  }

  update(options: PlaywrightFrameOptions): void {
    this.#parent = options.parent;
    this.#url = options.url;
  }

  id(): bigint {
    return this.#id;
  }

  page(): PlaywrightPage {
    return this.#page;
  }

  url(): string {
    return this.#url;
  }

  name(): string {
    return "";
  }

  isDetached(): boolean {
    return this.#detached || this.#page.isClosed();
  }

  detach(): void {
    this.#detached = true;
  }

  parentFrame(): PlaywrightFrame | null {
    if (this.#parent === undefined) return null;
    return this.#page.frameById(this.#parent);
  }

  childFrames(): PlaywrightFrame[] {
    return this.#page
      .frames()
      .filter((frame) => frame.#parent === this.#id && frame !== this);
  }

  async evaluate<R, Arg = undefined>(
    fn: string | ((arg: Arg) => R | Promise<R>),
    arg?: Arg,
  ): Promise<R> {
    return this.#page.evaluateInFrame(this.#id, fn, arg, this.#page.defaultTimeoutMs());
  }

  async content(): Promise<string> {
    return this.evaluate(() =>
      document.documentElement ? document.documentElement.outerHTML : "",
    );
  }

  async title(): Promise<string> {
    return this.evaluate(() => document.title);
  }

  locator(selector: string): PlaywrightLocator {
    return this.#page.frameLocator(this, selector);
  }
}

export class PlaywrightTouchscreen {
  readonly #raw: BrowserTab;

  constructor(raw: BrowserTab) {
    this.#raw = raw;
  }

  async tap(x: number, y: number): Promise<void> {
    this.#raw.dispatchInput({
      tag: "touch-start",
      val: { x, y, button: 0 },
    });
    this.#raw.dispatchInput({
      tag: "touch-end",
      val: { x, y, button: 0 },
    });
    this.#raw.step();
  }
}

export class PlaywrightPage extends Emitter<PageEventMap> {
  readonly raw: BrowserTab;
  readonly keyboard: PlaywrightKeyboard;
  readonly mouse: PlaywrightMouse;
  readonly touchscreen: PlaywrightTouchscreen;
  readonly #context: PlaywrightContext;
  readonly #testIdAttribute: string;
  readonly #readFile: ((path: string) => Promise<string>) | undefined;
  readonly #opener: PlaywrightPage | null;
  readonly #bindings = new Map<
    string,
    (source: BindingSource, args: unknown[]) => unknown
  >();
  readonly #registeredBindings = new Set<string>();
  readonly #frames = new Map<bigint, PlaywrightFrame>();
  #defaultTimeoutMs: number;
  #defaultNavigationTimeoutMs: number;
  #viewport: ViewportSize | null;
  #closed = false;

  constructor(
    raw: BrowserTab,
    init: {
      context: PlaywrightContext;
      defaultTimeoutMs: number;
      defaultNavigationTimeoutMs: number;
      testIdAttribute: string;
      viewport: ViewportSize | null;
      opener: PlaywrightPage | null;
      readFile?: (path: string) => Promise<string>;
    },
  ) {
    super();
    this.raw = raw;
    this.#context = init.context;
    this.#defaultTimeoutMs = init.defaultTimeoutMs;
    this.#defaultNavigationTimeoutMs = init.defaultNavigationTimeoutMs;
    this.#testIdAttribute = init.testIdAttribute;
    this.#viewport = init.viewport === null ? null : { ...init.viewport };
    this.#readFile = init.readFile;
    this.#opener = init.opener;
    this.keyboard = new PlaywrightKeyboard(raw);
    this.mouse = new PlaywrightMouse(raw);
    this.touchscreen = new PlaywrightTouchscreen(raw);
    raw.setEventListener((event) => this.#handleEvent(event));
    raw.setPromptHandler((request) => this.#handlePrompt(request));
    this.#syncFrames(false);
  }

  context(): PlaywrightContext {
    return this.#context;
  }

  opener(): PlaywrightPage | null {
    return this.#opener;
  }

  emitPopup(page: PlaywrightPage): void {
    this.emit("popup", page);
  }

  setDefaultTimeout(timeoutMs: number): void {
    this.#defaultTimeoutMs = timeoutMs;
  }

  setDefaultNavigationTimeout(timeoutMs: number): void {
    this.#defaultNavigationTimeoutMs = timeoutMs;
  }

  defaultTimeoutMs(): number {
    return this.#defaultTimeoutMs;
  }

  url(): string {
    return this.raw.url();
  }

  async title(): Promise<string> {
    this.#assertOpen();
    return this.raw.title();
  }

  async content(): Promise<string> {
    return this.evaluate(() =>
      document.documentElement ? document.documentElement.outerHTML : "",
    );
  }

  viewportSize(): ViewportSize | null {
    return this.#viewport === null ? null : { ...this.#viewport };
  }

  async setViewportSize(viewport: ViewportSize): Promise<void> {
    this.#assertOpen();
    this.#viewport = { width: viewport.width, height: viewport.height };
    this.raw.setViewport(viewport.width, viewport.height);
  }

  async setExtraHTTPHeaders(headers: Record<string, string>): Promise<void> {
    return this.#context.setExtraHTTPHeaders(headers);
  }

  async addInitScript(
    script: string | ((arg?: unknown) => unknown) | PlaywrightInitScript,
    arg?: unknown,
  ): Promise<PlaywrightDisposable> {
    this.#assertOpen();
    const source = await initScriptSource(script, arg, this.#readFile);
    const id = this.raw.addPreloadScript(source);
    return {
      dispose: async (): Promise<void> => {
        if (!this.isClosed()) this.raw.removePreloadScript(id);
      },
    };
  }

  async exposeBinding(
    name: string,
    callback: (source: BindingSource, ...args: unknown[]) => unknown,
    options: { handle?: boolean } = {},
  ): Promise<void> {
    this.#assertOpen();
    void options;
    this.#bindings.set(bindingKey(name), (source, args) =>
      callback(source, ...args),
    );
    this.#registerBinding(name);
  }

  async exposeFunction(
    name: string,
    callback: (...args: unknown[]) => unknown,
  ): Promise<void> {
    this.#assertOpen();
    this.#bindings.set(bindingKey(name), (_source, args) => callback(...args));
    this.#registerBinding(name);
  }

  async goto(
    url: string,
    options?: PlaywrightGotoOptions,
  ): Promise<PlaywrightResponse | null> {
    this.#assertOpen();
    const navigation = this.#navigationOptions(
      options,
      this.#defaultNavigationTimeoutMs,
    );
    if (url === "about:blank") {
      const blank = await this.raw.setContent("", "about:blank", navigation);
      if (!blank.ok) {
        throw new PlaywrightNavigationError(
          `goto ${JSON.stringify(url)} failed: ${blank.reason}`,
          blank,
        );
      }
      return null;
    }
    const result = await this.raw.navigate(url, navigation);
    if (!result.ok) {
      throw new PlaywrightNavigationError(
        `goto ${JSON.stringify(url)} failed: ${result.reason}`,
        result,
      );
    }
    return this.#lastResponse(result);
  }

  async setContent(
    html: string,
    options?: PlaywrightGotoOptions,
  ): Promise<void> {
    this.#assertOpen();
    const result = await this.raw.setContent(
      html,
      "about:blank",
      this.#navigationOptions(options, this.#defaultNavigationTimeoutMs),
    );
    if (!result.ok) {
      throw new PlaywrightNavigationError(
        `setContent failed: ${result.reason}`,
        result,
      );
    }
  }

  async reload(
    options?: PlaywrightGotoOptions,
  ): Promise<PlaywrightResponse | null> {
    this.#assertOpen();
    const result = await this.raw.reload(
      this.#navigationOptions(options, this.#defaultNavigationTimeoutMs),
    );
    if (!result.ok) {
      throw new PlaywrightNavigationError(
        `reload ${JSON.stringify(this.raw.url())} failed: ${result.reason}`,
        result,
      );
    }
    return this.#lastResponse(result);
  }

  async goBack(
    options?: PlaywrightGotoOptions,
  ): Promise<PlaywrightResponse | null> {
    this.#assertOpen();
    if (!this.raw.canGoBack()) return null;
    const result = await this.raw.traverseHistory(
      -1,
      this.#navigationOptions(options, this.#defaultNavigationTimeoutMs),
    );
    if (!result.ok) {
      throw new PlaywrightNavigationError(
        `goBack from ${JSON.stringify(this.raw.url())} failed: ${result.reason}`,
        result,
      );
    }
    return this.#lastResponse(result);
  }

  async goForward(
    options?: PlaywrightGotoOptions,
  ): Promise<PlaywrightResponse | null> {
    this.#assertOpen();
    if (!this.raw.canGoForward()) return null;
    const result = await this.raw.traverseHistory(
      1,
      this.#navigationOptions(options, this.#defaultNavigationTimeoutMs),
    );
    if (!result.ok) {
      throw new PlaywrightNavigationError(
        `goForward from ${JSON.stringify(this.raw.url())} failed: ${result.reason}`,
        result,
      );
    }
    return this.#lastResponse(result);
  }

  async waitForLoadState(
    state?: WaitUntil,
    options?: { timeout?: number; signal?: AbortSignal },
  ): Promise<void> {
    this.#assertOpen();
    const timeoutMs = options?.timeout ?? this.#defaultNavigationTimeoutMs;
    const idleOptions: NavigationOptions = {
      timeoutMs,
      waitUntil: state ?? "load",
    };
    if (options?.signal !== undefined) idleOptions.signal = options.signal;
    const result = await this.raw.waitForIdle(idleOptions as IdleOptions);
    if (!result.ok) {
      if (result.reason === "timeout") {
        throw new PlaywrightTimeoutError(
          `waitForLoadState ${state ?? "load"} timed out after ${timeoutMs}ms`,
        );
      }
      throw new PlaywrightNavigationError(
        `waitForLoadState ${state ?? "load"} failed: ${result.reason}`,
        result,
      );
    }
  }

  async waitForURL(
    url: string | RegExp | ((url: URL) => boolean),
    options?: { timeout?: number; signal?: AbortSignal },
  ): Promise<void> {
    this.#assertOpen();
    const timeoutMs = options?.timeout ?? this.#defaultNavigationTimeoutMs;
    const deadline = nowMs() + timeoutMs;
    for (;;) {
      if (options?.signal?.aborted === true) {
        throw new PlaywrightError("waitForURL: aborted");
      }
      if (urlMatches(url, this.raw.url())) return;
      const remaining = deadline - nowMs();
      if (remaining <= 0) {
        throw new PlaywrightTimeoutError(
          `waitForURL timed out after ${timeoutMs}ms`,
        );
      }
      this.raw.step();
      await this.raw.waitForWake(
        Math.min(remaining, AUTO_WAIT_INTERVAL_MS),
        options?.signal,
      );
    }
  }

  async waitForSelector(
    selector: string,
    options?: PlaywrightWaitForOptions,
  ): Promise<PlaywrightLocator> {
    const locator = this.locator(selector);
    await locator.waitFor(options);
    return locator;
  }

  async waitForFunction<R, Arg = undefined>(
    fn: string | ((arg: Arg) => R | Promise<R>),
    arg?: Arg,
    options?: { timeout?: number; signal?: AbortSignal },
  ): Promise<R> {
    this.#assertOpen();
    const timeoutMs = options?.timeout ?? this.#defaultTimeoutMs;
    const deadline = nowMs() + timeoutMs;
    for (;;) {
      if (options?.signal?.aborted === true) {
        throw new PlaywrightError("waitForFunction: aborted");
      }
      const remaining = deadline - nowMs();
      if (remaining <= 0) {
        throw new PlaywrightTimeoutError(
          `waitForFunction timed out after ${timeoutMs}ms`,
        );
      }
      const value = await this.#evaluate(0n, fn, arg, Math.max(1, remaining));
      if (value) return value;
      this.raw.step();
      await this.raw.waitForWake(
        Math.min(Math.max(1, deadline - nowMs()), AUTO_WAIT_INTERVAL_MS),
        options?.signal,
      );
    }
  }

  async waitForTimeout(timeoutMs: number): Promise<void> {
    this.#assertOpen();
    const deadline = nowMs() + Math.max(0, timeoutMs);
    for (;;) {
      const remaining = deadline - nowMs();
      if (remaining <= 0) return;
      this.raw.step();
      await this.raw.waitForWake(
        Math.min(Math.max(1, deadline - nowMs()), AUTO_WAIT_INTERVAL_MS),
      );
    }
  }

  async waitForEvent<Name extends keyof PageEventMap>(
    event: Name,
    options: {
      timeout?: number;
      predicate?: (argument: PageEventMap[Name]) => boolean;
    } = {},
  ): Promise<PageEventMap[Name]> {
    this.#assertOpen();
    const timeoutMs = options.timeout ?? this.#defaultTimeoutMs;
    return new Promise<PageEventMap[Name]>((resolve, reject) => {
      let settled = false;
      const deadline = nowMs() + timeoutMs;
      const listener = (argument: PageEventMap[Name]): void => {
        if (settled) return;
        if (options.predicate !== undefined && !options.predicate(argument)) {
          return;
        }
        settled = true;
        this.off(event, listener);
        resolve(argument);
      };
      this.on(event, listener);
      const tick = async (): Promise<void> => {
        while (!settled) {
          if (this.isClosed()) {
            settled = true;
            this.off(event, listener);
            reject(new PlaywrightError(`page.waitForEvent(${String(event)}): page is closed`));
            return;
          }
          const remaining = deadline - nowMs();
          if (remaining <= 0) {
            settled = true;
            this.off(event, listener);
            reject(
              new PlaywrightTimeoutError(
                `page.waitForEvent(${String(event)}) timed out after ${timeoutMs}ms`,
              ),
            );
            return;
          }
          this.raw.step();
          if (event === "frameattached" || event === "framedetached") {
            this.#syncFrames(true);
          }
          await this.raw.waitForWake(Math.min(remaining, AUTO_WAIT_INTERVAL_MS));
        }
      };
      void tick();
    });
  }

  override on<Name extends keyof PageEventMap>(
    event: Name,
    listener: Listener<PageEventMap[Name]>,
  ): this {
    return super.on(event, listener);
  }

  override once<Name extends keyof PageEventMap>(
    event: Name,
    listener: Listener<PageEventMap[Name]>,
  ): this {
    return super.once(event, listener);
  }

  override off<Name extends keyof PageEventMap>(
    event: Name,
    listener: Listener<PageEventMap[Name]>,
  ): this {
    return super.off(event, listener);
  }

  async evaluate<R, Arg = undefined>(
    fn: string | ((arg: Arg) => R | Promise<R>),
    arg?: Arg,
  ): Promise<R> {
    return this.#evaluate(0n, fn, arg, this.#defaultTimeoutMs);
  }

  evaluateInFrame<R, Arg = undefined>(
    frameId: bigint,
    fn: string | ((arg: Arg) => R | Promise<R>),
    arg: Arg | undefined,
    timeoutMs: number,
  ): Promise<R> {
    return this.#evaluate(frameId, fn, arg, timeoutMs);
  }

  async screenshot(
    options?: PlaywrightScreenshotOptions,
  ): Promise<Uint8Array> {
    this.#assertOpen();
    const viewport = this.#viewport ?? DEFAULT_VIEWPORT;
    let width = viewport.width;
    let height = viewport.height;
    if (options?.fullPage === true) {
      const size: ContentSize = this.raw.contentSize(0n);
      width = Math.max(width, Math.ceil(size.width));
      height = Math.max(height, Math.ceil(size.height));
    }
    const format: ScreenshotRequest["format"] =
      options?.type === "jpeg"
        ? options.quality === undefined
          ? { tag: "jpeg" }
          : { tag: "jpeg", quality: options.quality }
        : { tag: "png" };
    const request: ScreenshotRequest = {
      frame: 0n,
      width,
      height,
      format,
      omitBackground: options?.omitBackground ?? false,
    };
    if (options?.clip !== undefined) request.clip = options.clip;
    return await this.raw.captureScreenshot(request);
  }

  async ariaSnapshot(): Promise<string> {
    this.#assertOpen();
    const tree = this.raw.getFullAXTree({
      includeIgnored: false,
      includeText: true,
      includeFrames: false,
      maxNodes: 0,
    });
    return ariaSnapshot(tree);
  }

  async setInputFiles(
    selector: string,
    files: FilePayloads,
    options: { timeout?: number; noWaitAfter?: boolean; signal?: AbortSignal } = {},
  ): Promise<void> {
    this.#assertOpen();
    void options;
    this.raw.setFileInputFiles(selector, toUploadFiles(files), false);
    this.raw.step();
  }

  frames(): PlaywrightFrame[] {
    if (this.isClosed()) return [...this.#frames.values()];
    this.#syncFrames(false);
    return [...this.#frames.values()].sort((left, right) =>
      left.id() < right.id() ? -1 : left.id() > right.id() ? 1 : 0,
    );
  }

  mainFrame(): PlaywrightFrame {
    this.#syncFrames(false);
    const main = this.#frames.get(0n);
    if (main !== undefined) return main;
    const first = this.#frames.values().next().value;
    if (first === undefined) {
      throw new PlaywrightError("page has no frames");
    }
    return first;
  }

  frame(
    nameOrUrl:
      | string
      | RegExp
      | { name?: string | RegExp; url?: string | RegExp },
  ): PlaywrightFrame | null {
    this.#syncFrames(false);
    if (typeof nameOrUrl === "object" && !(nameOrUrl instanceof RegExp)) {
      const urlSpec =
        nameOrUrl.url === undefined ? undefined : toTextMatchSpec(nameOrUrl.url, true);
      const nameSpec =
        nameOrUrl.name === undefined
          ? undefined
          : toTextMatchSpec(nameOrUrl.name, true);
      for (const frame of this.#frames.values()) {
        if (urlSpec !== undefined && !matchesTextSpec(urlSpec, frame.url())) {
          continue;
        }
        if (nameSpec !== undefined && !matchesTextSpec(nameSpec, frame.name())) {
          continue;
        }
        return frame;
      }
      return null;
    }
    const spec = toTextMatchSpec(nameOrUrl, true);
    for (const frame of this.#frames.values()) {
      if (matchesTextSpec(spec, frame.url())) return frame;
      if (typeof nameOrUrl === "string" && frame.name() === nameOrUrl) {
        return frame;
      }
    }
    return null;
  }

  frameById(id: bigint): PlaywrightFrame | null {
    this.#syncFrames(false);
    return this.#frames.get(id) ?? null;
  }

  locator(
    selector: string,
    options?: PlaywrightFilterOptions,
  ): PlaywrightLocator {
    const base = new PlaywrightLocator(
      this,
      parseSelector(selector),
      this.#testIdAttribute,
    );
    return options === undefined ? base : base.filter(options);
  }

  frameLocator(frame: PlaywrightFrame, selector: string): PlaywrightLocator {
    return new PlaywrightLocator(
      this,
      parseSelector(selector),
      this.#testIdAttribute,
      frame.id(),
    );
  }

  getByRole(
    role: string,
    options?: PlaywrightRoleOptions,
  ): PlaywrightLocator {
    const stepOptions = roleStepOptions(options);
    const step: LocatorStep =
      Object.keys(stepOptions).length === 0
        ? { kind: "role", role }
        : { kind: "role", role, options: stepOptions };
    return this.#locatorStep(step);
  }

  getByText(
    text: string | RegExp,
    options?: PlaywrightTextOptions,
  ): PlaywrightLocator {
    return this.#locatorStep({
      kind: "text",
      text: toTextMatchSpec(text, options?.exact ?? false),
    });
  }

  getByLabel(
    text: string | RegExp,
    options?: PlaywrightTextOptions,
  ): PlaywrightLocator {
    return this.#locatorStep({
      kind: "label",
      text: toTextMatchSpec(text, options?.exact ?? false),
    });
  }

  getByPlaceholder(
    text: string | RegExp,
    options?: PlaywrightTextOptions,
  ): PlaywrightLocator {
    return this.#locatorStep({
      kind: "placeholder",
      text: toTextMatchSpec(text, options?.exact ?? false),
    });
  }

  getByTestId(testId: string | RegExp): PlaywrightLocator {
    return this.#locatorStep({
      kind: "testid",
      testId: toTextMatchSpec(testId),
      attribute: this.#testIdAttribute,
    });
  }

  getByAltText(
    text: string | RegExp,
    options?: PlaywrightTextOptions,
  ): PlaywrightLocator {
    return this.#locatorStep({
      kind: "alt",
      text: toTextMatchSpec(text, options?.exact ?? false),
    });
  }

  getByTitle(
    text: string | RegExp,
    options?: PlaywrightTextOptions,
  ): PlaywrightLocator {
    return this.#locatorStep({
      kind: "title",
      text: toTextMatchSpec(text, options?.exact ?? false),
    });
  }

  click(selector: string, options?: PlaywrightClickOptions): Promise<void> {
    return this.locator(selector).click(options);
  }

  dblclick(selector: string, options?: PlaywrightClickOptions): Promise<void> {
    return this.locator(selector).dblclick(options);
  }

  hover(selector: string, options?: PlaywrightActionOptions): Promise<void> {
    return this.locator(selector).hover(options);
  }

  fill(
    selector: string,
    value: string,
    options?: PlaywrightActionOptions,
  ): Promise<void> {
    return this.locator(selector).fill(value, options);
  }

  press(
    selector: string,
    key: string,
    options?: PlaywrightActionOptions,
  ): Promise<void> {
    return this.locator(selector).press(key, options);
  }

  check(selector: string, options?: PlaywrightActionOptions): Promise<void> {
    return this.locator(selector).check(options);
  }

  uncheck(selector: string, options?: PlaywrightActionOptions): Promise<void> {
    return this.locator(selector).uncheck(options);
  }

  selectOption(
    selector: string,
    values: SelectOptionInput,
    options?: PlaywrightActionOptions,
  ): Promise<string[]> {
    return this.locator(selector).selectOption(values, options);
  }

  textContent(selector: string): Promise<string | null> {
    return this.locator(selector).textContent();
  }

  innerText(selector: string): Promise<string> {
    return this.locator(selector).innerText();
  }

  getAttribute(selector: string, name: string): Promise<string | null> {
    return this.locator(selector).getAttribute(name);
  }

  isVisible(selector: string): Promise<boolean> {
    return this.locator(selector).isVisible();
  }

  isChecked(selector: string): Promise<boolean> {
    return this.locator(selector).isChecked();
  }

  isDisabled(selector: string): Promise<boolean> {
    return this.locator(selector).isDisabled();
  }

  inputValue(selector: string): Promise<string> {
    return this.locator(selector).inputValue();
  }

  $eval<R, Arg = undefined>(
    selector: string,
    fn: (element: unknown, arg: Arg) => R,
    arg?: Arg,
  ): Promise<R> {
    return this.locator(selector).first().evaluate(fn, arg);
  }

  $$eval<R, Arg = undefined>(
    selector: string,
    fn: (elements: unknown[], arg: Arg) => R,
    arg?: Arg,
  ): Promise<R> {
    return this.locator(selector).evaluateAll(fn, arg);
  }

  isClosed(): boolean {
    return this.#closed || this.raw.isDisposed();
  }

  async close(): Promise<void> {
    this.markClosed();
  }

  markClosed(): void {
    if (this.#closed) return;
    this.#closed = true;
    try {
      this.raw.setEventListener(null);
      this.raw.dispose();
    } catch {
    }
    this.emit("close", this);
    this.#context.forgetPage(this);
  }

  #registerBinding(name: string): void {
    if (this.#registeredBindings.has(name)) return;
    this.#registeredBindings.add(name);
    const internal = bindingKey(name);
    this.raw.addBinding(internal);
    const script = `(function () {
  const name = ${JSON.stringify(name)};
  const internal = ${JSON.stringify(internal)};
  window[name] = function () {
    const args = Array.prototype.slice.call(arguments);
    return new Promise(function (resolve, reject) {
      const slots = globalThis.__tbBindings || (globalThis.__tbBindings = Object.create(null));
      globalThis.__tbBindingSequence = (globalThis.__tbBindingSequence || 0) + 1;
      const id = String(globalThis.__tbBindingSequence);
      slots[id] = { resolve: resolve, reject: reject };
      window[internal](JSON.stringify({ id: id, args: args }));
    });
  };
})();`;
    this.raw.addPreloadScript(script);
    try {
      this.raw.evaluate(script);
    } catch {
    }
  }

  async #dispatchBinding(
    name: string,
    payload: string,
    frame: bigint,
  ): Promise<void> {
    const binding = this.#bindings.get(name);
    if (binding === undefined) return;
    let parsed: unknown;
    try {
      parsed = JSON.parse(payload);
    } catch {
      return;
    }
    if (!isRecord(parsed)) return;
    const id = parsed.id;
    const args = Array.isArray(parsed.args) ? parsed.args : [];
    if (typeof id !== "string") return;
    const source: BindingSource = {
      context: this.#context,
      page: this,
      frame: this.#frames.get(frame) ?? this.mainFrame(),
    };
    const idLiteral = JSON.stringify(id);
    try {
      const result = await binding(source, args);
      const literal =
        result === undefined ? "undefined" : (JSON.stringify(result) ?? "undefined");
      this.#evalBinding(frame, `slots[${idLiteral}].resolve(${literal});`);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      this.#evalBinding(
        frame,
        `slots[${idLiteral}].reject(new Error(${JSON.stringify(message)}));`,
      );
    }
  }

  #evalBinding(frame: bigint, body: string): void {
    if (this.isClosed()) return;
    try {
      this.raw.evaluate(
        `(function () {
  const slots = globalThis.__tbBindings;
  if (!slots) return;
  try { ${body} } catch (error) { void error; }
})();`,
        { frame },
      );
    } catch {
    }
  }

  #handlePrompt(request: {
    kind: "alert" | "confirm" | "prompt";
    message: string;
    defaultValue?: string;
  }): PromptOutcome {
    const dialog = new PlaywrightDialog(
      request.kind,
      request.message,
      request.defaultValue ?? "",
    );
    if (this.listenerCount("dialog") > 0) {
      this.emit("dialog", dialog);
    }
    return dialog.outcome() ?? { tag: "dismissed" };
  }

  #handleEvent(event: FrameEvent): void {
    const type = event.event;
    switch (type.tag) {
      case "console": {
        const [level, text] = type.val;
        this.emit("console", new ConsoleMessage(level, text, this));
        break;
      }
      case "exception-thrown": {
        const error = new Error(type.val.text);
        error.name = "Error";
        this.emit("pageerror", error);
        break;
      }
      case "binding":
        void this.#dispatchBinding(type.val[0], type.val[1], event.frame);
        break;
      case "dom-content-loaded":
        this.#syncFrames(true);
        this.emit("domcontentloaded", this);
        break;
      case "load":
        this.#syncFrames(true);
        this.emit("load", this);
        break;
      case "navigated":
        this.#syncFrames(true);
        break;
      case "frame-added":
      case "frame-removed":
        this.#syncFrames(true);
        break;
      case "window-opened":
        this.#context.materializeOpenedTabs();
        break;
      default:
        break;
    }
  }

  #syncFrames(emitEvents: boolean): void {
    if (this.isClosed()) return;
    let infos: FrameInfo[];
    try {
      infos = this.raw.frames();
    } catch {
      return;
    }
    const seen = new Set<bigint>();
    for (const info of infos) {
      seen.add(info.id);
      let frame = this.#frames.get(info.id);
      if (frame === undefined) {
        frame = new PlaywrightFrame(this, info.id);
        this.#frames.set(info.id, frame);
        if (emitEvents) this.emit("frameattached", frame);
      }
      frame.update(
        info.parent === undefined
          ? { url: info.url }
          : { parent: info.parent, url: info.url },
      );
    }
    for (const [id, frame] of [...this.#frames]) {
      if (seen.has(id)) continue;
      this.#frames.delete(id);
      frame.detach();
      if (emitEvents) this.emit("framedetached", frame);
    }
  }

  async #evaluate<R, Arg>(
    frameId: bigint,
    fn: string | ((arg: Arg) => R | Promise<R>),
    arg: Arg | undefined,
    timeoutMs: number,
  ): Promise<R> {
    this.#assertOpen();
    const id = nextEvaluateId();
    const argLiteral =
      arg === undefined ? "undefined" : (JSON.stringify(arg) ?? "undefined");
    const call =
      typeof fn === "string"
        ? `eval(${JSON.stringify(fn)})`
        : `(${fn.toString()})(arg)`;
    const script = buildEvaluateScript(call, argLiteral, id);
    const budgetMs = Math.max(1, Math.ceil(timeoutMs));
    const first = parseEvaluateOutcome(
      this.raw.evaluate(script, { frame: frameId, timeoutMs: budgetMs }),
    );
    if (first.state === "done") return first.value as R;
    if (first.state === "error") throw evaluatePageError(first);
    const pollScript = buildEvaluatePollScript(id);
    const deadline = nowMs() + timeoutMs;
    try {
      for (;;) {
        const check = parseEvaluateOutcome(
          this.raw.evaluate(pollScript, { frame: frameId, timeoutMs: budgetMs }),
        );
        if (check.state === "done") return check.value as R;
        if (check.state === "error") throw evaluatePageError(check);
        const remaining = deadline - nowMs();
        if (remaining <= 0) {
          throw new PlaywrightTimeoutError(
            `evaluate timed out after ${timeoutMs}ms`,
          );
        }
        this.raw.step();
        await this.raw.waitForWake(
          Math.min(remaining, EVALUATE_POLL_INTERVAL_MS),
        );
      }
    } finally {
      if (!this.isClosed()) {
        this.raw.evaluate(pollScript, { frame: frameId, timeoutMs: 1_000 });
      }
    }
  }

  #navigationOptions(
    options: PlaywrightGotoOptions | undefined,
    fallbackTimeoutMs: number,
  ): NavigationOptions {
    const navigation: NavigationOptions = {
      timeoutMs: options?.timeout ?? fallbackTimeoutMs,
    };
    if (options?.waitUntil !== undefined) {
      navigation.waitUntil = options.waitUntil;
    }
    if (options?.signal !== undefined) navigation.signal = options.signal;
    return navigation;
  }

  #lastResponse(result: NavigationResult): PlaywrightResponse | null {
    const response = this.raw.lastResponse();
    return response === null ? null : new PlaywrightResponse(response, result);
  }

  #locatorStep(step: LocatorStep): PlaywrightLocator {
    return new PlaywrightLocator(this, [step], this.#testIdAttribute);
  }

  #assertOpen(): void {
    if (this.isClosed()) throw new PlaywrightError("page is closed");
  }
}

export class PlaywrightLocator {
  readonly #page: PlaywrightPage;
  readonly #steps: readonly LocatorStep[];
  readonly #testIdAttribute: string;
  readonly #frameId: bigint;

  constructor(
    page: PlaywrightPage,
    steps: readonly LocatorStep[],
    testIdAttribute: string,
    frameId: bigint = 0n,
  ) {
    this.#page = page;
    this.#steps = steps;
    this.#testIdAttribute = testIdAttribute;
    this.#frameId = frameId;
  }

  locator(
    selector: string,
    options?: PlaywrightFilterOptions,
  ): PlaywrightLocator {
    const base = this.#withSteps(parseSelector(selector));
    return options === undefined ? base : base.filter(options);
  }

  getByRole(
    role: string,
    options?: PlaywrightRoleOptions,
  ): PlaywrightLocator {
    const stepOptions = roleStepOptions(options);
    return this.#withStep(
      Object.keys(stepOptions).length === 0
        ? { kind: "role", role }
        : { kind: "role", role, options: stepOptions },
    );
  }

  getByText(
    text: string | RegExp,
    options?: PlaywrightTextOptions,
  ): PlaywrightLocator {
    return this.#withStep({
      kind: "text",
      text: toTextMatchSpec(text, options?.exact ?? false),
    });
  }

  getByLabel(
    text: string | RegExp,
    options?: PlaywrightTextOptions,
  ): PlaywrightLocator {
    return this.#withStep({
      kind: "label",
      text: toTextMatchSpec(text, options?.exact ?? false),
    });
  }

  getByPlaceholder(
    text: string | RegExp,
    options?: PlaywrightTextOptions,
  ): PlaywrightLocator {
    return this.#withStep({
      kind: "placeholder",
      text: toTextMatchSpec(text, options?.exact ?? false),
    });
  }

  getByTestId(testId: string | RegExp): PlaywrightLocator {
    return this.#withStep({
      kind: "testid",
      testId: toTextMatchSpec(testId),
      attribute: this.#testIdAttribute,
    });
  }

  getByAltText(
    text: string | RegExp,
    options?: PlaywrightTextOptions,
  ): PlaywrightLocator {
    return this.#withStep({
      kind: "alt",
      text: toTextMatchSpec(text, options?.exact ?? false),
    });
  }

  getByTitle(
    text: string | RegExp,
    options?: PlaywrightTextOptions,
  ): PlaywrightLocator {
    return this.#withStep({
      kind: "title",
      text: toTextMatchSpec(text, options?.exact ?? false),
    });
  }

  first(): PlaywrightLocator {
    return this.nth(0);
  }

  last(): PlaywrightLocator {
    return this.nth(-1);
  }

  nth(index: number): PlaywrightLocator {
    return this.#withStep({ kind: "nth", index });
  }

  filter(options: PlaywrightFilterOptions): PlaywrightLocator {
    const stepOptions: FilterStepOptions = {};
    if (options.hasText !== undefined) {
      stepOptions.hasText = toTextMatchSpec(options.hasText);
    }
    if (options.hasNotText !== undefined) {
      stepOptions.hasNotText = toTextMatchSpec(options.hasNotText);
    }
    if (options.has !== undefined) stepOptions.has = options.has.#steps;
    if (options.hasNot !== undefined) {
      stepOptions.hasNot = options.hasNot.#steps;
    }
    return this.#withStep({ kind: "filter", options: stepOptions });
  }

  async click(options: PlaywrightClickOptions = {}): Promise<void> {
    if (this.#usesHandles()) {
      const handle = await this.#withAutoWait(options, () =>
        this.#singleHandle(options.force !== true, true),
      );
      const target = this.#boxOf(handle);
      await this.#pointerClick(
        target.cx,
        target.cy,
        mouseButtonCode(options.button),
        options.clickCount ?? 1,
        modifierMask(options.modifiers),
      );
      return;
    }
    const target = await this.#pointer(options.force !== true, options);
    await this.#pointerClick(
      target.cx,
      target.cy,
      mouseButtonCode(options.button),
      1,
      modifierMask(options.modifiers),
    );
  }

  async dblclick(options: PlaywrightClickOptions = {}): Promise<void> {
    if (this.#usesHandles()) {
      const handle = await this.#withAutoWait(options, () =>
        this.#singleHandle(options.force !== true, true),
      );
      const target = this.#boxOf(handle);
      await this.#pointerClick(
        target.cx,
        target.cy,
        mouseButtonCode(options.button),
        2,
        modifierMask(options.modifiers),
      );
      return;
    }
    const target = await this.#pointer(options.force !== true, options);
    await this.#pointerClick(
      target.cx,
      target.cy,
      mouseButtonCode(options.button),
      2,
      modifierMask(options.modifiers),
    );
  }

  async hover(options?: PlaywrightActionOptions): Promise<void> {
    if (this.#usesHandles()) {
      const handle = await this.#withAutoWait(options, () =>
        this.#singleHandle(false, true),
      );
      const target = this.#boxOf(handle);
      this.#page.raw.dispatchInput({
        tag: "pointer-move",
        val: {
          x: target.cx,
          y: target.cy,
          button: 0,
          modifiers: modifierMask(options?.modifiers),
        },
      });
      await this.#pump();
      return;
    }
    const target = await this.#pointer(false, options);
    this.#page.raw.dispatchInput({
      tag: "pointer-move",
      val: {
        x: target.cx,
        y: target.cy,
        button: 0,
        modifiers: modifierMask(options?.modifiers),
      },
    });
    await this.#pump();
  }

  async fill(
    value: string,
    options?: PlaywrightActionOptions,
  ): Promise<void> {
    if (this.#usesHandles()) {
      const handle = await this.#withAutoWait(options, () => {
        const resolved = this.#singleHandle(true, true);
        if (!this.#stateOf(resolved).editable) {
          throw new RetryableLocatorError("not-editable", "element is not editable");
        }
        return resolved;
      });
      this.#page.raw.focusNode(handle);
      const selectAll = `(function () {
  const element = document.activeElement;
  if (!element) return;
  if (typeof element.select === "function") {
    element.select();
  } else if (element.isContentEditable) {
    const range = document.createRange();
    range.selectNodeContents(element);
    const selection = getSelection();
    if (selection) {
      selection.removeAllRanges();
      selection.addRange(range);
    }
  }
})();`;
      this.#page.raw.evaluate(selectAll, { frame: handle.frame, timeoutMs: 1_000 });
      if (value === "") {
        this.#page.raw.dispatchInput({ tag: "key-down", val: "\uE003" });
        this.#page.raw.dispatchInput({ tag: "key-up", val: "\uE003" });
      } else {
        this.#page.raw.dispatchInput({ tag: "insert-text", val: value });
      }
      this.#dispatchChange(handle.frame);
      await this.#pump();
      return;
    }
    await this.#waitOperation(
      {
        kind: "prepareFill",
        strict: true,
        mode: "select-all",
      },
      options,
    );
    if (value === "") {
      this.#page.raw.dispatchInput({ tag: "key-down", val: "\uE003" });
      this.#page.raw.dispatchInput({ tag: "key-up", val: "\uE003" });
    } else {
      this.#page.raw.dispatchInput({ tag: "insert-text", val: value });
    }
    await this.#waitOperation({ kind: "dispatchChange", strict: true }, options);
    await this.#pump();
  }

  async clear(options?: PlaywrightActionOptions): Promise<void> {
    await this.fill("", options);
  }

  async press(
    key: string,
    options?: PlaywrightActionOptions,
  ): Promise<void> {
    if (this.#usesHandles()) {
      const handle = await this.#withAutoWait(options, () =>
        this.#singleHandle(true, false),
      );
      this.#page.raw.focusNode(handle);
      await this.#page.keyboard.press(key, {
        ...(options?.modifiers === undefined
          ? {}
          : { modifiers: options.modifiers }),
      });
      return;
    }
    await this.#waitOperation({ kind: "focus", strict: true }, options);
    await this.#page.keyboard.press(key, {
      ...(options?.modifiers === undefined
        ? {}
        : { modifiers: options.modifiers }),
    });
  }

  async pressSequentially(
    text: string,
    options?: PlaywrightActionOptions,
  ): Promise<void> {
    if (this.#usesHandles()) {
      const handle = await this.#withAutoWait(options, () =>
        this.#singleHandle(true, true),
      );
      this.#page.raw.focusNode(handle);
      await this.#page.keyboard.type(text);
      return;
    }
    await this.#waitOperation(
      { kind: "prepareFill", strict: true, mode: "caret-end" },
      options,
    );
    await this.#page.keyboard.type(text);
  }

  async check(options?: PlaywrightActionOptions): Promise<void> {
    if (this.#usesHandles()) {
      const handle = await this.#withAutoWait(options, () =>
        this.#singleHandle(true, true),
      );
      if (this.#stateOf(handle).checked === true) return;
      const target = this.#boxOf(handle);
      await this.#pointerClick(
        target.cx,
        target.cy,
        0,
        1,
        modifierMask(options?.modifiers),
      );
      return;
    }
    const target = await this.#pointer(true, options);
    if (target.checked) return;
    await this.#pointerClick(
      target.cx,
      target.cy,
      0,
      1,
      modifierMask(options?.modifiers),
    );
  }

  async uncheck(options?: PlaywrightActionOptions): Promise<void> {
    if (this.#usesHandles()) {
      const handle = await this.#withAutoWait(options, () =>
        this.#singleHandle(true, true),
      );
      if (this.#stateOf(handle).checked !== true) return;
      const target = this.#boxOf(handle);
      await this.#pointerClick(
        target.cx,
        target.cy,
        0,
        1,
        modifierMask(options?.modifiers),
      );
      return;
    }
    const target = await this.#pointer(true, options);
    if (!target.checked) return;
    await this.#pointerClick(
      target.cx,
      target.cy,
      0,
      1,
      modifierMask(options?.modifiers),
    );
  }

  async selectOption(
    values: SelectOptionInput,
    options?: PlaywrightActionOptions,
  ): Promise<string[]> {
    const matchers = normalizeSelectOptions(values);
    if (this.#usesHandles()) {
      const handle = await this.#withAutoWait(options, () =>
        this.#singleHandle(true, true),
      );
      this.#page.raw.focusNode(handle);
      const script = `(function (matchers) {
  const element = document.activeElement;
  if (!element || element.localName !== "select") {
    throw new Error("element is not a select");
  }
  const options = element.options;
  const selected = [];
  const seen = new Set();
  for (let matcherIndex = 0; matcherIndex < matchers.length; matcherIndex += 1) {
    const matcher = matchers[matcherIndex] || {};
    let found = null;
    for (let optionIndex = 0; optionIndex < options.length; optionIndex += 1) {
      const option = options[optionIndex];
      if (matcher.value !== undefined && option.value === matcher.value) {
        found = option;
        break;
      }
      if (matcher.value === undefined && matcher.label !== undefined && option.label === matcher.label) {
        found = option;
        break;
      }
      if (matcher.value === undefined && matcher.label === undefined && matcher.index !== undefined && optionIndex === matcher.index) {
        found = option;
        break;
      }
    }
    if (found && !seen.has(found)) {
      seen.add(found);
      selected.push(found);
    }
  }
  if (selected.length === 0 && matchers.length > 0) {
    throw new Error("no matching option found");
  }
  if (!element.multiple) {
    for (let index = 0; index < options.length; index += 1) {
      options[index].selected = false;
    }
  }
  const result = [];
  for (let index = 0; index < selected.length; index += 1) {
    selected[index].selected = true;
    result.push(selected[index].value);
  }
  element.dispatchEvent(new Event("input", { bubbles: true }));
  element.dispatchEvent(new Event("change", { bubbles: true }));
  return JSON.stringify(result);
})(${JSON.stringify(matchers)})`;
      const result = this.#page.raw.evaluate(script, { frame: handle.frame, timeoutMs: 2_000 });
      await this.#pump();
      return stringArray(JSON.parse(result));
    }
    const outcome = await this.#waitOperation(
      {
        kind: "selectOption",
        strict: true,
        values: matchers,
      },
      options,
    );
    await this.#pump();
    return stringArray(outcome);
  }

  async focus(options?: PlaywrightActionOptions): Promise<void> {
    if (this.#usesHandles()) {
      const handle = await this.#withAutoWait(options, () =>
        this.#singleHandle(false, false, false),
      );
      this.#page.raw.focusNode(handle);
      return;
    }
    await this.#waitOperation({ kind: "focus", strict: true }, options);
  }

  async scrollIntoViewIfNeeded(
    options?: PlaywrightActionOptions,
  ): Promise<void> {
    if (this.#usesHandles()) {
      const handle = await this.#withAutoWait(options, () =>
        this.#singleHandle(false, false),
      );
      this.#page.raw.scrollIntoView(handle);
      return;
    }
    await this.#waitOperation(
      { kind: "scrollIntoView", strict: true },
      options,
    );
  }

  async setInputFiles(
    files: FilePayloads,
    options: { timeout?: number; noWaitAfter?: boolean } = {},
  ): Promise<void> {
    const selector = this.#singleCssSelector();
    if (selector === null) {
      throw new PlaywrightError(
        "locator.setInputFiles requires a single CSS selector",
      );
    }
    await this.#page.setInputFiles(selector, files, options);
  }

  async waitFor(options: PlaywrightWaitForOptions = {}): Promise<void> {
    if (this.#usesHandles()) {
      await this.#waitForHandleState(options);
      return;
    }
    const state = options.state ?? "visible";
    const timeoutMs = options.timeout ?? this.#page.defaultTimeoutMs();
    const deadline = nowMs() + timeoutMs;
    for (;;) {
      if (options.signal?.aborted === true) {
        throw new PlaywrightError(
          `locator ${describeSteps(this.#steps)}: aborted`,
        );
      }
      const outcome = this.#run({ kind: "inspect", strict: false });
      const present = outcome.ok;
      if (!outcome.ok && outcome.kind !== "missing") {
        throw locatorError(this.#steps, outcome);
      }
      const visible = outcome.ok && inspectValue(outcome.value).visible;
      switch (state) {
        case "attached":
          if (present) return;
          break;
        case "detached":
          if (!present) return;
          break;
        case "visible":
          if (visible) return;
          break;
        case "hidden":
          if (!visible) return;
          break;
        default: {
          const exhaustive: never = state;
          return exhaustive;
        }
      }
      const remaining = deadline - nowMs();
      if (remaining <= 0) {
        throw new PlaywrightTimeoutError(
          `locator ${describeSteps(this.#steps)}: timeout ${timeoutMs}ms exceeded waiting for state ${state}`,
        );
      }
      this.#page.raw.step();
      await this.#page.raw.waitForWake(
        Math.min(remaining, AUTO_WAIT_INTERVAL_MS),
        options.signal,
      );
    }
  }

  async textContent(): Promise<string | null> {
    if (this.#usesHandles()) {
      const handle = await this.#withAutoWait(undefined, () =>
        this.#singleHandle(false, false, false),
      );
      return subtreeText(this.#page.raw, handle);
    }
    return (await this.#inspect()).textContent;
  }

  async innerText(): Promise<string> {
    if (this.#usesHandles()) {
      const handle = await this.#withAutoWait(undefined, () =>
        this.#singleHandle(false, false, false),
      );
      return subtreeText(this.#page.raw, handle);
    }
    return (await this.#inspect()).innerText;
  }

  async innerHTML(): Promise<string> {
    if (this.#usesHandles()) {
      throw new PlaywrightError(
        "locator.innerHTML is not supported for role locators",
      );
    }
    return (await this.#inspect()).innerHTML;
  }

  async inputValue(): Promise<string> {
    if (this.#usesHandles()) {
      const state = this.#stateOf(
        await this.#withAutoWait(undefined, () =>
          this.#singleHandle(false, false, false),
        ),
      );
      return state.value ?? "";
    }
    return (await this.#inspect()).value ?? "";
  }

  async getAttribute(name: string): Promise<string | null> {
    if (this.#usesHandles()) {
      const handle = await this.#withAutoWait(undefined, () =>
        this.#singleHandle(false, false, false),
      );
      return nodeAttribute(this.#page.raw, handle, name) ?? null;
    }
    const outcome = await this.#waitOperation(
      { kind: "getAttribute", name, strict: true },
      undefined,
    );
    return typeof outcome === "string" ? outcome : null;
  }

  async boundingBox(): Promise<BoundingBox | null> {
    if (this.#usesHandles()) {
      const handle = await this.#withAutoWait(undefined, () =>
        this.#singleHandle(false, false, false),
      );
      return this.#page.raw.nodeBox(handle);
    }
    return (await this.#inspect()).box;
  }

  async evaluate<R, Arg = undefined>(
    fn: (element: unknown, arg: Arg) => R,
    arg?: Arg,
  ): Promise<R> {
    if (this.#usesHandles()) {
      throw new PlaywrightError(
        "locator.evaluate is not supported for role locators",
      );
    }
    const outcome = await this.#waitOperation(
      {
        kind: "evaluate",
        strict: true,
        fnSource: fn.toString(),
        argJson: JSON.stringify(arg ?? null) ?? "null",
      },
      undefined,
    );
    return outcome as R;
  }

  async evaluateAll<R, Arg = undefined>(
    fn: (elements: unknown[], arg: Arg) => R,
    arg?: Arg,
  ): Promise<R> {
    if (this.#usesHandles()) {
      throw new PlaywrightError(
        "locator.evaluateAll is not supported for role locators",
      );
    }
    const outcome = await this.#waitOperation(
      {
        kind: "evaluateAll",
        fnSource: fn.toString(),
        argJson: JSON.stringify(arg ?? null) ?? "null",
      },
      undefined,
    );
    return outcome as R;
  }

  async isVisible(): Promise<boolean> {
    if (this.#usesHandles()) {
      const handles = this.#resolveHandles();
      if (handles.length === 0) return false;
      const handle = this.#strictHandle(handles);
      const state = this.#stateOf(handle);
      const box = this.#page.raw.nodeBox(handle);
      return (
        state.visible &&
        box !== null &&
        box.width > 0 &&
        box.height > 0
      );
    }
    const outcome = this.#run({ kind: "inspect", strict: false });
    if (!outcome.ok) {
      if (outcome.kind === "missing") return false;
      throw locatorError(this.#steps, outcome);
    }
    return inspectValue(outcome.value).visible;
  }

  async isHidden(): Promise<boolean> {
    return !(await this.isVisible());
  }

  async isEnabled(): Promise<boolean> {
    if (this.#usesHandles()) {
      const handles = this.#resolveHandles();
      if (handles.length === 0) return false;
      return this.#stateOf(this.#strictHandle(handles)).enabled;
    }
    const outcome = this.#run({ kind: "inspect", strict: false });
    if (!outcome.ok) {
      if (outcome.kind === "missing") return false;
      throw locatorError(this.#steps, outcome);
    }
    return inspectValue(outcome.value).enabled;
  }

  async isDisabled(): Promise<boolean> {
    if (this.#usesHandles()) {
      const handles = this.#resolveHandles();
      if (handles.length === 0) return false;
      return !this.#stateOf(this.#strictHandle(handles)).enabled;
    }
    const outcome = this.#run({ kind: "inspect", strict: false });
    if (!outcome.ok) {
      if (outcome.kind === "missing") return false;
      throw locatorError(this.#steps, outcome);
    }
    return !inspectValue(outcome.value).enabled;
  }

  async isChecked(): Promise<boolean> {
    if (this.#usesHandles()) {
      const handles = this.#resolveHandles();
      if (handles.length === 0) return false;
      return this.#stateOf(this.#strictHandle(handles)).checked === true;
    }
    const outcome = this.#run({ kind: "inspect", strict: false });
    if (!outcome.ok) {
      if (outcome.kind === "missing") return false;
      throw locatorError(this.#steps, outcome);
    }
    return inspectValue(outcome.value).checked;
  }

  async count(): Promise<number> {
    if (this.#usesHandles()) {
      return this.#resolveHandles().length;
    }
    return numberValue(await this.#waitOperation({ kind: "count" }, undefined));
  }

  async all(): Promise<PlaywrightLocator[]> {
    const total = await this.count();
    return Array.from({ length: total }, (_, index) => this.nth(index));
  }

  async allTextContents(): Promise<string[]> {
    if (this.#usesHandles()) {
      return this.#resolveHandles().map((handle) =>
        subtreeText(this.#page.raw, handle),
      );
    }
    return stringArray(
      await this.#waitOperation({ kind: "allTextContents" }, undefined),
    );
  }

  async allInnerTexts(): Promise<string[]> {
    if (this.#usesHandles()) {
      return this.#resolveHandles().map((handle) =>
        subtreeText(this.#page.raw, handle),
      );
    }
    return stringArray(
      await this.#waitOperation({ kind: "allInnerTexts" }, undefined),
    );
  }

  async screenshot(
    options?: PlaywrightScreenshotOptions,
  ): Promise<Uint8Array> {
    if (this.#usesHandles()) {
      const handle = await this.#withAutoWait(undefined, () =>
        this.#singleHandle(false, true),
      );
      const box = this.#boxOf(handle);
      return this.#page.screenshot({
        ...(options ?? {}),
        clip: {
          x: box.x,
          y: box.y,
          width: box.width,
          height: box.height,
        },
      });
    }
    const target = await this.#pointer(false, undefined);
    return this.#page.screenshot({
      ...(options ?? {}),
      clip: {
        x: target.x,
        y: target.y,
        width: target.width,
        height: target.height,
      },
    });
  }

  async ariaSnapshot(): Promise<string> {
    const handle =
      this.#usesHandles()
        ? await this.#withAutoWait(undefined, () =>
            this.#singleHandle(false, false, false),
          )
        : this.#singleCssHandle();
    const tree = this.#page.raw.getFullAXTree({
      root: handle,
      includeIgnored: false,
      includeText: true,
      includeFrames: false,
      maxNodes: 0,
    });
    return ariaSnapshot(tree);
  }

  #usesHandles(): boolean {
    return this.#steps.some(
      (step) => step.kind === "role" || step.kind === "label",
    );
  }

  #singleCssSelector(): string | null {
    const first = this.#steps[0];
    if (this.#steps.length !== 1 || first === undefined) return null;
    return first.kind === "css" ? first.selector : null;
  }

  #singleCssHandle(): NodeHandle {
    const handles = resolveHandleSteps(
      this.#page.raw,
      this.#steps,
      [undefined],
    );
    const handle = handles[0];
    if (handle === undefined) {
      throw new PlaywrightError(
        `locator ${describeSteps(this.#steps)}: no matching element`,
      );
    }
    return handle;
  }

  #resolveHandles(): NodeHandle[] {
    try {
      return resolveHandleSteps(this.#page.raw, this.#steps, [undefined]);
    } catch (error) {
      if (isRetryableDomError(error)) {
        throw new RetryableLocatorError("stale", "document changed");
      }
      throw error;
    }
  }

  #strictHandle(handles: NodeHandle[]): NodeHandle {
    const handle = handles[0];
    if (handle === undefined) {
      throw new PlaywrightError(
        `locator ${describeSteps(this.#steps)}: no matching element`,
      );
    }
    if (handles.length > 1) {
      throw new PlaywrightStrictModeError(
        `locator ${describeSteps(this.#steps)}: strict mode violation: ${handles.length} elements match`,
        handles.length,
      );
    }
    return handle;
  }

  #stateOf(handle: NodeHandle): NodeState {
    try {
      return this.#page.raw.nodeState(handle);
    } catch (error) {
      if (isRetryableDomError(error)) {
        throw new RetryableLocatorError("stale", "element handle is stale");
      }
      throw error;
    }
  }

  #boxOf(handle: NodeHandle): {
    x: number;
    y: number;
    width: number;
    height: number;
    cx: number;
    cy: number;
  } {
    let box;
    try {
      box = this.#page.raw.nodeBox(handle);
    } catch (error) {
      if (isRetryableDomError(error)) {
        throw new RetryableLocatorError("stale", "element handle is stale");
      }
      throw error;
    }
    if (box === null || box.width <= 0 || box.height <= 0) {
      throw new RetryableLocatorError("zero-box", "element has no box");
    }
    return {
      x: box.x,
      y: box.y,
      width: box.width,
      height: box.height,
      cx: box.x + box.width / 2,
      cy: box.y + box.height / 2,
    };
  }

  #singleHandle(
    requireEnabled: boolean,
    scroll: boolean,
    requireVisible = true,
  ): NodeHandle {
    const handles = this.#resolveHandles();
    if (handles.length === 0) {
      throw new RetryableLocatorError("missing", "no matching element");
    }
    const handle = this.#strictHandle(handles);
    const state = this.#stateOf(handle);
    if (requireEnabled && !state.enabled) {
      throw new RetryableLocatorError("disabled", "element is disabled");
    }
    if (requireVisible) {
      if (!state.visible) {
        throw new RetryableLocatorError("hidden", "element is not visible");
      }
      this.#boxOf(handle);
    }
    if (scroll) this.#page.raw.scrollIntoView(handle);
    return handle;
  }

  async #withAutoWait<T>(
    options: PlaywrightActionOptions | undefined,
    run: () => T,
  ): Promise<T> {
    const timeoutMs = options?.timeout ?? this.#page.defaultTimeoutMs();
    const deadline = nowMs() + timeoutMs;
    for (;;) {
      if (options?.signal?.aborted === true) {
        throw new PlaywrightError(
          `locator ${describeSteps(this.#steps)}: aborted`,
        );
      }
      try {
        return run();
      } catch (error) {
        if (!(error instanceof RetryableLocatorError)) throw error;
        const remaining = deadline - nowMs();
        if (remaining <= 0) {
          throw new PlaywrightTimeoutError(
            `locator ${describeSteps(this.#steps)}: timeout ${timeoutMs}ms exceeded`,
          );
        }
        this.#page.raw.step();
        await this.#page.raw.waitForWake(
          Math.min(remaining, AUTO_WAIT_INTERVAL_MS),
          options?.signal,
        );
      }
    }
  }

  async #waitForHandleState(
    options: PlaywrightWaitForOptions,
  ): Promise<void> {
    const state = options.state ?? "visible";
    const timeoutMs = options.timeout ?? this.#page.defaultTimeoutMs();
    const deadline = nowMs() + timeoutMs;
    for (;;) {
      if (options.signal?.aborted === true) {
        throw new PlaywrightError(
          `locator ${describeSteps(this.#steps)}: aborted`,
        );
      }
      const handles = this.#resolveHandles();
      const present = handles.length > 0;
      const visible =
        present &&
        handles.some((handle) => {
          try {
            const value = this.#stateOf(handle);
            const box = this.#page.raw.nodeBox(handle);
            return (
              value.visible &&
              box !== null &&
              box.width > 0 &&
              box.height > 0
            );
          } catch (error) {
            if (isRetryableDomError(error)) return false;
            throw error;
          }
        });
      switch (state) {
        case "attached":
          if (present) return;
          break;
        case "detached":
          if (!present) return;
          break;
        case "visible":
          if (visible) return;
          break;
        case "hidden":
          if (!visible) return;
          break;
        default: {
          const exhaustive: never = state;
          return exhaustive;
        }
      }
      const remaining = deadline - nowMs();
      if (remaining <= 0) {
        throw new PlaywrightTimeoutError(
          `locator ${describeSteps(this.#steps)}: timeout ${timeoutMs}ms exceeded waiting for state ${state}`,
        );
      }
      this.#page.raw.step();
      await this.#page.raw.waitForWake(
        Math.min(remaining, AUTO_WAIT_INTERVAL_MS),
        options.signal,
      );
    }
  }

  #dispatchChange(frame: bigint): void {
    try {
      this.#page.raw.evaluate(
        `(function () {
  const element = document.activeElement;
  if (element) element.dispatchEvent(new Event("change", { bubbles: true }));
})();`,
        { frame, timeoutMs: 1_000 },
      );
    } catch {
    }
  }

  #withStep(step: LocatorStep): PlaywrightLocator {
    return new PlaywrightLocator(
      this.#page,
      [...this.#steps, step],
      this.#testIdAttribute,
      this.#frameId,
    );
  }

  #withSteps(steps: readonly LocatorStep[]): PlaywrightLocator {
    return new PlaywrightLocator(
      this.#page,
      [...this.#steps, ...steps],
      this.#testIdAttribute,
      this.#frameId,
    );
  }

  async #pointer(
    requireEnabled: boolean,
    options: PlaywrightActionOptions | undefined,
  ): Promise<PointerTarget> {
    const outcome = await this.#waitOperation(
      {
        kind: "preparePointer",
        strict: true,
        requireEnabled,
        scroll: true,
      },
      options,
    );
    return pointerTarget(outcome);
  }

  async #pointerClick(
    x: number,
    y: number,
    button: number,
    clickCount: number,
    modifiers: number,
  ): Promise<void> {
    this.#page.raw.dispatchInput({
      tag: "pointer-move",
      val: { x, y, button, modifiers },
    });
    if (clickCount === 2) {
      this.#page.raw.dispatchInput({
        tag: "double-click",
        val: { x, y, button, modifiers },
      });
    } else {
      this.#page.raw.dispatchInput({
        tag: "pointer-down",
        val: { x, y, button, modifiers },
      });
      this.#page.raw.dispatchInput({
        tag: "pointer-up",
        val: { x, y, button, modifiers },
      });
    }
    await this.#pump();
  }

  async #pump(): Promise<void> {
    const result: StepResult = this.#page.raw.step();
    if (result.inFlight > 0) {
      await this.#page.raw.waitForWake(SETTLE_INTERVAL_MS);
      this.#page.raw.step();
    }
  }

  async #inspect(): Promise<InspectValue> {
    return inspectValue(
      await this.#waitOperation(
        { kind: "inspect", strict: true },
        undefined,
      ),
    );
  }

  #run(operation: LocatorOperation): LocatorOutcome {
    const source = compileLocatorScript(this.#steps, operation);
    const raw = this.#page.raw.evaluate(source, {
      frame: this.#frameId,
      timeoutMs: Math.max(1, Math.ceil(this.#page.defaultTimeoutMs())),
    });
    let parsed: unknown;
    try {
      parsed = JSON.parse(raw);
    } catch {
      throw new PlaywrightError(
        `locator ${describeSteps(this.#steps)}: invalid evaluation result`,
      );
    }
    return parseLocatorOutcome(parsed);
  }

  async #waitOperation(
    operation: LocatorOperation,
    options: PageTimeoutOptions | undefined,
  ): Promise<unknown> {
    const timeoutMs = options?.timeout ?? this.#page.defaultTimeoutMs();
    const deadline = nowMs() + timeoutMs;
    for (;;) {
      if (options?.signal?.aborted === true) {
        throw new PlaywrightError(
          `locator ${describeSteps(this.#steps)}: aborted`,
        );
      }
      const outcome = this.#run(operation);
      if (outcome.ok) return outcome.value;
      if (!RETRYABLE_LOCATOR_KINDS.has(outcome.kind)) {
        throw locatorError(this.#steps, outcome);
      }
      const remaining = deadline - nowMs();
      if (remaining <= 0) {
        throw new PlaywrightTimeoutError(
          `locator ${describeSteps(this.#steps)}: timeout ${timeoutMs}ms exceeded during ${operation.kind}`,
        );
      }
      this.#page.raw.step();
      await this.#page.raw.waitForWake(
        Math.min(remaining, AUTO_WAIT_INTERVAL_MS),
        options?.signal,
      );
    }
  }
}

export class PlaywrightKeyboard {
  readonly #raw: BrowserTab;

  constructor(raw: BrowserTab) {
    this.#raw = raw;
  }

  async down(key: string): Promise<void> {
    this.#raw.dispatchInput({
      tag: "key-down",
      val: mapKeyToWebDriver(key),
    });
  }

  async up(key: string): Promise<void> {
    this.#raw.dispatchInput({
      tag: "key-up",
      val: mapKeyToWebDriver(key),
    });
  }

  async press(
    chord: string,
    options: PlaywrightKeyboardOptions = {},
  ): Promise<void> {
    const parsed = parseKeyChord(chord);
    const modifiers = new Set<string>(parsed.modifiers);
    for (const modifier of options.modifiers ?? []) {
      modifiers.add(mapKeyToWebDriver(modifier));
    }
    for (const modifier of modifiers) {
      this.#raw.dispatchInput({ tag: "key-down", val: modifier });
    }
    this.#raw.dispatchInput({ tag: "key-down", val: parsed.key });
    this.#raw.dispatchInput({ tag: "key-up", val: parsed.key });
    for (const modifier of [...modifiers].reverse()) {
      this.#raw.dispatchInput({ tag: "key-up", val: modifier });
    }
    this.#raw.step();
  }

  async type(
    text: string,
    options: PlaywrightKeyboardOptions = {},
  ): Promise<void> {
    for (const character of Array.from(text)) {
      this.#raw.dispatchInput({ tag: "key-down", val: character });
      this.#raw.dispatchInput({ tag: "key-up", val: character });
      if (options.delay !== undefined && options.delay > 0) {
        await delay(options.delay);
      }
    }
  }

  async insertText(text: string): Promise<void> {
    this.#raw.dispatchInput({ tag: "insert-text", val: text });
  }
}

export class PlaywrightMouse {
  readonly #raw: BrowserTab;
  #x = 0;
  #y = 0;

  constructor(raw: BrowserTab) {
    this.#raw = raw;
  }

  async move(x: number, y: number): Promise<void> {
    this.#x = x;
    this.#y = y;
    this.#raw.dispatchInput({
      tag: "pointer-move",
      val: { x, y, button: 0 },
    });
  }

  async down(options: PlaywrightMouseOptions = {}): Promise<void> {
    this.#raw.dispatchInput({
      tag: "pointer-down",
      val: {
        x: this.#x,
        y: this.#y,
        button: mouseButtonCode(options.button),
        modifiers: modifierMask(options.modifiers),
      },
    });
  }

  async up(options: PlaywrightMouseOptions = {}): Promise<void> {
    this.#raw.dispatchInput({
      tag: "pointer-up",
      val: {
        x: this.#x,
        y: this.#y,
        button: mouseButtonCode(options.button),
        modifiers: modifierMask(options.modifiers),
      },
    });
  }

  async click(
    x: number,
    y: number,
    options: PlaywrightClickOptions = {},
  ): Promise<void> {
    this.#x = x;
    this.#y = y;
    const button = mouseButtonCode(options.button);
    const modifiers = modifierMask(options.modifiers);
    this.#raw.dispatchInput({
      tag: "pointer-move",
      val: { x, y, button, modifiers },
    });
    if ((options.clickCount ?? 1) === 2) {
      this.#raw.dispatchInput({
        tag: "double-click",
        val: { x, y, button, modifiers },
      });
    } else {
      this.#raw.dispatchInput({
        tag: "pointer-down",
        val: { x, y, button, modifiers },
      });
      this.#raw.dispatchInput({
        tag: "pointer-up",
        val: { x, y, button, modifiers },
      });
    }
    this.#raw.step();
  }

  async dblclick(
    x: number,
    y: number,
    options: PlaywrightMouseOptions = {},
  ): Promise<void> {
    this.#x = x;
    this.#y = y;
    const button = mouseButtonCode(options.button);
    const modifiers = modifierMask(options.modifiers);
    this.#raw.dispatchInput({
      tag: "pointer-move",
      val: { x, y, button, modifiers },
    });
    this.#raw.dispatchInput({
      tag: "double-click",
      val: { x, y, button, modifiers },
    });
    this.#raw.step();
  }

  async wheel(deltaX: number, deltaY: number): Promise<void> {
    this.#raw.dispatchInput({
      tag: "wheel",
      val: { x: this.#x, y: this.#y, deltaX, deltaY },
    });
  }
}
