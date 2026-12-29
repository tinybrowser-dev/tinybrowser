import type { NodeHandle, UploadFile } from "@tinybrowser/wasm";
import type { BrowserTabPromise } from "@tinybrowser/wasm/promise";
import * as Data from "effect/Data";

import { collectScrollMetrics, resolveSnapshotRef } from "./snapshot.js";
import type { StoredSnapshot } from "./store.js";

// https://w3c.github.io/webdriver/#keyboard-actions
const KEY_CODEPOINTS: Readonly<Record<string, string>> = {
  Backspace: "\uE003",
  Tab: "\uE004",
  Clear: "\uE005",
  Enter: "\uE006",
  Return: "\uE006",
  Shift: "\uE008",
  Control: "\uE009",
  Alt: "\uE00A",
  Pause: "\uE00B",
  Escape: "\uE00C",
  Space: "\uE00D",
  PageUp: "\uE00E",
  PageDown: "\uE00F",
  End: "\uE010",
  Home: "\uE011",
  ArrowLeft: "\uE012",
  ArrowUp: "\uE013",
  ArrowRight: "\uE014",
  ArrowDown: "\uE015",
  Insert: "\uE016",
  Delete: "\uE017",
  Meta: "\uE03D",
};

// https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-dispatchKeyEvent
const MODIFIER_BITS: Readonly<Record<string, number>> = {
  Alt: 1,
  Control: 2,
  Meta: 4,
  Shift: 8,
};

const BUTTON_CODES: Readonly<Record<string, number>> = {
  left: 0,
  middle: 1,
  right: 2,
};

const DEFAULT_SCROLL_NOTCHES = 3;
const SCROLL_NOTCH_PX = 120;
const DEFAULT_WAIT_TIMEOUT_MS = 3000;
const SETTLE_TIMEOUT_MS = 3000;
const SETTLE_IDLE_STEPS = 2;

class ActionError extends Data.TaggedError("ActionError")<{
  readonly code: string;
}> {
  constructor(code: string, message: string) {
    super({ code });
    this.message = message;
  }
}

interface ClickAction {
  readonly op: "click";
  readonly ref?: string;
  readonly selector?: string;
  readonly x?: number;
  readonly y?: number;
  readonly button?: "left" | "middle" | "right";
  readonly doubleClick?: boolean;
  readonly modifiers?: readonly string[];
}

interface FillAction {
  readonly op: "fill";
  readonly ref?: string;
  readonly selector?: string;
  readonly value: string;
}

interface SelectAction {
  readonly op: "select";
  readonly ref?: string;
  readonly selector?: string;
  readonly value?: string;
  readonly label?: string;
  readonly index?: number;
}

interface ToggleAction {
  readonly op: "check" | "uncheck";
  readonly ref?: string;
  readonly selector?: string;
}

interface PressAction {
  readonly op: "press";
  readonly key: string;
  readonly ref?: string;
  readonly selector?: string;
  readonly modifiers?: readonly string[];
}

interface HoverAction {
  readonly op: "hover";
  readonly ref?: string;
  readonly selector?: string;
  readonly x?: number;
  readonly y?: number;
}

interface ScrollAction {
  readonly op: "scroll";
  readonly direction?: "up" | "down" | "left" | "right";
  readonly amount?: number;
  readonly ref?: string;
  readonly selector?: string;
}

interface UploadFileInput {
  readonly name: string;
  readonly mimeType: string;
  readonly base64: string;
}

interface UploadAction {
  readonly op: "upload";
  readonly ref?: string;
  readonly selector?: string;
  readonly files: readonly UploadFileInput[];
}

interface WaitForAction {
  readonly op: "waitFor";
  readonly text?: string;
  readonly selector?: string;
  readonly timeoutMs?: number;
}

export type Action =
  | ClickAction
  | FillAction
  | SelectAction
  | ToggleAction
  | PressAction
  | HoverAction
  | ScrollAction
  | UploadAction
  | WaitForAction;

export interface RunActionsOptions {
  readonly snapshotId?: string;
  readonly storedSnapshot?: StoredSnapshot;
}

