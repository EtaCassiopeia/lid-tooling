# core design

## Overview

lid-core: the LID format and checks. Open specs (`[ ]`) are known gaps. Each one has an `#[ignore]`d test
in `crates/lid-conformance/tests/` that reproduces it.

## Decisions & Alternatives

| Decision | Choice | Alternatives |
|---|---|---|
| Oracle | Specs written from docs/checks.md, docs/project-layout.md and docs/mcp.md | Expectations kept only inside tests |
| Reliance entries | `reliance` runs by default as a warning, and skips what is not in the documented shape | Opt-in, which hides broken pointers; an error, which fails projects on upgrade; reporting unread entries, which are prose |
| Spec IDs in reliance entries | Editor features and the reference queries cover them, but they are not citations, and a rename leaves ranges alone | Counting them as citations, which would make a spec nobody implements look covered; rewriting ranges, which would name other specs |
