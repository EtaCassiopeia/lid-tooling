import { PassThrough } from 'node:stream'
import { assert, test } from 'orca/testing'
import { connect, METHOD_NOT_FOUND, RpcError } from './rpc'
import { connectServer, supportsNavigator } from './server'

const ROOT = '/work/shop'
const CAPS = { experimental: { lidNavigator: { version: 1 } } }

type Seen = { method: string; params: unknown }

/** A fake lid-lsp on in-memory streams. `answerShutdown: false` leaves `shutdown` unanswered. */
function fakeServer(options: { answerInitialize?: boolean; answerShutdown?: boolean } = {}) {
  const toServer = new PassThrough()
  const fromServer = new PassThrough()
  const server = connect(toServer, fromServer, () => 'client went away')
  const seen: Seen[] = []
  let inputEnded = false
  toServer.on('end', () => { inputEnded = true })
  const answers: Record<string, () => unknown> = {
    'lid/graph': () => ({ nodes: [], edges: [] }),
    'workspace/executeCommand': () => { throw new Error('No segment named ghost.') }
  }
  const held = new Set(['lid/slow'])
  if (options.answerInitialize === false) held.add('initialize')
  if (options.answerShutdown === false) held.add('shutdown')
  server.onRequest((method, params) => {
    seen.push({ method, params })
    if (held.has(method)) return new Promise(() => undefined)
    if (method === 'initialize') return { capabilities: CAPS }
    return answers[method]?.() ?? null
  })
  server.onNotification((method, params) => {
    seen.push({ method, params })
  })
  return {
    toServer,
    fromServer,
    server,
    seen,
    methods: () => seen.map((entry) => entry.method),
    inputEnded: () => inputEnded
  }
}

const tick = (ms = 20) => new Promise((resolve) => setTimeout(resolve, ms))

test('initialize names the root and asks for the check summary, then sends initialized', async () => {
  const fake = fakeServer()
  const client = await connectServer(fake.fromServer, fake.toServer, ROOT)
  await tick()
  assert.deepEqual(fake.methods().slice(0, 2), ['initialize', 'initialized'])
  const params = fake.seen[0]!.params as Record<string, unknown>
  assert.equal(params.processId, process.pid)
  assert.equal(params.rootUri, 'file:///work/shop')
  assert.deepEqual(params.workspaceFolders, [{ uri: 'file:///work/shop', name: 'shop' }])
  assert.deepEqual(params.initializationOptions, { checkSummary: true })
  assert.deepEqual(client.capabilities, CAPS)
  await client.dispose()
})

test('requests are answered and JSON-RPC errors reject with the server message', async () => {
  const fake = fakeServer()
  const client = await connectServer(fake.fromServer, fake.toServer, ROOT)
  assert.deepEqual(await client.request('lid/graph', {}), { nodes: [], edges: [] })
  await assert.rejects(
    client.request('workspace/executeCommand', { command: 'lid.navigator.rename', arguments: [] }),
    /No segment named ghost\./
  )
  await client.dispose()
})

test('client/registerCapability from the server is answered with null', async () => {
  const fake = fakeServer()
  const client = await connectServer(fake.fromServer, fake.toServer, ROOT)
  const answer = await fake.server.request('client/registerCapability', { registrations: [] })
  assert.equal(answer, null)
  await client.dispose()
})

test('server notifications reach onNotification', async () => {
  const fake = fakeServer()
  const client = await connectServer(fake.fromServer, fake.toServer, ROOT)
  const got: Seen[] = []
  client.onNotification((method, params) => got.push({ method, params }))
  fake.server.notify('lid/graphChanged', {})
  fake.server.notify('lid/checkSummary', { status: 'checked', errors: 1 })
  await tick()
  assert.deepEqual(got, [
    { method: 'lid/graphChanged', params: {} },
    { method: 'lid/checkSummary', params: { status: 'checked', errors: 1 } }
  ])
  await client.dispose()
})

test('notify reaches the server', async () => {
  const fake = fakeServer()
  const client = await connectServer(fake.fromServer, fake.toServer, ROOT)
  client.notify('workspace/didChangeWatchedFiles', { changes: [] })
  await tick()
  assert.ok(fake.methods().includes('workspace/didChangeWatchedFiles'))
  await client.dispose()
})