export interface ActionRunResult {
  ok: boolean;
  changed: boolean;
  navigated: boolean;
  url: string;
  title: string;
  executed: number;
  haltedAt?: number;
  error?: string;
  code?: string;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function readString(
  record: Record<string, unknown>,
  key: string,
): string | undefined {
  const value = record[key];
  if (value === undefined) return undefined;
  if (typeof value !== "string") {
    throw new ActionError("invalid_action", `${key} must be a string`);
  }
  return value;
}

function requireString(
  record: Record<string, unknown>,
  key: string,
): string {
  const value = readString(record, key);
  if (value === undefined) {
    throw new ActionError("invalid_action", `${key} is required`);
  }
  return value;
}

function readNumber(
  record: Record<string, unknown>,
  key: string,
): number | undefined {
  const value = record[key];
  if (value === undefined) return undefined;
  if (typeof value !== "number" || !Number.isFinite(value)) {
    throw new ActionError("invalid_action", `${key} must be a finite number`);
  }
  return value;
}

function readBoolean(
  record: Record<string, unknown>,
  key: string,
): boolean | undefined {
  const value = record[key];
  if (value === undefined) return undefined;
  if (typeof value !== "boolean") {
    throw new ActionError("invalid_action", `${key} must be a boolean`);
  }
  return value;
}

function readStringArray(
  record: Record<string, unknown>,
  key: string,
): readonly string[] | undefined {
  const value = record[key];
  if (value === undefined) return undefined;
  if (!Array.isArray(value)) {
    throw new ActionError("invalid_action", `${key} must be an array`);
  }
  return value.map((entry) => {
    if (typeof entry !== "string") {
      throw new ActionError("invalid_action", `${key} must contain strings`);
    }
    return entry;
  });
}

function readFiles(
  record: Record<string, unknown>,
  key: string,
): readonly UploadFileInput[] {
  const value = record[key];
  if (!Array.isArray(value) || value.length === 0) {
    throw new ActionError(
      "invalid_action",
      `${key} must be a non-empty array of files`,
    );
  }
  return value.map((entry) => {
    if (!isRecord(entry)) {
      throw new ActionError("invalid_action", `${key} entries must be objects`);
    }
    return {
      name: requireString(entry, "name"),
      mimeType: requireString(entry, "mimeType"),
      base64: requireString(entry, "base64"),
    };
  });
}

function parseAction(value: unknown): Action {
  if (!isRecord(value)) {
    throw new ActionError("invalid_action", "action must be an object");
  }
  const op = requireString(value, "op");
  const ref = readString(value, "ref");
  const selector = readString(value, "selector");
  switch (op) {
    case "click": {
      const button = readString(value, "button");
      if (
        button !== undefined &&
        button !== "left" &&
        button !== "middle" &&
        button !== "right"
      ) {
        throw new ActionError(
          "invalid_action",
          'button must be "left", "middle", or "right"',
        );
      }
      const x = readNumber(value, "x");
      const y = readNumber(value, "y");
      const doubleClick = readBoolean(value, "doubleClick");
      const modifiers = readStringArray(value, "modifiers");
      return {
        op,
        ...(ref === undefined ? {} : { ref }),
        ...(selector === undefined ? {} : { selector }),
        ...(x === undefined ? {} : { x }),
        ...(y === undefined ? {} : { y }),
        ...(button === undefined ? {} : { button }),
        ...(doubleClick === undefined ? {} : { doubleClick }),
        ...(modifiers === undefined ? {} : { modifiers }),
      };
    }
    case "fill":
      return {
        op,
        ...(ref === undefined ? {} : { ref }),
        ...(selector === undefined ? {} : { selector }),
        value: requireString(value, "value"),
      };
    case "select": {
      const optionValue = readString(value, "value");
      const label = readString(value, "label");
      const index = readNumber(value, "index");
      if (
        optionValue === undefined &&
        label === undefined &&
        index === undefined
      ) {
        throw new ActionError(
          "invalid_action",
          "select needs value, label, or index",
        );
      }
      return {
        op,
        ...(ref === undefined ? {} : { ref }),
        ...(selector === undefined ? {} : { selector }),
        ...(optionValue === undefined ? {} : { value: optionValue }),
        ...(label === undefined ? {} : { label }),
        ...(index === undefined ? {} : { index }),
      };
    }
    case "check":
    case "uncheck":
      return {
        op,
        ...(ref === undefined ? {} : { ref }),
        ...(selector === undefined ? {} : { selector }),
      };
    case "press": {
      const modifiers = readStringArray(value, "modifiers");
      return {
        op,
        key: requireString(value, "key"),
        ...(ref === undefined ? {} : { ref }),
        ...(selector === undefined ? {} : { selector }),
        ...(modifiers === undefined ? {} : { modifiers }),
      };
    }
    case "hover": {
      const x = readNumber(value, "x");
      const y = readNumber(value, "y");
      return {
        op,
        ...(ref === undefined ? {} : { ref }),
        ...(selector === undefined ? {} : { selector }),
        ...(x === undefined ? {} : { x }),
        ...(y === undefined ? {} : { y }),
      };
    }
    case "scroll": {
      const direction = readString(value, "direction");
      if (
        direction !== undefined &&
        direction !== "up" &&
        direction !== "down" &&
        direction !== "left" &&
        direction !== "right"
      ) {
        throw new ActionError(
          "invalid_action",
          'direction must be "up", "down", "left", or "right"',
        );
      }
      const amount = readNumber(value, "amount");
      return {
        op,
        ...(direction === undefined ? {} : { direction }),
        ...(amount === undefined ? {} : { amount }),
        ...(ref === undefined ? {} : { ref }),
        ...(selector === undefined ? {} : { selector }),
      };
    }
    case "upload":
      return {
        op,
        ...(ref === undefined ? {} : { ref }),
        ...(selector === undefined ? {} : { selector }),
        files: readFiles(value, "files"),
      };
    case "waitFor": {
      const text = readString(value, "text");
      if (text === undefined && selector === undefined) {
        throw new ActionError(
          "invalid_action",
          "waitFor needs text or selector",
        );
      }
      const timeoutMs = readNumber(value, "timeoutMs");
      return {
        op,
        ...(text === undefined ? {} : { text }),
        ...(selector === undefined ? {} : { selector }),
        ...(timeoutMs === undefined ? {} : { timeoutMs }),
      };
    }
    default:
      throw new ActionError("invalid_action", `unsupported action op: ${op}`);
  }
}

export function parseActions(input: readonly unknown[]): Action[] {
  return input.map((value, index) => {
    try {
      return parseAction(value);
    } catch (error) {
      if (error instanceof ActionError) {
        throw new ActionError(
          error.code,
          `action ${index}: ${error.message}`,
        );
      }
      throw error;
    }
  });
}

function modifierMask(
  modifiers: readonly string[] | undefined,
): number {
  let mask = 0;
  for (const name of modifiers ?? []) {
    const bit = MODIFIER_BITS[name];
    if (bit === undefined) {
      throw new ActionError(
        "invalid_action",
        `unknown modifier ${JSON.stringify(name)}`,
      );
    }
    mask |= bit;
  }
  return mask;
}

function buttonCode(
  button: "left" | "middle" | "right" | undefined,
): number {
  return BUTTON_CODES[button ?? "left"] as number;
}

function mapKey(key: string): string {
  const codepoint = KEY_CODEPOINTS[key];
  if (codepoint !== undefined) return codepoint;
  if (Array.from(key).length === 1) return key;
  throw new ActionError(
    "invalid_action",
    `unknown key ${JSON.stringify(key)}`,
  );
}

function usesRef(action: Action): boolean {
  return "ref" in action && action.ref !== undefined;
}

function staleSnapshot(message: string): ActionError {
  return new ActionError(
    "stale_snapshot",
    `${message} Call browse.snapshot to get fresh refs.`,
  );
}

async function resolveTarget(
  tab: BrowserTabPromise,
  action: {
    readonly ref?: string;
    readonly selector?: string;
  },
  storedSnapshot: StoredSnapshot | undefined,
): Promise<NodeHandle> {
  if (action.ref !== undefined) {
    if (storedSnapshot === undefined) {
      throw staleSnapshot("No snapshot state exists for this tab.");
    }
    const currentUrl = await tab.url();
    if (storedSnapshot.url !== currentUrl) {
      throw staleSnapshot(
        `Snapshot URL ${storedSnapshot.url} does not match ${currentUrl}.`,
      );
    }
    const entry = storedSnapshot.refs.find(
      (candidate) => candidate.ref === action.ref,
    );
    if (entry === undefined) {
      throw new ActionError(
        "stale_ref",
        `ref ${action.ref} is not in the stored snapshot. Call browse.snapshot to get fresh refs.`,
      );
    }
    const tree = await tab.getFullAXTree({
      includeIgnored: false,
      includeText: true,
      maxNodes: 2000,
      includeFrames: true,
    });
    const handle = resolveSnapshotRef(tree, entry);
    if (handle === undefined) {
      throw new ActionError(
        "stale_ref",
        `ref ${action.ref} no longer matches a live node. Call browse.snapshot to get fresh refs.`,
      );
    }
    return handle;
  }
  if (action.selector !== undefined) {
    const handle = await tab.querySelector(action.selector);
    if (handle === null) {
      throw new ActionError(
        "missing_target",
        `selector ${JSON.stringify(action.selector)} matched no element`,
      );
    }
    return handle;
  }
  throw new ActionError("invalid_action", "action needs ref or selector");
}

async function boxCenter(
  tab: BrowserTabPromise,
  handle: NodeHandle,
): Promise<{ x: number; y: number }> {
  await tab.scrollIntoView(handle);
  const box = await tab.nodeBox(handle);
  if (box === null) {
    throw new ActionError(
      "missing_target",
      "element has no layout box to point at",
    );
  }
  return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
}

async function pointFor(
  tab: BrowserTabPromise,
  action: {
    readonly ref?: string;
    readonly selector?: string;
    readonly x?: number;
    readonly y?: number;
  },
  storedSnapshot: StoredSnapshot | undefined,
): Promise<{ x: number; y: number }> {
  if (action.ref !== undefined || action.selector !== undefined) {
    return boxCenter(tab, await resolveTarget(tab, action, storedSnapshot));
  }
  if (action.x === undefined || action.y === undefined) {
    throw new ActionError(
      "invalid_action",
      "action needs ref, selector, or both x and y",
    );
  }
  return { x: action.x, y: action.y };
}

async function pointerClick(
  tab: BrowserTabPromise,
  point: { x: number; y: number },
  button: number,
  doubleClick: boolean,
  modifiers: number,
): Promise<void> {
  await tab.dispatchInput({
    tag: "pointer-move",
    val: { x: point.x, y: point.y, button, modifiers },
  });
  if (doubleClick) {
    await tab.dispatchInput({
      tag: "double-click",
      val: { x: point.x, y: point.y, button, modifiers },
    });
    return;
  }
  await tab.dispatchInput({
    tag: "pointer-down",
    val: { x: point.x, y: point.y, button, modifiers },
  });
  await tab.dispatchInput({
    tag: "pointer-up",
    val: { x: point.x, y: point.y, button, modifiers },
  });
}

async function settle(tab: BrowserTabPromise): Promise<void> {
  await tab.waitForIdle({
    waitUntil: "quiet",
    timeoutMs: SETTLE_TIMEOUT_MS,
    maxIdleSteps: SETTLE_IDLE_STEPS,
  });
}

function fillScript(value: string): string {
  return `(function (value) {
  const element = document.activeElement;
  if (!element) throw new Error("no focused element");
  if (typeof element.value === "string") {
    element.value = value;
  } else if (element.isContentEditable) {
    element.textContent = value;
  } else {
    throw new Error("element cannot be filled");
  }
  element.dispatchEvent(new Event("input", { bubbles: true }));
  element.dispatchEvent(new Event("change", { bubbles: true }));
})(${JSON.stringify(value)})`;
}

function selectScript(
  value: string | undefined,
  label: string | undefined,
  index: number | undefined,
): string {
  const matcher = JSON.stringify({
    ...(value === undefined ? {} : { value }),
    ...(label === undefined ? {} : { label }),
    ...(index === undefined ? {} : { index }),
  });
  return `(function (matcher) {
  const element = document.activeElement;
  if (!element || element.localName !== "select") {
    throw new Error("element is not a select");
  }
  const options = element.options;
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
  if (found === null) throw new Error("no matching option found");
  if (!element.multiple) {
    for (let optionIndex = 0; optionIndex < options.length; optionIndex += 1) {
      options[optionIndex].selected = false;
    }
  }
  found.selected = true;
  element.dispatchEvent(new Event("input", { bubbles: true }));
  element.dispatchEvent(new Event("change", { bubbles: true }));
  return found.value;
})(${matcher})`;
}

function decodeBase64(base64: string): Uint8Array {
  const binary = atob(base64);
  const bytes = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index += 1) {
    bytes[index] = binary.charCodeAt(index);
  }
  return bytes;
}

