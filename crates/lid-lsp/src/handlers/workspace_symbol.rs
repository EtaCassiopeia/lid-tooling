//! `workspace/symbol` for spec IDs.
//!
//! Lists every spec defined in the repository as an LSP
//! `SymbolInformation`. The optional `query` filters by
//! case-insensitive substring against the spec ID — empty query
//! returns everything. An open spec file lists the specs in its buffer.

use std::collections::BTreeSet;

use super::current::spec_lines;
use super::files::ProjectFiles;
use super::references::line_location;
use lid_core::LidRepo;
use tower_lsp::lsp_types::{SymbolInformation, SymbolKind};

/// Build the workspace-symbol response.
///
/// Sorted by spec ID so the editor's quick-open list is stable. A spec file
/// loaded under several paths is listed once.
pub(crate) fn list_symbols(
    repo: &LidRepo,
    files: &ProjectFiles<'_>,
    query: &str,
) -> Vec<SymbolInformation> {
    let needle = query.to_ascii_uppercase();
    let mut symbols: Vec<SymbolInformation> = Vec::new();

    for spec_file in &repo.specs {
        let Some(uri) = files.uri(&spec_file.path) else {
            continue;
        };
        let container = spec_file
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_owned);

        for line in spec_lines(files, spec_file).iter() {
            if !needle.is_empty() && !line.id.as_str().contains(&needle) {
                continue;
            }
            #[allow(deprecated)]
            symbols.push(SymbolInformation {
                name: line.id.to_string(),
                kind: SymbolKind::CONSTANT,
                tags: None,
                deprecated: None,
                location: line_location(uri.clone(), line.line),
                container_name: container.clone(),
            });
        }
    }

    let mut seen = BTreeSet::new();
    symbols.retain(|s| {
        let at = &s.location;
        seen.insert((s.name.clone(), at.uri.clone(), at.range.start.line))
    });
    symbols.sort_by(|a, b| a.name.cmp(&b.name));
    symbols
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use lid_core::model::{SpecFile, SpecLine, SpecStatus};
    use lid_core::{ArrowIndex, DocStore, SpecId, Unmapped};

    use super::*;

    fn root() -> PathBuf {
        if cfg!(windows) {
            PathBuf::from("C:\\repo")
        } else {
            PathBuf::from("/repo")
        }
    }

    fn make_repo(specs_by_file: &[(&str, &[&str])]) -> LidRepo {
        let root = root();
        let specs = specs_by_file
            .iter()
            .map(|(file_rel, ids)| SpecFile {
                path: root.join(file_rel),
                specs: ids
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
            })
            .collect();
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
            citations: vec![],
            decision_docs: vec![],
        }
    }

    fn symbols_of(repo: &LidRepo, query: &str) -> Vec<SymbolInformation> {
        list_symbols(repo, &ProjectFiles::of(repo, &DocStore::new()), query)
    }

    #[test]
    fn empty_query_returns_every_spec_sorted() {
        let repo = make_repo(&[
            ("docs/specs/auth-specs.md", &["AUTH-002", "AUTH-001"]),
            ("docs/specs/billing-specs.md", &["BILL-001"]),
        ]);
        let symbols = symbols_of(&repo, "");
        let names: Vec<_> = symbols.iter().map(|s| s.name.clone()).collect();
        assert_eq!(names, vec!["AUTH-001", "AUTH-002", "BILL-001"]);
    }

    #[test]
    fn query_filters_case_insensitive_substring() {
        let repo = make_repo(&[
            ("docs/specs/auth-specs.md", &["AUTH-001", "AUTH-002"]),
            ("docs/specs/billing-specs.md", &["BILL-001"]),
        ]);
        let symbols = symbols_of(&repo, "auth");
        let names: Vec<_> = symbols.iter().map(|s| s.name.clone()).collect();
        assert_eq!(names, vec!["AUTH-001", "AUTH-002"]);
    }

    #[test]
    fn query_matches_middle_of_id() {
        let repo = make_repo(&[("docs/specs/auth-specs.md", &["AUTH-001", "BILL-001"])]);
        let symbols = symbols_of(&repo, "-00");
        // Both end in `-001`, so substring match catches both.
        assert_eq!(symbols.len(), 2);
    }

    #[test]
    fn an_id_defined_in_two_files_is_listed_for_each() {
        let repo = make_repo(&[
            ("docs/specs/auth-specs.md", &["AUTH-001"]),
            ("docs/specs/login-specs.md", &["AUTH-001"]),
        ]);
        let files: Vec<_> = symbols_of(&repo, "")
            .into_iter()
            .filter_map(|s| s.container_name)
            .collect();
        assert_eq!(files, ["auth-specs.md", "login-specs.md"]);
    }

    #[test]
    fn symbols_carry_container_name() {
        let repo = make_repo(&[("docs/specs/auth-specs.md", &["AUTH-001"])]);
        let symbols = symbols_of(&repo, "");
        assert_eq!(symbols.len(), 1);
        assert_eq!(symbols[0].container_name.as_deref(), Some("auth-specs.md"));
    }

    #[test]
    fn symbol_location_points_at_correct_line() {
        let repo = make_repo(&[("docs/specs/auth-specs.md", &["AUTH-001", "AUTH-002"])]);
        let symbols = symbols_of(&repo, "");
        // SpecLine.line is 1-based (i+1 in the helper, so AUTH-001 = line 1).
        assert_eq!(symbols[0].location.range.start.line, 0);
        assert_eq!(symbols[1].location.range.start.line, 1);
    }

    #[test]
    fn empty_repo_returns_empty_list() {
        let repo = make_repo(&[]);
        let found = symbols_of(&repo, "");
        assert!(found.is_empty(), "{found:?}");
    }
}
