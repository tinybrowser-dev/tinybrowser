// https://websockets.spec.whatwg.org/#websocket-opening-handshake
export interface RelayRequest {
  url: string;
  protocols: string[];
  origin: string;
  cookie: string | null;
}

export type RelayError = "connect" | "timeout";

export type RelayReply =
  | { protocol: string; extensions: string }
  | { error: RelayError };

export interface CloseSocket {
  close(code?: number, reason?: string): void;
}

export function encodeRelayRequest(request: RelayRequest): string {
  return JSON.stringify({
    url: request.url,
    protocols: request.protocols,
    origin: request.origin,
    cookie: request.cookie,
  });
}

export function decodeRelayRequest(text: string): RelayRequest | null {
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    return null;
  }
  if (typeof parsed !== "object" || parsed === null) return null;
  const record = parsed as Record<string, unknown>;
  if (typeof record.url !== "string") return null;
  if (!Array.isArray(record.protocols)) return null;
  const protocols: string[] = [];
  for (const protocol of record.protocols) {
    if (typeof protocol !== "string") return null;
    protocols.push(protocol);
  }
  if (typeof record.origin !== "string") return null;
  if (record.cookie !== null && typeof record.cookie !== "string") {
    return null;
  }
  return {
    url: record.url,
    protocols,
    origin: record.origin,
    cookie: record.cookie,
  };
}

export function encodeRelayReply(reply: RelayReply): string {
  return "error" in reply
    ? JSON.stringify({ error: reply.error })
    : JSON.stringify({
        protocol: reply.protocol,
        extensions: reply.extensions,
      });
}

export function decodeRelayReply(text: string): RelayReply | null {
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    return null;
  }
  if (typeof parsed !== "object" || parsed === null) return null;
  const record = parsed as Record<string, unknown>;
  if (record.error !== undefined) {
    if (record.error !== "connect" && record.error !== "timeout") return null;
    return { error: record.error };
  }
  if (typeof record.protocol !== "string") return null;
  if (typeof record.extensions !== "string") return null;
  return { protocol: record.protocol, extensions: record.extensions };
}

// https://websockets.spec.whatwg.org/#dom-websocket-close — step 1 allows only 1000 or 3000-4999 in a DOM close(); a reserved code closes with no code.
export function closeMirrored(
  socket: CloseSocket,
  code: number,
  reason: string,
): void {
  if (code === 1000 || (code >= 3000 && code <= 4999)) {
    socket.close(code, reason);
  } else {
    socket.close();
  }
}
