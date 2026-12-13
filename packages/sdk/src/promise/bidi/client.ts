import * as Layer from "effect/Layer"
import * as ManagedRuntime from "effect/ManagedRuntime"
import * as Socket from "effect/socket/Socket"

import { Bidi } from "../../bidi-service.ts"
import type { BidiError } from "../../generated/bidi-errors.ts"
import { makeBidiPromiseClient } from '../generated/bidi.ts';
import type { BidiInterface } from '../generated/bidi.ts';

export interface ConnectOptions {
  readonly url: string | URL
}

export type BidiTarget = Socket.Socket | ConnectOptions

function layerFor(target: BidiTarget): Layer.Layer<Bidi, BidiError> {
  if (Socket.isSocket(target)) {
    return Bidi.layer.pipe(Layer.provide(Layer.succeed(Socket.Socket, target)))
  }
  const url = target.url instanceof URL ? target.url.href : target.url
  return Bidi.layer.pipe(
    Layer.provide(
      Socket.layerWebSocket(url).pipe(Layer.provide(Socket.layerWebSocketConstructorGlobal)),
    ),
  )
}

export async function connect(target: BidiTarget): Promise<BidiInterface> {
  const runtime = ManagedRuntime.make(layerFor(target))
  try {
    const client = await runtime.runPromise(Bidi)
    return makeBidiPromiseClient(client, runtime)
  } catch (error) {
    await runtime.dispose()
    throw error
  }
}
