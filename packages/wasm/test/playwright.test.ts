import { describe, expect, test } from "bun:test";
import { readFile } from "node:fs/promises";

import { createTinyBrowser } from "../src/index.js";
import type {
  AxNode,
  AxProperty,
  AxTree,
  AxTreeOptions,
  ContentSize,
  CoreModuleLoader,
  DomRect,
  EngineExports,
  FetchHeader,
  FetchOutcome,
  FrameEvent,
  FrameInfo,
  Instantiate,
  NavigationResponse,
  NodeHandle,
  NodeState,
  RawUserContext,
  RawUserContextOptions,
  RawBrowser,
  RawBrowserOptions,
  RawCdpSession,
  RawEngine,
  RawExtensionAction,
  RawExtensionGrant,
  RawExtensionSource,
  RawGotoOutcome,
  RawIdentitySpec,
  RawInputEvent,
  RawInstalledExtension,
  RawOpenedTab,
  RawScreenshotRequest,
  RawTab,
  RawWebDriverCore,
  RenderedFrame,
  Transport,
  UploadFile,
  WitCookie,
  WitHistoryEntry,
  WitStorageEntry,
  WitStorageState,
  WitTabState,
} from "../src/index.js";
import {
  createPlaywright,
  PlaywrightError,
  PlaywrightNavigationError,
  PlaywrightStrictModeError,
  PlaywrightTimeoutError,
} from "../src/playwright.js";
import type {
  CreatePlaywrightOptions,
  PlaywrightBrowser,
  PlaywrightPage,
} from "../src/playwright.js";
import { resourceDispose } from "../src/types.js";

function identityUserAgent(identity: RawIdentitySpec | undefined): string {
  if (identity === undefined) return "tinybrowser";
  switch (identity.tag) {
    case "tinybrowser":
      return "tinybrowser";
    case "chrome":
      return "Chrome";
    case "custom":
      return identity.val;
  }
}

const VOID_TAGS: ReadonlySet<string> = new Set([
  "area",
  "base",
  "br",
  "col",
  "embed",
  "hr",
  "img",
  "input",
  "link",
  "meta",
  "param",
  "source",
  "track",
  "wbr",
]);
const EDITABLE_EXCLUDED_TYPES: ReadonlySet<string> = new Set([
  "button",
  "submit",
  "reset",
  "checkbox",
  "radio",
  "file",
  "image",
  "range",
  "color",
  "hidden",
]);

interface FakeRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

function escapeText(value: string): string {
  return value
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}

function escapeAttribute(value: string): string {
  return escapeText(value).replace(/"/g, "&quot;");
}

function decodeEntities(value: string): string {
  return value
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&nbsp;/g, " ")
    .replace(/&amp;/g, "&");
}

