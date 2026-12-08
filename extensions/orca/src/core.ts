// The plugin worker's behaviour, with everything that touches the disk or runs
// lidc passed in as `Deps` so it can be tested against Orca's mock host.
import * as path from 'node:path'
import type { OrcaWorkerApi } from 'orca/worker'
import { type CheckRun, statusItem } from './check'

export type Deps = {
  /** How long to wait for a burst of changes to settle before acting on it. */
  debounceMs: number
  /** Does `<root>/docs/arrows/index.yaml` exist? */
  hasIndex(root: string): boolean
  /** Is this an existing regular file? */
  isFile(file: string): boolean
  /** The navigator's GraphPayload for a LID project (JSON). May throw. */
  buildGraph(root: string): unknown
  /** A segment's arrow doc, relative to `docs/arrows/`. */
  detailFile(root: string, segmentId: string): string
  runCheck(root: string): Promise<CheckRun>
  /** Calls `onChange` when index.yaml or anything under docs/intent/ changes, and `onLost` once
   *  if it can no longer watch (the folder went away). Throws when it cannot start. */
  watch(root: string, onChange: () => void, onLost: () => void): { dispose(): void }
}

const STATUS_ID = 'lid-check'

type Workspace = { workspaceId: string; root: string }
type Resolved = { ok: true; workspace: Workspace } | { ok: false; notice: string }

