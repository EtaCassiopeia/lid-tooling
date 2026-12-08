# LID — Linked-Intent Development

> Keep design intent permanently linked to running code.

LID ([Linked-Intent Development](https://github.com/jszmajda/lid)) is a lightweight methodology that connects every requirement to the test that proves it is met. This extension brings full LID tooling into VS Code — no separate installs required.

## Installation

Search **LID** in the VS Code Extensions panel, or:

```
ext install lid-tools.lid
```

The language server (`lid-lsp`) is bundled inside the extension — nothing else to install.

## Features

### Language Server (LSP)

| Feature | How to trigger |
|---|---|
| **Hover** | Point at any `@spec ID` — see the spec text and status |
| **Go to Definition** | `F12` on a `@spec ID` — jump to the spec line |
| **Find References** | `Shift+F12` on a spec definition — list every citation |
| **Rename** | `F2` on a spec ID — atomically renames across the spec file and all `@spec` citations |
| **Completion** | Type `@spec ` — autocomplete from all known spec IDs. In a `*-specs.md` file, type `- [ ] **` — offers the next free spec ID for the file's prefix |
| **Diagnostics** | Every `lidc check` finding, on its file whether open or not, so the problem list matches `lidc check`: index typos and cycles, broken arrow-doc references, orphans, ID and prefix problems, decision-doc problems. Open files are checked as you type for unknown `@spec` references, uncovered specs and status drift. A file that stops the repo loading (say, `index.yaml` no longer parses) shows one `load` error |
| **Citation counts** | A lens above each spec line, e.g. `3 citations · 1 test` or `no citations`, counting code and test citations; click it to list them |
| **Quick fixes** | From the lightbulb: add an unknown `@spec` ID to the spec file whose prefix owns it; mark a cited open spec implemented, or an uncited implemented one open |
| **Index navigation** | In `docs/arrows/index.yaml`: `detail:` paths are links, and segment IDs in `blocks`, `blockedBy`, `children`, `parent`, `merged_into` and `taxonomy` go to their key (F12), list their mentions (Shift+F12) and show the segment's status and spec counts on hover. In arrow docs, the paths under `## References` are links |
| **Outline** | Spec files list their specs, and `index.yaml` its segments with their status, in the Outline view and breadcrumbs |
| **Highlighting** | `@spec`, every cited ID and spec-line markers and IDs, from the server's own parser (semantic tokens) on top of the bundled grammar. Needs semantic highlighting on (`editor.semanticHighlighting.enabled`, which many themes turn on). Customise with `editor.semanticTokenColorCustomizations` (`"*.lidSpec"`) or the existing `textMateRules` scopes |

### Status bar

The `LID` status bar item shows the findings count of the last `lidc check` run by the server (`LID: 2 errors, 2 warnings`, or a check mark when clean), updated on save. Click it to open the Problems panel.

### Intent Navigator

Open the visual segment graph with **LID: Show Intent Navigator** (`Cmd+Shift+P`).

The Navigator reads the project from the language server and sends edits to it, so it needs `lid-lsp` running (the bundled one, or a recent one at `lid.serverPath`).

- **Single-click** a node → read-only detail panel (specs, next/drift, dependencies)
- **Double-click** a node → edit mode: update status, cycle spec status, add specs, edit next/drift prose
- **+ Segment** button → add a new segment via an overlay form; the spec prefix is pre-filled with the uppercased segment ID
- Edits follow `lidc`'s rules and keep `index.yaml`'s comments; a rejected edit shows the server's reason
- Live-reloads whenever the server reloads the project (manual edit, MCP agent write, or navigator edit)

### CLI integration

**LID: Initialize Project** scaffolds a new LID project (`docs/arrows/index.yaml`, first segment stub, `docs/intent/`) in the current workspace.

## Commands

| Command | Description |
|---|---|
| `LID: Show Intent Navigator` | Open the visual segment graph |
| `LID: Initialize Project` | Scaffold a new LID project in the workspace |
| `LID: Restart LID Server` | Restart the language server |
| `LID: Show Output Channel` | Open the LID output panel |

## Configuration

| Setting | Default | Description |
|---|---|---|
| `lid.serverPath` | *(bundled)* | Absolute path to `lid-lsp`. Leave empty to use the bundled binary. |
| `lid.trace.server` | `off` | LSP trace verbosity: `off` / `messages` / `verbose` |

## Related tools

| Tool | Install | Purpose |
|---|---|---|
| `lidc` CLI | `brew install EtaCassiopeia/lid/lid-tooling` | CI hook, `lidc check`, `lidc init` |
| `lid-mcp` server | `brew install EtaCassiopeia/lid/lid-tooling` | MCP server for AI agents (Claude, Cursor) |

See the [repository README](https://github.com/EtaCassiopeia/lid-tooling#readme) for full documentation.

## License

MIT OR Apache-2.0
