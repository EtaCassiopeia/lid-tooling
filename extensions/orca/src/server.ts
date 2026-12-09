// A minimal LSP client for lid-lsp: the initialize handshake, requests, notifications and
// shutdown, over any pair of streams (the child process's stdio in the worker, in-memory
// streams in tests).
import type { Readable, Writable } from 'node:stream'
import { pathToFileURL } from 'node:url'
import { connect, METHOD_NOT_FOUND, RpcError } from './rpc'

/** The `lidNavigator` protocol version the bundled page speaks. */
export const NAVIGATOR_PROTOCOL_VERSION = 1

export type Server = {
  /** `InitializeResult.capabilities` as the server sent it. */
  readonly capabilities: unknown
  request(method: string, params: unknown): Promise<unknown>
  notify(method: string, params: unknown): void
  onNotification(handler: (method: string, params: unknown) => void): void
  /** Called once when the connection closes, with why, unless `dispose` closed it. */
  onClose(handler: (message: string) => void): void
  /** Asks the server to shut down and exit, then closes its input. Never rejects. */
  dispose(): Promise<void>
}

export type ConnectOptions = {
  /** How long to wait for `initialize` before giving up. */
  initializeTimeoutMs?: number
  /** How long `dispose` waits for the `shutdown` answer before sending `exit` anyway. */
  shutdownTimeoutMs?: number
  /** Why the connection closed (e.g. the server's last stderr line). */
  exitMessage?: () => string
}

/** True when the server advertises the Navigator protocol the page speaks. */
export function supportsNavigator(capabilities: unknown): boolean {
  const experimental = (capabilities as { experimental?: { lidNavigator?: { version?: unknown } } } | null)
    ?.experimental
  return experimental?.lidNavigator?.version === NAVIGATOR_PROTOCOL_VERSION
}

function withTimeout<T>(promise: Promise<T>, ms: number, message: string): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(message)), ms)
    promise.then(
      (value) => {
        clearTimeout(timer)
        resolve(value)
      },
      (error: unknown) => {
        clearTimeout(timer)
        reject(error)
      }
    )
  })
}

/**
 * Connects to a server that reads `toServer` and writes `fromServer`, and runs the initialize
 * handshake for `root`. Rejects when the server does not answer `initialize` in time or closes first.
 */
export async function connectServer(
  fromServer: Readable,
  toServer: Writable,
  root: string,
  options: ConnectOptions = {}
): Promise<Server> {
  const exitMessage = (): string => options.exitMessage?.() ?? 'lid-lsp exited.'
  const rpc = connect(fromServer, toServer, exitMessage)
  let disposing = false
  const closeHandlers: ((message: string) => void)[] = []

  rpc.onClose(() => {
    if (disposing) return
    const message = exitMessage()
    for (const handler of closeHandlers) handler(message)
  })
  // The server registers its file watchers dynamically; this client watches files itself.
  rpc.onRequest((method) => {
    if (method === 'client/registerCapability') return null
    throw new RpcError(METHOD_NOT_FOUND, `Unhandled method ${method}`)
  })

  const uri = pathToFileURL(root).href
  const name = root.split(/[\\/]/).filter(Boolean).at(-1) ?? root
  let result: unknown
  try {
    result = await withTimeout(
      rpc.request('initialize', {
        processId: process.pid,
        rootUri: uri,
        workspaceFolders: [{ uri, name }],
        capabilities: {},
        initializationOptions: { checkSummary: true }
      }),
      options.initializeTimeoutMs ?? 10_000,
      'lid-lsp did not answer initialize.'
    )
  } catch (error) {
    disposing = true
    rpc.close()
    toServer.end()
    throw error
  }
  rpc.notify('initialized', {})

  return {
    capabilities: typeof result === 'object' && result !== null ? (result as { capabilities?: unknown }).capabilities : undefined,
    request: (method, params) => rpc.request(method, params),
    notify: (method, params) => rpc.notify(method, params),
    onNotification: (handler) => rpc.onNotification(handler),
    onClose: (handler) => {
      // A server that died between initialize and now would otherwise never be reported.
      if (rpc.closed && !disposing) queueMicrotask(() => handler(exitMessage()))
      else closeHandlers.push(handler)
    },
    dispose: async () => {
      if (disposing) return
      disposing = true
      if (!rpc.closed) {
        try {
          await withTimeout(rpc.request('shutdown'), options.shutdownTimeoutMs ?? 2_000, 'shutdown')
        } catch {
          // No answer in time: exit anyway; closing its input below stops a server that ignores it.
        }
        rpc.notify('exit')
      }
      rpc.close()
      toServer.end()
    }
  }
}
