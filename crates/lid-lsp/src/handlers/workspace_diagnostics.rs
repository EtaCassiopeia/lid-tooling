//! Diagnostics for every `lidc check` finding, across the workspace.
//!
//! After each load of the repo the server runs `lid-core`'s full check
//! suite and publishes each finding on its file, whether or not the file is
//! open, so the editor's problem list matches `lidc check`. A load error
//! (malformed YAML, an unsupported `schema_version`) replaces them all with
//! one `load` diagnostic, as `lidc check` reports only the error.
//!
//! The per-buffer producers in [`super::diagnostics`] still run on open
//! buffers, because only they see unsaved edits. For an open file they own
//! the checks in [`BUFFER_OWNED`], and [`merge`] drops the workspace
//! findings of those checks so nothing shows twice.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use lid_core::LidError;
use lid_core::checks::{CheckId, Finding, Severity};
use tower_lsp::lsp_types::{Diagnostic, DiagnosticSeverity, NumberOrString, Position, Range};

/// Diagnostic code of a repo load error.
pub const LOAD_CODE: &str = "load";

/// Checks the per-buffer producers report for open files.
pub const BUFFER_OWNED: [CheckId; 3] = [
    CheckId::ReverseOrphan,
    CheckId::Coverage,
    CheckId::SpecStatusCounts,
];

/// A workspace diagnostic and the check it came from (`None` for a load
/// error).
#[derive(Debug, Clone, PartialEq)]
pub struct WorkspaceDiagnostic {
    pub check: Option<CheckId>,
    pub diagnostic: Diagnostic,
}

/// Workspace diagnostics by absolute file path.
pub type WorkspaceMap = BTreeMap<PathBuf, Vec<WorkspaceDiagnostic>>;

/// The file a finding without a location is shown on.
fn index_path(root: &Path) -> PathBuf {
    root.join("docs").join("arrows").join("index.yaml")
}

fn absolute(root: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    }
}

/// The whole of 1-based `line`, or the first line when there is none.
fn line_range(line: Option<usize>) -> Range {
    let start = line
        .and_then(|l| l.checked_sub(1))
        .and_then(|l| u32::try_from(l).ok())
        .unwrap_or(0);
    Range {
        start: Position {
            line: start,
            character: 0,
        },
        end: Position {
            line: start.saturating_add(1),
            character: 0,
        },
    }
}

fn severity(s: Severity) -> DiagnosticSeverity {
    match s {
        Severity::Error => DiagnosticSeverity::ERROR,
        Severity::Warning => DiagnosticSeverity::WARNING,
        Severity::Info => DiagnosticSeverity::INFORMATION,
    }
}

/// `f` as a diagnostic over its whole line, with its remediation appended.
#[must_use]
pub fn finding_to_diagnostic(f: &Finding) -> Diagnostic {
    let message = match &f.remediation {
        Some(fix) => format!("{}\nFix: {fix}", f.message),
        None => f.message.clone(),
    };
    Diagnostic {
        range: line_range(f.location.as_ref().and_then(|l| l.line)),
        severity: Some(severity(f.severity)),
        code: Some(NumberOrString::String(f.check.as_str().to_owned())),
        source: Some(env!("CARGO_PKG_NAME").to_owned()),
        message,
        related_information: related_information(f),
        ..Diagnostic::default()
    }
}

/// `f.related` as LSP related information, so an editor can jump to the
/// other location (the first definition of a duplicated ID).
fn related_information(
    f: &Finding,
) -> Option<Vec<tower_lsp::lsp_types::DiagnosticRelatedInformation>> {
    let items: Vec<_> = f
        .related
        .iter()
        .filter_map(|l| {
            let uri = tower_lsp::lsp_types::Url::from_file_path(&l.path).ok()?;
            Some(tower_lsp::lsp_types::DiagnosticRelatedInformation {
                location: tower_lsp::lsp_types::Location {
                    uri,
                    range: line_range(l.line),
                },
                message: "related location".to_owned(),
            })
        })
        .collect();
    (!items.is_empty()).then_some(items)
}

