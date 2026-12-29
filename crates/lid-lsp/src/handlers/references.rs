//! `textDocument/references` for spec IDs.
//!
//! When the cursor sits inside a spec ID — a citation in source (`@spec`,
//! or a `spec_ids` entry in JSON), a `**SPEC-ID**` line in a spec file or a
//! `## Relies on` entry of a design doc — return every known location of
//! that spec across the workspace: the definition (when
//! `include_declaration` is set), every cited site and every reliance entry.
//!
//! The last load says which files define or cite the ID. Where it is in them
//! comes from their current text, the editor's buffer when the file is open
//! and the disk otherwise, so unsaved edits count and a file that no longer
//! holds the ID is left out. A file that cannot be read gives the whole lines
//! stored at the last load.
//!
//! Each location covers the spec ID itself. All references to one ID then
//! have the same length, so none contains another: LSP4IJ drops a usage whose
//! range strictly contains another usage's range, and it compares offsets
//! without checking that both are in the same file. A reliance entry's short
//! form (`-020`) is shorter than the ID, so there LSP4IJ may still drop
//! another usage at the same offsets.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::files::ProjectFiles;
use super::position::{citation_at, citation_ranges, definition_ranges, line_and_cursor};
use super::reliance;
use lid_core::LidRepo;
use lid_core::SpecId;
use lid_core::parse::markdown::spec_line_match_at;
use tower_lsp::lsp_types::{Location, Position, Range, Url};

/// Compute the reference list for the spec ID at the given position.
///
/// Returns `None` when the cursor isn't on a spec ID.
pub fn references_at_position(
    repo: &LidRepo,
    files: &ProjectFiles<'_>,
    path: &Path,
    text: &str,
    position: Position,
    include_declaration: bool,
) -> Option<Vec<Location>> {
    let id = spec_id_at_cursor(path, text, position)
        .or_else(|| reliance::mention_at(repo, path, text, position).map(|(id, _)| id))?;

    let mut locations = Vec::new();
    if include_declaration {
        for spec_file in &repo.specs {
            let stored: Vec<usize> = spec_file
                .specs
                .iter()
                .filter(|s| s.id == id)
                .map(|s| s.line)
                .collect();
            if !stored.is_empty() {
                locations.extend(id_locations(files, &spec_file.path, &stored, |text| {
                    definition_ranges(text, &id)
                }));
            }
        }
    }
    let mut citing: BTreeMap<&Path, Vec<usize>> = BTreeMap::new();
    for citation in repo.citations.iter().filter(|c| c.id == id) {
        citing
            .entry(&citation.file)
            .or_default()
            .push(citation.line);
    }
    for (file, stored) in citing {
        locations.extend(id_locations(files, file, &stored, |text| {
            citation_ranges(file, text, &id)
        }));
    }
    locations.extend(
        reliance::mentions_of(repo, files, &id)
            .into_iter()
            .map(|(uri, range)| Location { uri, range }),
    );
    // A file loaded under two paths is listed once, and an ID in a reliance
    // entry may be in an `@spec` list too.
    let mut seen = BTreeSet::new();
    locations.retain(|l| seen.insert((l.uri.clone(), l.range.start, l.range.end)));
    Some(locations)
}

/// The places `ranges` finds in the current text of the file at `path`, or
/// the whole `stored` lines (1-based) when the file cannot be read.
fn id_locations(
    files: &ProjectFiles<'_>,
    path: &Path,
    stored: &[usize],
    ranges: impl FnOnce(&str) -> Vec<Range>,
) -> Vec<Location> {
    if let Some((uri, text)) = files.read(path) {
        return ranges(&text)
            .into_iter()
            .map(|range| Location::new(uri.clone(), range))
            .collect();
    }
    let Some(uri) = files.uri(path) else {
        return Vec::new();
    };
    stored
        .iter()
        .map(|line| line_location(uri.clone(), *line))
        .collect()
}

/// Locate the spec ID at the cursor — either inside a citation or inside
/// the `**ID**` span of a spec-file line. Returns `None` when neither
/// applies.
pub(crate) fn spec_id_at_cursor(path: &Path, text: &str, position: Position) -> Option<SpecId> {
    if let Some((_, c)) = citation_at(path, text, position) {
        return Some(c.id);
    }
    let (_, cursor_byte) = line_and_cursor(text, position)?;
    if let Some(m) = spec_line_match_at(text, usize::try_from(position.line).ok()?)
        && m.id_byte_range.start <= cursor_byte
        && cursor_byte <= m.id_byte_range.end
    {
        return Some(m.id);
    }
    None
}

pub(crate) fn file_line_location(path: &std::path::Path, line: usize) -> Option<Location> {
    Some(line_location(Url::from_file_path(path).ok()?, line))
}

