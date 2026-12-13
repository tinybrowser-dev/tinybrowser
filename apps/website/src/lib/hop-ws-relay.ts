import {
  closeMirrored,
  decodeRelayRequest,
  encodeRelayReply,
  type RelayError,
  type RelayRequest,
} from "./web-socket-relay"

export interface RelaySocket {
  accept(): void
  send(data: string | ArrayBuffer): void
  close(code?: number, reason?: string): void
  addEventListener(
    type: string,
    listener: EventListenerOrEventListenerObject | null,
    options?: boolean | AddEventListenerOptions,
  ): void
  removeEventListener(
    type: string,
    listener: EventListenerOrEventListenerObject | null,
    options?: boolean | EventListenerOptions,
  ): void
}

export type RelayConnectResult =
  | {
      tag: "ok"
      socket: RelaySocket
      protocol: string
      extensions: string
    }
  | { tag: "err"; error: RelayError }

export interface ServeRelayOptions {
  client: RelaySocket
  timeoutMs: number
  connect: (request: RelayRequest) => Promise<RelayConnectResult>
}

type Phase = "waiting" | "connecting" | "open" | "closed"

function messageData(event: Event): string | ArrayBuffer {
  return (event as MessageEvent<unknown>).data as string | ArrayBuffer
}

// https://websockets.spec.whatwg.org/#websocket-opening-handshake
export function serveRelay(options: ServeRelayOptions): void {
  const { client, timeoutMs, connect } = options
  let phase: Phase = "waiting"
  let upstream: RelaySocket | null = null

  const timer = setTimeout(() => {
    fail("timeout")
  }, timeoutMs)

  const onClientMessage = (event: Event): void => {
    if (phase !== "waiting") return
    const data = messageData(event)
    if (typeof data !== "string") {
      fail("connect")
      return
    }
    const request = decodeRelayRequest(data)
    if (request === null) {
      fail("connect")
      return
    }
    phase = "connecting"
    clearTimeout(timer)
    client.removeEventListener("message", onClientMessage)
    void settle(request).catch(() => {
      fail("connect")
    })
  }

  const onClientClose = (event: Event): void => {
    if (phase === "closed") return
    phase = "closed"
    clearTimeout(timer)
    if (upstream !== null) {
      const close = event as CloseEvent
      closeMirrored(upstream, close.code, close.reason)
    }
  }

  const onUpstreamClose = (event: Event): void => {
    if (phase !== "open") return
    phase = "closed"
    const close = event as CloseEvent
    closeMirrored(client, close.code, close.reason)
  }

  function fail(error: RelayError): void {
    if (phase !== "waiting" && phase !== "connecting") return
    phase = "closed"
    clearTimeout(timer)
    client.removeEventListener("message", onClientMessage)
    if (upstream !== null) upstream.close()
    client.send(encodeRelayReply({ error }))
    client.close()
  }

  async function settle(request: RelayRequest): Promise<void> {
    let result: RelayConnectResult
    try {
      result = await connect(request)
    } catch {
      result = { tag: "err", error: "connect" }
    }
    if (phase !== "connecting") {
      if (result.tag === "ok") result.socket.close()
      return
    }
    if (result.tag === "err") {
      fail(result.error)
      return
    }
    const socket = result.socket
    upstream = socket
    client.send(
      encodeRelayReply({
        protocol: result.protocol,
        extensions: result.extensions,
      }),
    )
    phase = "open"
    // https://websockets.spec.whatwg.org/#data-frames — text stays text and binary stays binary.
    client.addEventListener("message", (event) => {
      socket.send(messageData(event))
    })
    socket.addEventListener("message", (event) => {
      client.send(messageData(event))
    })
    socket.addEventListener("close", onUpstreamClose)
  }

  client.addEventListener("message", onClientMessage)
  client.addEventListener("close", onClientClose)
}
