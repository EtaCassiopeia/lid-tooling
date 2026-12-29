//! The Intent Navigator's view of a project: segments as graph nodes, their
//! relationships as edges, and per-segment spec summaries.
//!
//! The JSON shape is the contract with the Navigator pages; field names are
//! camelCase and additive changes do not bump [`Graph::version`].

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::LidRepo;
use crate::model::{DecisionScope, LldDoc, SegmentId, SpecFile, SpecStatus, Status};

/// Everything a Navigator page needs to draw the project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Graph {
    /// Protocol version of this payload.
    pub version: u32,
    /// Every status a segment can have, in declaration order.
    pub statuses: Vec<String>,
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    /// Taxonomy clusters: name to member segment IDs.
    pub clusters: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphNode {
    pub id: String,
    pub label: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drift: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sampled: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audited: Option<String>,
    /// Present only when the segment has a spec file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub specs: Option<SpecCountsView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spec_items: Option<Vec<SpecItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spec_file: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lld_file: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spec_prefix: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// Sorted absolute paths; absent when there are none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub decision_docs: Vec<PathBuf>,
    /// Absolute path of the resolved `detail` document; absent when the file
    /// does not exist.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arrow_doc: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SpecCountsView {
    pub implemented: usize,
    pub open: usize,
    pub deferred: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SpecItem {
    pub marker: SpecMarker,
    pub id: String,
    pub text: String,
    /// 1-based line in the spec file.
    pub line: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SpecMarker {
    Done,
    Open,
    Deferred,
}

impl From<SpecStatus> for SpecMarker {
    fn from(s: SpecStatus) -> Self {
        match s {
            SpecStatus::Implemented => Self::Done,
            SpecStatus::Open => Self::Open,
            SpecStatus::Deferred => Self::Deferred,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphEdge {
    pub source: String,
    pub target: String,
    pub kind: EdgeKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EdgeKind {
    Blocks,
    Child,
}

/// Build the Navigator graph from a loaded repo.
///
/// Spec counts and items come from the parsed spec files, so spec-shaped lines
/// inside code fences or HTML comments are not counted, matching `lidc check`.
#[must_use]
pub fn build_graph(repo: &LidRepo) -> Graph {
    let arrows = &repo.index.arrows;
    let nodes = arrows
        .iter()
        .map(|(id, seg)| {
            let spec_file = repo.segment_spec_file(id.as_str());
            let counts = spec_file.map(SpecFile::status_counts);
            let mut decision_docs: Vec<PathBuf> = repo
                .decision_docs
                .iter()
                .filter(|d| matches!(&d.scope, DecisionScope::Node { segment } if segment == id.as_str()))
                .map(|d| d.path.clone())
                .collect();
            decision_docs.sort();

            GraphNode {
                id: id.to_string(),
                label: id.to_string(),
                status: seg.status.as_str().to_owned(),
                next: seg.next.clone(),
                drift: seg.drift.clone(),
                sampled: seg.sampled.map(|d| d.to_string()),
                audited: seg.audited.map(|d| d.to_string()),
                specs: counts.map(|c| SpecCountsView {
                    implemented: c.implemented,
                    open: c.open,
                    deferred: c.deferred,
                }),
                spec_items: spec_file.map(|f| {
                    f.specs
                        .iter()
                        .map(|s| SpecItem {
                            marker: s.status.into(),
                            id: s.id.to_string(),
                            text: s.text.trim().to_owned(),
                            line: s.line,
                        })
                        .collect()
                }),
                spec_file: spec_file.map(|f| repo.root.join(&f.path)),
                lld_file: node_design_doc(repo, id.as_str()).map(|d| repo.root.join(&d.path)),
                spec_prefix: spec_file.and_then(|f| f.prefix.clone()),
                children: seg.children.iter().map(ToString::to_string).collect(),
                parent: seg.parent.as_ref().map(ToString::to_string),
                decision_docs,
                arrow_doc: seg
                    .detail
                    .as_ref()
                    .and_then(|d| arrow_doc_path(&repo.root, d)),
            }
        })
        .collect();

    Graph {
        version: 1,
        statuses: Status::ALL.iter().map(|s| s.as_str().to_owned()).collect(),
        nodes,
        edges: build_edges(repo),
        clusters: repo
            .index
            .taxonomy
            .iter()
            .map(|(name, ids)| (name.clone(), ids.iter().map(ToString::to_string).collect()))
            .collect(),
    }
}

/// The design doc the node of `segment` opens: one named after the segment
/// first, the root high-level design last, else the first by path.
fn node_design_doc<'r>(repo: &'r LidRepo, segment: &str) -> Option<&'r LldDoc> {
    let names = [format!("{segment}.md"), format!("{segment}-design.md")];
    repo.segment_design_docs(segment)
        .into_iter()
        .min_by_key(|d| {
            let is_root = repo.root_hld.as_ref().is_some_and(|r| r.path == d.path);
            let name = d.path.file_name().and_then(|n| n.to_str());
            let is_own = name.is_some_and(|n| names.iter().any(|own| own == n));
            (is_root, !is_own)
        })
}

/// `blocks` edges from both sides of the relation (`a.blocks` and reversed
/// `b.blockedBy`), deduplicated, then parent-to-child edges. Edges to unknown
/// segments are dropped.
fn build_edges(repo: &LidRepo) -> Vec<GraphEdge> {
    let arrows = &repo.index.arrows;
    let mut seen: HashSet<(EdgeKind, String, String)> = HashSet::new();
    let mut edges = Vec::new();
    let mut push = |kind: EdgeKind, source: &SegmentId, target: &SegmentId| {
        if arrows.contains_key(source)
            && arrows.contains_key(target)
            && seen.insert((kind, source.to_string(), target.to_string()))
        {
            edges.push(GraphEdge {
                source: source.to_string(),
                target: target.to_string(),
                kind,
            });
        }
    };

    for (id, seg) in arrows {
        for target in &seg.blocks {
            push(EdgeKind::Blocks, id, target);
        }
        for blocker in &seg.blocked_by {
            push(EdgeKind::Blocks, blocker, id);
        }
    }
    for (id, seg) in arrows {
        for child in &seg.children {
            push(EdgeKind::Child, id, child);
        }
    }
    edges
}

/// Absolute, canonical path of a segment's detail doc, or `None` when it does
/// not exist.
fn arrow_doc_path(root: &Path, detail: &Path) -> Option<PathBuf> {
    let path = root.join("docs").join("arrows").join(detail);
    // A path that cannot be resolved is a missing doc: absence is the answer
    // the Navigator needs, not an error.
    std::fs::canonicalize(path).ok().filter(|p| p.is_file())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::test_support::fixture_repo;

    fn node<'a>(g: &'a Graph, id: &str) -> &'a GraphNode {
        g.nodes.iter().find(|n| n.id == id).unwrap()
    }

    fn rewrite(repo: &LidRepo, rel: &str, f: impl FnOnce(String) -> String) -> LidRepo {
        let path = repo.root.join(rel);
        let raw = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, f(raw)).unwrap();
        LidRepo::discover(&repo.root).unwrap()
    }

    #[test]
    fn nodes_carry_status_and_spec_counts() {
        let (_dir, repo) = fixture_repo();
        let g = build_graph(&repo);

        assert_eq!(g.version, 1);
        assert_eq!(g.nodes.len(), 2);
        let (auth, billing) = (node(&g, "auth"), node(&g, "billing"));
        assert_eq!(auth.status, "MAPPED");
        assert_eq!(billing.status, "PARTIAL");

        assert_eq!(auth.spec_items.as_ref().unwrap().len(), 4);
        let counts = repo.segment_spec_file("auth").unwrap().status_counts();
        let view = auth.specs.unwrap();
        assert_eq!(
            (view.implemented, view.open, view.deferred),
            (counts.implemented, counts.open, counts.deferred)
        );
        assert_eq!(auth.spec_prefix.as_deref(), Some("AUTH"));
        let first = &auth.spec_items.as_ref().unwrap()[0];
        assert_eq!(
            (first.id.as_str(), first.marker, first.line),
            ("AUTH-001", SpecMarker::Done, 6)
        );
        assert!(
            auth.lld_file
                .as_ref()
                .unwrap()
                .ends_with("auth/auth-design.md")
        );
        assert!(
            auth.arrow_doc
                .as_ref()
                .unwrap()
                .ends_with("docs/arrows/auth.md")
        );
    }

    #[test]
    fn spec_line_inside_code_fence_is_not_counted() {
        let (_dir, repo) = fixture_repo();
        let repo = rewrite(&repo, "docs/intent/auth/auth-specs.md", |s| {
            format!("{s}\n```\n- [ ] **AUTH-777**: fenced.\n```\n")
        });
        let g = build_graph(&repo);
        let items = node(&g, "auth").spec_items.as_ref().unwrap();
        assert_eq!(items.len(), 4);
        assert!(items.iter().all(|i| i.id != "AUTH-777"));
    }

    #[test]
    fn blocks_and_reversed_blocked_by_deduplicate_to_one_edge() {
        let (_dir, repo) = fixture_repo();
        let g = build_graph(&repo);
        assert_eq!(
            g.edges,
            vec![GraphEdge {
                source: "auth".into(),
                target: "billing".into(),
                kind: EdgeKind::Blocks
            }]
        );
    }

    #[test]
    fn blocked_by_alone_yields_the_edge() {
        let (_dir, repo) = fixture_repo();
        let repo = rewrite(&repo, "docs/arrows/index.yaml", |s| {
            s.replace("    blocks: [billing]\n", "")
        });
        let g = build_graph(&repo);
        assert_eq!(g.edges.len(), 1);
        assert_eq!(
            (g.edges[0].source.as_str(), g.edges[0].target.as_str()),
            ("auth", "billing")
        );
    }

    #[test]
    fn children_become_child_edges() {
        let (_dir, repo) = fixture_repo();
        let repo = rewrite(&repo, "docs/arrows/index.yaml", |s| {
            s.replace(
                "    blocks: [billing]\n",
                "    blocks: [billing]\n    children: [billing]\n",
            )
        });
        let g = build_graph(&repo);
        assert!(
            g.edges
                .iter()
                .any(|e| e.kind == EdgeKind::Child && e.source == "auth" && e.target == "billing")
        );
    }

    #[test]
    fn statuses_decision_docs_arrow_doc_and_clusters() {
        let (_dir, repo) = fixture_repo();
        let decisions = repo.root.join("docs/intent/auth/decisions");
        std::fs::create_dir_all(&decisions).unwrap();
        std::fs::write(decisions.join("b-second.md"), "# B\n").unwrap();
        std::fs::write(decisions.join("a-first.md"), "# A\n").unwrap();
        std::fs::remove_file(repo.root.join("docs/arrows/billing.md")).unwrap();
        let repo = rewrite(&repo, "docs/arrows/index.yaml", |s| {
            format!("{s}taxonomy:\n  core: [auth, billing]\n")
        });

        let g = build_graph(&repo);

        assert_eq!(g.statuses.len(), 9);
        assert_eq!(g.statuses[0], "UNMAPPED");
        assert_eq!(g.statuses[8], "MERGED");
        let names: Vec<_> = node(&g, "auth")
            .decision_docs
            .iter()
            .map(|p| p.file_name().unwrap().to_str().unwrap().to_owned())
            .collect();
        assert_eq!(names, ["a-first.md", "b-second.md"]);
        assert!(node(&g, "billing").arrow_doc.is_none());
        assert_eq!(
            g.clusters,
            BTreeMap::from([(
                "core".to_owned(),
                vec!["auth".to_owned(), "billing".to_owned()]
            )])
        );
    }

    #[test]
    fn json_uses_the_page_field_names() {
        let (_dir, repo) = fixture_repo();
        let v = serde_json::to_value(build_graph(&repo)).unwrap();

        let keys = |v: &serde_json::Value| -> Vec<String> {
            v.as_object().unwrap().keys().cloned().collect()
        };
        assert_eq!(
            keys(&v),
            ["clusters", "edges", "nodes", "statuses", "version"]
        );

        let auth = &v["nodes"][0];
        assert_eq!(auth["id"], "auth");
        assert_eq!(
            keys(auth),
            [
                "arrowDoc",
                "id",
                "label",
                "lldFile",
                "specFile",
                "specItems",
                "specPrefix",
                "specs",
                "status"
            ]
        );
        assert_eq!(
            auth["specs"],
            serde_json::json!({"implemented": 2, "open": 1, "deferred": 1})
        );
        assert_eq!(
            auth["specItems"][1],
            serde_json::json!({
                "marker": "open",
                "id": "AUTH-002",
                "text": "The system shall lock an account after five failed logins.",
                "line": 7
            })
        );
        assert_eq!(
            v["edges"][0],
            serde_json::json!({"source": "auth", "target": "billing", "kind": "blocks"})
        );
    }

    #[test]
    fn a_schema_2_node_has_the_first_design_doc_with_its_name() {
        let (_dir, repo) = fixture_repo();
        let second = repo.root.join("docs/intent/zone/auth/auth-design.md");
        std::fs::create_dir_all(second.parent().unwrap()).unwrap();
        std::fs::write(&second, "# Design\n").unwrap();
        let repo = LidRepo::discover(&repo.root).unwrap();
        assert_eq!(repo.segment_design_docs("auth").len(), 2);
        assert_eq!(
            node(&build_graph(&repo), "auth").lld_file,
            Some(repo.root.join("docs/intent/auth/auth-design.md"))
        );
    }
}
