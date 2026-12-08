import { assert, hostError, mockHost, mountWorker, test } from 'orca/testing'
import type { CheckRun } from './check'
import { activateWith, insideWorkspace, type Deps } from './core'

const ROOT = '/work/shop'
const WS = 'proj::/work/shop'
const CAPS = ['workspace:read', 'workspace:write', 'terminal:send', 'agent:read']
const GRAPH = { nodes: [{ id: 'auth', label: 'auth', status: 'MAPPED' }], edges: [], clusters: {} }
const CLEAN = JSON.stringify({ summary: { by_severity: {} } })

const focused = { workspaceId: WS, branch: 'main', displayName: 'shop', terminals: [] }
const listed = (hostId: string | null = 'local') => ({
  workspaces: [{ id: WS, kind: 'folder', name: 'shop', path: ROOT, branch: null, hostId }],
  truncated: false
})

function setup(overrides: Partial<Deps> = {}, results: Record<string, unknown> = {}) {
  const watched: string[] = []
  const disposed: string[] = []
  const checked: string[] = []
  let fire: () => void = () => undefined
  let lose: () => void = () => undefined
  const deps: Deps = {
    debounceMs: 0,
    hasIndex: () => true,
    isFile: () => true,
    buildGraph: () => GRAPH,
    detailFile: (_root, segmentId) => `${segmentId}.md`,
    runCheck: async (root): Promise<CheckRun> => {
      checked.push(root)
      return { kind: 'ran', stdout: CLEAN, stderr: '' }
    },
    watch: (root, onChange, onLost) => {
      watched.push(root)
      fire = onChange
      lose = onLost
      return { dispose: () => { disposed.push(root) } }
    },
    ...overrides
  }
  const host = mockHost({
    capabilities: CAPS,
    results: {
      'workspace.readContext': focused,
      'workspace.list': listed(),
      'editor.open': { opened: true },
      'statusBar.update': { ok: true },
      'terminal.create': { terminalId: 'term_1' },
      ...results
    }
  })
  let stop: () => void = () => undefined
  const mount = () =>
    mountWorker({ default: (orca) => { stop = activateWith(orca, deps) }, deactivate: () => stop() }, { host })
  return { host, mount, watched, disposed, checked, changeFiles: () => fire(), loseWatcher: () => lose() }
}

const tick = () => new Promise((resolve) => setTimeout(resolve, 10))
const lastStatus = (host: ReturnType<typeof mockHost>) => host.callsOf('statusBar.update').at(-1)

test('answers the graph of the focused local LID workspace', async () => {
  const { mount, watched } = setup()
  const worker = await mount()
  assert.deepEqual(await worker.request('navigator.state'), { type: 'graph', payload: GRAPH })
  assert.deepEqual(watched, [ROOT])
  await worker.deactivate()
})

test('the graph is sent as plain JSON: Orca refuses an answer with undefined fields', async () => {
  const { mount } = setup({
    buildGraph: () => ({ nodes: [{ id: 'solo', next: undefined, specs: undefined }], edges: [], clusters: {} })
  })
  const worker = await mount()
  assert.deepEqual(await worker.request('navigator.state'), {
    type: 'graph',
    payload: { nodes: [{ id: 'solo' }], edges: [], clusters: {} }
  })
  await worker.deactivate()
})

test('says why there is no graph: no workspace, remote host, not a LID project', async () => {
  const none = setup({}, { 'workspace.readContext': null })
  assert.deepEqual(await (await none.mount()).request('navigator.state'), {
    type: 'notice',
    message: 'Open a workspace to see its intent graph.'
  })

  const remote = setup({}, { 'workspace.list': listed('ssh:build-box') })
  assert.deepEqual(await (await remote.mount()).request('navigator.state'), {
    type: 'notice',
    message: 'shop is on ssh:build-box. The LID plugin reads files on this computer only.'
  })
  assert.deepEqual(remote.watched, [])

  const plain = setup({ hasIndex: () => false })
  assert.deepEqual(await (await plain.mount()).request('navigator.state'), {
    type: 'notice',
    message: 'shop has no docs/arrows/index.yaml. Run `lidc init` to start a LID project.'
  })

  const unlisted = setup({}, { 'workspace.list': { workspaces: [], truncated: false } })
  assert.deepEqual(await (await unlisted.mount()).request('navigator.state'), {
    type: 'notice',
    message: 'Orca does not list the focused workspace, so its folder is unknown.'
  })
})