function reason(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

function refuse(message: string): Error {
  return Object.assign(new Error(message), { code: 'invalid_params' })
}

/** `file` relative to `root` with `/` separators, or undefined when it is not inside it. */
export function insideWorkspace(root: string, file: string): string | undefined {
  const relative = path.relative(root, path.resolve(root, file))
  const outside = relative === '..' || relative.startsWith(`..${path.sep}`) || path.isAbsolute(relative)
  if (relative === '' || outside) return undefined
  return relative.split(path.sep).join('/')
}

/** Wires the worker up and returns the function that tears it down. */
export function activateWith(orca: OrcaWorkerApi, deps: Deps): () => void {
  let watching: { root: string; dispose(): void } | undefined
  let stopped = false
  const timers = new Set<ReturnType<typeof setTimeout>>()

  /** Runs `action` once, `debounceMs` after the last call. Failures are logged, never thrown. */
  function debounced(action: () => Promise<void>): () => void {
    let timer: ReturnType<typeof setTimeout> | undefined
    return () => {
      if (stopped) return
      if (timer !== undefined) {
        clearTimeout(timer)
        timers.delete(timer)
      }
      timer = setTimeout(() => {
        timers.delete(timer!)
        timer = undefined
        action().catch((error: unknown) => orca.log(`LID: ${reason(error)}`))
      }, deps.debounceMs)
      timers.add(timer)
    }
  }

  async function resolve(): Promise<Resolved> {
    const context = await orca.host.call('workspace.readContext', {})
    if (context === null || context.workspaceId === undefined) {
      return { ok: false, notice: 'Open a workspace to see its intent graph.' }
    }
    const { workspaces } = await orca.host.call('workspace.list', {})
    const listed = workspaces.find((workspace) => workspace.id === context.workspaceId)
    if (listed === undefined) {
      return { ok: false, notice: 'Orca does not list the focused workspace, so its folder is unknown.' }
    }
    if (listed.hostId !== null && listed.hostId !== 'local') {
      return {
        ok: false,
        notice: `${listed.name} is on ${listed.hostId}. The LID plugin reads files on this computer only.`
      }
    }
    if (!deps.hasIndex(listed.path)) {
      return {
        ok: false,
        notice: `${listed.name} has no docs/arrows/index.yaml. Run \`lidc init\` to start a LID project.`
      }
    }
    return { ok: true, workspace: { workspaceId: context.workspaceId, root: listed.path } }
  }

  function watch(root: string | undefined): void {
    if (watching?.root === root) return
    watching?.dispose()
    watching = undefined
    if (root === undefined || stopped) return
    // A watcher that dies or cannot start leaves `watching` unset, so the next read re-arms it.
    const onLost = (): void => {
      if (watching?.root !== root) return
      watching.dispose()
      watching = undefined
      orca.log(`LID: stopped watching ${root}; the view refreshes when it is next opened.`)
    }
    try {
      watching = { root, dispose: deps.watch(root, onFilesChanged, onLost).dispose }
    } catch (error) {
      orca.log(`LID: cannot watch ${root}: ${reason(error)}`)
    }
  }

  // Checks overlap (lidc can outlast the debounce); only the newest may write the status item.
  let newestCheck = 0

  async function check(): Promise<void> {
    const mine = ++newestCheck
    const superseded = (): boolean => stopped || mine !== newestCheck
    const resolved = await resolve()
    if (superseded()) return
    watch(resolved.ok ? resolved.workspace.root : undefined)
    if (!resolved.ok) {
      await orca.host.call('statusBar.update', { id: STATUS_ID, visible: false })
      return
    }
    let run: CheckRun
    try {
      run = await deps.runCheck(resolved.workspace.root)
    } catch (error) {
      run = { kind: 'failed', message: reason(error) }
    }
    if (superseded()) return
    await orca.host.call('statusBar.update', { id: STATUS_ID, visible: true, ...statusItem(run) })
  }

  const scheduleCheck = debounced(check)
  const onFilesChanged = debounced(async () => {
    orca.panels.post('navigator.changed', { type: 'refresh' })
    await check()
  })

  // The lidc check terminal this worker last opened in each workspace, by id rather than by
  // title: titles are not unique, and Orca lets a plugin close any terminal of the focused
  // workspace, including one the user happened to name "lidc check".
  const checkTerminals = new Map<string, string>()
  let pressQueue: Promise<unknown> = Promise.resolve()

  // Replace the previous check terminal rather than reuse it: it may still be running, or
  // hold text typed at its prompt. Every press ends with a fresh terminal running the check,
  // even when the old one cannot be found or closed (or Orca predates terminal.list).
  const openCheckTerminal = async (workspaceId: string): Promise<void> => {
    const previous = checkTerminals.get(workspaceId)
    if (previous !== undefined) {
      checkTerminals.delete(workspaceId)
      try {
        // A truncated list that leaves it out counts as gone: one extra tab at worst.
        const { terminals } = await orca.host.call('terminal.list', { workspaceId })
        if (terminals.some((terminal) => terminal.id === previous)) {
          await orca.host.call('terminal.close', { terminalId: previous })
        }
      } catch (error) {
        orca.log(`LID: could not replace the lidc check terminal: ${reason(error)}`)
      }
    }
    const { terminalId } = await orca.host.call('terminal.create', {
      workspaceId,
      title: 'lidc check',
      command: 'lidc check'
    })
    checkTerminals.set(workspaceId, terminalId)
    // terminal.create opens it in the background; focus is desktop-only and best effort.
    try {
      await orca.host.call('terminal.focus', { terminalId })
    } catch (error) {
      orca.log(`LID: could not focus the lidc check terminal: ${reason(error)}`)
    }
  }

  const disposables = [
    orca.panels.handle('navigator.state', async () => {
      const resolved = await resolve()
      watch(resolved.ok ? resolved.workspace.root : undefined)
      if (!resolved.ok) return { type: 'notice', message: resolved.notice }
      try {
        // Through JSON: the builder leaves absent fields as `undefined`, which Orca's bridge refuses.
        const payload: unknown = JSON.parse(JSON.stringify(deps.buildGraph(resolved.workspace.root)))
        return { type: 'graph', payload }
      } catch (error) {
        return { type: 'notice', message: `LID: could not read the project: ${reason(error)}` }
      }
    }),

    orca.panels.handle('navigator.open', async (input) => {
      const message = (typeof input === 'object' && input !== null ? input : {}) as {
        type?: unknown
        path?: unknown
        segmentId?: unknown
      }
      const resolved = await resolve()
      if (!resolved.ok) throw refuse(resolved.notice)
      const { workspaceId, root } = resolved.workspace

      let file: string
      if (message.type === 'openFile' && typeof message.path === 'string') {
        file = message.path
      } else if (message.type === 'open' && typeof message.segmentId === 'string') {
        file = path.join(root, 'docs', 'arrows', deps.detailFile(root, message.segmentId))
      } else {
        throw refuse('The LID plugin for Orca cannot edit the project; use lidc or an agent with lid-mcp.')
      }

      const relative = insideWorkspace(root, file)
      if (relative === undefined) throw refuse(`${file} is outside the workspace.`)
      if (!deps.isFile(path.join(root, relative))) throw refuse(`${relative} does not exist.`)
      // editor.open has no line parameter, so a spec opens at the top of its file.
      await orca.host.call('editor.open', { workspaceId, path: relative })
      return null
    }),

    orca.events.on('workspace.changed', () => {
      orca.panels.post('navigator.changed', { type: 'refresh' })
      scheduleCheck()
    }),

    // Observe only: returning nothing lets the save and the tool call go on untouched.
    orca.hooks.on('editor.save.before', () => {
      scheduleCheck()
    }),
    orca.hooks.on('agent.tool.after', () => {
      scheduleCheck()
    }),
    // Chat agents fire no tool hooks; they only report status. Re-check when an agent
    // stops (done, blocked, waiting) rather than on every update while it works.
    orca.events.on('agent.status.changed', (event) => {
      if (event.state !== 'working') scheduleCheck()
    }),

    orca.commands.register('lid.check', () => {
      // One press at a time: two overlapping presses would both find no terminal to
      // replace and open two tabs. A failed press must not stop the next one.
      const run = pressQueue.then(async () => {
        const resolved = await resolve()
        if (!resolved.ok) return resolved.notice
        await openCheckTerminal(resolved.workspace.workspaceId)
        scheduleCheck()
        return 'Running lidc check in a terminal.'
      })
      pressQueue = run.catch(() => undefined)
      return run
    })
  ]

  scheduleCheck()

  return () => {
    stopped = true
    for (const timer of timers) clearTimeout(timer)
    timers.clear()
    watching?.dispose()
    watching = undefined
    for (const disposable of disposables) disposable.dispose()
  }
}
