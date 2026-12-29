//! Spec IDs in the `## Relies on` entries of design docs.
//!
//! Hover, definition, references and rename treat an ID in an entry's
//! pointer, `` (`owner` § Heading; AUTH-001, -002) ``, as they treat an
//! `@spec` citation. No other ID in a design doc is covered: prose may name
//! one without pointing at it.
//!
//! These mentions are not citations. Relying on a spec neither implements nor
//! tests it, so coverage checks and citation counts leave them out.

use std::collections::BTreeSet;
use std::path::Path;

use lid_core::parse::reliance::{RelianceMention, Span, reliance_mentions, short_form_prefix};
use lid_core::{LidRepo, SpecId};
use tower_lsp::lsp_types::{Position, Range, TextEdit, Url};

use super::files::ProjectFiles;
use super::position::{byte_range_to_lsp_range, line_and_cursor};
use super::rename::{RenameError, read_to_rename};

/// The spec ID under `position` in an entry of the Markdown file `path`, and
/// its range. In a range of IDs only its two ends are written out.
pub(crate) fn mention_at(
    repo: &LidRepo,
    path: &Path,
    text: &str,
    position: Position,
) -> Option<(SpecId, Range)> {
    let (mention, cursor) = mention_under(path, text, position)?;
    let (id, span) = if let Some(single) = single_id(repo, &mention) {
        single
    } else if covers(&mention.first, cursor) {
        (mention.spec_ref.ids.first()?, mention.first.clone())
    } else {
        let end = mention.end.clone().filter(|end| covers(end, cursor))?;
        (mention.spec_ref.ids.last()?, end)
    };
    Some((id.clone(), lsp_range(text, &span)?))
}

/// The spec ID to rename under `position`: none within a range, whose ends
/// say which specs it names.
pub(crate) fn renamable_id_at(
    repo: &LidRepo,
    path: &Path,
    text: &str,
    position: Position,
) -> Option<SpecId> {
    let (mention, _) = mention_under(path, text, position)?;
    single_id(repo, &mention).map(|(id, _)| id.clone())
}

/// The range a rename at `position` would replace, and the ID it names, which
/// a short form does not spell out. Without a project `A-10-12` may be one ID
/// or a range, so it is offered.
pub(crate) fn prepare_rename_at(
    path: &Path,
    text: &str,
    position: Position,
) -> Option<(SpecId, Range)> {
    let (mention, _) = mention_under(path, text, position)?;
    let (id, span) = match &mention.spec_ref.literal {
        Some(literal) => (literal, whole(&mention)),
        None if mention.end.is_none() => (mention.spec_ref.ids.first()?, mention.first.clone()),
        None => return None,
    };
    Some((id.clone(), lsp_range(text, &span)?))
}

/// Where the project's design docs mention `id` in an entry, itself or within
/// a range, which is located by its first ID.
pub(crate) fn mentions_of(
    repo: &LidRepo,
    files: &ProjectFiles<'_>,
    id: &SpecId,
) -> Vec<(Url, Range)> {
    let mut out = Vec::new();
    for (uri, text) in design_docs(repo)
        .into_iter()
        .filter_map(|path| files.read(path))
    {
        for mention in reliance_mentions(&text) {
            let span = match single_id(repo, &mention) {
                Some((single, span)) if single == id => span,
                None if mention.spec_ref.ids.contains(id) => mention.first.clone(),
                _ => continue,
            };
            out.extend(lsp_range(&text, &span).map(|range| (uri.clone(), range)));
        }
    }
    out
}

