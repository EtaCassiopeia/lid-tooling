//! Coverage proven by the test runner.
//!
//! `coverage` accepts a spec once a test file cites it; the test may still be
//! skipped, never run, or failing. Given the runner's JUnit results, this
//! joins each implemented spec's test citations to the test cases recorded
//! for those files: a failing case is an error, no result (or only skipped
//! ones) a warning, and a passing one proves the spec.

use std::collections::BTreeSet;
use std::path::Path;

use crate::LidRepo;
use crate::checks::{Category, CheckId, Finding, Location, Severity};
use crate::junit::{Outcome, TestCase};
use crate::model::{CitationKind, SpecStatus};

fn normalize(p: &str) -> String {
    let p = p.replace('\\', "/");
    let mut s = p.as_str();
    while let Some(rest) = s.strip_prefix("./") {
        s = rest;
    }
    s.to_owned()
}

/// `whole` ends with `part` at a `/` boundary (or equals it).
fn path_suffix(whole: &str, part: &str) -> bool {
    !part.is_empty()
        && (whole == part
            || whole
                .strip_suffix(part)
                .is_some_and(|head| head.ends_with('/')))
}

/// Whether `case` reports on the test file at root-relative `rel`.
fn belongs_to(case: &TestCase, rel: &str) -> bool {
    if let Some(file) = &case.file {
        let file = normalize(file);
        // A runner may write the path relative to a subdirectory, or absolute.
        return path_suffix(rel, &file) || path_suffix(&file, rel);
    }
    let Some(class) = &case.classname else {
        return false;
    };
    let class = class.replace("::", "/").replace('.', "/");
    let stem = Path::new(rel).with_extension("");
    path_suffix(&stem.to_string_lossy().replace('\\', "/"), &class)
}

