import * as Effect from "effect/Effect"
import * as Layer from "effect/Layer"
import * as HttpClient from "effect/http/HttpClient"
import * as HttpClientResponse from "effect/http/HttpClientResponse"
import * as Option from "effect/Option"
import * as AsyncResult from "effect/reactivity/AsyncResult"
import * as Atom from "effect/reactivity/Atom"
import * as AtomRegistry from "effect/reactivity/AtomRegistry"
import { unzipSync } from "fflate"
import {
  MemoryFileSystem,
  Network,
  ProxyHttpClient,
  ProxyWebSocket,
  TinyBrowser,
  WasmModule,
  Wasi,
  WebSocketFactory,
  domWebSocket,
  fetchHttpClientLayer,
  type BrowserExtension,
} from "@tinybrowser/wasm"
import { instantiate } from "@tinybrowser/wasm/instantiate"

import { UBOL_PUBLIC_PATH } from "@/lib/ubol"

import { hopRecord } from "./engine"
import { hopsAtom } from "./hops"
import { wasmModuleUrl } from "./wasm-assets"

const pageFetch: typeof fetch = (input, init) => fetch(input, init)

const PageHttpClient = fetchHttpClientLayer(pageFetch)

const NetworkLayer = Layer.unwrap(
  Effect.gen(function* () {
    const registry = yield* AtomRegistry.AtomRegistry
    return Network.layer({
      onHopStart: (info) => {
        const id = Number(info.request.id)
        registry.update(hopsAtom, (hops) =>
          new Map(hops).set(id, {
            id,
            owner: Number(info.request.owner),
            method: info.request.method,
            url: info.request.url,
          }),
        )
      },
      onHopSettled: (info) => {
        const record = hopRecord(info)
        registry.update(hopsAtom, (hops) =>
          new Map(hops).set(record.id, {
            id: record.id,
            owner: record.owner,
            method: record.method,
            url: record.url,
            record,
          }),
        )
      },
    })
  }),
).pipe(
  Layer.provide(
    ProxyHttpClient.layer({ endpoint: "/api/hop" }).pipe(Layer.provide(PageHttpClient)),
  ),
)

const WasmModuleLayer = WasmModule.layerLoader((name) =>
  WebAssembly.compileStreaming(pageFetch(wasmModuleUrl(name))),
)

const BrowserLayer = TinyBrowser.layer({ instantiate }).pipe(
  Layer.provide(WasmModuleLayer),
  Layer.provide(NetworkLayer),
  Layer.provide(
    ProxyWebSocket.layer({ endpoint: "/api/hop-ws" }).pipe(
      Layer.provide(WebSocketFactory.layer(domWebSocket)),
    ),
  ),
  Layer.provide(MemoryFileSystem.layer({})),
  Layer.provide(Wasi.layer()),
)

export const browserRuntime = Atom.runtime(Layer.merge(BrowserLayer, PageHttpClient))

export const browserAtom = browserRuntime
  .atom(
    Effect.gen(function* () {
      const browser = yield* TinyBrowser
      const fontUrl = document.querySelector<HTMLLinkElement>(
        'link[rel="preload"][as="font"]',
      )?.href
      if (fontUrl !== undefined) {
        const font = yield* HttpClient.get(fontUrl).pipe(
          Effect.flatMap(HttpClientResponse.filterStatusOk),
          Effect.flatMap((response) => response.arrayBuffer),
        )
        browser.registerFont(new Uint8Array(font))
      }
      return browser
    }),
  )
  .pipe(Atom.keepAlive)

const ubolFilesAtom = browserRuntime
  .atom(
    HttpClient.get(UBOL_PUBLIC_PATH).pipe(
      Effect.flatMap(HttpClientResponse.filterStatusOk),
      Effect.flatMap((response) => response.arrayBuffer),
      Effect.map((buffer) => unzipSync(new Uint8Array(buffer))),
    ),
  )
  .pipe(Atom.keepAlive)

export const ubolAtom = browserRuntime
  .fn<boolean>()((enabled, get) =>
    Effect.gen(function* () {
      const installed = get
        .self<AsyncResult.AsyncResult<BrowserExtension | null, unknown>>()
        .pipe(Option.flatMap(AsyncResult.value), Option.getOrNull)
      if (!enabled) {
        if (installed !== null && !installed.isUninstalled()) installed.uninstall()
        return null
      }
      if (installed !== null && !installed.isUninstalled()) return installed
      const files = yield* get.result(ubolFilesAtom)
      const browser = yield* TinyBrowser
      return yield* Effect.try({
        try: () =>
          browser.installExtension(
            { type: "files", files, rootPathForId: "/extensions/ubol" },
            { grant: "declared" },
          ),
        catch: (cause) => cause,
      })
    }),
  )
  .pipe(Atom.keepAlive)
