import { describe, test, expect } from "vitest";

import { screenshotOutput, screenshotResult } from "../screenshot.js";

const PNG_BYTES = Uint8Array.from([
  0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a,
]);

describe("screenshot output", () => {
  test("carries the bytes only as an MCP image content block", () => {
    const output = screenshotResult({
      url: "https://example.com/",
      mimeType: "image/png",
      width: 640,
      height: 480,
      bytes: PNG_BYTES,
    });

    expect(output).toEqual({
      url: "https://example.com/",
      mimeType: "image/png",
      width: 640,
      height: 480,
      image: {
        type: "image",
        data: "iVBORw0KGgo=",
        mimeType: "image/png",
      },
    });
    expect(Object.keys(output)).not.toContain("base64");
  });

  test("the declared output owns url, size, mimeType, and image", () => {
    expect(Object.keys(screenshotOutput.fields).sort()).toEqual([
      "height",
      "image",
      "mimeType",
      "url",
      "width",
    ]);
  });

  test("rejects a result whose image block is not an image", () => {
    expect(() =>
      screenshotOutput.parse({
        url: "https://example.com/",
        mimeType: "image/png",
        width: 640,
        height: 480,
        image: { type: "audio", data: "iVBORw0KGgo=", mimeType: "image/png" },
      }),
    ).toThrow();
  });
});
