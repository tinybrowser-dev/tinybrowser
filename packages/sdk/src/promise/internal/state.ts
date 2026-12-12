import type * as Effect from "effect/Effect"
import type * as ManagedRuntime from "effect/ManagedRuntime"

export interface State<Service, Error> {
  closed: boolean
  readonly runtime: ManagedRuntime.ManagedRuntime<Service, Error>
  readonly closeRuntime: Effect.Effect<void>
  readonly closedError: (method: string) => Error
}

export const makeState = <Service, Error>(
  runtime: ManagedRuntime.ManagedRuntime<Service, Error>,
  closeRuntime: Effect.Effect<void>,
  closedError: (method: string) => Error,
): State<Service, Error> => ({ closed: false, runtime, closeRuntime, closedError })

export const call = <A, Service, Error>(
  state: State<Service, Error>,
  method: string,
  run: () => Promise<A>,
): Promise<A> => (state.closed ? Promise.reject(state.closedError(method)) : run())

export const closeState = async <Service, Error>(
  state: State<Service, Error>,
): Promise<void> => {
  if (state.closed) return
  state.closed = true
  try {
    await state.runtime.runPromise(state.closeRuntime)
  } finally {
    await state.runtime.dispose()
  }
}
