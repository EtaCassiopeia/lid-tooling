//! Which files the Navigator graph gives the segments of a schema 1 project.
#![allow(clippy::unwrap_used)]

use std::fmt::Write as _;
use std::path::PathBuf;

use lid_core::LidRepo;
use lid_core::navigator::build_graph;

/// The design docs on the nodes of a schema 1 project with the design docs
/// `docs`, whose segments' arrow docs list `lists` under `### LLD`.
fn flat_lld_files(docs: &[&str], lists: &[(&str, &[&str])]) -> Vec<Option<PathBuf>> {
    let dir = tempfile::tempdir().unwrap();
    let write = |rel: &str, text: &str| {
        let path = dir.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    let mut index = "schema_version: 1\narrows:\n".to_owned();
    for (segment, listed) in lists {
        writeln!(
            index,
            "  {segment}:\n    status: MAPPED\n    detail: {segment}.md"
        )
        .unwrap();
        write(
            &format!("docs/arrows/{segment}.md"),
            &format!(
                "# {segment}\n\n## References\n\n### LLD\n{}",
                listed
                    .iter()
                    .fold(String::new(), |all, d| all + "- " + d + "\n")
            ),
        );
    }
    write("docs/arrows/index.yaml", &index);
    for doc in docs {
        write(doc, "# Design\n");
    }
    let repo = LidRepo::discover(dir.path()).unwrap();
    let graph = build_graph(&repo);
    lists
        .iter()
        .map(|(segment, _)| {
            let node = graph.nodes.iter().find(|n| n.id == *segment).unwrap();
            let file = node.lld_file.as_ref()?;
            Some(file.strip_prefix(&repo.root).unwrap().to_owned())
        })
        .collect()
}

const HLD: &str = "docs/high-level-design.md";

// @spec CORE-063
#[test]
fn a_schema_1_node_has_the_design_doc_of_its_segment() {
    for (doc, listed) in [
        ("docs/llds/auth.md", &["docs/llds/auth.md"][..]),
        ("docs/llds/auth.md", &[]),
        ("docs/llds/sessions.md", &["docs/llds/sessions.md"]),
        ("docs/llds/auth-design.md", &[]),
        (HLD, &[HLD]),
    ] {
        assert_eq!(
            flat_lld_files(&[doc], &[("auth", listed)]),
            [Some(PathBuf::from(doc))],
            "listed: {listed:?}"
        );
    }
    assert_eq!(flat_lld_files(&[HLD], &[("auth", &[])]), [None]);
}

// @spec CORE-063
#[test]
fn a_schema_1_node_prefers_the_doc_named_after_its_segment() {
    for (listed, want) in [
        (["docs/llds/auth.md", HLD], "docs/llds/auth.md"),
        (["docs/llds/sessions.md", HLD], "docs/llds/sessions.md"),
        (
            ["docs/llds/auth.md", "docs/llds/api.md"],
            "docs/llds/auth.md",
        ),
        (
            ["docs/llds/auth-design.md", "docs/llds/api.md"],
            "docs/llds/auth-design.md",
        ),
        (
            ["docs/llds/auth-api.md", "docs/llds/api.md"],
            "docs/llds/api.md",
        ),
    ] {
        assert_eq!(
            flat_lld_files(&listed, &[("auth", &listed)]),
            [Some(PathBuf::from(want))],
            "listed: {listed:?}"
        );
    }
}

// @spec CORE-063
#[test]
fn an_unlisted_doc_counts_only_at_the_schema_1_place_of_its_segment() {
    let listed = "docs/llds/sessions.md";
    for (unlisted, want) in [
        ("docs/llds/auth.md", "docs/llds/auth.md"),
        ("docs/llds/auth-design.md", listed),
    ] {
        assert_eq!(
            flat_lld_files(&[listed, unlisted], &[("auth", &[listed])]),
            [Some(PathBuf::from(want))],
            "unlisted: {unlisted}"
        );
    }
}

// @spec CORE-063
#[test]
fn a_schema_1_doc_listed_by_two_segments_is_on_both_nodes() {
    let doc = "docs/llds/shared.md";
    assert_eq!(
        flat_lld_files(&[doc], &[("auth", &[doc]), ("web", &[doc])]),
        [Some(PathBuf::from(doc)), Some(PathBuf::from(doc))]
    );
}
