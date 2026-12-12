import { execFileSync } from "node:child_process"
import { mkdtempSync, readFileSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"

import { PACKAGE_DIR } from "./protocol.ts"
import { OUTPUTS, generate } from "./generate.ts"

const temporary = mkdtempSync(join(tmpdir(), "tinybrowser-sdk-generated-"))
let failed = false
try {
  generate(temporary)
  for (const path of OUTPUTS) {
    const expected = readFileSync(join(PACKAGE_DIR, path), "utf8")
    const actual = readFileSync(join(temporary, path), "utf8")
    if (expected === actual) continue
    failed = true
    process.stderr.write(`check-generated: ${path} differs from a fresh generation\n`)
    try {
      execFileSync("diff", ["-u", join(PACKAGE_DIR, path), join(temporary, path)], {
        stdio: "inherit",
      })
    } catch {
      process.stderr.write("check-generated: run `bun run generate` and commit the result\n")
    }
  }
} finally {
  rmSync(temporary, { recursive: true, force: true })
}

if (failed) process.exit(1)
console.log("check-generated: committed output matches the protocol")
