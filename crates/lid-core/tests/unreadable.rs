//! Source files that are not UTF-8 are read, binary ones are passed over,
//! and one the citation scan cannot read is a `schema` warning.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use lid_core::settings::{results_findings, run_checks};
use lid_core::{CheckId, Finding, LidRepo};

fn write(root: &Path, rel: &str, bytes: impl AsRef<[u8]>) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, bytes).unwrap();
}

/// AUTH-001 is implemented; each test adds the files that cite it.
fn project(root: &Path) {
    write(
        root,
        "docs/arrows/index.yaml",
        "schema_version: 2\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\nsettings:\n  results: [junit.xml]\n",
    );
    write(
        root,
        "docs/arrows/auth.md",
        "# auth\n\n## References\n\n### EARS\n- docs/intent/auth/auth-specs.md\n",
    );
    write(
        root,
        "docs/intent/auth/auth-specs.md",
        "# auth\n\n- [x] **AUTH-001**: The system shall log in.\n",
    );
}

const TEST: &str = "// café\n// @spec AUTH-001 é\n#[test]\nfn one() {}\n";

fn latin_1(text: &str) -> Vec<u8> {
    text.chars().map(|c| u8::try_from(c).unwrap()).collect()
}

fn utf_16(text: &str, bytes: fn(u16) -> [u8; 2]) -> Vec<u8> {
    let marked = std::iter::once(0xFEFF).chain(text.encode_utf16());
    marked.flat_map(bytes).collect()
}

// @spec CORE-076
#[test]
fn citations_are_read_from_text_that_is_not_utf_8() {
    for (what, bytes) in [
        ("Latin-1", latin_1(TEST)),
        ("UTF-16LE", utf_16(TEST, u16::to_le_bytes)),
        ("UTF-16BE", utf_16(TEST, u16::to_be_bytes)),
    ] {
        let dir = tempfile::tempdir().unwrap();
        project(dir.path());
        write(dir.path(), "tests/login.rs", bytes);
        let repo = LidRepo::discover(dir.path()).unwrap();
        let cited = repo.citations.iter().map(|c| (c.id.as_str(), c.line));
        assert_eq!(cited.collect::<Vec<_>>(), [("AUTH-001", 2)], "{what}");
        assert_eq!(run_checks(&repo, None), [] as [Finding; 0], "{what}");
    }
}

// @spec CORE-076
#[test]
fn binary_files_are_passed_over() {
    let dir = tempfile::tempdir().unwrap();
    project(dir.path());
    write(dir.path(), "tests/login.rs", TEST);
    let binary = b"\x00\xff\n// @spec NOPE-001\n";
    write(dir.path(), "tests/a.pyc", binary);
    write(dir.path(), "src/b.rs", binary);
    let repo = LidRepo::discover(dir.path()).unwrap();
    assert_eq!(repo.citations.len(), 1, "{:?}", repo.citations);
    assert_eq!(run_checks(&repo, None), [] as [Finding; 0]);
}

// @spec CORE-076
#[test]
fn valid_utf_8_with_a_nul_is_text() {
    let dir = tempfile::tempdir().unwrap();
    project(dir.path());
    write(dir.path(), "tests/login.rs", "\0\n// @spec AUTH-001\n");
    let repo = LidRepo::discover(dir.path()).unwrap();
    let lines: Vec<usize> = repo.citations.iter().map(|c| c.line).collect();
    assert_eq!(lines, [2]);
}

// @spec CORE-043, CORE-076
#[test]
fn a_pinning_test_is_found_in_utf_16() {
    let dir = tempfile::tempdir().unwrap();
    project(dir.path());
    write(
        dir.path(),
        "docs/intent/auth/auth-design.md",
        "# auth\n\n## Relies on\n\n- a plan (Some vendor: its docs). Pinned by `one` and `gone` in `tests/login.rs`.\n",
    );
    write(dir.path(), "tests/login.rs", utf_16(TEST, u16::to_le_bytes));
    let repo = LidRepo::discover(dir.path()).unwrap();
    let findings = run_checks(&repo, Some(&BTreeSet::from([CheckId::Reliance])));
    let messages: Vec<&str> = findings.iter().map(|f| f.message.as_str()).collect();
    assert_eq!(
        messages,
        [
            "auth: reliance entry is pinned by `gone` in `tests/login.rs`, which the file does not contain"
        ]
    );
}