/// Findings by file: relative paths join `root`, and findings without a
/// location go on `docs/arrows/index.yaml`.
#[must_use]
pub fn group_findings(root: &Path, findings: &[Finding]) -> WorkspaceMap {
    let mut out = WorkspaceMap::new();
    for f in findings {
        let path = f
            .location
            .as_ref()
            .map_or_else(|| index_path(root), |l| absolute(root, &l.path));
        out.entry(path).or_default().push(WorkspaceDiagnostic {
            check: Some(f.check),
            diagnostic: finding_to_diagnostic(f),
        });
    }
    out
}

/// One `load` error diagnostic on the file `err` names, or on
/// `docs/arrows/index.yaml` when it names none.
#[must_use]
pub fn load_error_diagnostics(root: &Path, err: &LidError) -> WorkspaceMap {
    let location = err.location();
    let path = location
        .as_ref()
        .map_or_else(|| index_path(root), |l| absolute(root, &l.path));
    let diagnostic = Diagnostic {
        range: line_range(location.and_then(|l| l.line)),
        severity: Some(DiagnosticSeverity::ERROR),
        code: Some(NumberOrString::String(LOAD_CODE.to_owned())),
        source: Some(env!("CARGO_PKG_NAME").to_owned()),
        message: err.to_string(),
        ..Diagnostic::default()
    };
    WorkspaceMap::from([(
        path,
        vec![WorkspaceDiagnostic {
            check: None,
            diagnostic,
        }],
    )])
}

/// Whether `map` is a load error, which stands in place of every finding.
#[must_use]
pub fn is_load_error(map: &WorkspaceMap) -> bool {
    map.values().flatten().any(|w| w.check.is_none())
}

