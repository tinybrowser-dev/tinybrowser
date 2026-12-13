import { literal, number, object, string } from "apps";
import type { Infer } from "apps";

// https://modelcontextprotocol.io/specification/2025-06-18/server/tools#image-content
const imageContentSchema = object({
  type: literal("image"),
  data: string(),
  mimeType: string(),
});

export const screenshotOutput = object({
  url: string(),
  mimeType: string(),
  width: number(),
  height: number(),
  image: imageContentSchema,
});

export type ScreenshotOutput = Infer<typeof screenshotOutput>;

export interface ScreenshotCapture {
  readonly url: string;
  readonly mimeType: string;
  readonly width: number;
  readonly height: number;
  readonly bytes: Uint8Array;
}

function bytesToBase64(bytes: Uint8Array): string {
  const parts: string[] = [];
  const chunkSize = 0x8000;
  for (let offset = 0; offset < bytes.length; offset += chunkSize) {
    parts.push(
      String.fromCharCode(...bytes.subarray(offset, offset + chunkSize)),
    );
  }
  return btoa(parts.join(""));
}

export function screenshotResult(capture: ScreenshotCapture): ScreenshotOutput {
  return {
    url: capture.url,
    mimeType: capture.mimeType,
    width: capture.width,
    height: capture.height,
    image: {
      type: "image",
      data: bytesToBase64(capture.bytes),
      mimeType: capture.mimeType,
    },
  };
}
