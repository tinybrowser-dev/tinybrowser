// https://url.spec.whatwg.org/#concept-url-parser
export function resolveProxyEndpoint(endpoint: string | URL, factory: string): URL {
  const raw = endpoint instanceof URL ? endpoint.href : endpoint;
  if (raw.length === 0) {
    throw new TypeError(`${factory} requires a non-empty endpoint`);
  }
  const absolute = URL.parse(raw);
  if (absolute !== null) return absolute;
  if (
    typeof location !== "undefined" &&
    typeof location.origin === "string" &&
    location.origin !== "null"
  ) {
    return new URL(raw, location.origin + location.pathname);
  }
  throw new TypeError(
    `${factory} requires an absolute endpoint outside a browser: ${raw}`,
  );
}
