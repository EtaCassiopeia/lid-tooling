# Getting started

This page takes you from an empty folder to a checked LID project in about ten minutes: one segment, three specs, a
test that cites them, and `lidc check` reporting what is missing. Each step shows the real output of `lidc` 0.4.

## 1. Install

You need `lidc` on your `PATH`. Your editor's extension is optional, but recommended.

=== "Homebrew (macOS, Linux)"

    ```sh
    brew tap EtaCassiopeia/lid
    brew install lid-tooling
    ```

=== "Script (macOS, Linux)"

    ```sh
    curl -fsSL https://raw.githubusercontent.com/EtaCassiopeia/lid-tooling/main/install.sh | bash
    ```

=== "Windows"

    ```powershell
    irm https://raw.githubusercontent.com/EtaCassiopeia/lid-tooling/main/install.ps1 | iex
    ```

Then install the [VS Code extension](vscode.md) or the [IntelliJ plugin](intellij.md) from your editor's marketplace.
[Installation](installation.md) has every other option.

## 2. Create a project

Run `lidc init` at the root of your repository. `--segment` names the first segment, the part of the system you are
describing; it defaults to `core`.

```sh
lidc init --segment auth
```

```text
Initialized LID project at /home/you/demo

Created:
  docs/arrows/index.yaml               schema v2, segment 'auth'
  docs/arrows/auth/overview.md             stub arrow document
  docs/intent/auth/auth-specs.md
  docs/intent/auth/auth-design.md
  AGENTS.md                            LID v1.4.7 instruction file
  CLAUDE.md                            symlink → AGENTS.md

Next:
  edit AGENTS.md                    add project context above the LID block
  lidc check                        verify coherence
  lidc status                       segment and spec summary
```

| File | What it is for |
|------|----------------|
| `docs/arrows/index.yaml` | The list of segments, their status and how they depend on each other |
| `docs/arrows/auth/overview.md` | The segment's arrow doc: what it is, and links to its design, specs, tests and code |
| `docs/intent/auth/auth-design.md` | The low-level design (LLD) of the segment |
| `docs/intent/auth/auth-specs.md` | The segment's spec lines |
| `AGENTS.md`, `CLAUDE.md` | Instructions that tell coding agents how to work in a LID project |

[Concepts](concepts.md) explains how these fit together, and [Project layout](project-layout.md) describes every
field.

## 3. Write specs

Spec lines are [EARS](concepts.md#ears-specs) requirements with an ID and a status marker. Add three to
`docs/intent/auth/auth-specs.md`:

```markdown
- [x] **AUTH-001**: When a user submits a valid password, the system shall start a session.
- [x] **AUTH-002**: When a session has been idle for 30 minutes, the system shall expire it.
- [ ] **AUTH-003**: Where two-factor login is enabled, the system shall ask for a one-time code.
```

`[x]` means implemented, `[ ]` open and `[D]` deferred. The file starts with `prefix: AUTH`, so every ID in it starts
with `AUTH-`.

## 4. Cite them

Mark the code and the tests that implement a spec with an `@spec` comment:

```rust title="src/session.rs"
// @spec AUTH-001
pub fn login() { /* ... */ }
```

```rust title="tests/session.rs"
// @spec AUTH-001, AUTH-009
#[test]
fn valid_password_starts_a_session() { /* ... */ }
```

A file under `tests/`, or named like `session.test.ts` or `test_session.py`, counts as a test. [Citing
specs](project-layout.md#citations) covers every language's comment syntax, and the `spec_ids` field that eval JSON files use.

## 5. Check

```sh
lidc check
```

```text
ERRORS (1)
  tests/session.rs:1  [reverse-orphan]
    `AUTH-009` is cited here but is not defined in any spec file
    → either add `AUTH-009` to a spec file, delete the citation, or alias it to an existing spec

WARNINGS (2)
  docs/intent/auth/auth-specs.md:8  [coverage]
    spec `AUTH-002` is marked [x] (implemented) but no test file cites it
    → cite `AUTH-002` from a test that exercises this requirement: `@spec AUTH-002` in a comment, or `spec_ids` in an eval JSON file
  docs/intent/auth/auth-design.md  [lld-decisions]
    LLD `docs/intent/auth/auth-design.md` has no `## Decisions & Alternatives` rows
    → add a `## Decisions & Alternatives` table with rows recording the key design choices

3 finding(s)
```

Three things need fixing:

- The test cites `AUTH-009`, which no spec defines. That is an **error**, and `lidc check` exits with status 1.
- `AUTH-002` says it is implemented, but no test proves it. That is a **warning**. On its own it would not fail the
  build, unless you run `lidc check --fail-on warning`.
- The design doc records no decisions yet. Also a **warning**.

To fix them, delete `AUTH-009` from the test, add a test that cites `AUTH-002`, and give the design doc a decisions
table:

```markdown title="docs/intent/auth/auth-design.md"
## Decisions & Alternatives

| Decision | Chosen | Alternatives | Why |
|----------|--------|--------------|-----|
| Session storage | Server-side, keyed by an opaque token | Signed cookies | Sessions can be revoked at once |
```

!!! note
    `lidc init` writes the heading as `## Decisions`, but the check reads `## Decisions & Alternatives`, so rename it
    when you add the table
    ([#166](https://github.com/EtaCassiopeia/lid-tooling/issues/166)).

```text
$ lidc check
no findings
```

Every check and what it verifies is listed in [Checks](checks.md).

## 6. See the summary

```sh
lidc status
```

```text
LID repo: /home/you/demo   schema v2

Segments   1 total
  UNMAPPED     1

Specs      3 total
  [x] 2 implemented   [ ] 1 open   [D] 0 deferred   (66 % covered)

Drift       0 segments have drift notes
Next        0 segments have active next-work entries

Run `lidc check` for full coherence findings.
```

The segment is still `UNMAPPED`. Set its `status` in `docs/arrows/index.yaml` as the work moves on;
[Segment statuses](project-layout.md#segment-statuses) lists them all.

## Next steps

- **In your editor**, the same findings appear as you type. Hover over `@spec AUTH-001` to read the spec, press F12 to
  jump to it, and open the [Intent Navigator](navigator.md) to see and edit the segments as a graph.
- **In CI**, run `lidc check` on every pull request. [Using lidc in CI](cli.md) has a GitHub Actions example.
- **With agents**, add the [`lid-mcp` server](mcp.md) to your agent's configuration, so it can read the specs and run
  the checks itself.
