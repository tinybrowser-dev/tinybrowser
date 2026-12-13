import { afterEach, describe, expect, it, vi } from "vitest"

import { serveRelay, type RelayConnectResult, type RelaySocket } from "../src/lib/hop-ws-relay"
import {
  decodeRelayRequest,
  encodeRelayRequest,
  type RelayRequest,
} from "../src/lib/web-socket-relay"

class FakeSocket extends EventTarget implements RelaySocket {
  accepted = 0
  readonly sent: Array<string | ArrayBuffer> = []
  readonly closes: Array<readonly [number | undefined, string | undefined]> = []

  accept(): void {
    this.accepted += 1
  }

  send(data: string | ArrayBuffer): void {
    this.sent.push(data)
  }

  close(code?: number, reason?: string): void {
    this.closes.push([code, reason])
  }

  message(data: string | ArrayBuffer): void {
    this.dispatchEvent(new MessageEvent("message", { data }))
  }

  receiveClose(code: number, reason: string, wasClean = false): void {
    this.dispatchEvent(new CloseEvent("close", { code, reason, wasClean }))
  }
}

const handshake = (overrides: Partial<RelayRequest> = {}): RelayRequest => ({
  url: "wss://chat.example/room",
  protocols: ["chat"],
  origin: "https://page.example",
  cookie: null,
  ...overrides,
})

async function tick(): Promise<void> {
  await new Promise((resolve) => {
    setTimeout(resolve, 0)
  })
}

interface Relay {
  client: FakeSocket
  requests: Array<RelayRequest>
}

function startRelay(
  connect: (request: RelayRequest) => Promise<RelayConnectResult>,
  timeoutMs = 10_000,
): Relay {
  const client = new FakeSocket()
  const requests: Array<RelayRequest> = []
  serveRelay({
    client,
    timeoutMs,
    connect: (request) => {
      requests.push(request)
      return connect(request)
    },
  })
  return { client, requests }
}

afterEach(() => {
  vi.useRealTimers()
})

describe("relay wire", () => {
  it("pins the request JSON", () => {
    expect(
      encodeRelayRequest(handshake({ cookie: "session=abc", protocols: ["chat", "superchat"] })),
    ).toBe(
      '{"url":"wss://chat.example/room","protocols":["chat","superchat"],"origin":"https://page.example","cookie":"session=abc"}',
    )
    expect(decodeRelayRequest(encodeRelayRequest(handshake()))).toEqual(handshake())
  })

  it("rejects a malformed request", () => {
    expect(decodeRelayRequest("not json")).toBeNull()
    expect(decodeRelayRequest('{"url":"wss://chat.example"}')).toBeNull()
    expect(
      decodeRelayRequest(
        '{"url":"wss://chat.example","protocols":[],"origin":"https://page.example","cookie":1}',
      ),
    ).toBeNull()
  })
})

describe("serveRelay", () => {
  it("connects upstream from the first message and reports the protocol", async () => {
    const upstream = new FakeSocket()
    const { client, requests } = startRelay(async () => ({
      tag: "ok",
      socket: upstream,
      protocol: "chat",
      extensions: "",
    }))

    client.message(encodeRelayRequest(handshake()))
    await tick()

    expect(requests).toEqual([handshake()])
    expect(client.sent).toEqual(['{"protocol":"chat","extensions":""}'])
  })

  it("passes text and binary frames through both ways", async () => {
    const upstream = new FakeSocket()
    const { client } = startRelay(async () => ({
      tag: "ok",
      socket: upstream,
      protocol: "",
      extensions: "",
    }))

    client.message(encodeRelayRequest(handshake()))
    await tick()

    client.message("hello")
    expect(upstream.sent).toEqual(["hello"])

    const binary = new Uint8Array([4, 5, 6]).buffer
    upstream.message(binary)
    expect(client.sent).toHaveLength(2)
    expect(client.sent[1]).toBe(binary)
  })

  it("mirrors a client close to upstream", async () => {
    const upstream = new FakeSocket()
    const { client } = startRelay(async () => ({
      tag: "ok",
      socket: upstream,
      protocol: "",
      extensions: "",
    }))

    client.message(encodeRelayRequest(handshake()))
    await tick()

    client.receiveClose(1000, "done", true)
    expect(upstream.closes).toEqual([[1000, "done"]])
  })

  it("mirrors an upstream close to the client", async () => {
    const upstream = new FakeSocket()
    const { client } = startRelay(async () => ({
      tag: "ok",
      socket: upstream,
      protocol: "",
      extensions: "",
    }))

    client.message(encodeRelayRequest(handshake()))
    await tick()

    upstream.receiveClose(1000, "done", true)
    expect(client.closes).toEqual([[1000, "done"]])
  })

  it("mirrors a reserved close code with no code", async () => {
    const upstream = new FakeSocket()
    const { client } = startRelay(async () => ({
      tag: "ok",
      socket: upstream,
      protocol: "",
      extensions: "",
    }))

    client.message(encodeRelayRequest(handshake()))
    await tick()

    upstream.receiveClose(1001, "going away", true)
    expect(client.closes).toEqual([[undefined, undefined]])
  })

  it("reports a connect error and closes", async () => {
    const { client } = startRelay(async () => ({ tag: "err", error: "connect" }))

    client.message(encodeRelayRequest(handshake()))
    await tick()

    expect(client.sent).toEqual(['{"error":"connect"}'])
    expect(client.closes).toEqual([[undefined, undefined]])
  })

  it("reports a thrown connect as a connect error", async () => {
    const { client } = startRelay(() => Promise.reject(new Error("boom")))

    client.message(encodeRelayRequest(handshake()))
    await tick()

    expect(client.sent).toEqual(['{"error":"connect"}'])
    expect(client.closes).toEqual([[undefined, undefined]])
  })

  it("rejects a non-text first message", async () => {
    const { client, requests } = startRelay(async () => ({
      tag: "err",
      error: "connect",
    }))

    client.message(new ArrayBuffer(4))
    await tick()

    expect(requests).toEqual([])
    expect(client.sent).toEqual(['{"error":"connect"}'])
  })

  it("times out without a first message", () => {
    vi.useFakeTimers()
    const { client, requests } = startRelay(async () => ({
      tag: "err",
      error: "timeout",
    }))

    vi.advanceTimersByTime(10_000)

    expect(requests).toEqual([])
    expect(client.sent).toEqual(['{"error":"timeout"}'])
    expect(client.closes).toEqual([[undefined, undefined]])
  })

  it("closes an upstream that connects after the client left", async () => {
    const upstream = new FakeSocket()
    let resolve: (result: RelayConnectResult) => void = () => {}
    const { client } = startRelay(
      () =>
        new Promise((settle) => {
          resolve = settle
        }),
    )

    client.message(encodeRelayRequest(handshake()))
    client.receiveClose(1000, "gone", true)
    resolve({ tag: "ok", socket: upstream, protocol: "", extensions: "" })
    await tick()

    expect(client.sent).toEqual([])
    expect(upstream.closes).toEqual([[undefined, undefined]])
  })
})
