// Turns what lid-lsp reports (its `lid/checkSummary`, or why it is not running) into what the
// status bar shows.

export type StatusInput =
  /** A `lid/checkSummary` notification's params, as the server sent them. */
  | { kind: 'summary'; summary: unknown }
  /** No `lid-lsp` on PATH. */
  | { kind: 'missing' }
  /** The `lid-lsp` on PATH does not speak the Navigator protocol. */
  | { kind: 'unsupported' }
  /** lid-lsp could not be started, or exited. */
  | { kind: 'failed'; message: string }

export type StatusItem = {
  text: string
  icon: 'check' | 'warning' | 'error'
  tone: 'success' | 'warning' | 'danger'
  tooltip: string
}

const PRESS = 'Press to run lidc check in a terminal.'

function plural(count: number, noun: string): string {
  return `${count} ${noun}${count === 1 ? '' : 's'}`
}

function failed(tooltip: string): StatusItem {
  return { text: 'LID: check failed', icon: 'warning', tone: 'warning', tooltip }
}

type Summary =
  | { status: 'checked'; errors: number; warnings: number }
  | { status: 'loadError'; message: string | undefined }
  | { status: 'noProject' }

function count(value: unknown): number {
  if (typeof value !== 'number' || !Number.isInteger(value) || value < 0) {
    throw new Error('a count is not a non-negative integer')
  }
  return value
}

/** The parts of a `lid/checkSummary` the status item shows. Throws when it is not one. */
function readSummary(value: unknown): Summary {
  if (value === null || typeof value !== 'object') throw new Error('not an object')
  const fields = value as { status?: unknown; errors?: unknown; warnings?: unknown; message?: unknown }
  switch (fields.status) {
    case 'checked':
      return { status: 'checked', errors: count(fields.errors), warnings: count(fields.warnings) }
    case 'loadError':
      return { status: 'loadError', message: typeof fields.message === 'string' ? fields.message : undefined }
    case 'noProject':
      return { status: 'noProject' }
    default:
      throw new Error('unknown status')
  }
}

/** The status item for `input`, or undefined when it should be hidden. */
export function statusItem(input: StatusInput): StatusItem | undefined {
  switch (input.kind) {
    case 'missing':
      return {
        text: 'LID: lid-lsp not found',
        icon: 'warning',
        tone: 'warning',
        tooltip: 'Install lid-lsp and make sure it is on PATH, then restart Orca.'
      }
    case 'unsupported':
      return {
        text: 'LID: lid-lsp too old',
        icon: 'warning',
        tone: 'warning',
        tooltip: 'This lid-lsp does not support the Navigator; update lid-tooling.'
      }
    case 'failed':
      return failed(input.message)
    case 'summary':
      break
  }

  let summary: Summary
  try {
    summary = readSummary(input.summary)
  } catch {
    return failed('lid-lsp sent a check summary this plugin cannot read.')
  }
  if (summary.status === 'noProject') return undefined
  if (summary.status === 'loadError') return failed(summary.message ?? 'lid-lsp could not load the project.')

  const { errors, warnings } = summary
  if (errors > 0) {
    const text = warnings > 0
      ? `LID: ${plural(errors, 'error')}, ${plural(warnings, 'warning')}`
      : `LID: ${plural(errors, 'error')}`
    return { text, icon: 'error', tone: 'danger', tooltip: PRESS }
  }
  if (warnings > 0) {
    return { text: `LID: ${plural(warnings, 'warning')}`, icon: 'warning', tone: 'warning', tooltip: PRESS }
  }
  return { text: 'LID', icon: 'check', tone: 'success', tooltip: 'lidc check: no findings.' }
}
