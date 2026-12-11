import type {
  NavigationOptions,
  NavigationResult,
  WaitUntil,
} from "@tinybrowser/wasm";

export interface PageSnapshot {
  readonly url: string;
  readonly title: string;
  readonly text: string;
}

function parseWaitUntil(value: string | undefined): WaitUntil | undefined {
  if (value === undefined) return undefined;
  switch (value) {
    case "load":
    case "domcontentloaded":
    case "networkidle":
    case "quiet":
      return value;
    default:
      throw new Error(
        `invalid waitUntil "${value}"; expected load, domcontentloaded, networkidle, or quiet`,
      );
  }
}

export function navigationOptions(
  input: {
    readonly waitUntil?: string | undefined;
    readonly timeoutMs?: number | undefined;
    readonly maxSteps?: number | undefined;
  },
  signal: AbortSignal,
): NavigationOptions {
  const waitUntil = parseWaitUntil(input.waitUntil);
  return {
    ...(waitUntil === undefined ? {} : { waitUntil }),
    ...(input.timeoutMs === undefined ? {} : { timeoutMs: input.timeoutMs }),
    ...(input.maxSteps === undefined ? {} : { maxSteps: input.maxSteps }),
    signal,
  };
}

export interface NavigationResultJson {
  ok: boolean;
  reason: string;
  url: string;
  steps: number;
  idleSteps: number;
  elapsedMs: number;
  error?: string;
}

function navigationResultJson(
  result: NavigationResult,
): NavigationResultJson {
  return {
    ok: result.ok,
    reason: result.reason,
    url: result.url,
    steps: result.steps,
    idleSteps: result.idleSteps,
    elapsedMs: result.elapsedMs,
    ...(result.error === undefined ? {} : { error: result.error }),
  };
}

export interface PageOutput {
  sessionId: string;
  tabId: string;
  ok: boolean;
  reason: string;
  url: string;
  title: string;
  text: string;
  steps: number;
  idleSteps: number;
  elapsedMs: number;
  error?: string;
}

export function pageOutput(
  sessionId: string,
  tabId: string,
  page: PageSnapshot,
  result: NavigationResult,
): PageOutput {
  return {
    sessionId,
    tabId,
    ok: result.ok,
    reason: result.reason,
    url: page.url,
    title: page.title,
    text: page.text,
    steps: result.steps,
    idleSteps: result.idleSteps,
    elapsedMs: result.elapsedMs,
    ...(result.error === undefined ? {} : { error: result.error }),
  };
}

const DEFAULT_EVAL_TIMEOUT_MS = 5000;

export interface EvalTarget {
  evaluate(expression: string, options?: { readonly timeoutMs?: number }): string;
}

export interface BrowseEvalInput {
  readonly waitUntil?: string | undefined;
  readonly evalTimeoutMs?: number | undefined;
  readonly navigationTimeoutMs?: number | undefined;
}

export function evalNavigationOptions(
  input: BrowseEvalInput,
  signal: AbortSignal,
): NavigationOptions {
  return navigationOptions(
    {
      ...(input.waitUntil === undefined ? {} : { waitUntil: input.waitUntil }),
      ...(input.navigationTimeoutMs === undefined
        ? {}
        : { timeoutMs: input.navigationTimeoutMs }),
    },
    signal,
  );
}

export interface EvalPageOutput {
  result?: string;
  navigation?: NavigationResultJson;
}

export function evalPage(
  target: EvalTarget,
  input: BrowseEvalInput & { readonly script: string },
  navigation: NavigationResult | undefined,
): EvalPageOutput {
  const result =
    navigation !== undefined && !navigation.ok
      ? undefined
      : target.evaluate(input.script, {
          timeoutMs: input.evalTimeoutMs ?? DEFAULT_EVAL_TIMEOUT_MS,
        });
  return {
    ...(result === undefined ? {} : { result }),
    ...(navigation === undefined
      ? {}
      : { navigation: navigationResultJson(navigation) }),
  };
}
