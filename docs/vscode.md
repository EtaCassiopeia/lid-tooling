---
title: VS Code Extension
nav_order: 3
---

# VS Code Extension

{: .no_toc }

## Table of contents
{: .no_toc .text-delta }

1. TOC
{:toc}

---

The extension auto-activates in any workspace containing `docs/arrows/index.yaml`.

Install from the [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=lid-tools.lid) — see [Installation]({{ site.baseurl }}/installation#vs-code-extension) for all methods.

---

## Language server features

| Feature | Trigger |
|---------|---------|
| **Hover** | Point at `@spec ID` — shows spec text and status |
| **Go to Definition** | `F12` on `@spec ID` — jumps to the spec line |
| **Find References** | `Shift+F12` on a spec definition — lists every citation |
| **Rename** | `F2` on a spec ID — renames across the spec file and all `@spec` citations |
| **Completion** | Type `@spec ` — autocompletes from all known IDs. In a `*-specs.md` file, type `- [ ] **` — offers the next free spec ID for the file's prefix |
| **Diagnostics** | Every `lidc check` finding, on its file whether open or not, so the problem list matches `lidc check`: index typos and cycles, broken arrow-doc references, orphans, ID and prefix problems, decision-doc problems. Open files are checked as you type for unknown `@spec` references, uncovered specs and status drift. A file that stops the repo loading (say, `index.yaml` no longer parses) shows one `load` error |
| **Citation counts** | A lens above each spec line, e.g. `3 citations · 1 test` or `no citations`, counting code and test citations; click it to list them |
| **Quick fixes** | From the lightbulb: add an unknown `@spec` ID to the spec file whose prefix owns it; mark a cited open spec implemented, or an uncited implemented one open |
| **Index navigation** | In `docs/arrows/index.yaml`: `detail:` paths are links, and segment IDs in `blocks`, `blockedBy`, `children`, `parent`, `merged_into` and `taxonomy` go to their key (F12), list their mentions (Shift+F12) and show the segment's status and spec counts on hover. In arrow docs, the paths under `## References` are links |
| **Outline** | Spec files list their specs, and `index.yaml` its segments with their status, in the Outline view and breadcrumbs |
| **Highlighting** | `@spec`, every cited ID and spec-line markers and IDs, from the server's own parser (semantic tokens) on top of the bundled grammar. Needs semantic highlighting on (`editor.semanticHighlighting.enabled`, which many themes turn on). Customise with `editor.semanticTokenColorCustomizations` (`"*.lidSpec"`) or the existing `textMateRules` scopes |

---

## Status bar

The `LID` item on the right of the status bar shows the result of the server's last full check, the same findings `lidc check` reports: `LID: 2 errors, 2 warnings` after an error icon, or a check mark and `LID` when there are none. It changes when you save, not while you type, so it says whether the files on disk pass. A project that fails to load shows `LID: load error`, with the error in the tooltip. Click it to open the Problems panel, which lists every finding by file. While the server is starting, stopped or failed, the item says so and a click opens the LID output channel.

---

## Intent Navigator

Open with **LID: Show Intent Navigator** (`Cmd+Shift+P`).

- **Single-click** a segment node → read-only detail panel (status, specs, dependencies, next/drift prose)
- **Double-click** a segment node → edit mode: update status, cycle spec status, edit next/drift
- **`+ Segment`** button → add a new segment via overlay form; scaffolds `index.yaml` entry, arrow doc stub, and intent files (`*-specs.md` with `prefix:` frontmatter, `*-design.md`); the Spec Prefix field is pre-filled by majority-namespace inference and updates live as you type the segment ID
- **`+ Add spec`** → append a spec line directly from the panel
- Live-reloads on any file change — whether from the navigator, a manual edit, or an MCP agent write

---

## Commands

| Command | Description |
|---------|-------------|
| `LID: Show Intent Navigator` | Open the visual segment graph |
| `LID: Initialize Project` | Scaffold a new LID project in the workspace |
| `LID: Restart LID Server` | Restart the language server |
| `LID: Show Output Channel` | Open the LID output panel |

---

## Settings

| Setting | Default | Description |
|---------|---------|-------------|
| `lid.serverPath` | *(bundled)* | Override path to `lid-lsp` binary |
| `lid.trace.server` | `off` | LSP trace verbosity: `off` / `messages` / `verbose` |
