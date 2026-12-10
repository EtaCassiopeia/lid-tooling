# core design

## Overview

lid-core: the LID format and checks. Open specs (`[ ]`) are known gaps. Each one has an `#[ignore]`d test
in `crates/lid-conformance/tests/` that reproduces it.

## Decisions & Alternatives

| Decision | Choice | Alternatives |
|---|---|---|
| Oracle | Specs written from docs/checks.md, docs/project-layout.md and docs/mcp.md | Expectations kept only inside tests |
