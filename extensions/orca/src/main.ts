// The worker Orca runs (bundled to dist/worker.mjs): core.ts with the real file system and
// the lid-lsp on PATH.
import { spawn } from 'node:child_process'
import * as fs from 'node:fs'
import * as path from 'node:path'
import type { OrcaWorkerApi } from 'orca/worker'
import { activateWith, type Deps, reason, type StartResult } from './core'
import { connectServer } from './server'

/** How many of lid-lsp's last stderr lines to keep, to say why it exited. */
const STDERR_LINES = 20
/** How long a disposed lid-lsp may take to exit before it is killed. */
const EXIT_GRACE_MS = 3_000
/** How long to wait for an exited lid-lsp's last stderr lines before reporting why it stopped. */
const EXIT_REPORT_WAIT_MS = 1_000

const ANSI = /\x1b\[[0-9;]*m/g
/** A `tracing` log line below WARN, e.g. `2026-12-09T15:57:20Z  INFO lid_lsp: …`. */
const ROUTINE = /^\S+\s+(INFO|DEBUG|TRACE)\s/

/**
 * Why lid-lsp stopped, from its last stderr lines: a Rust panic's message, else the last line
 * that is not routine logging. Undefined when stderr says nothing useful.
 */
export function exitReason(lines: readonly string[]): string | undefined {
  const plain = lines.map((line) => line.replace(ANSI, '').trim()).filter((line) => line !== '')
  const panic = plain.findLastIndex((line) => line.includes('panicked at'))
  if (panic >= 0) {
    const message = plain[panic + 1]
    return message === undefined || message.startsWith('note:') ? plain[panic] : `${plain[panic]} ${message}`
  }
  return plain.findLast((line) => !ROUTINE.test(line) && !line.startsWith('note:'))
}

/** Starts `command` (lid-lsp unless a test passes another) in `root` and connects to it. */
export async function startServer(
  root: string,
  command = 'lid-lsp',
  args: readonly string[] = []
): Promise<StartResult> {
  const child = spawn(command, args, {
    cwd: root,
    stdio: ['pipe', 'pipe', 'pipe'],
    // Plain log lines, so the last one can say why it exited.
    env: { ...process.env, NO_COLOR: '1' }
  })

  // Drained continuously: a full stderr pipe would stall the server.
  const stderr: string[] = []
  let partial = ''
  child.stderr.setEncoding('utf8')
  child.stderr.on('data', (chunk: string) => {
    const lines = (partial + chunk).split('\n')
    partial = lines.pop() ?? ''
    stderr.push(...lines)
    stderr.splice(0, stderr.length - STDERR_LINES)
  })
  // A write after the server died fails with EPIPE here; the exit itself is reported through
  // stdout closing, which ends the connection.
  child.stdin.on('error', () => undefined)

  const spawnError = await new Promise<NodeJS.ErrnoException | undefined>((resolve) => {
    child.once('spawn', () => resolve(undefined))
    // Stays registered: a later error (a failed kill) must not crash the worker.
    child.on('error', (error) => resolve(error))
  })
  if (spawnError !== undefined) {
    // spawn reports a missing cwd as ENOENT too; that is not a missing lid-lsp.
    if (spawnError.code === 'ENOENT' && !fs.existsSync(root)) {
      return { kind: 'failed', message: `${root} no longer exists.` }
    }
    if (spawnError.code === 'ENOENT') return { kind: 'missing' }
    return { kind: 'failed', message: spawnError.message }
  }

  const exitMessage = (): string => {
    const why = exitReason([...stderr, partial])
    if (why !== undefined) return `lid-lsp exited: ${why}`
    if (child.exitCode !== null) return `lid-lsp exited with code ${child.exitCode}.`
    if (child.signalCode !== null) return `lid-lsp was stopped by ${child.signalCode}.`
    return 'lid-lsp exited.'
  }

  // stdout can close before the last stderr lines and the exit code arrive; the child's
  // 'close' comes after all of them. Capped, in case a grandchild holds stderr open.
  const exited = new Promise<void>((resolve) => {
    child.once('close', () => resolve())
    child.stdout.once('close', () => setTimeout(resolve, EXIT_REPORT_WAIT_MS).unref())
  })

  const kill = (): void => {
    if (child.exitCode === null && child.signalCode === null) child.kill()
  }

  try {
    const server = await connectServer(child.stdout, child.stdin, root, { exitMessage })
    return {
      kind: 'started',
      server: {
        ...server,
        onClose: (handler) => server.onClose(() => {
          void exited.then(() => handler(exitMessage()))
        }),
        dispose: async () => {
          await server.dispose()
          setTimeout(kill, EXIT_GRACE_MS).unref()
        }
      }
    }
  } catch (error) {
    kill()
    return { kind: 'failed', message: reason(error) }
  }
}

/** The folders of docs/ that lid-core reads, in either schema. */
const PROJECT_FOLDERS: ReadonlySet<string> = new Set(['arrows', 'intent', 'specs', 'llds', 'decisions'])

/**
 * Can a change to `file`, relative to docs/, change the graph or the check? Null when the platform
 * did not say which file changed.
 */
export function affectsProject(file: string | null): boolean {
  if (file === null) return true
  // By folder as well as by .md: a folder rename may name only the folder. The .md rule covers the
  // high-level design and the files an arrow doc lists elsewhere under docs/.
  return PROJECT_FOLDERS.has(file.split(path.sep)[0] ?? '') || file.endsWith('.md')
}

// One recursive watcher on docs/, filtered: the folders may not exist yet in a new project, and
// watching their parent picks them up when they appear.
export function watch(root: string, onChange: () => void, onLost: () => void): { dispose(): void } {
  const watcher = fs.watch(path.join(root, 'docs'), { recursive: true }, (_event, file) => {
    if (affectsProject(file)) onChange()
  })
  // The folder went away (branch switch, rm -rf): hand back, the worker re-arms on its next read.
  watcher.on('error', () => onLost())
  return { dispose: () => watcher.close() }
}

const deps: Deps = {
  debounceMs: 400,
  hasIndex: (root) => fs.existsSync(path.join(root, 'docs', 'arrows', 'index.yaml')),
  isFile: (file) => fs.statSync(file, { throwIfNoEntry: false })?.isFile() === true,
  realpath: (file) => fs.realpathSync(file),
  startServer: (root) => startServer(root),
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
