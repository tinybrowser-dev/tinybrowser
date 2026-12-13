import { describe, test, expect } from "vitest";

import {
  decodeHopFrame,
  encodeBase64,
  encodeHopFrame,
} from "../src/hop-wire";

const encoder = new TextEncoder();

describe("hop wire", () => {
  test("round-trips response metadata and a binary body", () => {
    const body = new Uint8Array([0, 255, 1, 2, 3]);
    const framed = encodeHopFrame(
      {
        status: 204,
        http2: true,
        headers: [
          ["set-cookie", "a=1"],
          ["set-cookie", "b=2"],
        ],
      },
      body,
    );

    const decoded = decodeHopFrame(framed);
    if (decoded === null) throw new Error("expected a decoded frame");
    expect(decoded.metadata).toEqual({
      status: 204,
      http2: true,
      headers: [
        ["set-cookie", "a=1"],
        ["set-cookie", "b=2"],
      ],
    });
    expect(decoded.body).toEqual(body);
  });

  test("round-trips an error frame with an empty body", () => {
    const framed = encodeHopFrame({ error: "tls" }, new Uint8Array(0));
    expect(decodeHopFrame(framed)).toEqual({
      metadata: { error: "tls" },
      body: new Uint8Array(0),
    });
  });

  test("rejects short, truncated, malformed, and mistyped frames", () => {
    expect(decodeHopFrame(new Uint8Array(0))).toBeNull();
    expect(decodeHopFrame(new Uint8Array([0, 0, 0, 8, 1]))).toBeNull();

    const malformed = new Uint8Array(8);
    new DataView(malformed.buffer).setUint32(0, 4, false);
    malformed.set(encoder.encode("nope"), 4);
    expect(decodeHopFrame(malformed)).toBeNull();

    const mistyped = encoder.encode(
      JSON.stringify({ status: "200", http2: false, headers: [] }),
    );
    const framed = new Uint8Array(4 + mistyped.byteLength);
    new DataView(framed.buffer).setUint32(0, mistyped.byteLength, false);
    framed.set(mistyped, 4);
    expect(decodeHopFrame(framed)).toBeNull();
  });

  test("base64 encodes bodies larger than one chunk", () => {
    const bytes = new Uint8Array(0x8000 * 2 + 1);
    for (let index = 0; index < bytes.length; index += 1) {
      bytes[index] = index % 256;
    }

    const encoded = encodeBase64(bytes);
    const decoded = Uint8Array.from(atob(encoded), (character) =>
      character.charCodeAt(0),
    );
    expect(decoded).toEqual(bytes);
  });
});
