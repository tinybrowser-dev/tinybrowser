export interface HopResponseMetadata {
  status: number;
  http2: boolean;
  headers: Array<[string, string]>;
}

interface HopErrorMetadata {
  error: string;
}

export type HopFrameMetadata = HopResponseMetadata | HopErrorMetadata;

export interface HopFrame {
  metadata: HopFrameMetadata;
  body: Uint8Array;
}

const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder();

export function encodeHopFrame(
  metadata: HopFrameMetadata,
  body: Uint8Array,
): Uint8Array<ArrayBuffer> {
  const metadataBytes = textEncoder.encode(JSON.stringify(metadata));
  const framed = new Uint8Array(4 + metadataBytes.byteLength + body.byteLength);
  new DataView(framed.buffer).setUint32(0, metadataBytes.byteLength, false);
  framed.set(metadataBytes, 4);
  framed.set(body, 4 + metadataBytes.byteLength);
  return framed;
}

export function decodeHopFrame(bytes: Uint8Array): HopFrame | null {
  if (bytes.byteLength < 4) return null;
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const metadataLength = view.getUint32(0, false);
  const metadataEnd = 4 + metadataLength;
  if (metadataEnd > bytes.byteLength) return null;

  let parsed: unknown;
  try {
    parsed = JSON.parse(textDecoder.decode(bytes.subarray(4, metadataEnd)));
  } catch {
    return null;
  }
  if (!isHopFrameMetadata(parsed)) return null;
  return { metadata: parsed, body: bytes.subarray(metadataEnd) };
}

function isHopFrameMetadata(value: unknown): value is HopFrameMetadata {
  if (typeof value !== "object" || value === null) return false;
  const record = value as Record<string, unknown>;
  if (typeof record.error === "string") return true;
  if (typeof record.status !== "number") return false;
  if (typeof record.http2 !== "boolean") return false;
  if (!Array.isArray(record.headers)) return false;
  return record.headers.every(
    (header) =>
      Array.isArray(header) &&
      header.length === 2 &&
      typeof header[0] === "string" &&
      typeof header[1] === "string",
  );
}

export function encodeBase64(bytes: Uint8Array): string {
  const chunkSize = 0x8000;
  let binary = "";
  for (let offset = 0; offset < bytes.byteLength; offset += chunkSize) {
    binary += String.fromCharCode(
      ...bytes.subarray(offset, offset + chunkSize),
    );
  }
  return btoa(binary);
}