test('a workspace with a null host is on this computer', async () => {
  const { mount } = setup({}, { 'workspace.list': listed(null) })
  assert.deepEqual(await (await mount()).request('navigator.state'), { type: 'graph', payload: GRAPH })
})

test('a graph that cannot be built is reported, not shown as empty', async () => {
  const { mount } = setup({ buildGraph: () => { throw new Error('EACCES: docs/intent') } })
  assert.deepEqual(await (await mount()).request('navigator.state'), {
    type: 'notice',
    message: 'LID: could not read the project: EACCES: docs/intent'
  })
})

test('opens files by workspace-relative path', async () => {
  const { host, mount } = setup()
  const worker = await mount()
  await worker.request('navigator.open', { type: 'openFile', path: `${ROOT}/docs/intent/auth/auth-specs.md`, line: 7 })
  await worker.request('navigator.open', { type: 'open', segmentId: 'auth' })
  assert.deepEqual(host.callsOf('editor.open'), [
    { workspaceId: WS, path: 'docs/intent/auth/auth-specs.md' },
    { workspaceId: WS, path: 'docs/arrows/auth.md' }
  ])
})

test('refuses paths outside the workspace and files that do not exist', async () => {
  const { host, mount } = setup({ isFile: (file) => !file.endsWith('ghost.md') })
  const worker = await mount()
  await assert.rejects(
    worker.request('navigator.open', { type: 'openFile', path: '/etc/passwd' }),
    /outside the workspace/
  )
  await assert.rejects(
    worker.request('navigator.open', { type: 'openFile', path: `${ROOT}/../other/a.md` }),
    /outside the workspace/
  )
  await assert.rejects(
    worker.request('navigator.open', { type: 'open', segmentId: 'ghost' }),
    /docs\/arrows\/ghost\.md does not exist/
  )
  await assert.rejects(worker.request('navigator.open', { type: 'addSegment', segmentId: 'x' }), /cannot edit/)
  await assert.rejects(worker.request('navigator.open', 'nonsense'), /cannot edit/)
  assert.deepEqual(host.callsOf('editor.open'), [])
})

test('opening without a LID workspace fails with the notice', async () => {
  const { mount } = setup({}, { 'workspace.readContext': null })
  await assert.rejects(
    (await mount()).request('navigator.open', { type: 'open', segmentId: 'auth' }),
    /Open a workspace/
  )
})

test('runs the check on start and shows the result in the status bar', async () => {
  const { host, mount } = setup({
    runCheck: async () => ({ kind: 'ran', stdout: JSON.stringify({ summary: { by_severity: { error: 2 } } }), stderr: '' })
  })
  await mount()
  await tick()
  assert.deepEqual(lastStatus(host), {
    id: 'lid-check',
    visible: true,
    text: 'LID: 2 errors',
    icon: 'error',
    tone: 'danger',
    tooltip: 'Press to run lidc check in a terminal.'
  })
})

test('hides the status item when the workspace is not a LID project', async () => {
  const { host, mount, checked } = setup({ hasIndex: () => false })
  await mount()
  await tick()
  assert.deepEqual(checked, [])
  assert.deepEqual(lastStatus(host), { id: 'lid-check', visible: false })
})

test('file changes tell the panel to refresh and re-run the check', async () => {
  const { mount, checked, changeFiles } = setup()
  const worker = await mount()
  await worker.request('navigator.state')
  await tick()
  const before = checked.length
  // Orca hands a new workspace.changed subscriber the current context, which already posted once.
  const postsBefore = worker.posts.length
  changeFiles()
  changeFiles()
  await tick()
  assert.deepEqual(worker.posts.slice(postsBefore), [{ event: 'navigator.changed', payload: { type: 'refresh' } }])
  assert.equal(checked.length, before + 1)
})

test('a save and an agent tool call re-run the check without touching the save', async () => {
  const { mount, checked } = setup()
  const worker = await mount()
  await tick()
  const before = checked.length
  const event = { workspaceId: WS, path: 'src/a.rs', text: 'fn main() {}' }
  assert.deepEqual(await worker.hooks.fire('editor.save.before', event), { kind: 'continue', event })
  await worker.hooks.fire('agent.tool.after', { agent: 'claude', workspaceId: WS, tool: 'Edit', input: {} })
  await tick()
  assert.equal(checked.length, before + 1)
})

const status = (state: 'working' | 'done' | 'blocked' | 'waiting') => ({ workspaceId: WS, paneKey: 'chat:s1', state, receivedAt: 1 })

