---
prefix: CORE
---

# core specs

**LLD**: docs/intent/core/core-design.md

## Grammar and checks (checked against the reference model)

- [x] **CORE-001**: The system shall load as specs exactly the lines that match the spec-line grammar of docs/project-layout.md, skipping closed fences and HTML comments.
- [x] **CORE-002**: When a spec-shaped line does not match the grammar, the system shall report one spec-id-format error at that line.
- [x] **CORE-003**: When an ID is defined more than once, the system shall report one spec-id-format error per extra definition.
- [x] **CORE-004**: When an implemented spec has no test citation, the system shall report a coverage warning at the spec line.
- [x] **CORE-005**: When a test or code file cites an undefined ID, the system shall report a reverse-orphan error at the citation.
- [x] **CORE-006**: When the blocks graph has a cycle or a self-loop, the system shall report one dag error per cycle.
- [x] **CORE-035**: If the bold label of a spec-shaped line is not a valid spec line and neither ends in an all-digit segment nor starts with the file's prefix and a hyphen, then the system shall read the line as ordinary text and report no spec-id-format error for it.

## LID 1.4 alignment

- [x] **CORE-010**: Where a design doc declares `prefix:`, the system shall use it as the segment's effective spec prefix.
- [x] **CORE-011**: When the next spec ID of a specs file is requested, the system shall return an unused ID with the file's whole prefix, numbered at least the `next:` value its frontmatter records.
- [x] **CORE-012**: If a `@spec` mention sits inside a single-line Rust raw string, then the system shall not read it as a citation.
- [x] **CORE-018**: If a `@spec` mention sits on a line inside a string literal that spans lines, then the system shall not read it as a citation.
- [x] **CORE-013**: Where a subdirectory holds its own docs/arrows/index.yaml, the system shall not scan it as part of the enclosing project.
- [x] **CORE-014**: When an ID's longest-prefix owner is another spec file, the system shall report a spec-id-format warning at the ID.
- [x] **CORE-015**: If a `@spec` mention sits inside a code span in a comment, then the system shall not read it as a citation.
- [x] **CORE-036**: If a specs file's frontmatter `next:` is not a whole number, then the system shall report a spec-id-format error at that line, offer no next spec ID for the file, and refuse to add a spec to it.
- [x] **CORE-037**: When a spec is added with an ID numbered below its specs file's `next:` value, the system shall add it, leave `next:` unchanged, and return a warning naming the ID and the value.
- [x] **CORE-038**: When a spec is added to an existing specs file, the system shall refuse an ID that does not start with the file's effective prefix, the one the next spec ID uses.
- [x] **CORE-039**: When the system loads index.yaml with an entry it has to repair, the schema check shall report the repair at the line of the entry's key, or of its nearest enclosing key when the entry is missing.
- [x] **CORE-040**: When a `## Relies on` entry of a design doc names a node, heading or spec ID that does not exist, the system shall report a reliance warning at the entry's line for each node, heading and spec ID or range of IDs.
- [x] **CORE-041**: Where the owner a reliance entry names has nodes below it, the system shall accept a spec ID defined in the spec file of any of them.
- [x] **CORE-042**: If a reliance entry says neither that it is pinned nor that it is unpinned, then the system shall report a reliance warning.
- [x] **CORE-043**: If a reliance entry's pinning test file is not a visible file in the project, or does not contain a named test, then the system shall report a reliance warning, without reading a hidden file or one outside the project.
- [x] **CORE-044**: When part of a `## Relies on` entry is not in the documented shape, the system shall skip that part and report nothing about it.
- [x] **CORE-045**: When a spec file lists implementing artifacts on the `**Implementing artifacts**:` header line, in bullets below it, or both, the system shall report an implementing-artifacts error for each listed path that does not exist, and shall ignore header text that names no path.
- [x] **CORE-046**: When a position is on a spec ID in the ID list of a `## Relies on` pointer, a short form or an end of a range included, editor hover and go to definition shall resolve the ID it stands for.
- [x] **CORE-047**: When references to a spec ID are requested, the system shall list every `## Relies on` entry of a design doc that names the ID, itself or within a range, along with its citations.
- [x] **CORE-048**: When a spec ID is renamed, the system shall write the whole new ID in every `## Relies on` entry that names it, short forms included, and leave ranges as they are written, but for CORE-049.
- [x] **CORE-049**: If a rename changes the prefix that a following short form in a `## Relies on` entry takes, then the system shall write out that short form's old prefix, with an en dash if it starts a range.
- [x] **CORE-050**: The system shall not treat a spec ID in a design doc outside the ID list of a `## Relies on` pointer as a mention of the spec.
- [x] **CORE-016**: While a specs file records `next:`, editor completion shall not offer a spec ID below it.
- [x] **CORE-017**: When a design doc's decisions table has only its header row, the system shall report an lld-decisions info, not a warning.
- [x] **CORE-019**: If a settings entry in index.yaml names an unknown check, an invalid severity or a baseline path outside the project, then the system shall ignore it and report it as a schema finding.

