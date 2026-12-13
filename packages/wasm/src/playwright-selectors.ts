// https://www.w3.org/TR/html-aam-1.0/
// https://www.w3.org/TR/accname-1.2/

export type TextMatchSpec =
  | { kind: "string"; value: string; exact: boolean }
  | { kind: "regex"; source: string; flags: string };

export function toTextMatchSpec(
  input: string | RegExp,
  exact = false,
): TextMatchSpec {
  if (typeof input === "string") {
    return { kind: "string", value: input, exact };
  }
  return { kind: "regex", source: input.source, flags: input.flags };
}

export interface RoleStepOptions {
  name?: TextMatchSpec;
  checked?: boolean;
  disabled?: boolean;
  selected?: boolean;
  pressed?: boolean;
  expanded?: boolean;
  level?: number;
  includeHidden?: boolean;
}

export interface FilterStepOptions {
  hasText?: TextMatchSpec;
  hasNotText?: TextMatchSpec;
  has?: readonly LocatorStep[];
  hasNot?: readonly LocatorStep[];
}

export type LocatorStep =
  | { kind: "css"; selector: string }
  | { kind: "role"; role: string; options?: RoleStepOptions }
  | { kind: "text"; text: TextMatchSpec }
  | { kind: "label"; text: TextMatchSpec }
  | { kind: "placeholder"; text: TextMatchSpec }
  | { kind: "alt"; text: TextMatchSpec }
  | { kind: "title"; text: TextMatchSpec }
  | { kind: "testid"; testId: TextMatchSpec; attribute: string }
  | { kind: "nth"; index: number }
  | { kind: "filter"; options: FilterStepOptions };

export type LocatorOperation =
  | { kind: "count" }
  | { kind: "allTextContents" }
  | { kind: "allInnerTexts" }
  | { kind: "inspect"; strict: boolean }
  | { kind: "getAttribute"; name: string; strict: boolean }
  | {
      kind: "preparePointer";
      strict: boolean;
      requireEnabled: boolean;
      scroll: boolean;
    }
  | {
      kind: "prepareFill";
      strict: boolean;
      mode: "select-all" | "caret-end";
    }
  | { kind: "dispatchChange"; strict: boolean }
  | {
      kind: "selectOption";
      strict: boolean;
      values: readonly {
        value?: string;
        label?: string;
        index?: number;
      }[];
    }
  | { kind: "focus"; strict: boolean }
  | { kind: "scrollIntoView"; strict: boolean }
  | {
      kind: "evaluate";
      strict: boolean;
      fnSource: string;
      argJson: string;
    }
  | { kind: "evaluateAll"; fnSource: string; argJson: string };

export function parseSelector(selector: string): LocatorStep[] {
  if (selector.trim() === "") {
    throw new Error("selector must not be empty");
  }
  const segments = splitTopLevel(selector);
  const steps: LocatorStep[] = [];
  for (const rawSegment of segments) {
    const segment = rawSegment.trim();
    if (segment === "") {
      throw new Error(`empty selector segment in "${selector}"`);
    }
    steps.push(parseSegment(segment));
  }
  return steps;
}

function splitTopLevel(selector: string): string[] {
  const segments: string[] = [];
  let current = "";
  let quote: string | null = null;
  let escaped = false;
  let bracketDepth = 0;
  let parenDepth = 0;
  for (let index = 0; index < selector.length; index += 1) {
    const ch = selector.charAt(index);
    if (quote !== null) {
      current += ch;
      if (escaped) {
        escaped = false;
        continue;
      }
      if (ch === "\\") {
        escaped = true;
        continue;
      }
      if (ch === quote) {
        quote = null;
      }
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
      current += ch;
      continue;
    }
    if (ch === "[") {
      bracketDepth += 1;
      current += ch;
      continue;
    }
    if (ch === "]") {
      if (bracketDepth > 0) {
        bracketDepth -= 1;
      }
      current += ch;
      continue;
    }
    if (ch === "(") {
      parenDepth += 1;
      current += ch;
      continue;
    }
    if (ch === ")") {
      if (parenDepth > 0) {
        parenDepth -= 1;
      }
      current += ch;
      continue;
    }
    if (
      ch === ">" &&
      selector.charAt(index + 1) === ">" &&
      bracketDepth === 0 &&
      parenDepth === 0
    ) {
      segments.push(current);
      current = "";
      index += 1;
      continue;
    }
    current += ch;
  }
  segments.push(current);
  return segments;
}