function uploadFiles(files: readonly UploadFileInput[]): UploadFile[] {
  const lastModified = BigInt(Date.now());
  return files.map((file) => ({
    name: file.name,
    data: decodeBase64(file.base64),
    mimeType: file.mimeType,
    lastModified,
  }));
}

async function setUpload(
  tab: BrowserTabPromise,
  action: UploadAction,
  storedSnapshot: StoredSnapshot | undefined,
): Promise<void> {
  const files = uploadFiles(action.files);
  if (action.selector !== undefined) {
    await tab.setFileInputFiles(action.selector, files, false);
    return;
  }
  const handle = await resolveTarget(tab, action, storedSnapshot);
  await tab.focusNode(handle);
  const token = crypto.randomUUID();
  const attribute = `data-tb-upload-${token}`;
  await tab.evaluate(
    `(function () {
  const element = document.activeElement;
  if (!element) throw new Error("no focused element");
  element.setAttribute(${JSON.stringify(attribute)}, "");
})()`,
    { frame: handle.frame, timeoutMs: 1_000 },
  );
  try {
    await tab.setFileInputFiles(`[${attribute}]`, files, false);
  } finally {
    await tab.evaluate(
      `(function () {
  const element = document.querySelector(${JSON.stringify(`[${attribute}]`)});
  if (element) element.removeAttribute(${JSON.stringify(attribute)});
})()`,
      { frame: handle.frame, timeoutMs: 1_000 },
    );
  }
}

