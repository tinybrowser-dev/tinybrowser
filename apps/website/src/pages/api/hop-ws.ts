import type { APIContext, APIRoute } from "astro"

import { isBlockedHost } from "@/lib/blocked-host"
import { serveRelay, type RelayConnectResult, type RelaySocket } from "@/lib/hop-ws-relay"
import type { RelayRequest } from "@/lib/web-socket-relay"

export const prerender = false

const DEFAULT_TIMEOUT_MS = 10_000

export const GET: APIRoute = (context) => handleUpgrade(context)

export const ALL: APIRoute = () => new Response("method not allowed", { status: 405 })

function handleUpgrade({ request, url }: APIContext): Response {
  if (request.headers.get("origin") !== url.origin) {
    return new Response("forbidden", { status: 403 })
  }
  if ((request.headers.get("upgrade") ?? "").toLowerCase() !== "websocket") {
    return new Response("upgrade required", { status: 426 })
  }

  const pair = new WebSocketPair()
  const client = pair[0]
  const server = pair[1]
  server.accept()
  serveRelay({
    client: server,
    timeoutMs: DEFAULT_TIMEOUT_MS,
    connect: (handshake) => connectUpstream(handshake, url.origin),
  })
  return new Response(null, { status: 101, webSocket: client })
}

async function connectUpstream(
  handshake: RelayRequest,
  siteOrigin: string,
): Promise<RelayConnectResult> {
  const target = URL.parse(handshake.url)
  if (target === null) return { tag: "err", error: "connect" }
  if (target.protocol === "ws:") {
    target.protocol = "http:"
  } else if (target.protocol === "wss:") {
    target.protocol = "https:"
  } else {
    return { tag: "err", error: "connect" }
  }
  if (target.origin === siteOrigin || isBlockedHost(target)) {
    return { tag: "err", error: "connect" }
  }

  const headers = new Headers({ Upgrade: "websocket" })
  headers.set("Origin", handshake.origin)
  if (handshake.cookie !== null) {
    headers.set("Cookie", handshake.cookie)
  }
  if (handshake.protocols.length > 0) {
    headers.set("Sec-WebSocket-Protocol", handshake.protocols.join(", "))
  }

  const signal = AbortSignal.timeout(DEFAULT_TIMEOUT_MS)
  let response: Response
  try {
    response = await fetch(target.href, { headers, signal })
  } catch {
    return { tag: "err", error: signal.aborted ? "timeout" : "connect" }
  }
  const socket: RelaySocket | null = response.webSocket
  if (socket === null) return { tag: "err", error: "connect" }
  socket.accept()
  // https://datatracker.ietf.org/doc/html/rfc6455#section-11.3.4 — Workers does not expose the extensions negotiated by an outbound WebSocket, so the relay reports none.
  return {
    tag: "ok",
    socket,
    protocol: response.headers.get("sec-websocket-protocol") ?? "",
    extensions: "",
  }
}
