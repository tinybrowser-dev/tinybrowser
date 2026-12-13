// https://www.rfc-editor.org/rfc/rfc9110#section-7.2
// https://www.rfc-editor.org/rfc/rfc9110#section-7.6
// https://w3c.github.io/webappsec-fetch-metadata/#sec-fetch-site-header

import * as Option from "effect/Option";
import * as HttpServerRequest from "effect/http/HttpServerRequest";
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

export function requestURL(
  request: HttpServerRequest.HttpServerRequest,
): URL | null {
  return Option.getOrNull(HttpServerRequest.toURL(request));
}

export function requestPath(
  request: HttpServerRequest.HttpServerRequest,
): string {
  return requestURL(request)?.pathname ?? request.url;
}

export function requestAuthority(
  request: HttpServerRequest.HttpServerRequest,
): string | undefined {
  const host = request.headers["host"];
  if (host !== undefined) return host;
  if (request.url.startsWith("/")) return undefined;
  return requestURL(request)?.host;
}

export function isLoopbackAuthority(authority: string): boolean {
  if (authority.length === 0) return false;
  let url: URL;
  try {
    url = new URL(`http://${authority}`);
  } catch {
    return false;
  }
  if (
    url.username !== "" ||
    url.password !== "" ||
    url.pathname !== "/" ||
    url.search !== "" ||
    url.hash !== ""
  ) {
    return false;
  }
  return isLoopbackHostname(url.hostname);
}

function isLoopbackHostname(hostname: string): boolean {
  if (hostname === "localhost" || hostname === "[::1]") return true;
  const parts = hostname.split(".");
  if (parts.length !== 4) return false;
  return Number(parts[0]) === 127;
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
    contentType: "application/json; charset=utf-8",
    ...(headers === undefined ? {} : { headers }),
  });
}

export function methodNotAllowed(allow: string): Response.HttpServerResponse {
  return Response.empty({ status: 405, headers: { allow } });
}
