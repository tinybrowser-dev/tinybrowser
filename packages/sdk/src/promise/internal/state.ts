import type * as Effect from "effect/Effect"
import type * as ManagedRuntime from "effect/ManagedRuntime"

import { CdpError } from "../../errors.ts"
import type { Cdp } from "../../service.ts"

export interface State {
  closed: boolean
  readonly runtime: ManagedRuntime.ManagedRuntime<Cdp, CdpError>
  readonly closeRuntime: Effect.Effect<void>
}

export const makeState = (
  runtime: ManagedRuntime.ManagedRuntime<Cdp, CdpError>,
  closeRuntime: Effect.Effect<void>,
): State => ({ closed: false, runtime, closeRuntime })

export const call = <A>(state: State, method: string, run: () => Promise<A>): Promise<A> =>
  state.closed
    ? Promise.reject(
        new CdpError({ code: -32000, message: "CDP connection closed", method }),
      )
    : run()

export const closeState = async (state: State): Promise<void> => {
  if (state.closed) return
  state.closed = true
  try {
    await state.runtime.runPromise(state.closeRuntime)
  } finally {
    await state.runtime.dispose()
  }
}
