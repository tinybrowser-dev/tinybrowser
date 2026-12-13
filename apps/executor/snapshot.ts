import type {
  AxNode,
  AxPropertyValue,
  AxTree,
  BrowserTab,
  NodeHandle,
} from "@tinybrowser/wasm";

import type { StoredRefEntry, StoredSnapshot } from "./store.js";

export interface ScrollMetrics {
  readonly x: number;
  readonly y: number;
  readonly viewportWidth: number;
  readonly viewportHeight: number;
  readonly pageWidth: number;
  readonly pageHeight: number;
}

export interface SnapshotInput {
  readonly tree: AxTree;
  readonly url: string;
  readonly title: string;
  readonly scroll: ScrollMetrics;
  readonly previous?: StoredSnapshot;
}

export interface SnapshotOptions {
  readonly maxChars?: number;
  readonly interactiveOnly?: boolean;
}

interface SnapshotTruncation {
  readonly text: boolean;
  readonly refs: boolean;
  readonly totalChars: number;
  readonly totalRefs: number;
  readonly omittedLines: number;
}

export interface SnapshotResult {
  readonly snapshotId: string;
  readonly url: string;
  readonly title: string;
  readonly docGeneration: string;
  readonly text: string;
  readonly fullText: string;
  readonly refs: StoredRefEntry[];
  readonly seenFingerprints: string[];
  readonly scroll: ScrollMetrics;
  readonly truncated: SnapshotTruncation;
}

const DEFAULT_MAX_CHARS = 12_000;
const MIN_MAX_CHARS = 200;
const TRUNCATION_RESERVE = 64;
const MAX_OPTIONS = 6;
const MAX_NAME_CHARS = 240;
const MAX_VALUE_CHARS = 240;
const SCROLL_TIMEOUT_MS = 1_000;

const ACTIONABLE_ROLES: ReadonlySet<string> = new Set([
  "button",
  "link",
  "textbox",
  "searchbox",
  "combobox",
  "listbox",
  "option",
  "checkbox",
  "radio",
  "switch",
  "slider",
  "spinbutton",
  "tab",
  "menuitem",
  "menuitemcheckbox",
  "menuitemradio",
  "treeitem",
]);

function normalizeWhitespace(text: string): string {
  return text.replaceAll(/[\u200b\u00ad]/g, "").replaceAll(/\s+/g, " ").trim();
}

function clip(text: string, max: number): string {
  if (text.length <= max) return text;
  return `${text.slice(0, Math.max(max - 1, 0))}…`;
}

function quote(text: string): string {
  return text.replaceAll('\\', String.raw`\\`).replaceAll('"', String.raw`\"`);
}

function handleKey(handle: NodeHandle): string {
  return `${handle.frame.toString()}:${handle.node.toString()}:${handle.documentGeneration.toString()}`;
}

function axProperty(node: AxNode, name: string): AxPropertyValue | undefined {
  for (const property of node.properties) {
    if (property.name === name) return property.value;
  }
  return undefined;
}

function axFlag(node: AxNode, name: string): boolean {
  const value = axProperty(node, name);
  if (value === undefined) return false;
  switch (value.tag) {
    case "flag":
      return value.val;
    case "text":
      return value.val === "true";
    default:
      return false;
  }
}

function axTextProperty(node: AxNode, name: string): string | undefined {
  const value = axProperty(node, name);
  return value?.tag === "text" ? value.val : undefined;
}

function axIntegerProperty(node: AxNode, name: string): number | undefined {
  const value = axProperty(node, name);
  if (value?.tag === "integer") return Number(value.val);
  if (value?.tag === "number") return value.val;
  return undefined;
}

function axTristate(
  node: AxNode,
  name: string,
): "true" | "false" | "mixed" | undefined {
  const text = axTextProperty(node, name);
  if (text === "true" || text === "false" || text === "mixed") return text;
  const value = axProperty(node, name);
  if (value?.tag === "flag") return value.val ? "true" : "false";
  return undefined;
}

function nodeStates(node: AxNode): string[] {
  const states: string[] = [];
  if (axFlag(node, "disabled")) states.push("disabled");
  if (axFlag(node, "required")) states.push("required");
  if (axFlag(node, "readonly")) states.push("readonly");
  const checked = axTristate(node, "checked");
  if (checked === "true") states.push("checked");
  else if (checked === "mixed") states.push("checked=mixed");
  if (axFlag(node, "selected")) states.push("selected");
  const pressed = axTristate(node, "pressed");
  if (pressed === "true") states.push("pressed");
  else if (pressed === "mixed") states.push("pressed=mixed");
  if (axProperty(node, "expanded") !== undefined) {
    states.push(axFlag(node, "expanded") ? "expanded" : "collapsed");
  }
  if (axFlag(node, "focused")) states.push("focused");
  if (axFlag(node, "invalid")) states.push("invalid");
  if (axFlag(node, "modal")) states.push("modal");
  if (axFlag(node, "multiselectable")) states.push("multiselectable");
  return states;
}