async function waitFor(
  tab: BrowserTabPromise,
  action: WaitForAction,
): Promise<void> {
  const timeoutMs = action.timeoutMs ?? DEFAULT_WAIT_TIMEOUT_MS;
  if (!Number.isFinite(timeoutMs) || timeoutMs < 1) {
    throw new ActionError(
      "invalid_action",
      "timeoutMs must be a positive number",
    );
  }
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    if (
      action.text !== undefined &&
      (await tab.text()).toLowerCase().includes(action.text.toLowerCase())
    ) {
      return;
    }
    if (
      action.selector !== undefined &&
      (await tab.querySelector(action.selector)) !== null
    ) {
      return;
    }
    const remaining = deadline - Date.now();
    if (remaining <= 0) {
      throw new ActionError(
        "timeout",
        `waitFor timed out after ${timeoutMs}ms`,
      );
    }
    const step = await tab.step();
    const wait =
      step.delayMs === null
        ? Math.min(50, remaining)
        : Math.min(Number(step.delayMs), remaining, 250);
    await tab.waitForWake(Math.max(1, wait));
  }
}

async function executeAction(
  tab: BrowserTabPromise,
  action: Action,
  storedSnapshot: StoredSnapshot | undefined,
): Promise<void> {
  switch (action.op) {
    case "click": {
      const point = await pointFor(tab, action, storedSnapshot);
      await pointerClick(
        tab,
        point,
        buttonCode(action.button),
        action.doubleClick === true,
        modifierMask(action.modifiers),
      );
      await settle(tab);
      return;
    }
    case "fill": {
      const handle = await resolveTarget(tab, action, storedSnapshot);
      await tab.scrollIntoView(handle);
      await tab.focusNode(handle);
      await tab.evaluate(fillScript(action.value), {
        frame: handle.frame,
        timeoutMs: 2_000,
      });
      await settle(tab);
      return;
    }
    case "select": {
      const handle = await resolveTarget(tab, action, storedSnapshot);
      await tab.scrollIntoView(handle);
      await tab.focusNode(handle);
      await tab.evaluate(
        selectScript(action.value, action.label, action.index),
        {
          frame: handle.frame,
          timeoutMs: 2_000,
        },
      );
      await settle(tab);
      return;
    }
    case "check":
    case "uncheck": {
      const handle = await resolveTarget(tab, action, storedSnapshot);
      const checked = (await tab.nodeState(handle)).checked === true;
      const desired = action.op === "check";
      if (checked === desired) return;
      const point = await boxCenter(tab, handle);
      await pointerClick(tab, point, 0, false, 0);
      await settle(tab);
      return;
    }
    case "press": {
      if (action.ref !== undefined || action.selector !== undefined) {
        const handle = await resolveTarget(tab, action, storedSnapshot);
        await tab.focusNode(handle);
      }
      const key = mapKey(action.key);
      const modifiers = modifierMask(action.modifiers);
      await tab.dispatchInput({ tag: "key-down", val: { key, modifiers } });
      await tab.dispatchInput({ tag: "key-up", val: { key, modifiers } });
      await settle(tab);
      return;
    }
    case "hover": {
      const point = await pointFor(tab, action, storedSnapshot);
      await tab.dispatchInput({
        tag: "pointer-move",
        val: { x: point.x, y: point.y, button: 0 },
      });
      await settle(tab);
      return;
    }
    case "scroll": {
      if (action.ref !== undefined || action.selector !== undefined) {
        const handle = await resolveTarget(tab, action, storedSnapshot);
        await tab.scrollIntoView(handle);
        await settle(tab);
        return;
      }
      const direction = action.direction ?? "down";
      const amount = action.amount ?? DEFAULT_SCROLL_NOTCHES;
      if (!Number.isFinite(amount) || amount <= 0) {
        throw new ActionError(
          "invalid_action",
          "amount must be a positive number",
        );
      }
      const delta = amount * SCROLL_NOTCH_PX;
      const metrics = await collectScrollMetrics(tab);
      const x = metrics.viewportWidth / 2;
      const y = metrics.viewportHeight / 2;
      const deltaX =
        direction === "left" ? -delta : direction === "right" ? delta : 0;
      const deltaY =
        direction === "up" ? -delta : direction === "down" ? delta : 0;
      await tab.dispatchInput({
        tag: "wheel",
        val: { x, y, deltaX, deltaY },
      });
      await settle(tab);
      return;
    }
    case "upload":
      await setUpload(tab, action, storedSnapshot);
      await settle(tab);
      return;
    case "waitFor":
      await waitFor(tab, action);
      return;
    default: {
      const exhaustive: never = action;
      return exhaustive;
    }
  }
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export async function runActions(
  tab: BrowserTabPromise,
  actions: readonly Action[],
  options: RunActionsOptions = {},
): Promise<ActionRunResult> {
  const startUrl = await tab.url();
  const needsRef = actions.some(usesRef);
  if (needsRef) {
    const problem =
      options.storedSnapshot === undefined
        ? staleSnapshot("No snapshot state exists for this tab.")
        : options.snapshotId !== undefined &&
            options.storedSnapshot.snapshotId !== options.snapshotId
          ? staleSnapshot(
              `Snapshot ${options.snapshotId} is not the latest snapshot ${options.storedSnapshot.snapshotId}.`,
            )
          : options.storedSnapshot.url !== startUrl
            ? staleSnapshot(
                `Snapshot URL ${options.storedSnapshot.url} does not match ${startUrl}.`,
              )
            : undefined;
    if (problem !== undefined) {
      return {
        ok: false,
        changed: false,
        navigated: false,
        url: await tab.url(),
        title: await tab.title(),
        executed: 0,
        haltedAt: 0,
        error: problem.message,
        code: problem.code,
      };
    }
  }

  let executed = 0;
  for (const [index, action] of actions.entries()) {
    try {
      await executeAction(tab, action, options.storedSnapshot);
      executed += 1;
    } catch (error) {
      const currentUrl = await tab.url();
      return {
        ok: false,
        changed: executed > 0,
        navigated: currentUrl !== startUrl,
        url: currentUrl,
        title: await tab.title(),
        executed,
        haltedAt: index,
        error: errorMessage(error),
        code: error instanceof ActionError ? error.code : "action_failed",
      };
    }
  }

  const endUrl = await tab.url();
  return {
    ok: true,
    changed: executed > 0,
    navigated: endUrl !== startUrl,
    url: endUrl,
    title: await tab.title(),
    executed,
  };
}
