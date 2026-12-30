---
prefix: XS
---

# xs specs

**LLD**: docs/intent/xs/xs-design.md

- [x] **XS-001**: The lidc --json check output shall carry the same findings as lid-core.
- [x] **XS-002**: The lid_check tool shall carry the same findings as lid-core, by check, severity and path.
- [x] **XS-003**: The lid_check tool shall carry the same findings as lid-core, line numbers included.
- [x] **XS-004**: The lid-lsp server shall publish every located lid-core finding as a diagnostic on its file.
- [x] **XS-005**: The lidc --json specs output shall equal lid_list_specs for the same segment, status and prefix filters.
- [x] **XS-006**: The lidc --json next-id output shall equal lid_next_spec_id for every segment.
- [x] **XS-007**: The lidc --json refs output shall give, for every spec ID, the same answer as lid_find_spec_references: whether the ID is defined, its citations, and the `## Relies on` entries that name it.
- [x] **XS-008**: When a spec ID is defined twice, lidc --json check, lid_check and lid-lsp shall each give the duplicate finding the first definition as a related location.
- [x] **XS-009**: Where index.yaml sets settings.checks or settings.baseline, lidc check, lid_check and lid-lsp shall report the same findings: those of the listed checks that the baseline does not record.
- [x] **XS-010**: The lidc --json check and lid_check outputs shall give every finding path relative to the project root, `/`-separated.
- [x] **XS-011**: The lidc --json check and lid_check outputs shall give every finding the same id, one that stays the same when the finding moves to another line and differs for a finding about another spec.
- [x] **XS-012**: Where index.yaml sets settings.results, lidc check, lid_check and lid-lsp shall report the same proven-coverage findings.
- [x] **XS-013**: While a stamped spec's text or a test block citing it is edited in an open, unsaved buffer, lid-lsp shall publish its staleness warning, and shall clear it when the edit is undone or the buffer is closed with the files on disk unchanged.
- [x] **XS-014**: The lid-mcp tool results and the lidc --json query outputs shall give every `file` and `path` relative to the project root, `/`-separated.
- [x] **XS-015**: Every path of a project file that lidc text output, a finding or edit message, or an editor hover names shall be relative to the project root and `/`-separated on every OS, except the baseline file and the paths in I/O errors.
- [x] **XS-016**: While blank lines have been added to an open, unsaved file, lid-lsp shall answer a rename with edits that give the text the same rename gives on the saved files, with those lines added.
- [x] **XS-017**: While blank lines have been added to an open, unsaved file, lid-lsp shall answer references with the locations of the saved files, moved down by the lines added above them.
- [x] **XS-018**: Where the project root is opened through a symlink, lid-lsp shall answer rename and references as for the resolved root, with every file under the URI the client opened it by, or else under the client's spelling of the root.
- [x] **XS-019**: Every absolute path that lidc, lid-mcp or lid-lsp gives in a result or in an error message of its own shall be without the Windows `\\?\` prefix, unless the path could name another file without it.
- [x] **XS-020**: When settings.baseline starts to name another file and that file is written while lid-lsp reloads the project, lid-lsp shall apply the written baseline without a further change.
- [x] **XS-021**: When a file the project reads changes on disk while lid-lsp first loads the project, lid-lsp shall publish the findings of the changed file without a further change.
- [x] **XS-022**: While blank lines have been added to an open, unsaved file, lid-lsp shall answer go to definition, hover, completion, workspace symbols, code lenses, document links and outlines as for the saved files, with every line that is named moved down by the lines added above it.
- [x] **XS-023**: Where the project root is opened through a symlink, lid-lsp shall answer go to definition, hover, completion, workspace symbols, code lenses, document links and outlines as for the resolved root, with every file under the URI the client opened it by, or else under the client's spelling of the root.
- [x] **XS-024**: Where a spec file declares a prefix, the ID that lid-lsp offers for a new spec line in it shall be the one lidc next-id gives when it chooses that file.
- [x] **XS-025**: Where a client escapes a character of the project root that lid-lsp does not, lid-lsp shall answer rename, references and the requests of XS-022 as for the root without that escaping, with each open file under the URI the client opened it by and each closed file under the root as lid-lsp escapes it.
- [x] **XS-026**: Where a Markdown file under docs/ is a symlink or lies in a linked folder, lid-lsp shall answer rename, references and the requests of XS-022 as for a plain file; for a file opened by the link's target it shall give no document links, and code lenses and an outline only when the target is named *-specs.md.
- [x] **XS-027**: While a file is open under two URIs, lid-lsp shall answer a request made from one of them with that URI and the lines of its buffer.
- [x] **XS-028**: When a file is opened by the client's spelling of the root, has blank lines added or is closed, lid-lsp shall publish for it the findings of the project's load; while it is open, coverage, reverse-orphan and spec-status-counts shall be on their lines in the unsaved text, and staleness as XS-013 says.
- [x] **XS-029**: While the project is loaded, lid-lsp shall give each finding of an open file under every URI the file is open by and no other, and each finding of a closed file under the client's spelling of the root only, where the paths of a file differ in what leads to the root or in escaping.
- [x] **XS-032**: While a file is open under more than one URI, and their paths differ in what leads to the root or in escaping, lid-lsp shall publish the same staleness findings under each of them, computed from a buffer with unsaved changes if there is one.
- [x] **XS-031**: When the file settings.baseline names changes on disk, whatever its name, lid-lsp shall publish the findings the new baseline does not record.
- [x] **XS-030**: For a saved specs file of a segment, next-ID completion shall offer the ID that lidc next-id prints.
