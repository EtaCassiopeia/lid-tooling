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

    // @spec CORE-001, CORE-002, CORE-003, CORE-004, CORE-005, CORE-006, CORE-014, CORE-015, CORE-017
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
        "lld-decisions/warning",
        "lld-decisions/info",
    ] {
        assert!(seen.contains_key(want), "generator never produced {want}");
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(
        std::env::var("LID_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(256)
    ))]

    // @spec CLI-016
    #[test]
    fn model_and_core_agree_on_impact(project in arb_project(), transitive in any::<bool>(), pick in any::<prop::sample::Index>()) {
        let dir = tempfile::tempdir().unwrap();
        write_project(dir.path(), &project);
        let model = Model::load(dir.path());
        let repo = lid_core::LidRepo::discover(dir.path()).unwrap();
        let all = Model::all_files(dir.path());
        // Every file on its own, then a batch of all files, plus a missing one.
        let mut batches: Vec<Vec<String>> = all.iter().map(|f| vec![f.clone()]).collect();
        let mut batch = all.clone();
        batch.push("no/such/file.rs".to_owned());
        let shift = pick.index(batch.len());
        batch.rotate_left(shift);
        batches.push(batch);
        for files in batches {
            let expected = model.impact(&files, transitive);
            let paths: Vec<std::path::PathBuf> = files.iter().map(std::path::PathBuf::from).collect();
            let actual = serde_json::to_value(repo.impact(&paths, transitive)).unwrap();
            prop_assert!(expected == actual, "impact of {files:?} (transitive={transitive}):\nmodel:    {expected}\nlid-core: {actual}");
        }
    }
}

/// Guards the impact property against a vacuous generator: every kind of
/// mapping must occur across generated projects.
#[test]
fn generator_exercises_every_impact_case() {
    use proptest::strategy::ValueTree;
    use proptest::test_runner::TestRunner;
    let mut runner = TestRunner::deterministic();
    let mut seen = std::collections::BTreeMap::<&str, usize>::new();
    for _ in 0..200 {
        let project = arb_project().new_tree(&mut runner).unwrap().current();
        let dir = tempfile::tempdir().unwrap();
        write_project(dir.path(), &project);
        let model = Model::load(dir.path());
        for f in Model::all_files(dir.path()) {
            let one = model.impact(std::slice::from_ref(&f), false);
            let all = model.impact(std::slice::from_ref(&f), true);
            let n = |v: &serde_json::Value, k: &str| v[k].as_array().unwrap().len();
            let mut hit = |k| *seen.entry(k).or_default() += 1;
            if n(&one, "unmapped") > 0 {
                hit("unmapped");
            }
            if n(&one, "specs") > 0 && !f.starts_with("docs/") {
                hit("cited specs");
            }
            if n(&one, "specs") > 0 && f.ends_with("-specs.md") {
                hit("defined specs");
            }
            if n(&one, "specs") == 0 && n(&one, "segments") > 0 {
                hit("segment only (design/arrow doc)");
            }
            if n(&one, "dependents") > 0 {
                hit("one-hop dependents");
            }
            if n(&all, "dependents") > n(&one, "dependents") {
                hit("transitive adds dependents");
            }
            if n(&one, "specs") > 0 && n(&one, "segments") == 0 {
                hit("undefined spec, no segment");
            }
        }
    }
    eprintln!("impact mix over 200 projects: {seen:#?}");
    for want in [
        "unmapped",
        "cited specs",
        "defined specs",
        "segment only (design/arrow doc)",
        "one-hop dependents",
        "transitive adds dependents",
        "undefined spec, no segment",
    ] {
        assert!(seen.contains_key(want), "generator never produced: {want}");
    }
}