/// The `proven-coverage` findings for `repo` given the test `cases` a run
/// reported. Specs no test cites are left to `coverage`.
#[must_use]
pub fn proven_coverage(repo: &LidRepo, cases: &[TestCase]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for file in &repo.specs {
        for spec in &file.specs {
            if spec.status != SpecStatus::Implemented {
                continue;
            }
            let test_files: BTreeSet<String> = repo
                .citations
                .iter()
                .filter(|c| c.kind == CitationKind::Test && c.id == spec.id)
                .map(|c| {
                    let rel = c.file.strip_prefix(&repo.root).unwrap_or(&c.file);
                    normalize(&rel.to_string_lossy())
                })
                .collect();
            if test_files.is_empty() {
                continue;
            }
            let mut failed = None;
            let mut passed = false;
            let mut skipped = false;
            for rel in &test_files {
                for case in cases.iter().filter(|c| belongs_to(c, rel)) {
                    match case.outcome {
                        Outcome::Failed => {
                            failed.get_or_insert((rel, &case.name));
                        }
                        Outcome::Passed => passed = true,
                        Outcome::Skipped => skipped = true,
                    }
                }
            }
            let id = &spec.id;
            let (severity, message, remediation) = if let Some((rel, name)) = failed {
                (
                    Severity::Error,
                    format!("spec `{id}`: a test in {rel} fails ({name})"),
                    format!("fix the failing test or the code it exercises; `{id}` is not proven"),
                )
            } else if passed {
                continue;
            } else {
                let files = test_files.iter().cloned().collect::<Vec<_>>().join(", ");
                let why = if skipped {
                    "every matching test was skipped"
                } else {
                    "no result names these files"
                };
                (
                    Severity::Warning,
                    format!(
                        "spec `{id}`: no test result covers its test citations in {files} ({why})"
                    ),
                    format!(
                        "run the tests that cite `{id}` and include their JUnit report in the results"
                    ),
                )
            };
            findings.push(Finding {
                check: CheckId::ProvenCoverage,
                severity,
                category: Category::Coverage,
                message,
                location: Some(Location {
                    path: file.path.clone(),
                    line: Some(spec.line),
                }),
                spec: Some(id.clone()),
                remediation: Some(remediation),
                related: Vec::new(),
            });
        }
    }
    findings
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::model::{ArrowIndex, SpecCitation, SpecFile, SpecId, SpecLine, Unmapped};

    fn repo(specs: &[(&str, SpecStatus)], cites: &[(&str, &str, CitationKind)]) -> LidRepo {
        let root = PathBuf::from("/proj");
        LidRepo {
            root_hld: None,
            specs: vec![SpecFile {
                path: root.join("docs/intent/auth/auth-specs.md"),
                specs: specs
                    .iter()
                    .enumerate()
                    .map(|(i, (id, s))| SpecLine {
                        id: SpecId::parse(id).unwrap(),
                        status: *s,
                        text: "The system shall work.".into(),
                        line: i + 5,
                    })
                    .collect(),
                implementing_artifacts: vec![],
                lld: None,
                prefix: None,
                malformed: vec![],
            }],
            index: ArrowIndex {
                problems: Vec::new(),
                settings: crate::model::Settings::default(),
                schema_version: 2,
                last_updated: None,
                taxonomy: std::collections::BTreeMap::new(),
                arrows: std::collections::BTreeMap::new(),
                unmapped: Unmapped::default(),
            },
            root,
            llds: vec![],
            arrow_docs: vec![],
            citations: cites
                .iter()
                .map(|(id, file, kind)| SpecCitation {
                    id: SpecId::parse(id).unwrap(),
                    file: PathBuf::from(file),
                    line: 1,
                    kind: *kind,
                })
                .collect(),
            decision_docs: vec![],
        }
    }

    fn case(file: Option<&str>, classname: Option<&str>, outcome: Outcome) -> TestCase {
        TestCase {
            name: "t".into(),
            classname: classname.map(str::to_owned),
            file: file.map(str::to_owned),
            outcome,
        }
    }

    use SpecStatus::Implemented;

    fn one(cases: &[TestCase]) -> Vec<(Severity, String)> {
        let r = repo(
            &[("AUTH-001", Implemented)],
            &[("AUTH-001", "tests/test_auth.py", CitationKind::Test)],
        );
        proven_coverage(&r, cases)
            .into_iter()
            .map(|f| {
                assert_eq!(f.check, CheckId::ProvenCoverage);
                assert_eq!(f.category, Category::Coverage);
                assert_eq!(f.location.as_ref().unwrap().line, Some(5));
                (f.severity, f.message)
            })
            .collect()
    }

    const NONE: Vec<(crate::checks::Severity, String)> = Vec::new();

    #[test]
    fn a_passing_case_proves_the_spec() {
        assert_eq!(
            one(&[case(Some("./tests/test_auth.py"), None, Outcome::Passed)]),
            NONE
        );
        assert_eq!(
            one(&[case(
                Some("/ci/work/tests/test_auth.py"),
                None,
                Outcome::Passed
            )]),
            NONE
        );
        assert_eq!(
            one(&[case(Some("test_auth.py"), None, Outcome::Passed)]),
            NONE
        );
    }

    #[test]
    fn a_failing_case_is_an_error() {
        let got = one(&[
            case(Some("tests/test_auth.py"), None, Outcome::Passed),
            case(Some("tests\\test_auth.py"), None, Outcome::Failed),
        ]);
        assert_eq!(
            got,
            [(
                Severity::Error,
                "spec `AUTH-001`: a test in tests/test_auth.py fails (t)".to_owned()
            )]
        );
    }

    #[test]
    fn no_result_is_a_warning() {
        let got = one(&[case(Some("tests/test_other.py"), None, Outcome::Passed)]);
        assert_eq!(
            got,
            [(
                Severity::Warning,
                "spec `AUTH-001`: no test result covers its test citations in tests/test_auth.py (no result names these files)".to_owned()
            )]
        );
        // A suffix must stop at a `/`.
        assert_eq!(
            one(&[case(Some("st_auth.py"), None, Outcome::Passed)]).len(),
            1
        );
    }

    #[test]
    fn only_skipped_results_are_a_warning() {
        let got = one(&[case(Some("tests/test_auth.py"), None, Outcome::Skipped)]);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, Severity::Warning);
        assert!(got[0].1.ends_with("(every matching test was skipped)"));
    }

    #[test]
    fn a_classname_matches_the_file_without_extension() {
        let r = repo(
            &[("AUTH-001", Implemented), ("AUTH-002", Implemented)],
            &[
                (
                    "AUTH-001",
                    "src/test/java/com/example/AuthTest.java",
                    CitationKind::Test,
                ),
                ("AUTH-002", "tests/auth_flow.rs", CitationKind::Test),
            ],
        );
        let cases = [
            case(None, Some("com.example.AuthTest"), Outcome::Passed),
            case(None, Some("tests::auth_flow"), Outcome::Failed),
            case(None, Some("example.Other"), Outcome::Failed),
        ];
        let f = proven_coverage(&r, &cases);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].spec.as_ref().unwrap().as_str(), "AUTH-002");
        assert_eq!(f[0].severity, Severity::Error);
    }

    #[test]
    fn specs_without_test_citations_or_not_implemented_are_skipped() {
        let r = repo(
            &[
                ("AUTH-001", Implemented),
                ("AUTH-002", SpecStatus::Open),
                ("AUTH-003", Implemented),
            ],
            &[
                ("AUTH-001", "src/auth.rs", CitationKind::Code),
                ("AUTH-002", "tests/auth.rs", CitationKind::Test),
            ],
        );
        assert_eq!(
            proven_coverage(&r, &[]),
            Vec::<crate::checks::Finding>::new()
        );
    }
}
