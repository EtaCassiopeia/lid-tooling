//! Property-based tests for `lid-core`'s parsing and checks.
//!
//! Each property is an oracle written from the contract, not from the
//! implementation, over repos drawn by [`common::arb_repo`]. These
//! properties hold today and guard against regressions; properties for
//! known open bugs live in `open_bug_properties.rs`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // tests

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::*;
use lid_core::LidRepo;
use lid_core::checks::CheckId;
use lid_core::model::{CitationKind, SpecStatus};
use lid_core::parse::source::find_citations_in_line;
use proptest::prelude::*;

// ── Live properties: hold today, guard against regressions ────────────

proptest! {
    #![proptest_config(config())]

    /// P5. Every repeated definition of a well-formed spec ID is
    /// reported exactly once per extra occurrence, within a file and
    /// across files.
    #[test]
    fn duplicate_definitions_are_all_reported(model in arb_repo()) {
        let dir = tempfile::tempdir().unwrap();
        write_repo(dir.path(), &model);
        let repo = LidRepo::discover(dir.path()).unwrap();
        let findings = run_all(&repo);

        let mut occurrences: BTreeMap<String, usize> = BTreeMap::new();
        for s in &model.specs {
            *occurrences.entry(s.id()).or_default() += 1;
        }
        let expected: BTreeMap<String, usize> = occurrences
            .into_iter()
            .filter(|&(_, n)| n > 1)
            .map(|(id, n)| (id, n - 1))
            .collect();

        let mut actual: BTreeMap<String, usize> = BTreeMap::new();
        for f in findings_of(&findings, CheckId::SpecIdFormat) {
            if f.message.starts_with("duplicate spec ID") {
                *actual.entry(f.spec.as_ref().unwrap().to_string()).or_default() += 1;
            }
        }
        prop_assert_eq!(actual, expected);
    }

    /// P6. `coverage` reports exactly the `[x]` specs that no test-file
    /// citation names: nothing more, nothing less.
    #[test]
    fn coverage_reports_exactly_untested_implemented_specs(model in arb_repo()) {
        let dir = tempfile::tempdir().unwrap();
        write_repo(dir.path(), &model);
        let repo = LidRepo::discover(dir.path()).unwrap();
        let findings = run_all(&repo);

        let tested: BTreeSet<String> = model
            .citations
            .iter()
            .filter(|c| c.site.is_test())
            .map(|c| spec_id(c.segment, c.number))
            .collect();
        let expected: BTreeSet<(String, usize)> = spec_positions(&model)
            .into_iter()
            .filter(|(s, _)| matches!(s.status, Status::Implemented) && !tested.contains(&s.id()))
            .map(|(s, line)| (s.id(), line))
            .collect();
        let actual: BTreeSet<(String, usize)> = findings_of(&findings, CheckId::Coverage)
            .into_iter()
            .map(|f| {
                (
                    f.spec.as_ref().unwrap().to_string(),
                    f.location.as_ref().and_then(|l| l.line).unwrap(),
                )
            })
            .collect();
        prop_assert_eq!(actual, expected);
    }

    /// P6b. `reverse-orphan` reports every code or test citation of an
    /// undefined ID, once per citation, and nothing else.
    #[test]
    fn reverse_orphan_reports_exactly_undefined_citations(model in arb_repo()) {
        let dir = tempfile::tempdir().unwrap();
        write_repo(dir.path(), &model);
        let repo = LidRepo::discover(dir.path()).unwrap();
        let findings = run_all(&repo);

        let defined = model.defined_ids();
        let mut expected: Vec<String> = model
            .citations
            .iter()
            .map(|c| spec_id(c.segment, c.number))
            .filter(|id| !defined.contains(id))
            .collect();
        let mut actual: Vec<String> = findings_of(&findings, CheckId::ReverseOrphan)
            .into_iter()
            .map(|f| f.spec.as_ref().unwrap().to_string())
            .collect();
        expected.sort();
        actual.sort();
        prop_assert_eq!(actual, expected);
    }

    /// The loader agrees with the generator: every generated spec line
    /// is loaded with its ID, status and line number, and every
    /// generated citation is found with the right kind.
    #[test]
    fn loader_sees_every_generated_spec_and_citation(model in arb_repo()) {
        let dir = tempfile::tempdir().unwrap();
        write_repo(dir.path(), &model);
        let repo = LidRepo::discover(dir.path()).unwrap();

        let expected_specs: BTreeSet<(String, usize, char)> = spec_positions(&model)
            .into_iter()
            .map(|(s, line)| (s.id(), line, s.status.marker()))
            .collect();
        let actual_specs: BTreeSet<(String, usize, char)> = repo
            .specs
            .iter()
            .flat_map(|f| f.specs.iter())
            .map(|s| {
                let marker = match s.status {
                    SpecStatus::Implemented => 'x',
                    SpecStatus::Open => ' ',
                    SpecStatus::Deferred => 'D',
                };
                (s.id.to_string(), s.line, marker)
            })
            .collect();
        prop_assert_eq!(actual_specs, expected_specs);

        let mut expected_cites: Vec<(String, bool)> = model
            .citations
            .iter()
            .map(|c| (spec_id(c.segment, c.number), c.site.is_test()))
            .collect();
        let mut actual_cites: Vec<(String, bool)> = repo
            .citations
            .iter()
            .map(|c| (c.id.to_string(), c.kind == CitationKind::Test))
            .collect();
        expected_cites.sort();
        actual_cites.sort();
        prop_assert_eq!(actual_cites, expected_cites);
    }

    /// P7. Citation extraction round-trips: on a line holding `@spec`
    /// and a comma list of IDs, exactly those IDs come back, in order,
    /// and each byte range slices to its ID.
    #[test]
    fn citation_extraction_round_trips(
        prefix in prop_oneof![Just("// "), Just("# "), Just("-- "), Just(" * ")],
        ids in prop::collection::vec(r"[A-Z]{1,5}(-[A-Z]{1,4}){0,2}-[0-9]{1,4}", 1..5),
        sep in prop_oneof![Just(", "), Just(","), Just(" ")],
    ) {
        let line = format!("{prefix}@spec {}", ids.join(sep));
        let found = find_citations_in_line(&line);
        let got: Vec<&str> = found.iter().map(|c| c.id.as_str()).collect();
        prop_assert_eq!(&got, &ids.iter().map(String::as_str).collect::<Vec<_>>());
        for c in &found {
            prop_assert_eq!(&line[c.byte_range.clone()], c.id.as_str());
        }
    }

    /// P7b. Without the `@spec` keyword nothing is a citation, whatever
    /// ID-shaped tokens the line holds.
    #[test]
    fn no_keyword_no_citation(line in r"[ -~]{0,80}") {
        prop_assume!(!line.contains("@spec"));
        prop_assert!(find_citations_in_line(&line).is_empty());
    }
}
