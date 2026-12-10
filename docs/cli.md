# lidc CLI

`lidc` is the command-line checker for LID projects. It scaffolds a project, runs the coherence checks, and prints status and decision summaries. Use it locally and as a gate in CI. To install it, see [Installation](installation.md).

## Synopsis

```text
lidc [--root <PATH>] [--json] <COMMAND> [OPTIONS]
```

| Flag | Meaning |
|---|---|
| `--root <PATH>` | Where discovery starts. Defaults to the current directory. `lidc` walks upward to the nearest `docs/arrows/index.yaml`. For `init`, it is the directory to scaffold into. |
| `--json` | Print JSON instead of text, from every command: `init` prints `{root, segment, files_created, files_kept}`. An error is printed to stdout as `{"error": {"message": …}}`, still with exit code 2. |
| `--version`, `-V` | Print the version. |
| `--help`, `-h` | Print help, for `lidc` or for one subcommand (`lidc check --help`). |

`--root` and `--json` are global: they can come before or after the subcommand, so `lidc --json check` and `lidc check --json` are the same.

`lidc` reads no environment variables.

## lidc init

Scaffolds a new LID project.

```sh
lidc init [--segment NAME] [--spec-prefix PREFIX]
```

| Flag | Default | Meaning |
|---|---|---|
| `--segment NAME` | `core` | Name of the first segment. |
| `--spec-prefix PREFIX` | the segment name, uppercased | Spec-ID prefix written to the spec file's `prefix:` frontmatter. |

It creates:

- `docs/arrows/index.yaml` with `schema_version: 2` and the segment at `status: UNMAPPED`, `detail: <segment>/overview.md`;
- `docs/arrows/<segment>/overview.md`, an arrow doc whose `## References` lists the two intent files;
- `docs/intent/<segment>/<segment>-specs.md` with `prefix:` frontmatter;
- `docs/intent/<segment>/<segment>-design.md`, with an empty `## Decisions & Alternatives` table. Until you add a row, `lidc check` reports it as an `lld-decisions` warning;
- `AGENTS.md` with the LID instruction block (LID 1.4.7), and `CLAUDE.md`. On Unix `CLAUDE.md` is a symlink to `AGENTS.md`; elsewhere it is a one-line file containing `@AGENTS.md`. Either file is left alone if it already exists.

`init` fails if `docs/arrows/index.yaml` already exists. Any of the other files that already exist are left as they are, and the summary lists them under **Kept (already existed)** instead of **Created**. It does not validate the segment name; a name that is not lowercase kebab-case gives an `index.yaml` that later commands reject.

```text
$ lidc init --segment auth
Initialized LID project at /home/me/shop

Created:
  docs/arrows/index.yaml               schema v2, segment 'auth'
  docs/arrows/auth/overview.md         stub arrow document
  docs/intent/auth/auth-specs.md
  docs/intent/auth/auth-design.md
  AGENTS.md                            LID v1.4.7 instruction file
  CLAUDE.md                            symlink → AGENTS.md

Next:
  edit AGENTS.md                    add project context above the LID block
  lidc check                        verify coherence
  lidc status                       segment and spec summary
```

The file formats are described in [Project layout](project-layout.md).

## lidc check

Runs the coherence checks and reports what it finds.

```sh
lidc check [--only ID,ID,...] [--fail-on error|warning|info]
```

| Flag | Default | Meaning |
|---|---|---|
| `--only` | all checks | Comma-separated check IDs to run. An unknown ID is an error (exit 2). |
| `--fail-on` | `error` | Lowest severity that makes the run fail (exit 1). |

All 14 checks run by default, in a fixed order. [Checks](checks.md) describes each one and its severity. The IDs accepted by `--only` are:

`schema`, `arrow-doc-structure`, `reference-coherence`, `orphan`, `reverse-orphan`, `spec-id-format`, `coverage`, `spec-status-counts`, `lld-decisions`, `dag`, `implementing-artifacts`, `decisions-structure`, `path-coherent-prefix`, `misplaced-ears`

Text output groups findings by severity, errors first. Each finding shows the location, the check ID, the message and, after `→`, a suggested fix:

```text
$ lidc check
ERRORS (1)
  src/auth.rs:3  [reverse-orphan]
    `AUTH-009` is cited here but is not defined in any spec file
    → either add `AUTH-009` to a spec file, delete the citation, or alias it to an existing spec

WARNINGS (1)
  docs/intent/auth/auth-specs.md:8  [coverage]
    spec `AUTH-002` is marked [x] (implemented) but no test file cites it
    → cite `AUTH-002` from a test that exercises this requirement: `@spec AUTH-002` in a comment, or `spec_ids` in an eval JSON file

2 finding(s)
```

A clean run prints `no findings`. Colour is used only when stdout is a terminal.

With the default `--fail-on error`, warnings and infos are reported but the exit code stays 0. Use `--fail-on warning` to fail on warnings too, or `--fail-on info` to fail on anything.

### JSON output

`lidc check --json` prints one JSON document:

