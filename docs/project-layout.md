---
title: Project Layout
nav_order: 7
---

# Project Layout (schema v2)

{: .no_toc }

## Table of contents
{: .no_toc .text-delta }

1. TOC
{:toc}

---

## Directory structure

```
docs/
├── arrows/
│   ├── index.yaml              # segment graph — statuses, blocks, taxonomy
│   └── <segment>/
│       └── *.md                # arrow detail docs (HLDs, LLDs)
└── intent/
    └── <segment>/
        ├── <segment>-specs.md  # spec lines  (- [ ] **ID**: text)
        └── <segment>-design.md # design docs
```

---

## `index.yaml`

Minimal shape:

```yaml
schema_version: 2
arrows:
  auth:
    status: MAPPED
    detail: auth/core.md
```

Full example with dependencies and taxonomy:

```yaml
schema_version: 2
arrows:
  auth:
    status: OK
    detail: auth/core.md
    blocks: [api]
  api:
    status: MAPPED
    detail: api/core.md
    parent: platform
  platform:
    status: AUDITED
    detail: platform/core.md
    children: [api]
```

### Segment statuses

| Status | Meaning |
|--------|---------|
| `UNMAPPED` | Intent not yet described |
| `MAPPED` | Intent described, not yet audited |
| `AUDITED` | Intent audited against implementation |
| `OK` | Fully implemented and verified |
| `MERGED` | Absorbed into another segment |

---

## Spec line format

Spec lines live in `docs/intent/<segment>/<segment>-specs.md`. The file may start with an optional YAML frontmatter block declaring the authoritative spec-ID prefix for the segment:

```markdown
---
prefix: AUTH
---

- [ ] **AUTH-001**: the system shall authenticate users via password.
- [x] **AUTH-002**: sessions shall expire after 30 minutes of inactivity.
- [D] **AUTH-003**: biometric login is deferred to v2.
```

A spec line must have exactly this form: `-`, a space, the marker, a space, the bold ID, then a colon and the text, starting at column 1. A line that is clearly meant as a spec but misses the form, such as `  - [x] **AUTH-004**: …` (indented), `- [X] …` or `- [x] **AUTH-004:** …`, is not loaded; `lidc check` reports it as a `spec-id-format` error.

The `prefix:` field is optional. When present, `lidc check` (`spec-id-format` check) warns on any spec ID in that file whose prefix does not match.

| Marker | Status |
|--------|--------|
| `[ ]` | Open — not yet implemented |
| `[x]` | Implemented — must have at least one `@spec` citation |
| `[D]` | Deferred — must not have `@spec` citations |

