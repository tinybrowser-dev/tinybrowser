import { describe, expect, it } from "vitest"
import { isBlockedHost } from "../src/lib/blocked-host"

describe("isBlockedHost", () => {
  it.each([
    "http://localhost/",
    "http://localhost./",
    "http://printer.local./",
    "http://metadata.google.internal./",
    "http://127.0.0.1./",
    "http://0x7f000001/",
    "http://[fe80::1]/",
    "http://[fec0::1]/",
    "http://[::ffff:10.0.0.1]/",
    "https://example.com:8443/",
  ])("blocks %s", (target) => {
    expect(isBlockedHost(new URL(target))).toBe(true)
  })

  it.each(["https://example.com/", "https://example.com./", "https://[2606:4700::1111]/"])(
    "allows %s",
    (target) => {
      expect(isBlockedHost(new URL(target))).toBe(false)
    },
  )
})