/// The edits that rename `old` to `new` in the entries of every design doc.
///
/// A short form becomes the whole new ID. A range is left as written: another
/// end would name other specs. When the prefix changes, a short form after
/// the renamed ID gets the old prefix, so that it names the same spec still.
///
/// # Errors
///
/// A design doc exists but cannot be read, whether or not it named `old` at
/// the last load: it may by now.
pub(crate) fn rename_edits(
    repo: &LidRepo,
    files: &ProjectFiles<'_>,
    old: &SpecId,
    new: &SpecId,
) -> Result<Vec<(Url, Vec<TextEdit>)>, RenameError> {
    let mut out = Vec::new();
    for path in design_docs(repo) {
        let Some((uri, text)) = read_to_rename(repo, files, path)? else {
            continue;
        };
        let mut edits = Vec::new();
        // Whether the mention before now ends in another prefix than it did.
        let mut prefix_changed = false;
        for mention in reliance_mentions(&text) {
            let prefix = mention.spec_ref.ids.first().and_then(SpecId::prefix);
            let renamed = single_id(repo, &mention).filter(|(id, _)| *id == old);
            if let Some((_, span)) = renamed {
                edits.extend(edit(&text, &span, new.to_string()));
                prefix_changed = short_form_prefix(new).as_deref() != prefix;
                continue;
            }
            if let (true, true, Some(prefix)) = (prefix_changed, mention.short, prefix) {
                let start = mention.first.bytes.start;
                let before = Span {
                    line: mention.first.line,
                    bytes: start..start,
                };
                edits.extend(edit(&text, &before, prefix.to_owned()));
                edits.extend(hyphen_to_dash(&text, &mention));
            }
            prefix_changed = false;
        }
        if !edits.is_empty() {
            out.push((uri, edits));
        }
    }
    Ok(out)
}

/// Turns the hyphen of the range `-5-12` into an en dash: with its prefix
/// written out, `A-5-12` would read as one ID.
fn hyphen_to_dash(text: &str, mention: &RelianceMention) -> Option<TextEdit> {
    let end = mention.end.as_ref()?;
    let between = Span {
        line: mention.first.line,
        bytes: mention.first.bytes.end..end.bytes.start,
    };
    if end.line != between.line {
        return None;
    }
    let line = text.lines().nth(between.line)?;
    (line.get(between.bytes.clone())? == "-")
        .then(|| edit(text, &between, "–".to_owned()))
        .flatten()
}

/// The one ID `mention` names and where it is written; `None` for a range.
/// `A-10-12` is the ID when a spec has it, as in the `reliance` check.
fn single_id<'m>(repo: &LidRepo, mention: &'m RelianceMention) -> Option<(&'m SpecId, Span)> {
    if mention.end.is_none() {
        return Some((mention.spec_ref.ids.first()?, mention.first.clone()));
    }
    let literal = repo.defined_literal(&mention.spec_ref)?;
    Some((literal, whole(mention)))
}

/// From the first ID to the end of the range, on the first ID's line. Only
/// used where both are one word.
fn whole(mention: &RelianceMention) -> Span {
    let end = mention.end.as_ref().unwrap_or(&mention.first);
    Span {
        line: mention.first.line,
        bytes: mention.first.bytes.start..end.bytes.end,
    }
}

/// The mention `position` is in, and the cursor's line and byte offset.
fn mention_under(
    path: &Path,
    text: &str,
    position: Position,
) -> Option<(RelianceMention, (usize, usize))> {
    if path.extension().is_none_or(|ext| ext != "md") {
        return None;
    }
    let (_, byte) = line_and_cursor(text, position)?;
    let cursor = (usize::try_from(position.line).ok()?, byte);
    let mention = reliance_mentions(text).into_iter().find(|m| {
        covers(&m.first, cursor) || m.end.as_ref().is_some_and(|end| covers(end, cursor))
    })?;
    Some((mention, cursor))
}

/// Whether the cursor is in `span` or at either end of it.
fn covers(span: &Span, (line, byte): (usize, usize)) -> bool {
    span.line == line && span.bytes.start <= byte && byte <= span.bytes.end
}

/// The path of every design doc. A doc loaded under two paths comes twice.
/// All are to be read, not only those that named the ID at the last load: there are
/// few, and an unsaved entry counts too.
fn design_docs(repo: &LidRepo) -> BTreeSet<&Path> {
    repo.llds
        .iter()
        .chain(&repo.root_hld)
        .map(|doc| doc.path.as_path())
        .collect()
}