function matchesCompound(element: FakeElement, selector: string): boolean {
  let index = 0;
  let tag = "";
  while (
    index < selector.length &&
    /[a-zA-Z0-9-]/.test(selector.charAt(index))
  ) {
    tag += selector.charAt(index).toLowerCase();
    index += 1;
  }
  if (tag !== "" && element.localName !== tag) return false;
  if (selector.charAt(index) === "*") index += 1;
  while (index < selector.length) {
    const marker = selector.charAt(index);
    if (marker === "#") {
      index += 1;
      const start = index;
      while (index < selector.length && /[a-zA-Z0-9_-]/.test(selector.charAt(index))) {
        index += 1;
      }
      if (element.getAttribute("id") !== selector.slice(start, index)) {
        return false;
      }
      continue;
    }
    if (marker === ".") {
      index += 1;
      const start = index;
      while (index < selector.length && /[a-zA-Z0-9_-]/.test(selector.charAt(index))) {
        index += 1;
      }
      const classes = (element.getAttribute("class") ?? "").split(/\s+/);
      if (!classes.includes(selector.slice(start, index))) return false;
      continue;
    }
    if (marker === "[") {
      const end = selector.indexOf("]", index);
      if (end === -1) return false;
      const body = selector.slice(index + 1, end);
      const equals = body.indexOf("=");
      const name = (equals === -1 ? body : body.slice(0, equals)).trim();
      const rawValue =
        equals === -1
          ? undefined
          : body
              .slice(equals + 1)
              .trim()
              .replace(/^["']/, "")
              .replace(/["']$/, "");
      const value = element.getAttribute(name);
      if (value === null) return false;
      if (rawValue !== undefined && value !== rawValue) return false;
      index = end + 1;
      continue;
    }
    return false;
  }
  return true;
}

function matchesSelector(element: FakeElement, selector: string): boolean {
  for (const part of selector.split(",")) {
    const trimmed = part.trim();
    if (trimmed !== "" && matchesCompound(element, trimmed)) return true;
  }
  return false;
}

function isEditableElement(element: FakeElement): boolean {
  if (element.localName === "textarea") return true;
  if (element.localName === "input") {
    return !EDITABLE_EXCLUDED_TYPES.has(element.type.toLowerCase());
  }
  return element.isContentEditable;
}

function isPrintableKey(value: string): boolean {
  return Array.from(value).length === 1 && !/[\uE000-\uF8FF]/.test(value);
}

function isVisible(element: FakeElement): boolean {
  let node: FakeElement | null = element;
  while (node !== null) {
    if (node.style.display === "none" || node.style.visibility === "hidden") {
      return false;
    }
    node = node.parentElement;
  }
  const rect = element.getBoundingClientRect();
  return element.isConnected && rect.width > 0 && rect.height > 0;
}

function isEditable(element: FakeElement): boolean {
  return isEditableElement(element);
}

function axRole(element: FakeElement): string {
  const tag = element.localName;
  if (tag === "button" || tag === "summary") return "button";
  if (/^h[1-6]$/.test(tag)) return "heading";
  if (tag === "img") return "image";
  if (tag === "a" || tag === "area") {
    return element.hasAttribute("href") ? "link" : "generic";
  }
  if (tag === "input") {
    const type = (element.getAttribute("type") ?? "text").toLowerCase();
    if (type === "checkbox") return "checkbox";
    if (type === "radio") return "radio";
    if (type === "button" || type === "submit" || type === "reset" || type === "image") {
      return "button";
    }
    if (type === "search") return "searchbox";
    return "textbox";
  }
  if (tag === "textarea") return "textbox";
  if (tag === "select") {
    return element.hasAttribute("multiple") ? "listbox" : "combobox";
  }
  if (tag === "option") return "option";
  if (tag === "ul" || tag === "ol") return "list";
  if (tag === "li") return "listitem";
  if (tag === "nav") return "navigation";
  if (tag === "main") return "main";
  if (tag === "dialog") return "dialog";
  if (tag === "hr") return "separator";
  return "generic";
}

function axName(element: FakeElement): string {
  const aria = element.getAttribute("aria-label");
  if (aria !== null && aria.trim() !== "") return aria.trim();
  const tag = element.localName;
  if (tag === "img") return (element.getAttribute("alt") ?? "").trim();
  if (tag === "input" || tag === "textarea" || tag === "select") {
    const id = element.getAttribute("id");
    if (id !== null) {
      const label = element.ownerDocument.querySelector(`label[for="${id}"]`);
      if (label !== null && label.textContent.trim() !== "") {
        return label.textContent.trim();
      }
    }
    if (tag === "input") {
      const type = (element.getAttribute("type") ?? "text").toLowerCase();
      if (type === "button" || type === "submit" || type === "reset") {
        return (element.getAttribute("value") ?? "").trim();
      }
      return (element.getAttribute("placeholder") ?? "").trim();
    }
    return "";
  }
  if (
    tag === "button" ||
    tag === "a" ||
    /^h[1-6]$/.test(tag) ||
    tag === "option" ||
    tag === "summary"
  ) {
    return element.textContent.trim();
  }
  return "";
}

function axProperties(element: FakeElement): AxProperty[] {
  const properties: AxProperty[] = [];
  const level = /^h([1-6])$/.exec(element.localName);
  if (level !== null) {
    properties.push({
      name: "level",
      value: { tag: "integer", val: BigInt(level[1] ?? "1") },
    });
  }
  if (element.localName === "input") {
    const type = (element.getAttribute("type") ?? "text").toLowerCase();
    if (type === "checkbox" || type === "radio") {
      properties.push({
        name: "checked",
        value: { tag: "text", val: element.checked ? "true" : "false" },
      });
    }
  }
  return properties;
}

class FakeElement {
  readonly localName: string;
  readonly attributes = new Map<string, string>();
  readonly content: Array<string | FakeElement> = [];
  readonly listeners = new Map<string, Array<(event: Event) => void>>();
  readonly style: { display: string; visibility: string } = {
    display: "block",
    visibility: "visible",
  };
  parentElement: FakeElement | null = null;
  rect: FakeRect = { x: 0, y: 0, width: 80, height: 20 };
  checked = false;
  selected = false;
  selectionStart = 0;
  selectionEnd = 0;
  #value = "";
  readonly #document: FakeDocument;

  constructor(document: FakeDocument, localName: string) {
    this.#document = document;
    this.localName = localName;
  }

  get id(): string {
    return this.attributes.get("id") ?? "";
  }

  get nodeType(): number {
    return 1;
  }

  get type(): string {
    return this.attributes.get("type") ?? "";
  }

  get htmlFor(): string {
    return this.attributes.get("for") ?? "";
  }

  get disabled(): boolean {
    return this.attributes.has("disabled");
  }

  get multiple(): boolean {
    return this.attributes.has("multiple");
  }

  get isContentEditable(): boolean {
    return this.attributes.has("contenteditable");
  }

  get labels(): FakeElement[] {
    return [];
  }

  get ownerDocument(): FakeDocument {
    return this.#document;
  }

  get isConnected(): boolean {
    let node: FakeElement | null = this;
    while (node !== null) {
      if (node === this.#document.documentElement) return true;
      node = node.parentElement;
    }
    return false;
  }

  get children(): FakeElement[] {
    const elements: FakeElement[] = [];
    for (const node of this.content) {
      if (typeof node !== "string") elements.push(node);
    }
    return elements;
  }

  get options(): FakeElement[] {
    return this.querySelectorAll("option");
  }

  get label(): string {
    return this.textContent;
  }

  get value(): string {
    if (this.localName === "select") {
      const option = this.options.find((candidate) => candidate.selected);
      return option === undefined ? "" : option.value;
    }
    if (this.localName === "option") {
      return this.attributes.get("value") ?? this.textContent;
    }
    return this.#value;
  }

  set value(value: string) {
    this.#value = value;
  }

  get textContent(): string {
    let text = "";
    for (const node of this.content) {
      text += typeof node === "string" ? node : node.textContent;
    }
    return text;
  }

  get innerText(): string {
    return this.textContent;
  }

  get innerHTML(): string {
    let html = "";
    for (const node of this.content) {
      html += typeof node === "string" ? escapeText(node) : node.outerHTML;
    }
    return html;
  }

  get outerHTML(): string {
    const attributes = [...this.attributes]
      .map(([name, value]) =>
        value === "" ? ` ${name}` : ` ${name}="${escapeAttribute(value)}"`,
      )
      .join("");
    if (VOID_TAGS.has(this.localName)) {
      return `<${this.localName}${attributes}>`;
    }
    return `<${this.localName}${attributes}>${this.innerHTML}</${this.localName}>`;
  }

  append(child: FakeElement): void {
    child.parentElement = this;
    this.content.push(child);
  }

  appendText(text: string): void {
    if (text !== "") this.content.push(text);
  }

  remove(): void {
    const parent = this.parentElement;
    if (parent === null) return;
    const index = parent.content.indexOf(this);
    if (index !== -1) parent.content.splice(index, 1);
    this.parentElement = null;
  }

  getAttribute(name: string): string | null {
    return this.attributes.get(name) ?? null;
  }

  hasAttribute(name: string): boolean {
    return this.attributes.has(name);
  }

  setAttribute(name: string, value: string): void {
    this.attributes.set(name, value);
    if (name === "style") this.#applyStyle(value);
    if (
      name === "value" &&
      (this.localName === "input" || this.localName === "textarea")
    ) {
      this.#value = value;
    }
    if (name === "checked" && this.localName === "input") {
      this.checked = true;
    }
    if (name === "selected" && this.localName === "option") {
      this.selected = true;
    }
  }

  getBoundingClientRect(): FakeRect & {
    left: number;
    top: number;
    right: number;
    bottom: number;
  } {
    const { x, y, width, height } = this.rect;
    return {
      x,
      y,
      width,
      height,
      left: x,
      top: y,
      right: x + width,
      bottom: y + height,
    };
  }

  focus(): void {
    this.#document.activeElement = this;
    this.selectionStart = this.#value.length;
    this.selectionEnd = this.selectionStart;
  }

  setSelectionRange(start: number, end: number): void {
    this.selectionStart = start;
    this.selectionEnd = end;
  }

  scrollIntoView(): void {}

  getRootNode(): FakeDocument {
    return this.#document;
  }

  querySelectorAll(selector: string): FakeElement[] {
    const result: FakeElement[] = [];
    const visit = (node: FakeElement): void => {
      for (const child of node.children) {
        if (matchesSelector(child, selector)) result.push(child);
        visit(child);
      }
    };
    visit(this);
    return result;
  }

  querySelector(selector: string): FakeElement | null {
    return this.querySelectorAll(selector)[0] ?? null;
  }

  addEventListener(type: string, listener: (event: Event) => void): void {
    const listeners = this.listeners.get(type);
    if (listeners === undefined) this.listeners.set(type, [listener]);
    else listeners.push(listener);
  }

  removeEventListener(type: string, listener: (event: Event) => void): void {
    const listeners = this.listeners.get(type);
    if (listeners === undefined) return;
    const index = listeners.indexOf(listener);
    if (index !== -1) listeners.splice(index, 1);
  }

  dispatchEvent(event: Event): boolean {
    let node: FakeElement | null = this;
    while (node !== null) {
      const listeners = node.listeners.get(event.type);
      if (listeners !== undefined) {
        for (const listener of [...listeners]) listener(event);
      }
      if (!event.bubbles) break;
      node = node.parentElement;
    }
    return true;
  }

  #applyStyle(source: string): void {
    for (const declaration of source.split(";")) {
      const separator = declaration.indexOf(":");
      if (separator === -1) continue;
      const property = declaration.slice(0, separator).trim().toLowerCase();
      const value = declaration.slice(separator + 1).trim();
      if (property === "display") this.style.display = value;
      if (property === "visibility") this.style.visibility = value;
    }
  }
}

class FakeDocument {
  documentElement = new FakeElement(this, "html");
  body = new FakeElement(this, "body");
  activeElement: FakeElement | null = null;
  readonly defaultView = {
    innerWidth: 1280,
    innerHeight: 720,
    getSelection: () => null,
  };

  load(html: string): void {
    this.documentElement = new FakeElement(this, "html");
    const head = new FakeElement(this, "head");
    this.body = new FakeElement(this, "body");
    this.documentElement.append(head);
    this.documentElement.append(this.body);
    this.activeElement = null;
    if (html !== "") parseHtml(this, this.body, html);
  }

  get title(): string {
    return this.querySelector("title")?.textContent ?? "";
  }

  querySelectorAll(selector: string): FakeElement[] {
    const result: FakeElement[] = [];
    if (matchesSelector(this.documentElement, selector)) {
      result.push(this.documentElement);
    }
    result.push(...this.documentElement.querySelectorAll(selector));
    return result;
  }

  querySelector(selector: string): FakeElement | null {
    return this.querySelectorAll(selector)[0] ?? null;
  }

  getElementById(id: string): FakeElement | null {
    return (
      this.querySelectorAll("*").find(
        (element) => element.getAttribute("id") === id,
      ) ?? null
    );
  }
}

function applyAttributes(element: FakeElement, source: string): void {
  const pattern =
    /([a-zA-Z_:][-a-zA-Z0-9_:.]*)(?:\s*=\s*("([^"]*)"|'([^']*)'|([^\s"'>]+)))?/g;
  let match: RegExpExecArray | null;
  while ((match = pattern.exec(source)) !== null) {
    const name = match[1];
    if (name === undefined) continue;
    const value = match[3] ?? match[4] ?? match[5] ?? "";
    element.setAttribute(name, decodeEntities(value));
  }
}

function parseHtml(
  document: FakeDocument,
  root: FakeElement,
  html: string,
): void {
  const pattern =
    /<!--[\s\S]*?-->|<!doctype[^>]*>|<\/?([a-zA-Z][a-zA-Z0-9-]*)((?:\s+[^>]*)?)\/?>/gi;
  const stack: FakeElement[] = [root];
  let cursor = 0;
  let match: RegExpExecArray | null;
  while ((match = pattern.exec(html)) !== null) {
    const text = html.slice(cursor, match.index);
    if (text !== "") {
      const parent = stack[stack.length - 1];
      if (parent !== undefined) parent.appendText(decodeEntities(text));
    }
    cursor = match.index + match[0].length;
    const tag = match[1];
    if (tag === undefined) continue;
    const raw = match[0];
    if (raw.startsWith("</")) {
      const name = tag.toLowerCase();
      for (let depth = stack.length - 1; depth > 0; depth -= 1) {
        const candidate = stack[depth];
        if (candidate === undefined) continue;
        if (candidate.localName === name) {
          stack.length = depth;
          break;
        }
      }
      continue;
    }
    const element = new FakeElement(document, tag.toLowerCase());
    applyAttributes(element, match[2] ?? "");
    const parent = stack[stack.length - 1];
    if (parent !== undefined) parent.append(element);
    if (!raw.endsWith("/>") && !VOID_TAGS.has(element.localName)) {
      stack.push(element);
    }
  }
  const tail = html.slice(cursor);
  if (tail !== "") {
    const parent = stack[stack.length - 1];
    if (parent !== undefined) parent.appendText(decodeEntities(tail));
  }
}

interface FakeConfig {
  response?: { status: number; headers: FetchHeader[] };
  navigationError?: string;
  html?: string;
}

class FakeTab implements RawTab {
  readonly #state: FakeState;
  readonly #owner: bigint;
  readonly #document: FakeDocument;
  readonly #sessionStorage = new Map<string, WitStorageEntry[]>();
  #url: string;
  #history: WitHistoryEntry[];
  #historyIndex = 0;
  #loadPending = false;
  #navigationError: string | undefined;
  #lastResponse: NavigationResponse | undefined;
  #events: FrameEvent[] = [];
  #tasks: Array<{ steps: number; run: () => void }> = [];
  #userAgent = "tinybrowser";
  #pointerX = 0;
  #pointerY = 0;
  viewport: { width: number; height: number } | null = null;
  deviceScaleFactorValue = 1;

  constructor(state: FakeState, url: string, html: string) {
    this.#state = state;
    this.#owner = state.nextOwner;
    state.nextOwner += 1n;
    this.#document = new FakeDocument();
    this.#document.load(html.length === 0 ? (state.config.html ?? "") : html);
    this.#url = url;
    this.#history = [{ tag: "remote", val: url }];
  }

  get document(): FakeDocument {
    return this.#document;
  }

  afterSteps(steps: number, run: () => void): void {
    this.#tasks.push({ steps, run });
  }

  appendHtml(html: string): void {
    parseHtml(this.#document, this.#document.body, html);
  }

  setContent(html: string, url: string): void {
    this.#url = url;
    this.#document.load(html);
    this.#lastResponse = undefined;
    this.#history = [{ tag: "remote", val: url }];
    this.#historyIndex = 0;
    this.#events.push({ frame: 0n, event: { tag: "navigated", val: url } });
    this.#loadPending = true;
  }

  navigate(url: string): RawGotoOutcome {
    this.#url = url;
    if (url === "about:blank") this.#document.load("");
    else this.#document.load(this.#state.config.html ?? "fake document");
    this.#recordResponse(url);
    this.#events.push({ frame: 0n, event: { tag: "navigated", val: url } });
    this.#loadPending = true;
    this.#history = this.#history.slice(0, this.#historyIndex + 1);
    this.#history.push({ tag: "remote", val: url });
    this.#historyIndex = this.#history.length - 1;
    if (this.#state.config.navigationError !== undefined) {
      this.#navigationError = this.#state.config.navigationError;
    }
    return "cross-document";
  }

  traverseHistory(delta: number): boolean {
    if (delta < 0) {
      if (this.#historyIndex <= 0) return false;
      this.#historyIndex -= 1;
    } else if (delta > 0) {
      if (this.#historyIndex >= this.#history.length - 1) return false;
      this.#historyIndex += 1;
    } else {
      return false;
    }
    this.#restoreHistory();
    return true;
  }

  reload(): void {
    this.#state.reloadCalls += 1;
    const entry = this.#history[this.#historyIndex];
    if (entry === undefined) return;
    this.#url = entry.tag === "remote" ? entry.val : entry.val[1];
    this.#document.load(this.#state.config.html ?? "fake document");
    this.#recordResponse(this.#url);
    this.#events.push({ frame: 0n, event: { tag: "navigated", val: this.#url } });
    this.#loadPending = true;
  }

  canGoBack(): boolean {
    return this.#historyIndex > 0;
  }

  canGoForward(): boolean {
    return this.#historyIndex < this.#history.length - 1;
  }

  owner(): bigint {
    return this.#owner;
  }

  url(): string {
    return this.#url;
  }

  title(): string {
    return this.#document.title;
  }

  text(): string {
    return this.#document.body.textContent;
  }

  evaluate(
    source: string,
    _frame: bigint | undefined,
    _timeoutMs: bigint | undefined,
  ): string {
    this.#state.evalCalls += 1;
    const runner = new Function(
      "document",
      "getComputedStyle",
      "window",
      `return (${source});`,
    );
    const result: unknown = runner(
      this.#document,
      (node: FakeElement) => node.style,
      this.#document.defaultView,
    );
    if (typeof result !== "string") {
      throw new Error("fake evalBounded must return a string");
    }
    return result;
  }

  dispatchInput(event: RawInputEvent): void {
    this.#state.inputEvents.push(event);
    switch (event.tag) {
      case "pointer-move":
        this.#pointerX = event.val.x;
        this.#pointerY = event.val.y;
        break;
      case "pointer-down":
        this.#pointerX = event.val.x;
        this.#pointerY = event.val.y;
        break;
      case "pointer-up": {
        this.#pointerX = event.val.x;
        this.#pointerY = event.val.y;
        const target = this.#elementAt(event.val.x, event.val.y);
        if (target !== null) {
          this.#focus(target);
          this.#simulateClick(target);
        }
        break;
      }
      case "double-click": {
        const target = this.#elementAt(event.val.x, event.val.y);
        if (target !== null) {
          this.#simulateClick(target);
          target.dispatchEvent(new Event("dblclick", { bubbles: true }));
        }
        break;
      }
      case "wheel":
        break;
      case "key-down":
        this.#keyDown(event.val.key);
        break;
      case "key-up": {
        const active = this.#document.activeElement;
        if (active !== null) {
          active.dispatchEvent(new Event("keyup", { bubbles: true }));
        }
        break;
      }
      case "insert-text": {
        const active = this.#document.activeElement;
        if (active !== null) this.#insertText(active, event.val);
        break;
      }
    }
  }

  setUserAgentOverride(value?: RawIdentitySpec): void {
    this.#userAgent = identityUserAgent(value);
  }

  userAgent(): string {
    return this.#userAgent;
  }

  setViewport(width: number, height: number): void {
    this.viewport = { width, height };
    this.#document.defaultView.innerWidth = width;
    this.#document.defaultView.innerHeight = height;
  }

  setDeviceScaleFactor(value: number): void {
    this.deviceScaleFactorValue = value;
  }

  deviceScaleFactor(): number {
    return this.deviceScaleFactorValue;
  }

  render(width: number, height: number): RenderedFrame {
    this.#state.renderCalls += 1;
    return { width, height, rgba: new Uint8Array(width * height * 4) };
  }

  step(): bigint | undefined {
    this.#state.stepCalls += 1;
    for (const task of this.#tasks) task.steps -= 1;
    const ready = this.#tasks.filter((task) => task.steps <= 0);
    this.#tasks = this.#tasks.filter((task) => task.steps > 0);
    for (const task of ready) task.run();
    if (this.#navigationError !== undefined) {
      const message = this.#navigationError;
      this.#navigationError = undefined;
      this.#events.push({
        frame: 0n,
        event: { tag: "navigation-failed", val: message },
      });
      return 0n;
    }
    if (this.#loadPending) {
      this.#loadPending = false;
      this.#events.push({ frame: 0n, event: { tag: "dom-content-loaded" } });
      this.#events.push({ frame: 0n, event: { tag: "load" } });
      return 0n;
    }
    return undefined;
  }

  events(): FrameEvent[] {
    return this.#events.splice(0, this.#events.length);
  }

  sessionStorage(origin: string): WitStorageEntry[] {
    return (this.#sessionStorage.get(origin) ?? []).map((entry) => ({
      key: entry.key,
      value: entry.value,
    }));
  }

  clearSessionStorage(origin: string): void {
    this.#sessionStorage.delete(origin);
  }

  exportTabState(): WitTabState {
    return {
      url: this.#url,
      history: this.#history.map((entry) =>
        entry.tag === "remote"
          ? { tag: "remote", val: entry.val }
          : { tag: "local", val: [entry.val[0], entry.val[1]] },
      ),
      historyIndex: this.#historyIndex,
      sessionStorage: [...this.#sessionStorage].map(([origin, entries]) => ({
        origin,
        entries: entries.map((entry) => ({
          key: entry.key,
          value: entry.value,
        })),
      })),
    };
  }

  importTabState(state: WitTabState): void {
    this.#state.importedTabStates.push(state);
    this.#url = state.url;
    this.#history = state.history;
    this.#historyIndex = state.historyIndex;
    this.#sessionStorage.clear();
    for (const origin of state.sessionStorage) {
      this.#sessionStorage.set(origin.origin, origin.entries);
    }
  }

  lastResponse(): NavigationResponse | undefined {
    if (this.#lastResponse === undefined) return undefined;
    return {
      url: this.#lastResponse.url,
      status: this.#lastResponse.status,
      headers: this.#lastResponse.headers.map((header) => ({ ...header })),
    };
  }

  addPreloadScript(script: string): bigint {
    this.#state.tabInitScripts.push(script);
    const id = this.#state.nextInitScriptId;
    this.#state.nextInitScriptId += 1n;
    return id;
  }

  removePreloadScript(id: bigint): void {
    void id;
  }

  addBinding(name: string): void {
    void name;
  }

  frames(): FrameInfo[] {
    return [{ id: 0n, url: this.#url }];
  }

  contentSize(_frame: bigint): ContentSize {
    return { width: 0, height: 0 };
  }

  documentGeneration(_frame: bigint): bigint {
    return 1n;
  }

  getFullAxTree(options: AxTreeOptions | undefined): AxTree {
    const scope =
      options?.root === undefined
        ? null
        : (this.#elementOf(options.root) ?? null);
    const elements: FakeElement[] = [];
    const visit = (element: FakeElement): void => {
      elements.push(element);
      for (const child of element.children) visit(child);
    };
    if (scope === null) {
      visit(this.#document.documentElement);
    } else {
      visit(scope);
    }
    const nodes: AxNode[] = [];
    let textIndex = 1_000_000n;
    const build = (element: FakeElement, parent?: NodeHandle): NodeHandle => {
      const handle = this.#handleOf(element);
      const textChildren: string[] = [];
      for (const child of element.content) {
        if (typeof child === "string" && child.trim() !== "") {
          textChildren.push(child);
        }
      }
      const node: AxNode = {
        handle,
        ignored: !isVisible(element),
        role: axRole(element),
        properties: axProperties(element),
        children: [],
        ...(parent === undefined ? {} : { parent }),
      };
      const name = axName(element);
      if (name !== "") node.name = name;
      nodes.push(node);
      for (const child of element.children) {
        node.children.push(build(child, handle));
      }
      for (const text of textChildren) {
        const textHandle: NodeHandle = {
          frame: 0n,
          node: textIndex,
          documentGeneration: 1n,
        };
        textIndex += 1n;
        nodes.push({
          handle: textHandle,
          ignored: false,
          role: "StaticText",
          name: text.trim(),
          properties: [],
          parent: handle,
          children: [],
        });
      }
      return handle;
    };
    const rootHandle = build(
      scope ?? this.#document.documentElement,
    );
    return {
      root: rootHandle,
      nodes,
      truncated: false,
      mutationEpoch: 0n,
    };
  }

  getPartialAxTree(node: NodeHandle): AxNode {
    const tree = this.getFullAxTree(undefined);
    const found = tree.nodes.find(
      (candidate) =>
        candidate.handle.node === node.node &&
        candidate.handle.documentGeneration === node.documentGeneration,
    );
    if (found === undefined) throw new Error("missing AX node");
    return found;
  }

  nodeBox(node: NodeHandle): DomRect | undefined {
    const element = this.#elementOf(node);
    if (element === undefined) return undefined;
    const rect = element.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return undefined;
    return { x: rect.x, y: rect.y, width: rect.width, height: rect.height };
  }

  nodeQuads(node: NodeHandle): DomRect[] {
    const box = this.nodeBox(node);
    return box === undefined ? [] : [box];
  }

  nodeState(node: NodeHandle): NodeState {
    const element = this.#elementOf(node);
    if (element === undefined) throw new Error("missing node");
    const tag = element.localName;
    return {
      nodeType: 1,
      tagName: tag.toUpperCase(),
      namespace: "http://www.w3.org/1999/xhtml",
      connected: element.isConnected,
      inShadowTree: false,
      hasShadowRoot: false,
      visible: isVisible(element),
      enabled: !element.disabled,
      editable: isEditable(element),
      focusable:
        tag === "button" ||
        tag === "input" ||
        tag === "select" ||
        tag === "textarea" ||
        tag === "a",
      focused: this.#document.activeElement === element,
      ...(tag === "input" || tag === "textarea" || tag === "select"
        ? { value: element.value }
        : {}),
      ...(tag === "input" ? { checked: element.checked } : {}),
      indeterminate: false,
      ...(tag === "option" ? { selected: element.selected } : {}),
      invalid: false,
    };
  }

  nodeAttributes(node: NodeHandle): Array<[string, string]> {
    const element = this.#elementOf(node);
    if (element === undefined) return [];
    return [...element.attributes];
  }

  scrollIntoView(_node: NodeHandle): void {}

  focusNode(node: NodeHandle): NodeHandle | undefined {
    const element = this.#elementOf(node);
    if (element === undefined) return undefined;
    element.focus();
    return node;
  }

  hitTest(x: number, y: number): NodeHandle | undefined {
    const element = this.#elementAt(x, y);
    return element === null ? undefined : this.#handleOf(element);
  }

  querySelector(
    root: NodeHandle | undefined,
    selector: string,
  ): NodeHandle | undefined {
    return this.querySelectorAll(root, selector)[0];
  }

  querySelectorAll(
    root: NodeHandle | undefined,
    selector: string,
  ): NodeHandle[] {
    if (root === undefined) {
      return this.#document
        .querySelectorAll(selector)
        .map((element) => this.#handleOf(element));
    }
    const scope = this.#elementOf(root);
    if (scope === undefined) return [];
    return scope
      .querySelectorAll(selector)
      .map((element) => this.#handleOf(element));
  }

  setFileInputFiles(
    _selector: string,
    _files: UploadFile[],
    _append: boolean,
  ): void {}

  setExtraHttpHeaders(_headers: FetchHeader[]): void {}

  setBlockedUrls(_patterns: string[]): void {}

  stopLoading(): void {}

  captureScreenshot(request: RawScreenshotRequest): Uint8Array {
    this.#state.screenshotRequests.push(request);
    return this.#state.screenshotResult;
  }

  windowId(): bigint | undefined {
    return 1n;
  }

  windowOpener(): bigint | undefined {
    return undefined;
  }

  isClosed(): boolean {
    return false;
  }

  [resourceDispose](): void {}

  #recordResponse(url: string): void {
    if (url === "about:blank") {
      this.#lastResponse = undefined;
      return;
    }
    const response = this.#state.config.response;
    this.#lastResponse =
      response === undefined
        ? undefined
        : {
            url,
            status: response.status,
            headers: response.headers.map((header) => ({ ...header })),
          };
  }

  #restoreHistory(): void {
    const entry = this.#history[this.#historyIndex];
    if (entry === undefined) return;
    this.#url = entry.tag === "remote" ? entry.val : entry.val[1];
    this.#document.load(this.#state.config.html ?? "fake document");
    this.#recordResponse(this.#url);
    this.#events.push({ frame: 0n, event: { tag: "navigated", val: this.#url } });
    this.#loadPending = true;
  }

  #elements(): FakeElement[] {
    const result: FakeElement[] = [];
    const visit = (element: FakeElement): void => {
      result.push(element);
      for (const child of element.children) visit(child);
    };
    visit(this.#document.documentElement);
    return result;
  }

  #handleOf(element: FakeElement): NodeHandle {
    const index = this.#elements().indexOf(element);
    return { frame: 0n, node: BigInt(index < 0 ? 0 : index), documentGeneration: 1n };
  }

  #elementOf(node: NodeHandle): FakeElement | undefined {
    return this.#elements()[Number(node.node)];
  }

  #elementAt(x: number, y: number): FakeElement | null {
    const candidates = this.#document.querySelectorAll("*").filter((element) => {
      const rect = element.getBoundingClientRect();
      return (
        rect.width > 0 &&
        rect.height > 0 &&
        x >= rect.left &&
        x <= rect.right &&
        y >= rect.top &&
        y <= rect.bottom
      );
    });
    return candidates[candidates.length - 1] ?? null;
  }

  #focus(target: FakeElement): void {
    if (target.localName === "input" || target.localName === "textarea") {
      target.focus();
    }
  }

  #simulateClick(target: FakeElement): void {
    const type = target.type;
    if (
      target.localName === "input" &&
      (type === "checkbox" || type === "radio") &&
      !target.disabled
    ) {
      target.checked = type === "radio" ? true : !target.checked;
      target.dispatchEvent(new Event("input", { bubbles: true }));
      target.dispatchEvent(new Event("change", { bubbles: true }));
    }
    target.dispatchEvent(new Event("click", { bubbles: true }));
  }

  #keyDown(value: string): void {
    const active = this.#document.activeElement;
    if (active === null) return;
    if (value === "\uE003") this.#deleteBackward(active);
    else if (isPrintableKey(value)) this.#insertText(active, value);
    active.dispatchEvent(new Event("keydown", { bubbles: true }));
  }

  #insertText(element: FakeElement, text: string): void {
    if (!isEditableElement(element)) return;
    const start = element.selectionStart;
    const end = Math.max(start, element.selectionEnd);
    element.value =
      element.value.slice(0, start) + text + element.value.slice(end);
    const caret = start + text.length;
    element.setSelectionRange(caret, caret);
    element.dispatchEvent(new Event("input", { bubbles: true }));
  }

  #deleteBackward(element: FakeElement): void {
    if (!isEditableElement(element)) return;
    const start = element.selectionStart;
    const end = Math.max(start, element.selectionEnd);
    if (start !== end) {
      element.value = element.value.slice(0, start) + element.value.slice(end);
      element.setSelectionRange(start, start);
    } else if (start > 0) {
      element.value =
        element.value.slice(0, start - 1) + element.value.slice(start);
      element.setSelectionRange(start - 1, start - 1);
    }
    element.dispatchEvent(new Event("input", { bubbles: true }));
  }
}

