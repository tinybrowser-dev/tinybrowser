import * as Atom from "effect/reactivity/Atom"

import type { HopEntry } from "./engine"

export const hopsAtom = Atom.make<ReadonlyMap<number, HopEntry>>(new Map()).pipe(Atom.keepAlive)
