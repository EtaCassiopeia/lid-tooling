//! `implementing_artifacts` check.
//!
//! Verifies that every path listed under `implementing_artifacts` in a
//! spec file (`*-specs.md`) actually exists on disk, and that every glob
//! listed there matches a file. Stale references silently accumulate after
//! files are renamed or deleted; this check surfaces them as `Error`
//! findings so they get fixed.

use std::path::Path;

use crate::LidRepo;
use crate::glob::{self, GlobError};

use super::{Category, Check, CheckId, Finding, Location, Severity};

pub struct ImplementingArtifactsCheck;

impl Check for ImplementingArtifactsCheck {
    fn id(&self) -> CheckId {
        CheckId::ImplementingArtifacts
    }

    fn run(&self, repo: &LidRepo) -> Vec<Finding> {
        let mut findings = Vec::new();
        for spec_file in &repo.specs {
            for artifact in &spec_file.implementing_artifacts {
                let Some(problem) = problem(&repo.root, artifact) else {
                    continue;
                };
                findings.push(Finding {
                    related: Vec::new(),
                    check: CheckId::ImplementingArtifacts,
                    severity: Severity::Error,
                    category: Category::References,
                    message: format!(
                        "`{}` declares implementing artifact `{}` {problem}",
                        display_relative(repo, &spec_file.path),
                        artifact.display()
                    ),
                    location: Some(Location {
                        path: spec_file.path.clone(),
                        line: None,
                    }),
                    spec: None,
                    remediation: Some(
                        "create the referenced file or remove it from implementing_artifacts"
                            .to_owned(),
                    ),
                });
            }
        }
        findings
    }
}

/// What is wrong with `artifact`, a path or a glob relative to `root`; `None`
/// when it exists. A path that exists as written is never read as a glob.
fn problem(root: &Path, artifact: &Path) -> Option<String> {
    if root.join(artifact).exists() {
        return None;
    }
    let pattern = artifact.to_string_lossy();
    if !pattern.contains('*') {
        return Some("which does not exist".to_owned());
    }
    match glob::require_match(root, &star_only(&pattern)) {
        Ok(()) => None,
        Err(GlobError::NoMatch) => Some("but no file matches it".to_owned()),
        Err(e) => Some(format!("which cannot be searched for: {e}")),
    }
}

/// `pattern` with every glob character but `*` matching itself: paths such
/// as `app/[slug]/page.tsx` are common.
fn star_only(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len());
    for c in pattern.chars() {
        if matches!(c, '[' | ']' | '{' | '}' | '?') {
            out.extend(['[', c, ']']);
        } else {
            out.push(c);
        }
    }
    out
}