function parseSegment(segment: string): LocatorStep {
  if (segment.startsWith("css=")) {
    const selector = segment.slice(4);
    if (selector === "") {
      throw new Error("css= selector requires a value");
    }
    return { kind: "css", selector };
  }
  if (segment.startsWith("text=")) {
    return parseTextStep(segment.slice(5));
  }
  if (segment.startsWith("nth=")) {
    return parseNthStep(segment.slice(4));
  }
  if (segment.startsWith("role=")) {
    return parseRoleStep(segment.slice(5));
  }
  return { kind: "css", selector: segment };
}

function parseTextStep(value: string): LocatorStep {
  const trimmed = value.trim();
  const unquoted = unquoteIfWrapped(trimmed);
  if (unquoted !== null) {
    return {
      kind: "text",
      text: { kind: "string", value: unquoted, exact: true },
    };
  }
  const regex = parseRegexLiteral(trimmed);
  if (regex !== null) {
    return {
      kind: "text",
      text: { kind: "regex", source: regex.source, flags: regex.flags },
    };
  }
  return {
    kind: "text",
    text: { kind: "string", value: trimmed, exact: false },
  };
}

function parseNthStep(value: string): LocatorStep {
  const trimmed = value.trim();
  if (!/^[+-]?\d+$/.test(trimmed)) {
    throw new Error(`invalid nth index: "${value}"`);
  }
  const index = Number(trimmed);
  if (!Number.isSafeInteger(index)) {
    throw new Error(`invalid nth index: "${value}"`);
  }
  return { kind: "nth", index };
}

function parseRoleStep(value: string): LocatorStep {
  const bracketIndex = value.indexOf("[");
  const role =
    bracketIndex === -1
      ? value.trim().toLowerCase()
      : value.slice(0, bracketIndex).trim().toLowerCase();
  if (role === "") {
    throw new Error("role= selector requires a role");
  }
  const options =
    bracketIndex === -1 ? {} : parseRoleOptions(value.slice(bracketIndex));
  if (Object.keys(options).length === 0) {
    return { kind: "role", role };
  }
  return { kind: "role", role, options };
}

function parseRoleOptions(source: string): RoleStepOptions {
  const entries = new Map<string, string>();
  let index = 0;
  while (index < source.length) {
    const ch = source.charAt(index);
    if (/\s/.test(ch)) {
      index += 1;
      continue;
    }
    if (ch !== "[") {
      throw new Error(`invalid role options: "${source}"`);
    }
    const end = findBracketEnd(source, index);
    const body = source.slice(index + 1, end);
    index = end + 1;
    for (const attribute of splitAttributes(body)) {
      const equalsIndex = attribute.indexOf("=");
      if (equalsIndex === -1) {
        throw new Error(`role option requires a value: "${attribute.trim()}"`);
      }
      const key = attribute.slice(0, equalsIndex).trim().toLowerCase();
      const rawValue = attribute.slice(equalsIndex + 1).trim();
      if (key === "") {
        throw new Error(`role option requires a name: "${attribute}"`);
      }
      if (entries.has(key)) {
        throw new Error(`duplicate role option: "${key}"`);
      }
      entries.set(key, rawValue);
    }
  }
  return buildRoleOptions(entries);
}

function findBracketEnd(source: string, start: number): number {
  let quote: string | null = null;
  let escaped = false;
  let inRegex = false;
  let inClass = false;
  for (let index = start + 1; index < source.length; index += 1) {
    const ch = source.charAt(index);
    if (quote !== null) {
      if (escaped) {
        escaped = false;
        continue;
      }
      if (ch === "\\") {
        escaped = true;
        continue;
      }
      if (ch === quote) {
        quote = null;
      }
      continue;
    }
    if (inRegex) {
      if (escaped) {
        escaped = false;
        continue;
      }
      if (ch === "\\") {
        escaped = true;
        continue;
      }
      if (ch === "[") {
        inClass = true;
        continue;
      }
      if (ch === "]") {
        inClass = false;
        continue;
      }
      if (ch === "/" && !inClass) {
        inRegex = false;
      }
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
      continue;
    }
    if (ch === "/" && source.charAt(index - 1) === "=") {
      inRegex = true;
      continue;
    }
    if (ch === "[") {
      throw new Error(
        `nested role option brackets are not supported: "${source}"`,
      );
    }
    if (ch === "]") {
      return index;
    }
  }
  throw new Error(`unterminated role option: "${source}"`);
}