fn edit(text: &str, span: &Span, new_text: String) -> Option<TextEdit> {
    let range = lsp_range(text, span)?;
    Some(TextEdit { range, new_text })
}

fn lsp_range(text: &str, span: &Span) -> Option<Range> {
    let line = text.lines().nth(span.line)?;
    let number = u32::try_from(span.line).ok()?;
    Some(byte_range_to_lsp_range(number, line, &span.bytes))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use tower_lsp::lsp_types::{GotoDefinitionResponse, HoverContents, PrepareRenameResponse};

    use super::super::{definition, hover, references, rename};
    use super::*;
    use lid_core::DocStore;
    use lid_core::checks::{Check, RelianceCheck};

    const SPECS: &str = "\
- [x] **AUTH-001**: log in.
- [x] **AUTH-002**: log out.
- [x] **AUTH-003**: expire.
- [x] **AUTH-10-12**: one ID.
";

    /// Line 2 is the first entry.
    const PAGE: &str = "\
## Relies on

- é (`auth` § Sessions; AUTH-001, -002, AUTH-001–003). Unpinned.
- b (`auth`; AUTH-10-12, -003). Unpinned: AUTH-001 is prose.
";

    const SOURCE: &str = "// @spec AUTH-001, AUTH-002\nfn f() {}\n";

    struct Fixture {
        _dir: tempfile::TempDir,
        root: PathBuf,
        repo: LidRepo,
        store: DocStore,
    }

    impl Fixture {
        fn new(page: &str) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = fs::canonicalize(dir.path()).unwrap();
            for (rel, text) in [
                (
                    "docs/arrows/index.yaml",
                    "schema_version: 2\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n",
                ),
                ("docs/arrows/auth.md", "# auth\n"),
                ("docs/intent/auth/auth-specs.md", SPECS),
                ("docs/intent/page/page-design.md", page),
                (
                    "docs/high-level-design.md",
                    "## Relies on\n\n- h (`auth`; AUTH-003). Unpinned.\n",
                ),
                ("src/auth.rs", SOURCE),
            ] {
                let path = root.join(rel);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            }
            Self {
                repo: LidRepo::discover(&root).unwrap(),
                store: DocStore::new(),
                root,
                _dir: dir,
            }
        }

        fn files(&self) -> ProjectFiles<'_> {
            ProjectFiles::of(&self.repo, &self.store)
        }

        fn page(&self) -> PathBuf {
            self.root.join("docs/intent/page/page-design.md")
        }

        fn open(&self, path: &Path, text: &str) {
            let uri = Url::from_file_path(path).unwrap();
            self.store.upsert(uri.as_str(), text.to_owned(), 1);
        }

        /// The locations listed at `at` in the page: file, line and text.
        fn references(&self, at: Position, declaration: bool) -> Vec<(String, u32, String)> {
            self.references_from("docs/intent/page/page-design.md", at, declaration)
        }

        fn references_from(
            &self,
            rel: &str,
            at: Position,
            declaration: bool,
        ) -> Vec<(String, u32, String)> {
            let path = self.root.join(rel);
            references::references_at_position(
                &self.repo,
                &self.files(),
                &path,
                &fs::read_to_string(&path).unwrap(),
                at,
                declaration,
            )
            .unwrap()
            .into_iter()
            .map(|l| {
                let path = l.uri.to_file_path().unwrap();
                let text = fs::read_to_string(&path).unwrap();
                let name = path.file_name().unwrap().to_str().unwrap().to_owned();
                (name, l.range.start.line, slice(&text, l.range))
            })
            .collect()
        }

        /// Every file, as the editor has it, after renaming the ID at `at`
        /// in `path`.
        fn rename_from(&self, path: &Path, at: Position, new: &str) -> Vec<(String, String)> {
            let (_, text) = self.files().read(path).unwrap();
            let edit = rename::rename_at_position(&self.repo, &self.files(), path, &text, at, new)
                .unwrap();
            let mut out: Vec<_> = edit
                .changes
                .unwrap()
                .into_iter()
                .map(|(uri, mut edits)| {
                    let path = uri.to_file_path().unwrap();
                    let (_, text) = self.files().read(&path).unwrap();
                    edits.sort_by_key(|e| std::cmp::Reverse(e.range.start));
                    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
                    for e in edits {
                        let line = &mut lines[e.range.start.line as usize];
                        let bytes = bytes(line, e.range);
                        line.replace_range(bytes, &e.new_text);
                    }
                    let name = path.file_name().unwrap().to_str().unwrap();
                    (name.to_owned(), lines.join("\n") + "\n")
                })
                .collect();
            out.sort();
            out
        }

        /// The page after renaming the ID at `at` in it.
        fn renamed(&self, at: Position, new: &str) -> String {
            let files = self.rename_from(&self.page(), at, new);
            let page = files.into_iter().find(|(name, _)| name == "page-design.md");
            page.unwrap().1
        }
    }

    fn bytes(line: &str, range: Range) -> std::ops::Range<usize> {
        use super::super::position::utf16_to_byte;
        utf16_to_byte(line, range.start.character)..utf16_to_byte(line, range.end.character)
    }

    fn slice(text: &str, range: Range) -> String {
        assert_eq!(range.start.line, range.end.line);
        let line = text.lines().nth(range.start.line as usize).unwrap();
        line[bytes(line, range)].to_owned()
    }

    /// Just inside the `nth` occurrence of `needle` on `line` of `text`.
    fn at(text: &str, line: u32, needle: &str, nth: usize) -> Position {
        let l = text.lines().nth(line as usize).unwrap();
        let (byte, _) = l.match_indices(needle).nth(nth).unwrap();
        let character = super::super::position::byte_to_utf16(l, byte + 1);
        Position { line, character }
    }

    fn at_page(line: u32, needle: &str, nth: usize) -> Position {
        at(PAGE, line, needle, nth)
    }

    #[test]
    fn hover_and_definition_resolve_the_id_under_the_cursor() {
        let f = Fixture::new(PAGE);
        for (position, id, text, line) in [
            (at_page(2, "AUTH-001", 0), "AUTH-001", "AUTH-001", 0),
            (at_page(2, "-002", 0), "AUTH-002", "-002", 1),
            // Either end of a range.
            (at_page(2, "AUTH-001", 1), "AUTH-001", "AUTH-001", 0),
            (at_page(2, "003", 0), "AUTH-003", "003", 2),
            // One ID, not a range, since a spec has it.
            (at_page(3, "AUTH-10-12", 0), "AUTH-10-12", "AUTH-10-12", 3),
            (at_page(3, "-003", 0), "AUTH-003", "-003", 2),
        ] {
            let hover = hover::hover_at_position(
                &f.repo,
                &ProjectFiles::of(&f.repo, &DocStore::new()),
                &f.page(),
                PAGE,
                position,
            )
            .unwrap();
            let HoverContents::Markup(body) = hover.contents else {
                panic!("not markup");
            };
            assert!(body.value.contains(id), "{id}: {}", body.value);
            assert_eq!(slice(PAGE, hover.range.unwrap()), text);

            let found =
                definition::definition_at_position(&f.repo, &f.files(), &f.page(), PAGE, position);
            let Some(GotoDefinitionResponse::Scalar(location)) = found else {
                panic!("no single definition for {id}");
            };
            assert!(location.uri.path().ends_with("auth-specs.md"));
            assert_eq!(location.range.start.line, line, "{id}");
        }
    }

    #[test]
    fn an_id_in_prose_or_in_another_kind_of_file_is_not_covered() {
        let f = Fixture::new(PAGE);
        let prose = at_page(3, "AUTH-001", 0);
        assert!(
            hover::hover_at_position(
                &f.repo,
                &ProjectFiles::of(&f.repo, &DocStore::new()),
                &f.page(),
                PAGE,
                prose
            )
            .is_none()
        );
        assert!(rename::prepare_rename_at_position(&f.page(), PAGE, prose).is_none());
        let id = at_page(2, "AUTH-001", 0);
        let source = f.root.join("src/a.rs");
        assert!(
            hover::hover_at_position(
                &f.repo,
                &ProjectFiles::of(&f.repo, &DocStore::new()),
                &source,
                PAGE,
                id
            )
            .is_none()
        );
    }

    #[test]
    fn references_list_every_entry_that_names_the_id_or_a_range_around_it() {
        let f = Fixture::new(PAGE);
        let place = |name: &str, line, text: &str| (name.to_owned(), line, text.to_owned());
        let of_two = [
            place("auth.rs", 0, "AUTH-002"),
            place("page-design.md", 2, "-002"),
            place("page-design.md", 2, "AUTH-001"),
        ];
        let position = at_page(2, "-002", 0);
        assert_eq!(f.references(position, false), of_two);
        let with_declaration = f.references(position, true);
        assert_eq!(with_declaration[0], place("auth-specs.md", 1, "AUTH-002"));
        assert_eq!(with_declaration[1..], of_two);

        // The root design doc counts, and a defined `AUTH-10-12` is no range.
        assert_eq!(
            f.references(at_page(3, "-003", 0), false),
            [
                place("high-level-design.md", 2, "AUTH-003"),
                place("page-design.md", 2, "AUTH-001"),
                place("page-design.md", 3, "-003"),
            ]
        );
        assert_eq!(
            f.references(at_page(3, "AUTH-10-12", 0), false),
            [place("page-design.md", 3, "AUTH-10-12")]
        );
    }

    #[test]
    fn references_read_an_entry_that_is_not_saved_yet() {
        let f = Fixture::new("# page\n");
        f.open(&f.page(), PAGE);
        let id = SpecId::parse("AUTH-10-12").unwrap();
        let found = mentions_of(&f.repo, &f.files(), &id);
        let [(uri, range)] = &found[..] else {
            panic!("{found:?}");
        };
        assert_eq!(*uri, Url::from_file_path(f.page()).unwrap());
        assert_eq!(slice(PAGE, *range), "AUTH-10-12");
        assert_eq!(range.start.line, 3);
    }

    #[test]
    fn references_from_a_citation_and_from_the_definition_list_entries() {
        let f = Fixture::new(PAGE);
        let want = [
            ("auth.rs".to_owned(), 0, "AUTH-002".to_owned()),
            ("page-design.md".to_owned(), 2, "-002".to_owned()),
            ("page-design.md".to_owned(), 2, "AUTH-001".to_owned()),
        ];
        let cited = at(SOURCE, 0, "AUTH-002", 0);
        assert_eq!(f.references_from("src/auth.rs", cited, false), want);
        let defined = at(SPECS, 1, "AUTH-002", 0);
        assert_eq!(
            f.references_from("docs/intent/auth/auth-specs.md", defined, false),
            want
        );
    }

    #[test]
    fn after_a_rename_from_a_citation_every_entry_still_resolves() {
        let page = "## Relies on\n\n- a (`auth`; AUTH-001, -002). Unpinned.\n";
        let f = Fixture::new(page);
        let source = f.root.join("src/auth.rs");
        let files = f.rename_from(&source, at(SOURCE, 0, "AUTH-001", 0), "AUTH-009");
        assert_eq!(
            files,
            [
                (
                    "auth-specs.md".to_owned(),
                    SPECS.replace("AUTH-001", "AUTH-009")
                ),
                ("auth.rs".to_owned(), SOURCE.replace("AUTH-001", "AUTH-009")),
                (
                    "page-design.md".to_owned(),
                    page.replace("AUTH-001", "AUTH-009")
                ),
            ]
        );
        assert_eq!(RelianceCheck.run(&f.repo), []);
        for (name, text) in files {
            let rel = match name.as_str() {
                "auth-specs.md" => "docs/intent/auth/auth-specs.md",
                "auth.rs" => "src/auth.rs",
                _ => "docs/intent/page/page-design.md",
            };
            fs::write(f.root.join(rel), text).unwrap();
        }
        let repo = LidRepo::discover(&f.root).unwrap();
        assert_eq!(RelianceCheck.run(&repo), []);
    }

    #[test]
    fn rename_edits_the_open_buffer_and_the_root_design_doc() {
        // On disk the page has no entry at all.
        let f = Fixture::new("# page\n");
        let shifted = format!("# page\n\nnew text\n\n{PAGE}");
        f.open(&f.page(), &shifted);
        let specs = f.root.join("docs/intent/auth/auth-specs.md");
        assert_eq!(
            f.rename_from(&specs, at(SPECS, 2, "AUTH-003", 0), "AUTH-009"),
            [
                (
                    "auth-specs.md".to_owned(),
                    SPECS.replace("AUTH-003", "AUTH-009")
                ),
                (
                    "high-level-design.md".to_owned(),
                    "## Relies on\n\n- h (`auth`; AUTH-009). Unpinned.\n".to_owned()
                ),
                (
                    "page-design.md".to_owned(),
                    shifted.replace("-003)", "AUTH-009)")
                ),
            ]
        );
    }

    #[test]
    fn a_hyphenated_mention_no_spec_has_is_a_range() {
        let page = "## Relies on\n\n- a (`auth`; AUTH-001-003). Unpinned.\n";
        let f = Fixture::new(page);
        for (needle, id) in [("AUTH-001", "AUTH-001"), ("003", "AUTH-003")] {
            let (found, range) =
                mention_at(&f.repo, &f.page(), page, at(page, 2, needle, 0)).unwrap();
            assert_eq!((found.as_str(), slice(page, range).as_str()), (id, needle));
        }
        let middle = at(SPECS, 1, "AUTH-002", 0);
        let found = f.references_from("docs/intent/auth/auth-specs.md", middle, false);
        assert_eq!(
            found[1],
            ("page-design.md".to_owned(), 2, "AUTH-001".to_owned())
        );

        // Without the project it may be one ID, so only the rename refuses.
        let position = at(page, 2, "AUTH-001", 0);
        let (offered, range) = prepare_rename_at(&f.page(), page, position).unwrap();
        assert_eq!(offered.as_str(), "AUTH-001-003");
        assert_eq!(slice(page, range), "AUTH-001-003");
        let refused =
            rename::rename_at_position(&f.repo, &f.files(), &f.page(), page, position, "AUTH-009");
        assert!(matches!(refused, Err(rename::RenameError::NotOnSpec)));
    }

    #[test]
    fn rename_leaves_ranges_and_prose_alone() {
        let f = Fixture::new(PAGE);
        assert_eq!(
            f.renamed(at_page(2, "AUTH-001", 0), "AUTH-009"),
            PAGE.replacen("AUTH-001", "AUTH-009", 1)
        );
    }

    #[test]
    fn rename_writes_a_short_form_in_full() {
        let f = Fixture::new(PAGE);
        assert_eq!(
            f.renamed(at_page(2, "-002", 0), "AUTH-009"),
            PAGE.replace("-002", "AUTH-009")
        );
    }

    #[test]
    fn a_short_form_keeps_its_spec_when_the_id_before_it_changes_prefix() {
        for (list, needle, new, want) in [
            (
                "AUTH-001, -002, -003",
                "AUTH-001",
                "SSO-1",
                "SSO-1, AUTH-002, -003",
            ),
            (
                "AUTH-001, -002, -003",
                "-002",
                "SSO-1",
                "AUTH-001, SSO-1, AUTH-003",
            ),
            (
                "AUTH-001, -002–003",
                "AUTH-001",
                "SSO-1",
                "SSO-1, AUTH-002–003",
            ),
            (
                "AUTH-001, AUTH-002, -003",
                "AUTH-001",
                "SSO-1",
                "SSO-1, AUTH-002, -003",
            ),
            (
                "AUTH-001, -001, -002",
                "AUTH-001",
                "SSO-1",
                "SSO-1, SSO-1, AUTH-002",
            ),
            (
                "AUTH-10-12, -003",
                "AUTH-10",
                "AUTH-20-22",
                "AUTH-20-22, -003",
            ),
            ("AUTH-10-12, -003", "AUTH-10", "SSO-1", "SSO-1, AUTH-003"),
            ("AUTH-10-5, -12", "AUTH-10-5", "SSO-1", "SSO-1, AUTH-10-12"),
        ] {
            let page = format!("## Relies on\n\n- a (`auth`; {list}). Unpinned.\n");
            let f = Fixture::new(&page);
            assert_eq!(
                f.renamed(at(&page, 2, needle, 0), new),
                page.replace(list, want),
                "{list}"
            );
        }
    }

    #[test]
    fn a_short_form_written_out_reads_as_it_did() {
        for (list, needle, want) in [
            ("AUTH-001, -5-12", "AUTH-001", "SSO-1, AUTH-5–12"),
            (
                "AUTH-001, -002-AUTH-003",
                "AUTH-001",
                "SSO-1, AUTH-002–AUTH-003",
            ),
            ("AUTH-001, -002-003", "AUTH-001", "SSO-1, AUTH-002–003"),
        ] {
            let page = format!("## Relies on\n\n- a (`auth`; {list}). Unpinned.\n");
            let f = Fixture::new(&page);
            let renamed = f.renamed(at(&page, 2, needle, 0), "SSO-1");
            assert_eq!(renamed, page.replace(list, want), "{list}");
            let ids = |text: &str| reliance_mentions(text)[1].spec_ref.ids.clone();
            assert_eq!(ids(&renamed), ids(&page), "{list}");
        }
    }

    #[test]
    fn an_id_that_is_also_a_citation_is_listed_and_edited_once() {
        let page = "## Relies on\n\n- a (`auth`; @spec AUTH-001, AUTH-002). Unpinned.\n";
        let f = Fixture::new(page);
        let position = at(page, 2, "AUTH-002", 0);
        let found = f.references(position, false);
        let in_page = found.iter().filter(|(name, ..)| name == "page-design.md");
        assert_eq!(in_page.count(), 1, "{found:?}");
        let edit =
            rename::rename_at_position(&f.repo, &f.files(), &f.page(), page, position, "AUTH-009")
                .unwrap();
        let uri = Url::from_file_path(f.page()).unwrap();
        assert_eq!(edit.changes.unwrap()[&uri].len(), 1);
    }

    #[test]
    fn a_range_cannot_be_renamed() {
        let f = Fixture::new(PAGE);
        for position in [at_page(2, "AUTH-001", 1), at_page(2, "003", 0)] {
            assert!(rename::prepare_rename_at_position(&f.page(), PAGE, position).is_none());
            let refused = rename::rename_at_position(
                &f.repo,
                &f.files(),
                &f.page(),
                PAGE,
                position,
                "AUTH-009",
            );
            assert!(matches!(refused, Err(rename::RenameError::NotOnSpec)));
        }
    }

    #[test]
    fn prepare_rename_offers_the_whole_id_for_a_short_form() {
        let f = Fixture::new(PAGE);
        for (position, id, text) in [
            (at_page(2, "-002", 0), "AUTH-002", "-002"),
            (at_page(3, "AUTH-10-12", 0), "AUTH-10-12", "AUTH-10-12"),
        ] {
            let Some(PrepareRenameResponse::RangeWithPlaceholder { range, placeholder }) =
                rename::prepare_rename_at_position(&f.page(), PAGE, position)
            else {
                panic!("no placeholder for {id}");
            };
            assert_eq!(
                (slice(PAGE, range).as_str(), placeholder.as_str()),
                (text, id)
            );
        }
    }

    const PAGE_DOC: &str = "docs/intent/page/page-design.md";
    const SPEC_DOC: &str = "docs/intent/auth/auth-specs.md";
    const ROOT_DOC: &str = "docs/high-level-design.md";
    const NOT_UTF8: &[u8] = b"// @spec AUTH-001 \xff\n";

    /// Rename AUTH-001 to AUTH-009 from the open buffer of `rel`, which holds
    /// `text`: the names of the files edited, or the error.
    fn rename_001(f: &Fixture, rel: &str, text: &str, at: Position) -> Result<Vec<String>, String> {
        let path = f.root.join(rel);
        rename::rename_at_position(&f.repo, &f.files(), &path, text, at, "AUTH-009")
            .map(|edit| {
                let mut names: Vec<String> = edit
                    .changes
                    .unwrap()
                    .into_keys()
                    .map(|uri| uri.path_segments().unwrap().next_back().unwrap().to_owned())
                    .collect();
                names.sort();
                names
            })
            .map_err(|e| e.to_string())
    }

    fn from_the_spec_file(f: &Fixture) -> Result<Vec<String>, String> {
        rename_001(f, SPEC_DOC, SPECS, Position::new(0, 10))
    }

    // @spec CORE-067
    #[test]
    fn rename_fails_and_names_a_file_that_is_not_utf8() {
        for (rel, text) in [
            ("src/auth.rs", SOURCE),
            (PAGE_DOC, PAGE),
            // Names another spec only, but nothing says it still does.
            (ROOT_DOC, "# HLD\n"),
        ] {
            let f = Fixture::new(PAGE);
            fs::write(f.root.join(rel), NOT_UTF8).unwrap();
            assert_eq!(
                from_the_spec_file(&f),
                Err(format!(
                    "nothing was renamed: `{rel}` cannot be read: stream did not contain valid UTF-8"
                ))
            );
            // The buffer is read first, whatever is on disk.
            f.open(&f.root.join(rel), text);
            assert!(from_the_spec_file(&f).is_ok(), "{rel}");
        }
    }

    // @spec CORE-067
    #[test]
    fn rename_fails_when_the_spec_file_is_not_utf8() {
        let f = Fixture::new(PAGE);
        fs::write(f.root.join(SPEC_DOC), NOT_UTF8).unwrap();
        assert_eq!(
            rename_001(&f, "src/auth.rs", SOURCE, Position::new(0, 12)),
            Err(format!(
                "nothing was renamed: `{SPEC_DOC}` cannot be read: stream did not contain valid UTF-8"
            ))
        );
    }

    // @spec CORE-067
    #[cfg(unix)]
    #[test]
    fn rename_fails_and_names_a_file_without_read_permission() {
        use std::os::unix::fs::PermissionsExt;

        for (locked, unreadable) in [
            ("src/auth.rs", "src/auth.rs"),
            (PAGE_DOC, PAGE_DOC),
            (ROOT_DOC, ROOT_DOC),
            // The folder: whether the file is there cannot be told.
            ("src", "src/auth.rs"),
        ] {
            let f = Fixture::new(PAGE);
            let path = f.root.join(locked);
            let mode = fs::metadata(&path).unwrap().permissions();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
            // Root reads it all the same.
            let readable = fs::read(f.root.join(unreadable)).is_ok();
            let renamed = from_the_spec_file(&f);
            fs::set_permissions(&path, mode).unwrap();
            if readable {
                return;
            }
            let error = renamed.unwrap_err();
            assert!(
                error.starts_with(&format!(
                    "nothing was renamed: `{unreadable}` cannot be read: "
                )),
                "{error}"
            );
        }
    }

    // @spec CORE-067
    #[test]
    fn rename_skips_a_file_that_is_gone() {
        type Remove = fn(&Path);
        let removals: [Remove; 3] = [
            |file| fs::remove_file(file).unwrap(),
            |file| {
                fs::remove_file(file).unwrap();
                fs::create_dir(file).unwrap();
            },
            |file| {
                let folder = file.parent().unwrap();
                fs::remove_dir_all(folder).unwrap();
                fs::write(folder, "").unwrap();
            },
        ];
        for remove in removals {
            for (rel, edited) in [
                ("src/auth.rs", ["auth-specs.md", "page-design.md"]),
                (PAGE_DOC, ["auth-specs.md", "auth.rs"]),
            ] {
                let f = Fixture::new(PAGE);
                remove(&f.root.join(rel));
                assert_eq!(
                    from_the_spec_file(&f),
                    Ok(edited.map(str::to_owned).to_vec()),
                    "{rel}"
                );
            }
        }
    }
}
