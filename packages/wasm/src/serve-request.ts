// https://www.rfc-editor.org/rfc/rfc9110#section-7.2
// https://www.rfc-editor.org/rfc/rfc9110#section-7.6
// https://w3c.github.io/webappsec-fetch-metadata/#sec-fetch-site-header

import type * as HttpServerRequest from "effect/http/HttpServerRequest";
import * as Response from "effect/http/HttpServerResponse";
import * as NetAddress from "effect/net/NetAddress";

export interface ServeRejection {
  readonly status: 403;
  readonly message: string;
}

export function formatAuthority(host: string, port: number): string {
  return host.includes(":") ? `[${host}]:${port}` : `${host}:${port}`;
}

export function serverAddress(address: NetAddress.SocketAddress): {
  readonly authority: string;
  readonly port: number;
} {
  if (NetAddress.isUnixPathAddress(address)) {
    throw new RangeError("a Unix socket address cannot be advertised");
  }
  return {
    authority: formatAuthority(
      NetAddress.formatIp(address.address),
      address.port,
    ),
    port: address.port,
  };
}

export function requestPath(url: string): string {
  if (url.startsWith("/")) return withoutQuery(url);
  const scheme = url.indexOf("://");
  if (scheme > 0) {
    const rest = url.slice(scheme + 3);
    const slash = rest.indexOf("/");
    if (slash === -1) return "/";
    return withoutQuery(rest.slice(slash));
  }
  return withoutQuery(url);
}

export function normalizeRoutePath(path: string): string {
  return path.length > 1 && path.endsWith("/") ? path.slice(0, -1) : path;
}

function withoutQuery(target: string): string {
  const query = target.indexOf("?");
  return query === -1 ? target : target.slice(0, query);
}

export function requestAuthority(
  request: HttpServerRequest.HttpServerRequest,
): string | undefined {
  const host = request.headers["host"];
  if (host !== undefined) return host;
  if (request.url.startsWith("/")) return undefined;
  const scheme = request.url.indexOf("://");
  if (scheme <= 0) return undefined;
  const rest = request.url.slice(scheme + 3);
  const end = rest.search(/[/?#]/);
  return end === -1 ? rest : rest.slice(0, end);
}

export function isLoopbackAuthority(authority: string): boolean {
  if (authority.length === 0) return false;
  if (authority.startsWith("[")) {
    const close = authority.indexOf("]");
    if (close === -1) return false;
    const host = authority.slice(1, close);
    const tail = authority.slice(close + 1);
    if (!isOptionalPort(tail)) return false;
    return isLoopbackIpv6(host);
  }
  const colon = authority.indexOf(":");
  const host = colon === -1 ? authority : authority.slice(0, colon);
  const port = colon === -1 ? undefined : authority.slice(colon + 1);
  if (port !== undefined && (port.length === 0 || !isDigits(port))) {
    return false;
  }
  return host.toLowerCase() === "localhost" || isLoopbackIpv4(host);
}

function isOptionalPort(tail: string): boolean {
  if (tail.length === 0) return true;
  if (!tail.startsWith(":")) return false;
  return isDigits(tail.slice(1));
}

function isDigits(value: string): boolean {
  if (value.length === 0) return false;
  for (let index = 0; index < value.length; index += 1) {
    const code = value.charCodeAt(index);
    if (code < 0x30 || code > 0x39) return false;
  }
  return true;
}

function isLoopbackIpv4(host: string): boolean {
  const parts = host.split(".");
  if (parts.length !== 4) return false;
  for (const part of parts) {
    if (!isDigits(part) || part.length > 3 || Number(part) > 255) return false;
  }
  return Number(parts[0]) === 127;
}

function isLoopbackIpv6(host: string): boolean {
  if (!host.includes(":")) return false;
  try {
    return new URL(`http://[${host}]/`).hostname === "[::1]";
  } catch {
    return false;
  }
}

export function protocolRejection(
  request: HttpServerRequest.HttpServerRequest,
): ServeRejection | null {
  const authority = requestAuthority(request);
  if (authority === undefined || !isLoopbackAuthority(authority)) {
    return { status: 403, message: "non-loopback Host header rejected" };
  }
  if (request.headers["origin"] !== undefined) {
    return { status: 403, message: "Origin header rejected" };
  }
  if (hasBrowserFetchMetadata(request)) {
    return { status: 403, message: "Sec-Fetch-* header rejected" };
  }
  return null;
}

function hasBrowserFetchMetadata(
  request: HttpServerRequest.HttpServerRequest,
): boolean {
  const headers = request.headers;
  if (headers["sec-fetch-user"] !== undefined) return true;
  const site = headers["sec-fetch-site"];
  if (site !== undefined && site.trim() !== "none") return true;
  const mode = headers["sec-fetch-mode"];
  if (mode !== undefined && mode.trim() !== "cors" && mode.trim() !== "websocket") {
    return true;
  }
  const dest = headers["sec-fetch-dest"];
  if (dest !== undefined && dest.trim() !== "empty") return true;
  return false;
}

// https://www.rfc-editor.org/rfc/rfc6455#section-4.2.1
export function isWebSocketUpgrade(
  request: HttpServerRequest.HttpServerRequest,
): boolean {
  return (
    headerTokens(request, "upgrade").includes("websocket") &&
    headerTokens(request, "connection").includes("upgrade")
  );
}

function headerTokens(
  request: HttpServerRequest.HttpServerRequest,
  name: string,
): ReadonlyArray<string> {
  const value = request.headers[name];
  if (value === undefined) return [];
  const tokens: Array<string> = [];
  for (const token of value.split(",")) {
    const trimmed = token.trim().toLowerCase();
    if (trimmed.length > 0) tokens.push(trimmed);
  }
  return tokens;
}

export function isJsonContentType(
  request: HttpServerRequest.HttpServerRequest,
): boolean {
  const value = request.headers["content-type"];
  if (value === undefined) return false;
  const media = value.split(";")[0]?.trim();
  return media !== undefined && media.toLowerCase() === "application/json";
}

export function textResponse(
  status: number,
  body: string,
  headers?: Readonly<Record<string, string>>,
): Response.HttpServerResponse {
  return Response.text(body, {
    status,
    contentType: "text/plain; charset=utf-8",
    ...(headers === undefined ? {} : { headers }),
  });
}

export function jsonResponse(
  status: number,
  value: unknown,
  headers?: Readonly<Record<string, string>>,
): Response.HttpServerResponse {
  return Response.jsonUnsafe(value, {
    status,
    ...(headers === undefined ? {} : { headers }),
  });
}

export function methodNotAllowed(allow: string): Response.HttpServerResponse {
  return Response.empty({ status: 405, headers: { allow } });
}
