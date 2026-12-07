//! Properties for known open bugs, each ignored until its issue is fixed.
//!
//! Every property here states the intended behavior and fails on the
//! current code; its `#[ignore]` reason names the tracking issue.
//! `cargo test -p lid-core --test open_bug_properties -- --ignored`
//! must show each one failing until its fix lands. That failure is the
//! evidence the property catches the bug rather than passing
//! vacuously. A fix removes the property's `#[ignore]`, and once this
//! file is empty its properties move to `properties.rs`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // tests

mod common;

use std::fs;

use common::*;
use lid_core::LidRepo;
use proptest::prelude::*;

// ── #68: citation kind is decided on the absolute path ────────────────

/// Parent directories that must not change any finding: `test` and
/// `tests` change how citations are classified; `docs/specs` changes
/// how Markdown is classified.
fn arb_parent() -> impl Strategy<Value = &'static str> {
    prop_oneof![
        Just("test"),
        Just("tests"),
        Just("work/test"),
        Just("docs/specs"),
        Just("plain"),
    ]
}

proptest! {
    #![proptest_config(config())]

    /// Where a repo sits on disk changes no finding: citation kinds are
    /// decided from the path relative to the repo root.
    #[test]
    #[ignore = "#68: a repo under a `test/` directory makes every citation a Test citation"]
    fn findings_do_not_depend_on_repo_location(model in arb_repo(), parent in arb_parent()) {
        let dir = tempfile::tempdir().unwrap();
        let baseline = dir.path().join("base").join("repo");
        let moved = dir.path().join(parent).join("repo");
        write_repo(&baseline, &model);
        write_repo(&moved, &model);
        assert_same_findings(&baseline, &moved)?;
    }
}

// ── #69: a malformed spec ID aborts discovery ─────────────────────────

proptest! {
    #![proptest_config(config())]

    /// Discovery fails only on I/O or YAML problems, never on what a
    /// specs file says; bad content becomes findings.
    #[test]
    #[ignore = "#69: a spec line whose ID has no digit aborts discovery"]
    fn discovery_never_fails_on_spec_file_content(
        lines in prop::collection::vec(
            prop_oneof![
                r"[ -~]{0,60}",
                r"- \[[ xD]\] \*\*[A-Z][A-Z0-9]{0,4}(-[A-Z0-9]{1,4}){1,2}\*\*: [ -~]{1,30}",
            ],
            0..12,
        ),
    ) {
        let dir = tempfile::tempdir().unwrap();
        write_repo(dir.path(), &GenRepo { specs: vec![], citations: vec![] });
        let mut content = specs_header(0);
        for line in &lines {
            content.push_str(line);
            content.push('\n');
        }
        fs::write(dir.path().join(specs_rel(0)), content).unwrap();
        let repo = LidRepo::discover(dir.path());
        prop_assert!(repo.is_ok(), "discovery failed: {:?}", repo.err());
    }
}
