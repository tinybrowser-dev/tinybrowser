/**
 * `POST /api/hop`: one raw HTTP exchange for the Wasm fetch core. Browser
 * `fetch` cannot set `Cookie`, read `Set-Cookie`, or return raw 3xx hops, so
 * this Worker endpoint moves the bytes for a single hop while the Rust fetch
 * core inside Wasm owns redirects, cookies, CORS, and `Sec-Fetch-*`.
 *
 * Responses use the binary frame in `@/lib/hop-wire` (metadata JSON header +
 * raw body) so the main thread never allocates a base64 string or a 21 MiB
 * JSON document for a 16 MiB response.
 */
import type { APIContext, APIRoute } from "astro"

import { isBlockedHost } from "@/lib/blocked-host"
import { handleDemoFixture } from "@/lib/demo-fixtures"
import { encodeHopFrame, type HopFrameMetadata, type HopResponseMetadata } from "@/lib/hop-wire"

export const prerender = false

interface HopRequest {
  method: string
  url: string
  headers: Array<[string, string]>
  body: string | null
  timeoutMs: number | null
  maxBodyBytes: number
}

type HopError = "dns" | "connect" | "tls" | "timeout" | "limit" | "queue-full"

type SerializedHop = { metadata: HopResponseMetadata; body: Uint8Array } | { error: HopError }

const ALLOWED_METHODS = new Set(["GET", "HEAD", "POST", "PUT", "DELETE", "PATCH", "OPTIONS"])
const STRIPPED_REQUEST_HEADERS = new Set([
  "host",
  "connection",
  "content-length",
  "transfer-encoding",
  "keep-alive",
  "upgrade",
])
const MAX_WORKER_BODY_BYTES = 4 * 1024 * 1024
const DEFAULT_TIMEOUT_MS = 10_000
const MAX_TIMEOUT_MS = 15_000

export const POST: APIRoute = (context) => handleHop(context)

export const ALL: APIRoute = () => new Response("method not allowed", { status: 405 })

async function handleHop({ request, url: requestUrl }: APIContext): Promise<Response> {
  if (request.headers.get("origin") !== requestUrl.origin) {
    return new Response("forbidden", { status: 403 })
  }
  const contentType = request.headers.get("content-type") ?? ""
  const mediaType = contentType.split(";", 1)[0]?.trim().toLowerCase() ?? ""
  if (mediaType !== "application/json") {
    return new Response("unsupported media type", { status: 415 })
  }

  let hop: HopRequest
  try {
    hop = (await request.json()) as HopRequest
  } catch {
    return new Response("bad hop request", { status: 400 })
  }

  const method = typeof hop.method === "string" ? hop.method.toUpperCase() : ""
  if (!ALLOWED_METHODS.has(method)) {
    return frameHop({ error: "connect" }, new Uint8Array(0))
  }

  const target = URL.parse(hop.url)
  if (!target || (target.protocol !== "http:" && target.protocol !== "https:")) {
    return frameHop({ error: "connect" }, new Uint8Array(0))
  }

  if (target.origin === requestUrl.origin && target.pathname.startsWith("/api/demo/")) {
    const cookie = findHeader(hop.headers, "cookie")
    const name = target.pathname.slice("/api/demo/".length)
    const fixture = handleDemoFixture(name, cookie, target.searchParams)
    const serialized = await serializeResponse(fixture, MAX_WORKER_BODY_BYTES, false)
    if ("error" in serialized) {
      return frameHop({ error: serialized.error }, new Uint8Array(0))
    }
    return frameHop(serialized.metadata, serialized.body)
  }

  if (target.origin === requestUrl.origin || isBlockedHost(target)) {
    return frameHop({ error: "connect" }, new Uint8Array(0))
  }

  const headers = new Headers()
  for (const [name, value] of hop.headers) {
    const lower = name.toLowerCase()
    if (STRIPPED_REQUEST_HEADERS.has(lower) || lower.startsWith("cf-")) continue
    try {
      headers.append(name, value)
    } catch {
      return new Response("bad hop request", { status: 400 })
    }
  }

  const maxEncodedBodyChars = Math.ceil((MAX_WORKER_BODY_BYTES * 4) / 3) + 4
  let body: Uint8Array<ArrayBuffer> | null = null
  if (hop.body !== null && method !== "GET" && method !== "HEAD") {
    if (typeof hop.body !== "string") {
      return new Response("bad hop request", { status: 400 })
    }
    if (hop.body.length > maxEncodedBodyChars) {
      return frameHop({ error: "limit" }, new Uint8Array(0))
    }
    try {
      body = Uint8Array.fromBase64(hop.body)
    } catch {
      return new Response("bad hop request", { status: 400 })
    }
    if (body.byteLength > MAX_WORKER_BODY_BYTES) {
      return frameHop({ error: "limit" }, new Uint8Array(0))
    }
  }
  const limit = Math.min(
    Number.isFinite(hop.maxBodyBytes) && hop.maxBodyBytes > 0
      ? hop.maxBodyBytes
      : MAX_WORKER_BODY_BYTES,
    MAX_WORKER_BODY_BYTES,
  )
  const timeoutMs = Math.min(
    hop.timeoutMs !== null && Number.isFinite(hop.timeoutMs) && hop.timeoutMs > 0
      ? hop.timeoutMs
      : DEFAULT_TIMEOUT_MS,
    MAX_TIMEOUT_MS,
  )

  const signal = AbortSignal.timeout(timeoutMs)
  try {
    const upstream = await fetch(target.href, {
      method,
      headers,
      body,
      redirect: "manual",
      signal,
    })
    const serialized = await serializeResponse(upstream, limit, true)
    if ("error" in serialized) {
      return frameHop({ error: serialized.error }, new Uint8Array(0))
    }
    return hopResponse(encodeHopFrame(serialized.metadata, serialized.body))
  } catch (error: unknown) {
    if (signal.aborted) {
      return frameHop({ error: "timeout" }, new Uint8Array(0))
    }
    return frameHop({ error: classifyError(error) }, new Uint8Array(0))
  }
}

