//! `lid_core::query`: spec queries, references and impact on a small project
//! with prefix-sharing segments (`task` / `task-tracker`).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};

use lid_core::model::spec::SpecStatus;
use lid_core::query::{QueryError, SpecQuery};
use lid_core::{LidRepo, SpecId};

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

/// `task` blocks `report`; `task-tracker` has a child `tracker-ui`.
fn project() -> (tempfile::TempDir, LidRepo) {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    write(
        r,
        "docs/arrows/index.yaml",
        "schema_version: 2\narrows:\n  task:\n    status: MAPPED\n    detail: task/overview.md\n    blocks: [report]\n  task-tracker:\n    status: MAPPED\n    detail: task-tracker/overview.md\n    children: [tracker-ui]\n  tracker-ui:\n    status: MAPPED\n    detail: tracker-ui/overview.md\n    parent: task-tracker\n  report:\n    status: MAPPED\n    detail: report/overview.md\n    blocks: [archive]\n  archive:\n    status: MAPPED\n    detail: archive/overview.md\n",
    );
    for seg in ["task", "task-tracker", "tracker-ui", "report", "archive"] {
        write(
            r,
            &format!("docs/arrows/{seg}/overview.md"),
            &format!("# {seg}\n"),
        );
    }
    write(
        r,
        "docs/intent/task/task-specs.md",
        "# task\n\n- [x] **TASK-001**: a.\n- [ ] **TASK-002**: b.\n",
    );
    write(r, "docs/intent/task/task-design.md", "# task design\n");
    write(
        r,
        "docs/intent/task-tracker/task-tracker-specs.md",
        "# tt\n\n- [ ] **TASK-TRACKER-001**: c.\n- [D] **TASK-TRACKER-002**: d.\n",
    );
    write(
        r,
        "tests/t.rs",
        "// @spec TASK-001\n// @spec TASK-TRACKER-001\n",
    );
    write(r, "src/a.rs", "// @spec TASK-001\n");
    write(
        r,
        "src/raw.rs",
        "let s = r#\"let x = \"// @spec TASK-002\";\"#;\n",
    );
    write(r, "src/ghost.rs", "// @spec TASK-404\n");
    write(r, "README.md", "# readme\n");
    let repo = LidRepo::discover(r).unwrap();
    (dir, repo)
}

fn ids(q: &SpecQuery, repo: &LidRepo) -> Vec<String> {
    repo.specs_matching(q)
        .unwrap()
        .iter()
        .map(|h| h.spec.id.to_string())
        .collect()
}

fn id(s: &str) -> SpecId {
    SpecId::parse(s).unwrap()
}

#[test]
fn prefix_matches_the_whole_prefix() {
    let (_d, repo) = project();
    let q = SpecQuery {
        prefix: Some("TASK".into()),
        ..Default::default()
    };
    assert_eq!(ids(&q, &repo), ["TASK-001", "TASK-002"]);
    let q = SpecQuery {
        prefix: Some("TASK-TRACKER".into()),
        ..Default::default()
    };
    assert_eq!(ids(&q, &repo), ["TASK-TRACKER-001", "TASK-TRACKER-002"]);
}

#[test]
fn segment_and_status_combine() {
    let (_d, repo) = project();
    let q = SpecQuery {
        segment: Some("task".into()),
        status: Some(SpecStatus::Open),
        ..Default::default()
    };
    assert_eq!(ids(&q, &repo), ["TASK-002"]);
    for (status, want) in [
        (SpecStatus::Implemented, vec!["TASK-001"]),
        (SpecStatus::Open, vec!["TASK-002", "TASK-TRACKER-001"]),
        (SpecStatus::Deferred, vec!["TASK-TRACKER-002"]),
    ] {
        let q = SpecQuery {
            status: Some(status),
            ..Default::default()
        };
        assert_eq!(ids(&q, &repo), want, "{status}");
    }
}

#[test]
fn ids_select_and_must_be_defined() {
    let (_d, repo) = project();
    let q = SpecQuery {
        ids: vec![id("TASK-TRACKER-002"), id("TASK-001")],
        ..Default::default()
    };
    assert_eq!(ids(&q, &repo), ["TASK-001", "TASK-TRACKER-002"]);
    let q = SpecQuery {
        ids: vec![id("TASK-999")],
        ..Default::default()
    };
    assert_eq!(
        repo.specs_matching(&q).unwrap_err(),
        QueryError::UnknownSpec("TASK-999".into())
    );
}

#[test]
fn unknown_segment_is_an_error() {
    let (_d, repo) = project();
    let q = SpecQuery {
        segment: Some("tsak".into()),
        ..Default::default()
    };
    assert_eq!(
        repo.specs_matching(&q).unwrap_err(),
        QueryError::UnknownSegment("tsak".into())
    );
}