fn display_relative(repo: &LidRepo, path: &Path) -> String {
    repo.display_path(path)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::PathBuf;

    use super::*;
    use crate::model::{ArrowIndex, SpecFile, Unmapped};
    use crate::repo::LidRepo;

    fn make_repo(root: PathBuf, spec_files: Vec<SpecFile>) -> LidRepo {
        LidRepo {
            root_hld: None,
            skipped: Vec::new(),
            root,
            index: ArrowIndex {
                problems: Vec::new(),
                settings: crate::model::Settings::default(),
                schema_version: 2,
                last_updated: None,
                taxonomy: BTreeMap::new(),
                arrows: BTreeMap::new(),
                unmapped: Unmapped::default(),
            },
            specs: spec_files,
            llds: vec![],
            arrow_docs: vec![],
            citations: vec![],
            decision_docs: vec![],
        }
    }

    #[test]
    fn missing_artifact_produces_error_finding() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let repo = make_repo(
            root.clone(),
            vec![SpecFile {
                path: root.join("docs/intent/auth/auth-specs.md"),
                specs: vec![],
                implementing_artifacts: vec![PathBuf::from("src/auth.rs")],
                lld: None,
                prefix: None,
                malformed: vec![],
            }],
        );

        let findings = ImplementingArtifactsCheck.run(&repo);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].severity, Severity::Error);
        assert_eq!(findings[0].check, CheckId::ImplementingArtifacts);
        assert!(
            findings[0].message.contains("src/auth.rs"),
            "got: {}",
            findings[0].message
        );
    }

    #[test]
    fn existing_artifact_produces_no_finding() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/auth.rs"), "// stub\n").unwrap();

        let repo = make_repo(
            root.clone(),
            vec![SpecFile {
                path: root.join("docs/intent/auth/auth-specs.md"),
                specs: vec![],
                implementing_artifacts: vec![PathBuf::from("src/auth.rs")],
                lld: None,
                prefix: None,
                malformed: vec![],
            }],
        );

        let findings = ImplementingArtifactsCheck.run(&repo);
        assert!(
            findings.is_empty(),
            "expected no findings, got {findings:?}"
        );
    }

    #[test]
    fn no_implementing_artifacts_produces_no_finding() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let repo = make_repo(
            root.clone(),
            vec![SpecFile {
                path: root.join("docs/intent/auth/auth-specs.md"),
                specs: vec![],
                implementing_artifacts: vec![],
                lld: None,
                prefix: None,
                malformed: vec![],
            }],
        );

        let findings = ImplementingArtifactsCheck.run(&repo);
        assert!(findings.is_empty(), "{findings:?}");
    }

    #[test]
    fn absolute_artifact_path_is_checked_directly() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let abs_path = root.join("src/auth.rs");

        let repo = make_repo(
            root.clone(),
            vec![SpecFile {
                path: root.join("docs/intent/auth/auth-specs.md"),
                specs: vec![],
                implementing_artifacts: vec![abs_path.clone()],
                lld: None,
                prefix: None,
                malformed: vec![],
            }],
        );

        let findings = ImplementingArtifactsCheck.run(&repo);
        assert_eq!(findings.len(), 1, "absolute missing path should still flag");
    }

    #[test]
    fn multiple_artifacts_each_checked_independently() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/exists.rs"), "// stub\n").unwrap();

        let repo = make_repo(
            root.clone(),
            vec![SpecFile {
                path: root.join("docs/intent/auth/auth-specs.md"),
                specs: vec![],
                implementing_artifacts: vec![
                    PathBuf::from("src/exists.rs"),
                    PathBuf::from("src/missing.rs"),
                ],
                lld: None,
                prefix: None,
                malformed: vec![],
            }],
        );

        let findings = ImplementingArtifactsCheck.run(&repo);
        assert_eq!(findings.len(), 1);
        assert!(findings[0].message.contains("src/missing.rs"));
    }

    /// The messages reported for a spec file with these artifact bullets.
    fn messages_in(root: &Path, bullets: &str) -> Vec<String> {
        messages_for(root, &format!("\n{bullets}"))
    }

    /// The messages reported for a spec file whose artifacts header goes on
    /// with `rest`.
    fn messages_for(root: &Path, rest: &str) -> Vec<String> {
        let content = format!("# s\n\n**Implementing artifacts**:{rest}\n");
        let spec_file = crate::parse::markdown::parse_spec_file(&content, &root.join("s-specs.md"));
        let findings =
            ImplementingArtifactsCheck.run(&make_repo(root.to_path_buf(), vec![spec_file]));
        assert!(findings.iter().all(|f| f.severity == Severity::Error));
        findings.into_iter().map(|f| f.message).collect()
    }

    /// [`messages_in`] for a project holding `files`.
    fn messages(files: &[&str], bullets: &str) -> Vec<String> {
        let dir = tempfile::tempdir().unwrap();
        for f in files {
            let path = dir.path().join(f);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }
        messages_in(dir.path(), bullets)
    }

    #[test]
    fn a_bullet_with_a_note_is_checked_without_it() {
        assert_eq!(messages(&["site/x.js"], "- site/x.js (reads it)"), [""; 0]);
        assert_eq!(
            messages(&[], "- site/x.js (reads it)"),
            ["`s-specs.md` declares implementing artifact `site/x.js` which does not exist"]
        );
    }

    #[test]
    fn a_glob_needs_one_matching_file() {
        let bullet = "- t/events-*.jsonl";
        assert_eq!(messages(&["t/events-1.jsonl"], bullet), [""; 0]);
        assert_eq!(
            messages(&["t/other.jsonl"], bullet),
            [
                "`s-specs.md` declares implementing artifact `t/events-*.jsonl` but no file matches it"
            ]
        );
        assert_eq!(messages(&["site/a/b/c.njk"], "- site/**"), [""; 0]);
        assert_eq!(messages(&["other/c.njk"], "- site/**").len(), 1);
    }

    // @spec CORE-045
    #[test]
    fn artifacts_on_the_header_line_are_checked() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src/a.rs"), "").unwrap();
        assert_eq!(messages_for(dir.path(), " `src/a.rs`, `src/*.rs`"), [""; 0]);
        assert_eq!(
            messages_for(
                dir.path(),
                " `src/a.rs`, `src/gone.rs`, `t/*.rs`\n- src/b.rs"
            ),
            [
                "`s-specs.md` declares implementing artifact `src/gone.rs` which does not exist",
                "`s-specs.md` declares implementing artifact `t/*.rs` but no file matches it",
                "`s-specs.md` declares implementing artifact `src/b.rs` which does not exist",
            ]
        );
    }

    #[test]
    fn a_glob_matches_gitignored_files() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".git")).unwrap();
        fs::create_dir_all(dir.path().join("site/_site")).unwrap();
        fs::write(dir.path().join(".gitignore"), "_site/\n").unwrap();
        fs::write(dir.path().join("site/_site/index.html"), "").unwrap();
        // The second walk starts above the ignored folder and must enter it.
        for bullet in ["- site/_site/** (build output)", "- site/**/*.html"] {
            assert_eq!(messages_in(dir.path(), bullet), [""; 0], "{bullet}");
        }
    }

    #[test]
    fn only_a_star_makes_a_path_a_glob() {
        assert_eq!(
            messages(&["app/[slug]/page.tsx"], "- app/[slug]/page.tsx"),
            [""; 0]
        );
        assert_eq!(
            messages(&["app/s/page.tsx"], "- app/[slug]/page.tsx"),
            [
                "`s-specs.md` declares implementing artifact `app/[slug]/page.tsx` which does not exist"
            ]
        );
        // Beside a `*` the other glob characters still match themselves.
        assert_eq!(
            messages(&["app/[slug]/{a}/page.tsx"], "- app/[slug]/{a}/*.tsx"),
            [""; 0]
        );
        assert_eq!(
            messages(&["app/s/a/page.tsx"], "- app/[slug]/{a}/*.tsx").len(),
            1
        );
        assert_eq!(messages(&["src/ab.rs"], "- src/a?*").len(), 1);
    }

    // On Windows a trailing backslash is a separator, not a bad escape.
    #[cfg(unix)]
    #[test]
    fn an_invalid_glob_is_a_finding() {
        let got = messages(&["src/a.rs"], "- src/*\\");
        assert_eq!(got.len(), 1);
        assert!(
            got[0].starts_with(
                "`s-specs.md` declares implementing artifact `src/*\\` which cannot be searched for: "
            ),
            "{got:?}"
        );
    }
}
