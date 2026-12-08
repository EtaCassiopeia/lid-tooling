import { assert, test } from 'orca/testing'
import { statusItem } from './check'

const report = (bySeverity: unknown) =>
  JSON.stringify({ tool: { name: 'lid-cli' }, summary: { findings: 0, by_severity: bySeverity }, findings: [] })
const ran = (stdout: string, stderr = '') => ({ kind: 'ran' as const, stdout, stderr })

test('no findings is a green LID', () => {
  assert.deepEqual(statusItem(ran(report({}))), {
    text: 'LID',
    icon: 'check',
    tone: 'success',
    tooltip: 'lidc check: no findings.'
  })
})

test('errors win over warnings and both are counted', () => {
  const item = statusItem(ran(report({ error: 2, warning: 1 })))
  assert.equal(item.text, 'LID: 2 errors, 1 warning')
  assert.equal(item.tone, 'danger')
  assert.equal(item.icon, 'error')
})

test('a single error is singular', () => {
  assert.equal(statusItem(ran(report({ error: 1 }))).text, 'LID: 1 error')
})

test('warnings only', () => {
  const item = statusItem(ran(report({ warning: 3 })))
  assert.equal(item.text, 'LID: 3 warnings')
  assert.equal(item.tone, 'warning')
})

test('a missing lidc says how to fix it', () => {
  const item = statusItem({ kind: 'missing' })
  assert.equal(item.text, 'LID: lidc not found')
  assert.equal(item.tone, 'warning')
  assert.match(item.tooltip, /on PATH/)
})

test('output that is not a report is a failed check, never a green one', () => {
  for (const stdout of ['', 'not json', '{}', '{"summary":{}}', report({ error: '2' }), report({ error: -1 }), report(null)]) {
    const item = statusItem(ran(stdout, 'error: discovering a LID repo: no LID repository found\nmore'))
    assert.equal(item.text, 'LID: check failed', stdout)
    assert.equal(item.tone, 'warning', stdout)
    assert.equal(item.tooltip, 'error: discovering a LID repo: no LID repository found', stdout)
  }
})

test('a failed check without stderr still says something', () => {
  assert.equal(statusItem(ran('')).tooltip, 'lidc printed no report.')
})

test('a run that could not start carries its reason', () => {
  assert.deepEqual(statusItem({ kind: 'failed', message: 'spawn EACCES' }), {
    text: 'LID: check failed',
    icon: 'warning',
    tone: 'warning',
    tooltip: 'spawn EACCES'
  })
})
