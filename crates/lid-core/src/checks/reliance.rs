//! Reliance check.
//!
//! Implements the deterministic part of §7 of the upstream audit-checklist
//! (LID 1.5.0): each `## Relies on` entry of a design doc must name a node,
//! headings of that node's design doc and spec IDs of its spec files that
//! exist, and either a pinning test that exists or that it is unpinned.
//! Whether the reliance is real, and whether the test pins it, needs a
//! reader. An entry the parser cannot read is not reported.
//!
//! Besides the loaded repo this check reads the pinning test files.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::LidRepo;
use crate::model::{LldDoc, Pin, RelianceEntry, ReliancePointer, SpecId, SpecRef};
use crate::repo::inside_root;

use super::{Category, Check, CheckId, Finding, Location, Severity};

pub struct RelianceCheck;

impl Check for RelianceCheck {
    fn id(&self) -> CheckId {
        CheckId::Reliance
    }

    fn run(&self, repo: &LidRepo) -> Vec<Finding> {
        let mut run = Run {
            repo,
            specs: BTreeMap::new(),
            test_files: BTreeMap::new(),
            findings: Vec::new(),
        };
        for doc in repo.design_docs() {
            for entry in &doc.relies_on {
                run.entry(doc, entry);
            }
        }
        run.findings
    }
}

/// Why a pinning test file gave no text.
enum Unread {
    NotInProject,
    Failed(String),
}

struct Run<'a> {
    repo: &'a LidRepo,
    /// What `specs_of` gives, by owner: entries share few owners.
    specs: BTreeMap<&'a str, BTreeSet<&'a SpecId>>,
    /// Pinning test files by the path entries name: several share one.
    test_files: BTreeMap<&'a str, Result<String, Unread>>,
    findings: Vec<Finding>,
}

impl<'a> Run<'a> {
    fn entry(&mut self, doc: &LldDoc, entry: &'a RelianceEntry) {
        for pointer in &entry.pointers {
            self.pointer(doc, entry, pointer);
        }
        for pin in &entry.pins {
            self.pin(doc, entry, pin);
        }
        if !entry.states_pin {
            let on = entry
                .pointers
                .first()
                .map_or_else(String::new, |p| format!(" on `{}`", p.owner));
            self.findings.push(finding(
                self.repo,
                doc,
                entry,
                &format!("reliance entry{on} is neither pinned nor marked unpinned"),
                "end the entry with \"Pinned by `<test>` in `<file>`.\" or \"Unpinned.\"",
            ));
        }
    }

    fn pointer(&mut self, doc: &LldDoc, entry: &RelianceEntry, pointer: &'a ReliancePointer) {
        let repo = self.repo;
        let owner = pointer.owner.as_str();
        if !repo.has_segment(owner) {
            self.findings.push(finding(
                repo,
                doc,
                entry,
                &format!("reliance entry names `{owner}`, which is not a node in index.yaml"),
                "name the node that owns the decision, as index.yaml spells it",
            ));
            return;
        }
        let owner_docs = repo.segment_design_docs(owner);
        for heading in &pointer.headings {
            if owner_docs.iter().any(|d| has_heading(d, heading)) {
                continue;
            }
            let problem = match owner_docs.first() {
                Some(d) => format!("which {} does not have", repo.display_path(&d.path)),
                None => format!("but `{owner}` has no design doc"),
            };
            self.findings.push(finding(
                repo,
                doc,
                entry,
                &format!("reliance entry on `{owner}` names heading \"{heading}\", {problem}"),
                "point the entry at the heading that now states the decision",
            ));
        }
        let defined = self
            .specs
            .entry(owner)
            .or_insert_with(|| specs_of(repo, owner));
        for spec_ref in &pointer.spec_refs {
            let missing = undefined(spec_ref, defined);
            let Some(first) = missing.first() else {
                continue;
            };
            let are = if missing.len() == 1 { "is" } else { "are" };
            self.findings.push(Finding {
                spec: Some((*first).clone()),
                related: missing.iter().flat_map(|id| definitions(repo, id)).collect(),
                ..finding(
                    repo,
                    doc,
                    entry,
                    &format!(
                        "reliance entry on `{owner}` names {}, which {are} not defined in `{owner}`'s spec files",
                        id_list(&missing)
                    ),
                    "name the spec that now states the decision, and the node that owns it",
                )
            });
        }
    }

