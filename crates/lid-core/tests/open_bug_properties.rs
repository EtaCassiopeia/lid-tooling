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
use lid_core::checks::CheckId;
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

// ── #70: near-miss spec lines are silently ignored ────────────────────

/// A way to bend a well-formed spec line into a near miss.
#[derive(Debug, Clone, Copy)]
enum NearMiss {
    Indented,
    StarBullet,
    PlusBullet,
    CapitalX,
    UnknownMarker,
    ColonInsideBold,
    MarkerBeforeColon,
    LowercaseId,
    NoSpaceAfterDash,
}

fn arb_near_miss() -> impl Strategy<Value = NearMiss> {
    prop_oneof![
        Just(NearMiss::Indented),
        Just(NearMiss::StarBullet),
        Just(NearMiss::PlusBullet),
        Just(NearMiss::CapitalX),
        Just(NearMiss::UnknownMarker),
        Just(NearMiss::ColonInsideBold),
        Just(NearMiss::MarkerBeforeColon),
        Just(NearMiss::LowercaseId),
        Just(NearMiss::NoSpaceAfterDash),
    ]
}

fn near_miss_line(kind: NearMiss, number: u16) -> String {
    let id = format!("CORE-{number:03}");
    let text = "The system shall do X.";
    match kind {
        NearMiss::Indented => format!("  - [x] **{id}**: {text}"),
        NearMiss::StarBullet => format!("* [x] **{id}**: {text}"),
        NearMiss::PlusBullet => format!("+ [x] **{id}**: {text}"),
        NearMiss::CapitalX => format!("- [X] **{id}**: {text}"),
        NearMiss::UnknownMarker => format!("- [~] **{id}**: {text}"),
        NearMiss::ColonInsideBold => format!("- [x] **{id}:** {text}"),
        NearMiss::MarkerBeforeColon => format!("- [x] **{id}** *(eval)*: {text}"),
        NearMiss::LowercaseId => format!("- [x] **core-{number:03}**: {text}"),
        NearMiss::NoSpaceAfterDash => format!("-[x] **{id}**: {text}"),
    }
}

proptest! {
    #![proptest_config(config())]

    /// A spec-shaped line in a specs file is either loaded as a spec or
    /// reported by `spec-id-format` at that line, never silently dropped.
    #[test]
    #[ignore = "#70: near-miss spec lines are neither loaded nor reported"]
    fn spec_shaped_lines_parse_or_are_reported(
        model in arb_repo(),
        kind in arb_near_miss(),
        number in 1u16..8,
    ) {
        let dir = tempfile::tempdir().unwrap();
        write_repo(dir.path(), &model);
        let rel = specs_rel(0);
        let path = dir.path().join(&rel);
        let mut content = fs::read_to_string(&path).unwrap();
        let line_no = content.lines().count() + 1;
        content.push_str(&near_miss_line(kind, number));
        content.push('\n');
        fs::write(&path, content).unwrap();

        let repo = LidRepo::discover(dir.path()).unwrap();
        let loaded = repo
            .specs
            .iter()
            .flat_map(|f| f.specs.iter().map(move |s| (&f.path, s.line)))
            .any(|(p, l)| p.ends_with(&rel) && l == line_no);
        let reported = findings_of(&run_all(&repo), CheckId::SpecIdFormat)
            .into_iter()
            .any(|f| {
                f.location
                    .as_ref()
                    .is_some_and(|l| l.path.ends_with(&rel) && l.line == Some(line_no))
            });
        prop_assert!(loaded || reported, "{kind:?}: line {line_no} was silently ignored");
    }
}

// ── #71: `@spec` inside a string literal counts as a citation ─────────