test('a chat agent finishing its turn re-runs the check', async () => {
  const { mount, checked } = setup()
  const worker = await mount()
  await tick()
  const before = checked.length
  await worker.emit('agent.status.changed', status('done'))
  await tick()
  assert.equal(checked.length, before + 1)
})

for (const state of ['blocked', 'waiting'] as const) {
  test(`an agent stopping with status ${state} re-runs the check`, async () => {
    const { mount, checked } = setup()
    const worker = await mount()
    await tick()
    const before = checked.length
    await worker.emit('agent.status.changed', status(state))
    await tick()
    assert.equal(checked.length, before + 1)
  })
}

test('agent status while working does not re-run the check', async () => {
  const { mount, checked } = setup()
  const worker = await mount()
  await tick()
  const before = checked.length
  await worker.emit('agent.status.changed', status('working'))
  await tick()
  assert.equal(checked.length, before)
})

test('a burst of finished statuses runs one check', async () => {
  const { mount, checked } = setup()
  const worker = await mount()
  await tick()
  const before = checked.length
  await worker.emit('agent.status.changed', status('done'))
  await worker.emit('agent.status.changed', status('done'))
  await worker.emit('agent.status.changed', status('done'))
  await tick()
  assert.equal(checked.length, before + 1)
})

test('moving to another workspace rewatches, refreshes the panel and re-checks', async () => {
  const { host, mount, watched, disposed, checked } = setup()
  const worker = await mount()
  await worker.request('navigator.state')
  await tick()
  host.respond('workspace.readContext', { ...focused, workspaceId: 'proj::/work/blog', displayName: 'blog' })
  host.respond('workspace.list', {
    workspaces: [{ id: 'proj::/work/blog', kind: 'folder', name: 'blog', path: '/work/blog', branch: null, hostId: 'local' }],
    truncated: false
  })
  await worker.emit('workspace.changed', { context: null })
  await tick()
  assert.deepEqual(watched, [ROOT, '/work/blog'])
  assert.deepEqual(disposed, [ROOT])
  assert.equal(checked.at(-1), '/work/blog')
  assert.deepEqual(worker.posts.at(-1), { event: 'navigator.changed', payload: { type: 'refresh' } })
})

/** A host whose terminals behave like Orca's: `terminal.create` hands out `term_1`, `term_2`, …,
 *  `terminal.list` lists those still open in the workspace, and `terminal.close` closes one. */
function terminals() {
  let next = 0
  const open = new Map<string, string>()
  const closeByHand = (terminalId: string) => open.delete(terminalId)
  const results = {
    'terminal.create': ({ workspaceId }: { workspaceId: string }) => {
      const terminalId = `term_${++next}`
      open.set(terminalId, workspaceId)
      return { terminalId }
    },
    'terminal.list': ({ workspaceId }: { workspaceId: string }) => ({
      terminals: [...open].filter(([, ws]) => ws === workspaceId).map(([id]) => ({ id, title: 'lidc check' })),
      truncated: false
    }),
    'terminal.close': ({ terminalId }: { terminalId: string }) => {
      open.delete(terminalId)
      return { closed: true }
    },
    'terminal.focus': { focused: true }
  }
  return { results, open, closeByHand }
}

const CHECK = { title: 'lidc check', command: 'lidc check' }
const RUNNING = 'Running lidc check in a terminal.'

test('the status item command opens a terminal running lidc check and focuses it', async () => {
  const { results } = terminals()
  const { host, mount } = setup({}, results)
  const worker = await mount()
  assert.equal(await worker.command('lid.check'), RUNNING)
  assert.deepEqual(host.callsOf('terminal.create'), [{ workspaceId: WS, ...CHECK }])
  assert.deepEqual(host.callsOf('terminal.focus'), [{ terminalId: 'term_1' }])
  assert.deepEqual(host.callsOf('terminal.list'), [])
  assert.deepEqual(host.callsOf('terminal.close'), [])
  assert.deepEqual(host.refusals, [])
})

test('pressing again replaces the previous lidc check terminal instead of adding a tab', async () => {
  const { results, open } = terminals()
  const { host, mount } = setup({}, results)
  const worker = await mount()
  assert.equal(await worker.command('lid.check'), RUNNING)
  assert.equal(await worker.command('lid.check'), RUNNING)
  assert.deepEqual(host.callsOf('terminal.create'), [{ workspaceId: WS, ...CHECK }, { workspaceId: WS, ...CHECK }])
  assert.deepEqual(host.callsOf('terminal.list'), [{ workspaceId: WS }])
  assert.deepEqual(host.callsOf('terminal.close'), [{ terminalId: 'term_1' }])
  assert.deepEqual(host.callsOf('terminal.focus'), [{ terminalId: 'term_1' }, { terminalId: 'term_2' }])
  assert.deepEqual([...open.keys()], ['term_2'])
  assert.deepEqual(host.refusals, [])
})

