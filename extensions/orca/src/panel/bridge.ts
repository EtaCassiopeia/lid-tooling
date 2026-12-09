// The panel's end of the Navigator bridge, loaded before navigator.js: defines the
// `window.__lidPostMessage` the page posts its envelope to, hands each message to the worker
// as a `navigator.bridge` request, and delivers the answers and the worker's posts to the page
// as `message` events.

export type Message = { type?: unknown; id?: unknown }

export interface OrcaPluginApi {
  request(name: string, input: unknown): Promise<unknown>
  on(event: string, handler: (payload: unknown) => void): unknown
}

/** The parts of the panel's `window` the bridge uses. */
export interface PanelGlobals {
  orca?: { plugin?: OrcaPluginApi }
  __lidPostMessage?: (message: Message) => void
  dispatchEvent(event: unknown): boolean
}

function reason(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

export function install(
  globals: PanelGlobals,
  makeEvent: (data: unknown) => unknown = (data) => new MessageEvent('message', { data })
): void {
  const plugin = globals.orca?.plugin
  const deliver = (data: unknown): void => {
    globals.dispatchEvent(makeEvent(data))
  }
  if (plugin === undefined) {
    // The page then shows its own "no host bridge" error.
    return
  }
  globals.__lidPostMessage = (message) => {
    // Through JSON: Orca's bridge refuses undefined fields, which the page leaves in optional ones.
    plugin.request('navigator.bridge', JSON.parse(JSON.stringify(message))).then(
      (reply) => {
        if (reply !== null && reply !== undefined) deliver(reply)
      },
      (error: unknown) => {
        // Without an answer the page would wait for it forever.
        if (message.type === 'lsp') deliver({ type: 'lspError', id: message.id, message: reason(error) })
        else if (message.type === 'ready') deliver({ type: 'serverUnavailable', message: reason(error) })
      }
    )
  }
  plugin.on('navigator.changed', deliver)
}