```json
{
  "tool": { "name": "lid-cli", "version": "0.4.1" },
  "summary": {
    "findings": 2,
    "by_severity": { "error": 1, "warning": 1 },
    "by_check": { "coverage": 1, "reverse-orphan": 1 }
  },
  "findings": [
    {
      "check": "reverse-orphan",
      "severity": "error",
      "category": "orphans",
      "message": "`AUTH-009` is cited here but is not defined in any spec file",
      "location": { "path": "/home/me/shop/src/auth.rs", "line": 3 },
      "spec": "AUTH-009",
      "remediation": "either add `AUTH-009` to a spec file, delete the citation, or alias it to an existing spec"
    }
  ]
}
```

| Field | Meaning |
|---|---|
| `tool` | `name` is the package name, `lid-cli`; `version` is the `lidc` version. |
| `summary.findings` | Number of findings. |
| `summary.by_severity`, `summary.by_check` | Counts per severity and per check ID. Keys with no findings are left out. |
| `findings[].check` | Check ID. |
| `findings[].severity` | `error`, `warning` or `info`. |
| `findings[].category` | `schema`, `references`, `coverage`, `staleness`, `dag`, `lint` or `orphans`. |
| `findings[].message` | What is wrong. |
| `findings[].location` | Optional. `path` is absolute; `line` is present when the finding has one. |
| `findings[].spec` | Optional. The spec ID involved. |
| `findings[].remediation` | Optional. Suggested fix. |

Text and JSON are the only output formats.

## lidc status

Prints a summary of the project.

```sh
lidc status
```

```text
$ lidc status
LID repo: /home/me/shop   schema v2

Segments   3 total
  MAPPED       1
  OK           1
  PARTIAL      1

Specs      12 total
  [x] 8 implemented   [ ] 3 open   [D] 1 deferred   (66 % covered)

Drift       1 segment has drift notes
Next        2 segments have active next-work entries

Run `lidc check` for full coherence findings.
```

`% covered` is implemented specs over all specs. The drift and next counts are the segments with a `drift` or `next` field in `index.yaml`.

`lidc status --json` prints the same data:

```json
{
  "root": "/home/me/shop",
  "schema_version": 2,
  "segments": { "total": 3, "by_status": { "MAPPED": 1, "OK": 1, "PARTIAL": 1 } },
  "specs": { "total": 12, "implemented": 8, "open": 3, "deferred": 1 },
  "drift_count": 1,
  "next_count": 2
}
```

`status` exits 0 whenever the project loads.

## lidc decisions

Lists decision documents: project-level ones in `docs/decisions/` and per-node ones in `docs/intent/<node>/decisions/`.

```sh
lidc decisions [--scope project|node]
```

| Flag | Default | Meaning |
|---|---|---|
| `--scope` | both | `project` for `docs/decisions/` only, `node` for per-node decisions only. Any other value is an error (exit 2). |

```text
$ lidc decisions
Decision documents   2 total

Project  (docs/decisions/)
  docs/decisions/0001-postgres.md                   Use PostgreSQL for all persistent state

auth
  docs/intent/auth/decisions/0001-server-sessions.md  Store sessions server-side
```

Project-level documents come first, then per-node documents grouped by segment. The title is the document's H1.

`lidc decisions --json` prints an array of `{path, scope, title, segment}` objects. `scope` is `project` or `node`; `segment` is present only for node decisions; `path` is absolute.

```json
[
  {
    "path": "/home/me/shop/docs/intent/auth/decisions/0001-server-sessions.md",
    "scope": "node",
    "segment": "auth",
    "title": "Store sessions server-side"
  }
]
```

## Exit codes

| Code | Meaning |
|---|---|
| `0` | Success. For `check`, no finding at or above `--fail-on`. |
| `1` | `check` found at least one finding at or above `--fail-on`. |
| `2` | The command could not run. See below. |

Exit 2 covers:

- no `docs/arrows/index.yaml` at or above `--root`;
- a `schema_version` other than `2`;
- a file that cannot be read, or invalid YAML;
- a value in `index.yaml` the model rejects, such as an unknown status or a segment ID that is not lowercase kebab-case (these fail the load; they are not `schema` findings);
- an invalid `--only`, `--fail-on` or `--scope` value, or an unknown flag;
- `init` in a directory that already has a LID project.

The error is printed to stderr as `error: …`.

## Using lidc in CI

Install `lidc` on the runner and run `lidc check`. The job fails when a check reports an error.

```yaml
name: LID

on:
  push:
    branches: [main]
  pull_request:

jobs:
  lid:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v6
      - name: Install lidc
        run: |
          curl -fsSL https://raw.githubusercontent.com/EtaCassiopeia/lid-tooling/main/install.sh \
            | bash -s -- --version v0.4.1 --dir "$HOME/.local/bin"
          echo "$HOME/.local/bin" >> "$GITHUB_PATH"
      - name: Check LID coherence
        run: lidc check
```

`install.sh` creates the `--dir` directory if needed and installs `lidc` only, unless you also pass `--mcp` or `--lsp`. Pinning `--version` keeps CI from changing under you; without it the script asks the GitHub API for the latest release. See [Installation](installation.md) for the other options.

To make warnings fail the build as well, for example an `[x]` spec that no test cites, use:

```sh
lidc check --fail-on warning
```

To keep the findings as a build artifact, write the JSON report to a file and upload it:

```sh
lidc check --json > lid-report.json
```