## Opt-in checks

- [x] **CORE-020**: Where a check is opt-in, the system shall run it only when `--only`, the `checks` parameter, `settings.checks` or `settings.enable` names it.
- [x] **CORE-021**: When ears-lint runs and a spec line does not start with The, When, While, Where or If, or has no obligation keyword, each matched ignoring case, the system shall report an ears-lint warning at the spec line.
- [x] **CORE-022**: When ears-lint runs and a spec line states more than one obligation, the system shall report an ears-lint warning that counts them at the spec line.
- [x] **CORE-023**: When ears-lint runs and a spec line uses a term listed in `settings.ears_lint.imprecise_terms`, ignoring case and trailing markers, the system shall report an ears-lint warning at the spec line.
- [x] **CORE-025**: Where settings.enable lists a check, the system shall run it in addition to the project's other checks, unless specific checks are requested.
- [x] **CORE-024**: When code-coverage runs and an implemented spec has no code citation, the system shall report a code-coverage warning at the spec line.
- [x] **CORE-026**: When the system compares a project with the project at a base revision, it shall report a lost-links warning for each spec implemented and cited by tests or code at the base that is now cited by neither and is either open, deferred or no longer defined, at its spec line or, when deleted, at the spec file that defined it.
- [x] **CORE-027**: When the system reads JUnit XML test results, it shall take every test case, in nested suites and across files, with its name, classname and file attributes unescaped, as failed when it holds a failure or error, skipped when it holds a skipped element, and passed otherwise, and shall report a file with no test case as an error.
- [x] **CORE-028**: When the system is given test results, it shall report a proven-coverage error for each implemented spec with a failing test case in a file that cites it, and a proven-coverage warning for each implemented, test-cited spec with no passing or failing test case in those files, at the spec line.
- [x] **CORE-029**: When the system stamps an implemented spec, it shall record in docs/arrows/stamps.yaml the spec's ID, a verdict and a hash of the spec's text with whitespace collapsed and of the block of each test citing it with each line trimmed and blank lines dropped, keeping the file's entries for other specs.
- [x] **CORE-030**: While docs/arrows/stamps.yaml exists, when a stamped spec is implemented and its hash differs from the recorded one, the system shall report a staleness warning at the spec line, and when a stamped spec is no longer defined or no longer implemented, a staleness warning at its stamp.
- [x] **CORE-031**: If docs/arrows/stamps.yaml cannot be read or parsed, or records an unsupported version, then the system shall report one staleness error located at the file.
- [x] **CORE-032**: Where index.yaml has schema_version 1, the system shall read spec files from docs/specs/ and design docs from docs/llds/, and check them as it checks a schema_version 2 project.
- [x] **CORE-063**: Where index.yaml has schema_version 1, the Navigator graph shall give a segment one of the design docs its arrow doc lists under `### LLD` and `docs/llds/<segment>.md`: one named after the segment first, the root high-level design last, else the first by path.
- [x] **CORE-068**: When an arrow doc reference contains `.` or `..`, the system shall resolve it by name from the project root and treat it as the path it leads to.
- [x] **CORE-051**: Where index.yaml has schema_version 1, the editor server shall give every spec file the project loads the code lenses, outline, highlighting and next-ID completion of a `*-specs.md` file.
- [x] **CORE-052**: While a spec file is open, the editor server shall report its coverage and spec-status-counts findings whatever the file is named.
- [x] **CORE-053**: While a file the project loads through a symlink is open under the path it was loaded from, the editor server shall give it the findings and features of a file that is not a link.
- [x] **CORE-054**: While a new file under docs/intent/ or docs/arrows/ is open and not yet saved, the editor server shall offer it the completions of a saved file at that path, however the client spells the path of the project root and whether or not the file's folder exists.
- [x] **CORE-055**: When a rename, a reference list or a quick fix covers a file that is open in the editor, the editor server shall read the open buffer and answer with the URI the client opened it under, however that URI spells the path, and shall answer once for a file the project loads under several paths.
- [x] **CORE-056**: While the project fails to load and no earlier load is kept, the editor server shall keep the load error on the file it names when that file is opened, saved or closed, whether or not the project reaches it through a symlink.
- [x] **CORE-057**: When two edits of a project run at the same time, the system shall apply them one after the other, each checked against the files the one before it left.
- [x] **CORE-069**: When the system edits an existing specs file, design doc, index.yaml or stamps.yaml, it shall end the lines it adds with CRLF if the file has any CRLF, else with LF.
- [x] **CORE-070**: When the system edits an existing specs file or design doc, it shall leave every line the edit does not change as it was, line ending included.
- [x] **CORE-058**: If an edit has waited 30 seconds for the edits before it, then the system shall fail it and write nothing.
- [x] **CORE-059**: When references to a spec ID or its definition are requested, the editor server shall locate the ID in the current text of each file that defined or cited it at the last load, unsaved edits included, shall list each place once, and shall leave out a file whose text no longer holds the ID.
- [x] **CORE-067**: If a file that a rename has to read exists but cannot be read, then the editor server shall make no edits and answer with an error that names the file.
- [x] **CORE-060**: When the client opens the project root through a symlink, the editor server shall name the project's files under the client's spelling of the root in every location, link, related location and Navigator graph path it answers with.
- [x] **CORE-061**: While a file is open with unsaved edits, the editor server shall take the lines in workspace symbols, hover and code lens lists from its buffer.
- [x] **CORE-062**: When an edit, open or close changes where a file cites specs, the editor server shall ask a client that supports it to refresh its code lenses.
- [x] **CORE-064**: When a file changes while the editor server first loads the project, the editor server shall load the project from the changed files without waiting for another request.
- [x] **CORE-065**: While the project fails to load, the editor server shall keep the load error in the check summary when a request comes from a file outside the project.
- [x] **CORE-066**: When a request finds the project while a reload that started above it is running, the editor server shall keep the project loaded.
- [x] **CORE-071**: When the editor server loads a project after a file was opened, it shall publish the findings of that open file, whether or not the project has other findings.
- [x] **CORE-076**: When a source file is text but not valid UTF-8, the system shall read the citations in it.
- [x] **CORE-077**: If a test file, a code file or a folder that the citation scan has to read cannot be read, then the system shall report a schema warning that names it.
- [x] **CORE-079**: Where a design doc has a `## Relies on` entry, if a segment without children relies on another segment and is not `blockedBy` it, then work-ordering shall report a warning at the entry.
- [x] **CORE-080**: Where a design doc has a `## Relies on` entry, if `blocks` or `blockedBy` holds an edge that only one of its segments lists, or that no entry of the blocked segment, a node above it or the root design declares, then work-ordering shall report one warning.
- [x] **CORE-081**: When the `drift` of a segment names the other segment of an edge as a whole word, work-ordering shall accept that the edge is left out of that segment, or that it has no entry.
- [x] **CORE-082**: When an entry points to a node with children, work-ordering shall take it as an entry on each segment there that defines a spec it cites, and report a warning when there is none, unless the `drift` of the relying segment names the node.
- [x] **CORE-083**: While no design doc has a `## Relies on` entry, work-ordering shall report nothing.
- [x] **CORE-084**: Where a design doc has a `## Relies on` entry, when an edit adds, replaces or removes an edge in `blocks` or `blockedBy`, the system shall write it and return a warning that the lists are derived.
||||||| 0ffca0c
- [x] **CORE-078**: If a `### Tests` or `### Code` entry of an arrow doc leads outside the project, then the system shall report one schema warning that is the same whether or not something exists there.
- [x] **CORE-072**: If a reload fails inside the editor server itself, then the editor server shall keep the findings of the last load, `staleness` included, when a file is opened, edited or closed.
- [x] **CORE-074**: If computing `staleness` from the open buffers fails inside the editor server itself, then the editor server shall show the `staleness` findings of the last load.
- [x] **CORE-033**: If settings.results in index.yaml names an absolute path or one with `..`, or settings.base is empty or starts with `-`, then the system shall ignore it and report it as a schema finding.
- [x] **CORE-034**: When a test citation sits above a test that a JUnit case of the same file names, proven-coverage shall judge the spec by that test's cases only, and otherwise by every case of the file, saying in a failure that it was matched by file.
- [x] **CORE-073**: Where a specs file has no effective prefix, the system shall number its next spec ID with the prefix most of its IDs have, else with its file name without `-specs.md`, uppercased, and give no ID when that one belongs to another file.
