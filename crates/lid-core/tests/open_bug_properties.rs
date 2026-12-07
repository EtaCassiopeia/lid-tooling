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

use common::*;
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
