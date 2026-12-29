//! Arrow doc references written with `.` and `..`: resolved by name from the
//! project root, as the loader does.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::PathBuf;

use lid_core::model::CitationKind;
use lid_core::navigator::build_graph;
use lid_core::query::SpecQuery;
use lid_core::settings::run_checks;
use lid_core::{CheckId, LidRepo};

struct Project {
    dir: tempfile::TempDir,
}

impl Project {
    fn new(files: &[(&str, &str)]) -> Self {
        let project = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        for (rel, text) in files {
            project.write(rel, text);
        }
        project
    }

    fn write(&self, rel: &str, text: &str) {
        let path = self.dir.path().join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn load(&self) -> LidRepo {
        LidRepo::discover(self.dir.path()).unwrap()
    }
}

/// The messages of the findings of `check`.
fn of(repo: &LidRepo, check: CheckId) -> Vec<String> {
    run_checks(repo, None)
        .into_iter()
        .filter(|f| f.check == check)
        .map(|f| f.message)
        .collect()
}

const SPECS: &str = "# login\n\n- [ ] **AUTH-001**: The system shall log in.\n";

/// A schema 1 project whose segment `auth` has a design doc and a specs file
/// that are not named after it, listed as `lld` and `ears`.
fn flat(detail: &str, lld: &str, ears: &str) -> Project {
    let index =
        format!("schema_version: 1\narrows:\n  auth:\n    status: MAPPED\n    detail: {detail}\n");
    let arrow = format!("# auth\n\n## References\n\n### LLD\n- {lld}\n\n### EARS\n- {ears}\n");
    Project::new(&[
        ("docs/arrows/index.yaml", &index),
        ("docs/arrows/auth.md", &arrow),
        ("docs/llds/sessions.md", "# Sessions\n"),
        ("docs/specs/login.md", SPECS),
    ])
}

/// Every reader finds the two files, and nothing is reported about them.
fn assert_matched(project: &Project, what: &str) {
    let repo = project.load();
    let at = |rel: &str| repo.root.join(rel);

    let docs: Vec<&PathBuf> = repo
        .segment_design_docs("auth")
        .into_iter()
        .map(|d| &d.path)
        .collect();
    assert_eq!(docs, [&at("docs/llds/sessions.md")], "{what}");
    let specs = repo.segment_spec_file("auth").map(|f| &f.path);
    assert_eq!(specs, Some(&at("docs/specs/login.md")), "{what}");

    let graph = build_graph(&repo);
    let node = graph.nodes.iter().find(|n| n.id == "auth").unwrap();
    assert_eq!(node.lld_file, Some(at("docs/llds/sessions.md")), "{what}");

    let query = SpecQuery {
        segment: Some("auth".to_owned()),
        ..SpecQuery::default()
    };
    let ids: Vec<String> = repo
        .specs_matching(&query)
        .unwrap()
        .iter()
        .map(|hit| hit.spec.id.to_string())
        .collect();
    assert_eq!(ids, ["AUTH-001"], "{what}");

    for check in [
        CheckId::Orphan,
        CheckId::ReferenceCoherence,
        CheckId::Schema,
    ] {
        assert_eq!(of(&repo, check), [""; 0], "{what}");
    }
}

// @spec CORE-068
#[test]
fn a_schema_1_segment_has_the_files_its_references_lead_to() {
    for (lld, ears) in [
        ("docs/llds/sessions.md", "docs/specs/login.md"),
        ("./docs/llds/./sessions.md", "./docs/specs/login.md"),
        (
            "docs/arrows/../llds/sessions.md",
            "docs/arrows/../specs/login.md",
        ),
        // By name: the folder before `..` need not exist.
        (
            "docs/gone/../llds/sessions.md",
            "docs/gone/../specs/login.md",
        ),
    ] {
        assert_matched(&flat("auth.md", lld, ears), lld);
    }
}

// @spec CORE-068
#[cfg(unix)]
#[test]
fn a_linked_folder_before_dotdot_is_resolved_by_name() {
    let project = flat(
        "auth.md",
        "docs/link/../llds/sessions.md",
        "docs/link/../specs/login.md",
    );
    // On disk, `docs/link/..` is `far`, which has no `llds`.
    fs::create_dir_all(project.dir.path().join("far/away")).unwrap();
    std::os::unix::fs::symlink(
        project.dir.path().join("far/away"),
        project.dir.path().join("docs/link"),
    )
    .unwrap();
    assert_matched(&project, "docs/link/..");
}

// @spec CORE-068
#[test]
fn a_detail_path_with_dotdot_leads_to_its_arrow_doc() {
    let project = flat(
        "../arrows/auth.md",
        "docs/llds/sessions.md",
        "docs/specs/login.md",
    );
    assert_matched(&project, "../arrows/auth.md");
}

// @spec CORE-068
#[test]
fn impact_names_the_segment_that_lists_the_file() {
    let project = flat(
        "../arrows/auth.md",
        "docs/arrows/../llds/sessions.md",
        "docs/arrows/../specs/login.md",
    );
    let repo = project.load();
    for rel in [
        "docs/llds/sessions.md",
        "docs/specs/login.md",
        "docs/arrows/auth.md",
    ] {
        let impact = repo.impact(&[PathBuf::from(rel)], false);
        let segments: Vec<&str> = impact.segments.iter().map(AsRef::as_ref).collect();
        assert_eq!(segments, ["auth"], "{rel}");
    }
}

// @spec CORE-068
#[test]
fn impact_names_the_segment_whose_detail_is_a_design_doc() {
    let project = Project::new(&[
        (
            "docs/arrows/index.yaml",
            "schema_version: 2\narrows:\n  app:\n    status: MAPPED\n    \
             detail: ../intent/app/overview-design.md\n",
        ),
        ("docs/intent/app/overview-design.md", "# App\n"),
    ]);
    let impact = project.load().impact(
        &[PathBuf::from("docs/intent/app/overview-design.md")],
        false,
    );
    let segments: Vec<&str> = impact.segments.iter().map(AsRef::as_ref).collect();
    assert_eq!(segments, ["app"]);
}

/// A schema 2 project; `lists` are the arrow doc's reference sections, and
/// `unmapped` the index's `unmapped.docs.intent`.
fn tree(lists: &str, unmapped: &str) -> Project {
    let index = format!(
        "schema_version: 2\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n\
         unmapped:\n  docs:\n    intent: [{unmapped}]\n"
    );
    Project::new(&[
        ("docs/arrows/index.yaml", &index),
        (
            "docs/arrows/auth.md",
            &format!("# auth\n\n## References\n\n{lists}"),
        ),
        ("docs/intent/auth/auth-design.md", "# Auth\n"),
        ("docs/intent/auth/auth-specs.md", SPECS),
        ("e2e/login.ts", "// @spec AUTH-001\n"),
        ("src/login.ts", "// @spec AUTH-001\n"),
    ])
}

const LISTED: &str = "### LLD\n- docs/arrows/../intent/auth/auth-design.md\n\n\
                      ### EARS\n- docs/arrows/../intent/auth/auth-specs.md\n";

// @spec CORE-068
#[test]
fn a_schema_2_file_listed_with_dotdot_is_no_orphan() {
    assert_eq!(of(&tree(LISTED, "").load(), CheckId::Orphan), [""; 0]);
    let unmapped =
        "docs/arrows/../intent/auth/auth-design.md, docs/gone/../intent/auth/auth-specs.md";
    assert_eq!(of(&tree("", unmapped).load(), CheckId::Orphan), [""; 0]);
}

/// How the citation in `file` counts when the arrow doc lists `entry` under
/// `### Tests`.
fn kind_of(entry: &str, file: &str) -> CitationKind {
    let repo = tree(&format!("{LISTED}\n### Tests\n- `{entry}`\n"), "").load();
    let path = repo.root.join(file);
    let citation = repo.citations.iter().find(|c| c.file == path).unwrap();
    citation.kind
}

// @spec CORE-068
#[test]
fn a_tests_entry_with_dotdot_declares_the_folder_it_leads_to() {
    for entry in ["e2e/", "./e2e/", "docs/../e2e/", "docs/gone/../../e2e"] {
        assert_eq!(
            kind_of(entry, "e2e/login.ts"),
            CitationKind::Test,
            "{entry}"
        );
        assert_eq!(
            kind_of(entry, "src/login.ts"),
            CitationKind::Code,
            "{entry}"
        );
    }
    // Out of the project, and the root itself.
    for entry in ["../e2e/", "e2e/..", "./"] {
        assert_eq!(
            kind_of(entry, "e2e/login.ts"),
            CitationKind::Code,
            "{entry}"
        );
    }
}

/// Written relative to the arrow doc, which the format does not allow.
#[test]
fn a_reference_that_climbs_out_is_not_matched_and_is_reported() {
    let lists = "### LLD\n- ../../intent/auth/auth-design.md\n\n\
                 ### EARS\n- docs/intent/auth/auth-specs.md\n";
    let repo = tree(lists, "").load();
    assert_eq!(
        of(&repo, CheckId::Orphan),
        ["LLD `docs/intent/auth/auth-design.md` is not referenced from any arrow doc"]
    );
    assert_eq!(
        of(&repo, CheckId::Schema),
        [
            "arrow `docs/arrows/auth.md` lists `../../intent/auth/auth-design.md`, which leads \
          outside the project or to a hidden path; it was not loaded"
        ]
    );
}
