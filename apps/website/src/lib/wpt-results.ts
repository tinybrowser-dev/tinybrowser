import { existsSync, readFileSync } from "node:fs"
import { join } from "node:path"

import { Schema } from "effect"

import { WPT_PUBLIC_DATA_DIR } from "./env"
import { IndexEntry, Regression, RunRecord } from "./record-types"

export type Snapshot = {
  latest: RunRecord | null
  index: ReadonlyArray<IndexEntry>
  regressions: Regression | null
}

function read<A, I>(name: string, schema: Schema.Codec<A, I>): A | null {
  const path = join(WPT_PUBLIC_DATA_DIR, name)
  if (!existsSync(path)) return null
  return Schema.decodeUnknownSync(Schema.fromJsonString(schema))(readFileSync(path, "utf8"))
}

export function loadWptSnapshot(): Snapshot {
  return {
    latest: read("latest.json", RunRecord),
    index: read("index.json", Schema.Array(IndexEntry)) ?? [],
    regressions: read("regressions.json", Regression),
  }
}
