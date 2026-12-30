//! The `work-ordering` check: `blocks` and `blockedBy` in `index.yaml`
//! against the `## Relies on` entries of the design docs.
#![allow(clippy::unwrap_used)]

use std::fs;

use lid_core::checks::{Check, DagCheck, WorkOrderingCheck, default_checks};
use lid_core::edit::{
    AddSegment, ConnectionKind, UpdateSegment, add_segment, remove_connection, update_segment,
};
use lid_core::lock::LockedRepo;
use lid_core::model::{SegmentId, Status};
use lid_core::{CheckId, Finding, LidRepo, Severity};

/// A project with the segments `arrows` (the YAML below `arrows:`), and per
/// `(path below docs/, text)` a file. Each segment in the arrows that has a
/// `detail:` gets that file from the caller, or none.
fn project(arrows: &str, docs: &[(&str, &str)]) -> (tempfile::TempDir, LidRepo) {
    let dir = tempfile::tempdir().unwrap();
    let write = |rel: &str, text: &str| {
        let path = dir.path().join("docs").join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    write(
        "arrows/index.yaml",
        &format!("schema_version: 2\narrows:\n{arrows}"),
    );
    for (rel, text) in docs {
        write(rel, text);
    }
    let repo = LidRepo::discover(dir.path()).unwrap();
    (dir, repo)
}

/// `(message, file, line)` of each finding, which are all warnings.
fn found(repo: &LidRepo) -> Vec<(String, String, Option<usize>)> {
    WorkOrderingCheck
        .run(repo)
        .into_iter()
        .map(|f: Finding| {
            assert_eq!(f.severity, Severity::Warning);
            assert!(f.remediation.is_some(), "{f:?}");
            let at = f.location.unwrap();
            let file = at.path.strip_prefix(&repo.root).unwrap_or(&at.path);
            (
                f.message,
                file.to_string_lossy().replace('\\', "/"),
                at.line,
            )
        })
        .collect()
}

fn messages(arrows: &str, docs: &[(&str, &str)]) -> Vec<String> {
    let (_dir, repo) = project(arrows, docs);
    found(&repo).into_iter().map(|(m, _, _)| m).collect()
}

const ON_BILLING: &str = "# auth\n\n## Relies on\n\n- a (`billing`; BILL-001). Unpinned.\n";
const AUTH: &str = "intent/auth/auth-design.md";
const OF_A_VENDOR: &str = "## Relies on\n\n- a (Some vendor: its docs). Unpinned.\n";
const INDEX: &str = "docs/arrows/index.yaml";

const MISSING: &str = "`auth` relies on `billing`, but is not `blockedBy` it in index.yaml";
const UNDECLARED: &str = "`auth` is `blockedBy` `billing` in index.yaml, but its design doc has no `## Relies on` entry for it";

/// `auth` and `billing`, with the given extra fields.
fn pair(auth: &str, billing: &str) -> String {
    format!(
        "  auth:\n    status: MAPPED\n    detail: auth.md\n{auth}  billing:\n    status: MAPPED\n    detail: billing.md\n{billing}"
    )
}

// @spec CORE-079
#[test]
fn an_entry_without_an_edge_is_a_missing_edge_at_the_entry() {
    let (_dir, repo) = project(&pair("", ""), &[(AUTH, ON_BILLING)]);
    assert_eq!(
        found(&repo),
        [(MISSING.to_owned(), format!("docs/{AUTH}"), Some(5))]
    );
}

#[test]
fn several_entries_on_one_node_are_one_missing_edge() {
    let twice = format!("{ON_BILLING}- b (`billing`; BILL-002). Unpinned.\n");
    assert_eq!(messages(&pair("", ""), &[(AUTH, &twice)]), [MISSING]);
}

// @spec CORE-081
#[test]
fn drift_that_names_the_other_segment_explains_a_missing_edge() {
    for drift in [
        "the edge to billing would close a cycle",
        "left out: `billing`",
        "billing.",
    ] {
        let arrows = pair(&format!("    drift: '{drift}'\n"), "");
        assert_eq!(messages(&arrows, &[(AUTH, ON_BILLING)]), [""; 0], "{drift}");
    }
    for drift in ["billing-api is late", "prebilling", "the-billing"] {
        let arrows = pair(&format!("    drift: '{drift}'\n"), "");
        assert_eq!(
            messages(&arrows, &[(AUTH, ON_BILLING)]),
            [MISSING],
            "{drift}"
        );
    }
    // The other segment's drift does not explain what this one leaves out.
    let arrows = pair("", "    drift: auth relies on this\n");
    assert_eq!(messages(&arrows, &[(AUTH, ON_BILLING)]), [MISSING]);
}

// @spec CORE-079
#[test]
fn edges_that_match_the_entries_give_nothing() {
    let arrows = pair("    blockedBy: [billing]\n", "    blocks: [auth]\n");
    assert_eq!(messages(&arrows, &[(AUTH, ON_BILLING)]), [""; 0]);
}

/// `auth` relies on `billing`, with both sides; `billing` is also blocked by
/// `auth`, which nothing declares.
const BOTH_WAYS: (&str, &str) = (
    "    blockedBy: [billing]\n    blocks: [billing]\n",
    "    blocks: [auth]\n    blockedBy: [auth]\n",
);

// @spec CORE-080
#[test]
fn an_edge_without_an_entry_is_undeclared_at_the_index() {
    let (_dir, repo) = project(&pair(BOTH_WAYS.0, BOTH_WAYS.1), &[(AUTH, ON_BILLING)]);
    assert_eq!(
        found(&repo),
        [(
            "`billing` is `blockedBy` `auth` in index.yaml, but its design doc has no `## Relies on` entry for it"
                .to_owned(),
            INDEX.to_owned(),
            None
        )]
    );
}

// @spec CORE-081
#[test]
fn drift_of_either_segment_explains_an_undeclared_edge() {
    let drift = "    drift: billing waits for auth\n";
    for (auth, billing) in [(drift, ""), ("", drift)] {
        let arrows = pair(
            &format!("{}{auth}", BOTH_WAYS.0),
            &format!("{}{billing}", BOTH_WAYS.1),
        );
        // It names `auth` in the drift of `billing`, or the reverse.
        assert_eq!(messages(&arrows, &[(AUTH, ON_BILLING)]), [""; 0]);
    }
}

/// `web` has the child `auth`, and `billing` stands beside them. `auth` is
/// blocked by `billing` and declares nothing itself.
fn family(web: &str) -> String {
    format!(
        "  web:\n    status: MAPPED\n    detail: web.md\n    children: [auth]\n{web}  auth:\n    status: MAPPED\n    detail: auth.md\n    parent: web\n    blockedBy: [billing]\n  billing:\n    status: MAPPED\n    detail: billing.md\n    blocks: [auth]\n"
    )
}

// @spec CORE-080
#[test]
fn an_entry_of_an_ancestor_or_of_the_root_design_allows_an_edge() {
    for doc in ["intent/web/web-design.md", "high-level-design.md"] {
        assert_eq!(
            messages(&family(""), &[(doc, ON_BILLING)]),
            [""; 0],
            "{doc}"
        );
    }
    assert_eq!(
        messages(
            &family(""),
            &[(
                "intent/billing/billing-design.md",
                "## Relies on\n\n- a (Some vendor: its docs). Unpinned.\n"
            )]
        ),
        [UNDECLARED],
    );
}

// @spec CORE-079
#[test]
fn an_entry_of_an_ancestor_or_of_the_root_design_requires_no_edge() {
    let arrows = family("")
        .replace("    blockedBy: [billing]\n", "")
        .replace("    blocks: [auth]\n", "");
    for doc in ["intent/web/web-design.md", "high-level-design.md"] {
        assert_eq!(messages(&arrows, &[(doc, ON_BILLING)]), [""; 0], "{doc}");
    }
}

// @spec CORE-080
#[test]
fn an_edge_on_one_side_is_one_finding_either_way_round() {
    assert_eq!(
        messages(
            &pair("    blockedBy: [billing]\n", ""),
            &[(AUTH, ON_BILLING)]
        ),
        ["`auth` is `blockedBy` `billing`, but `billing` does not list `auth` in `blocks`"]
    );
    assert_eq!(
        messages(&pair("", "    blocks: [auth]\n"), &[(AUTH, ON_BILLING)]),
        ["`billing` `blocks` `auth`, but `auth` does not list `billing` in `blockedBy`"]
    );
}

// @spec CORE-080
#[test]
fn an_undeclared_edge_on_one_side_is_one_finding_that_names_that_side() {
    let other = ("intent/billing/billing-design.md", OF_A_VENDOR);
    assert_eq!(
        messages(&pair("    blockedBy: [billing]\n", ""), &[other]),
        [UNDECLARED]
    );
    assert_eq!(
        messages(&pair("", "    blocks: [auth]\n"), &[other]),
        [
            "`billing` `blocks` `auth` in index.yaml, but the design doc of `auth` has no `## Relies on` entry for it"
        ]
    );
}

/// `auth` leaves the edge out and says so, but `billing` still lists it.
#[test]
fn an_edge_left_out_on_one_side_only_can_be_removed_on_the_other() {
    let arrows = pair(
        "    drift: not blockedBy billing, a cycle\n",
        "    blocks: [auth]\n",
    );
    let (_dir, repo) = project(&arrows, &[(AUTH, ON_BILLING)]);
    let fixes: Vec<String> = (WorkOrderingCheck.run(&repo).into_iter())
        .filter_map(|f| f.remediation)
        .collect();
    assert_eq!(
        fixes,
        [
            "add `billing` to the `blockedBy` of `auth`, or remove `auth` from the `blocks` of `billing` if `drift` says the edge is left out"
        ]
    );
}

/// `money` groups `billing` (BILL-001) and `tax` (TAX-001).
const MONEY: &str = "  auth:\n    status: MAPPED\n    detail: auth.md\n  money:\n    status: MAPPED\n    detail: money.md\n    children: [billing, tax]\n  billing:\n    status: MAPPED\n    detail: billing.md\n    parent: money\n  tax:\n    status: MAPPED\n    detail: tax.md\n    parent: money\n";

const MONEY_SPECS: [(&str, &str); 2] = [
    (
        "intent/money/billing/billing-specs.md",
        "# billing\n\n- [ ] **BILL-001**: a\n",
    ),
    (
        "intent/money/tax/tax-specs.md",
        "# tax\n\n- [ ] **TAX-001**: a\n",
    ),
];

fn on_money(entry: &str) -> Vec<String> {
    let text = format!("# auth\n\n## Relies on\n\n- {entry}\n");
    messages(MONEY, &[MONEY_SPECS[0], MONEY_SPECS[1], (AUTH, &text)])
}

// @spec CORE-082
#[test]
fn an_entry_on_a_grouping_node_stands_for_the_segments_that_define_its_specs() {
    assert_eq!(on_money("a (`money`; BILL-001). Unpinned."), [MISSING]);
    assert_eq!(
        on_money("a (`money`; BILL-001, TAX-001). Unpinned."),
        [
            MISSING,
            "`auth` relies on `tax`, but is not `blockedBy` it in index.yaml"
        ]
    );
}

// @spec CORE-082
#[test]
fn an_entry_on_a_grouping_node_that_cites_no_spec_below_it_is_reported() {
    let expected = "auth: reliance entry on `money`, which has children, cites no spec that they define, so it implies no `blockedBy` edge";
    assert_eq!(on_money("a (`money` § Rounding). Unpinned."), [expected]);
    assert_eq!(on_money("a (`money`; AUTH-001). Unpinned."), [expected]);
}

// @spec CORE-082
#[test]
fn drift_that_names_the_grouping_node_explains_an_entry_without_a_spec() {
    let arrows = MONEY.replacen(
        "    detail: auth.md\n",
        "    detail: auth.md\n    drift: no spec of money states the rounding\n",
        1,
    );
    let text = "## Relies on\n\n- a (`money` § Rounding). Unpinned.\n";
    assert_eq!(messages(&arrows, &[(AUTH, text)]), [""; 0]);
}

// @spec CORE-082
#[test]
fn an_entry_of_the_root_design_that_cites_no_spec_is_reported_once() {
    let text = "# shop\n\n## Relies on\n\n- a (`money` § Rounding). Unpinned.\n";
    let (_dir, repo) = project(MONEY, &[("high-level-design.md", text)]);
    let found = found(&repo);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0]
            .0
            .contains("reliance entry on `money`, which has children, cites no spec"),
        "{found:?}"
    );
    assert_eq!(
        (found[0].1.as_str(), found[0].2),
        ("docs/high-level-design.md", Some(5))
    );
}