#[test]
fn a_segment_without_a_specs_file_is_an_error_not_an_empty_answer() {
    let (_d, repo) = project();
    let q = SpecQuery {
        segment: Some("report".into()),
        ..Default::default()
    };
    assert_eq!(
        repo.specs_matching(&q).unwrap_err(),
        QueryError::NoSpecsFile("report".into())
    );
}

#[test]
fn references_skip_raw_strings_and_report_both_kinds() {
    let (_d, repo) = project();
    let refs = repo.references(&[id("TASK-001")]);
    let kinds: Vec<String> = refs.iter().map(|c| c.kind.to_string()).collect();
    assert_eq!(refs.len(), 2, "{refs:?}");
    assert!(
        kinds.contains(&"code".into()) && kinds.contains(&"test".into()),
        "{kinds:?}"
    );
    assert!(
        repo.references(&[id("TASK-002")]).is_empty(),
        "raw-string fixture was cited"
    );
    assert_eq!(repo.references(&[id("TASK-404")]).len(), 1);
    assert!(!repo.is_defined(&id("TASK-404")));
}

#[test]
fn next_id_is_read_only_and_checks_the_segment() {
    let (_d, repo) = project();
    let (next, file) = repo.next_spec_id_for("task").unwrap();
    assert_eq!(next.as_str(), "TASK-003");
    assert!(file.path.ends_with("task-specs.md"));
    assert_eq!(
        repo.next_spec_id_for("nope").unwrap_err(),
        QueryError::UnknownSegment("nope".into())
    );
    assert_eq!(
        repo.next_spec_id_for("report").unwrap_err(),
        QueryError::NoSpecsFile("report".into())
    );
}

#[test]
fn impact_maps_files_to_specs_segments_and_dependents() {
    let (_d, repo) = project();
    let one = repo.impact(&[PathBuf::from("tests/t.rs")], false);
    assert_eq!(one.files.len(), 1);
    let specs: Vec<String> = one.specs.iter().map(ToString::to_string).collect();
    assert_eq!(specs, ["TASK-001", "TASK-TRACKER-001"]);
    let segs: Vec<&str> = one.segments.iter().map(AsRef::as_ref).collect();
    assert_eq!(segs, ["task", "task-tracker"]);
    let deps: Vec<&str> = one.dependents.iter().map(AsRef::as_ref).collect();
    assert_eq!(
        deps,
        ["report", "tracker-ui"],
        "one hop: blocks and children"
    );

    let all = repo.impact(&[PathBuf::from("tests/t.rs")], true);
    let deps: Vec<&str> = all.dependents.iter().map(AsRef::as_ref).collect();
    assert_eq!(deps, ["archive", "report", "tracker-ui"]);
}

#[test]
fn impact_of_intent_and_arrow_docs_and_unmapped_files() {
    let (dir, repo) = project();
    let abs = dir.path().join("docs/intent/task/task-design.md");
    let imp = repo.impact(
        &[
            abs,
            PathBuf::from("./docs/intent/task-tracker/task-tracker-specs.md"),
            PathBuf::from("docs/arrows/report/overview.md"),
            PathBuf::from("README.md"),
            PathBuf::from("no/such/file.rs"),
        ],
        false,
    );
    let per: Vec<(String, Vec<String>)> = imp
        .files
        .iter()
        .map(|f| {
            (
                f.path.display().to_string(),
                f.segments.iter().map(ToString::to_string).collect(),
            )
        })
        .collect();
    assert_eq!(
        per,
        [
            (
                "docs/intent/task/task-design.md".into(),
                vec!["task".into()]
            ),
            (
                "docs/intent/task-tracker/task-tracker-specs.md".into(),
                vec!["task-tracker".into()]
            ),
            (
                "docs/arrows/report/overview.md".into(),
                vec!["report".into()]
            ),
        ]
    );
    assert_eq!(imp.files[1].specs.len(), 2);
    assert_eq!(
        imp.unmapped,
        [PathBuf::from("README.md"), PathBuf::from("no/such/file.rs")]
    );
}

#[test]
fn impact_gives_paths_with_forward_slashes() {
    let (_dir, repo) = project();
    // On Windows the separator, elsewhere a file name no file has.
    let impact = repo.impact(&[PathBuf::from(r"no\such.rs"), "src/a.rs".into()], false);
    // As strings: Windows compares paths by component.
    let unmapped: Vec<_> = impact.unmapped.iter().map(|p| p.to_str()).collect();
    assert_eq!(unmapped, [Some("no/such.rs")]);
    assert_eq!(impact.files[0].path.to_str(), Some("src/a.rs"));
}

