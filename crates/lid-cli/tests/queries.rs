//! `lidc specs`, `next-id`, `refs`, `explain` and `impact`: exit codes,
//! text output and JSON shape on the urlshort fixture.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;

use assert_cmd::Command;
use predicates::str::contains;
use serde_json::Value;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/urlshort")
}

fn lidc(args: &[&str]) -> assert_cmd::assert::Assert {
    Command::cargo_bin("lidc")
        .unwrap()
        .arg("--root")
        .arg(fixture())
        .args(args)
        .assert()
}

fn json(args: &[&str]) -> Value {
    let mut all = vec!["--json"];
    all.extend(args);
    let out = lidc(&all).get_output().stdout.clone();
    serde_json::from_slice(&out).unwrap()
}

#[test]
fn specs_lists_every_spec_with_file_and_line() {
    let v = json(&["specs"]);
    let all = v.as_array().unwrap();
    assert_ne!(all.len(), 0, "no specs listed");
    for e in all {
        assert!(
            e["file"].as_str().unwrap().starts_with("docs/intent/"),
            "{e}"
        );
        assert!(e["line"].as_u64().unwrap() > 0);
        assert!(e["text"].is_string());
    }
    lidc(&["specs", "--prefix", "AUTH", "--no-text"])
        .success()
        .stdout(contains("AUTH-"));
}

#[test]
fn specs_rejects_bad_filters() {
    lidc(&["specs", "--segment", "nope"])
        .code(2)
        .stderr(contains("segment not found"));
    lidc(&["specs", "--status", "done"])
        .code(2)
        .stderr(contains("unknown status"));
    lidc(&["specs", "AUTH-999"])
        .code(2)
        .stderr(contains("spec not defined"));
    lidc(&["specs", "auth"])
        .code(2)
        .stderr(contains("invalid spec ID"));
}

#[test]
fn specs_empty_result_is_success() {
    let v = json(&["specs", "--prefix", "NOPE"]);
    assert_eq!(v, Value::Array(vec![]));
}

