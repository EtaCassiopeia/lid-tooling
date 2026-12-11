//! Integration tests for `lidc stamp` and the `staleness` check.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::Path;

use assert_cmd::Command;

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

/// AUTH-001 and AUTH-002 are implemented and tested; AUTH-003 is open.
fn project(root: &Path) {
    write(
        root,
        "docs/arrows/index.yaml",
        "schema_version: 2\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n",
    );
    write(root, "docs/arrows/auth.md", "# auth\n");
    write(
        root,
        "docs/intent/auth/auth-specs.md",
        "# auth\n\n- [x] **AUTH-001**: The system shall log in.\n- [x] **AUTH-002**: The system shall log out.\n- [ ] **AUTH-003**: The system shall remember.\n",
    );
    write(
        root,
        "tests/auth.rs",
        "// @spec AUTH-001\n#[test]\nfn logs_in() {\n    assert!(login());\n}\n\n// @spec AUTH-002\n#[test]\nfn logs_out() {\n    assert!(logout());\n}\n",
    );
}

fn lidc(root: &Path, args: &[&str]) -> (Option<i32>, serde_json::Value) {
    let out = Command::cargo_bin("lidc")
        .unwrap()
        .arg("--root")
        .arg(root)
        .arg("--json")
        .args(args)
        .output()
        .unwrap();
    let v = serde_json::from_slice(&out.stdout).unwrap_or(serde_json::Value::Null);
    (out.status.code(), v)
}

fn staleness(root: &Path) -> Vec<(String, String)> {
    let (_, v) = lidc(root, &["check", "--only", "staleness", "--fail-on", "info"]);
    v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            assert_eq!(f["check"], "staleness", "{v}");
            (
                f["spec"].as_str().unwrap_or_default().to_owned(),
                f["severity"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

// @spec CLI-026, CORE-029, CORE-030
#[test]
fn stamp_records_hashes_and_check_reports_a_changed_test() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    project(root);

    // No stamps file: staleness is silent.
    assert_eq!(staleness(root), []);

    let (code, v) = lidc(root, &["stamp"]);
    assert_eq!(code, Some(0), "{v}");
    assert_eq!(v["path"], "docs/arrows/stamps.yaml", "{v}");
    let stamped = v["stamped"].as_array().unwrap();
    let ids: Vec<&str> = stamped.iter().map(|s| s["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["AUTH-001", "AUTH-002"], "{v}");
    assert_eq!(stamped[0]["verdict"], "ok", "{v}");
    assert_eq!(stamped[0]["hash"].as_str().unwrap().len(), 16, "{v}");
    let file = fs::read_to_string(root.join("docs/arrows/stamps.yaml")).unwrap();
    assert!(
        file.starts_with("version: 1\nstamps:\n  AUTH-001:\n"),
        "{file}"
    );
    assert_eq!(staleness(root), []);

    // Edit the test of AUTH-002.
    let test_file = root.join("tests/auth.rs");
    let text = fs::read_to_string(&test_file).unwrap();
    fs::write(&test_file, text.replace("assert!(logout())", "logout();")).unwrap();
    assert_eq!(staleness(root), [("AUTH-002".into(), "warning".into())]);

    // The default check run includes it.
    let out = Command::cargo_bin("lidc")
        .unwrap()
        .arg("--root")
        .arg(root)
        .arg("check")
        .output()
        .unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(
        stdout.contains(
            "spec `AUTH-002` or a test citing it changed since it was stamped (verdict: ok)"
        ),
        "{stdout}"
    );
    assert!(stdout.contains("lidc stamp AUTH-002"), "{stdout}");

    // Re-stamping only AUTH-002, with a verdict, clears it and keeps AUTH-001.
    let out = Command::cargo_bin("lidc")
        .unwrap()
        .arg("--root")
        .arg(root)
        .args(["stamp", "AUTH-002", "--verdict", "reviewed"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.starts_with("AUTH-002  "), "{stdout}");
    assert!(stdout.contains("  reviewed\n"), "{stdout}");
    assert_eq!(staleness(root), []);
    let file = fs::read_to_string(root.join("docs/arrows/stamps.yaml")).unwrap();
    assert!(
        file.contains("AUTH-001:") && file.contains("verdict: reviewed"),
        "{file}"
    );

    // Dropping a stamped spec's marker makes its stamp obsolete.
    let specs_file = root.join("docs/intent/auth/auth-specs.md");
    let text = fs::read_to_string(&specs_file).unwrap();
    fs::write(
        &specs_file,
        text.replace("- [x] **AUTH-001**", "- [ ] **AUTH-001**"),
    )
    .unwrap();
    assert_eq!(staleness(root), [("AUTH-001".into(), "warning".into())]);
}

// @spec CLI-027
#[test]
fn stamping_an_open_or_unknown_spec_exits_2_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    project(root);

    for id in ["AUTH-003", "AUTH-999", "not-an-id"] {
        let (code, v) = lidc(root, &["stamp", "AUTH-001", id]);
        assert_eq!(code, Some(2), "{id}: {v}");
        assert!(v["error"]["message"].is_string(), "{v}");
    }
    assert!(!root.join("docs/arrows/stamps.yaml").exists());
}

// @spec CORE-031
#[test]
fn an_unreadable_stamps_file_is_one_error() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    project(root);
    write(root, "docs/arrows/stamps.yaml", "version: 7\nstamps: {}\n");

    let (code, v) = lidc(root, &["check", "--only", "staleness"]);
    assert_eq!(code, Some(1), "{v}");
    let findings = v["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1, "{v}");
    assert_eq!(findings[0]["severity"], "error", "{v}");
    assert!(
        findings[0]["location"]["path"]
            .as_str()
            .unwrap()
            .ends_with("docs/arrows/stamps.yaml"),
        "{v}"
    );
}
