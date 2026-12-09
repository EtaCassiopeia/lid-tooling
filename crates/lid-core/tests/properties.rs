//! Property-based tests for `lid-core`'s parsing and checks.
//!
//! Each property is an oracle written from the contract, not from the
//! implementation, over repos drawn by [`common::arb_repo`]. These
//! properties hold today and guard against regressions; properties for
//! known open bugs live in `open_bug_properties.rs`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // tests

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use common::*;
use lid_core::LidRepo;
use lid_core::checks::CheckId;
use lid_core::model::{ArrowDoc, ArrowReferences, CitationKind, SpecStatus};
use lid_core::parse::markdown::parse_arrow_doc;
use lid_core::parse::source::{PathClassifier, find_citations_in_line};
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

// ── Metamorphic properties: input changes that must not matter ────────

proptest! {
    #![proptest_config(config())]

    /// Windows line endings in every file change no finding.
    #[test]
    fn crlf_line_endings_change_nothing(model in arb_repo()) {
        let (baseline, variant) = twin_repos(&model);
        rewrite_files(variant.path(), |_| true, |t| t.replace('\n', "\r\n"));
        assert_same_findings(baseline.path(), variant.path())?;
    }

    /// A UTF-8 byte-order mark at the start of a source file changes no
    /// finding.
    #[test]
    fn utf8_bom_in_source_files_changes_nothing(model in arb_repo()) {
        let (baseline, variant) = twin_repos(&model);
        rewrite_files(
            variant.path(),
            |p| !p.components().any(|c| c.as_os_str() == "docs"),
            |t| format!("\u{feff}{t}"),
        );
        assert_same_findings(baseline.path(), variant.path())?;
    }

    /// Loading and checking the same repo twice gives the same findings
    /// in the same order.
    #[test]
    fn checking_is_repeatable(model in arb_repo()) {
        let dir = tempfile::tempdir().unwrap();
        write_repo(dir.path(), &model);
        let first = LidRepo::discover(dir.path()).unwrap();
        let second = LidRepo::discover(dir.path()).unwrap();
        prop_assert_eq!(
            ordered(&first, &run_all(&first)),
            ordered(&second, &run_all(&second))
        );
    }

    /// A spec whose ID does not start with its file's declared prefix is
    /// reported once by `spec-id-format`, at its line.
    #[test]
    fn prefix_mismatch_is_reported_at_the_line(
        model in arb_repo(),
        home in 0..SEGMENTS.len(),
        foreign in 0..SEGMENTS.len(),
        number in 1u16..8,
    ) {
        prop_assume!(home != foreign);
        let dir = tempfile::tempdir().unwrap();
        write_repo(dir.path(), &model);
        let rel = specs_rel(home);
        let path = dir.path().join(&rel);
        let mut content = fs::read_to_string(&path).unwrap();
        let line = content.lines().count() + 1;
        let id = spec_id(foreign, number);
        writeln!(content, "- [ ] **{id}**: The system shall do Y.").unwrap();
        fs::write(&path, content).unwrap();

        let repo = LidRepo::discover(dir.path()).unwrap();
        let hits: Vec<_> = findings_of(&run_all(&repo), CheckId::SpecIdFormat)
            .into_iter()
            .filter(|f| f.message.contains("does not start with declared prefix"))
            .filter(|f| f.spec.as_ref().is_some_and(|s| s.as_str() == id))
            .map(|f| f.location.as_ref().and_then(|l| l.line))
            .collect();
        prop_assert_eq!(hits, vec![Some(line)]);
    }
}

proptest! {
    #![proptest_config(config())]

    /// A `## References` heading that starts with a known section name and
    /// goes on with a description reads exactly like the bare name.
    #[test]
    fn a_described_reference_heading_reads_as_its_section(
        section in prop::sample::select(vec!["HLD", "LLD", "EARS", "Tests", "Code"]),
        separator in prop::sample::select(vec![" / ", " (", " & ", ": ", "/", " — ", " "]),
        description in "[a-z][a-z ]{0,12}",
    ) {
        let doc = |heading: &str| {
            parse_arrow_doc(
                &format!("## References\n\n### {heading}\n- path/one.md\n- `path/two.md` note\n"),
                Path::new("a.md"),
            )
        };
        let plain = doc(section);
        let described = doc(&format!("{section}{separator}{description}"));
        let listed = [
            &plain.references.hld,
            &plain.references.lld,
            &plain.references.ears,
            &plain.references.tests,
            &plain.references.code,
        ]
        .iter()
        .map(|list| list.len())
        .sum::<usize>();
        prop_assert_eq!(listed, 2);
        prop_assert_eq!(&described.references, &plain.references);
        prop_assert_eq!(described.unrecognized_reference_sections, Vec::<String>::new());
    }
}

fn kind_rank(kind: CitationKind) -> u8 {
    match kind {
        CitationKind::Other => 0,
        CitationKind::Code => 1,
        CitationKind::Test => 2,
        CitationKind::Spec => 3,
    }
}

fn arb_rel_path() -> impl Strategy<Value = String> {
    let dir = prop::sample::select(vec![
        "src",
        "tests",
        "evals",
        "eval",
        "docs",
        "specs",
        "checks",
        "scenarios",
        "crates",
    ]);
    let file = prop::sample::select(vec![
        "a.rs",
        "b.yaml",
        "c.md",
        "d.json",
        "e_test.go",
        "Makefile",
        "f.sh",
    ]);
    (prop::collection::vec(dir, 0..4), file).prop_map(|(dirs, file)| {
        let mut parts = dirs;
        parts.push(file);
        parts.join("/")
    })
}

proptest! {
    #![proptest_config(config())]

    /// Declaring paths in an arrow doc only ever moves a declared file up
    /// the order Other < Code < Test, and leaves every other file as the
    /// conventions classify it.
    #[test]
    fn declarations_never_lower_a_files_kind(
        path in arb_rel_path(),
        tests in prop::collection::vec(arb_rel_path(), 0..3),
        code in prop::collection::vec(arb_rel_path(), 0..3),
        cut in 0usize..4,
    ) {
        // Declare directories as well as files: a prefix of each path.
        let prefix = |p: &String| {
            let parts: Vec<&str> = p.split('/').collect();
            let keep = parts.len().saturating_sub(cut).max(1);
            parts[..keep].join("/")
        };
        let tests: Vec<String> = tests.iter().map(prefix).collect();
        let code: Vec<String> = code.iter().map(prefix).collect();
        let covered = tests.iter().chain(&code).any(|e| Path::new(&path).starts_with(e));
        let doc = ArrowDoc {
            path: "docs/arrows/a.md".into(),
            references: ArrowReferences {
                tests,
                code,
                ..Default::default()
            },
            unrecognized_reference_sections: vec![],
        };
        let declared = PathClassifier::from_arrow_docs(&[doc]).classify(Path::new(&path));
        let default = PathClassifier::default().classify(Path::new(&path));
        if !covered {
            prop_assert_eq!(declared, default, "{} is not declared", path);
        } else if default == CitationKind::Spec {
            prop_assert_ne!(declared, CitationKind::Other);
        } else {
            prop_assert!(
                kind_rank(declared) >= kind_rank(default),
                "{path}: {default:?} became {declared:?}"
            );
        }
    }
}