function nodeRole(node: AxNode): string {
  return node.role.trim().toLowerCase();
}

function isActionable(node: AxNode): boolean {
  if (ACTIONABLE_ROLES.has(nodeRole(node))) return true;
  return axFlag(node, "focusable") || axFlag(node, "editable");
}

function nodeName(node: AxNode): string {
  return node.name === undefined ? "" : normalizeWhitespace(node.name);
}

function nodeValue(node: AxNode): string | undefined {
  if (node.value === undefined) return undefined;
  const value = normalizeWhitespace(node.value);
  return value.length === 0 ? undefined : value;
}

function fingerprintFor(
  role: string,
  name: string,
  nth: number,
  value: string | undefined,
  states: readonly string[],
  url: string | undefined,
): string {
  return [
    role,
    name.toLowerCase(),
    String(nth),
    value ?? "",
    states.join(","),
    url ?? "",
  ].join("\u0000");
}

function hashText(text: string): string {
  let hash = 0x811c9dc5;
  for (let index = 0; index < text.length; index += 1) {
    hash ^= text.charCodeAt(index);
    hash = Math.imul(hash, 0x01000193) >>> 0;
  }
  return hash.toString(16).padStart(8, "0");
}

function indexTree(tree: AxTree): {
  readonly byKey: Map<string, AxNode>;
  readonly children: Map<string, AxNode[]>;
} {
  const byKey = new Map<string, AxNode>();
  const children = new Map<string, AxNode[]>();
  for (const node of tree.nodes) {
    byKey.set(handleKey(node.handle), node);
  }
  for (const node of tree.nodes) {
    if (node.parent === undefined) continue;
    const key = handleKey(node.parent);
    const list = children.get(key);
    if (list === undefined) children.set(key, [node]);
    else list.push(node);
  }
  return { byKey, children };
}

function rootsOf(
  tree: AxTree,
  byKey: Map<string, AxNode>,
): AxNode[] {
  if (tree.root !== undefined) {
    const root = byKey.get(handleKey(tree.root));
    if (root !== undefined) return [root];
  }
  return tree.nodes.filter((node) => node.parent === undefined);
}

function descendantOptions(
  node: AxNode,
  children: Map<string, AxNode[]>,
): AxNode[] {
  const options: AxNode[] = [];
  const visit = (current: AxNode): void => {
    for (const child of children.get(handleKey(current.handle)) ?? []) {
      if (nodeRole(child) === "option") options.push(child);
      else visit(child);
    }
  };
  visit(node);
  return options;
}

function truncatedLines(
  lines: readonly string[],
  maxChars: number,
): { readonly text: string; readonly omittedLines: number } {
  const full = lines.join("\n");
  if (full.length <= maxChars) return { text: full, omittedLines: 0 };
  const budget = Math.max(maxChars - TRUNCATION_RESERVE, 0);
  const headBudget = Math.floor(budget * 0.8);
  const tailBudget = budget - headBudget;

  const head: string[] = [];
  let headChars = 0;
  for (const line of lines) {
    const cost = line.length + 1;
    if (headChars + cost > headBudget) break;
    head.push(line);
    headChars += cost;
  }
  if (head.length === 0 && lines.length > 0) {
    head.push(clip(lines[0] ?? "", Math.max(headBudget - 1, 1)));
    headChars = (head[0] ?? "").length + 1;
  }

  const tail: string[] = [];
  let tailChars = 0;
  for (let index = lines.length - 1; index >= head.length; index -= 1) {
    const line = lines[index] ?? "";
    const cost = line.length + 1;
    if (tailChars + cost > tailBudget) break;
    tail.unshift(line);
    tailChars += cost;
  }
  if (tail.length === 0 && lines.length > head.length) {
    const last = lines.at(-1) ?? "";
    tail.unshift(clip(last, Math.max(tailBudget - 1, 1)));
    tailChars = (tail[0] ?? "").length + 1;
  }

  const omittedLines = Math.max(lines.length - head.length - tail.length, 0);
  const marker = `... ${omittedLines} lines truncated ...`;
  return { text: [...head, marker, ...tail].join("\n"), omittedLines };
}