class FakeContext implements RawUserContext {
  readonly #state: FakeState;
  readonly timeZone: string | undefined;
  readonly #userAgent: string;
  readonly #cookies: WitCookie[] = [];
  readonly #localStorage = new Map<string, WitStorageEntry[]>();
  readonly #indexedDb = new Map<string, WitStorageEntry[]>();

  constructor(state: FakeState, options: RawUserContextOptions = {}) {
    this.#state = state;
    this.timeZone = options.timeZone;
    this.#userAgent = identityUserAgent(options.identity);
    state.contexts.push(this);
  }

  userAgent(): string {
    return this.#userAgent;
  }

  createTab(): RawTab {
    const tab = new FakeTab(this.#state, "about:blank", "");
    this.#state.tabs.push(tab);
    return tab;
  }

  getCookies(): WitCookie[] {
    return this.#cookies.map((cookie) => ({ ...cookie }));
  }

  setCookie(_url: string, _header: string): boolean {
    return true;
  }

  deleteCookies(): void {
    this.#cookies.length = 0;
  }

  localStorage(origin: string): WitStorageEntry[] {
    return (this.#localStorage.get(origin) ?? []).map((entry) => ({
      key: entry.key,
      value: entry.value,
    }));
  }

  clearLocalStorage(origin: string): void {
    this.#localStorage.delete(origin);
  }

  exportStorageState(): WitStorageState {
    return {
      cookies: this.#cookies.map((cookie) => ({ ...cookie })),
      localStorage: [...this.#localStorage].map(([origin, entries]) => ({
        origin,
        entries: entries.map((entry) => ({
          key: entry.key,
          value: entry.value,
        })),
      })),
      indexedDb: [...this.#indexedDb].map(([origin, entries]) => ({
        origin,
        entries: entries.map((entry) => ({
          key: entry.key,
          value: entry.value,
        })),
      })),
    };
  }

  importStorageState(state: WitStorageState): void {
    this.#state.importedStorageStates.push(state);
    this.#cookies.length = 0;
    this.#cookies.push(...state.cookies);
    this.#localStorage.clear();
    for (const origin of state.localStorage) {
      this.#localStorage.set(origin.origin, origin.entries);
    }
    this.#indexedDb.clear();
    for (const origin of state.indexedDb) {
      this.#indexedDb.set(origin.origin, origin.entries);
    }
  }

  addPreloadScript(script: string): bigint {
    this.#state.contextInitScripts.push(script);
    const id = this.#state.nextInitScriptId;
    this.#state.nextInitScriptId += 1n;
    return id;
  }

  removePreloadScript(id: bigint): void {
    void id;
  }

  clearCache(): void {}

  setCacheDisabled(_disabled: boolean): void {}

  takeOpenedTabs(): RawOpenedTab[] {
    return [];
  }

  takeClosedTabs(): BigUint64Array {
    return new BigUint64Array();
  }

  [resourceDispose](): void {}
}

