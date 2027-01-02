export function isBlockedHost(target: URL): boolean {
  if (target.port !== "" && target.port !== "80" && target.port !== "443") {
    return true
  }
  // https://url.spec.whatwg.org/#concept-domain — a trailing dot names the same host
  const host = target.hostname.toLowerCase().replace(/\.+$/, "")
  if (
    host === "localhost" ||
    host.endsWith(".localhost") ||
    host.endsWith(".local") ||
    host.endsWith(".internal") ||
    host.endsWith(".home.arpa")
  ) {
    return true
  }

  if (host.startsWith("[")) {
    const inner = host.slice(1, -1)
    if (
      inner === "::1" ||
      inner === "::" ||
      inner.startsWith("fc") ||
      inner.startsWith("fd") ||
      // https://www.rfc-editor.org/rfc/rfc4291#section-2.4 — fe80::/10 is link-local and fec0::/10 is site-local
      /^fe[89a-f]/.test(inner) ||
      inner.startsWith("ff") ||
      inner.startsWith("::ffff:")
    ) {
      return true
    }
    return false
  }

  const ipv4 = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(host)
  if (ipv4) {
    const a = Number(ipv4[1])
    const b = Number(ipv4[2])
    const c = Number(ipv4[3])
    const d = Number(ipv4[4])
    if (a > 255 || b > 255 || c > 255 || d > 255) return true
    if (a === 0 || a === 10 || a === 127 || a >= 224) return true
    if (a === 169 && b === 254) return true
    if (a === 172 && b >= 16 && b <= 31) return true
    if (a === 192 && b === 168) return true
    if (a === 100 && b >= 64 && b <= 127) return true
    if (a === 192 && b === 0 && (c === 0 || c === 2)) return true
    if (a === 198 && (b === 18 || b === 19)) return true
    if (a === 198 && b === 51 && c === 100) return true
    if (a === 203 && b === 0 && c === 113) return true
  }

  return false
}