test('each workspace keeps its own lidc check terminal', async () => {
  const BLOG = 'proj::/work/blog'
  const { results, open } = terminals()
  const { host, mount } = setup({}, results)
  const worker = await mount()
  const focus = (workspaceId: string, path: string) => {
    host.respond('workspace.readContext', { ...focused, workspaceId })
    host.respond('workspace.list', {
      workspaces: [{ id: workspaceId, kind: 'folder', name: 'x', path, branch: null, hostId: 'local' }],
      truncated: false
    })
  }
  await worker.command('lid.check') // shop: term_1
  focus(BLOG, '/work/blog')
  await worker.command('lid.check') // blog: term_2
  focus(WS, ROOT)
  await worker.command('lid.check') // shop: term_3 replaces term_1
  assert.deepEqual(host.callsOf('terminal.close'), [{ terminalId: 'term_1' }])
  assert.deepEqual([...open.keys()].sort(), ['term_2', 'term_3'])
  assert.deepEqual(host.refusals, [])
})

test('a terminal closed by hand is not closed again', async () => {
  const { results, closeByHand } = terminals()
  const { host, mount } = setup({}, results)
  const worker = await mount()
  await worker.command('lid.check')
  closeByHand('term_1')
  assert.equal(await worker.command('lid.check'), RUNNING)
  assert.deepEqual(host.callsOf('terminal.close'), [])
  assert.equal(host.callsOf('terminal.create').length, 2)
})

test('a terminal missing from a truncated list counts as gone', async () => {
  const { results } = terminals()
  const { host, mount } = setup({}, { ...results, 'terminal.list': { terminals: [], truncated: true } })
  const worker = await mount()
  await worker.command('lid.check')
  assert.equal(await worker.command('lid.check'), RUNNING)
  assert.deepEqual(host.callsOf('terminal.close'), [])
  assert.equal(host.callsOf('terminal.create').length, 2)
})

test('a failed close still opens the new terminal and is logged', async () => {
  const { results } = terminals()
  const { host, mount } = setup({}, {
    ...results,
    'terminal.close': () => { throw hostError('action_failed', 'not yours') }
  })
  const worker = await mount()
  await worker.command('lid.check')
  assert.equal(await worker.command('lid.check'), RUNNING)
  assert.deepEqual(host.callsOf('terminal.focus').at(-1), { terminalId: 'term_2' })
  assert.ok(
    worker.logs.some((line) => line.startsWith('LID: could not replace the lidc check terminal:')),
    `logs: ${JSON.stringify(worker.logs)}`
  )
})

test('an Orca without terminal.list still opens a terminal on every press', async () => {
  const { results } = terminals()
  const { host, mount } = setup({}, {
    ...results,
    'terminal.list': () => { throw hostError('unknown_method') }
  })
  const worker = await mount()
  await worker.command('lid.check')
  assert.equal(await worker.command('lid.check'), RUNNING)
  assert.equal(host.callsOf('terminal.create').length, 2)
  assert.deepEqual(host.callsOf('terminal.close'), [])
})

test('a focus that fails or does not move the window does not fail the command', async () => {
  for (const focus of [() => { throw hostError('action_failed') }, { focused: false }]) {
    const { results } = terminals()
    const { host, mount } = setup({}, { ...results, 'terminal.focus': focus })
    const worker = await mount()
    assert.equal(await worker.command('lid.check'), RUNNING)
    assert.equal(host.callsOf('terminal.create').length, 1)
  }
})

test('two quick presses still leave a single lidc check terminal', async () => {
  const { results, open } = terminals()
  const { host, mount } = setup({}, results)
  const worker = await mount()
  assert.deepEqual(await Promise.all([worker.command('lid.check'), worker.command('lid.check')]), [RUNNING, RUNNING])
  const order = host.calls.map((c) => c.method).filter((m) => m === 'terminal.create' || m === 'terminal.close')
  assert.deepEqual(order, ['terminal.create', 'terminal.close', 'terminal.create'])
  assert.deepEqual([...open.keys()], ['term_2'])
  assert.deepEqual(host.refusals, [])
})