class FakeBrowser implements RawBrowser {
  readonly #state: FakeState;

  constructor(state: FakeState, _options: RawBrowserOptions) {
    this.#state = state;
  }

  createUserContext(options: RawUserContextOptions = {}): RawUserContext {
    return new FakeContext(this.#state, options);
  }

  createCdpSession(): RawCdpSession {
    throw new Error("the Playwright fake does not provide CDP sessions");
  }

  createWebdriverCore(): RawWebDriverCore {
    throw new Error("the Playwright fake does not provide a WebDriver core");
  }

  installExtension(
    _source: RawExtensionSource,
    _grant: RawExtensionGrant,
  ): string {
    throw new Error("the Playwright fake does not install extensions");
  }

  uninstallExtension(_id: string): void {
    throw new Error("the Playwright fake does not install extensions");
  }

  extensions(): RawInstalledExtension[] {
    return [];
  }

  triggerExtensionAction(_id: string, _tab: bigint): RawTab | undefined {
    throw new Error("the Playwright fake does not install extensions");
  }

  extensionActionView(): RawExtensionAction {
    throw new Error("the Playwright fake does not install extensions");
  }

  registerFont(_data: Uint8Array): number {
    return 1;
  }

  completeFetch(_id: bigint, _outcome: FetchOutcome): boolean {
    return true;
  }

  completeWebsocket(): boolean {
    return false;
  }

  receiveWebsocket(): boolean {
    return false;
  }

  closedWebsocket(): boolean {
    return false;
  }

  step(): bigint | undefined {
    return undefined;
  }

  cdpJsonVersion(_wsHost: string): string {
    return JSON.stringify({});
  }

  cdpJsonList(_wsHost: string): string {
    return JSON.stringify([]);
  }

  cdpJsonProtocol(): string {
    return JSON.stringify({});
  }

  [resourceDispose](): void {}
}

interface FakeState {
  config: FakeConfig;
  contexts: FakeContext[];
  tabs: FakeTab[];
  inputEvents: RawInputEvent[];
  contextInitScripts: string[];
  tabInitScripts: string[];
  importedStorageStates: WitStorageState[];
  importedTabStates: WitTabState[];
  stopCalls: number;
  stepCalls: number;
  evalCalls: number;
  renderCalls: number;
  reloadCalls: number;
  screenshotRequests: RawScreenshotRequest[];
  screenshotResult: Uint8Array;
  nextOwner: bigint;
  nextInitScriptId: bigint;
}

interface FakeBrowserOptions {
  response?: { status: number; headers: FetchHeader[] };
  navigationError?: string;
  html?: string;
  playwright?: CreatePlaywrightOptions;
}

interface FakeHarness {
  state: FakeState;
  engine: RawEngine;
  browser: Awaited<ReturnType<typeof createTinyBrowser>>;
  playwright: PlaywrightBrowser;
}

function okOutcome(): FetchOutcome {
  return {
    tag: "ok",
    val: {
      status: 200,
      http2: false,
      headers: [],
      body: new Uint8Array(0),
    },
  };
}

function immediateTransport(): Transport {
  return { exchange: async () => okOutcome() };
}

const unusedModuleLoader: CoreModuleLoader = () => {
  throw new Error("the fake instantiate does not load core modules");
};

async function createFakeBrowser(
  options: FakeBrowserOptions = {},
): Promise<FakeHarness> {
  const config: FakeConfig = {};
  if (options.response !== undefined) config.response = options.response;
  if (options.navigationError !== undefined) {
    config.navigationError = options.navigationError;
  }
  if (options.html !== undefined) config.html = options.html;
  const state: FakeState = {
    config,
    contexts: [],
    tabs: [],
    inputEvents: [],
    contextInitScripts: [],
    tabInitScripts: [],
    importedStorageStates: [],
    importedTabStates: [],
    stopCalls: 0,
    stepCalls: 0,
    evalCalls: 0,
    renderCalls: 0,
    reloadCalls: 0,
    screenshotRequests: [],
    screenshotResult: new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10]),
    nextOwner: 1n,
    nextInitScriptId: 1n,
  };
  const engine: RawEngine = {
    Browser: class extends FakeBrowser {
      constructor(options: RawBrowserOptions) {
        super(state, options);
      }
    },
  };
  const instantiate: Instantiate = async (): Promise<EngineExports> => ({
    engine,
    _util: {
      stop: () => {
        state.stopCalls += 1;
      },
    },
  });
  const browser = await createTinyBrowser({
    instantiate,
    module: unusedModuleLoader,
    transport: immediateTransport(),
  });
  return {
    state,
    engine,
    browser,
    playwright: createPlaywright(browser, options.playwright),
  };
}