/// The whole 1-based `line` of `uri`.
pub(crate) fn line_location(uri: Url, line: usize) -> Location {
    let target = u32::try_from(line.saturating_sub(1)).unwrap_or(0);
    Location {
        uri,
        range: Range {
            start: Position {
                line: target,
                character: 0,
            },
            end: Position {
                line: target.saturating_add(1),
                character: 0,
            },
        },
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use lid_core::model::{CitationKind, SpecCitation, SpecFile, SpecLine, SpecStatus};
    use lid_core::{ArrowIndex, Unmapped};

    use lid_core::DocStore;

    use super::*;

    fn root() -> PathBuf {
        if cfg!(windows) {
            PathBuf::from("C:\\repo")
        } else {
            PathBuf::from("/repo")
        }
    }

    fn make_repo(spec_ids: &[&str], citations: Vec<SpecCitation>) -> LidRepo {
        let root = root();
        let specs = if spec_ids.is_empty() {
            vec![]
        } else {
            vec![SpecFile {
                path: root.join("docs/specs/auth-specs.md"),
                specs: spec_ids
                    .iter()
                    .enumerate()
                    .map(|(i, id)| SpecLine {
                        id: SpecId::parse(id).unwrap(),
                        status: SpecStatus::Implemented,
                        text: "stub".into(),
                        line: i + 1,
                    })
                    .collect(),
                implementing_artifacts: vec![],
                lld: None,
                prefix: None,
                malformed: vec![],
            }]
        };
        LidRepo {
            root_hld: None,
            skipped: Vec::new(),
            root,
            index: ArrowIndex {
                problems: Vec::new(),
                settings: lid_core::model::Settings::default(),
                schema_version: 1,
                last_updated: None,
                taxonomy: BTreeMap::new(),
                arrows: BTreeMap::new(),
                unmapped: Unmapped::default(),
            },
            specs,
            llds: vec![],
            arrow_docs: vec![],
            citations,
            decision_docs: vec![],
        }
    }

    fn citation(id: &str, rel: &str, line: usize) -> SpecCitation {
        SpecCitation {
            id: SpecId::parse(id).unwrap(),
            file: root().join(rel),
            line,
            kind: CitationKind::Code,
        }
    }

    fn position(line: u32, character: u32) -> Position {
        Position { line, character }
    }

    /// A repo on disk: `docs/auth-specs.md` defines AUTH-001 on line 2,
    /// `src/a.rs` cites it in a list, `src/b.ts` cites it alone.
    fn repo_on_disk() -> (tempfile::TempDir, LidRepo) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let write = |rel: &str, text: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        write(
            "docs/auth-specs.md",
            "# Auth\n- [x] **AUTH-001**: café — login\n",
        );
        write("src/a.rs", "// é @spec AUTH-001, AUTH-002\nfn a() {}\n");
        write("src/b.ts", "// @spec AUTH-001\n");
        let mut repo = make_repo(&[], vec![]);
        repo.root.clone_from(&root);
        repo.specs = vec![SpecFile {
            path: root.join("docs/auth-specs.md"),
            specs: vec![SpecLine {
                id: SpecId::parse("AUTH-001").unwrap(),
                status: SpecStatus::Implemented,
                text: "login".into(),
                line: 2,
            }],
            implementing_artifacts: vec![],
            lld: None,
            prefix: None,
            malformed: vec![],
        }];
        repo.citations = vec![
            SpecCitation {
                id: SpecId::parse("AUTH-001").unwrap(),
                file: root.join("src/a.rs"),
                line: 1,
                kind: CitationKind::Code,
            },
            SpecCitation {
                id: SpecId::parse("AUTH-001").unwrap(),
                file: root.join("src/b.ts"),
                line: 1,
                kind: CitationKind::Code,
            },
        ];
        (dir, repo)
    }

    fn span(loc: &Location) -> (u32, u32, u32) {
        assert_eq!(loc.range.start.line, loc.range.end.line, "{loc:?}");
        (
            loc.range.start.line,
            loc.range.start.character,
            loc.range.end.character,
        )
    }

    fn by_file(locs: &[Location]) -> BTreeMap<String, (u32, u32, u32)> {
        locs.iter()
            .map(|l| (l.uri.path().rsplit('/').next().unwrap().to_owned(), span(l)))
            .collect()
    }

    #[test]
    fn every_location_covers_exactly_the_id() {
        let (_dir, repo) = repo_on_disk();
        let locs = references_at_position(
            &repo,
            &ProjectFiles::of(&repo, &DocStore::new()),
            Path::new("src/x.rs"),
            "// @spec AUTH-001\n",
            position(0, 12),
            true,
        )
        .unwrap();
        let got = by_file(&locs);
        // UTF-16 columns: `é` before the citation counts as one unit.
        assert_eq!(got["a.rs"], (0, 11, 19));
        assert_eq!(got["b.ts"], (0, 9, 17));
        assert_eq!(got["auth-specs.md"], (1, 8, 16));
        // Same length everywhere, so no range contains another.
        assert!(
            locs.iter()
                .all(|l| l.range.end.character - l.range.start.character == 8)
        );
    }

    #[test]
    fn an_open_buffer_wins_over_the_file_on_disk() {
        let (dir, repo) = repo_on_disk();
        let store = DocStore::new();
        let uri = Url::from_file_path(dir.path().join("src/b.ts")).unwrap();
        store.upsert(uri.as_str(), "/* x */ // @spec AUTH-001\n".into(), 2);
        let locs = references_at_position(
            &repo,
            &ProjectFiles::of(&repo, &store),
            Path::new("src/x.rs"),
            "// @spec AUTH-001\n",
            position(0, 12),
            false,
        )
        .unwrap();
        assert_eq!(by_file(&locs)["b.ts"], (0, 17, 25));
    }

    #[test]
    fn a_second_id_on_a_shared_line_gets_its_own_range() {
        let (dir, mut repo) = repo_on_disk();
        repo.citations.push(SpecCitation {
            id: SpecId::parse("AUTH-002").unwrap(),
            file: dir.path().join("src/a.rs"),
            line: 1,
            kind: CitationKind::Code,
        });
        let locs = references_at_position(
            &repo,
            &ProjectFiles::of(&repo, &DocStore::new()),
            Path::new("src/x.rs"),
            "// @spec AUTH-002\n",
            position(0, 12),
            false,
        )
        .unwrap();
        // The text before the second ID is 21 UTF-16 units: "é" counts as one.
        assert_eq!(by_file(&locs)["a.rs"], (0, 21, 29));
    }

    /// The citations of AUTH-001, as file name, line, start and end column.
    fn cited(repo: &LidRepo, store: &DocStore) -> Vec<(String, u32, u32, u32)> {
        references_at_position(
            repo,
            &ProjectFiles::of(repo, store),
            Path::new("src/x.rs"),
            "// @spec AUTH-001\n",
            position(0, 12),
            false,
        )
        .unwrap()
        .iter()
        .map(|l| {
            let name = l.uri.path().rsplit('/').next().unwrap().to_owned();
            let (line, start, end) = span(l);
            (name, line, start, end)
        })
        .collect()
    }

    // @spec CORE-059
    #[test]
    fn two_citations_on_one_line_are_two_places() {
        let (dir, mut repo) = repo_on_disk();
        let b = dir.path().join("src/b.ts");
        std::fs::write(&b, "// @spec AUTH-001, AUTH-001\n").unwrap();
        // The load has one citation per place.
        let twice = repo.citations[1].clone();
        repo.citations.push(twice);
        assert_eq!(
            cited(&repo, &DocStore::new()),
            [
                ("a.rs".into(), 0, 11, 19),
                ("b.ts".into(), 0, 9, 17),
                ("b.ts".into(), 0, 19, 27),
            ]
        );
    }

    // @spec CORE-059
    #[test]
    fn a_citation_added_to_a_citing_file_is_listed() {
        let (dir, repo) = repo_on_disk();
        let store = DocStore::new();
        let uri = Url::from_file_path(dir.path().join("src/b.ts")).unwrap();
        store.upsert(
            uri.as_str(),
            "// @spec AUTH-001\n\n// @spec AUTH-001\n".into(),
            2,
        );
        assert_eq!(
            cited(&repo, &store),
            [
                ("a.rs".into(), 0, 11, 19),
                ("b.ts".into(), 0, 9, 17),
                ("b.ts".into(), 2, 9, 17),
            ]
        );
    }

    // @spec CORE-059
    #[test]
    fn a_file_that_lost_the_id_is_left_out() {
        let (dir, mut repo) = repo_on_disk();
        std::fs::write(dir.path().join("src/b.ts"), "// nothing here\n").unwrap();
        // On a line it still has, and past its end.
        for stored in [1, 7] {
            repo.citations[1].line = stored;
            assert_eq!(cited(&repo, &DocStore::new()), [("a.rs".into(), 0, 11, 19)]);
        }
    }

    #[test]
    fn a_file_that_cannot_be_read_gives_each_stored_line() {
        let (dir, mut repo) = repo_on_disk();
        std::fs::remove_file(dir.path().join("src/b.ts")).unwrap();
        std::fs::remove_file(dir.path().join("docs/auth-specs.md")).unwrap();
        let mut second = repo.citations[1].clone();
        second.line = 7;
        repo.citations.push(second);
        let locs = references_at_position(
            &repo,
            &ProjectFiles::of(&repo, &DocStore::new()),
            Path::new("src/x.rs"),
            "// @spec AUTH-001\n",
            position(0, 12),
            true,
        )
        .unwrap();
        let whole_lines = |name: &str| -> Vec<(Position, Position)> {
            locs.iter()
                .filter(|l| l.uri.path().ends_with(name))
                .map(|l| (l.range.start, l.range.end))
                .collect()
        };
        assert_eq!(
            whole_lines("auth-specs.md"),
            [(position(1, 0), position(2, 0))]
        );
        assert_eq!(
            whole_lines("b.ts"),
            [
                (position(0, 0), position(1, 0)),
                (position(6, 0), position(7, 0))
            ]
        );
    }

    #[test]
    fn cursor_on_citation_returns_all_locations() {
        let repo = make_repo(
            &["AUTH-001"],
            vec![
                citation("AUTH-001", "src/a.rs", 12),
                citation("AUTH-001", "tests/b.rs", 5),
            ],
        );
        let text = "// @spec AUTH-001\n";
        let locs = references_at_position(
            &repo,
            &ProjectFiles::of(&repo, &DocStore::new()),
            Path::new("src/x.rs"),
            text,
            position(0, 12),
            true,
        )
        .unwrap();
        // 1 definition + 2 citations.
        assert_eq!(locs.len(), 3);
    }

    #[test]
    fn cursor_on_definition_returns_all_locations() {
        let repo = make_repo(&["AUTH-001"], vec![citation("AUTH-001", "src/a.rs", 12)]);
        // `**AUTH-001**` starts at byte 8; cursor at byte 10 sits inside.
        let text = "- [x] **AUTH-001**: requirement\n";
        let locs = references_at_position(
            &repo,
            &ProjectFiles::of(&repo, &DocStore::new()),
            Path::new("docs/x-specs.md"),
            text,
            position(0, 10),
            true,
        )
        .unwrap();
        assert_eq!(locs.len(), 2);
    }

    #[test]
    fn include_declaration_false_omits_definition() {
        let repo = make_repo(&["AUTH-001"], vec![citation("AUTH-001", "src/a.rs", 12)]);
        let text = "// @spec AUTH-001\n";
        let locs = references_at_position(
            &repo,
            &ProjectFiles::of(&repo, &DocStore::new()),
            Path::new("src/x.rs"),
            text,
            position(0, 12),
            false,
        )
        .unwrap();
        assert_eq!(locs.len(), 1);
        assert!(locs[0].uri.path().ends_with("src/a.rs"));
    }

    #[test]
    fn cursor_outside_any_spec_id_returns_none() {
        let repo = make_repo(&["AUTH-001"], vec![]);
        let text = "// @spec AUTH-001\n";
        assert!(
            references_at_position(
                &repo,
                &ProjectFiles::of(&repo, &DocStore::new()),
                Path::new("src/x.rs"),
                text,
                position(0, 2),
                true
            )
            .is_none()
        );
    }

    #[test]
    fn unknown_spec_at_cursor_returns_empty_when_no_locations() {
        let repo = make_repo(&["AUTH-001"], vec![]);
        let text = "// @spec UNKNOWN-001\n";
        // The spec ID *is* extractable from the cursor (the regex
        // matches), it just doesn't exist in the repo. So we return
        // Some(empty) — the editor displays "no references found"
        // rather than "feature unavailable".
        let locs = references_at_position(
            &repo,
            &ProjectFiles::of(&repo, &DocStore::new()),
            Path::new("src/x.rs"),
            text,
            position(0, 12),
            true,
        )
        .unwrap();
        assert!(locs.is_empty(), "got {locs:?}");
    }

    #[test]
    fn spec_id_at_cursor_ignores_fenced_spec_line() {
        let text = "```\n- [x] **AUTH-001**: example\n```\n- [x] **AUTH-001**: real\n";
        let path = Path::new("docs/x-specs.md");
        assert!(spec_id_at_cursor(path, text, position(1, 10)).is_none());
        assert!(spec_id_at_cursor(path, text, position(3, 10)).is_some());
    }

    #[test]
    fn spec_id_at_cursor_picks_definition_over_citation_when_both_match() {
        // A spec file line like `- [x] **AUTH-001**: …` — the cursor on
        // the ID should resolve via the definition path, even though
        // the line could theoretically also be scanned for citations.
        let text = "- [x] **AUTH-001**: text\n";
        let id = spec_id_at_cursor(Path::new("docs/x-specs.md"), text, position(0, 10)).unwrap();
        assert_eq!(id.as_str(), "AUTH-001");
    }

    #[test]
    fn citation_after_non_ascii_text_resolves_at_its_utf16_column() {
        let text = "// é @spec AUTH-001\n";
        let id = spec_id_at_cursor(Path::new("src/x.rs"), text, position(0, 11)).unwrap();
        assert_eq!(id.as_str(), "AUTH-001");
        assert!(spec_id_at_cursor(Path::new("src/x.rs"), text, position(0, 10)).is_none());
    }
}
