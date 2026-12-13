import * as Context from "effect/Context"
import * as Effect from "effect/Effect"
import * as Layer from "effect/Layer"
import type { Scope } from "effect/Scope"
import type { Socket } from "effect/socket/Socket"

import type { CdpError } from "./errors.ts"
import { makeCdpClient } from './generated/cdp.ts';
import type { Interface } from './generated/cdp.ts';
import { makeCdpRuntime } from "./cdp-runtime.ts"

export type { Interface }

export const create: Effect.Effect<Interface, CdpError, Socket | Scope> = Effect.gen(
  function* () {
    const runtime = yield* makeCdpRuntime
    yield* Effect.addFinalizer(() => runtime.close)
    return makeCdpClient(runtime, undefined)
  },
)

export class Cdp extends Context.Service<Cdp, Interface>()("@tinybrowser/sdk/Cdp") {
  static readonly create = create

  static layer: Layer.Layer<Cdp, CdpError, Socket> = Layer.effect(Cdp, create)
}
