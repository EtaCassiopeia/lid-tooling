//! `textDocument/definition` for `@spec SPEC-ID` citations and for spec IDs
//! in the `## Relies on` entries of design docs.
//!
//! When the cursor sits inside such a reference, return a
//! [`Location`] pointing at the line in the spec file that defines
//! that spec. The range covers the entire line (column 0 to end of
//! line) so editors that highlight the destination select the whole
//! requirement rather than just one character. The line is where the file's
//! current text defines the spec, unsaved edits included.

use std::path::Path;

use super::files::ProjectFiles;
use super::position::{citation_at, definition_ranges};
use super::references::line_location;
use super::reliance::mention_at;
use lid_core::{LidRepo, SpecId};
use tower_lsp::lsp_types::{GotoDefinitionResponse, Location, Position};

/// Compute the go-to-definition response for the given cursor position.
///
/// Returns `None` when:
/// * the cursor is past EOF or outside any citation or reliance entry,
/// * no spec file that defined the cited ID at the last load still does, or
/// * the spec file path can't be encoded as a `file://` URL (only
///   happens for non-absolute paths, which shouldn't occur for paths
///   produced by `LidRepo::discover`).
pub fn definition_at_position(
    repo: &LidRepo,
    files: &ProjectFiles<'_>,
    path: &Path,
    text: &str,
    position: Position,
) -> Option<GotoDefinitionResponse> {
    let id = citation_at(path, text, position)
        .map(|(_, citation)| citation.id)
        .or_else(|| mention_at(repo, path, text, position).map(|(id, _)| id))?;

    repo.specs
        .iter()
        .find_map(|f| {
            let stored = f.specs.iter().find(|s| s.id == id)?.line;
            spec_location(files, &f.path, stored, &id)
        })
        .map(GotoDefinitionResponse::Scalar)
}

