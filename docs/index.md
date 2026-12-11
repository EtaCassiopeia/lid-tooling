# LID Tooling

LID Tooling keeps a project's design intent linked to the code that implements it. It is the editor, command-line and
agent tooling for [Linked-Intent Development](https://github.com/jszmajda/lid) (LID).

In a LID project, every requirement is a spec line with an ID, such as `AUTH-002`, and lives next to the design it came
from. Tests and code cite the IDs they implement. LID Tooling reads both sides and checks the links between them. You
can walk from a requirement to its tests in your editor, and CI fails when a link breaks.

![The arrow of intent: high-level design, segments, low-level design, EARS specs, then the tests and code that cite them. lid-core reads the links back and checks them.](assets/arrow-of-intent.svg)

## What you get

Your editor
:   [VS Code](vscode.md) and [IntelliJ IDEA](intellij.md) report broken links as you work. You also get hover,
    go-to-definition, find references, rename, completion and quick fixes on spec IDs, plus a check summary in the
    status bar. The [Intent Navigator](navigator.md) draws the project's segments as a graph, and you can edit them
    from there.

Your CI
:   [`lidc check`](cli.md) runs the same [checks](checks.md) as the editor and fails the build when a link breaks.
    `lidc init` sets up a new project, `lidc status` shows how many specs are implemented, and `lidc specs`, `refs`
    and `impact` answer questions about specs, citations and changed files. A baseline lets a project with existing
    findings gate only on new ones, and `lidc fix` applies the editor's marker fixes in bulk.

Your AI coding agents
:   The [`lid-mcp` server](mcp.md) gives agents tools to read the project, add and update segments and specs, and run
    the checks. The [Orca plugin](orca.md) offers it to every agent Orca launches.

![lid-core parses the project and runs the checks. lidc, lid-lsp and lid-mcp are built on it, so the editor, CI and agents all get the same answers.](assets/tools.svg)

## At a glance

A spec line in `docs/intent/auth/auth-specs.md`:

```markdown
- [x] **AUTH-002**: When a session has been idle for 30 minutes, the system shall expire it.
```

A test that cites it:

```rust
// @spec AUTH-002
#[test]
fn idle_session_expires_after_thirty_minutes() { /* ... */ }
```

`lidc check` reports it when that test goes away:

```text
WARNINGS (1)
  docs/intent/auth/auth-specs.md:8  [coverage]
    spec `AUTH-002` is marked [x] (implemented) but no test file cites it
    → cite `AUTH-002` from a test that exercises this requirement: `@spec AUTH-002` in a comment, or `spec_ids` in an eval JSON file
```

[Get started](getting-started.md){ .md-button .md-button--primary }
[How LID fits together](concepts.md){ .md-button }
