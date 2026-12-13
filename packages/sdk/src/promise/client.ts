import * as Layer from "effect/Layer"
import * as ManagedRuntime from "effect/ManagedRuntime"
import * as Socket from "effect/socket/Socket"

import type { CdpError } from "../errors.ts"
import { Cdp } from "../service.ts"
import { makeClient } from './generated/cdp.ts';
import type { Interface } from './generated/cdp.ts';

export interface ConnectOptions {
  readonly url: string | URL
}

export type CdpTarget = Socket.Socket | ConnectOptions

function layerFor(target: CdpTarget): Layer.Layer<Cdp, CdpError> {
  if (Socket.isSocket(target)) {
    return Cdp.layer.pipe(Layer.provide(Layer.succeed(Socket.Socket, target)))
  }
  const url = target.url instanceof URL ? target.url.href : target.url
  return Cdp.layer.pipe(
    Layer.provide(
      Socket.layerWebSocket(url).pipe(Layer.provide(Socket.layerWebSocketConstructorGlobal)),
    ),
  )
}

export async function connect(target: CdpTarget): Promise<Interface> {
  const runtime = ManagedRuntime.make(layerFor(target))
  try {
    const client = await runtime.runPromise(Cdp)
    return makeClient(client, runtime)
  } catch (error) {
    await runtime.dispose()
    throw error
  }
}