#[test]
fn an_invalid_next_is_reported_with_a_root_relative_path() {
    let (dir, _) = project();
    write(
        dir.path(),
        "docs/intent/task/task-specs.md",
        "---\nnext: soon\n---\n# task\n\n- [x] **TASK-001**: a.\n",
    );
    let repo = LidRepo::discover(dir.path()).unwrap();
    assert_eq!(
        repo.next_spec_id_for("task").unwrap_err().to_string(),
        "`next:` in docs/intent/task/task-specs.md is `soon`, not a whole number"
    );
}

#[test]
fn impact_of_an_undefined_citation_lists_the_spec_without_a_segment() {
    let (_d, repo) = project();
    let imp = repo.impact(&[PathBuf::from("src/ghost.rs")], false);
    assert_eq!(
        imp.specs
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        ["TASK-404"]
    );
    assert!(imp.segments.is_empty());
    assert_eq!(imp.unmapped, Vec::<PathBuf>::new());
}

// @spec CLI-016
#[test]
fn impact_in_a_schema_1_project_finds_segments_through_arrow_docs() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "docs/arrows/index.yaml",
        "schema_version: 1\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n    blocks: [billing]\n  billing:\n    status: MAPPED\n    detail: billing.md\n",
    );
    write(
        root,
        "docs/arrows/auth.md",
        "# auth\n\n## References\n\n### LLD\n- docs/llds/auth.md (the design)\n\n### EARS\n- `docs/specs/login.md`\n",
    );
    write(root, "docs/arrows/billing.md", "# billing\n");
    write(root, "docs/llds/auth.md", "# Auth design\n");
    write(
        root,
        "docs/specs/login.md",
        "# login\n\n- [x] **AUTH-001**: The system shall log in.\n",
    );
    write(root, "docs/specs/stray.md", "# stray\n");
    let repo = LidRepo::discover(root).unwrap();
    let imp = repo.impact(
        &[
            PathBuf::from("docs/llds/auth.md"),
            PathBuf::from("docs/specs/login.md"),
            PathBuf::from("docs/specs/stray.md"),
        ],
        false,
    );
    let per: Vec<(String, Vec<String>)> = imp
        .files
        .iter()
        .map(|f| {
            (
                f.path.display().to_string(),
                f.segments.iter().map(ToString::to_string).collect(),
            )
        })
        .collect();
    assert_eq!(
        per,
        [
            ("docs/llds/auth.md".into(), vec!["auth".into()]),
            ("docs/specs/login.md".into(), vec!["auth".into()]),
        ]
    );
    assert_eq!(imp.unmapped, [PathBuf::from("docs/specs/stray.md")]);
    assert_eq!(
        imp.dependents
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        ["billing"]
    );
}

/// A schema-1 project whose `auth` arrow doc lists nothing: its suffixed
/// specs file and design doc still belong to it by file name.
// @spec CLI-016
#[test]
fn impact_in_a_schema_1_project_maps_an_unlisted_suffixed_specs_file_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "docs/arrows/index.yaml",
        "schema_version: 1\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n",
    );
    write(root, "docs/arrows/auth.md", "# auth\n");
    write(
        root,
        "docs/specs/auth-specs.md",
        "# auth\n\n- [x] **AUTH-001**: The system shall log in.\n",
    );
    write(root, "docs/llds/auth-design.md", "# Auth design\n");
    write(root, "src/login.rs", "// @spec AUTH-001\nfn login() {}\n");
    let repo = LidRepo::discover(root).unwrap();
    assert!(repo.segment_spec_file("auth").is_some());
    for file in [
        "docs/specs/auth-specs.md",
        "docs/llds/auth-design.md",
        "src/login.rs",
    ] {
        let imp = repo.impact(&[PathBuf::from(file)], false);
        assert_eq!(
            imp.segments
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            ["auth"],
            "{file}"
        );
    }
}

/// A schema-1 project whose `auth` arrow doc lists nothing: its unsuffixed
/// `docs/specs/auth.md` and `docs/llds/auth.md` belong to it, as they do
/// for writes.
// @spec CLI-016
#[test]
fn impact_in_a_schema_1_project_maps_an_unlisted_segment_named_specs_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "docs/arrows/index.yaml",
        "schema_version: 1\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n",
    );
    write(root, "docs/arrows/auth.md", "# auth\n");
    write(
        root,
        "docs/specs/auth.md",
        "# auth\n\n- [x] **AUTH-001**: The system shall log in.\n",
    );
    write(root, "docs/llds/auth.md", "# Auth design\n");
    write(root, "src/login.rs", "// @spec AUTH-001\nfn login() {}\n");
    let repo = LidRepo::discover(root).unwrap();
    assert!(repo.segment_spec_file("auth").is_some());
    for file in ["docs/specs/auth.md", "docs/llds/auth.md", "src/login.rs"] {
        let imp = repo.impact(&[PathBuf::from(file)], false);
        assert_eq!(
            imp.segments
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            ["auth"],
            "{file}"
        );
    }
}

