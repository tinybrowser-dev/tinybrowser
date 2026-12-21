// https://www.rfc-editor.org/rfc/rfc9110#section-7.2
// https://www.rfc-editor.org/rfc/rfc9110#section-7.6
// https://w3c.github.io/webappsec-fetch-metadata/#sec-fetch-site-header

import * as Effect from "effect/Effect";
import * as Option from "effect/Option";
import type * as Scope from "effect/Scope";
import * as HttpRouter from "effect/http/HttpRouter";
import * as HttpServerRequest from "effect/http/HttpServerRequest";
import * as Response from "effect/http/HttpServerResponse";
import * as NetAddress from "effect/net/NetAddress";

function formatAuthority(host: string, port: number): string {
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

function requestURL(
  request: HttpServerRequest.HttpServerRequest,
): URL | null {
  return Option.getOrNull(HttpServerRequest.toURL(request));
}

export function requestPath(
  request: HttpServerRequest.HttpServerRequest,
): string {
  return requestURL(request)?.pathname ?? request.url;
}

export type GuardRejection = "host" | "origin" | "fetch-metadata";

const GUARD_MESSAGES: Readonly<Record<GuardRejection, string>> = {
  host: "non-loopback Host header rejected",
  origin: "Origin header rejected",
  "fetch-metadata": "Sec-Fetch-* header rejected",
};

export type GuardedHandler = (
  request: HttpServerRequest.HttpServerRequest,
) => Effect.Effect<
  Response.HttpServerResponse,
  never,
  HttpServerRequest.HttpServerRequest | HttpRouter.RouteContext | Scope.Scope
>;

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/devtools_http_handler.cc
export function loopbackRejection(
  target: string,
  headers: Readonly<Record<string, string | undefined>>,
): GuardRejection | null {
  const authority = requestAuthority(target, headers["host"]);
  if (authority === undefined || !isLoopbackAuthority(authority)) {
    return "host";
  }
  if (headers["origin"] !== undefined) return "origin";
  if (hasBrowserFetchMetadata(headers)) return "fetch-metadata";
  return null;
}

// https://w3c.github.io/webdriver/#dfn-send-a-response
export function guardedRoute(
  path: HttpRouter.PathInput,
  handler: GuardedHandler,
): HttpRouter.Route {
  return HttpRouter.route("*", path, (request) => {
    const rejection = loopbackRejection(request.url, request.headers);
    if (rejection !== null) {
      return Effect.succeed(
        textResponse(403, GUARD_MESSAGES[rejection], {
          "cache-control": "no-cache",
        }),
      );
    }
    return handler(request);
  });
}

// https://www.rfc-editor.org/rfc/rfc9110#section-7.2
function requestAuthority(
  target: string,
  host: string | undefined,
): string | undefined {
  if (host !== undefined) return host;
  if (target.startsWith("/")) return undefined;
  try {
    return new URL(target).host;
  } catch {
    return undefined;
  }
}

// https://url.spec.whatwg.org/#host-parsing
function isLoopbackAuthority(authority: string): boolean {
  if (authority.length === 0 || /[/\\?#@]/.test(authority)) return false;
  let hostname: string;
  try {
    hostname = new URL(`http://${authority}/`).hostname;
  } catch {
    return false;
  }
  if (hostname === "localhost" || hostname === "[::1]") return true;
  const octets = hostname.split(".");
  return octets.length === 4 && octets.every((octet) => /^[0-9]+$/.test(octet)) && octets[0] === "127";
}

// https://w3c.github.io/webappsec-fetch-metadata/#sec-fetch-site-header
function hasBrowserFetchMetadata(
  headers: Readonly<Record<string, string | undefined>>,
): boolean {
  if (headers["sec-fetch-user"] !== undefined) return true;
  const site = headers["sec-fetch-site"]?.trim();
  if (site !== undefined && site !== "none") return true;
  const mode = headers["sec-fetch-mode"]?.trim();
  if (mode !== undefined && mode !== "cors" && mode !== "websocket") return true;
  const dest = headers["sec-fetch-dest"]?.trim();
  return dest !== undefined && dest !== "empty";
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