test('dispose sends shutdown and exit, then ends the server input', async () => {
  const fake = fakeServer()
  const client = await connectServer(fake.fromServer, fake.toServer, ROOT)
  await client.dispose()
  await tick()
  assert.deepEqual(fake.methods().slice(-2), ['shutdown', 'exit'])
  assert.equal(fake.inputEnded(), true)
})

test('dispose still sends exit and ends the input when shutdown is not answered', async () => {
  const fake = fakeServer({ answerShutdown: false })
  const client = await connectServer(fake.fromServer, fake.toServer, ROOT, { shutdownTimeoutMs: 30 })
  await client.dispose()
  await tick()
  assert.deepEqual(fake.methods().slice(-2), ['shutdown', 'exit'])
  assert.equal(fake.inputEnded(), true)
})

test('the server closing its output fires onClose with the exit message and fails waiting requests', async () => {
  const fake = fakeServer()
  const client = await connectServer(fake.fromServer, fake.toServer, ROOT, {
    exitMessage: () => 'lid-lsp exited: panicked at index.rs:12'
  })
  const closes: string[] = []
  client.onClose((message) => closes.push(message))
  const waiting = client.request('lid/slow', {})
  await tick()
  fake.fromServer.end()
  await assert.rejects(waiting)
  await tick()
  assert.deepEqual(closes, ['lid-lsp exited: panicked at index.rs:12'])
  await assert.rejects(client.request('lid/graph', {}), /panicked at index\.rs:12/)
})

test('a close caused by dispose does not fire onClose', async () => {
  const fake = fakeServer()
  const client = await connectServer(fake.fromServer, fake.toServer, ROOT)
  const closes: string[] = []
  client.onClose((message) => closes.push(message))
  await client.dispose()
  fake.fromServer.end()
  await tick()
  assert.deepEqual(closes, [])
})

test('a server that closes before answering initialize rejects with the exit message', async () => {
  const fake = fakeServer({ answerInitialize: false })
  const connecting = connectServer(fake.fromServer, fake.toServer, ROOT, { exitMessage: () => 'lid-lsp exited: bad flag' })
  await tick()
  fake.fromServer.end()
  await assert.rejects(connecting, /bad flag/)
})

test('a server that never answers initialize times out', async () => {
  const fake = fakeServer({ answerInitialize: false })
  await assert.rejects(
    connectServer(fake.fromServer, fake.toServer, ROOT, { initializeTimeoutMs: 30 }),
    /did not answer initialize/
  )
  await tick()
  assert.equal(fake.inputEnded(), true)
})

test('supportsNavigator accepts exactly lidNavigator version 1', () => {
  assert.equal(supportsNavigator(CAPS), true)
  assert.equal(supportsNavigator({ experimental: { lidNavigator: { version: 2 } } }), false)
  assert.equal(supportsNavigator({ experimental: {} }), false)
  assert.equal(supportsNavigator({}), false)
  assert.equal(supportsNavigator(undefined), false)
  assert.equal(supportsNavigator(null), false)
})

test('onClose registered after the server already closed still fires', async () => {
  const fake = fakeServer()
  const client = await connectServer(fake.fromServer, fake.toServer, ROOT, { exitMessage: () => 'lid-lsp exited: gone' })
  fake.fromServer.end()
  await tick()
  const closes: string[] = []
  client.onClose((message) => closes.push(message))
  await tick()
  assert.deepEqual(closes, ['lid-lsp exited: gone'])
})

test('a server request other than registerCapability is answered MethodNotFound', async () => {
  const fake = fakeServer()
  const client = await connectServer(fake.fromServer, fake.toServer, ROOT)
  await assert.rejects(
    fake.server.request('workspace/configuration', { items: [] }),
    (error: unknown) => error instanceof RpcError && error.code === METHOD_NOT_FOUND
  )
  await client.dispose()
})

test('dispose after the server closed sends nothing and does not throw', async () => {
  const fake = fakeServer()
  const client = await connectServer(fake.fromServer, fake.toServer, ROOT)
  fake.fromServer.end()
  await tick()
  const before = fake.methods().length
  await client.dispose()
  await client.dispose()
  await tick()
  assert.equal(fake.methods().length, before)
})