proptest! {
    #![proptest_config(config())]

    /// A string literal that mentions `@spec <ID>` is not a citation:
    /// adding one to a test file changes no finding.
    #[test]
    #[ignore = "#71: any line containing `@spec` is a citation, including string literals"]
    fn string_literal_mentions_are_not_citations(
        model in arb_repo(),
        segment in 0..SEGMENTS.len(),
        number in 1u16..10,
        lang in prop_oneof![Just("py"), Just("rs"), Just("ts")],
    ) {
        let (baseline, variant) = twin_repos(&model);
        let id = spec_id(segment, number);
        let (rel, body) = match lang {
            "py" => ("tests/test_fixture.py", format!("def test_f():\n    s = \"# @spec {id}\\n\"\n")),
            "rs" => ("tests/fixture.rs", format!("#[test]\nfn f() {{ let s = \"// @spec {id}\"; }}\n")),
            _ => ("tests/fixture.test.ts", format!("const s = '// @spec {id}';\n")),
        };
        write(variant.path(), rel, &body);
        assert_same_findings(baseline.path(), variant.path())?;
    }
}

// ── #72: ID-shaped prose after a citation list is cited ───────────────

proptest! {
    #![proptest_config(config())]

    /// Prose after the cited IDs on an `@spec` line adds no citations,
    /// even when it contains ID-shaped terms such as `SHA-256`.
    #[test]
    #[ignore = "#72: every ID-shaped token on an `@spec` line is taken as a citation"]
    fn prose_after_citation_list_is_not_cited(
        model in arb_repo(),
        prose in prop_oneof![
            Just("hashes with SHA-256"),
            Just("UTF-8 only"),
            Just("per RFC-7231"),
            Just("ISO-8601 dates"),
        ],
    ) {
        let (baseline, variant) = twin_repos(&model);
        rewrite_files(
            variant.path(),
            |p| !p.components().any(|c| c.as_os_str() == "docs"),
            |text| {
                text.lines()
                    .map(|l| if l.contains("@spec") { format!("{l} — {prose}\n") } else { format!("{l}\n") })
                    .collect()
            },
        );
        assert_same_findings(baseline.path(), variant.path())?;
    }
}

// ── #73: spec lines in code fences and HTML comments are loaded ───────

/// Append `block` to the first segment's specs file in `root`.
fn append_to_specs(root: &std::path::Path, block: &str) {
    let path = root.join(specs_rel(0));
    let mut content = fs::read_to_string(&path).unwrap();
    content.push_str(block);
    fs::write(path, content).unwrap();
}

proptest! {
    #![proptest_config(config())]

    /// An example spec line inside a fenced code block is documentation,
    /// not a spec.
    #[test]
    #[ignore = "#73: spec lines inside fenced code blocks are loaded as specs"]
    fn fenced_examples_are_not_specs(
        model in arb_repo(),
        number in 1u16..8,
        fence in prop_oneof![Just("```"), Just("~~~")],
    ) {
        let (baseline, variant) = twin_repos(&model);
        append_to_specs(
            variant.path(),
            &format!("\nExample:\n\n{fence}markdown\n- [x] **CORE-{number:03}**: The system shall do X.\n{fence}\n"),
        );
        assert_same_findings(baseline.path(), variant.path())?;
    }

    /// A spec line inside an HTML comment is commented out, not a spec.
    #[test]
    #[ignore = "#73: spec lines inside HTML comments are loaded as specs"]
    fn commented_out_spec_lines_are_not_specs(model in arb_repo(), number in 1u16..8) {
        let (baseline, variant) = twin_repos(&model);
        append_to_specs(
            variant.path(),
            &format!("\n<!--\n- [x] **CORE-{number:03}**: The system shall do X.\n-->\n"),
        );
        assert_same_findings(baseline.path(), variant.path())?;
    }
}

// ── #74: a UTF-8 byte-order mark breaks LID files ─────────────────────