function splitAttributes(body: string): string[] {
  const result: string[] = [];
  let current = "";
  let quote: string | null = null;
  let escaped = false;
  let inRegex = false;
  let inClass = false;
  for (let index = 0; index < body.length; index += 1) {
    const ch = body.charAt(index);
    if (quote !== null) {
      current += ch;
      if (escaped) {
        escaped = false;
        continue;
      }
      if (ch === "\\") {
        escaped = true;
        continue;
      }
      if (ch === quote) {
        quote = null;
      }
      continue;
    }
    if (inRegex) {
      current += ch;
      if (escaped) {
        escaped = false;
        continue;
      }
      if (ch === "\\") {
        escaped = true;
        continue;
      }
      if (ch === "[") {
        inClass = true;
        continue;
      }
      if (ch === "]") {
        inClass = false;
        continue;
      }
      if (ch === "/" && !inClass) {
        inRegex = false;
      }
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
      current += ch;
      continue;
    }
    if (ch === "/" && current.endsWith("=")) {
      inRegex = true;
      current += ch;
      continue;
    }
    if (/\s/.test(ch)) {
      if (current !== "") {
        result.push(current);
        current = "";
      }
      continue;
    }
    current += ch;
  }
  if (current !== "") {
    result.push(current);
  }
  return result;
}

function buildRoleOptions(entries: Map<string, string>): RoleStepOptions {
  const known = new Set([
    "name",
    "exact",
    "checked",
    "disabled",
    "selected",
    "pressed",
    "expanded",
    "level",
  ]);
  for (const key of entries.keys()) {
    if (!known.has(key)) {
      throw new Error(`unknown role option: "${key}"`);
    }
  }
  const options: RoleStepOptions = {};
  const exactRaw = entries.get("exact");
  const exact = exactRaw === undefined ? false : parseBoolean("exact", exactRaw);
  const nameRaw = entries.get("name");
  if (nameRaw !== undefined) {
    options.name = parseTextMatchValue(nameRaw, exact);
  }
  const checked = entries.get("checked");
  if (checked !== undefined) {
    options.checked = parseBoolean("checked", checked);
  }
  const disabled = entries.get("disabled");
  if (disabled !== undefined) {
    options.disabled = parseBoolean("disabled", disabled);
  }
  const selected = entries.get("selected");
  if (selected !== undefined) {
    options.selected = parseBoolean("selected", selected);
  }
  const pressed = entries.get("pressed");
  if (pressed !== undefined) {
    options.pressed = parseBoolean("pressed", pressed);
  }
  const expanded = entries.get("expanded");
  if (expanded !== undefined) {
    options.expanded = parseBoolean("expanded", expanded);
  }
  const level = entries.get("level");
  if (level !== undefined) {
    if (!/^-?\d+$/.test(level)) {
      throw new Error(`invalid level option: "${level}"`);
    }
    options.level = Number(level);
  }
  return options;
}

function parseBoolean(name: string, raw: string): boolean {
  const value = unquoteIfWrapped(raw.trim()) ?? raw.trim();
  if (value === "true") {
    return true;
  }
  if (value === "false") {
    return false;
  }
  throw new Error(`invalid ${name} option: "${raw}"`);
}

function parseTextMatchValue(raw: string, exact: boolean): TextMatchSpec {
  const value = raw.trim();
  const unquoted = unquoteIfWrapped(value);
  if (unquoted !== null) {
    return { kind: "string", value: unquoted, exact };
  }
  const regex = parseRegexLiteral(value);
  if (regex !== null) {
    return { kind: "regex", source: regex.source, flags: regex.flags };
  }
  if (value === "") {
    throw new Error("role name option requires a value");
  }
  return { kind: "string", value, exact };
}

function unquoteIfWrapped(value: string): string | null {
  if (value.length < 2) {
    return null;
  }
  const quote = value.charAt(0);
  if (quote !== '"' && quote !== "'") {
    return null;
  }
  let escaped = false;
  for (let index = 1; index < value.length; index += 1) {
    const ch = value.charAt(index);
    if (escaped) {
      escaped = false;
      continue;
    }
    if (ch === "\\") {
      escaped = true;
      continue;
    }
    if (ch === quote) {
      if (index !== value.length - 1) {
        return null;
      }
      return unescapeString(value.slice(1, index));
    }
  }
  return null;
}

