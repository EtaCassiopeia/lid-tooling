// Turns one `lidc --json check` run into what the status bar shows.

export type CheckRun =
  /** lidc ran and printed something on stdout (findings do not make it fail). */
  | { kind: 'ran'; stdout: string; stderr: string }
  /** No `lidc` on PATH. */
  | { kind: 'missing' }
  /** lidc could not be started or was killed. */
  | { kind: 'failed'; message: string }

export type StatusItem = {
  text: string
  icon: 'check' | 'warning' | 'error'
  tone: 'success' | 'warning' | 'danger'
  tooltip: string
}

function plural(count: number, noun: string): string {
  return `${count} ${noun}${count === 1 ? '' : 's'}`
}

function firstLine(text: string): string {
  return text.trim().split('\n')[0] ?? ''
}

export function statusItem(run: CheckRun): StatusItem {
  if (run.kind === 'missing') {
    return {
      text: 'LID: lidc not found',
      icon: 'warning',
      tone: 'warning',
      tooltip: 'Install lidc and make sure it is on PATH, then restart Orca.'
    }
  }
  if (run.kind === 'failed') {
    return { text: 'LID: check failed', icon: 'warning', tone: 'warning', tooltip: run.message }
  }

  let errors: number
  let warnings: number
  try {
    const report = JSON.parse(run.stdout) as {
      summary?: { by_severity?: { error?: unknown; warning?: unknown } }
    }
    const bySeverity = report.summary?.by_severity
    if (bySeverity === undefined || bySeverity === null || typeof bySeverity !== 'object') {
      throw new Error('no summary.by_severity')
    }
    errors = count(bySeverity.error)
    warnings = count(bySeverity.warning)
  } catch {
    // Not a report: lidc refused to run (no LID repo, unsupported schema, …) and said why on stderr.
    return {
      text: 'LID: check failed',
      icon: 'warning',
      tone: 'warning',
      tooltip: firstLine(run.stderr) || 'lidc printed no report.'
    }
  }

  if (errors > 0) {
    const text = warnings > 0
      ? `LID: ${plural(errors, 'error')}, ${plural(warnings, 'warning')}`
      : `LID: ${plural(errors, 'error')}`
    return { text, icon: 'error', tone: 'danger', tooltip: 'Press to run lidc check in a terminal.' }
  }
  if (warnings > 0) {
    return {
      text: `LID: ${plural(warnings, 'warning')}`,
      icon: 'warning',
      tone: 'warning',
      tooltip: 'Press to run lidc check in a terminal.'
    }
  }
  return { text: 'LID', icon: 'check', tone: 'success', tooltip: 'lidc check: no findings.' }
}

function count(value: unknown): number {
  if (value === undefined) return 0
  if (typeof value !== 'number' || !Number.isInteger(value) || value < 0) {
    throw new Error('severity count is not a non-negative integer')
  }
  return value
}