/// A note after a bare listed path ends at the path's first space.
// @spec CLI-016
#[test]
fn impact_in_a_schema_1_project_reads_a_bare_listed_path_up_to_its_first_space() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "docs/arrows/index.yaml",
        "schema_version: 1\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n",
    );
    write(
        root,
        "docs/arrows/auth.md",
        "# auth\n\n## References\n\n### EARS\n- docs/specs/login.md see the flow\n",
    );
    write(
        root,
        "docs/specs/login.md",
        "# login\n\n- [x] **AUTH-001**: The system shall log in.\n",
    );
    let repo = LidRepo::discover(root).unwrap();
    let imp = repo.impact(&[PathBuf::from("docs/specs/login.md")], false);
    assert_eq!(
        imp.segments
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        ["auth"]
    );
}

/// A schema-1 project where the `auth` and `billing` arrow docs both list
/// `docs/specs/shared.md` under `### EARS` and `docs/llds/shared.md` under
/// `### LLD`; `report` lists only `docs/specs/billing.md`, which is named
/// after `billing`. `auth` blocks `report` and `billing` blocks `archive`.
fn shared_listing_project() -> (tempfile::TempDir, LidRepo) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "docs/arrows/index.yaml",
        "schema_version: 1\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n    blocks: [report]\n  billing:\n    status: MAPPED\n    detail: billing.md\n    blocks: [archive]\n  report:\n    status: MAPPED\n    detail: report.md\n  archive:\n    status: MAPPED\n    detail: archive.md\n",
    );
    let shared =
        "## References\n\n### LLD\n- `docs/llds/shared.md`\n\n### EARS\n- `docs/specs/shared.md`\n";
    write(root, "docs/arrows/auth.md", &format!("# auth\n\n{shared}"));
    write(
        root,
        "docs/arrows/billing.md",
        &format!("# billing\n\n{shared}"),
    );
    write(
        root,
        "docs/arrows/report.md",
        "# report\n\n## References\n\n### EARS\n- docs/specs/billing.md\n",
    );
    write(root, "docs/arrows/archive.md", "# archive\n");
    write(
        root,
        "docs/specs/shared.md",
        "# shared\n\n- [x] **SHARED-001**: The system shall share.\n",
    );
    write(root, "docs/llds/shared.md", "# Shared design\n");
    write(
        root,
        "docs/specs/billing.md",
        "# billing\n\n- [x] **BILL-001**: The system shall bill.\n",
    );
    write(root, "src/share.rs", "// @spec SHARED-001\nfn share() {}\n");
    let repo = LidRepo::discover(root).unwrap();
    (dir, repo)
}

fn impact_segments(repo: &LidRepo, file: &str) -> (Vec<String>, Vec<String>) {
    let imp = repo.impact(&[PathBuf::from(file)], false);
    (
        imp.segments.iter().map(ToString::to_string).collect(),
        imp.dependents.iter().map(ToString::to_string).collect(),
    )
}

// @spec CLI-016
#[test]
fn impact_in_a_schema_1_project_reports_every_segment_listing_a_file() {
    let (_d, repo) = shared_listing_project();
    assert_eq!(
        impact_segments(&repo, "docs/specs/shared.md"),
        (
            vec!["auth".into(), "billing".into()],
            vec!["archive".into(), "report".into()]
        )
    );
}

// @spec CLI-016
#[test]
fn impact_in_a_schema_1_project_reports_every_segment_listing_a_design_doc() {
    let (_d, repo) = shared_listing_project();
    assert_eq!(
        impact_segments(&repo, "docs/llds/shared.md"),
        (
            vec!["auth".into(), "billing".into()],
            vec!["archive".into(), "report".into()]
        )
    );
}

// @spec CLI-016
#[test]
fn impact_of_code_citing_a_spec_in_a_shared_specs_file_reports_every_listing_segment() {
    let (_d, repo) = shared_listing_project();
    assert_eq!(
        impact_segments(&repo, "src/share.rs"),
        (
            vec!["auth".into(), "billing".into()],
            vec!["archive".into(), "report".into()]
        )
    );
}