test('a press after a failed press still runs', async () => {
  const { results } = terminals()
  let fail = true
  const { host, mount } = setup({}, {
    ...results,
    'terminal.create': (params: { workspaceId: string }) => {
      if (fail) {
        fail = false
        throw hostError('action_failed', 'no pty')
      }
      return results['terminal.create'](params)
    }
  })
  const worker = await mount()
  await assert.rejects(worker.command('lid.check'))
  assert.equal(await worker.command('lid.check'), RUNNING)
  assert.deepEqual(host.callsOf('terminal.list'), [])
  assert.deepEqual(host.callsOf('terminal.focus'), [{ terminalId: 'term_1' }])
})

test('the command explains itself when there is nothing to check', async () => {
  const { host, mount } = setup({ hasIndex: () => false })
  const worker = await mount()
  assert.equal(
    await worker.command('lid.check'),
    'shop has no docs/arrows/index.yaml. Run `lidc init` to start a LID project.'
  )
  assert.deepEqual(host.callsOf('terminal.create'), [])
})

test('a failing host call does not kill the worker', async () => {
  const { host, mount } = setup({ runCheck: async () => { throw new Error('boom') } })
  const worker = await mount()
  await tick()
  assert.deepEqual(lastStatus(host), {
    id: 'lid-check',
    visible: true,
    text: 'LID: check failed',
    icon: 'warning',
    tone: 'warning',
    tooltip: 'boom'
  })
  assert.deepEqual(await worker.request('navigator.state'), { type: 'graph', payload: GRAPH })
})

test('deactivate stops watching', async () => {
  const { mount, disposed } = setup()
  const worker = await mount()
  await worker.request('navigator.state')
  await worker.deactivate()
  assert.deepEqual(disposed, [ROOT])
})

test('a slow check that finishes after a newer one does not overwrite its result', async () => {
  const finish: Array<(run: CheckRun) => void> = []
  const { host, mount, changeFiles } = setup({
    runCheck: () => new Promise<CheckRun>((resolve) => { finish.push(resolve) })
  })
  const worker = await mount()
  await worker.request('navigator.state')
  await tick()
  changeFiles()
  await tick()
  assert.equal(finish.length, 2)
  finish[1]!({ kind: 'ran', stdout: CLEAN, stderr: '' })
  await tick()
  finish[0]!({ kind: 'ran', stdout: JSON.stringify({ summary: { by_severity: { error: 2 } } }), stderr: '' })
  await tick()
  assert.equal((lastStatus(host) as { text: string }).text, 'LID')
})

test('a check still running at teardown does not touch the status bar afterwards', async () => {
  let finish: (run: CheckRun) => void = () => undefined
  const { host, mount } = setup({ runCheck: () => new Promise<CheckRun>((resolve) => { finish = resolve }) })
  const worker = await mount()
  await tick()
  const before = host.callsOf('statusBar.update').length
  await worker.deactivate()
  finish({ kind: 'ran', stdout: CLEAN, stderr: '' })
  await tick()
  assert.equal(host.callsOf('statusBar.update').length, before)
})

test('a lost watcher is logged and re-armed the next time the project is read', async () => {
  const { mount, watched, loseWatcher } = setup()
  const worker = await mount()
  await worker.request('navigator.state')
  assert.deepEqual(watched, [ROOT])
  loseWatcher()
  assert.ok(worker.logs.some((line) => /stopped watching/.test(line)), worker.logs.join('|'))
  await worker.request('navigator.state')
  assert.deepEqual(watched, [ROOT, ROOT])
})

test('a watcher that cannot start is logged, retried, and does not hide the graph', async () => {
  let attempts = 0
  const { mount } = setup({ watch: () => { attempts += 1; throw new Error('ENOSPC: watch limit') } })
  const worker = await mount()
  assert.deepEqual(await worker.request('navigator.state'), { type: 'graph', payload: GRAPH })
  assert.ok(worker.logs.some((line) => /cannot watch .*ENOSPC/.test(line)), worker.logs.join('|'))
  const first = attempts
  await worker.request('navigator.state')
  assert.equal(attempts, first + 1)
})

test('insideWorkspace', () => {
  assert.equal(insideWorkspace('/w', '/w/docs/a.md'), 'docs/a.md')
  assert.equal(insideWorkspace('/w', 'docs/a.md'), 'docs/a.md')
  assert.equal(insideWorkspace('/w', '/w/..notes.md'), '..notes.md')
  assert.equal(insideWorkspace('/w', '/w/docs/../../x'), undefined)
  assert.equal(insideWorkspace('/w', '/w/..'), undefined)
  assert.equal(insideWorkspace('/w', '/w'), undefined)
  assert.equal(insideWorkspace('/w', '/wx/a.md'), undefined)
})