async function createPage(
  html = "",
): Promise<{ page: PlaywrightPage; tab: FakeTab; state: FakeState }> {
  const { playwright, state } = await createFakeBrowser();
  const page = await playwright.newPage();
  if (html !== "") await page.setContent(html);
  const tab = state.tabs[0];
  if (tab === undefined) throw new Error("fake page did not create a tab");
  return { page, tab, state };
}

function layout(tab: FakeTab, boxes: Record<string, FakeRect>): void {
  for (const [id, rect] of Object.entries(boxes)) {
    const element = tab.document.getElementById(id);
    if (element === null) throw new Error(`missing element #${id}`);
    element.rect = rect;
  }
}

describe("playwright browser lifecycle", () => {
  test("forwards timezoneId to the context", async () => {
    const { playwright, state } = await createFakeBrowser();
    await playwright.newContext({ timezoneId: "Asia/Jakarta" });
    expect((state.contexts[0] as FakeContext).timeZone).toBe("Asia/Jakarta");
  });

  test("creates and tracks contexts and pages", async () => {
    const { playwright } = await createFakeBrowser();
    expect(playwright.isClosed()).toBe(false);

    const context = await playwright.newContext();
    expect(playwright.contexts()).toEqual([context]);

    const page = await context.newPage();
    expect(context.pages()).toEqual([page]);
    expect(page.context()).toBe(context);
    expect(page.url()).toBe("about:blank");

    await context.close();
    expect(context.isClosed()).toBe(true);
    expect(page.isClosed()).toBe(true);
    expect(playwright.contexts()).toEqual([]);

    await playwright.close();
    expect(playwright.isClosed()).toBe(true);
  });

  test("browser.newPage owns a dedicated context", async () => {
    const { playwright } = await createFakeBrowser();
    const page = await playwright.newPage();
    expect(playwright.contexts()).toHaveLength(1);

    await page.close();
    expect(page.isClosed()).toBe(true);
    expect(playwright.contexts()).toEqual([]);
    expect(playwright.isClosed()).toBe(false);
  });

  test("applies the default viewport to new pages", async () => {
    const { playwright, state } = await createFakeBrowser();
    const page = await playwright.newPage();
    expect(page.viewportSize()).toEqual({ width: 1280, height: 720 });
    expect(state.tabs[0]?.viewport).toEqual({ width: 1280, height: 720 });

    await page.setViewportSize({ width: 800, height: 600 });
    expect(page.viewportSize()).toEqual({ width: 800, height: 600 });
    expect(state.tabs[0]?.viewport).toEqual({ width: 800, height: 600 });
  });

  test("applies the context device scale factor to new pages", async () => {
    const { playwright, state } = await createFakeBrowser();
    const page = await playwright.newPage({ deviceScaleFactor: 2 });
    expect(page.viewportSize()).toEqual({ width: 1280, height: 720 });
    expect(state.tabs[0]?.deviceScaleFactorValue).toBe(2);

    await page.setViewportSize({ width: 800, height: 600 });
    expect(state.tabs[0]?.deviceScaleFactorValue).toBe(2);

    await expect(
      playwright.newPage({ deviceScaleFactor: 0 }),
    ).rejects.toThrow(/deviceScaleFactor/);

  });

  test("honors null and custom default viewports", async () => {
    const none = await createFakeBrowser({
      playwright: { defaultViewport: null },
    });
    const page = await none.playwright.newPage();
    expect(page.viewportSize()).toBeNull();
    expect(none.state.tabs[0]?.viewport).toBeNull();

    const custom = await createFakeBrowser({
      playwright: { defaultViewport: { width: 320, height: 240 } },
    });
    const context = await custom.playwright.newContext();
    const narrow = await context.newPage();
    expect(narrow.viewportSize()).toEqual({ width: 320, height: 240 });
    expect(custom.state.tabs[0]?.viewport).toEqual({
      width: 320,
      height: 240,
    });
  });

  test("closes the engine when the browser closes", async () => {
    const { playwright, state } = await createFakeBrowser();
    await playwright.newContext();
    await playwright.close();
    expect(state.stopCalls).toBe(1);
    expect(playwright.raw.isDisposed()).toBe(true);
  });
});