function headerLine(
  tree: AxTree,
  url: string,
  title: string,
  scroll: ScrollMetrics,
): string {
  const state = tree.truncated ? "partial" : "page";
  const heading = title.length === 0 ? "(untitled)" : title;
  const above = Math.max(0, Math.round(scroll.y));
  const below = Math.max(
    0,
    Math.round(scroll.pageHeight - scroll.viewportHeight - scroll.y),
  );
  const depth = Math.round((scroll.y + scroll.viewportHeight) / scroll.pageHeight * 100);
  const percent = Number.isFinite(depth)
    ? Math.min(100, Math.max(0, depth))
    : 100;
  return `[${state}] ${normalizeWhitespace(heading)} | ${normalizeWhitespace(url)} | viewport ${scroll.viewportWidth}x${scroll.viewportHeight} | scroll: ${above}px above, ${below}px below (${percent}%)`;
}

export function formatSnapshot(
  input: SnapshotInput,
  options: SnapshotOptions = {},
): SnapshotResult {
  const { tree, url, title, scroll, previous } = input;
  const maxChars =
    options.maxChars === undefined
      ? DEFAULT_MAX_CHARS
      : Math.max(Math.trunc(options.maxChars), MIN_MAX_CHARS);
  const interactiveOnly = options.interactiveOnly === true;
  const { byKey, children } = indexTree(tree);
  const documentGeneration =
    tree.root?.documentGeneration.toString() ??
    tree.nodes[0]?.handle.documentGeneration.toString() ??
    "0";

  const refs: StoredRefEntry[] = [];
  const refsByKey = new Map<string, StoredRefEntry>();
  const nthCounts = new Map<string, number>();
  const summarizedOptions = new Set<string>();

  for (const node of tree.nodes) {
    if (node.ignored) continue;
    if (!isActionable(node)) continue;
    const role = nodeRole(node);
    const name = nodeName(node);
    const nthKey = `${role}\u0000${name.toLowerCase()}`;
    const nth = nthCounts.get(nthKey) ?? 0;
    nthCounts.set(nthKey, nth + 1);
    const value = nodeValue(node);
    const states = nodeStates(node);
    const href = axTextProperty(node, "url");
    const entry: StoredRefEntry = {
      ref: `e${refs.length + 1}`,
      role,
      ...(name.length === 0 ? {} : { name }),
      ...(value === undefined ? {} : { value }),
      states,
      frame: node.handle.frame.toString(),
      node: node.handle.node.toString(),
      documentGeneration: node.handle.documentGeneration.toString(),
      nth,
      fingerprint: fingerprintFor(role, name, nth, value, states, href),
    };
    refs.push(entry);
    refsByKey.set(handleKey(node.handle), entry);
  }

  for (const node of tree.nodes) {
    if (node.ignored) continue;
    if (nodeRole(node) !== "combobox" && nodeRole(node) !== "listbox") continue;
    for (const option of descendantOptions(node, children)) {
      summarizedOptions.add(handleKey(option.handle));
    }
  }

  const sameDocument =
    previous !== undefined &&
    previous.url === url &&
    previous.docGeneration === documentGeneration;
  const seenBefore = new Set(
    sameDocument ? previous.seenFingerprints : [],
  );
  const seenFingerprints = [...seenBefore];
  for (const entry of refs) {
    if (!seenBefore.has(entry.fingerprint)) {
      seenFingerprints.push(entry.fingerprint);
    }
  }

  const lines: string[] = [headerLine(tree, url, title, scroll)];
  let lastText: string | undefined;

  const visit = (
    node: AxNode,
    namedAncestors: readonly string[],
  ): void => {
    const key = handleKey(node.handle);
    if (node.ignored) {
      for (const child of children.get(key) ?? []) visit(child, namedAncestors);
      return;
    }
    const role = nodeRole(node);
    const name = nodeName(node);
    const entry = refsByKey.get(key);

    if (role === "statictext") {
      if (interactiveOnly) return;
      if (name.length === 0) return;
      const lower = name.toLowerCase();
      if (
        namedAncestors.some((ancestor) =>
          ancestor.toLowerCase().includes(lower),
        )
      ) {
        return;
      }
      if (lastText === name) return;
      lines.push(clip(name, MAX_VALUE_CHARS));
      lastText = name;
      return;
    }

    if (role === "heading") {
      if (!interactiveOnly) {
        const level = Math.min(
          Math.max(axIntegerProperty(node, "level") ?? 2, 1),
          6,
        );
        const text = name.length === 0 ? "(heading)" : name;
        lines.push(`${"#".repeat(level)} ${clip(text, MAX_NAME_CHARS)}`);
      }
    } else if (entry !== undefined) {
      if (!summarizedOptions.has(key)) {
        const marker =
          sameDocument && !seenBefore.has(entry.fingerprint) ? "*" : "";
        let line = `${marker}[${entry.ref}] ${entry.role}`;
        if (entry.name !== undefined) {
          line += ` "${quote(clip(entry.name, MAX_NAME_CHARS))}"`;
        }
        if (entry.value !== undefined) {
          line += ` = "${quote(clip(entry.value, MAX_VALUE_CHARS))}"`;
        }
        for (const state of entry.states) line += ` [${state}]`;
        const href = axTextProperty(node, "url");
        if (href !== undefined && href.length > 0) {
          line += ` url="${quote(clip(href, MAX_VALUE_CHARS))}"`;
        }
        if (role === "combobox" || role === "listbox") {
          const names = descendantOptions(node, children)
            .map(nodeName)
            .filter((option) => option.length > 0);
          if (names.length > 0) {
            const shown = names.slice(0, MAX_OPTIONS);
            const more = names.length - shown.length;
            line += ` options: ${shown.map((option) => clip(option, MAX_NAME_CHARS)).join(", ")}`;
            if (more > 0) line += `, … +${more} more`;
          }
        }
        lines.push(line);
        lastText = undefined;
      }
    }

    const named =
      name.length > 0 &&
      (role === "heading" || entry !== undefined);
    const nextAncestors = named
      ? [...namedAncestors, name]
      : namedAncestors;
    for (const child of children.get(key) ?? []) {
      visit(child, nextAncestors);
    }
  };

  for (const root of rootsOf(tree, byKey)) visit(root, []);

  const fullText = lines.join("\n");
  const truncated = truncatedLines(lines, maxChars);
  const fingerprintSeed = refs.map((entry) => entry.fingerprint).join("|");
  const snapshotId = `snap_${hashText(
    `${url}\u0000${documentGeneration}\u0000${tree.mutationEpoch.toString()}\u0000${fingerprintSeed}`,
  )}`;

  return {
    snapshotId,
    url,
    title,
    docGeneration: documentGeneration,
    text: truncated.text,
    fullText,
    refs,
    seenFingerprints,
    scroll,
    truncated: {
      text: fullText.length > maxChars,
      refs: tree.truncated,
      totalChars: fullText.length,
      totalRefs: refs.length,
      omittedLines: truncated.omittedLines,
    },
  };
}

