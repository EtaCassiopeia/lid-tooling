// The worker Orca runs (bundled to dist/worker.mjs): core.ts with the real
// file system, the navigator's graph builder and the lidc on PATH.
import { execFile } from 'node:child_process'
import * as fs from 'node:fs'
import * as path from 'node:path'
import type { OrcaWorkerApi } from 'orca/worker'
import { buildGraphPayload, indexPath, loadIndex } from '../../vscode/src/lib/graph'
import type { CheckRun } from './check'
import { activateWith, type Deps } from './core'

function runCheck(root: string): Promise<CheckRun> {
  return new Promise((resolve) => {
    execFile(
      'lidc',
      ['--json', 'check'],
      { cwd: root, timeout: 60_000, maxBuffer: 64 * 1024 * 1024 },
      (error, stdout, stderr) => {
        const failure = error as (NodeJS.ErrnoException & { killed?: boolean }) | null
        if (failure?.code === 'ENOENT' && !fs.existsSync(root)) {
          // spawn reports a missing cwd as ENOENT too; that is not a missing lidc.
          resolve({ kind: 'failed', message: `${root} no longer exists.` })
        } else if (failure?.code === 'ENOENT') {
          resolve({ kind: 'missing' })
        } else if (failure !== null && (failure.killed === true || typeof failure.code === 'string')) {
          // Killed by the timeout, or it never started (EACCES, …). A numeric exit code is not a
          // failure to run: lidc exits non-zero when it has findings and still prints the report.
          resolve({ kind: 'failed', message: failure.message })
        } else {
          resolve({ kind: 'ran', stdout, stderr })
        }
      }
    )
  })
}

// One recursive watcher on docs/, filtered to arrows/ and intent/: docs/intent/ may not exist yet
// in a new project, and watching its parent picks it up when it appears.
function watch(root: string, onChange: () => void, onLost: () => void): { dispose(): void } {
  const watcher = fs.watch(path.join(root, 'docs'), { recursive: true }, (_event, file) => {
    const top = file === null ? undefined : file.toString().split(path.sep)[0]
    if (top === undefined || top === 'arrows' || top === 'intent') onChange()
  })
  // The folder went away (branch switch, rm -rf): hand back, the worker re-arms on its next read.
  watcher.on('error', () => onLost())
  return { dispose: () => watcher.close() }
}

const deps: Deps = {
  debounceMs: 400,
  hasIndex: (root) => fs.existsSync(indexPath(root)),
  isFile: (file) => fs.statSync(file, { throwIfNoEntry: false })?.isFile() === true,
  buildGraph: (root) => buildGraphPayload(root),
  detailFile: (root, segmentId) => loadIndex(root).arrows?.[segmentId]?.detail ?? `${segmentId}.md`,
  runCheck,
  watch
}

let stop: (() => void) | undefined

export default function activate(orca: OrcaWorkerApi): void {
  stop = activateWith(orca, deps)
}

export function deactivate(): void {
  stop?.()
  stop = undefined
}