function unescapeString(value: string): string {
  let result = "";
  for (let index = 0; index < value.length; index += 1) {
    const ch = value.charAt(index);
    if (ch !== "\\") {
      result += ch;
      continue;
    }
    const next = value.charAt(index + 1);
    if (next === "") {
      result += "\\";
      continue;
    }
    switch (next) {
      case "n":
        result += "\n";
        break;
      case "r":
        result += "\r";
        break;
      case "t":
        result += "\t";
        break;
      case "b":
        result += "\b";
        break;
      case "f":
        result += "\f";
        break;
      case "v":
        result += "\v";
        break;
      case "0":
        result += "\0";
        break;
      default:
        result += next;
        break;
    }
    index += 1;
  }
  return result;
}

function parseRegexLiteral(
  value: string,
): { source: string; flags: string } | null {
  if (value.length < 2 || value.charAt(0) !== "/") {
    return null;
  }
  let escaped = false;
  let inClass = false;
  for (let index = 1; index < value.length; index += 1) {
    const ch = value.charAt(index);
    if (escaped) {
      escaped = false;
      continue;
    }
    if (ch === "\\") {
      escaped = true;
      continue;
    }
    if (ch === "[") {
      inClass = true;
      continue;
    }
    if (ch === "]") {
      inClass = false;
      continue;
    }
    if (ch === "/" && !inClass) {
      const flags = value.slice(index + 1);
      if (!/^[dgimsuvy]*$/.test(flags)) {
        return null;
      }
      return { source: value.slice(1, index), flags };
    }
  }
  return null;
}