// @spec CORE-082
#[test]
fn an_edge_to_the_grouping_node_an_entry_names_is_told_where_it_belongs() {
    let arrows = MONEY
        .replacen(
            "    detail: auth.md\n",
            "    detail: auth.md\n    blockedBy: [money, billing]\n",
            1,
        )
        .replacen(
            "    detail: money.md\n",
            "    detail: money.md\n    blocks: [auth]\n",
            1,
        )
        .replacen(
            "    detail: billing.md\n",
            "    detail: billing.md\n    blocks: [auth]\n",
            1,
        );
    let text = "## Relies on\n\n- a (`money`; BILL-001). Unpinned.\n";
    assert_eq!(
        messages(&arrows, &[MONEY_SPECS[0], MONEY_SPECS[1], (AUTH, text)]),
        [
            "index.yaml has an edge from `money` to `auth`, but `money` has children, so the entry stands for the segments below it that define the specs it cites"
        ]
    );
}

/// `BILL-10-12` is one ID here, not `BILL-10` to `BILL-12`.
// @spec CORE-082
#[test]
fn an_id_that_looks_like_a_range_is_not_read_as_one_when_a_spec_has_it() {
    let docs = [
        (MONEY_SPECS[0].0, "# billing\n\n- [ ] **BILL-10-12**: a\n"),
        (MONEY_SPECS[1].0, "# tax\n\n- [ ] **BILL-10**: a\n"),
        (
            AUTH,
            "## Relies on\n\n- a (`money`; BILL-10-12). Unpinned.\n",
        ),
    ];
    assert_eq!(messages(MONEY, &docs), [MISSING]);
}

