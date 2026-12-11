# Checks

`lid-core` runs fourteen checks over a project. You get the same findings from every tool: `lidc check` in CI, the
Problems panel and status bar in your editor, `lid_check` for agents, and the status item in Orca. This page lists each
check, what it verifies and how to fix what it reports.

## Severities

| Severity | Meaning | Fails `lidc check`? |
|----------|---------|---------------------|
| **error** | A link is broken: a path, an ID or a reference points at nothing, or the segment graph has a cycle | Yes |
| **warning** | The project is consistent, but a claim in it is out of date or incomplete | Only with `--fail-on warning` |
| **info** | A hint about structure | Only with `--fail-on info` |

`lidc check` exits with status 1 when any finding is at or above `--fail-on`, which defaults to `error`. A project that
cannot be loaded at all is not a finding. It stops the run with status 2: an `index.yaml` that is not valid YAML, that
has the wrong shape (a field of the wrong type, an invalid segment ID, a segment without `detail:`, no
`schema_version`), or whose `schema_version` is not `2`. The error names the line. An unknown or missing segment status
and a malformed taxonomy cluster do not stop the run: the index loads and `schema` reports them, as it does an
unusable [`settings`](project-layout.md#settings) entry. See
[Exit codes](cli.md).

## All checks

| ID | Severity | What it verifies |
|----|----------|------------------|
| [`schema`](#schema) | error | Every segment named in `index.yaml` exists, and every `detail:` path is an arrow doc |
| [`dag`](#dag) | error | The `blocks` graph has no cycles |
| [`reference-coherence`](#reference-coherence) | error | Every path under an arrow doc's `## References` exists |
| [`implementing-artifacts`](#implementing-artifacts) | error | Every path in a spec file's `**Implementing artifacts**:` list exists |
| [`spec-id-format`](#spec-id-format) | error, warning | Spec lines are well formed, IDs are unique, and IDs carry the file's prefix |
| [`reverse-orphan`](#reverse-orphan) | error | Every spec cited from tests or code is defined |
| [`coverage`](#coverage) | warning | Every implemented `[x]` spec is cited by a test |
| [`spec-status-counts`](#spec-status-counts) | warning | No open `[ ]` or deferred `[D]` spec is cited by tests or code |
| [`orphan`](#orphan) | warning | Every design doc and spec file is referenced from an arrow doc |
| [`lld-decisions`](#lld-decisions) | warning, info | Every design doc records its decisions |
| [`decisions-structure`](#decisions-structure) | warning | Decision docs have a title, belong to a segment and cite no specs |
| [`path-coherent-prefix`](#path-coherent-prefix) | warning | A spec file's declared prefix matches its design doc's `prefix:`, or its folder path when the design doc declares none |
| [`misplaced-ears`](#misplaced-ears) | warning | Spec lines live in spec files, not in design docs |
| [`arrow-doc-structure`](#arrow-doc-structure) | info | `## References` subsections have names the tools recognise |

Run a subset with `lidc check --only coverage,reverse-orphan`, or pass `checks` to the `lid_check` MCP tool.

## What each check guards

Each check watches one part of the project. Intent flows down from `index.yaml` to the spec files, and tests and code
point back at the specs they cite.

```mermaid
flowchart TB
    subgraph IDX["index.yaml: segments and their edges"]
        direction LR
        schema:::err ~~~ dag:::err
    end
    subgraph ARW["arrow docs: each segment's references"]
        direction LR
        reference-coherence:::err ~~~ orphan:::warn ~~~ arrow-doc-structure:::info
    end
    subgraph LLD["design docs and decision docs"]
        direction LR
        lld-decisions:::warn ~~~ decisions-structure:::warn ~~~ misplaced-ears:::warn
    end
    subgraph SPC["spec files"]
        direction LR
        spec-id-format:::err ~~~ implementing-artifacts:::err ~~~ path-coherent-prefix:::warn
    end
    subgraph CIT["tests and code"]
        direction LR
        reverse-orphan:::err ~~~ coverage:::warn ~~~ spec-status-counts:::warn
    end
    IDX --> ARW --> LLD --> SPC
    CIT -- "cite with @spec" --> SPC

    classDef err stroke:#d32f2f,stroke-width:2px
    classDef warn stroke:#f59e0b,stroke-width:2px
    classDef info stroke:#94a3b8,stroke-width:2px,stroke-dasharray:4 3
```

A red outline is a check whose most severe finding is an error, amber a warning, and dashed grey an info.

## The segment graph

### `schema`

Every segment named in `blocks`, `blockedBy`, `children`, `parent`, `merged_into` or `taxonomy` must exist in
`arrows`, and every `detail:` path must point at an arrow doc under `docs/arrows/`. A `MERGED` segment needs a
`merged_into` (error). `merged_into` on a segment that is not `MERGED` is a warning. A missing or unknown
`status` loads as `UNMAPPED`, and a `taxonomy` cluster that is neither a list of segment names nor `standalone` is
ignored; each is reported here (error) instead of stopping the load, as is a `settings` entry
that cannot be used.

**Fix:** correct the segment name, path, status or cluster, or add the missing segment.

#### Entries the loader repaired

Statuses are upper case, so `ok` is unknown. A `standalone` cluster is a single segment named like the cluster; one whose
name is not a valid segment ID is ignored too. An empty cluster (`core:`) is an empty list, not a finding.

A `detail:` path is resolved against `docs/arrows/` and only has to exist, so it may point into the intent tree
(`../intent/auth/auth-design.md`).

### `dag`

The `blocks` edges must not form a cycle, and a segment must not block itself. Each cycle is reported once, with the
segments in it.

**Fix:** remove one of the `blocks` edges in the cycle. Usually one of them should be a `children` relation instead.

## Links between documents

### `reference-coherence`

Every path listed under an arrow doc's `## References` (`### HLD`, `### LLD`, `### EARS`, `### Tests`, `### Code`)
must exist. For `path.md §Section`, only the path is checked.

**Fix:** correct the path, or delete the bullet if the file is gone.

### `implementing-artifacts`

A spec file can list the files that implement it under `**Implementing artifacts**:`. Each of those paths must exist.

### `orphan`

Every design doc (`*-design.md`) and spec file (`*-specs.md`) under `docs/intent/` must be listed under some arrow
doc's `## References`. Otherwise nothing leads to it.

**Fix:** add the file to its segment's arrow doc, under `### LLD` or `### EARS`.

#### Files that are not orphans

A file listed under `unmapped` in `index.yaml` is not reported, and neither is a design doc that a segment's `detail:`
points at.

### `arrow-doc-structure`

The tools recognise a `###` subsection under `## References` by its first word: `HLD`, `LLD`, `EARS`, `Tests` or
`Code`. A heading such as `### Tests / Evals` is fine. A heading with an unknown first word, or one that names two
sections, is reported, and its paths do not count for anything.

## Spec lines

### `spec-id-format`

- **Error:** a line that looks like a spec but does not match the exact form, such as an indented line, `- [X]` or
  `**AUTH-004:**` with the colon inside the bold. Such a line is not loaded, so without this check it would silently
  vanish.
- **Error:** the same ID defined twice in the project.
- **Warning:** an ID that does not start with the `prefix:` declared at the top of its spec file.

The exact form is in [Project layout](project-layout.md).

#### Other `spec-id-format` findings

- **Error:** a line in the exact form whose ID is not a valid spec ID, such as `**CORE-ABC**` with no digit. It is not
  loaded either.
- **Warning:** an ID that belongs to another spec file. An ID belongs to the file whose effective prefix is the longest
  one it starts with, so `TASK-TRACKER-001` in a `TASK` file is reported when a `TASK-TRACKER` file exists. See
  [Prefix](project-layout.md#prefix).

### `path-coherent-prefix`

A spec file's declared `prefix:` should match the prefix its folder implies: `AUTH` for `docs/intent/auth/`, and
`PAYMENT-GATEWAY` for `docs/intent/payment/gateway/`.

**Fix:** change the `prefix:`, or move the file to the folder that matches it.

#### When the design doc declares a prefix

When a design doc in the same folder declares `prefix:`, as LID 1.4's template does, the spec file's `prefix:` is
compared with that instead of the folder path. A spec file without `prefix:` is not checked.

### `misplaced-ears`

Spec lines in a design doc (`*-design.md`) or in `docs/high-level-design.md` are reported. Spec lines are only
loaded from spec files, so these are invisible to every other check.

**Fix:** move the lines to the segment's `-specs.md` file.

## Citations

### `reverse-orphan`

Every spec ID cited from a test or code file must be defined in a spec file. Citations in other files, such as
Markdown notes, are not checked.

**Fix:** add the spec, correct the ID, or delete the citation. In your editor, the quick fix adds the ID to the spec
file that owns its prefix.

### `coverage`

Every spec marked `[x]` must be cited by at least one **test**. A citation from code alone does not count, because it
shows where a spec is implemented, not that it works.

**Fix:** cite the spec from a test that exercises it. If it is not implemented after all, mark it `[ ]`. The editor
offers that quick fix when nothing cites the spec.

### `spec-status-counts`

An open `[ ]` or deferred `[D]` spec that tests or code already cite is probably implemented, and its marker is out of
date.

**Fix:** mark it `[x]` (the editor's quick fix), or remove the citations.

## Design and decisions

### `lld-decisions`

A design doc should have a `## Decisions & Alternatives` table with at least one row (warning). A table with only
its header row, as `lidc init` scaffolds it, is an info instead, so a fresh project passes `--fail-on warning`. A
segment with a non-empty `decisions/` folder is exempt. When more than half the rows are marked `[inferred]`, an info
says so: the decisions were reconstructed from the code, not recorded when they were made.

### `decisions-structure`

A decision doc, in `docs/decisions/` or `docs/intent/<segment>/decisions/`, must have an H1 title, its folder must be a
segment that exists, and it must not cite specs with `@spec`.