    fn pin(&mut self, doc: &LldDoc, entry: &RelianceEntry, pin: &'a Pin) {
        let repo = self.repo;
        let path = pin.path.as_str();
        let problems: Vec<String> = match self
            .test_files
            .entry(path)
            .or_insert_with(|| read_test_file(&repo.root, path))
        {
            Ok(text) => pin
                .tests
                .iter()
                .filter(|t| !contains_test(text, t))
                .map(|t| format!("`{t}` in `{path}`, which the file does not contain"))
                .collect(),
            Err(Unread::NotInProject) => {
                vec![format!(
                    "`{path}`, which is not a visible file in the project"
                )]
            }
            Err(Unread::Failed(e)) => vec![format!("`{path}`, which cannot be read: {e}")],
        };
        for problem in problems {
            self.findings.push(finding(
                repo,
                doc,
                entry,
                &format!("reliance entry is pinned by {problem}"),
                "name the test that pins the reliance, or mark the entry unpinned",
            ));
        }
    }
}

fn finding(
    repo: &LidRepo,
    doc: &LldDoc,
    entry: &RelianceEntry,
    problem: &str,
    fix: &str,
) -> Finding {
    Finding {
        check: CheckId::Reliance,
        severity: Severity::Warning,
        category: Category::References,
        message: format!("{}: {problem}", node_name(repo, doc)),
        location: Some(entry_location(doc, entry)),
        spec: None,
        remediation: Some(fix.to_owned()),
        related: Vec::new(),
    }
}

pub(super) fn entry_location(doc: &LldDoc, entry: &RelianceEntry) -> Location {
    Location {
        path: doc.path.clone(),
        line: Some(entry.line),
    }
}

/// The IDs defined in the spec files of `owner` and of every node below it:
/// a grouping node's decisions may be specified in its children.
fn specs_of<'a>(repo: &'a LidRepo, owner: &'a str) -> BTreeSet<&'a SpecId> {
    node_and_below(&children_by_node(repo), owner)
        .into_iter()
        .flat_map(|node| repo.segment_spec_files(node))
        .flat_map(|file| file.specs.iter().map(|s| &s.id))
        .collect()
}

/// The nodes directly below each node that has any, by either link:
/// `children` or `parent`.
pub(super) fn children_by_node(repo: &LidRepo) -> BTreeMap<&str, Vec<&str>> {
    let mut below: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (id, segment) in &repo.index.arrows {
        if !segment.children.is_empty() {
            let children = segment.children.iter().map(AsRef::as_ref);
            below.entry(id.as_ref()).or_default().extend(children);
        }
        if let Some(parent) = &segment.parent {
            below.entry(parent.as_ref()).or_default().push(id.as_ref());
        }
    }
    below
}

/// `node` and every node below it. The links may form a cycle.
pub(super) fn node_and_below<'a>(
    children: &BTreeMap<&'a str, Vec<&'a str>>,
    node: &'a str,
) -> BTreeSet<&'a str> {
    let mut nodes = vec![node];
    let mut seen = BTreeSet::new();
    while let Some(node) = nodes.pop() {
        if seen.insert(node) {
            nodes.extend(children.get(node).into_iter().flatten());
        }
    }
    seen
}

fn definitions(repo: &LidRepo, id: &SpecId) -> Vec<Location> {
    let lines = repo
        .specs
        .iter()
        .flat_map(|file| file.specs.iter().map(move |line| (file, line)));
    lines
        .filter(|(_, line)| &line.id == id)
        .map(|(file, line)| Location {
            path: file.path.clone(),
            line: Some(line.line),
        })
        .collect()
}

/// `A-001, A-002, A-003 and 4 more`: a range may miss hundreds.
fn id_list(ids: &[&SpecId]) -> String {
    let shown: Vec<&str> = ids.iter().take(3).map(|id| id.as_str()).collect();
    let shown = shown.join(", ");
    match ids.len().saturating_sub(3) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

/// Whether `source` names the test, or for a qualified name like
/// `module::test` its last part, which is all the file spells out.
fn contains_test(source: &str, test: &str) -> bool {
    source.contains(test)
        || test
            .rsplit_once("::")
            .is_some_and(|(_, name)| !name.is_empty() && source.contains(name))
}

/// The IDs `spec_ref` names that `defined` lacks. `A-10-12` may be one ID or
/// a range; it is the ID when that one is defined.
fn undefined<'r>(spec_ref: &'r SpecRef, defined: &BTreeSet<&SpecId>) -> Vec<&'r SpecId> {
    if spec_ref
        .literal
        .as_ref()
        .is_some_and(|id| defined.contains(id))
    {
        return Vec::new();
    }
    spec_ref
        .ids
        .iter()
        .filter(|id| !defined.contains(id))
        .collect()
}