/// A schema-2 project ignores arrow-doc listings for segment ownership:
/// `task/task-specs.md`, listed by `report`'s arrow doc too, stays `task`'s.
// @spec CLI-016
#[test]
fn impact_in_a_schema_2_project_maps_a_file_two_arrow_docs_list_to_its_own_segment() {
    let (dir, _) = project();
    let listing = "# x\n\n## References\n\n### EARS\n- `docs/intent/task/task-specs.md`\n";
    write(dir.path(), "docs/arrows/task/overview.md", listing);
    write(dir.path(), "docs/arrows/report/overview.md", listing);
    let repo = LidRepo::discover(dir.path()).unwrap();
    assert_eq!(
        impact_segments(&repo, "docs/intent/task/task-specs.md").0,
        ["task"]
    );
}

/// The listing beats the name match: `docs/specs/billing.md`, listed only by
/// `report`, belongs to `report` and not to `billing`.
// @spec CLI-016
#[test]
fn impact_in_a_schema_1_project_prefers_the_listing_segments_over_the_name_match() {
    let (_d, repo) = shared_listing_project();
    assert_eq!(
        impact_segments(&repo, "docs/specs/billing.md"),
        (vec!["report".into()], vec![])
    );
}

#[test]
fn impact_keeps_a_path_that_escapes_the_root_unmapped() {
    let (_d, repo) = project();
    let imp = repo.impact(&[PathBuf::from("../src/a.rs")], false);
    assert!(imp.files.is_empty(), "{:?}", imp.files);
    assert!(imp.specs.is_empty());
    assert_eq!(imp.unmapped, [PathBuf::from("../src/a.rs")]);
}

#[test]
fn impact_follows_blocked_by_edges() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    write(
        r,
        "docs/arrows/index.yaml",
        "schema_version: 2\narrows:\n  task:\n    status: MAPPED\n    detail: task/overview.md\n  audit:\n    status: MAPPED\n    detail: audit/overview.md\n    blockedBy: [task]\n  ledger:\n    status: MAPPED\n    detail: ledger/overview.md\n    blockedBy: [audit]\n",
    );
    for seg in ["task", "audit", "ledger"] {
        write(
            r,
            &format!("docs/arrows/{seg}/overview.md"),
            &format!("# {seg}\n"),
        );
    }
    write(
        r,
        "docs/intent/task/task-specs.md",
        "# task\n\n- [x] **TASK-001**: a.\n",
    );
    write(r, "src/a.rs", "// @spec TASK-001\n");
    let repo = LidRepo::discover(r).unwrap();

    let one = repo.impact(&[PathBuf::from("src/a.rs")], false);
    let deps: Vec<&str> = one.dependents.iter().map(AsRef::as_ref).collect();
    assert_eq!(deps, ["audit"], "one hop: audit is blockedBy task");

    let all = repo.impact(&[PathBuf::from("src/a.rs")], true);
    let deps: Vec<&str> = all.dependents.iter().map(AsRef::as_ref).collect();
    assert_eq!(deps, ["audit", "ledger"]);
}

/// Who relies on `spec`: segments, `file:line` and the text as written.
fn relied_on_by(repo: &LidRepo, spec: &str) -> Vec<(Vec<String>, String, String)> {
    repo.relied_on_by(&id(spec))
        .into_iter()
        .map(|r| {
            (
                r.segments.iter().map(ToString::to_string).collect(),
                format!("{}:{}", r.file, r.line),
                r.written,
            )
        })
        .collect()
}

fn reliance(segments: &[&str], at: &str, written: &str) -> (Vec<String>, String, String) {
    (
        segments.iter().map(|s| (*s).to_owned()).collect(),
        at.to_owned(),
        written.to_owned(),
    )
}

// @spec CORE-047
#[test]
fn relied_on_by_gives_the_line_and_text_of_each_mention() {
    let (dir, before) = project();
    let r = dir.path();
    write(
        r,
        "docs/intent/report/report-design.md",
        "# report\n\n## Relies on\n\n- Tasks (`task` § Open TASK-002, *TASK-002*;\n  TASK-001, `TASK-002`; TASK-001–004), and more (`archive`; ARC-001). Unpinned, see TASK-002.\n",
    );
    write(
        r,
        "docs/high-level-design.md",
        "## Relies on\n\n- a (`task`; TASK-002). Unpinned.\n",
    );
    let repo = LidRepo::discover(r).unwrap();

    let report = "docs/intent/report/report-design.md:6";
    assert_eq!(
        relied_on_by(&repo, "TASK-002"),
        [
            reliance(&[], "docs/high-level-design.md:3", "TASK-002"),
            reliance(&["report"], report, "TASK-002"),
            reliance(&["report"], report, "TASK-001–004"),
        ]
    );
    // Within the range, though no spec file defines it.
    assert_eq!(
        relied_on_by(&repo, "TASK-003"),
        [reliance(&["report"], report, "TASK-001–004")]
    );
    assert_eq!(relied_on_by(&repo, "TASK-005"), []);
    assert_eq!(
        relied_on_by(&repo, "ARC-001"),
        [reliance(&["report"], report, "ARC-001")]
    );
    // Entries are not citations.
    let ids = [id("TASK-001"), id("TASK-002")];
    assert_eq!(repo.references(&ids), before.references(&ids));
}

