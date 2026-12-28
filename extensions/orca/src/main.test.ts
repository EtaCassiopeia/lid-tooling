import * as fs from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'
import { assert, test } from 'orca/testing'
import { affectsProject, exitReason, startServer, watch } from './main'

// A stand-in lid-lsp: a Node script speaking just enough LSP. MODE picks what it does after
// initialize: `serve` answers lid/graph and shutdown, `panic` prints a Rust-style panic and exits.
const FAKE = String.raw`
const mode = process.argv[2]
let buffer = Buffer.alloc(0)
const send = (message) => {
  const body = Buffer.from(JSON.stringify({ jsonrpc: '2.0', ...message }))
  process.stdout.write(Buffer.concat([Buffer.from('Content-Length: ' + body.length + '\r\n\r\n'), body]))
}
process.stderr.write('\x1b[2m2026-12-09T15:57:20Z\x1b[0m \x1b[32m INFO\x1b[0m lid_lsp: lid-lsp starting\n')
process.stdin.on('data', (chunk) => {
  buffer = Buffer.concat([buffer, chunk])
  for (;;) {
    const end = buffer.indexOf('\r\n\r\n')
    if (end < 0) return
    const length = Number(/Content-Length: (\d+)/.exec(buffer.subarray(0, end).toString())[1])
    if (buffer.length < end + 4 + length) return
    const message = JSON.parse(buffer.subarray(end + 4, end + 4 + length).toString())
    buffer = buffer.subarray(end + 4 + length)
    if (message.method === 'initialize') send({ id: message.id, result: { capabilities: { experimental: { lidNavigator: { version: 1 } } } } })
    else if (message.method === 'lid/graph' && mode === 'panic') {
      process.stderr.write("thread 'main' panicked at crates/lid-core/src/repo.rs:12:5:\nindex out of bounds\nnote: run with RUST_BACKTRACE=1\n")
      process.exit(101)
    }
    else if (message.method === 'lid/graph') send({ id: message.id, result: { nodes: [], edges: [] } })
    else if (message.method === 'shutdown') send({ id: message.id, result: null })
    else if (message.method === 'exit') process.exit(0)
  }
})
process.stdin.on('end', () => process.exit(0))
`

function fakeScript(): string {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'lid-orca-'))
  const file = path.join(dir, 'fake-lid-lsp.cjs')
  fs.writeFileSync(file, FAKE)
  return file
}

const tick = (ms = 20) => new Promise((resolve) => setTimeout(resolve, ms))

test('exitReason skips routine log lines and colour codes', () => {
  assert.equal(exitReason([
    '\x1b[2m2026-12-09T15:57:20Z\x1b[0m \x1b[32m INFO\x1b[0m lid_lsp: ready',
    '2026-12-09T15:57:21Z ERROR lid_lsp: cannot read index.yaml',
    '2026-12-09T15:57:22Z DEBUG lid_lsp::server: reload'
  ]), '2026-12-09T15:57:21Z ERROR lid_lsp: cannot read index.yaml')
})

test('exitReason gives a panic with its message', () => {
  assert.equal(exitReason([
    '2026-12-09T15:57:20Z  INFO lid_lsp: ready',
    "thread 'main' panicked at crates/lid-core/src/repo.rs:12:5:",
    'index out of bounds',
    'note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace',
    ''
  ]), "thread 'main' panicked at crates/lid-core/src/repo.rs:12:5: index out of bounds")
})

test('exitReason is undefined when stderr holds only routine lines', () => {
  assert.equal(exitReason(['2026-12-09T15:57:20Z  INFO lid_lsp: ready', '', 'note: something']), undefined)
  assert.equal(exitReason([]), undefined)
})

test('a command that is not on PATH is missing', async () => {
  assert.deepEqual(await startServer(os.tmpdir(), 'lid-lsp-that-does-not-exist'), { kind: 'missing' })
})

test('a folder that is gone is a failed start, not a missing lid-lsp', async () => {
  assert.deepEqual(await startServer('/no/such/folder', process.execPath, [fakeScript(), 'serve']), {
    kind: 'failed',
    message: '/no/such/folder no longer exists.'
  })
})

test('a started server answers, and dispose stops the process', async () => {
  const started = await startServer(os.tmpdir(), process.execPath, [fakeScript(), 'serve'])
  assert.equal(started.kind, 'started')
  if (started.kind !== 'started') return
  assert.deepEqual(await started.server.request('lid/graph', {}), { nodes: [], edges: [] })
  const closes: string[] = []
  started.server.onClose((message) => closes.push(message))
  await started.server.dispose()
  await tick(100)
  assert.deepEqual(closes, [])
})

test('a server that panics is reported with the panic, not its log lines', async () => {
  const started = await startServer(os.tmpdir(), process.execPath, [fakeScript(), 'panic'])
  assert.equal(started.kind, 'started')
  if (started.kind !== 'started') return
  const closes: string[] = []
  started.server.onClose((message) => closes.push(message))
  await assert.rejects(started.server.request('lid/graph', {}))
  await tick(100)
  assert.deepEqual(closes, [
    "lid-lsp exited: thread 'main' panicked at crates/lid-core/src/repo.rs:12:5: index out of bounds"
  ])
})

test('a change to a file the project is read from affects it, in either schema', () => {
  const files = [
    path.join('specs', 'auth.md'),
    path.join('llds', 'auth.md'),
    path.join('decisions', 'a.md'),
    'high-level-design.md',
    path.join('product', 'auth.md'),
    path.join('arrows', 'index.yaml'),
    path.join('arrows', 'stamps.yaml'),
    path.join('intent', 'auth', 'auth-specs.md'),
    // A folder rename can name only the folder.
    'arrows',
    'intent',
    'specs',
    'llds',
    'decisions',
    // The platform did not say which file.
    null
  ]
  assert.deepEqual(files.filter((file) => !affectsProject(file)), [])
})

test('a change to anything else under docs/ does not affect the project', () => {
  const files = [
    path.join('site', 'app.css'),
    path.join('assets', 'logo.svg'),
    'site',
    path.join('specs-old', 'a.txt')
  ]
  assert.deepEqual(files.filter((file) => affectsProject(file)), [])
})

test('an edit to a schema 1 spec file is reported', async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'lid-orca-'))
  const spec = path.join(root, 'docs', 'specs', 'auth.md')
  fs.mkdirSync(path.dirname(spec), { recursive: true })
  fs.writeFileSync(spec, '- [ ] **AUTH-001**: before\n')
  // macOS can still deliver the writes above to a watcher started right after them.
  await tick(200)
  let changes = 0
  const watcher = watch(root, () => { changes += 1 }, () => undefined)
  try {
    await tick(200)
    changes = 0
    fs.writeFileSync(spec, '- [x] **AUTH-001**: after\n')
    const deadline = Date.now() + 5_000
    while (changes === 0 && Date.now() < deadline) await tick()
    assert.ok(changes > 0, 'no change reported within 5 s')
  } finally {
    watcher.dispose()
    fs.rmSync(root, { recursive: true, force: true })
  }
})