/// What to publish for one file: its workspace diagnostics, and for an open
/// file (`buffer` is `Some`) the buffer producers' diagnostics in place of
/// the workspace findings of [`BUFFER_OWNED`] checks.
#[must_use]
pub fn merge(
    workspace: &[WorkspaceDiagnostic],
    buffer: Option<Vec<Diagnostic>>,
) -> Vec<Diagnostic> {
    let open = buffer.is_some();
    let mut out: Vec<Diagnostic> = workspace
        .iter()
        .filter(|w| !(open && w.check.is_some_and(|c| BUFFER_OWNED.contains(&c))))
        .map(|w| w.diagnostic.clone())
        .collect();
    out.extend(buffer.unwrap_or_default());
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use lid_core::checks::{Category, Location};

    use super::*;

    fn finding(
        check: CheckId,
        severity: Severity,
        path: Option<&str>,
        line: Option<usize>,
    ) -> Finding {
        Finding {
            related: Vec::new(),
            check,
            severity,
            category: Category::Schema,
            message: "msg".into(),
            location: path.map(|p| Location {
                path: PathBuf::from(p),
                line,
            }),
            spec: None,
            remediation: None,
        }
    }

    fn code(d: &Diagnostic) -> &str {
        match &d.code {
            Some(NumberOrString::String(s)) => s,
            _ => panic!("no string code"),
        }
    }

    #[test]
    fn severities_map_one_to_one() {
        for (s, want) in [
            (Severity::Error, DiagnosticSeverity::ERROR),
            (Severity::Warning, DiagnosticSeverity::WARNING),
            (Severity::Info, DiagnosticSeverity::INFORMATION),
        ] {
            let d = finding_to_diagnostic(&finding(CheckId::Dag, s, None, None));
            assert_eq!(d.severity, Some(want));
        }
    }

    #[test]
    fn the_range_covers_the_one_based_line() {
        let d = finding_to_diagnostic(&finding(
            CheckId::Dag,
            Severity::Error,
            Some("/r/a.md"),
            Some(3),
        ));
        assert_eq!(d.range, line_range(Some(3)));
        assert_eq!((d.range.start.line, d.range.end.line), (2, 3));
        assert_eq!((d.range.start.character, d.range.end.character), (0, 0));
        let d = finding_to_diagnostic(&finding(
            CheckId::Dag,
            Severity::Error,
            Some("/r/a.md"),
            None,
        ));
        assert_eq!((d.range.start.line, d.range.end.line), (0, 1));
    }

    #[test]
    fn code_source_and_remediation() {
        let mut f = finding(CheckId::ReferenceCoherence, Severity::Error, None, None);
        f.remediation = Some("fix the path".into());
        let d = finding_to_diagnostic(&f);
        assert_eq!(code(&d), "reference-coherence");
        assert_eq!(d.source.as_deref(), Some("lid-lsp"));
        assert_eq!(d.message, "msg\nFix: fix the path");
    }

    #[test]
    fn findings_group_by_file_with_fallbacks() {
        let root = Path::new("/r");
        let map = group_findings(
            root,
            &[
                finding(CheckId::Dag, Severity::Error, None, None),
                finding(CheckId::Orphan, Severity::Warning, Some("docs/a.md"), None),
                finding(
                    CheckId::Schema,
                    Severity::Error,
                    Some("/r/docs/arrows/index.yaml"),
                    Some(4),
                ),
            ],
        );
        let keys: Vec<&Path> = map.keys().map(PathBuf::as_path).collect();
        assert_eq!(
            keys,
            vec![
                Path::new("/r/docs/a.md"),
                Path::new("/r/docs/arrows/index.yaml")
            ]
        );
        let index = &map[Path::new("/r/docs/arrows/index.yaml")];
        assert_eq!(index.len(), 2);
        assert_eq!(index[0].check, Some(CheckId::Dag));
    }

    #[test]
    fn merge_drops_buffer_owned_checks_only_for_open_files() {
        let ws: Vec<WorkspaceDiagnostic> = [
            CheckId::ReverseOrphan,
            CheckId::Coverage,
            CheckId::SpecStatusCounts,
            CheckId::Orphan,
        ]
        .into_iter()
        .map(|c| WorkspaceDiagnostic {
            check: Some(c),
            diagnostic: finding_to_diagnostic(&finding(c, Severity::Warning, None, None)),
        })
        .chain(std::iter::once(WorkspaceDiagnostic {
            check: None,
            diagnostic: Diagnostic::default(),
        }))
        .collect();
        assert_eq!(merge(&ws, None).len(), 5);

        let buffer = vec![Diagnostic {
            message: "buffer".into(),
            ..Diagnostic::default()
        }];
        let merged = merge(&ws, Some(buffer));
        let kept: Vec<String> = merged
            .iter()
            .map(|d| {
                d.code
                    .as_ref()
                    .map_or_else(|| d.message.clone(), |_| code(d).to_owned())
            })
            .collect();
        assert_eq!(
            kept,
            vec!["orphan".to_owned(), String::new(), "buffer".to_owned()]
        );
    }

    #[test]
    fn load_errors_fall_back_to_the_index() {
        let root = Path::new("/r");
        let map = load_error_diagnostics(
            root,
            &LidError::UnsupportedSchemaVersion {
                found: 9,
                supported: &[2],
            },
        );
        let (path, diags) = map.iter().next().unwrap();
        assert_eq!(path, Path::new("/r/docs/arrows/index.yaml"));
        assert_eq!(code(&diags[0].diagnostic), LOAD_CODE);
        assert_eq!(
            diags[0].diagnostic.severity,
            Some(DiagnosticSeverity::ERROR)
        );
        assert!(diags[0].diagnostic.message.contains("schema_version 9"));
        assert_eq!(diags[0].check, None);
    }

    #[test]
    fn load_errors_sit_on_the_file_and_line_they_name() {
        let map = load_error_diagnostics(
            Path::new("/r"),
            &LidError::Markdown {
                path: PathBuf::from("docs/intent/a/a-specs.md"),
                line: 7,
                source: "bad id".into(),
            },
        );
        let diags = &map[Path::new("/r/docs/intent/a/a-specs.md")];
        assert_eq!(diags[0].diagnostic.range.start.line, 6);
    }

    #[test]
    fn only_a_load_error_is_one() {
        let error = LidError::NotALidRepo {
            start: PathBuf::from("/repo"),
        };
        assert!(is_load_error(&load_error_diagnostics(
            Path::new("/repo"),
            &error
        )));
        let found = finding(CheckId::Schema, Severity::Error, Some("a.md"), Some(1));
        let map = group_findings(Path::new("/repo"), &[found]);
        assert_eq!(map.len(), 1);
        assert!(!is_load_error(&map));
        assert!(!is_load_error(&WorkspaceMap::new()));
    }
}
