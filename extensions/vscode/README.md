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
| **Workspace symbols** | `Cmd+T` / `Ctrl+T` — find any spec by ID |
| **Completion** | Type `@spec ` — autocomplete from all known spec IDs. In a `*-specs.md` file, type `- [ ] **` — offers the next free spec ID for the file's prefix, honouring its `next:` high-water mark. In an arrow doc, a `### ` heading under `## References` offers `HLD`, `LLD`, `EARS`, `Tests` and `Code` |
| **Eval files** | Hover, go to definition, find references and rename also work on the IDs in a JSON eval file's `spec_ids` list |
| **Design docs** | The same four work on the IDs in a design doc's `## Relies on` entries. Rename leaves ranges as written |
| **Diagnostics** | Every `lidc check` finding, on its file whether open or not, so the problem list matches `lidc check`: index typos and cycles, broken arrow-doc references, orphans, ID and prefix problems, decision-doc problems. Open files are checked as you type for unknown `@spec` references, uncovered specs and status drift. A file that stops the repo loading (say, `index.yaml` no longer parses) shows one `load` error |
| **Citation counts** | A lens above each spec line, e.g. `3 citations · 1 test` or `no citations`, counting code and test citations; click it to list them |
| **Quick fixes** | From the lightbulb: add an unknown `@spec` ID to the spec file whose prefix owns it; mark a cited open spec implemented, or an uncited implemented one open |
| **Index navigation** | In `docs/arrows/index.yaml`: `detail:` paths are links, and segment IDs in `blocks`, `blockedBy`, `children`, `parent`, `merged_into` and `taxonomy` go to their key (F12), list their mentions (Shift+F12) and show the segment's status and spec counts on hover. In arrow docs, the paths under `## References` are links |
| **Outline** | Spec files list their specs, and `index.yaml` its segments with their status, in the Outline view and breadcrumbs |
| **Highlighting** | `@spec`, every cited ID and spec-line markers and IDs, from the server's own parser (semantic tokens) on top of the bundled grammar. Needs semantic highlighting on (`editor.semanticHighlighting.enabled`, which many themes turn on). Customise with `editor.semanticTokenColorCustomizations` (`"*.lidSpec"`) or the existing `textMateRules` scopes |

### Status bar

The `LID` status bar item shows the findings of the server's last full check, the same ones `lidc check` reports (`LID: 2 errors, 1 warning, 3 infos`, or a check mark when clean), updated each time the server reloads the project. Click it to open the Problems panel.

### Intent Navigator

Open the visual segment graph with **LID: Show Intent Navigator** (`Cmd+Shift+P`).

The Navigator reads the project from the language server and sends edits to it, so it needs `lid-lsp` running (the bundled one, or a recent one at `lid.serverPath`).

Click a segment for its details, double-click to edit it, right-click to open its documents, and use **+ Segment** to
add one. Edits follow `lidc`'s rules and keep `index.yaml`'s comments. See the
[Intent Navigator documentation](https://etacassiopeia.github.io/lid-tooling/navigator/).

### Initialize a project

**LID: Initialize Project** scaffolds a new LID project (`docs/arrows/index.yaml`, a first segment with its arrow doc, spec file and design doc) in the current workspace. Unlike `lidc init`, it does not write `AGENTS.md` or `CLAUDE.md`.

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
| `lid.serverPath` | *(bundled)* | Absolute path to `lid-lsp`. Leave empty to use the bundled binary, or `lid-lsp` on `PATH` if there is none. |
| `lid.trace.server` | `off` | LSP trace verbosity: `off` / `messages` / `verbose` |

## Related tools

| Tool | Install | Purpose |
|---|---|---|
| `lidc` CLI | `brew install EtaCassiopeia/lid/lid-tooling` | `lidc check` in CI, `lidc init`, `lidc status`, and queries such as `lidc specs`, `lidc refs` and `lidc impact` |
| `lid-mcp` server | the same formula | MCP server for AI coding agents |

Full documentation: [etacassiopeia.github.io/lid-tooling](https://etacassiopeia.github.io/lid-tooling/).

## License

MIT OR Apache-2.0