#[test]
fn the_flat_layout_is_checked_too() {
    let dir = tempfile::tempdir().unwrap();
    for (rel, text) in [
        (
            "arrows/index.yaml",
            format!("schema_version: 1\narrows:\n{}", pair("", "")),
        ),
        ("llds/auth.md", ON_BILLING.to_owned()),
    ] {
        let path = dir.path().join("docs").join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let repo = LidRepo::discover(dir.path()).unwrap();
    assert_eq!(
        found(&repo),
        [(MISSING.to_owned(), "docs/llds/auth.md".to_owned(), Some(5))]
    );
}

// @spec CORE-079
#[test]
fn an_entry_on_itself_an_ancestor_or_nothing_in_the_index_implies_no_edge() {
    let arrows = family("")
        .replace("    blockedBy: [billing]\n", "")
        .replace("    blocks: [auth]\n", "");
    for owner in ["auth", "web", "stripe"] {
        let text = format!("# auth\n\n## Relies on\n\n- a (`{owner}`; X-001). Unpinned.\n");
        assert_eq!(
            messages(&arrows, &[("intent/web/auth/auth-design.md", &text)]),
            [""; 0],
            "{owner}"
        );
    }
}

/// Upstream leaves the lists of a grouping node empty.
// @spec CORE-079
#[test]
fn a_grouping_node_with_entries_needs_no_edges() {
    let text = ON_BILLING.replace("billing", "auth");
    assert_eq!(
        messages(MONEY, &[("intent/money/money-design.md", &text)]),
        [""; 0]
    );
}

// @spec CORE-083
#[test]
fn a_project_without_entries_is_not_checked() {
    let arrows = pair("    blockedBy: [billing]\n", "    blockedBy: [auth]\n");
    for design in ["# auth\n", "# auth\n\n## Relies on\n\nNothing yet.\n"] {
        assert_eq!(messages(&arrows, &[(AUTH, design)]), [""; 0], "{design}");
    }
}

/// `schema` reports a segment that is not in the index.
#[test]
fn an_edge_to_an_unknown_segment_is_left_to_schema() {
    let arrows = pair(
        "    blockedBy: [billing, gone]\n    blocks: [lost]\n",
        "    blocks: [auth]\n",
    );
    assert_eq!(messages(&arrows, &[(AUTH, ON_BILLING)]), [""; 0]);
}

/// Each relies on the other. The edge left out is named in `drift`.
// @spec CORE-081
#[test]
fn a_cycle_with_one_edge_left_out_satisfies_this_check_and_dag() {
    let arrows = pair(
        "    blockedBy: [billing]\n",
        "    blocks: [auth]\n    drift: also relies on auth, left out to break the cycle\n",
    );
    let on_auth = "## Relies on\n\n- a (`auth`; AUTH-001). Unpinned.\n";
    let docs = [
        (AUTH, ON_BILLING),
        ("intent/billing/billing-design.md", on_auth),
    ];
    let (_dir, repo) = project(&arrows, &docs);
    assert_eq!(found(&repo), []);
    assert_eq!(DagCheck.run(&repo), []);
}

/// `parent` links that form a loop must not hang the check.
#[test]
fn a_parent_loop_ends() {
    let arrows = pair(
        "    parent: billing\n    children: [billing]\n",
        "    parent: auth\n    children: [auth]\n",
    );
    let (_dir, repo) = project(&arrows, &[(AUTH, ON_BILLING)]);
    // Each is above the other, so neither needs an edge to it.
    assert_eq!(found(&repo), []);
}

#[test]
fn it_runs_by_default() {
    assert!(
        default_checks()
            .iter()
            .any(|c| c.id() == CheckId::WorkOrdering)
    );
    assert_eq!(CheckId::WorkOrdering.as_str(), "work-ordering");
}

const DERIVED: &str = "`blocks` and `blockedBy` are derived from the `## Relies on` entries in this project: change the entry in the design doc of the segment that relies on the other, or the next audit undoes this edit";

fn id(name: &str) -> SegmentId {
    SegmentId::parse(name).unwrap()
}

fn update(blocks: Option<Vec<SegmentId>>) -> UpdateSegment {
    UpdateSegment {
        segment_id: id("billing"),
        status: Some(Status::Audited),
        next: None,
        drift: None,
        blocks,
        children: None,
        parent: None,
    }
}

fn add(name: &str, blocks: Vec<SegmentId>) -> AddSegment {
    AddSegment {
        segment_id: id(name),
        status: Status::Unmapped,
        detail: format!("{name}/overview.md"),
        blocks,
        children: Vec::new(),
        spec_prefix: None,
        parent: None,
    }
}

/// Runs the same edits with and without a `## Relies on` entry.
// @spec CORE-084
#[test]
fn an_edit_of_the_derived_lists_warns_where_the_design_docs_have_entries() {
    let arrows = pair(
        "    blockedBy: [billing]\n    parent: web\n",
        "    blocks: [auth]\n",
    ) + "  web:\n    status: MAPPED\n    detail: web.md\n    children: [auth]\n";
    let mut written = Vec::new();
    for (design, warning) in [(ON_BILLING, Some(DERIVED)), ("# auth\n", None)] {
        let (dir, _) = project(&arrows, &[(AUTH, design)]);
        let repo = LockedRepo::open(dir.path()).unwrap();

        let plain = [
            add_segment(&repo, &add("tax", Vec::new())),
            update_segment(&repo, &update(None)),
            update_segment(&repo, &update(Some(vec![id("auth")]))),
            remove_connection(&repo, ConnectionKind::Children, &id("web"), &id("auth")),
        ];
        for edit in plain {
            assert_eq!(edit.unwrap().warning, None);
        }
        let edges = [
            add_segment(&repo, &add("mail", vec![id("auth")])),
            update_segment(&repo, &update(Some(vec![id("auth"), id("web")]))),
            remove_connection(&repo, ConnectionKind::Blocks, &id("billing"), &id("web")),
            remove_connection(
                &repo,
                ConnectionKind::BlockedBy,
                &id("auth"),
                &id("billing"),
            ),
        ];
        for edit in edges {
            let edit = edit.unwrap();
            assert_eq!(edit.warning.as_deref(), warning, "{}", edit.action);
        }
        drop(repo);
        written.push(fs::read_to_string(dir.path().join(INDEX)).unwrap());
    }
    assert_eq!(written[0], written[1]);
    assert!(!written[0].contains("blockedBy"), "{}", written[0]);
}
