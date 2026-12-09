---
title: CLI Reference
nav_order: 5
---

# `lidc` CLI Reference

{: .no_toc }

## Table of contents
{: .no_toc .text-delta }

1. TOC
{:toc}

---

```
lidc [--root <path>] [--json] <command>
```

---

## Commands

| Command | Description |
|---------|-------------|
| `lidc init [--segment NAME] [--spec-prefix PREFIX]` | Scaffold a new LID project — creates `index.yaml`, arrow doc, intent stubs, `AGENTS.md`, and `CLAUDE.md` (fails if one already exists) |
| `lidc check` | Run all coherence checks; exit 1 on findings, 2 on error |
| `lidc check --only <ids>` | Run a comma-separated subset of checks |
| `lidc check --fail-on warning` | Promote warnings to failures (default: `error`) |
| `lidc status` | Print segment count and spec coverage (open / implemented / deferred) |

---

## Exit codes

| Code | Meaning |
|------|---------|
| `0` | Clean — no findings at or above the `--fail-on` threshold |
| `1` | Findings at or above the `--fail-on` threshold |
| `2` | Hard error — no repo found, unsupported schema version, or an unreadable file or invalid YAML |

---

## Check IDs

Pass one or more IDs (comma-separated) to `--only` to run a subset:

| ID | What it checks |
|----|---------------|
| `schema` | Required fields, valid statuses, known segment references |
| `dag` | No cycles in the `blocks` graph |
| `coverage` | Every `[x]` spec is cited from at least one test file, with `@spec` or a [`spec_ids`](project-layout.md#citing-from-json-files-spec_ids) entry (see [which files count as tests](project-layout.md#which-files-count-as-tests-and-code)) |
| `spec-id-format` | Spec IDs match the expected pattern (a spec line with an invalid ID, such as `CORE-ABC` with no digit, is an error here rather than stopping the run); a line meant as a spec that misses the `- [x] **ID**: text` form (indented, a `*` or `+` bullet, `[X]` or another unknown marker, a lower-case ID, `**ID:**`, text before the colon) is an error rather than silently skipped; no duplicates |
| `spec-status-counts` | `[ ]` or `[D]` specs cited from code or tests (warning); mentions in docs do not count |
| `orphan` | Every LLD and spec file is reachable from `index.yaml` |
| `reverse-orphan` | Every citation in code or tests refers to a known spec ID (see [which files count as tests and code](project-layout.md#which-files-count-as-tests-and-code)) |
| `reference-coherence` | Links inside arrow docs resolve to real files |
| `implementing-artifacts` | Implementing artifact paths exist on disk |
| `lld-decisions` | LLD decision tables have at least one authored row |
| `arrow-doc-structure` | Each `###` heading under an arrow doc's `## References` starts with `HLD`, `LLD`, `EARS`, `Tests` or `Code`; a description may follow (`### Tests / Evals` counts as `Tests`), but a heading that names two sections does not count |
| `decisions-structure` | Decision docs have an H1 title, belong to a known node, and carry no `@spec` citations |
| `path-coherent-prefix` | A specs file's declared `prefix:` matches its folder path under `docs/intent/` |
| `misplaced-ears` | No EARS spec lines (`- [x] **ID**: …`) in design docs or `docs/high-level-design.md`; they belong in a `*-specs.md` file (warning) |

---

## Quick start

```sh
# 1. Scaffold a new LID project
lidc init                              # creates index.yaml, arrow doc, intent stubs, AGENTS.md, CLAUDE.md
lidc init --segment payments           # custom first segment name
lidc init --segment payments \
          --spec-prefix PAY            # explicit spec-ID prefix (default: uppercased segment name)

# 2. Run coherence checks (use in CI)
lidc check                       # exits 0 = clean, 1 = findings, 2 = error
lidc check --json                # machine-readable output
lidc check --only schema,dag     # run specific checks only

# 3. See spec coverage summary
lidc status
```

---

## CI integration

Add to your CI pipeline (GitHub Actions example):

```yaml
- name: LID coherence check
  run: lidc check
```

`lidc check` exits `0` when clean, `1` when there are findings, and `2` on hard errors — so it integrates cleanly as a quality gate. It also provides *attestation*: every implemented spec is annotated in source, and every annotation refers to a real spec — coherence verifiable by grep.