const HELPER_SOURCE = String.raw`
const normalizeText = function (value) {
  if (value === null || value === undefined) {
    return "";
  }
  return String(value).replace(/\s+/g, " ").trim();
};
const makeError = function (kind, message, count) {
  const error = new Error(message);
  error.tinyBrowserKind = kind;
  if (typeof count === "number") {
    error.tinyBrowserCount = count;
  }
  return error;
};
const textMatches = function (spec, text) {
  if (!spec) {
    return true;
  }
  if (spec.kind === "regex") {
    return new RegExp(spec.source, spec.flags).test(text);
  }
  if (spec.exact) {
    return text === normalizeText(spec.value);
  }
  return text.toLowerCase().indexOf(String(spec.value).toLowerCase()) !== -1;
};
const elementText = function (element) {
  if (!element) {
    return "";
  }
  const inner = typeof element.innerText === "string" ? element.innerText : "";
  return normalizeText(inner || element.textContent || "");
};
const parentAcross = function (element) {
  if (!element) {
    return null;
  }
  if (element.parentElement) {
    return element.parentElement;
  }
  const root = element.getRootNode ? element.getRootNode() : null;
  if (root && root.host) {
    return root.host;
  }
  return null;
};
const collectRoots = function (scope) {
  const roots = [];
  const visit = function (root) {
    roots.push(root);
    if (!root.querySelectorAll) {
      return;
    }
    const descendants = root.querySelectorAll("*");
    for (let index = 0; index < descendants.length; index += 1) {
      const element = descendants[index];
      if (element && element.shadowRoot) {
        visit(element.shadowRoot);
      }
    }
  };
  visit(scope);
  return roots;
};
const queryAllInScope = function (scope, selector) {
  const roots = collectRoots(scope);
  const seen = new Set();
  const result = [];
  for (let rootIndex = 0; rootIndex < roots.length; rootIndex += 1) {
    let matches;
    try {
      matches = roots[rootIndex].querySelectorAll(selector);
    } catch {
      throw makeError("selector", "invalid CSS selector: " + selector);
    }
    for (let index = 0; index < matches.length; index += 1) {
      const element = matches[index];
      if (element && !seen.has(element)) {
        seen.add(element);
        result.push(element);
      }
    }
  }
  return result;
};
const queryAllElements = function (scopes) {
  const seen = new Set();
  const result = [];
  const walk = function (root) {
    if (!root.querySelectorAll) {
      return;
    }
    const matches = root.querySelectorAll("*");
    for (let index = 0; index < matches.length; index += 1) {
      const element = matches[index];
      if (element && !seen.has(element)) {
        seen.add(element);
        result.push(element);
      }
    }
    for (let index = 0; index < matches.length; index += 1) {
      const element = matches[index];
      if (element && element.shadowRoot) {
        walk(element.shadowRoot);
      }
    }
  };
  for (let scopeIndex = 0; scopeIndex < scopes.length; scopeIndex += 1) {
    walk(scopes[scopeIndex]);
  }
  return result;
};
const isVisible = function (element) {
  if (!element || !element.isConnected) {
    return false;
  }
  let node = element;
  while (node && node.nodeType === 1) {
    const style = getComputedStyle(node);
    if (style.display === "none") {
      return false;
    }
    node = parentAcross(node);
  }
  const style = getComputedStyle(element);
  if (style.visibility === "hidden" || style.visibility === "collapse") {
    return false;
  }
  const rect = element.getBoundingClientRect();
  return rect.width > 0 || rect.height > 0;
};
const isDisabled = function (element) {
  if (!element) {
    return false;
  }
  if (element.disabled === true) {
    return true;
  }
  if (element.getAttribute && element.getAttribute("aria-disabled") === "true") {
    return true;
  }
  let node = element;
  while (node) {
    const name = node.localName ? node.localName.toLowerCase() : "";
    if (name === "fieldset" && node.hasAttribute("disabled")) {
      const legend = node.querySelector(":scope > legend");
      if (!legend || !legend.contains(element)) {
        return true;
      }
    }
    node = parentAcross(node);
  }
  return false;
};
const isEditable = function (element) {
  const tag = element.localName ? element.localName.toLowerCase() : "";
  if (tag === "textarea") {
    return true;
  }
  if (tag === "input") {
    const type = (element.getAttribute("type") || "text").toLowerCase();
    return (
      type !== "button" &&
      type !== "submit" &&
      type !== "reset" &&
      type !== "checkbox" &&
      type !== "radio" &&
      type !== "file" &&
      type !== "image" &&
      type !== "range" &&
      type !== "color" &&
      type !== "hidden"
    );
  }
  return element.isContentEditable === true;
};
const elementValue = function (element) {
  if (typeof element.value === "string") {
    return element.value;
  }
  return element.textContent === null || element.textContent === undefined
    ? ""
    : String(element.textContent);
};
const setSelection = function (element, mode) {
  if (typeof element.setSelectionRange === "function") {
    const length = typeof element.value === "string" ? element.value.length : 0;
    if (mode === "select-all") {
      element.setSelectionRange(0, length);
    } else {
      element.setSelectionRange(length, length);
    }
    return;
  }
  const owner = element.ownerDocument;
  if (!owner || typeof owner.createRange !== "function") {
    return;
  }
  const range = owner.createRange();
  range.selectNodeContents(element);
  if (mode === "caret-end") {
    range.collapse(false);
  }
  const view = owner.defaultView;
  const selection = view && view.getSelection ? view.getSelection() : null;
  if (!selection) {
    return;
  }
  selection.removeAllRanges();
  selection.addRange(range);
};
const rectOf = function (element) {
  const rect = element.getBoundingClientRect();
  return {
    x: rect.left,
    y: rect.top,
    width: rect.width,
    height: rect.height,
  };
};
const scrollIfNeeded = function (element, shouldScroll) {
  if (!shouldScroll) {
    return;
  }
  const rect = element.getBoundingClientRect();
  const owner = element.ownerDocument;
  const view = owner && owner.defaultView ? owner.defaultView : window;
  const offscreen =
    rect.top < 0 ||
    rect.left < 0 ||
    rect.bottom > view.innerHeight ||
    rect.right > view.innerWidth;
  const empty = rect.width === 0 || rect.height === 0;
  if (offscreen || empty) {
    element.scrollIntoView({ block: "center", inline: "center" });
  }
};
const singleElement = function (elements, strict) {
  if (!elements || elements.length === 0) {
    throw makeError("missing", "element not found", 0);
  }
  if (elements.length > 1 && strict) {
    throw makeError(
      "strict",
      "strict mode violation: " + elements.length + " elements matched",
      elements.length,
    );
  }
  return elements[0];
};
const requireAttached = function (element) {
  if (!element || !element.isConnected) {
    throw makeError("missing", "element is not attached", 0);
  }
};
const isCheckedElement = function (element) {
  const aria = element.getAttribute ? element.getAttribute("aria-checked") : null;
  if (aria === "true") {
    return true;
  }
  if (aria === "false") {
    return false;
  }
  return element.checked === true;
};
const preparePointer = function (element, operation) {
  requireAttached(element);
  if (!isVisible(element)) {
    throw makeError("hidden", "element is not visible");
  }
  if (operation.requireEnabled && isDisabled(element)) {
    throw makeError("disabled", "element is disabled");
  }
  scrollIfNeeded(element, operation.scroll);
  const rect = element.getBoundingClientRect();
  if (rect.width === 0 || rect.height === 0) {
    throw makeError("zero-box", "element has a zero-sized box");
  }
  const tag = element.localName ? element.localName.toLowerCase() : "";
  const type = element.getAttribute ? element.getAttribute("type") || "" : "";
  return {
    x: rect.left,
    y: rect.top,
    width: rect.width,
    height: rect.height,
    cx: rect.left + rect.width / 2,
    cy: rect.top + rect.height / 2,
    checked: isCheckedElement(element),
    tag: tag,
    type: type,
  };
};
const prepareFill = function (element, mode) {
  requireAttached(element);
  if (!isEditable(element)) {
    throw makeError("not-editable", "element is not editable");
  }
  if (!isVisible(element)) {
    throw makeError("hidden", "element is not visible");
  }
  if (isDisabled(element)) {
    throw makeError("disabled", "element is disabled");
  }
  if (typeof element.focus === "function") {
    element.focus();
  }
  setSelection(element, mode);
  const tag = element.localName ? element.localName.toLowerCase() : "";
  const type = element.getAttribute ? element.getAttribute("type") || "" : "";
  return { tag: tag, type: type, value: elementValue(element) };
};
const selectOptions = function (element, matchers) {
  requireAttached(element);
  if (!isVisible(element)) {
    throw makeError("hidden", "element is not visible");
  }
  if (isDisabled(element)) {
    throw makeError("disabled", "element is disabled");
  }
  const tag = element.localName ? element.localName.toLowerCase() : "";
  if (tag !== "select") {
    throw makeError("not-select", "element is not a select");
  }
  const selectOptionsList = element.options;
  const selectedOptions = [];
  const seen = new Set();
  for (let matcherIndex = 0; matcherIndex < matchers.length; matcherIndex += 1) {
    const matcher = matchers[matcherIndex] || {};
    let found = null;
    for (
      let optionIndex = 0;
      optionIndex < selectOptionsList.length;
      optionIndex += 1
    ) {
      const option = selectOptionsList[optionIndex];
      if (!option) {
        continue;
      }
      if (
        matcher.value !== undefined &&
        option.value === matcher.value
      ) {
        found = option;
        break;
      }
      if (
        matcher.value === undefined &&
        matcher.label !== undefined &&
        normalizeText(option.label) === normalizeText(matcher.label)
      ) {
        found = option;
        break;
      }
      if (
        matcher.value === undefined &&
        matcher.label === undefined &&
        matcher.index !== undefined &&
        optionIndex === matcher.index
      ) {
        found = option;
        break;
      }
    }
    if (found && !seen.has(found)) {
      seen.add(found);
      selectedOptions.push(found);
    }
  }
  if (selectedOptions.length === 0 && matchers.length > 0) {
    throw makeError("option", "no matching option found");
  }
  if (!element.multiple) {
    for (let index = 0; index < selectOptionsList.length; index += 1) {
      selectOptionsList[index].selected = false;
    }
  }
  const values = [];
  for (let index = 0; index < selectedOptions.length; index += 1) {
    selectedOptions[index].selected = true;
    values.push(selectedOptions[index].value);
  }
  element.dispatchEvent(new Event("input", { bubbles: true }));
  element.dispatchEvent(new Event("change", { bubbles: true }));
  return values;
};
const resolveFunction = function (source) {
  let fn;
  try {
    fn = (0, eval)("(" + source + ")");
  } catch {
    throw makeError("evaluate", "invalid function source");
  }
  if (typeof fn !== "function") {
    throw makeError("evaluate", "source did not evaluate to a function");
  }
  return fn;
};
const parseArg = function (json) {
  try {
    return JSON.parse(json);
  } catch {
    throw makeError("evaluate", "invalid argument JSON");
  }
};
const callEvaluate = function (element, operation) {
  const fn = resolveFunction(operation.fnSource);
  const result = fn(element, parseArg(operation.argJson));
  if (result && typeof result.then === "function") {
    throw makeError("evaluate", "evaluate returned a Promise");
  }
  return result === undefined ? null : result;
};
const callEvaluateAll = function (elements, operation) {
  const fn = resolveFunction(operation.fnSource);
  const result = fn(elements, parseArg(operation.argJson));
  if (result && typeof result.then === "function") {
    throw makeError("evaluate", "evaluate returned a Promise");
  }
  return result === undefined ? null : result;
};
const inspectElement = function (element) {
  const tag = element.localName ? element.localName.toLowerCase() : "";
  const type = element.getAttribute ? element.getAttribute("type") || "" : "";
  const rect = element.getBoundingClientRect();
  const box =
    rect.width > 0 || rect.height > 0
      ? {
          x: rect.left,
          y: rect.top,
          width: rect.width,
          height: rect.height,
        }
      : null;
  return {
    tag: tag,
    type: type,
    visible: isVisible(element),
    enabled: !isDisabled(element),
    checked: isCheckedElement(element),
    value: typeof element.value === "string" ? element.value : null,
    textContent:
      typeof element.textContent === "string" ? element.textContent : "",
    innerText:
      typeof element.innerText === "string" ? element.innerText : "",
    innerHTML:
      typeof element.innerHTML === "string" ? element.innerHTML : "",
    box: box,
  };
};
const queryCss = function (selector, scopes) {
  const seen = new Set();
  const result = [];
  for (let index = 0; index < scopes.length; index += 1) {
    const matches = queryAllInScope(scopes[index], selector);
    for (let matchIndex = 0; matchIndex < matches.length; matchIndex += 1) {
      const element = matches[matchIndex];
      if (element && !seen.has(element)) {
        seen.add(element);
        result.push(element);
      }
    }
  }
  return result;
};
const queryAttribute = function (name, spec, scopes) {
  const elements = queryAllElements(scopes);
  return elements.filter(function (element) {
    const value = element.getAttribute ? element.getAttribute(name) : null;
    if (value === null) {
      return false;
    }
    return textMatches(spec, normalizeText(value));
  });
};
const queryText = function (spec, scopes) {
  const elements = queryAllElements(scopes);
  const matched = [];
  const matchedSet = new Set();
  for (let index = 0; index < elements.length; index += 1) {
    const element = elements[index];
    if (textMatches(spec, elementText(element))) {
      matched.push(element);
      matchedSet.add(element);
    }
  }
  const keep = new Set(matchedSet);
  for (let index = 0; index < matched.length; index += 1) {
    let parent = parentAcross(matched[index]);
    while (parent) {
      if (matchedSet.has(parent)) {
        keep.delete(parent);
      }
      parent = parentAcross(parent);
    }
  }
  return matched.filter(function (element) {
    return keep.has(element);
  });
};
const filterMatches = function (element, options) {
  if (
    options.hasText !== undefined &&
    !textMatches(options.hasText, elementText(element))
  ) {
    return false;
  }
  if (
    options.hasNotText !== undefined &&
    textMatches(options.hasNotText, elementText(element))
  ) {
    return false;
  }
  if (
    options.has !== undefined &&
    options.has.length > 0 &&
    resolveSteps(options.has, [element]).length === 0
  ) {
    return false;
  }
  if (
    options.hasNot !== undefined &&
    options.hasNot.length > 0 &&
    resolveSteps(options.hasNot, [element]).length > 0
  ) {
    return false;
  }
  return true;
};
const queryStep = function (step, scopes) {
  if (step.kind === "css") {
    return queryCss(step.selector, scopes);
  }
  if (step.kind === "role") {
    throw makeError("selector", "role steps are resolved by the accessibility engine");
  }
  if (step.kind === "text") {
    return queryText(step.text, scopes);
  }
  if (step.kind === "label") {
    throw makeError("selector", "label steps are resolved by the accessibility engine");
  }
  if (step.kind === "placeholder") {
    return queryAttribute("placeholder", step.text, scopes);
  }
  if (step.kind === "alt") {
    return queryAttribute("alt", step.text, scopes);
  }
  if (step.kind === "title") {
    return queryAttribute("title", step.text, scopes);
  }
  if (step.kind === "testid") {
    return queryAttribute(step.attribute, step.testId, scopes);
  }
  throw makeError("selector", "unknown locator step: " + step.kind);
};
const resolveSteps = function (steps, scopes) {
  let current = null;
  for (let index = 0; index < steps.length; index += 1) {
    const step = steps[index];
    if (!step) {
      continue;
    }
    if (step.kind === "nth") {
      const elements = current === null ? queryAllElements(scopes) : current;
      const position =
        step.index < 0 ? elements.length + step.index : step.index;
      current =
        position >= 0 && position < elements.length
          ? [elements[position]]
          : [];
      continue;
    }
    if (step.kind === "filter") {
      const elements = current === null ? queryAllElements(scopes) : current;
      const options = step.options || {};
      current = elements.filter(function (element) {
        return filterMatches(element, options);
      });
      continue;
    }
    const searchScopes = current === null ? scopes : current;
    current = queryStep(step, searchScopes);
  }
  return current === null ? queryAllElements(scopes) : current;
};
const run = function (steps, operation) {
  if (operation.kind === "count") {
    return resolveSteps(steps, [document]).length;
  }
  if (operation.kind === "allTextContents") {
    return resolveSteps(steps, [document]).map(function (element) {
      return element.textContent === null || element.textContent === undefined
        ? ""
        : String(element.textContent);
    });
  }
  if (operation.kind === "allInnerTexts") {
    return resolveSteps(steps, [document]).map(function (element) {
      return typeof element.innerText === "string" ? element.innerText : "";
    });
  }
  if (operation.kind === "inspect") {
    const element = singleElement(
      resolveSteps(steps, [document]),
      operation.strict,
    );
    return inspectElement(element);
  }
  if (operation.kind === "getAttribute") {
    const element = singleElement(
      resolveSteps(steps, [document]),
      operation.strict,
    );
    return element.getAttribute(operation.name);
  }
  if (operation.kind === "preparePointer") {
    const element = singleElement(
      resolveSteps(steps, [document]),
      operation.strict,
    );
    return preparePointer(element, operation);
  }
  if (operation.kind === "prepareFill") {
    const element = singleElement(
      resolveSteps(steps, [document]),
      operation.strict,
    );
    return prepareFill(element, operation.mode);
  }
  if (operation.kind === "dispatchChange") {
    const element = singleElement(
      resolveSteps(steps, [document]),
      operation.strict,
    );
    element.dispatchEvent(new Event("change", { bubbles: true }));
    return true;
  }
  if (operation.kind === "selectOption") {
    const element = singleElement(
      resolveSteps(steps, [document]),
      operation.strict,
    );
    return selectOptions(element, operation.values);
  }
  if (operation.kind === "focus") {
    const element = singleElement(
      resolveSteps(steps, [document]),
      operation.strict,
    );
    if (typeof element.focus === "function") {
      element.focus();
    }
    return true;
  }
  if (operation.kind === "scrollIntoView") {
    const element = singleElement(
      resolveSteps(steps, [document]),
      operation.strict,
    );
    element.scrollIntoView({ block: "center", inline: "center" });
    return true;
  }
  if (operation.kind === "evaluate") {
    const element = singleElement(
      resolveSteps(steps, [document]),
      operation.strict,
    );
    return callEvaluate(element, operation);
  }
  if (operation.kind === "evaluateAll") {
    return callEvaluateAll(resolveSteps(steps, [document]), operation);
  }
  throw makeError("operation", "unknown operation: " + operation.kind);
};
try {
  const value = run(steps, operation);
  return JSON.stringify({ ok: true, value: value === undefined ? null : value });
} catch (error) {
  const kind =
    error && error.tinyBrowserKind ? error.tinyBrowserKind : "error";
  const message =
    error && error.message ? String(error.message) : String(error);
  const payload = { ok: false, kind: kind, message: message };
  if (error && typeof error.tinyBrowserCount === "number") {
    payload.count = error.tinyBrowserCount;
  }
  return JSON.stringify(payload);
}
`;

export function compileLocatorScript(
  steps: readonly LocatorStep[],
  operation: LocatorOperation,
): string {
  const stepsJson = JSON.stringify(steps);
  const operationJson = JSON.stringify(operation);
  return `(() => {
const steps = ${stepsJson};
const operation = ${operationJson};
${HELPER_SOURCE}
})()`;
}
