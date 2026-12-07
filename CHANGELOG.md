# Changelog

All notable changes to lid-tooling are documented here.
lid-tooling follows its own [semantic versioning](https://semver.org/) independent
of the upstream LID project. `PATCH` increments are tooling-only fixes.

## [Unreleased]

### Added

- `misplaced-ears` check (LID 1.4 audit checklist §6): an EARS spec line
  (`- [x] **ID**: …`) in a design doc or in `docs/high-level-design.md` is
  reported as a warning naming the specs file it should move to. Examples in
  fenced code blocks or HTML comments are ignored. It runs by default; as a warning it does
  not change the exit code under the default `--fail-on error`. `lid-core`: new fields
  `LidRepo::root_hld` and `LldDoc::spec_lines`.

### Changed

- `lidc init` and MCP `lid_init` scaffold `AGENTS.md` from the upstream LID
  1.4.7 instruction-file template (was a lidc-specific 1.3.0 text). It now
  carries the markers `/update-lid` looks for, so running it on a new
  project no longer appends a second directives block, and its
  `## LID Tooling` section declares `lidc check` as the coherence check.
  Existing `AGENTS.md` files are not touched.

### Fixed

- `@spec` citations: only the ID list directly after the keyword counts.
  ID-shaped prose before the keyword or after the list (`SHA-256`, `UTF-8`,
  `RFC-7231`) is no longer read as a citation, so it no longer raises false
  `reverse-orphan` errors or gives false coverage credit. A line such as
  `// @spec A-001 — see also A-002` now cites only `A-001`; write
  `// @spec A-001, A-002` to cite both. `@spec:A-001` (no whitespace after the
  keyword) is no longer a citation. An ID-shaped word separated from the list
  by whitespace alone (`// @spec A-001 SHA-256`) is still read as part of the
  list.
- Spec files: spec-shaped lines inside fenced code blocks or HTML comments are
  no longer loaded as specs. They no longer raise `coverage`/`spec-status`
  findings or editor diagnostics, MCP `write_spec` no longer rewrites a fenced
  example instead of the real definition, and rename leaves them alone. A
  fence or comment that is never closed hides nothing.
- A UTF-8 byte-order mark at the start of `index.yaml` or a Markdown file
  (spec file, arrow doc, LLD, decision doc) is now ignored. It used to abort
  discovery for `index.yaml`, hide a spec file's frontmatter (and its
  declared `prefix:`) or its first-line spec, and blank a decision doc's title.
- Findings tied to individual citations (`reverse-orphan`, `decisions-structure`)
  and MCP `lid_find_refs` / LSP references results now come out in
  `(file, line)` order, so `lidc check --json` output no longer depends on the
  filesystem's directory-walk order.
- `spec-status-counts` and the editor's `spec-status` / `coverage` diagnostics
  count only `@spec` citations from code and tests, like `reverse-orphan`. A
  mention of a spec ID in Markdown or YAML documentation no longer reports an
  open or deferred spec as implemented, and no longer satisfies the editor's
  coverage diagnostic.

## [0.3.0]

### Added

- `lidc init` and `lid_init` (MCP) now create `AGENTS.md` (primary instruction
  file) and `CLAUDE.md` (symlink alias on Unix; one-line `@AGENTS.md` import on
  Windows) when scaffolding a new project, tracking LID 1.3.0
  ([jszmajda/lid#28](https://github.com/jszmajda/lid/pull/28))
- `AGENTS.md` template includes the *Memory vs. intent* directive from LID 1.3.0:
  durable project knowledge is recorded in the arrow (HLD / LLD / EARS / decision
  doc) rather than in private per-tool agent memory
- Cursor is now a first-class LID plugin host — see upstream
  [LID 1.3.0 release notes](https://github.com/jszmajda/lid/releases/tag/v1.3.0)
  for setup details

### Changed

- Scaffold instruction-file template updated from LID 1.2.0 → 1.3.0

## [0.2.0]

### Added

- Support for LID `schema_version: 2` (`docs/intent/` recursive tree layout,
  introduced in [jszmajda/lid#12](https://github.com/jszmajda/lid/pull/12))
- `SUPPORTED_SCHEMA_VERSIONS` constant in `lid-core` — explicit compatibility
  surface; hard error with migration hint on unsupported schema versions
- `load_md_tree` — recursive markdown walker for `docs/intent/` and nested
  `docs/arrows/` subdirectories
- `lid-core::scaffold` module — `suggest_prefix`, `scaffold_intent_dir`, `scaffold_arrow_doc`
  pure helpers shared by all write surfaces
- `lidc init` now scaffolds a complete segment skeleton: `docs/arrows/<seg>/overview.md`
  (with `## References` bullets), `docs/intent/<seg>/<seg>-specs.md` (with `prefix:`
  frontmatter), and `docs/intent/<seg>/<seg>-design.md`; accepts `--spec-prefix` flag
- MCP `lid_init` and `lid_add_segment` scaffold the same intent files; both accept an
  optional `spec_prefix` field — omitting it triggers majority-namespace inference from
  existing prefixes (e.g. if most prefixes start with `USH-`, a new `billing` segment gets
  prefix `USH-BILLING`)
- VS Code and IntelliJ Intent Navigator "Add Segment" overlay: new **Spec Prefix** field,
  pre-filled by majority-namespace inference and updated live as the segment ID is typed;
  adding a segment now creates all three scaffold files
- `prefix:` YAML frontmatter in `*-specs.md` files: the `spec-id-format` check warns when a
  spec ID's prefix does not match the declared `prefix:` value

### Changed

- Minimum supported `schema_version`: **2** (schema v1 projects must migrate)

### Supported schema versions

| `schema_version` | Layout | Status |
|-----------------|--------|--------|
| 1 | `docs/specs/` + `docs/llds/` (flat) | ❌ Not supported — migrate to v2 |
| 2 | `docs/intent/` recursive tree | ✅ Supported |
