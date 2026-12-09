import { assert, test } from 'orca/testing'
import { install, type Message, type OrcaPluginApi, type PanelGlobals } from './bridge'

const tick = () => new Promise((resolve) => setTimeout(resolve, 5))

function panel(answer: (input: unknown) => Promise<unknown>) {
  const requests: { name: string; input: unknown }[] = []
  const delivered: unknown[] = []
  const listeners = new Map<string, (payload: unknown) => void>()
  const plugin: OrcaPluginApi = {
    request: (name, input) => {
      requests.push({ name, input })
      return answer(input)
    },
    on: (event, handler) => {
      listeners.set(event, handler)
    }
  }
  const globals: PanelGlobals = {
    orca: { plugin },
    dispatchEvent: (event) => {
      delivered.push((event as { data: unknown }).data)
      return true
    }
  }
  install(globals, (data) => ({ data }))
  const post = (message: Message) => globals.__lidPostMessage!(message)
  return { requests, delivered, post, emit: (event: string, payload: unknown) => listeners.get(event)?.(payload) }
}

test('a page message goes to the worker as navigator.bridge and its answer comes back as a message event', async () => {
  const { requests, delivered, post } = panel(async () => ({ type: 'lspResult', id: 1, result: { nodes: [] } }))
  post({ type: 'lsp', id: 1, method: 'lid/graph', params: {} } as Message)
  await tick()
  assert.deepEqual(requests, [{ name: 'navigator.bridge', input: { type: 'lsp', id: 1, method: 'lid/graph', params: {} } }])
  assert.deepEqual(delivered, [{ type: 'lspResult', id: 1, result: { nodes: [] } }])
})

test('a rejected lsp request becomes lspError with the same id', async () => {
  const { delivered, post } = panel(async () => { throw new Error('worker gone') })
  post({ type: 'lsp', id: 9, method: 'lid/graph' } as Message)
  await tick()
  assert.deepEqual(delivered, [{ type: 'lspError', id: 9, message: 'worker gone' }])
})

test('a rejected ready becomes serverUnavailable', async () => {
  const { delivered, post } = panel(async () => { throw new Error('worker gone') })
  post({ type: 'ready' })
  await tick()
  assert.deepEqual(delivered, [{ type: 'serverUnavailable', message: 'worker gone' }])
})

test('openFile answers nothing, and a refused one shows nothing', async () => {
  const ok = panel(async () => null)
  ok.post({ type: 'openFile' })
  const refused = panel(async () => { throw new Error('outside the workspace') })
  refused.post({ type: 'openFile' })
  await tick()
  assert.equal(ok.requests.length, 1)
  assert.equal(refused.requests.length, 1)
  assert.deepEqual(ok.delivered, [])
  assert.deepEqual(refused.delivered, [])
})

test('the worker posts on navigator.changed reach the page', () => {
  const { delivered, emit } = panel(async () => null)
  emit('navigator.changed', { type: 'graphChanged' })
  emit('navigator.changed', { type: 'serverUnavailable', message: 'lid-lsp exited.' })
  assert.deepEqual(delivered, [{ type: 'graphChanged' }, { type: 'serverUnavailable', message: 'lid-lsp exited.' }])
})

test('without Orca no bridge is defined', () => {
  const globals: PanelGlobals = { dispatchEvent: () => true }
  install(globals, (data) => data)
  assert.equal(globals.__lidPostMessage, undefined)
})

test('fields the page leaves undefined are dropped before the message reaches Orca', () => {
  const { requests, post } = panel(async () => null)
  post({ type: 'lsp', id: 1, method: 'workspace/executeCommand', params: { command: 'lid.navigator.addSegment', arguments: [{ id: 'x', specPrefix: undefined }] } } as Message)
  assert.deepEqual(requests, [{
    name: 'navigator.bridge',
    input: { type: 'lsp', id: 1, method: 'workspace/executeCommand', params: { command: 'lid.navigator.addSegment', arguments: [{ id: 'x' }] } }
  }])
  assert.equal('specPrefix' in ((requests[0]!.input as { params: { arguments: object[] } }).params.arguments[0]!), false)
})
