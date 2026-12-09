import { assert, test } from 'orca/testing'
import { statusItem } from './check'

const summary = (fields: Record<string, unknown>) => ({
  kind: 'summary' as const,
  summary: { status: 'checked', errors: 0, warnings: 0, infos: 0, files: [], ...fields }
})

test('no findings is a green LID', () => {
  assert.deepEqual(statusItem(summary({})), {
    text: 'LID',
    icon: 'check',
    tone: 'success',
    tooltip: 'lidc check: no findings.'
  })
})

test('errors win over warnings and both are counted', () => {
  assert.deepEqual(statusItem(summary({ errors: 2, warnings: 1 })), {
    text: 'LID: 2 errors, 1 warning',
    icon: 'error',
    tone: 'danger',
    tooltip: 'Press to run lidc check in a terminal.'
  })
})

test('a single error is singular', () => {
  assert.equal(statusItem(summary({ errors: 1 }))?.text, 'LID: 1 error')
})

test('warnings only', () => {
  const item = statusItem(summary({ warnings: 3 }))
  assert.equal(item?.text, 'LID: 3 warnings')
  assert.equal(item?.tone, 'warning')
})

test('infos alone stay green', () => {
  assert.equal(statusItem(summary({ infos: 4 }))?.text, 'LID')
})

test('a project that does not load is a failed check carrying the load error', () => {
  assert.deepEqual(statusItem(summary({ status: 'loadError', errors: 1, message: 'index.yaml: bad indentation' })), {
    text: 'LID: check failed',
    icon: 'warning',
    tone: 'warning',
    tooltip: 'index.yaml: bad indentation'
  })
})

test('a load error without a message still says something', () => {
  assert.equal(statusItem(summary({ status: 'loadError' }))?.tooltip, 'lid-lsp could not load the project.')
})

test('no project hides the item', () => {
  assert.equal(statusItem(summary({ status: 'noProject' })), undefined)
})

test('a summary that is not one is a failed check, never a green one', () => {
  for (const bad of [null, 'checked', {}, { status: 'checked' }, { status: 'checked', errors: '2', warnings: 0 },
    { status: 'checked', errors: -1, warnings: 0 }, { status: 'checked', errors: 1.5, warnings: 0 },
    { status: 'later', errors: 0, warnings: 0 }]) {
    const item = statusItem({ kind: 'summary', summary: bad })
    assert.equal(item?.text, 'LID: check failed', JSON.stringify(bad))
    assert.equal(item?.tooltip, 'lid-lsp sent a check summary this plugin cannot read.', JSON.stringify(bad))
  }
})

test('a missing lid-lsp says how to fix it', () => {
  assert.deepEqual(statusItem({ kind: 'missing' }), {
    text: 'LID: lid-lsp not found',
    icon: 'warning',
    tone: 'warning',
    tooltip: 'Install lid-lsp and make sure it is on PATH, then restart Orca.'
  })
})

test('an lid-lsp without the Navigator protocol is too old', () => {
  assert.deepEqual(statusItem({ kind: 'unsupported' }), {
    text: 'LID: lid-lsp too old',
    icon: 'warning',
    tone: 'warning',
    tooltip: 'This lid-lsp does not support the Navigator; update lid-tooling.'
  })
})

test('a server that could not start or exited carries its reason', () => {
  assert.deepEqual(statusItem({ kind: 'failed', message: 'lid-lsp exited: panicked' }), {
    text: 'LID: check failed',
    icon: 'warning',
    tone: 'warning',
    tooltip: 'lid-lsp exited: panicked'
  })
})