describe("playwright storage", () => {
  test("derives cookie domain and path from a url", async () => {
    const { playwright } = await createFakeBrowser();
    const context = await playwright.newContext();
    await context.addCookies([
      { name: "session", value: "abc", url: "https://example.com/app/login" },
    ]);
    const cookies = await context.cookies();
    expect(cookies).toHaveLength(1);
    expect(cookies[0]).toMatchObject({
      name: "session",
      value: "abc",
      domain: "example.com",
      path: "/app",
      hostOnly: true,
      expires: -1,
    });
    const state = await context.storageState();
    expect(state.cookies).toHaveLength(1);
  });

  test("merges cookies and replaces matching keys", async () => {
    const { playwright } = await createFakeBrowser();
    const context = await playwright.newContext();
    await context.addCookies([
      { name: "session", value: "one", url: "https://example.com/" },
    ]);
    await context.addCookies([
      { name: "session", value: "two", url: "https://example.com/" },
      { name: "extra", value: "three", url: "https://example.com/" },
    ]);
    const cookies = await context.cookies();
    expect(cookies.map((cookie) => [cookie.name, cookie.value])).toEqual([
      ["session", "two"],
      ["extra", "three"],
    ]);
  });

  test("filters cookies by url host, path and secure flag", async () => {
    const { playwright } = await createFakeBrowser();
    const context = await playwright.newContext();
    await context.addCookies([
      { name: "app", value: "1", url: "https://example.com/app/one" },
      { name: "other", value: "2", url: "https://other.example.org/" },
      {
        name: "secure",
        value: "3",
        url: "https://example.com/secure/entry",
        secure: true,
      },
    ]);

    const names = async (url: string): Promise<string[]> =>
      (await context.cookies([url])).map((cookie) => cookie.name).sort();

    expect(await names("https://example.com/app/two")).toEqual(["app"]);
    expect(await names("http://example.com/app/two")).toEqual(["app"]);
    expect(await names("https://example.com/")).toEqual([]);
    expect(await names("https://sub.example.com/app/two")).toEqual([]);
    expect(await names("https://other.example.org/")).toEqual(["other"]);
    expect(await names("http://example.com/secure/page")).toEqual([]);
    expect(await names("https://example.com/secure/page")).toEqual(["secure"]);
    expect(await context.cookies()).toHaveLength(3);
  });

  test("clears cookies", async () => {
    const { playwright } = await createFakeBrowser();
    const context = await playwright.newContext();
    await context.addCookies([
      { name: "session", value: "abc", url: "https://example.com/" },
    ]);
    await context.clearCookies();
    expect(await context.cookies()).toEqual([]);
  });

  test("rejects cookies without a domain or url", async () => {
    const { playwright } = await createFakeBrowser();
    const context = await playwright.newContext();
    await expect(
      context.addCookies([{ name: "x", value: "y" }]),
    ).rejects.toThrow(PlaywrightError);
  });
});

describe("playwright init scripts", () => {
  test("forwards string and function init scripts", async () => {
    const { playwright, state } = await createFakeBrowser();
    const context = await playwright.newContext();

    await context.addInitScript("globalThis.ready = true;");
    await context.addInitScript((value: unknown) => value, 7);

    expect(state.contextInitScripts[0]).toBe("globalThis.ready = true;");
    expect(state.contextInitScripts[1]).toContain(")(7)");

    const page = await context.newPage();
    await page.addInitScript("globalThis.pageReady = true;");
    expect(state.tabInitScripts).toContain("globalThis.pageReady = true;");
  });
});

describe("playwright navigation", () => {
  const headers: FetchHeader[] = [
    { name: "Content-Type", value: "text/html" },
    { name: "Set-Cookie", value: "a=1" },
    { name: "set-cookie", value: "b=2" },
  ];

  test("goto returns a PlaywrightResponse", async () => {
    const { playwright } = await createFakeBrowser({
      response: { status: 201, headers },
    });
    const page = await playwright.newPage();
    const response = await page.goto("https://example.com/");

    expect(response).not.toBeNull();
    expect(response?.url()).toBe("https://example.com/");
    expect(response?.status()).toBe(201);
    expect(response?.ok()).toBe(true);
    expect(response?.headers()).toEqual({
      "content-type": "text/html",
      "set-cookie": "a=1\nb=2",
    });
    expect(response?.allHeaders()).toEqual(headers);
    expect(response?.headerValue("CONTENT-TYPE")).toBe("text/html");
    expect(response?.headerValue("missing")).toBeNull();
    expect(response?.result.ok).toBe(true);
    expect(response?.result.url).toBe("https://example.com/");
  });

  test("ok() is false outside the 2xx range", async () => {
    const { playwright } = await createFakeBrowser({
      response: { status: 404, headers: [] },
    });
    const page = await playwright.newPage();
    const response = await page.goto("https://example.com/missing");
    expect(response?.status()).toBe(404);
    expect(response?.ok()).toBe(false);
  });

  test("about:blank has no response", async () => {
    const { playwright } = await createFakeBrowser({
      response: { status: 200, headers: [] },
    });
    const page = await playwright.newPage();
    expect(await page.goto("about:blank")).toBeNull();
  });

  test("failed navigation throws PlaywrightNavigationError", async () => {
    const { playwright } = await createFakeBrowser({
      navigationError: "connection refused",
    });
    const page = await playwright.newPage();
    let error: unknown;
    try {
      await page.goto("https://example.com/");
    } catch (caught) {
      error = caught;
    }
    expect(error).toBeInstanceOf(PlaywrightNavigationError);
    const navigationError = error as PlaywrightNavigationError;
    expect(navigationError.result.ok).toBe(false);
    expect(navigationError.result.reason).toBe("navigation-failed");
    expect(navigationError.result.error).toBe("connection refused");
  });

  test("setContent mounts html and content() returns it", async () => {
    const { playwright } = await createFakeBrowser();
    const page = await playwright.newPage();
    await page.setContent("<title>Fake Title</title><h1>Hello</h1>");
    expect(await page.title()).toBe("Fake Title");
    expect(await page.content()).toContain("<h1>Hello</h1>");
  });

  test("goBack and goForward are null without history", async () => {
    const { playwright } = await createFakeBrowser();
    const page = await playwright.newPage();
    expect(await page.goBack()).toBeNull();
    expect(await page.goForward()).toBeNull();
  });

  test("goBack and goForward walk history with responses", async () => {
    const { playwright } = await createFakeBrowser({
      response: { status: 200, headers },
    });
    const page = await playwright.newPage();
    await page.goto("https://example.com/one");
    await page.goto("https://example.com/two");

    const back = await page.goBack();
    expect(back?.url()).toBe("https://example.com/one");
    expect(page.url()).toBe("https://example.com/one");

    const forward = await page.goForward();
    expect(forward?.url()).toBe("https://example.com/two");
  });

  test("reload returns the current response", async () => {
    const { playwright, state } = await createFakeBrowser({
      response: { status: 200, headers },
    });
    const page = await playwright.newPage();
    await page.goto("https://example.com/");
    const response = await page.reload();
    expect(response?.url()).toBe("https://example.com/");
    expect(state.reloadCalls).toBe(1);
  });

  test("waitForLoadState steps the page until load", async () => {
    const { playwright, state } = await createFakeBrowser();
    const page = await playwright.newPage();
    (state.tabs[0] as FakeTab).setContent("<p>pending</p>", "https://example.com/");
    const before = state.stepCalls;
    await page.waitForLoadState("load", { timeout: 5_000 });
    expect(state.stepCalls).toBeGreaterThan(before);
  });

  test("waitForURL matches strings, regexes and predicates", async () => {
    const { playwright } = await createFakeBrowser();
    const page = await playwright.newPage();
    const navigation = (async () => {
      await page.waitForTimeout(10);
      await page.goto("https://example.com/done");
    })();

    await page.waitForURL("https://example.com/done");
    await navigation;
    await page.waitForURL(/\/done$/, { timeout: 500 });
    await page.waitForURL((url) => url.pathname === "/done", { timeout: 500 });
  });

  test("waitForTimeout advances page time", async () => {
    const { playwright, state } = await createFakeBrowser();
    const page = await playwright.newPage();
    const started = Date.now();
    await page.waitForTimeout(60);
    expect(Date.now() - started).toBeGreaterThanOrEqual(40);
    expect(state.stepCalls).toBeGreaterThan(1);
  });

  test("waitForSelector returns an auto-waiting locator", async () => {
    const { playwright, state } = await createFakeBrowser();
    const page = await playwright.newPage();
    const tab = state.tabs[0];
    if (tab === undefined) throw new Error("missing fake tab");
    tab.afterSteps(2, () => tab.appendHtml('<button id="late">Late</button>'));

    const locator = await page.waitForSelector("#late", { timeout: 2_000 });
    expect(await locator.count()).toBe(1);
    expect(await locator.textContent()).toBe("Late");
  });

  test("waitForFunction polls until truthy", async () => {
    const { playwright, state } = await createFakeBrowser();
    const page = await playwright.newPage();
    const tab = state.tabs[0];
    if (tab === undefined) throw new Error("missing fake tab");
    tab.afterSteps(2, () => tab.appendHtml('<div id="ready"></div>'));

    const found = await page.waitForFunction(
      () => document.querySelector("#ready") !== null,
      undefined,
      { timeout: 2_000 },
    );
    expect(found).toBe(true);
  });
});

