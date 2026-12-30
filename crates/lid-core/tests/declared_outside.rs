//! `### Tests` and `### Code` entries that lead out of the project are one
//! `schema` warning, which does not tell what exists outside.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use lid_core::settings::run_checks;
use lid_core::{CheckId, LidRepo, Severity};

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

/// `proj/`, whose links `out`, `.out` and `deep` lead to folders beside it,
/// and `in` and `seen` to folders in it.
fn parent() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("proj");
    write(
        &root,
        "docs/arrows/index.yaml",
        "schema_version: 2\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n",
    );
    write(&root, ".github/workflows/ci.yml", "");
    write(&root, "e2e/a.ts", "");
    symlink("../outside", root.join("out")).unwrap();
    symlink("../outside", root.join(".out")).unwrap();
    symlink("../outside/deep", root.join("deep")).unwrap();
    symlink(".github", root.join("in")).unwrap();
    symlink("e2e", root.join("seen")).unwrap();
    dir
}

/// `(check, severity, message, fix)` of the findings of the two checks about
/// references, with `references` in the arrow doc.
fn run(root: &Path, references: &str) -> Vec<(CheckId, Severity, String, String)> {
    write(
        root,
        "docs/arrows/auth.md",
        &format!("# auth\n\n## References\n\n{references}"),
    );
    let repo = LidRepo::discover(root).unwrap();
    let checks = [CheckId::Schema, CheckId::ReferenceCoherence];
    run_checks(&repo, Some(&checks.into()))
        .into_iter()
        .map(|f| (f.check, f.severity, f.message, f.remediation.unwrap()))
        .collect()
}

/// [`run`] while the files outside exist, then without them: the findings
/// must be the same.
fn run_twice(references: &str) -> Vec<(CheckId, Severity, String, String)> {
    let dir = parent();
    let root = dir.path().join("proj");
    let references = references.replace("ABSOLUTE", dir.path().to_str().unwrap());
    write(dir.path(), "outside/x.rs", "");
    write(dir.path(), "outside/deep/y.rs", "");
    write(dir.path(), "outside/z.rs", "");
    let present = run(&root, &references);
    fs::remove_dir_all(dir.path().join("outside")).unwrap();
    assert_eq!(present, run(&root, &references), "{references}");
    present
        .into_iter()
        .map(|(c, s, m, f)| (c, s, m.replace(dir.path().to_str().unwrap(), "ABSOLUTE"), f))
        .collect()
}

fn warning(path: &str) -> (CheckId, Severity, String, String) {
    (
        CheckId::Schema,
        Severity::Warning,
        format!(
            "arrow `docs/arrows/auth.md` lists `{path}` as tests or code, which leads outside the project or through a broken link; it has no effect"
        ),
        "write the path relative to the project root, copy the file into the project, or remove the reference".to_owned(),
    )
}

// @spec CORE-078
#[test]
fn an_entry_that_leads_out_is_one_warning_whatever_exists_there() {
    for path in [
        "../outside/",
        "../outside/*.rs",
        "../outside/gone.rs",
        "ABSOLUTE/outside/x.rs",
        "e2e/../../outside/x.rs",
        "out/",
        "out/x.rs",
        ".out/x.rs",
    ] {
        for section in ["Tests", "Code"] {
            let found = run_twice(&format!("### {section}\n- `{path}`\n"));
            assert_eq!(found, [warning(path)], "{section}");
        }
    }
}

// @spec CORE-078
#[test]
fn an_entry_in_both_sections_is_one_warning() {
    let found = run_twice("### Tests\n- `../outside/` — helpers\n\n### Code\n- ../outside/\n");
    assert_eq!(found, [warning("../outside/")]);
}

#[test]
fn an_entry_through_a_broken_link_is_one_warning() {
    let dir = parent();
    let root = dir.path().join("proj");
    symlink("e2e/nothing", root.join("broken")).unwrap();
    assert_eq!(
        run(&root, "### Code\n- broken/a.rs\n"),
        [warning("broken/a.rs")]
    );
}

/// `deep/../z.rs` is `z.rs`, though the disk finds `outside/z.rs` there.
// @spec CORE-078
#[test]
fn a_parent_of_a_link_is_resolved_by_name() {
    let found = run_twice("### Code\n- deep/../z.rs\n");
    let messages: Vec<&str> = found.iter().map(|(_, _, m, _)| m.as_str()).collect();
    assert_eq!(
        messages,
        ["arrow `docs/arrows/auth.md` cites missing Code reference `deep/../z.rs`"]
    );
}

#[test]
fn an_entry_in_the_project_is_looked_up_also_when_it_is_hidden() {
    let dir = parent();
    let root = dir.path().join("proj");
    for path in [
        ".github/workflows/ci.yml",
        ".github/",
        "e2e/",
        "seen/a.ts",
        "in/workflows/ci.yml",
        fs::canonicalize(&root)
            .unwrap()
            .join("e2e/a.ts")
            .to_str()
            .unwrap(),
    ] {
        assert_eq!(run(&root, &format!("### Code\n- {path}\n")), [], "{path}");
    }
    for path in [".github/gone.yml", "gone/x.rs", "seen/gone.ts", "e2e/*.ts"] {
        let found = run(&root, &format!("### Tests\n- {path}\n"));
        let found: Vec<_> = found
            .iter()
            .map(|(c, s, m, _)| (*c, *s, m.as_str()))
            .collect();
        let message = format!("arrow `docs/arrows/auth.md` cites missing Tests reference `{path}`");
        assert_eq!(
            found,
            [(
                CheckId::ReferenceCoherence,
                Severity::Error,
                message.as_str()
            )]
        );
    }
}
