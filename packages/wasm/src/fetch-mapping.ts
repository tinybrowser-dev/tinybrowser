import type { FetchError } from "./types.js";

export const STRIPPED_REQUEST_HEADERS = new Set([
  "host",
  "connection",
  "content-length",
  "transfer-encoding",
  "keep-alive",
  "upgrade",
]);

export const FETCH_ERRORS: ReadonlySet<string> = new Set([
  "dns",
  "connect",
  "tls",
  "timeout",
  "limit",
  "queue-full",
  "cancelled",
]);

export const MAX_TIMER_DELAY_MS = 2_147_483_647;

export function nowMs(): number {
  return typeof performance === "undefined" ? Date.now() : performance.now();
}

export function parseHttpUrl(value: string): URL | null {
  let url: URL;
  try {
    url = new URL(value);
  } catch {
    return null;
  }
  return url.protocol === "http:" || url.protocol === "https:" ? url : null;
}

export function bodyLimit(
  requestLimit: bigint,
  optionLimit: number | undefined,
): number {
  const requestValue =
    requestLimit > BigInt(Number.MAX_SAFE_INTEGER)
      ? Number.POSITIVE_INFINITY
      : Number(requestLimit);
  return optionLimit === undefined
    ? requestValue
    : Math.min(requestValue, optionLimit);
}

export function normalizeMaxBodyBytes(
  value: number | undefined,
  factory: string,
): number | undefined {
  if (value === undefined) return undefined;
  if (!Number.isSafeInteger(value) || value < 0) {
    throw new RangeError(`${factory} maxBodyBytes must be a safe integer >= 0`);
  }
  return value;
}

export function shouldStripHeader(
  name: string,
  extraHeaders: ReadonlySet<string>,
  stripCloudflareHeaders: boolean,
): boolean {
  const lower = name.toLowerCase();
  if (STRIPPED_REQUEST_HEADERS.has(lower)) return true;
  if (stripCloudflareHeaders && lower.startsWith("cf-")) return true;
  return extraHeaders.has(lower);
}

export function errorText(error: unknown): string {
  if (error instanceof Error) {
    const code: unknown = Reflect.get(error, "code");
    const cause = error.cause === undefined ? "" : errorText(error.cause);
    return `${error.name} ${error.message} ${String(code ?? "")} ${cause}`;
  }
  return String(error);
}

export function classifyError(error: unknown): FetchError {
  const text = errorText(error).toLowerCase();
  if (text.includes("abort") && !text.includes("timeout")) {
    return "cancelled";
  }
  if (text.includes("timeout") || text.includes("timed out")) return "timeout";
  if (
    text.includes("dns") ||
    text.includes("enotfound") ||
    text.includes("eai_again") ||
    text.includes("getaddrinfo") ||
    text.includes("name resolution") ||
    text.includes("resolve")
  ) {
    return "dns";
  }
  if (
    text.includes("tls") ||
    text.includes("ssl") ||
    text.includes("certificate") ||
    text.includes("cert_") ||
    text.includes("handshake") ||
    text.includes("self signed") ||
    text.includes("unable to verify")
  ) {
    return "tls";
  }
  return "connect";
}

export function isReplayableRequest(request: {
  readonly body?: Uint8Array | undefined;
  readonly method: string;
}): boolean {
  if (request.body !== undefined) return false;
  const method = request.method.toUpperCase();
  return (
    method === "GET" ||
    method === "HEAD" ||
    method === "OPTIONS" ||
    method === "TRACE"
  );
}

export function isStaleConnectionError(error: unknown): boolean {
  const text = errorText(error).toLowerCase();
  return text.includes("und_err_socket") || text.includes("other side closed");
}

export function isFetchError(value: string): value is FetchError {
  return FETCH_ERRORS.has(value);
}
