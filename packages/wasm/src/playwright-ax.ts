// https://www.w3.org/TR/html-aam-1.0/
// https://www.w3.org/TR/accname-1.2/
// https://w3c.github.io/aria/#namefromauthor

import type { TextMatchSpec } from "./playwright-selectors.js";
import type { AxNode, AxProperty, AxPropertyValue, AxTree, NodeHandle } from "./types.js";

function normalizeWhitespace(text: string): string {
  return text.replaceAll(/[\u200b\u00ad]/g, "").replaceAll(/\s+/g, " ").trim();
}

export function matchesTextSpec(
  spec: TextMatchSpec | undefined,
  text: string,
): boolean {
  if (spec === undefined) return true;
  if (spec.kind === "regex") {
    const expression = new RegExp(spec.source, spec.flags);
    return expression.test(text);
  }
  const normalized = normalizeWhitespace(text);
  if (spec.exact) return normalized === normalizeWhitespace(spec.value);
  return normalized
    .toLowerCase()
    .includes(normalizeWhitespace(spec.value).toLowerCase());
}

export function handleKey(handle: NodeHandle): string {
  return `${handle.frame}:${handle.node}:${handle.documentGeneration}`;
}

export function sameHandle(left: NodeHandle, right: NodeHandle): boolean {
  return (
    left.frame === right.frame &&
    left.node === right.node &&
    left.documentGeneration === right.documentGeneration
  );
}

function axProperty(node: AxNode, name: string): AxPropertyValue | undefined {
  for (const property of node.properties) {
    if (property.name === name) return property.value;
  }
  return undefined;
}

function propertyValue(property: AxProperty): unknown {
  switch (property.value.tag) {
    case "flag":
      return property.value.val;
    case "integer":
      return property.value.val;
    case "number":
      return property.value.val;
    case "text":
      return property.value.val;
    case "nodes":
      return property.value.val;
    default: {
      const exhaustive: never = property.value;
      return exhaustive;
    }
  }
}

export function axFlag(node: AxNode, name: string): boolean {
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

export function axIntegerProperty(node: AxNode, name: string): number | undefined {
  const value = axProperty(node, name);
  if (value?.tag === "integer") return Number(value.val);
  if (value?.tag === "number") return value.val;
  return undefined;
}

export function axTristate(
  node: AxNode,
  name: string,
): "true" | "false" | "mixed" | undefined {
  const value = axTextProperty(node, name);
  if (value === "true" || value === "false" || value === "mixed") return value;
  const flag = axProperty(node, name);
  if (flag?.tag === "flag") return flag.val ? "true" : "false";
  return undefined;
}

const ROLE_ALIASES: ReadonlyMap<string, string> = new Map<string, string>([
  ["img", "image"],
  ["image", "image"],
  ["rootwebarea", "document"],
  ["webarea", "document"],
]);

export function normalizeRole(role: string): string {
  const lower = role.trim().toLowerCase();
  return ROLE_ALIASES.get(lower) ?? lower;
}

export function axNodeText(nodes: readonly AxNode[]): string {
  const parts: string[] = [];
  for (const node of nodes) {
    if (node.role === "StaticText" && node.name !== undefined) {
      parts.push(node.name);
    }
  }
  return normalizeWhitespace(parts.join(" "));
}

function axSubtreeText(
  tree: AxTree,
  root: NodeHandle | undefined,
): string {
  const nodes = tree.nodes.filter(
    (node) => root === undefined || !sameHandle(node.handle, root),
  );
  return axNodeText(nodes);
}

function childrenByParent(tree: AxTree): Map<string, AxNode[]> {
  const byHandle = new Map<string, AxNode>();
  for (const node of tree.nodes) byHandle.set(handleKey(node.handle), node);
  const children = new Map<string, AxNode[]>();
  for (const node of tree.nodes) {
    const parent = node.parent;
    if (parent === undefined) continue;
    const key = handleKey(parent);
    const list = children.get(key);
    if (list === undefined) children.set(key, [node]);
    else list.push(node);
  }
  return children;
}

function yamlEscapeValue(value: string): string {
  const needsQuotes =
    value.length === 0 ||
    /^\s|\s$/.test(value) ||
    /[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f]/.test(value) ||
    value.startsWith("-") ||
    /[\n:](\s|$)/.test(value) ||
    /\s#/.test(value) ||
    /[\n\r]/.test(value) ||
    /^[&*\],?!>|@"'#%]/.test(value) ||
    /[{}`]/.test(value) ||
    value.startsWith("[") ||
    !Number.isNaN(Number(value)) ||
    ["y", "n", "yes", "no", "true", "false", "on", "off", "null"].includes(
      value.toLowerCase(),
    );
  if (!needsQuotes) return value;
  return `"${value.replaceAll(/[\\"\x00-\x1f\x7f-\x9f]/g, (character) => {
    switch (character) {
      case "\\":
        return String.raw`\\`;
      case '"':
        return String.raw`\"`;
      case "\b":
        return String.raw`\b`;
      case "\f":
        return String.raw`\f`;
      case "\n":
        return String.raw`\n`;
      case "\r":
        return String.raw`\r`;
      case "\t":
        return String.raw`\t`;
      default: {
        const code = character.charCodeAt(0);
        return `\\x${code.toString(16).padStart(2, "0")}`;
      }
    }
  })}"`;
}

