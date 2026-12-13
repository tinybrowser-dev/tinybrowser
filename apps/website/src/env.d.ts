declare const WebSocketPair: {
  new (): {
    0: import("./lib/hop-ws-relay").RelaySocket
    1: import("./lib/hop-ws-relay").RelaySocket
  }
}

interface ResponseInit {
  webSocket?: import("./lib/hop-ws-relay").RelaySocket
}

interface Response {
  readonly webSocket: import("./lib/hop-ws-relay").RelaySocket | null
}