describe("playwright evaluate", () => {
  test("returns synchronous values and undefined", async () => {
    const { page } = await createPage();
    expect(await page.evaluate(() => 1 + 1)).toBe(2);
    expect(await page.evaluate(() => undefined)).toBeUndefined();
    expect(await page.evaluate(() => null)).toBeNull();
    expect(await page.evaluate("6 * 7")).toBe(42);
  });

  test("passes JSON arguments and returns JSON values", async () => {
    const { page } = await createPage();
    expect(
      await page.evaluate(
        (value: { a: number; b: number }) => value.a + value.b,
        { a: 1, b: 2 },
      ),
    ).toBe(3);
    expect(
      await page.evaluate((value: number[]) => value.map((item) => item * 2), [
        1, 2, 3,
      ]),
    ).toEqual([2, 4, 6]);
    const sparse = await page.evaluate(() => ({ a: undefined, b: 1 }));
    expect(sparse.b).toBe(1);
    expect("a" in sparse).toBe(false);
  });

  test("propagates synchronous page errors", async () => {
    const { page } = await createPage();
    await expect(
      page.evaluate(() => {
        throw new Error("boom");
      }),
    ).rejects.toThrow("boom");
  });

  test("awaits asynchronous results", async () => {
    const { page } = await createPage();
    expect(
      await page.evaluate(async () => {
        await new Promise((resolve) => setTimeout(resolve, 1));
        return 42;
      }),
    ).toBe(42);
    expect(
      await page.evaluate(async (value: string) => {
        await Promise.resolve();
        return value.toUpperCase();
      }, "ok"),
    ).toBe("OK");
  });

  test("propagates asynchronous rejections", async () => {
    const { page } = await createPage();
    await expect(
      page.evaluate(async () => {
        throw new Error("async boom");
      }),
    ).rejects.toThrow("async boom");
  });

  test("times out pending promises", async () => {
    const { page } = await createPage();
    page.setDefaultTimeout(80);
    await expect(
      page.evaluate(() => new Promise(() => {})),
    ).rejects.toThrow(PlaywrightTimeoutError);
  });
});

describe("playwright screenshot", () => {
  test("page.screenshot asks the engine for viewport pixels", async () => {
    const { playwright, state } = await createFakeBrowser();
    const page = await playwright.newPage();
    const png = await page.screenshot();
    expect(png).toBe(state.screenshotResult);
    expect(state.screenshotRequests[0]).toEqual({
      frame: 0n,
      width: 1280,
      height: 720,
      format: { tag: "png" },
      omitBackground: false,
    });
    expect(state.renderCalls).toBe(0);
  });

  test("page.screenshot supports jpeg quality, clip and full page", async () => {
    const { playwright, state } = await createFakeBrowser();
    const page = await playwright.newPage();
    await page.screenshot({
      type: "jpeg",
      quality: 40,
      clip: { x: 1, y: 2, width: 3, height: 4 },
      omitBackground: true,
    });
    expect(state.screenshotRequests[0]).toEqual({
      frame: 0n,
      width: 1280,
      height: 720,
      clip: { x: 1, y: 2, width: 3, height: 4 },
      format: { tag: "jpeg", val: 40 },
      omitBackground: true,
    });
  });

  test("locator.screenshot clips to the element box", async () => {
    const { page, tab, state } = await createPage('<button id="save">Save</button>');
    layout(tab, { save: { x: 10, y: 20, width: 30, height: 40 } });
    await page.locator("#save").screenshot();
    expect(state.screenshotRequests[0]?.clip).toEqual({
      x: 10,
      y: 20,
      width: 30,
      height: 40,
    });
  });
});

describe("playwright keyboard", () => {
  test("press sends modifier chords", async () => {
    const { playwright, state } = await createFakeBrowser();
    const page = await playwright.newPage();
    await page.keyboard.press("Shift+Tab");
    expect(state.inputEvents).toEqual([
      { tag: "key-down", val: { key: "\uE008", modifiers: 0 } },
      { tag: "key-down", val: { key: "\uE004", modifiers: 0 } },
      { tag: "key-up", val: { key: "\uE004", modifiers: 0 } },
      { tag: "key-up", val: { key: "\uE008", modifiers: 0 } },
    ]);
    await page.keyboard.press("Enter");
    expect(state.inputEvents.slice(-2)).toEqual([
      { tag: "key-down", val: { key: "\uE006", modifiers: 0 } },
      { tag: "key-up", val: { key: "\uE006", modifiers: 0 } },
    ]);
  });

  test("type and insertText emit the expected input events", async () => {
    const { playwright, state } = await createFakeBrowser();
    const page = await playwright.newPage();
    await page.keyboard.type("ab");
    expect(state.inputEvents.slice(-4)).toEqual([
      { tag: "key-down", val: { key: "a", modifiers: 0 } },
      { tag: "key-up", val: { key: "a", modifiers: 0 } },
      { tag: "key-down", val: { key: "b", modifiers: 0 } },
      { tag: "key-up", val: { key: "b", modifiers: 0 } },
    ]);
    await page.keyboard.insertText("hello");
    expect(state.inputEvents.at(-1)).toEqual({
      tag: "insert-text",
      val: "hello",
    });
  });

  test("down and up map named keys", async () => {
    const { playwright, state } = await createFakeBrowser();
    const page = await playwright.newPage();
    await page.keyboard.down("Shift");
    await page.keyboard.up("Shift");
    expect(state.inputEvents).toEqual([
      { tag: "key-down", val: { key: "\uE008", modifiers: 0 } },
      { tag: "key-up", val: { key: "\uE008", modifiers: 0 } },
    ]);
  });

  test("locator.press focuses the element first", async () => {
    const { page, tab, state } = await createPage('<input id="field">');
    await page.locator("#field").press("Enter");
    expect(tab.document.activeElement).toBe(
      tab.document.getElementById("field"),
    );
    expect(
      state.inputEvents.some(
        (event) => event.tag === "key-down" && event.val.key === "\uE006",
      ),
    ).toBe(true);
  });

  test("pressSequentially appends printable characters", async () => {
    const { page } = await createPage('<input id="field" value="a">');
    await page.locator("#field").pressSequentially("bc");
    expect(await page.locator("#field").inputValue()).toBe("abc");
  });
});

describe("playwright mouse", () => {
  test("click sends move, down and up", async () => {
    const { playwright, state } = await createFakeBrowser();
    const page = await playwright.newPage();
    await page.mouse.click(10, 20);
    expect(state.inputEvents).toEqual([
      { tag: "pointer-move", val: { x: 10, y: 20, button: 0, modifiers: 0 } },
      { tag: "pointer-down", val: { x: 10, y: 20, button: 0, modifiers: 0 } },
      { tag: "pointer-up", val: { x: 10, y: 20, button: 0, modifiers: 0 } },
    ]);
  });

  test("click with clickCount 2 and dblclick send double-click", async () => {
    const { playwright, state } = await createFakeBrowser();
    const page = await playwright.newPage();
    await page.mouse.click(1, 2, { clickCount: 2, button: "right" });
    expect(state.inputEvents.at(-1)).toEqual({
      tag: "double-click",
      val: { x: 1, y: 2, button: 2, modifiers: 0 },
    });

    state.inputEvents.length = 0;
    await page.mouse.dblclick(3, 4);
    expect(state.inputEvents).toEqual([
      { tag: "pointer-move", val: { x: 3, y: 4, button: 0, modifiers: 0 } },
      { tag: "double-click", val: { x: 3, y: 4, button: 0, modifiers: 0 } },
    ]);
  });

  test("wheel uses the last mouse position", async () => {
    const { playwright, state } = await createFakeBrowser();
    const page = await playwright.newPage();
    await page.mouse.move(7, 8);
    await page.mouse.wheel(0, 120);
    expect(state.inputEvents.at(-1)).toEqual({
      tag: "wheel",
      val: { x: 7, y: 8, deltaX: 0, deltaY: 120, modifiers: 0 },
    });
  });
});