/// The root design's file name ends in `-design.md` too.
#[test]
fn relied_on_by_gives_the_root_design_no_segment() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    write(
        r,
        "docs/arrows/index.yaml",
        "schema_version: 2\narrows:\n  high-level:\n    status: MAPPED\n    detail: high-level.md\n",
    );
    write(
        r,
        "docs/high-level-design.md",
        "## Relies on\n\n- a (`task`; TASK-001). Unpinned.\n",
    );
    let repo = LidRepo::discover(r).unwrap();
    assert_eq!(
        relied_on_by(&repo, "TASK-001"),
        [reliance(&[], "docs/high-level-design.md:3", "TASK-001")]
    );
}

#[test]
fn relied_on_by_reads_a_hyphenated_item_as_one_id_when_a_spec_has_it() {
    let (dir, _) = project();
    let r = dir.path();
    write(
        r,
        "docs/intent/report/report-design.md",
        "## Relies on\n\n- a (`task`; TASK-10-12). Unpinned.\n",
    );
    let entry = [reliance(
        &["report"],
        "docs/intent/report/report-design.md:3",
        "TASK-10-12",
    )];
    let repo = LidRepo::discover(r).unwrap();
    assert_eq!(relied_on_by(&repo, "TASK-11"), entry);
    assert_eq!(relied_on_by(&repo, "TASK-10-12"), []);

    write(
        r,
        "docs/intent/task/task-specs.md",
        "- [ ] **TASK-10-12**: one ID.\n",
    );
    let repo = LidRepo::discover(r).unwrap();
    assert_eq!(relied_on_by(&repo, "TASK-11"), []);
    assert_eq!(relied_on_by(&repo, "TASK-10-12"), entry);
}

#[test]
fn relied_on_by_in_a_schema_1_project_names_every_segment_that_lists_the_doc() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    write(
        r,
        "docs/arrows/index.yaml",
        "schema_version: 1\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n  billing:\n    status: MAPPED\n    detail: billing.md\n",
    );
    write(
        r,
        "docs/arrows/auth.md",
        "# auth\n\n## References\n\n### LLD\n- docs/llds/shared.md\n- docs/high-level-design.md\n",
    );
    write(
        r,
        "docs/arrows/billing.md",
        "# billing\n\n## References\n\n### LLD\n- docs/llds/shared.md\n- docs/billing.md\n",
    );
    let entry = "## Relies on\n\n- a (`auth`; AUTH-001). Unpinned.\n";
    write(r, "docs/llds/shared.md", entry);
    write(r, "docs/billing.md", entry);
    write(r, "docs/high-level-design.md", entry);
    let repo = LidRepo::discover(r).unwrap();
    assert_eq!(
        relied_on_by(&repo, "AUTH-001"),
        [
            reliance(&["billing"], "docs/billing.md:3", "AUTH-001"),
            reliance(&["auth"], "docs/high-level-design.md:3", "AUTH-001"),
            reliance(&["auth", "billing"], "docs/llds/shared.md:3", "AUTH-001"),
        ]
    );
}

/// A schema 1 project with a linked spec file, a linked folder of design
/// docs and one file of each other kind that is loaded.
#[cfg(unix)]
fn linked_project() -> (tempfile::TempDir, PathBuf, LidRepo) {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let r = fs::canonicalize(dir.path()).unwrap().join("real");
    write(
        &r,
        "docs/arrows/index.yaml",
        "schema_version: 1\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n",
    );
    write(&r, "docs/arrows/auth.md", "# auth\n");
    write(&r, "docs/high-level-design.md", "# HLD\n");
    write(&r, "docs/decisions/one.md", "# One\n");
    write(&r, "docs/shared/auth.md", "- [ ] **AUTH-001**: a.\n");
    write(&r, "docs/shared/llds/auth.md", "# auth design\n");
    fs::create_dir_all(r.join("docs/specs")).unwrap();
    symlink("../shared/auth.md", r.join("docs/specs/auth.md")).unwrap();
    symlink("shared/llds", r.join("docs/llds")).unwrap();
    symlink(&r, r.with_file_name("alias")).unwrap();
    let repo = LidRepo::discover(&r).unwrap();
    (dir, r, repo)
}