export function resolveSnapshotRef(
  tree: AxTree,
  target: {
    readonly role: string;
    readonly name?: string;
    readonly nth: number;
  },
): NodeHandle | undefined {
  const desiredRole = target.role.trim().toLowerCase();
  const desiredName = (target.name ?? "").toLowerCase();
  const nthCounts = new Map<string, number>();
  for (const node of tree.nodes) {
    if (node.ignored) continue;
    if (!isActionable(node)) continue;
    const role = nodeRole(node);
    const name = nodeName(node);
    const key = `${role}\u0000${name.toLowerCase()}`;
    const nth = nthCounts.get(key) ?? 0;
    nthCounts.set(key, nth + 1);
    if (
      role === desiredRole &&
      name.toLowerCase() === desiredName &&
      nth === target.nth
    ) {
      return node.handle;
    }
  }
  return undefined;
}

export function collectScrollMetrics(tab: BrowserTab): ScrollMetrics {
  const raw = tab.evaluate(
    "(() => { const d = document.documentElement; return JSON.stringify({ x: window.scrollX, y: window.scrollY, viewportWidth: window.innerWidth, viewportHeight: window.innerHeight, pageWidth: d === null ? window.innerWidth : Math.max(d.scrollWidth, window.innerWidth), pageHeight: d === null ? window.innerHeight : Math.max(d.scrollHeight, window.innerHeight) }); })()",
    { timeoutMs: SCROLL_TIMEOUT_MS },
  );
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    throw new Error("scroll metrics evaluation returned invalid JSON");
  }
  if (parsed === null || typeof parsed !== "object") {
    throw new Error("scroll metrics evaluation returned a non-object");
  }
  const record = parsed as Record<string, unknown>;
  const read = (key: string): number => {
    const value = record[key];
    if (typeof value !== "number" || !Number.isFinite(value)) {
      throw new Error(`scroll metrics evaluation returned an invalid ${key}`);
    }
    return value;
  };
  const viewportWidth = Math.max(1, read("viewportWidth"));
  const viewportHeight = Math.max(1, read("viewportHeight"));
  return {
    x: read("x"),
    y: read("y"),
    viewportWidth,
    viewportHeight,
    pageWidth: Math.max(read("pageWidth"), viewportWidth),
    pageHeight: Math.max(read("pageHeight"), viewportHeight),
  };
}
