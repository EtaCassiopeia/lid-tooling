// JSON-RPC 2.0 over the LSP base protocol (`Content-Length` framed messages). Hand-written
// because Orca loads plugin sources without a bundler in its test harness, so the worker
// cannot import a package such as vscode-jsonrpc.
import type { Readable, Writable } from 'node:stream'

/** A JSON-RPC error answer, carrying the code and message the other side sent. */
export class RpcError extends Error {
  constructor(readonly code: number, message: string) {
    super(message)
  }
}

export const METHOD_NOT_FOUND = -32601
const INTERNAL_ERROR = -32603

export type Rpc = {
  request(method: string, params?: unknown): Promise<unknown>
  notify(method: string, params?: unknown): void
  /** Answers requests from the other side; a throw or a rejection becomes an error answer. */
  onRequest(handler: (method: string, params: unknown) => unknown): void
  onNotification(handler: (method: string, params: unknown) => void): void
  /** Called once when the input ends or fails, or the other side sends something unreadable. */
  onClose(handler: () => void): void
  readonly closed: boolean
  /** Stops reading and rejects every request still waiting. Does not close `output`. */
  close(): void
}

type Message = {
  jsonrpc?: unknown
  id?: unknown
  method?: unknown
  params?: unknown
  result?: unknown
  error?: { code?: unknown; message?: unknown }
}

const HEADER_END = Buffer.from('\r\n\r\n')

/** Encodes one message the way the base protocol frames it. */
export function frame(message: object): Buffer {
  const body = Buffer.from(JSON.stringify(message), 'utf8')
  return Buffer.concat([Buffer.from(`Content-Length: ${body.length}\r\n\r\n`, 'ascii'), body])
}

/**
 * Reads framed messages from `input` and writes to `output`. `closedReason` says why requests
 * fail once the connection is closed.
 */
export function connect(input: Readable, output: Writable, closedReason: () => string): Rpc {
  let buffer = Buffer.alloc(0)
  let nextId = 1
  let closed = false
  const pending = new Map<number, { resolve(value: unknown): void; reject(error: Error): void }>()
  let requestHandler: (method: string, params: unknown) => unknown = (method) => {
    throw new RpcError(METHOD_NOT_FOUND, `Unhandled method ${method}`)
  }
  const notificationHandlers: ((method: string, params: unknown) => void)[] = []
  const closeHandlers: (() => void)[] = []

  function send(message: object): void {
    if (closed) return
    output.write(frame({ jsonrpc: '2.0', ...message }))
  }

  function close(): void {
    if (closed) return
    closed = true
    input.off('data', onData)
    const error = new Error(closedReason())
    for (const waiting of pending.values()) waiting.reject(error)
    pending.clear()
    for (const handler of closeHandlers) handler()
  }

  function answer(id: unknown, method: string, params: unknown): void {
    const fail = (error: unknown): void => {
      const code = error instanceof RpcError ? error.code : INTERNAL_ERROR
      send({ id, error: { code, message: error instanceof Error ? error.message : String(error) } })
    }
    let result: unknown
    try {
      result = requestHandler(method, params)
    } catch (error) {
      fail(error)
      return
    }
    Promise.resolve(result).then((value) => send({ id, result: value ?? null }), fail)
  }

  function dispatch(message: Message): void {
    if (typeof message.method === 'string') {
      if (message.id !== undefined) answer(message.id, message.method, message.params)
      else for (const handler of notificationHandlers) handler(message.method, message.params)
      return
    }
    if (typeof message.id !== 'number') return
    const waiting = pending.get(message.id)
    if (waiting === undefined) return
    pending.delete(message.id)
    if (message.error !== undefined) {
      const code = typeof message.error.code === 'number' ? message.error.code : INTERNAL_ERROR
      const text = typeof message.error.message === 'string' ? message.error.message : 'Request failed.'
      waiting.reject(new RpcError(code, text))
    } else {
      waiting.resolve(message.result)
    }
  }

  function onData(chunk: Buffer | string): void {
    buffer = Buffer.concat([buffer, typeof chunk === 'string' ? Buffer.from(chunk, 'utf8') : chunk])
    for (;;) {
      const headerEnd = buffer.indexOf(HEADER_END)
      if (headerEnd < 0) return
      const header = buffer.subarray(0, headerEnd).toString('ascii')
      const length = /(?:^|\r\n)Content-Length: *(\d+)/i.exec(header)?.[1]
      if (length === undefined) {
        // The stream is out of step and cannot be resynchronised.
        close()
        return
      }
      const start = headerEnd + HEADER_END.length
      const end = start + Number(length)
      if (buffer.length < end) return
      const body = buffer.subarray(start, end).toString('utf8')
      buffer = buffer.subarray(end)
      let message: Message
      try {
        message = JSON.parse(body) as Message
      } catch {
        close()
        return
      }
      if (message !== null && typeof message === 'object') dispatch(message)
    }
  }

  input.on('data', onData)
  input.on('end', close)
  input.on('close', close)
  input.on('error', close)

  return {
    request: (method, params) => {
      if (closed) return Promise.reject(new Error(closedReason()))
      const id = nextId++
      return new Promise((resolve, reject) => {
        pending.set(id, { resolve, reject })
        send(params === undefined ? { id, method } : { id, method, params })
      })
    },
    notify: (method, params) => {
      send(params === undefined ? { method } : { method, params })
    },
    onRequest: (handler) => {
      requestHandler = handler
    },
    onNotification: (handler) => {
      notificationHandlers.push(handler)
    },
    onClose: (handler) => {
      closeHandlers.push(handler)
    },
    get closed() {
      return closed
    },
    close
  }
}