// @spec CORE-053
#[cfg(unix)]
#[test]
fn loaded_path_keeps_links_below_the_root_and_resolves_the_root() {
    let (_dir, root, repo) = linked_project();
    let alias = root.with_file_name("alias");
    for rel in [
        "docs/specs/auth.md",
        "docs/llds/auth.md",
        "docs/arrows/auth.md",
        "docs/arrows/index.yaml",
        "docs/arrows/stamps.yaml",
        "docs/high-level-design.md",
        "docs/decisions/one.md",
    ] {
        let expected = Some(root.join(rel));
        assert_eq!(repo.loaded_path(&root.join(rel)), expected, "{rel}");
        assert_eq!(repo.loaded_path(&alias.join(rel)), expected, "{rel}");
    }
}

#[cfg(unix)]
#[test]
fn loaded_path_is_none_for_a_file_the_project_does_not_load_by_that_name() {
    let (_dir, root, repo) = linked_project();
    for path in [
        // The targets of the links.
        root.join("docs/shared/auth.md"),
        root.join("docs/shared/llds/auth.md"),
        root.join("docs/specs/missing.md"),
        root.join("docs"),
        root.clone(),
        // The same path below a folder that is not the root.
        root.with_file_name("other").join("docs/specs/auth.md"),
        PathBuf::from("docs/specs/auth.md"),
    ] {
        assert_eq!(repo.loaded_path(&path), None, "{}", path.display());
    }
}

#[cfg(unix)]
#[test]
fn loaded_path_tells_apart_a_file_and_itself_through_a_link_to_the_root() {
    let (_dir, root, _) = linked_project();
    std::os::unix::fs::symlink("../..", root.join("docs/specs/all")).unwrap();
    let repo = LidRepo::discover(&root).unwrap();
    let nested = root.join("docs/specs/all/docs/specs/auth.md");
    assert!(repo.is_spec_file(&nested), "the link is followed");
    assert_eq!(repo.loaded_path(&nested), Some(nested));
}

/// Absolute paths that reach the project by another spelling than its
/// canonical root: through a link, with `..`, or in another case.
mod other_spellings {
    use super::*;

    /// `src/a.rs` cites TASK-001; `docs/intent/linked` is a link to
    /// `shared/linked`, which holds a specs file.
    fn files(r: &Path) {
        write(
            r,
            "docs/arrows/index.yaml",
            "schema_version: 2\narrows:\n  task:\n    status: MAPPED\n    detail: task/overview.md\n  linked:\n    status: MAPPED\n    detail: linked/overview.md\n",
        );
        write(r, "docs/arrows/task/overview.md", "# task\n");
        write(r, "docs/arrows/linked/overview.md", "# linked\n");
        write(
            r,
            "docs/intent/task/task-specs.md",
            "# task\n\n- [x] **TASK-001**: a.\n",
        );
        write(
            r,
            "shared/linked/linked-specs.md",
            "# linked\n\n- [x] **LINKED-001**: b.\n",
        );
        write(r, "src/a.rs", "// @spec TASK-001, LINKED-001\n");
    }

    fn specs_of(repo: &LidRepo, path: PathBuf) -> Vec<String> {
        let impact = repo.impact(&[path], false);
        impact.specs.iter().map(ToString::to_string).collect()
    }

    #[cfg(unix)]
    mod links {
        use std::os::unix::fs::symlink;

        use super::*;

        struct Linked {
            _dir: tempfile::TempDir,
            repo: LidRepo,
            /// A link to the root.
            alias: PathBuf,
            /// A link, outside the project, to its `src`.
            src: PathBuf,
            /// The folder that holds the root and both links.
            outside: PathBuf,
        }

        fn linked() -> Linked {
            let dir = tempfile::tempdir().unwrap();
            let outside = dir.path().canonicalize().unwrap();
            let root = outside.join("project");
            fs::create_dir(&root).unwrap();
            files(&root);
            symlink("../../shared/linked", root.join("docs/intent/linked")).unwrap();
            symlink("nowhere", root.join("src/dangling.rs")).unwrap();
            symlink("src", root.join("app")).unwrap();
            let alias = outside.join("alias");
            symlink(&root, &alias).unwrap();
            let src = outside.join("src-link");
            symlink(root.join("src"), &src).unwrap();
            Linked {
                repo: LidRepo::discover(&root).unwrap(),
                _dir: dir,
                alias,
                src,
                outside,
            }
        }

        #[test]
        fn a_deleted_file_is_named_from_the_root() {
            let l = linked();
            for (given, expected) in [
                (l.alias.join("src/gone.rs"), "src/gone.rs"),
                (l.alias.join("gone/deep/x.rs"), "gone/deep/x.rs"),
                (
                    l.alias.join("docs/intent/linked/gone.md"),
                    "docs/intent/linked/gone.md",
                ),
                (l.src.join("gone.rs"), "src/gone.rs"),
                (l.src.join("gone/x.rs"), "src/gone/x.rs"),
                (l.alias.join("src/dangling.rs"), "src/dangling.rs"),
            ] {
                assert_eq!(l.repo.relative(&given), Path::new(expected), "{given:?}");
            }
        }