/// @spec CORE-073
#[test]
fn next_id_answers_without_a_declared_prefix() {
    for (version, rel, specs) in [
        (
            2,
            "docs/intent/core/core-specs.md",
            "- [ ] **TASK-001**: a.\n",
        ),
        (1, "docs/specs/core-specs.md", ""),
    ] {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in [
            (
                "docs/arrows/index.yaml",
                format!(
                    "schema_version: {version}\narrows:\n  core:\n    status: MAPPED\n    detail: core.md\n"
                ),
            ),
            (
                "docs/arrows/core.md",
                format!("# core\n\n## References\n\n### EARS\n- {rel}\n"),
            ),
            (rel, format!("# core\n\n{specs}")),
        ] {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        Command::cargo_bin("lidc")
            .unwrap()
            .arg("--root")
            .arg(dir.path())
            .args(["next-id", "core"])
            .assert()
            .success()
            .stdout("CORE-001\n");
    }
}

#[test]
fn next_id_prints_only_the_id() {
    let out = lidc(&["next-id", "auth"])
        .success()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8(out).unwrap();
    assert!(text.trim().starts_with("AUTH-"), "{text}");
    assert_eq!(text.lines().count(), 1);
    lidc(&["next-id", "nope"]).code(2);
}

#[test]
fn refs_groups_by_id_and_validates_ids() {
    let v = json(&["refs", "AUTH-001"]);
    let entries = v.as_array().unwrap();
    assert_eq!(entries.len(), 1, "{v}");
    assert_eq!(entries[0]["id"], "AUTH-001");
    assert_eq!(entries[0]["defined"], true);
    lidc(&["refs", "AUTH-001"])
        .success()
        .stdout(contains("AUTH-001"));
    lidc(&["refs", "not-an-id"]).code(2);
    lidc(&["refs", "AUTH-001", "--kind", "bogus"]).code(2);
}

// @spec CLI-033
#[test]
fn refs_prints_reliance_entries_after_the_citations() {
    let dir = tempfile::tempdir().unwrap();
    for (rel, text) in [
        (
            "docs/arrows/index.yaml",
            "schema_version: 2\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n",
        ),
        (
            "docs/intent/auth/auth-specs.md",
            "- [ ] **AUTH-001**: a.\n- [ ] **AUTH-002**: b.\n",
        ),
        (
            "docs/intent/billing/billing-design.md",
            "## Relies on\n\n- One (`auth`; AUTH-001, -002). Unpinned.\n- Gone (`auth`; AUTH-009). Unpinned.\n",
        ),
        ("src/a.rs", "// @spec AUTH-001\n"),
    ] {
        let path = dir.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let run = |args: &[&str]| {
        let out = Command::cargo_bin("lidc")
            .unwrap()
            .arg("--root")
            .arg(dir.path())
            .args(args)
            .assert()
            .success();
        String::from_utf8(out.get_output().stdout.clone()).unwrap()
    };

    assert_eq!(
        run(&["refs", "AUTH-001", "AUTH-002", "AUTH-009"]),
        "AUTH-001
  code   src/a.rs:1
  relies docs/intent/billing/billing-design.md:3  AUTH-001
AUTH-002
  no citations
  relies docs/intent/billing/billing-design.md:3  -002
AUTH-009  (not defined in any spec file)
  no citations
  relies docs/intent/billing/billing-design.md:4  AUTH-009
"
    );
    // `--kind` filters citations, never the entries.
    assert_eq!(
        run(&["refs", "AUTH-001", "--kind", "test"]),
        "AUTH-001
  no citations
  relies docs/intent/billing/billing-design.md:3  AUTH-001
"
    );
    let v: Value =
        serde_json::from_str(&run(&["--json", "refs", "AUTH-001", "--kind", "test"])).unwrap();
    assert_eq!(v[0]["citations"], serde_json::json!([]));
    assert_eq!(v[0]["relied_on_by"][0]["written"], "AUTH-001");
}

#[test]
fn explain_lists_and_explains_without_a_project() {
    Command::cargo_bin("lidc")
        .unwrap()
        .args(["explain"])
        .assert()
        .success()
        .stdout(contains("reverse-orphan"));
    Command::cargo_bin("lidc")
        .unwrap()
        .args(["explain", "coverage"])
        .assert()
        .success()
        .stdout(contains("**Fix:**"));
    Command::cargo_bin("lidc")
        .unwrap()
        .args(["explain", "nope"])
        .assert()
        .code(2)
        .stderr(contains("valid checks: schema"));
}

#[test]
fn impact_reads_stdin_and_lists_unmapped() {
    let v = {
        let out = Command::cargo_bin("lidc")
            .unwrap()
            .arg("--root")
            .arg(fixture())
            .args(["--json", "impact", "-"])
            .write_stdin("AGENTS.md\n\nnope.rs\n")
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        serde_json::from_slice::<Value>(&out).unwrap()
    };
    assert_eq!(v["unmapped"], serde_json::json!(["AGENTS.md", "nope.rs"]));
    lidc(&["impact", "nope.rs"])
        .success()
        .stdout(contains("unmapped:   nope.rs"));
}

/// @spec CLI-034
#[cfg(unix)]
#[test]
fn impact_names_a_deleted_file_from_the_root_when_given_through_a_link() {
    let dir = tempfile::tempdir().unwrap();
    let alias = dir.path().join("alias");
    std::os::unix::fs::symlink(fixture(), &alias).unwrap();
    for root in [&fixture(), &alias] {
        Command::cargo_bin("lidc")
            .unwrap()
            .arg("--root")
            .arg(root)
            .arg("impact")
            .arg(alias.join("src/gone.rs"))
            .assert()
            .success()
            .stdout(contains("unmapped:   src/gone.rs"));
    }
}

/// A schema-1 project whose `auth` and `billing` arrow docs both list one
/// specs file: impact names both segments.
// @spec CLI-016
#[test]
fn impact_in_a_schema_1_project_names_every_segment_listing_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (rel, text) in [
        (
            "docs/arrows/index.yaml",
            "schema_version: 1\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n  billing:\n    status: MAPPED\n    detail: billing.md\n",
        ),
        (
            "docs/arrows/auth.md",
            "## References\n\n### EARS\n- `docs/specs/shared.md`\n",
        ),
        (
            "docs/arrows/billing.md",
            "## References\n\n### EARS\n- `docs/specs/shared.md`\n",
        ),
        (
            "docs/specs/shared.md",
            "# shared\n\n- [x] **SHARED-001**: The system shall share.\n",
        ),
    ] {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    let out = Command::cargo_bin("lidc")
        .unwrap()
        .arg("--root")
        .arg(root)
        .args(["--json", "impact", "docs/specs/shared.md"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let v: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(v["segments"], serde_json::json!(["auth", "billing"]));
    assert_eq!(
        v["files"][0]["segments"],
        serde_json::json!(["auth", "billing"])
    );
}
