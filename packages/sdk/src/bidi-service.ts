import * as Context from "effect/Context"
import * as Effect from "effect/Effect"
import * as Layer from "effect/Layer"
import type { Scope } from "effect/Scope"
import type { Socket } from "effect/socket/Socket"

import { makeBidiRuntime } from "./bidi-runtime.ts"
import type { BidiError } from "./generated/bidi-errors.ts"
import { makeBidiClient } from "./generated/bidi.ts";
import type { BidiInterface } from "./generated/bidi.ts";

export type { BidiInterface }

export const createBidi: Effect.Effect<BidiInterface, BidiError, Socket | Scope> = Effect.gen(
  function* () {
    const runtime = yield* makeBidiRuntime
    yield* Effect.addFinalizer(() => runtime.close)
    return makeBidiClient(runtime)
  },
)

export class Bidi extends Context.Service<Bidi, BidiInterface>()("@tinybrowser/sdk/Bidi") {
  static readonly create = createBidi

  static layer: Layer.Layer<Bidi, BidiError, Socket> = Layer.effect(Bidi, createBidi)
}
