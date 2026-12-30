# core design

## Overview

lid-core: the LID format and checks. Open specs (`[ ]`) are known gaps. Each one has an `#[ignore]`d test
in `crates/lid-conformance/tests/` that reproduces it.

## Decisions & Alternatives

| Decision | Choice | Alternatives |
|---|---|---|
| Oracle | Specs written from docs/checks.md, docs/project-layout.md and docs/mcp.md | Expectations kept only inside tests |
| Reliance entries | `reliance` runs by default as a warning, and skips what is not in the documented shape | Opt-in, which hides broken pointers; an error, which fails projects on upgrade; reporting unread entries, which are prose |
| `blocks` and `blockedBy` | `work-ordering` compares them with the `## Relies on` entries of a project that has some; the edit tools still write them, with a warning | Deriving them, which takes the audit's decisions; refusing the edit, which leaves no way to follow an audit; going by the LID version, which projects raise late |
| Spec IDs in reliance entries | Editor features and the reference queries cover them, but they are not citations, and a rename leaves ranges alone | Counting them as citations, which would make a spec nobody implements look covered; rewriting ranges, which would name other specs |
| Edits at the same time | Each edit locks the project's root directory with an operating system lock, then loads the project and writes; the next one waits up to 30 seconds | A lock file in the project, which shows up in `git status`; a lock on `index.yaml`, which every write replaces; reading again and refusing if the file changed, which makes two agents retry and still leaves a gap |
| Line endings in edits | An added line gets CRLF when the file has any, else LF; the other lines of a Markdown file keep theirs | Converting in `atomic_write`, which would rewrite the lines of a mixed file that the edit does not touch |
| Prefix of the next ID | The effective prefix (`prefix:`, design doc, folder), then the IDs in the file, then its name; the last two do not make the file own IDs | The IDs in the file before the folder, which suggests IDs that `lid_add_spec` refuses there; no suggestion without an effective prefix, which leaves schema 1 projects without one |
