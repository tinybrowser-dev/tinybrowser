import { Bidi } from "@tinybrowser/sdk/promise"
import type { TinyBrowserPromise } from "@tinybrowser/wasm/promise"

import type { AutomationStep } from "./protocol"

type BidiClient = Awaited<ReturnType<typeof Bidi.connect>>

export class Automation {
  private readonly browser: TinyBrowserPromise
  private client: BidiClient | null = null
  private context: string | null = null
  private queue: Promise<unknown> = Promise.resolve()

  constructor(browser: TinyBrowserPromise) {
    this.browser = browser
  }

  run(step: AutomationStep): Promise<Uint8Array> {
    return this.enqueue(async () => {
      const client = await this.connect()
      const context = await this.perform(client, step)
      const { data } = await client.browsingContext.captureScreenshot({ context })
      return Uint8Array.fromBase64(data)
    })
  }

  whileDisconnected<T>(operation: () => Promise<T> | T): Promise<T> {
    return this.enqueue(async () => {
      const client = this.client
      this.client = null
      await client?.close()
      return await operation()
    })
  }

  private enqueue<T>(operation: () => Promise<T>): Promise<T> {
    const result = this.queue.then(operation)
    this.queue = result.catch(() => undefined)
    return result
  }

  private async connect(): Promise<BidiClient> {
    if (this.client !== null) return this.client
    const client = await Bidi.connect(await this.browser.bidiSocket())
    await client.session["new"]({ capabilities: {} })
    this.client = client
    return client
  }

  private async perform(client: BidiClient, step: AutomationStep): Promise<string> {
    if (step.tag === "open") {
      const created = await client.browsingContext.create({ type: "tab" })
      const context = created.context
      this.context = context
      await client.browsingContext.setViewport({
        context,
        viewport: { width: step.width, height: step.height },
        devicePixelRatio: step.scale,
      })
      await client.browsingContext.navigate({ context, url: step.url, wait: "complete" })
      return context
    }
    const context = this.context
    if (context === null) throw new Error("automation has no open page")
    if (step.tag === "press") {
      await client.input.performActions({
        context,
        actions: [
          {
            type: "key",
            id: "keyboard",
            actions: [
              { type: "keyDown", value: step.key },
              { type: "keyUp", value: step.key },
            ],
          },
        ],
      })
      return context
    }
    const { nodes } = await client.browsingContext.locateNodes({
      context,
      locator: { type: "css", value: step.selector },
    })
    const sharedId = nodes[0]?.sharedId
    if (sharedId === undefined) throw new Error(`no element matches ${step.selector}`)
    await client.input.performActions({
      context,
      actions: [
        {
          type: "pointer",
          id: "mouse",
          actions: [
            {
              type: "pointerMove",
              x: 0,
              y: 0,
              origin: { type: "element", element: { sharedId } },
            },
            { type: "pointerDown", button: 0 },
            { type: "pointerUp", button: 0 },
          ],
        },
      ],
    })
    return context
  }
}