/// Whether `doc` has the heading an entry names, possibly with a
/// parenthetical after it that the entry leaves out.
fn has_heading(doc: &LldDoc, heading: &str) -> bool {
    doc.headings.iter().any(|h| {
        h.strip_prefix(heading)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(" ("))
    })
}

/// Only files discovery would accept are read, so that an entry cannot make
/// the check probe a path outside the project or a hidden file.
fn read_test_file(root: &Path, path: &str) -> Result<String, Unread> {
    let file = root.join(path);
    if !inside_root(root, &file) || !file.is_file() {
        return Err(Unread::NotInProject);
    }
    // A binary file contains no test name.
    crate::parse::source::read_source(&file)
        .map(Option::unwrap_or_default)
        .map_err(|e| Unread::Failed(e.to_string()))
}

pub(super) fn node_name(repo: &LidRepo, doc: &LldDoc) -> String {
    if repo.root_hld.as_ref().is_some_and(|h| h.path == doc.path) {
        return "hld".to_owned();
    }
    let stem = doc.path.file_stem().unwrap_or_default().to_string_lossy();
    stem.strip_suffix("-design").unwrap_or(&stem).to_owned()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::fs;

    use super::*;

    const INDEX: &str = "schema_version: 2
arrows:
  app:
    status: MAPPED
    detail: ../intent/app/app-design.md
    children: [auth, billing]
  auth:
    status: MAPPED
    parent: app
    detail: auth/overview.md
  billing:
    status: MAPPED
    parent: app
    detail: billing/overview.md
  bare:
    status: MAPPED
    detail: bare/overview.md
";

    /// A project whose `billing` design doc has the bullets `entries` under
    /// `## Relies on`, with more `files`.
    fn project(entries: &str, files: &[(&str, &str)]) -> (tempfile::TempDir, LidRepo) {
        let dir = tempfile::tempdir().unwrap();
        let design = format!("# billing\n\n## Relies on\n\n{entries}\n");
        let base = [
            ("docs/arrows/index.yaml", INDEX),
            ("docs/intent/billing/billing-design.md", design.as_str()),
            (
                "docs/intent/auth/auth-design.md",
                "# auth\n\n## Sessions, and `ttl`\n\n### Tokens (signed)\n",
            ),
            (
                "docs/intent/auth/auth-specs.md",
                "# auth specs\n\n- [x] **AUTH-001**: The system shall a.\n- [x] **AUTH-002**: The system shall b.\n- [x] **AUTH-10-12**: The system shall c.\n",
            ),
            (
                "docs/intent/billing/billing-specs.md",
                "# billing specs\n\n- [x] **BILL-001**: The system shall d.\n",
            ),
            ("docs/intent/app/app-design.md", "# app\n\n## Overview\n"),
            ("tests/test_auth.py", "def test_ttl():\n    pass\n"),
        ];
        for (path, text) in base.iter().chain(files) {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let repo = LidRepo::discover(dir.path()).unwrap();
        (dir, repo)
    }

    fn messages(entries: &str) -> Vec<String> {
        let (_dir, repo) = project(entries, &[]);
        RelianceCheck
            .run(&repo)
            .into_iter()
            .map(|f| f.message)
            .collect()
    }

    // @spec CORE-040
    #[test]
    fn pointers_that_resolve_give_nothing() {
        for entry in [
            "- a (`auth` § Sessions, and ttl, § `Tokens`; AUTH-001, -002). Unpinned.",
            "- a (`auth` § Tokens (signed), *Italic part*; AUTH-001–002). Unpinned.",
            "- a (`auth`, some prose, AUTH-001). Pinned by `test_ttl` in `tests/test_auth.py`.",
            "- a (`auth`; AUTH-10-12). Unpinned.",
            "- None.",
            "- a plan (Some vendor: its docs). Unpinned: no test double.",
        ] {
            assert_eq!(messages(entry), [""; 0], "{entry}");
        }
    }

    // @spec CORE-040
    #[test]
    fn a_moved_heading_and_a_renumbered_spec_are_each_reported() {
        let (_dir, repo) = project(
            "Intro.\n\n- a (`auth` § Session store; AUTH-001, AUTH-009, BILL-001). Unpinned.",
            &[],
        );
        let got = RelianceCheck.run(&repo);
        let messages: Vec<&str> = got.iter().map(|f| f.message.as_str()).collect();
        assert_eq!(
            messages,
            [
                "billing: reliance entry on `auth` names heading \"Session store\", which docs/intent/auth/auth-design.md does not have",
                "billing: reliance entry on `auth` names AUTH-009, which is not defined in `auth`'s spec files",
                "billing: reliance entry on `auth` names BILL-001, which is not defined in `auth`'s spec files",
            ]
        );
        for f in &got {
            assert_eq!(f.severity, Severity::Warning);
            let at = f.location.as_ref().unwrap();
            assert!(at.path.ends_with("billing-design.md"));
            assert_eq!(at.line, Some(7));
        }
        assert_eq!(got[0].spec, None);
        assert_eq!(got[1].spec.as_ref().unwrap().as_str(), "AUTH-009");
        assert_eq!(got[1].related, []);
        // The decision moved: the finding points at where the spec is now.
        assert_eq!(got[2].related.len(), 1);
        assert!(got[2].related[0].path.ends_with("billing-specs.md"));
        assert_eq!(got[2].related[0].line, Some(3));
    }

    // @spec CORE-040
    #[test]
    fn an_owner_must_be_a_node_with_a_design_doc() {
        assert_eq!(
            messages("- a (`authn` § Sessions; AUTH-001). Unpinned."),
            ["billing: reliance entry names `authn`, which is not a node in index.yaml"]
        );
        assert_eq!(
            messages("- a (`bare` § Sessions). Unpinned."),
            [
                "billing: reliance entry on `bare` names heading \"Sessions\", but `bare` has no design doc"
            ]
        );
    }

    // @spec CORE-041
    #[test]
    fn a_grouping_node_owns_the_specs_of_the_nodes_below_it() {
        assert_eq!(
            messages("- a (`app` § Overview; AUTH-001, BILL-001). Unpinned."),
            [""; 0]
        );
        assert_eq!(
            messages("- a (`app` § Overview; AUTH-009). Unpinned.").len(),
            1
        );
    }

    // @spec CORE-042
    #[test]
    fn an_entry_says_whether_it_is_pinned() {
        assert_eq!(
            messages("- a (`auth`; AUTH-001)."),
            ["billing: reliance entry on `auth` is neither pinned nor marked unpinned"]
        );
        assert_eq!(
            messages("- a (Some vendor: its docs)."),
            ["billing: reliance entry is neither pinned nor marked unpinned"]
        );
        // Pinned in words the parser does not read: said, so not reported.
        assert_eq!(
            messages("- a (`auth`; AUTH-001). Pinned by the login tests."),
            [""; 0]
        );
    }

    // @spec CORE-043
    #[test]
    fn a_pinning_test_must_exist() {
        assert_eq!(
            messages(
                "- a (`auth`; AUTH-001). Pinned by `test_ttl` and `test_old` in `tests/test_auth.py`."
            ),
            [
                "billing: reliance entry is pinned by `test_old` in `tests/test_auth.py`, which the file does not contain"
            ]
        );
        assert_eq!(
            messages("- a (`auth`; AUTH-001). Pinned by `t` in `tests/gone.py`."),
            [
                "billing: reliance entry is pinned by `tests/gone.py`, which is not a visible file in the project"
            ]
        );
    }

    // @spec CORE-043
    #[test]
    fn a_pin_outside_the_project_or_hidden_is_not_read() {
        let outside = tempfile::tempdir().unwrap();
        let secret = outside.path().join("secret.py");
        fs::write(&secret, "def test_ttl(): pass\n").unwrap();
        let (_dir, repo) = project(
            &format!(
                "- a (`auth`; AUTH-001). Pinned by `test_ttl` in `{}`.\n- b (`auth`; AUTH-001). Pinned by `KEY` in `.env`.",
                secret.display()
            ),
            &[(".env", "KEY=1\n")],
        );
        let got = RelianceCheck.run(&repo);
        assert_eq!(got.len(), 2, "{got:?}");
        assert!(
            got.iter().all(|f| f
                .message
                .ends_with("which is not a visible file in the project")),
            "{got:?}"
        );
    }

    // @spec CORE-040
    #[test]
    fn the_root_design_is_checked_too() {
        let (_dir, repo) = project(
            "",
            &[(
                "docs/high-level-design.md",
                "# HLD\n\n## Relies on\n\n- a (`auth`; AUTH-009). Unpinned.\n",
            )],
        );
        let got = RelianceCheck.run(&repo);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].message.starts_with("hld: "), "{got:?}");
    }

    // @spec CORE-040
    #[test]
    fn a_schema_1_project_resolves_owners_in_the_flat_layout() {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in [
            (
                "docs/arrows/index.yaml",
                "schema_version: 1\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n  billing:\n    status: MAPPED\n    detail: billing.md\n",
            ),
            ("docs/arrows/auth.md", "# auth\n"),
            ("docs/arrows/billing.md", "# billing\n"),
            ("docs/llds/auth.md", "# auth\n\n## Sessions\n"),
            (
                "docs/llds/billing.md",
                "# billing\n\n## Relies on\n\n- a (`auth` § Sessions; AUTH-001, AUTH-009). Unpinned.\n",
            ),
            (
                "docs/specs/auth.md",
                "# auth\n\n- [x] **AUTH-001**: The system shall a.\n",
            ),
        ] {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let repo = LidRepo::discover(dir.path()).unwrap();
        let got = RelianceCheck.run(&repo);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].message.contains("AUTH-009"), "{got:?}");
    }

    /// The messages for `entry` in a project with this index and spec files.
    fn grouped(index: &str, entry: &str) -> Vec<String> {
        let spec = |id: &str| format!("# s\n\n- [x] **{id}**: The system shall x.\n");
        let design = format!("# g\n\n## Relies on\n\n- {entry}\n");
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in [
            ("docs/arrows/index.yaml", index.to_owned()),
            ("docs/intent/g/g-design.md", design),
            ("docs/intent/mid/mid-specs.md", spec("MID-001")),
            ("docs/intent/leaf/leaf-specs.md", spec("LEAF-001")),
        ] {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let repo = LidRepo::discover(dir.path()).unwrap();
        let findings = RelianceCheck.run(&repo);
        findings.into_iter().map(|f| f.message).collect()
    }

    // @spec CORE-041
    #[test]
    fn nodes_below_are_found_by_either_link_at_any_depth_and_in_cycles() {
        let node =
            |id: &str, link: &str| format!("  {id}:\n    status: MAPPED\n    detail: x.md\n{link}");
        let index = |g: &str, mid: &str, leaf: &str| {
            format!(
                "schema_version: 2\narrows:\n{}{}{}",
                node("g", g),
                node("mid", mid),
                node("leaf", leaf)
            )
        };
        let all = "a (`g`; MID-001, LEAF-001). Unpinned.";
        let by_children = index("    children: [mid]\n", "    children: [leaf]\n", "");
        assert_eq!(grouped(&by_children, all), [""; 0]);
        let by_parent = index("", "    parent: g\n", "    parent: mid\n");
        assert_eq!(grouped(&by_parent, all), [""; 0]);
        let cycle = index("    children: [g, mid]\n", "    children: [g]\n", "");
        assert_eq!(
            grouped(&cycle, all),
            ["g: reliance entry on `g` names LEAF-001, which is not defined in `g`'s spec files"]
        );
    }

    // @spec CORE-040
    #[test]
    fn the_start_of_a_heading_or_a_node_without_specs_does_not_resolve() {
        assert_eq!(
            messages("- a (`auth` § Token; AUTH-001). Unpinned."),
            [
                "billing: reliance entry on `auth` names heading \"Token\", which docs/intent/auth/auth-design.md does not have"
            ]
        );
        assert_eq!(
            messages("- a (`bare`; AUTH-001). Unpinned."),
            [
                "billing: reliance entry on `bare` names AUTH-001, which is not defined in `bare`'s spec files"
            ]
        );
    }

    // @spec CORE-040
    #[test]
    fn a_range_with_missing_ids_is_one_finding() {
        assert_eq!(
            messages("- a (`auth`; AUTH-001-003). Unpinned."),
            [
                "billing: reliance entry on `auth` names AUTH-003, which is not defined in `auth`'s spec files"
            ]
        );
        assert_eq!(
            messages("- a (`auth`; AUTH-001–100). Unpinned."),
            [
                "billing: reliance entry on `auth` names AUTH-003, AUTH-004, AUTH-005 and 95 more, which are not defined in `auth`'s spec files"
            ]
        );
    }

    // @spec CORE-043
    #[test]
    fn a_qualified_test_name_and_every_pin_are_looked_up() {
        assert_eq!(
            messages(
                "- a (`auth`; AUTH-001). Pinned by `tests::test_ttl` in `tests/test_auth.py` and `m::gone` in `tests/test_auth.py`."
            ),
            [
                "billing: reliance entry is pinned by `m::gone` in `tests/test_auth.py`, which the file does not contain"
            ]
        );
    }

    // @spec CORE-043
    #[test]
    fn a_folder_or_a_path_that_climbs_out_is_no_test_file() {
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("t.py"), "test_ttl").unwrap();
        let climbing = format!(
            "../{}/t.py",
            outside.path().file_name().unwrap().to_str().unwrap()
        );
        for path in ["tests", climbing.as_str()] {
            let (dir, repo) = project(
                &format!("- a (`auth`; AUTH-001). Pinned by `test_ttl` in `{path}`."),
                &[],
            );
            assert!(dir.path().join(path).exists(), "{path}");
            let got = RelianceCheck.run(&repo);
            assert_eq!(got.len(), 1, "{path}");
            assert!(
                got[0]
                    .message
                    .ends_with("not a visible file in the project")
            );
        }
    }

    // @spec CORE-043
    #[cfg(unix)]
    #[test]
    fn links_out_of_the_project_or_with_hidden_names_are_refused() {
        let outside = tempfile::tempdir().unwrap();
        let secret = outside.path().join("t.py");
        fs::write(&secret, "test_ttl").unwrap();
        let (dir, repo) = project(
            "- a (`auth`; AUTH-001). Pinned by `test_ttl` in `tests/out.py` and `test_ttl` in `tests/.in.py`.",
            &[],
        );
        std::os::unix::fs::symlink(&secret, dir.path().join("tests/out.py")).unwrap();
        std::os::unix::fs::symlink("test_auth.py", dir.path().join("tests/.in.py")).unwrap();
        let got = RelianceCheck.run(&repo);
        assert_eq!(got.len(), 2, "{got:?}");
        assert!(
            got.iter()
                .all(|f| f.message.ends_with("not a visible file in the project"))
        );
    }

    // @spec CORE-043
    #[test]
    fn a_test_file_that_is_not_utf_8_is_still_searched() {
        let (dir, repo) = project(
            "- a (`auth`; AUTH-001). Pinned by `test_ttl` in `tests/latin.py`.",
            &[],
        );
        fs::write(
            dir.path().join("tests/latin.py"),
            b"# caf\xe9\ndef test_ttl(): pass\n",
        )
        .unwrap();
        assert_eq!(RelianceCheck.run(&repo), []);
    }

    // @spec CORE-040
    #[test]
    fn a_schema_1_owner_has_every_spec_file_its_arrow_doc_lists() {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in [
            (
                "docs/arrows/index.yaml",
                "schema_version: 1\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n",
            ),
            (
                "docs/arrows/auth.md",
                "# auth\n\n## References\n\n### HLD\n- docs/high-level-design.md\n\n### LLD\n- docs/high-level-design.md\n\n### EARS\n- docs/specs/auth-core.md\n- docs/specs/auth-ui.md\n",
            ),
            (
                "docs/high-level-design.md",
                "# HLD\n\n## Relies on\n\n- a (`auth`; CORE-001, UI-001, UI-002). Unpinned.\n",
            ),
            (
                "docs/specs/auth-core.md",
                "- [x] **CORE-001**: The system shall a.\n",
            ),
            (
                "docs/specs/auth-ui.md",
                "- [x] **UI-001**: The system shall b.\n",
            ),
        ] {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let repo = LidRepo::discover(dir.path()).unwrap();
        let got: Vec<String> = RelianceCheck
            .run(&repo)
            .into_iter()
            .map(|f| f.message)
            .collect();
        assert_eq!(
            got,
            [
                "hld: reliance entry on `auth` names UI-002, which is not defined in `auth`'s spec files"
            ]
        );
    }
}
