import * as fs from 'node:fs'
import { fileURLToPath } from 'node:url'
import { assert, test } from 'orca/testing'

// The manifest must ask for exactly the capabilities the worker's host calls and event
// subscriptions need. Whether Orca's mock host enforces them does not matter here.

const read = (relative: string) => fs.readFileSync(fileURLToPath(new URL(relative, import.meta.url)), 'utf8')

/** The capability each host method and event needs, or null for none: docs/orca.md, "What the plugin is allowed to do". */
const NEEDS: Record<string, string | null> = {
  'workspace.readContext': 'workspace:read',
  'workspace.list': 'workspace:read',
  'terminal.list': 'workspace:read',
  'editor.open': 'workspace:write',
  'terminal.focus': 'workspace:write',
  'terminal.create': 'terminal:send',
  'terminal.close': 'terminal:send',
  'agent.tool.after': 'agent:read',
  'agent.status.changed': 'agent:read',
  'statusBar.update': null,
  'workspace.changed': null,
  'editor.save.before': null
}

const matches = (source: string, pattern: RegExp) => [...source.matchAll(pattern)].map((match) => match[1]!)
const core = read('./core.ts')
const calls = matches(core, /host\.call\(\s*'([\w.]+)'/g)
const subscriptions = matches(core, /(?:events|hooks)\.on\(\s*'([\w.]+)'/g)
const used = [...new Set([...calls, ...subscriptions])].sort()

const manifest: { capabilities: { kind: string }[] } = JSON.parse(read('../orca-plugin.json'))
const declared = manifest.capabilities.map((capability) => capability.kind).sort()

test('every host method and event the worker uses has a known capability', () => {
  assert.deepEqual(used, Object.keys(NEEDS).sort())
})

test('every host call and subscription is found by the scan', () => {
  // A call whose method is not a string literal would escape the scan.
  assert.equal(calls.length, matches(core, /(host\.call)\(/g).length)
  assert.equal(subscriptions.length, matches(core, /((?:events|hooks)\.on)\(/g).length)
})

test('the manifest declares every capability the worker needs', () => {
  const missing = used.filter((name) => NEEDS[name] && !declared.includes(NEEDS[name]))
  assert.deepEqual(missing, [])
})

test('the manifest declares no capability the worker does not need', () => {
  const needed = new Set(used.map((name) => NEEDS[name]))
  assert.deepEqual(declared.filter((capability) => !needed.has(capability)), [])
})