/// The line that defines `id` in the current text of the spec file at `path`,
/// or the 1-based `stored` line when the file cannot be read.
fn spec_location(
    files: &ProjectFiles<'_>,
    path: &Path,
    stored: usize,
    id: &SpecId,
) -> Option<Location> {
    let Some((uri, text)) = files.read(path) else {
        return Some(line_location(files.uri(path)?, stored));
    };
    let line = definition_ranges(&text, id).first()?.start.line;
    Some(line_location(uri, usize::try_from(line).ok()? + 1))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use lid_core::model::{SpecFile, SpecLine, SpecStatus};
    use lid_core::{ArrowIndex, DocStore, Unmapped};
    use tower_lsp::lsp_types::Url;

    use super::*;

    fn repo_with_spec(spec_line_number: usize) -> LidRepo {
        // Use an absolute path so Url::from_file_path succeeds.
        let root = if cfg!(windows) {
            PathBuf::from("C:\\repo")
        } else {
            PathBuf::from("/repo")
        };
        LidRepo {
            root_hld: None,
            skipped: Vec::new(),
            root: root.clone(),
            index: ArrowIndex {
                problems: Vec::new(),
                settings: lid_core::model::Settings::default(),
                schema_version: 1,
                last_updated: None,
                taxonomy: BTreeMap::new(),
                arrows: BTreeMap::new(),
                unmapped: Unmapped::default(),
            },
            specs: vec![SpecFile {
                path: root.join("docs/specs/auth-specs.md"),
                specs: vec![SpecLine {
                    id: SpecId::parse("AUTH-001").unwrap(),
                    status: SpecStatus::Implemented,
                    text: "text".into(),
                    line: spec_line_number,
                }],
                implementing_artifacts: vec![],
                lld: None,
                prefix: None,
                malformed: vec![],
            }],
            llds: vec![],
            arrow_docs: vec![],
            citations: vec![],
            decision_docs: vec![],
        }
    }

    fn definition_at(
        repo: &LidRepo,
        path: &Path,
        text: &str,
        position: Position,
    ) -> Option<GotoDefinitionResponse> {
        let files = ProjectFiles::of(repo, &DocStore::new());
        definition_at_position(repo, &files, path, text, position)
    }

    // @spec CORE-059
    #[test]
    fn a_spec_file_that_lost_the_id_gives_way_to_the_next() {
        let dir = tempfile::tempdir().unwrap();
        let mut repo = repo_with_spec(1);
        repo.root = dir.path().to_path_buf();
        let mut second = repo.specs[0].clone();
        repo.specs[0].path = dir.path().join("a-specs.md");
        second.path = dir.path().join("b-specs.md");
        for file in [&repo.specs[0], &second] {
            std::fs::write(&file.path, "- [x] **AUTH-001**: text\n").unwrap();
        }
        repo.specs.push(second);
        let store = DocStore::new();
        let found = |first: &str| {
            let uri = Url::from_file_path(&repo.specs[0].path).unwrap();
            store.upsert(uri.as_str(), first.into(), 1);
            let resp = definition_at_position(
                &repo,
                &ProjectFiles::of(&repo, &store),
                Path::new("src/x.rs"),
                "// @spec AUTH-001\n",
                position(0, 12),
            );
            let loc = unwrap_scalar(resp.unwrap());
            let name = loc.uri.path().rsplit('/').next().unwrap().to_owned();
            (name, loc.range.start.line)
        };
        assert_eq!(
            found("# Auth\n\n- [x] **AUTH-001**: text\n"),
            ("a-specs.md".to_owned(), 2)
        );
        assert_eq!(found("# Auth\n"), ("b-specs.md".to_owned(), 0));
    }

    // @spec CORE-059
    #[test]
    fn the_stored_line_is_used_only_when_the_file_cannot_be_read() {
        let dir = tempfile::tempdir().unwrap();
        let mut repo = repo_with_spec(5);
        repo.root = dir.path().to_path_buf();
        repo.specs[0].path = dir.path().join("a-specs.md");
        let line = |repo: &LidRepo| {
            definition_at(
                repo,
                Path::new("src/x.rs"),
                "// @spec AUTH-001\n",
                position(0, 12),
            )
            .map(|resp| unwrap_scalar(resp).range.start.line)
        };
        assert_eq!(line(&repo), Some(4));
        std::fs::write(&repo.specs[0].path, "").unwrap();
        assert_eq!(line(&repo), None);
    }

    fn position(line: u32, character: u32) -> Position {
        Position { line, character }
    }

    fn unwrap_scalar(resp: GotoDefinitionResponse) -> Location {
        match resp {
            GotoDefinitionResponse::Scalar(loc) => loc,
            other => panic!("expected scalar, got {other:?}"),
        }
    }

    #[test]
    fn cursor_inside_citation_returns_spec_location() {
        let repo = repo_with_spec(5);
        let text = "// @spec AUTH-001\n";
        let resp = definition_at(&repo, Path::new("src/x.rs"), text, position(0, 12)).unwrap();
        let loc = unwrap_scalar(resp);
        assert!(
            loc.uri.path().ends_with("docs/specs/auth-specs.md"),
            "got: {}",
            loc.uri
        );
        // SpecLine.line = 5 (1-based) → LSP line 4 (0-based).
        assert_eq!(loc.range.start.line, 4);
        assert_eq!(loc.range.end.line, 5);
    }

    #[test]
    fn cursor_outside_citation_returns_none() {
        let repo = repo_with_spec(5);
        let text = "// @spec AUTH-001\n";
        assert!(definition_at(&repo, Path::new("src/x.rs"), text, position(0, 2)).is_none());
    }

    #[test]
    fn cursor_on_unknown_spec_returns_none() {
        let repo = repo_with_spec(5);
        let text = "// @spec UNKNOWN-001\n";
        assert!(definition_at(&repo, Path::new("src/x.rs"), text, position(0, 12)).is_none());
    }

    #[test]
    fn past_eof_returns_none() {
        let repo = repo_with_spec(5);
        let text = "// @spec AUTH-001\n";
        assert!(definition_at(&repo, Path::new("src/x.rs"), text, position(99, 0)).is_none());
    }

    #[test]
    fn line_one_translates_to_lsp_zero() {
        let repo = repo_with_spec(1);
        let text = "// @spec AUTH-001\n";
        let resp = definition_at(&repo, Path::new("src/x.rs"), text, position(0, 12)).unwrap();
        let loc = unwrap_scalar(resp);
        assert_eq!(loc.range.start.line, 0);
        assert_eq!(loc.range.end.line, 1);
    }

    #[test]
    fn citation_after_non_ascii_text_resolves_at_its_utf16_column() {
        let repo = repo_with_spec(3);
        // `AUTH-001` spans UTF-16 columns 11..19 (bytes 12..20).
        let text = "// é @spec AUTH-001\n";
        let loc = unwrap_scalar(
            definition_at(&repo, Path::new("src/x.rs"), text, position(0, 11)).unwrap(),
        );
        assert_eq!(loc.range.start.line, 2);
        assert!(definition_at(&repo, Path::new("src/x.rs"), text, position(0, 10)).is_none());
    }
}
