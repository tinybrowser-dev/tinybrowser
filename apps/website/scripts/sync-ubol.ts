import { createHash } from "node:crypto"
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs"
import { dirname } from "node:path"

import { UBOL_ARCHIVE_SHA256, UBOL_ARCHIVE_URL, UBOL_PUBLIC_FILE } from "../src/lib/env.ts"
import { UBOL_VERSION } from "../src/lib/ubol.ts"

function sha256(bytes: Uint8Array): string {
  return createHash("sha256").update(bytes).digest("hex")
}

if (
  existsSync(UBOL_PUBLIC_FILE) &&
  sha256(readFileSync(UBOL_PUBLIC_FILE)) === UBOL_ARCHIVE_SHA256
) {
  console.log(`sync-ubol: uBlock Origin Lite ${UBOL_VERSION} is current`)
} else {
  const response = await fetch(UBOL_ARCHIVE_URL)
  if (!response.ok) {
    throw new Error(`sync-ubol: ${UBOL_ARCHIVE_URL} answered ${response.status}`)
  }
  const bytes = new Uint8Array(await response.arrayBuffer())
  const digest = sha256(bytes)
  if (digest !== UBOL_ARCHIVE_SHA256) {
    throw new Error(
      `sync-ubol: ${UBOL_ARCHIVE_URL} has sha256 ${digest}, expected ${UBOL_ARCHIVE_SHA256}`,
    )
  }
  mkdirSync(dirname(UBOL_PUBLIC_FILE), { recursive: true })
  writeFileSync(UBOL_PUBLIC_FILE, bytes)
  console.log(`sync-ubol: wrote uBlock Origin Lite ${UBOL_VERSION} to ${UBOL_PUBLIC_FILE}`)
}
