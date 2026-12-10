//! Reference model vs lid-core on generated projects.
//!
//! A disagreement is either a model error (fix the model and record why in
//! the findings ledger) or a lid-core bug (add an example test that pins it).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use lid_conformance::generate::{arb_project, write_project};
use lid_conformance::model::{MODEL_CHECKS, Model};
use lid_conformance::norm::{bag, diff, only};
use lid_conformance::surfaces;
use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(
        std::env::var("LID_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(256)
    ))]

    // @spec CORE-001, CORE-002, CORE-003, CORE-004, CORE-005, CORE-006
    #[test]
    fn model_and_core_agree(project in arb_project()) {
        let dir = tempfile::tempdir().unwrap();
        write_project(dir.path(), &project);
        let expected = bag(Model::load(dir.path()).findings());
        let actual = only(&surfaces::core::findings(dir.path()), &MODEL_CHECKS);
        prop_assert!(
            expected == actual,
            "model and lid-core disagree:\n{}",
            diff("model", &expected, "lid-core", &actual)
        );
    }
}

/// Guards against a vacuous oracle: over many generated projects, every
/// check the model covers must fire at least once.
#[test]
fn generator_exercises_every_modelled_check() {
    use proptest::strategy::ValueTree;
    use proptest::test_runner::TestRunner;
    let mut runner = TestRunner::deterministic();
    let mut seen = std::collections::BTreeMap::<String, usize>::new();
    for _ in 0..200 {
        let project = arb_project().new_tree(&mut runner).unwrap().current();
        let dir = tempfile::tempdir().unwrap();
        write_project(dir.path(), &project);
        for ((check, sev, ..), n) in bag(Model::load(dir.path()).findings()) {
            *seen.entry(format!("{check}/{sev}")).or_default() += n;
        }
    }
    eprintln!("finding mix over 200 projects: {seen:#?}");
    for want in [
        "spec-id-format/error",
        "spec-id-format/warning",
        "coverage/warning",
        "reverse-orphan/error",
        "spec-status-counts/warning",
        "dag/error",
        "path-coherent-prefix/warning",
    ] {
        assert!(seen.contains_key(want), "generator never produced {want}");
    }
}
