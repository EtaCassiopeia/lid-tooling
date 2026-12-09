import { PassThrough } from 'node:stream'
import { assert, test } from 'orca/testing'
import { connect, frame, METHOD_NOT_FOUND, RpcError } from './rpc'

const tick = (ms = 10) => new Promise((resolve) => setTimeout(resolve, ms))

function pair() {
  const input = new PassThrough()
  const output = new PassThrough()
  const written: string[] = []
  output.on('data', (chunk: Buffer) => written.push(chunk.toString('utf8')))
  const rpc = connect(input, output, () => 'server gone')
  return { input, output, rpc, written: () => written.join('') }
}

test('frame counts bytes, not characters', () => {
  assert.equal(frame({ a: 'é' }).toString('utf8'), 'Content-Length: 10\r\n\r\n{"a":"é"}')
})

test('a request is written framed and resolved by its answer', async () => {
  const { input, rpc, written } = pair()
  const answer = rpc.request('lid/graph', {})
  assert.equal(written(), 'Content-Length: 57\r\n\r\n{"jsonrpc":"2.0","id":1,"method":"lid/graph","params":{}}')
  input.write('Content-Length: 39\r\n\r\n{"jsonrpc":"2.0","id":1,"result":"ok!"}')
  assert.equal(await answer, 'ok!')
})

test('an answer split across chunks, and two messages in one chunk, are both read', async () => {
  const { input, rpc } = pair()
  const first = rpc.request('a')
  const second = rpc.request('b')
  const one = frame({ jsonrpc: '2.0', id: 1, result: 'é1' }).toString('utf8')
  const two = frame({ jsonrpc: '2.0', id: 2, result: 2 }).toString('utf8')
  input.write(Buffer.from(one, 'utf8').subarray(0, 7))
  await tick()
  input.write(Buffer.concat([Buffer.from(one, 'utf8').subarray(7), Buffer.from(two, 'utf8')]))
  assert.equal(await first, 'é1')
  assert.equal(await second, 2)
})

test('an error answer rejects with its code and message', async () => {
  const { input, rpc } = pair()
  const answer = rpc.request('workspace/executeCommand', {})
  input.write(frame({ jsonrpc: '2.0', id: 1, error: { code: -32602, message: 'No segment named ghost.' } }))
  await assert.rejects(answer, (error: unknown) =>
    error instanceof RpcError && error.code === -32602 && error.message === 'No segment named ghost.')
})

test('notifications reach every handler', async () => {
  const { input, rpc } = pair()
  const got: string[] = []
  rpc.onNotification((method) => got.push(`1:${method}`))
  rpc.onNotification((method) => got.push(`2:${method}`))
  input.write(frame({ jsonrpc: '2.0', method: 'lid/graphChanged', params: {} }))
  await tick()
  assert.deepEqual(got, ['1:lid/graphChanged', '2:lid/graphChanged'])
})

test('a request from the other side without a handler is answered MethodNotFound', async () => {
  const { input, written } = pair()
  input.write(frame({ jsonrpc: '2.0', id: 'x', method: 'window/showMessageRequest', params: {} }))
  await tick()
  const reply = JSON.parse(written().split('\r\n\r\n')[1]!) as { id: string; error: { code: number } }
  assert.equal(reply.id, 'x')
  assert.equal(reply.error.code, METHOD_NOT_FOUND)
})

test('the input ending rejects waiting requests with the closed reason and fires onClose once', async () => {
  const { input, rpc } = pair()
  let closes = 0
  rpc.onClose(() => closes++)
  const waiting = rpc.request('lid/graph', {})
  input.end()
  await assert.rejects(waiting, /server gone/)
  await tick()
  assert.equal(closes, 1)
  assert.equal(rpc.closed, true)
  await assert.rejects(rpc.request('lid/graph', {}), /server gone/)
})

test('a frame without Content-Length closes the connection', async () => {
  const { input, rpc } = pair()
  const waiting = rpc.request('lid/graph', {})
  input.write('Garbage: 1\r\n\r\n{}')
  await assert.rejects(waiting, /server gone/)
  assert.equal(rpc.closed, true)
})

test('a body that is not JSON closes the connection', async () => {
  const { input, rpc } = pair()
  const waiting = rpc.request('lid/graph', {})
  input.write('Content-Length: 3\r\n\r\n{x}')
  await assert.rejects(waiting, /server gone/)
})

test('a body split inside a multi-byte character is decoded once whole', async () => {
  const { input, rpc } = pair()
  const answer = rpc.request('a')
  const bytes = frame({ jsonrpc: '2.0', id: 1, result: 'café' })
  const cut = bytes.indexOf(0xc3) + 1
  input.write(bytes.subarray(0, cut))
  await tick()
  input.write(bytes.subarray(cut))
  assert.equal(await answer, 'café')
})

test('other headers and a lowercase Content-Length are accepted', async () => {
  const { input, rpc } = pair()
  const answer = rpc.request('a')
  const body = '{"jsonrpc":"2.0","id":1,"result":7}'
  input.write(`content-type: application/vscode-jsonrpc; charset=utf-8\r\ncontent-length: ${body.length}\r\n\r\n${body}`)
  assert.equal(await answer, 7)
})

test('a request handler that throws or rejects is answered with an error, keeping an RpcError code', async () => {
  const { input, rpc, written } = pair()
  rpc.onRequest((method) => {
    if (method === 'boom') throw new Error('bad')
    if (method === 'later') return Promise.reject(new RpcError(-32602, 'bad params'))
    return 1
  })
  input.write(frame({ jsonrpc: '2.0', id: 1, method: 'boom' }))
  input.write(frame({ jsonrpc: '2.0', id: 2, method: 'later' }))
  await tick()
  const replies = written().split(/Content-Length: \d+\r\n\r\n/).filter(Boolean).map((text) => JSON.parse(text))
  assert.deepEqual(replies, [
    { jsonrpc: '2.0', id: 1, error: { code: -32603, message: 'bad' } },
    { jsonrpc: '2.0', id: 2, error: { code: -32602, message: 'bad params' } }
  ])
})