proptest! {
    #![proptest_config(config())]

    /// A byte-order mark at the start of `index.yaml` changes nothing.
    #[test]
    #[ignore = "#74: a byte-order mark in index.yaml aborts discovery"]
    fn utf8_bom_in_index_yaml_changes_nothing(model in arb_repo()) {
        let (baseline, variant) = twin_repos(&model);
        rewrite_files(variant.path(), |p| p.ends_with("index.yaml"), |t| format!("\u{feff}{t}"));
        assert_same_findings(baseline.path(), variant.path())?;
    }

    /// A byte-order mark at the start of Markdown files changes nothing.
    /// Both twins carry a spec with a foreign prefix, so a specs file
    /// whose frontmatter (and declared prefix) went unread shows up as
    /// a missing prefix finding.
    #[test]
    #[ignore = "#74: a byte-order mark hides a specs file's frontmatter"]
    fn utf8_bom_in_markdown_changes_nothing(model in arb_repo(), number in 1u16..8) {
        let (baseline, variant) = twin_repos(&model);
        let foreign = format!("- [ ] **AUTH-{number:03}**: The system shall do Y.\n");
        append_to_specs(baseline.path(), &foreign);
        append_to_specs(variant.path(), &foreign);
        rewrite_files(
            variant.path(),
            |p| p.extension().is_some_and(|e| e == "md"),
            |t| format!("\u{feff}{t}"),
        );
        assert_same_findings(baseline.path(), variant.path())?;
    }
}

// ── #75: finding order follows directory-walk order ───────────────────

proptest! {
    #![proptest_config(config())]

    /// Per-citation findings come out in (path, line) order, so
    /// `--json` output does not depend on the filesystem's walk order.
    #[test]
    #[ignore = "#75: citations are collected in directory-walk order"]
    fn per_citation_findings_are_in_path_order(model in arb_repo()) {
        let dir = tempfile::tempdir().unwrap();
        write_repo(dir.path(), &model);
        let repo = LidRepo::discover(dir.path()).unwrap();
        let locations: Vec<_> = ordered(&repo, &run_all(&repo))
            .into_iter()
            .filter(|f| f.0 == CheckId::ReverseOrphan.as_str())
            .map(|f| (f.2, f.3))
            .collect();
        let mut sorted = locations.clone();
        sorted.sort();
        prop_assert_eq!(locations, sorted);
    }
}

// ── #83: documentation mentions count as spec-status drift ────────────

proptest! {
    #![proptest_config(config())]

    /// `@spec` in Markdown outside the intent tree is documentation: it
    /// is neither a citation, an orphan, nor evidence of implementation.
    #[test]
    #[ignore = "#83: spec-status drift counts citations of every kind"]
    fn markdown_mentions_are_documentation(
        model in arb_repo(),
        segment in 0..SEGMENTS.len(),
        number in 1u16..10,
        dir in prop_oneof![Just("docs/guides"), Just("tests/fixtures"), Just("")],
    ) {
        let (baseline, variant) = twin_repos(&model);
        let rel = if dir.is_empty() { "NOTES.md".to_owned() } else { format!("{dir}/notes.md") };
        let id = spec_id(segment, number);
        write(variant.path(), &rel, &format!("Annotate code like this:\n\n    // @spec {id}\n"));
        assert_same_findings(baseline.path(), variant.path())?;
    }
}

// ── #76: citations in common file types are invisible ─────────────────

proptest! {
    #![proptest_config(config())]

    /// A citation of an undefined ID is reported by `reverse-orphan`
    /// whatever common language the citing file is written in.
    #[test]
    #[ignore = "#76: only a fixed list of extensions is scanned as code"]
    fn citations_in_common_file_types_are_checked(
        model in arb_repo(),
        file in prop_oneof![
            Just(("scripts/hook.sh", "#")),
            Just(("scripts/hook.bash", "#")),
            Just(("bin/check.mjs", "//")),
            Just(("bin/check.cjs", "//")),
            Just(("db/schema.sql", "--")),
            Just(("infra/main.tf", "#")),
            Just(("proto/api.proto", "//")),
            Just(("lib/app.ex", "#")),
            Just(("lib/app.php", "//")),
        ],
    ) {
        let dir = tempfile::tempdir().unwrap();
        write_repo(dir.path(), &model);
        let (rel, comment) = file;
        write(dir.path(), rel, &format!("{comment} @spec NOPE-999\n"));
        let repo = LidRepo::discover(dir.path()).unwrap();
        let reported = findings_of(&run_all(&repo), CheckId::ReverseOrphan)
            .into_iter()
            .any(|f| f.location.as_ref().is_some_and(|l| l.path.ends_with(rel)));
        prop_assert!(reported, "citation in {rel} was not checked");
    }
}