// @spec CORE-076
#[test]
fn a_changed_test_that_is_not_utf_8_makes_its_spec_stale() {
    let dir = tempfile::tempdir().unwrap();
    project(dir.path());
    write(dir.path(), "tests/login.rs", latin_1(TEST));
    let repo = lid_core::lock::LockedRepo::open(dir.path()).unwrap();
    lid_core::stamp::stamp(&repo, None, "ok").unwrap();
    drop(repo);
    let stale = || {
        let repo = LidRepo::discover(dir.path()).unwrap();
        let findings = run_checks(&repo, Some(&BTreeSet::from([CheckId::Staleness])));
        findings.len()
    };
    assert_eq!(stale(), 0);
    let changed = TEST.replace("{}", "{ assert!(true) }");
    write(dir.path(), "tests/login.rs", latin_1(&changed));
    assert_eq!(stale(), 1);
}

/// Without the text of the file the citation would be judged by every case
/// of the file, and `two` fails.
// @spec CORE-034, CORE-076
#[test]
fn a_test_in_a_file_that_is_not_utf_8_is_joined_by_its_name() {
    let dir = tempfile::tempdir().unwrap();
    project(dir.path());
    let two = format!("{TEST}\n#[test]\nfn two() {{}}\n");
    write(dir.path(), "tests/login.rs", latin_1(&two));
    write(
        dir.path(),
        "junit.xml",
        "<testsuite name=\"t\">\n  <testcase name=\"one\" file=\"tests/login.rs\"/>\n  <testcase name=\"two\" file=\"tests/login.rs\"><failure/></testcase>\n</testsuite>\n",
    );
    let repo = LidRepo::discover(dir.path()).unwrap();
    assert_eq!(results_findings(&repo).unwrap(), [] as [Finding; 0]);
}

/// The `schema` messages and their files while `rel` cannot be read. `None`
/// when it can: the tests run as root.
#[cfg(unix)]
fn while_locked(root: &Path, rel: &str) -> Option<Vec<(String, String)>> {
    use std::os::unix::fs::PermissionsExt;
    let path = root.join(rel);
    let mode = fs::metadata(&path).unwrap().permissions();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    let readable = fs::read(&path).is_ok() || fs::read_dir(&path).is_ok();
    let loaded = LidRepo::discover(root);
    fs::set_permissions(&path, mode).unwrap();
    if readable {
        return None;
    }
    let repo = loaded.unwrap();
    let schema = run_checks(&repo, Some(&BTreeSet::from([CheckId::Schema])));
    let found = schema.into_iter().map(|f| {
        assert_eq!(f.severity, lid_core::Severity::Warning);
        assert_eq!(
            f.remediation.as_deref(),
            Some("make it readable, or list it in `.gitignore` or `.ignore`")
        );
        let file = f.location.unwrap().path;
        let file = file.strip_prefix(&repo.root).unwrap().display().to_string();
        (f.message, file)
    });
    Some(found.collect())
}

#[cfg(unix)]
fn locked_project(root: &Path) {
    project(root);
    write(
        root,
        "docs/arrows/auth.md",
        "# auth\n\n## References\n\n### Tests\n- checks/run.txt\n",
    );
    for rel in [
        "tests/login.rs",
        "src/a.rs",
        "checks/run.txt",
        "data/key.pem",
        "build/out.rs",
        ".hidden/a.rs",
        "nested/tests/a.rs",
    ] {
        write(root, rel, "// text\n");
    }
    write(root, ".ignore", "build/\n");
    write(
        root,
        "nested/docs/arrows/index.yaml",
        "schema_version: 2\narrows: {}\n",
    );
}

// @spec CORE-077
#[cfg(unix)]
#[test]
fn a_source_file_or_folder_that_cannot_be_read_is_a_warning() {
    let dir = tempfile::tempdir().unwrap();
    locked_project(dir.path());
    for rel in [
        "tests/login.rs",
        "src/a.rs",
        "checks/run.txt",
        "tests",
        "data",
    ] {
        let Some(found) = while_locked(dir.path(), rel) else {
            return;
        };
        let message = format!(
            "`{rel}` cannot be read (permission denied), so no check sees the citations in it"
        );
        assert_eq!(found, [(message, rel.to_owned())]);
    }
}

// @spec CORE-077
#[cfg(unix)]
#[test]
fn what_the_citation_scan_does_not_need_is_not_reported() {
    let dir = tempfile::tempdir().unwrap();
    locked_project(dir.path());
    for rel in [
        "data/key.pem",
        "build",
        "build/out.rs",
        ".hidden",
        ".hidden/a.rs",
        "nested/tests",
        "nested/tests/a.rs",
    ] {
        let Some(found) = while_locked(dir.path(), rel) else {
            return;
        };
        assert_eq!(found, [], "{rel}");
    }
}

/// Git's own file of a worktree is not a source file, and it is above the
/// project, where `.gitignore` cannot list it.
// @spec CORE-077
#[cfg(unix)]
#[test]
fn what_is_outside_the_project_is_not_reported() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("app");
    project(&root);
    write(dir.path(), ".git", "gitdir: elsewhere\n");
    if let Some(found) = while_locked(&root, "../.git") {
        assert_eq!(found, []);
    }
}
