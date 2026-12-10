# Architecture

This page is for people who want to know how the tools work, or who want to build a client of their own. You don't need
it to use them.

![lid-core parses the project and runs the checks. lidc, lid-lsp and lid-mcp are built on it, so the editor, CI and agents all get the same answers.](assets/tools.svg)

## One core, three binaries

Everything that understands a LID project lives in one Rust library, `lid-core`. The three binaries are thin layers
over it, each speaking a different protocol:

| Crate | Kind | Speaks | Used by |
|-------|------|--------|---------|
| `lid-core` | library | Rust API | the three binaries |
| `lid-cli` | binary `lidc` | command line, text or JSON | people, CI, scripts, the IntelliJ plugin's **Initialize** action |
| `lid-lsp` | binary | Language Server Protocol over stdio, plus the Navigator protocol | VS Code, IntelliJ IDEA (through LSP4IJ), Orca |
| `lid-mcp` | binary | Model Context Protocol over stdio | AI coding agents |

`lid-core` does four things:

- **Discover and parse** the project: find `docs/arrows/index.yaml` by walking up from a directory, then load
  segments, arrow docs, design docs, spec files, decision docs and every citation in the source tree, respecting
  `.gitignore` and `.ignore`.
- **Check** it: the fourteen [checks](checks.md), each a function from the loaded project to a list of findings.
- **Build the graph** that the [Intent Navigator](navigator.md) draws.
- **Edit** it: add segments and specs, change statuses and notes. Every edit is validated first, and `index.yaml` is
  rewritten in place so that its comments and formatting survive.

Because the editor, CI and agents all call the same functions, a finding in one shows up in the others. An edit made
in the Navigator follows the same rules as one made through `lid-mcp`.

```mermaid
graph TB
  subgraph clients[Clients]
    vscode[VS Code extension]
    ij[IntelliJ plugin]
    orca[Orca plugin]
    agent[AI coding agent]
    ci[CI / terminal]
  end
  subgraph bins[Binaries]
    lsp[lid-lsp]
    mcp[lid-mcp]
    lidc[lidc]
  end
  core[(lid-core)]
  files[(docs/ and source tree)]
  vscode -- LSP --> lsp
  ij -- LSP via LSP4IJ --> lsp
  orca -- LSP --> lsp
  orca -. offers .-> mcp
  agent -- MCP --> mcp
  ci --> lidc
  ij -. Initialize .-> lidc
  lsp --> core
  mcp --> core
  lidc --> core
  core --> files
```

## lid-lsp

`lid-lsp` loads the project as soon as the client sends `initialized`, before any file is opened. From then on it keeps
one loaded snapshot of the project.

**Reloading.** The snapshot is rebuilt when a file is saved, and when the client reports a change to a watched file.
`lid-lsp` asks the client to watch `**/*.md`, `**/index.yaml` and source files in Rust, TypeScript, JavaScript,
Python, Go, Java and Scala. Bursts of changes are debounced: the reload runs 300 ms after the last one. Each reload
runs every check and publishes the findings per file, for open and closed files alike. Open buffers are also checked as
you type, for unknown citations, uncovered specs and out-of-date markers.

**Language features.** Hover, go-to-definition, find references, rename, completion, workspace symbols, code lenses
with citation counts, quick fixes, document links, outline symbols and semantic highlighting all work on spec IDs, in
specs, in `@spec` comments and in JSON `spec_ids`.

**The Navigator protocol.** On top of LSP, `lid-lsp` serves the Intent Navigator. A server that supports it
advertises `capabilities.experimental.lidNavigator.version = 1`.

| Message | Direction | Purpose |
|---------|-----------|---------|
| `lid/graph` | request, client → server | Returns the graph: nodes with status, spec counts and files; `blocks` and `child` edges; clusters |
| `workspace/executeCommand` | request, client → server | One of `lid.navigator.addSegment`, `updateSegment`, `removeConnection`, `addSpec`, `setSpecStatus`, each taking one object argument and returning `{ message }` |
| `lid/graphChanged` | notification, server → client | Sent after every reload; the client asks for the graph again |
| `lid/checkSummary` | notification, server → client | The counts of errors, warnings and infos, per file and in total, for a status bar. Sent only when the client passes `initializationOptions.checkSummary: true`, and only when the counts change |

The page itself, `extensions/navigator-ui`, is built once and hosted by every editor. The host only relays messages
between the page and `lid-lsp`, and only lets `lid/graph` and `workspace/executeCommand` through. Any editor that can
show a web page and talk to a language server can host it. `extensions/navigator-ui/README.md` describes the bridge.

## lid-mcp

`lid-mcp` exposes the project to agents as [18 MCP tools](mcp.md): read the status, segments, specs and decisions,
search, find citations, run the checks, and add or update segments and specs.

It loads a project the first time a tool names it, and keeps that snapshot for the life of the process. It reloads
only after one of its own write tools. If an agent edits files directly, `lid_check` keeps answering from the old
snapshot until the server restarts. [MCP server](mcp.md) has the details.

## The editor plugins

The plugins are deliberately thin. Each starts `lid-lsp`, passes `checkSummary: true` to get a status bar, and hosts
the Navigator page.

| Plugin | Finds `lid-lsp` | Adds |
|--------|-----------------|------|
| [VS Code](vscode.md) | `lid.serverPath`, then the binary bundled in the VSIX, then `PATH` | TextMate grammars for `@spec` and spec lines, the **Initialize Project** command |
| [IntelliJ IDEA](intellij.md) | `lid.serverPath`, then `server/lid-lsp-<target>` in the plugin, then `PATH` | A status bar widget with a findings popup, a structure view for spec files, the **Initialize LID Project** action (runs `lidc init`) |
| [Orca](orca.md) | `PATH` | Offers `lid-mcp` to every agent; a status item that opens `lidc check` in a terminal |

## Repository layout

```text
crates/
  lid-core/        parsing, checks, graph, edits
  lid-cli/         lidc
  lid-lsp/         the language server and the Navigator protocol
  lid-mcp/         the MCP server
extensions/
  navigator-ui/    the Navigator page, shared by every host
  vscode/          the VS Code extension
  intellij/        the IntelliJ plugin
  orca/            the Orca plugin
  test-fixtures/   a small LID project used by the extension tests
docs/              this site
```

[Development](contributing.md) covers building, testing and releasing.