Spec-shaped lines inside fenced code blocks (```` ``` ```` or `~~~`) or HTML comments (`<!-- … -->`) are examples or commented-out text, not specs: they are not loaded, checked or rewritten. A fence or comment that is never closed hides nothing.

### Spec ID format

`<PREFIX>-<NNN>` where `<PREFIX>` is typically the uppercase segment name (or a project-wide namespace prefix like `USH-AUTH`) and `<NNN>` is a zero-padded number. Examples: `AUTH-001`, `PAY-042`, `USH-AUTH-015`.

For projects with a shared namespace, path-concatenated IDs are also valid: `LID-CORE-001` where `LID` is the project namespace, `CORE` is the segment, and `001` is the sequence number.

---

## Source citation format

Cite a spec from any language using a line comment:

```rust
// @spec AUTH-002
fn validate_session_expiry(session: &Session) -> bool { ... }
```

```typescript
// @spec AUTH-001
export async function authenticate(credentials: Credentials) { ... }
```

```python
# @spec AUTH-001
def authenticate(credentials: dict) -> User:
```

```go
// @spec AUTH-002
func validateSessionExpiry(session *Session) bool {
```

```sql
-- @spec PAY-004
CREATE INDEX payments_by_customer ON payments (customer_id);
```

The `@spec` keyword is case-sensitive and must be followed by whitespace and the spec ID. One `@spec` can cite several IDs, separated by commas and/or whitespace (`// @spec AUTH-001, AUTH-002`). The list ends at the first token that is not a spec ID, so prose after it is not cited: in `// @spec AUTH-001 — hashes with SHA-256`, only `AUTH-001` is a citation. Multiple citations on adjacent lines are allowed.

These file types are code. In them the `@spec` must be inside a comment, using the comment syntax of the file's language:

| Extensions | Line comment | `/* … */` and `*` lines |
|---|---|---|
| `rs` `go` `java` `scala` `sc` `sbt` `kt` `kts` `swift` `cs` `c` `cpp` `h` `hpp` | `//` | yes |
| `ts` `tsx` `js` `jsx` `mjs` `cjs` `mts` `cts` `proto` `dart` `groovy` `gradle` | `//` | yes |
| `zig` | `//` | no |
| `py` `rb` `sh` `bash` `zsh` `fish` `ps1` `ex` `exs` | `#` | no |
| `php` | `//` or `#` | yes |
| `tf` `hcl` | `#` or `//` | yes |
| `sql` | `--` | yes |
| `lua` `hs` | `--` | no |
| `clj` `cljs` `cljc` | `;` | no |

In Clojure only `"` starts a string; `'` and `` ` `` are quote forms.

A trailing comment counts (`fn x() {} // @spec AUTH-001`, `SELECT 1; -- @spec AUTH-001`). A mention inside a string literal does not, so test fixtures such as `s = "# @spec AUTH-001"` are not citations. Each line is judged on its own: a line inside a multi-line string that starts with a comment opener still counts, a line inside a `/* … */` comment counts only if it starts with `*`, and other block forms (`--[[ ]]`, `{- -}`, `<# #>`) are not recognised. A bare `@spec` line inside a Python docstring is not a citation.

Files of any other type except JSON (Markdown and YAML outside `docs/specs/`, TOML, `Makefile`, …) are not code: there is no comment rule, so any `@spec` in them is read. Outside test paths, `reverse-orphan` and `coverage` do not check them, unless an arrow doc lists them (see [below](#which-files-count-as-tests-and-code)). JSON has no comments, so `@spec` text in a `.json` file is always inside a string and is not a citation; JSON cites with `spec_ids` instead.

#### Citing from JSON files (`spec_ids`)

Eval suites written as JSON cite specs per assertion, with a `spec_ids` array:

```json
{
  "evals": [
    {
      "prompt": "Add a login form",
      "assertions": [
        { "text": "the form posts to /session", "spec_ids": ["AUTH-001", "AUTH-002"] }
      ]
    }
  ]
}
```

- Every `.json` file is read (the extension is case-sensitive, so `.JSON` is not). The `"spec_ids"` key is found at any depth, so arrays under `follow_up.assertions` count too.
- Each string in the array that is a valid spec ID is a citation, on the line where the ID is, so a pretty-printed array spread over several lines works. Other strings are skipped, and the first element that is not a string ends the list.
- As with `@spec`, a citation counts for `coverage` and `reverse-orphan` only when the file is a test or code. `evals/evals.json` is a test; `data/evals.json` is not, unless an arrow doc lists it.
- `spec_ids` is the only citation syntax in JSON. `@spec` text inside a JSON string (a prompt or a fixture) cites nothing.

YAML eval files have comments and cite with `# @spec AUTH-001`.

A file is a test when a directory in its path inside the repo is named `tests`, `test` or `evals`, or its name follows a test convention (`*.test.ts`, `*.spec.ts`, `*_test.go`, `test_*.py`), unless it is Markdown or YAML, which stays prose. The exception is YAML under `evals/`, where eval cases are commonly written: `evals/c1/case.yaml` citing `# @spec AUTH-001` covers `AUTH-001`. Paths listed in `.gitignore` or `.ignore` (the convention ripgrep and fd share, and it works outside a git repository) are not scanned at all.

### Which files count as tests and code

`coverage` counts citations from tests, and `reverse-orphan` and the status checks read citations from tests and code. Which files those are follows the conventions above. When a project's layout doesn't match them (`src/uiTest/`, `Foo.Tests/`, `scenarios/`, a shell smoke test), list the file or directory in the arrow doc's `## References` under `### Tests` or `### Code`:

```markdown
## References

### Tests / Build checks
- `checks/smoke.sh`
- `scenarios/` — data-driven cases

### Code
- `deploy/k8s.yaml`
```

- An entry covers the file it names, or everything under the directory it names (`scenarios/` covers `scenarios/a/b.yaml` but not `scenarios-old/a.yaml`). There are no globs, and `reference-coherence` checks that every entry exists.
- A declaration applies to any file type: a Markdown test plan or a YAML suite listed under `### Tests` is a test.
- Order: listed under `### Tests`, then a test by convention, then listed under `### Code`, then the conventions. So a directory listed under `### Code` (`crates/core/`) keeps the tests inside it, and a path listed under both is a test.
- A bullet counts only when it reads as a path: it contains a `/` or has a known extension, the same rule `reference-coherence` uses. A bare `Makefile` is not read; write `./Makefile`, or list the directory that holds it.

---

## Schema versioning

| `schema_version` | Layout | Status |
|-----------------|--------|--------|
| 1 | `docs/specs/` + `docs/llds/` (flat) | ❌ Not supported — migrate to v2 |
| 2 | `docs/intent/` recursive tree | ✅ Supported |

Encountering an unsupported schema version produces a hard error with a migration hint — never a silent partial load.