function frameHop(metadata: HopFrameMetadata, body: Uint8Array): Response {
  return hopResponse(encodeHopFrame(metadata, body))
}

function hopResponse(framed: Uint8Array<ArrayBuffer>): Response {
  return new Response(framed, {
    status: 200,
    headers: {
      "content-type": "application/octet-stream",
      "content-length": String(framed.byteLength),
      "cache-control": "no-store",
    },
  })
}

async function serializeResponse(
  upstream: Response,
  limit: number,
  stripEncoding: boolean,
): Promise<SerializedHop> {
  const bytes = await readBounded(upstream.body, limit)
  if (bytes === null) {
    return { error: "limit" }
  }

  const headers: Array<[string, string]> = []
  for (const [name, value] of upstream.headers.entries()) {
    const lower = name.toLowerCase()
    if (lower === "set-cookie") continue
    if (stripEncoding && (lower === "content-encoding" || lower === "content-length")) continue
    headers.push([name, value])
  }
  const setCookies =
    typeof upstream.headers.getSetCookie === "function" ? upstream.headers.getSetCookie() : []
  for (const cookie of setCookies) {
    headers.push(["set-cookie", cookie])
  }

  return {
    metadata: {
      status: upstream.status,
      http2: true,
      headers,
    },
    body: bytes,
  }
}

async function readBounded(
  stream: ReadableStream<Uint8Array> | null,
  limit: number,
): Promise<Uint8Array | null> {
  if (stream === null) return new Uint8Array(0)
  const reader = stream.getReader()
  const chunks: Array<Uint8Array> = []
  let total = 0
  try {
    for (;;) {
      const { done, value } = await reader.read()
      if (done) break
      if (value === undefined) continue
      total += value.byteLength
      if (total > limit) {
        await reader.cancel()
        return null
      }
      chunks.push(value)
    }
  } finally {
    reader.releaseLock()
  }
  const out = new Uint8Array(total)
  let offset = 0
  for (const chunk of chunks) {
    out.set(chunk, offset)
    offset += chunk.byteLength
  }
  return out
}

function findHeader(headers: Array<[string, string]>, target: string): string | null {
  const values: Array<string> = []
  for (const [name, value] of headers) {
    if (name.toLowerCase() === target) values.push(value)
  }
  return values.length > 0 ? values.join("; ") : null
}

function classifyError(error: unknown): "dns" | "tls" | "connect" {
  const text = String(error instanceof Error ? error.message : error).toLowerCase()
  if (text.includes("dns") || text.includes("resolve") || text.includes("not found")) return "dns"
  if (text.includes("tls") || text.includes("ssl") || text.includes("certificate")) return "tls"
  return "connect"
}
