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

The `@spec` keyword is case-sensitive and must be followed by whitespace and the spec ID. One `@spec` can cite several IDs, separated by commas and/or whitespace (`// @spec AUTH-001, AUTH-002`). The list ends at the first token that is not a spec ID, so prose after it is not cited: in `// @spec AUTH-001 — hashes with SHA-256`, only `AUTH-001` is a citation. Multiple citations on adjacent lines are allowed.

In source files the `@spec` must be inside a comment: a line comment (`//` in Rust, Go, Java, Scala, Kotlin, Swift, C#, C/C++ and JavaScript/TypeScript; `#` in Python and Ruby), or, in the `//` languages, a `/* … */` block comment or a block-comment line starting with `*`. A trailing comment counts (`fn x() {} // @spec AUTH-001`). A mention inside a string literal does not, so test fixtures such as `s = "# @spec AUTH-001"` are not citations. Each line is judged on its own: a line inside a multi-line string that starts with a comment opener still counts, and a line inside a block comment counts only if it starts with `*`. A bare `@spec` line inside a Python docstring is not a citation. Markdown, YAML and files of other types have no comment rule: any `@spec` in them counts.

---

## Schema versioning

| `schema_version` | Layout | Status |
|-----------------|--------|--------|
| 1 | `docs/specs/` + `docs/llds/` (flat) | ❌ Not supported — migrate to v2 |
| 2 | `docs/intent/` recursive tree | ✅ Supported |

Encountering an unsupported schema version produces a hard error with a migration hint — never a silent partial load.