function ariaKey(node: AxNode): string {
  let key = node.role;
  const name = node.name === undefined ? "" : normalizeWhitespace(node.name);
  if (name.length > 0) key += ` ${JSON.stringify(name)}`;
  const checked = axTristate(node, "checked");
  if (checked === "mixed") key += " [checked=mixed]";
  else if (checked === "true") key += " [checked]";
  if (axFlag(node, "disabled")) key += " [disabled]";
  if (axFlag(node, "expanded")) key += " [expanded]";
  if (axFlag(node, "focused")) key += " [active]";
  if (axFlag(node, "invalid")) key += " [invalid]";
  const level = axIntegerProperty(node, "level");
  if (level !== undefined) key += ` [level=${level}]`;
  const pressed = axTristate(node, "pressed");
  if (pressed === "mixed") key += " [pressed=mixed]";
  else if (pressed === "true") key += " [pressed]";
  if (axFlag(node, "selected")) key += " [selected]";
  return key;
}

function isTransparent(node: AxNode): boolean {
  if (node.role === "RootWebArea" || node.role === "WebArea") return true;
  if (
    (node.role === "generic" ||
      node.role === "none" ||
      node.role === "presentation") &&
    (node.name === undefined || node.name.trim() === "")
  ) {
    return true;
  }
  return false;
}

export interface AriaSnapshotOptions {
  root?: NodeHandle;
}

export function ariaSnapshot(tree: AxTree, options: AriaSnapshotOptions = {}): string {
  const children = childrenByParent(tree);
  const roots: AxNode[] = [];
  if (options.root !== undefined) {
    for (const node of tree.nodes) {
      if (sameHandle(node.handle, options.root)) roots.push(node);
    }
  } else if (tree.root !== undefined) {
    for (const node of tree.nodes) {
      if (sameHandle(node.handle, tree.root)) roots.push(node);
    }
  }
  if (roots.length === 0) {
    roots.push(...tree.nodes.filter((node) => node.parent === undefined));
  }

  const indent = (depth: number): string => "  ".repeat(depth);
  const visit = (
    node: AxNode,
    depth: number,
    namedAncestor: boolean,
  ): string[] => {
    if (node.ignored) return [];
    const descendants = children.get(handleKey(node.handle)) ?? [];
    if (isTransparent(node)) {
      return descendants.flatMap((child) =>
        visit(child, depth, namedAncestor),
      );
    }
    if (node.role === "StaticText") {
      if (namedAncestor) return [];
      const text = node.name === undefined ? "" : normalizeWhitespace(node.name);
      if (text.length === 0) return [];
      return [`${indent(depth)}- text: ${yamlEscapeValue(text)}`];
    }
    const named =
      node.name !== undefined && normalizeWhitespace(node.name).length > 0;
    const key = ariaKey(node);
    const childLines = descendants.flatMap((child) =>
      visit(child, depth + 1, namedAncestor || named),
    );
    if (childLines.length === 0) {
      return [`${indent(depth)}- ${yamlEscapeValue(key)}`];
    }
    return [`${indent(depth)}- ${yamlEscapeValue(key)}:`, ...childLines];
  };
  return roots.flatMap((root) => visit(root, 0, false)).join("\n");
}

function axPropertyDebug(property: AxProperty): unknown {
  return propertyValue(property);
}
