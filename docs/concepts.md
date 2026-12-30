# How LID fits together

Linked-Intent Development (LID) is a way to keep the reasons for code next to the code. You know what code does by
reading it. LID keeps a record of why it exists and of what it was meant to do, and checks that the record still
matches the code.

This page explains the ideas the tools are built on. [Project layout](project-layout.md) has the exact file formats.
The methodology itself is described at [github.com/jszmajda/lid](https://github.com/jszmajda/lid).

## The arrow of intent

Intent flows in one direction, from the broadest reason to the line of code:

![The arrow of intent: high-level design, segments, low-level design, EARS specs, then the tests and code that cite them. lid-core reads the links back and checks them.](assets/arrow-of-intent.svg)

| Stage | Question it answers | Where it lives |
|-------|---------------------|----------------|
| **HLD**, the high-level design | What is the system, and why does it exist? | `docs/high-level-design.md` |
| **Segments** | What are its parts, how far along is each, and which depends on which? | `docs/arrows/index.yaml`, one arrow doc per segment |
| **LLD**, the low-level design | How is one segment designed, and what was decided along the way? | `docs/intent/<segment>/<segment>-design.md` |
| **EARS specs** | What exactly must it do, one testable sentence at a time? | `docs/intent/<segment>/<segment>-specs.md` |
| **Tests and code** | Which test proves a spec, and which code implements it? | your source tree, citing spec IDs |

Each stage links to the next. LID Tooling reads the links back the other way and checks every one of them. That gives
you two things:

Navigation
:   From any spec you can reach its design and the tests and code that cite it. From any citation you can reach the
    spec. In your editor that is hover, go-to-definition and find references.

Attestation
:   Every link can be checked mechanically. A spec marked implemented with no test, a citation of a spec that does not
    exist, a design doc nothing refers to: `lidc check` finds each of these, in CI as well as in your editor.

## Segments

A segment is one part of the system: a feature, a service, a layer. `docs/arrows/index.yaml` lists the segments, and
for each one gives:

- its **status**, from `UNMAPPED` (nothing written yet) to `OK` (designed, specified and verified);
- its **arrow doc**, which says what the segment is and lists the paths of its design, specs, tests and code under
  `## References`;
- how it relates to other segments: what it **blocks** and is **blockedBy**, and its **parent** and **children**.

Segments can also be grouped into named **taxonomy** clusters, which only organise the index.

A segment status the tools do not know, or a missing one, does not stop them: the segment is read as `UNMAPPED` and
`lidc check` reports the entry.

```yaml
schema_version: 2
arrows:
  auth:
    status: OK
    detail: auth/overview.md
    blocks: [billing]
  billing:
    status: MAPPED
    detail: billing/overview.md
```

In a project whose design docs say what they rely on ([`## Relies on`](project-layout.md#relies-on), LID 1.5.0), `blocks`
and `blockedBy` are derived from those entries. Otherwise you keep them by hand.

`blocks` edges form a graph, and it must have no cycles. The [Intent Navigator](navigator.md) draws it:

```mermaid
graph LR
  platform["platform · AUDITED"] -.child.-> auth["auth · OK"]
  platform -.child.-> api["api · PARTIAL"]
  auth -->|blocks| billing["billing · MAPPED"]
  api -->|blocks| billing
```

## EARS specs

Specs are written in EARS (Easy Approach to Requirements Syntax): short sentences with a fixed shape, each one a
single requirement that a test can prove.

| Pattern | Shape | Example |
|---------|-------|---------|
| Ubiquitous | The system shall … | The system shall store passwords as salted hashes. |
| Event-driven | When …, the system shall … | When a session has been idle for 30 minutes, the system shall expire it. |
| State-driven | While …, the system shall … | While an account is locked, the system shall reject logins. |
| Optional feature | Where …, the system shall … | Where two-factor login is enabled, the system shall ask for a one-time code. |
| Unwanted behaviour | If …, then the system shall … | If a token signature is invalid, then the system shall reject the request. |

Each spec line has a stable ID, such as `AUTH-002`, and a status marker:

```markdown
- [x] **AUTH-002**: When a session has been idle for 30 minutes, the system shall expire it.
```

```mermaid
stateDiagram-v2
  direction LR
  open: [ ] open
  implemented: [x] implemented
  deferred: [D] deferred
  [*] --> open
  open --> implemented: a test proves it
  open --> deferred: not now
  deferred --> open
  implemented --> open: nothing cites it any more
```

The marker is a claim, and the checks hold you to it:

- an **implemented** spec needs at least one test that cites it;
- an **open** or **deferred** spec should not be cited by tests or code yet. If it is, the marker is out of date.

## Citations

Tests and code cite the specs they implement by ID, in a comment:

```python
# @spec AUTH-002
def test_idle_session_expires():
    ...
```

Eval files in JSON cite them in a `spec_ids` field instead. A citation from a **test** is evidence that a spec is
implemented. A citation from **code** shows where it is implemented, but does not prove it.
[Project layout](project-layout.md) lists the comment syntax for each language, and the rules that decide which files
are tests.

## Where the checks run

The checks live in one Rust library, `lid-core`, so every tool gives the same answer:

| Where | Tool | When |
|-------|------|------|
| Your editor | [VS Code](vscode.md), [IntelliJ IDEA](intellij.md), through `lid-lsp` | As you type, and on save |
| CI and the terminal | [`lidc check`](cli.md) | On every push or pull request |
| AI coding agents | [`lid-mcp`](mcp.md)'s `lid_check` tool | Whenever the agent asks |
| Orca | the [Orca plugin](orca.md)'s status item | When an agent finishes a turn, and on save |

[Checks](checks.md) lists them all. [Architecture](architecture.md) shows how the tools are built.