describe("playwright locator", () => {
  test("strict mode rejects multiple matches", async () => {
    const { page } = await createPage(
      "<button>One</button><button>Two</button>",
    );
    let error: unknown;
    try {
      await page.locator("button").click();
    } catch (caught) {
      error = caught;
    }
    expect(error).toBeInstanceOf(PlaywrightStrictModeError);
    expect((error as PlaywrightStrictModeError).count).toBe(2);
  });

  test("auto-waits for an element that appears later", async () => {
    const { page, tab, state } = await createPage();
    tab.afterSteps(2, () => tab.appendHtml('<button id="late">Late</button>'));
    await page.locator("#late").click({ timeout: 2_000 });
    expect(state.inputEvents.some((event) => event.tag === "pointer-up")).toBe(
      true,
    );
  });

  test("times out when the element never appears", async () => {
    const { page } = await createPage();
    await expect(
      page.locator("#missing").click({ timeout: 60 }),
    ).rejects.toThrow(PlaywrightTimeoutError);
  });

  test("click dispatches pointer events at the element center", async () => {
    const { page, tab, state } = await createPage(
      '<button id="save">Save</button>',
    );
    const button = tab.document.getElementById("save");
    if (button === null) throw new Error("missing button");
    button.rect = { x: 10, y: 20, width: 40, height: 20 };
    let clicks = 0;
    button.addEventListener("click", () => {
      clicks += 1;
    });

    await page.locator("#save").click();
    expect(clicks).toBe(1);
    expect(state.inputEvents).toEqual([
      { tag: "pointer-move", val: { x: 30, y: 30, button: 0, modifiers: 0 } },
      { tag: "pointer-down", val: { x: 30, y: 30, button: 0, modifiers: 0 } },
      { tag: "pointer-up", val: { x: 30, y: 30, button: 0, modifiers: 0 } },
    ]);
  });

  test("dblclick sends a double-click", async () => {
    const { page, tab, state } = await createPage(
      '<button id="save">Save</button>',
    );
    const button = tab.document.getElementById("save");
    if (button === null) throw new Error("missing button");
    let doubles = 0;
    button.addEventListener("dblclick", () => {
      doubles += 1;
    });
    await page.locator("#save").dblclick();
    expect(doubles).toBe(1);
    expect(state.inputEvents.at(-1)?.tag).toBe("double-click");
  });

  test("hover only moves the pointer", async () => {
    const { page, state } = await createPage('<button id="save">Save</button>');
    await page.locator("#save").hover();
    expect(state.inputEvents).toEqual([
      { tag: "pointer-move", val: { x: 40, y: 10, button: 0, modifiers: 0 } },
    ]);
  });

  test("fill replaces the value and fires change", async () => {
    const { page, tab } = await createPage(
      '<input id="name" value="old">',
    );
    const input = tab.document.getElementById("name");
    if (input === null) throw new Error("missing input");
    let changes = 0;
    input.addEventListener("change", () => {
      changes += 1;
    });

    await page.locator("#name").fill("new");
    expect(await page.locator("#name").inputValue()).toBe("new");
    expect(changes).toBe(1);

    await page.locator("#name").clear();
    expect(await page.locator("#name").inputValue()).toBe("");
  });

  test("check and uncheck toggle a checkbox", async () => {
    const { page } = await createPage('<input id="agree" type="checkbox">');
    const box = page.locator("#agree");
    expect(await box.isChecked()).toBe(false);
    await box.check();
    expect(await box.isChecked()).toBe(true);
    await box.check();
    expect(await box.isChecked()).toBe(true);
    await box.uncheck();
    expect(await box.isChecked()).toBe(false);
  });

  test("selectOption picks options by value and by index", async () => {
    const { page } = await createPage(
      '<select id="pick"><option value="a">Alpha</option><option value="b">Beta</option></select>',
    );
    expect(await page.locator("#pick").selectOption("b")).toEqual(["b"]);
    expect(await page.locator("#pick").inputValue()).toBe("b");
    expect(await page.locator("#pick").selectOption([{ index: 0 }])).toEqual([
      "a",
    ]);
  });

  test("counts and enumerates matches", async () => {
    const { page } = await createPage(
      "<ul><li>A</li><li>B</li><li>C</li></ul>",
    );
    const items = page.locator("li");
    expect(await items.count()).toBe(3);
    expect(await items.allTextContents()).toEqual(["A", "B", "C"]);
    expect(await items.allInnerTexts()).toEqual(["A", "B", "C"]);

    const all = await items.all();
    expect(all).toHaveLength(3);
    expect(await all[0]?.textContent()).toBe("A");
    expect(await items.first().textContent()).toBe("A");
    expect(await items.last().textContent()).toBe("C");
    expect(await items.nth(1).textContent()).toBe("B");
    expect(await items.nth(-1).textContent()).toBe("C");
    expect(await items.filter({ hasText: "B" }).count()).toBe(1);
    expect(await items.filter({ hasNotText: "B" }).count()).toBe(2);
    expect(await page.locator("ul").locator("li").count()).toBe(3);
    expect(await page.getByText("B").textContent()).toBe("B");
  });

  test("addresses elements by role, label, placeholder, test id, alt and title", async () => {
    const { page } = await createPage(
      "<button>Save</button><button>Cancel</button>" +
        '<label for="email">Email</label><input id="email" type="text">' +
        '<input id="search" placeholder="Search">' +
        '<div data-testid="card">Card</div>' +
        '<img id="logo" alt="Logo">' +
        '<span id="tip" title="Tooltip">Tip</span>',
    );
    expect(await page.getByRole("button", { name: "Save" }).textContent()).toBe(
      "Save",
    );
    expect(await page.getByRole("button", { name: /cancel/i }).count()).toBe(1);
    expect(await page.getByLabel("Email").getAttribute("id")).toBe("email");
    expect(await page.getByPlaceholder("Search").getAttribute("id")).toBe(
      "search",
    );
    expect(await page.getByTestId("card").textContent()).toBe("Card");
    expect(await page.getByAltText("Logo").getAttribute("id")).toBe("logo");
    expect(await page.getByTitle("Tooltip").textContent()).toBe("Tip");
  });

  test("uses the configured test id attribute", async () => {
    const { playwright } = await createFakeBrowser({
      playwright: { testIdAttribute: "data-qa" },
    });
    const page = await playwright.newPage();
    await page.setContent('<div data-qa="row">Row</div>');
    expect(await page.getByTestId("row").textContent()).toBe("Row");
    expect(await page.locator("body").getByTestId("row").count()).toBe(1);
    expect(await page.locator("div").getByTestId("row").count()).toBe(0);
  });

  test("answers state queries without waiting", async () => {
    const { page } = await createPage(
      '<button id="shown">Shown</button>' +
        '<button id="hidden" style="display: none">Hidden</button>' +
        '<input id="off" disabled>' +
        '<input id="agree" type="checkbox" checked>',
    );
    expect(await page.locator("#shown").isVisible()).toBe(true);
    expect(await page.locator("#hidden").isVisible()).toBe(false);
    expect(await page.locator("#hidden").isHidden()).toBe(true);
    expect(await page.locator("#missing").isVisible()).toBe(false);
    expect(await page.locator("#missing").isHidden()).toBe(true);
    expect(await page.locator("#off").isDisabled()).toBe(true);
    expect(await page.locator("#off").isEnabled()).toBe(false);
    expect(await page.locator("#agree").isChecked()).toBe(true);
    expect(await page.locator("#shown").isChecked()).toBe(false);
  });

  test("reads attributes, boxes and inner html", async () => {
    const { page } = await createPage(
      '<div id="box" data-kind="panel"><b>Hi</b></div>',
    );
    const box = page.locator("#box");
    expect(await box.getAttribute("data-kind")).toBe("panel");
    expect(await box.getAttribute("missing")).toBeNull();
    expect(await box.innerHTML()).toBe("<b>Hi</b>");
    expect(await box.boundingBox()).toEqual({
      x: 0,
      y: 0,
      width: 80,
      height: 20,
    });
    expect(await page.getAttribute("#box", "data-kind")).toBe("panel");
    expect(await page.innerText("#box")).toBe("Hi");
  });

  test("evaluates callbacks against elements", async () => {
    const { page } = await createPage("<ul><li>A</li><li>B</li></ul>");
    expect(
      await page
        .locator("li")
        .first()
        .evaluate(
          (element) => (element as { textContent: string }).textContent,
        ),
    ).toBe("A");
    expect(
      await page
        .locator("li")
        .evaluateAll(
          (elements, suffix) =>
            (elements as { textContent: string }[]).map(
              (element) => element.textContent + suffix,
            ),
          "!",
        ),
    ).toEqual(["A!", "B!"]);
  });

  test("waitFor observes attached, visible and detached states", async () => {
    const { page, tab } = await createPage();
    await page.locator("#target").waitFor({ state: "detached", timeout: 500 });
    expect(await page.locator("#target").isHidden()).toBe(true);

    tab.afterSteps(2, () => tab.appendHtml('<div id="target">Here</div>'));
    await page.locator("#target").waitFor({ state: "visible", timeout: 2_000 });
    expect(await page.locator("#target").isVisible()).toBe(true);

    const target = tab.document.getElementById("target");
    if (target === null) throw new Error("missing target");
    target.remove();
    await page.locator("#target").waitFor({ state: "detached", timeout: 2_000 });
  });

  test("page shorthands delegate to a locator", async () => {
    const { page, tab } = await createPage(
      '<button id="save">Save</button>' +
        '<input id="name" value="old">' +
        '<input id="agree" type="checkbox">' +
        '<select id="pick"><option value="a">A</option><option value="b">B</option></select>',
    );
    layout(tab, {
      save: { x: 0, y: 0, width: 80, height: 20 },
      name: { x: 0, y: 40, width: 80, height: 20 },
      agree: { x: 0, y: 80, width: 20, height: 20 },
      pick: { x: 0, y: 120, width: 80, height: 20 },
    });

    expect(await page.textContent("#save")).toBe("Save");
    expect(await page.isVisible("#save")).toBe(true);
    await page.fill("#name", "new");
    expect(await page.inputValue("#name")).toBe("new");
    await page.press("#name", "Enter");
    await page.click("#agree");
    expect(await page.isChecked("#agree")).toBe(true);
    await page.uncheck("#agree");
    expect(await page.isChecked("#agree")).toBe(false);
    await page.check("#agree");
    expect(await page.isChecked("#agree")).toBe(true);
    expect(await page.selectOption("#pick", "a")).toEqual(["a"]);
    await page.dblclick("#save");
    await page.hover("#save");
    expect(await page.isDisabled("#name")).toBe(false);
  });
});

describe("runtime agnosticism", () => {
  test("source modules do not import node builtins", async () => {
    const files = [
      "playwright.ts",
      "playwright-ax.ts",
      "playwright-keys.ts",
      "playwright-selectors.ts",
      "driver.ts",
      "index.ts",
      "types.ts",
    ];
    for (const file of files) {
      const source = await readFile(
        new URL(`../src/${file}`, import.meta.url),
        "utf8",
      );
      expect(source).not.toMatch(/\bfrom\s+["']node:/);
      expect(source).not.toMatch(/\bimport\(\s*["']node:/);
      expect(source).not.toMatch(/\bfrom\s+["']external:/);
    }
  });

  test("package exports the playwright entry and verify-pack entries", async () => {
    const source = await readFile(
      new URL("../package.json", import.meta.url),
      "utf8",
    );
    const manifest = JSON.parse(source) as {
      exports: Record<string, unknown>;
      scripts: Record<string, string>;
    };
    expect(manifest.exports["./playwright"]).toEqual({
      types: "./dist/playwright.d.ts",
      import: "./dist/playwright.js",
    });
    expect(manifest.scripts["verify-pack"]).toContain("dist/playwright.js");
    expect(manifest.scripts["verify-pack"]).toContain("dist/playwright.d.ts");
  });
});