        #[test]
        fn a_deleted_arrow_doc_keeps_its_segment() {
            let l = linked();
            fs::remove_file(l.repo.root.join("docs/arrows/task/overview.md")).unwrap();
            let impact = l
                .repo
                .impact(&[l.alias.join("docs/arrows/task/overview.md")], false);
            let segments: Vec<&str> = impact.segments.iter().map(AsRef::as_ref).collect();
            assert_eq!(segments, ["task"]);
            assert_eq!(impact.unmapped, Vec::<PathBuf>::new());
        }

        /// Files are loaded under the name of the link that leads to them.
        #[test]
        fn a_file_in_a_linked_folder_keeps_the_name_it_was_loaded_by() {
            let l = linked();
            let rel = "docs/intent/linked/linked-specs.md";
            let by_root = l.repo.impact(&[l.repo.root.join(rel)], false);
            assert_eq!(by_root.files[0].path, Path::new(rel));
            assert_eq!(by_root.specs.len(), 1);
            assert_eq!(l.repo.impact(&[l.alias.join(rel)], false), by_root);
        }

        #[test]
        fn an_existing_file_is_found_through_either_link() {
            let l = linked();
            for given in [l.alias.join("src/a.rs"), l.src.join("a.rs")] {
                let specs = specs_of(&l.repo, given.clone());
                assert_eq!(specs, ["LINKED-001", "TASK-001"], "{given:?}");
            }
        }

        /// The citation scan follows no links, so a source file is known by
        /// its own place only.
        #[test]
        fn a_source_file_in_a_linked_folder_is_found_in_its_own_place() {
            let l = linked();
            let given = l.alias.join("app/a.rs");
            assert_eq!(l.repo.relative(&given), Path::new("src/a.rs"));
            assert_eq!(specs_of(&l.repo, given), ["LINKED-001", "TASK-001"]);
        }

        #[test]
        fn dots_are_resolved_by_name_below_the_root() {
            let l = linked();
            let specs = specs_of(&l.repo, l.repo.root.join("docs/../src/a.rs"));
            assert_eq!(specs, ["LINKED-001", "TASK-001"]);
            for given in [
                l.alias.join("missing/../src/gone.rs"),
                l.repo.root.join("../project/src/gone.rs"),
            ] {
                let rel = l.repo.relative(&given);
                assert_eq!(rel, Path::new("src/gone.rs"), "{given:?}");
            }
        }

        #[test]
        fn a_path_outside_the_project_is_returned_unchanged() {
            let l = linked();
            write(&l.outside, "other/here.rs", "");
            for given in [
                l.outside.join("other/here.rs"),
                l.outside.join("other/gone.rs"),
                l.outside.join("gone/x.rs"),
                l.repo.root.join("../other/x.rs"),
                l.alias.join("../other/x.rs"),
            ] {
                assert_eq!(l.repo.relative(&given), given);
            }
        }
    }

    /// Skipped where the disk tells names apart by case.
    #[test]
    fn another_case_of_the_root_is_the_same_project() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().join("project");
        fs::create_dir(&root).unwrap();
        files(&root);
        let upper = root.with_file_name("PROJECT");
        if !upper.exists() {
            return;
        }
        let repo = LidRepo::discover(&root).unwrap();
        assert_eq!(specs_of(&repo, upper.join("SRC/A.rs")).len(), 2);
        for gone in ["src/gone.rs", "SRC/gone.rs"] {
            assert_eq!(repo.relative(&upper.join(gone)), Path::new("src/gone.rs"));
        }
    }

    /// The canonical root starts with `\\?\`, which nobody types.
    #[cfg(windows)]
    #[test]
    fn a_plain_windows_path_is_named_from_the_root() {
        let dir = tempfile::tempdir().unwrap();
        files(dir.path());
        let repo = LidRepo::discover(dir.path()).unwrap();
        let root = repo.root.to_str().unwrap();
        let plain = root.strip_prefix(r"\\?\").unwrap();
        for given in [
            format!(r"{plain}\src\gone.rs"),
            format!("{}/src/gone.rs", plain.replace('\\', "/")),
        ] {
            let rel = repo.relative(Path::new(&given));
            assert_eq!(rel, Path::new("src/gone.rs"), "{given}");
        }
        let existing = PathBuf::from(format!(r"{plain}\src\a.rs"));
        assert_eq!(specs_of(&repo, existing).len(), 2);
    }
}
