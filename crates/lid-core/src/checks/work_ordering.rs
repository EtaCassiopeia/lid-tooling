//! Work-ordering check.
//!
//! From LID 1.5.0 on, `blocks` and `blockedBy` in `index.yaml` are derived
//! from the `## Relies on` entries of the design docs: a segment is blocked
//! by the segments it relies on. This check compares the two. It writes
//! nothing, because deriving the lists needs judgement: which edge of a cycle
//! to leave out, and whether an edge without an entry lacks the entry. The
//! audit records those decisions in `drift`, so an edge named there is
//! accepted.
//!
//! A project without entries keeps the lists by hand and gets no findings.

use std::collections::{BTreeMap, BTreeSet};

use crate::LidRepo;
use crate::model::{LldDoc, RelianceEntry, ReliancePointer, SpecId};

use super::reliance::{children_by_node, entry_location, node_and_below, node_name};
use super::{Category, Check, CheckId, Finding, Location, Severity};

pub struct WorkOrderingCheck;

impl Check for WorkOrderingCheck {
    fn id(&self) -> CheckId {
        CheckId::WorkOrdering
    }

    fn run(&self, repo: &LidRepo) -> Vec<Finding> {
        if !repo.declares_reliance() {
            return Vec::new();
        }
        let run = Run {
            repo,
            children: children_by_node(repo),
        };
        let mut blocked_by: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        let mut listed_in_blocks: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for (id, segment) in &repo.index.arrows {
            // `schema` reports an unknown segment, and `dag` one that blocks
            // itself.
            let edge = |other: &&str| *other != id.as_str() && repo.has_segment(other);
            let others = segment.blocked_by.iter().map(AsRef::as_ref).filter(edge);
            blocked_by.entry(id.as_str()).or_default().extend(others);
            for other in segment.blocks.iter().map(AsRef::as_ref).filter(edge) {
                listed_in_blocks
                    .entry(other)
                    .or_default()
                    .insert(id.as_str());
            }
        }
        let mut findings = Vec::new();
        if let Some(hld) = &repo.root_hld {
            run.uncited(&[hld], |_| false, &mut findings);
        }
        for segment in repo.index.arrows.keys().map(AsRef::as_ref) {
            let none = BTreeSet::new();
            run.segment(
                segment,
                blocked_by.get(segment).unwrap_or(&none),
                listed_in_blocks.get(segment).unwrap_or(&none),
                &mut findings,
            );
        }
        findings
    }
}

struct Run<'a> {
    repo: &'a LidRepo,
    children: BTreeMap<&'a str, Vec<&'a str>>,
}

/// The segments that entries point to, each with the first entry that does.
type Implied<'a> = BTreeMap<&'a str, (&'a LldDoc, &'a RelianceEntry)>;

impl<'a> Run<'a> {
    /// Compares the edges into `segment`: those in its `blockedBy`, and the
    /// segments that list it in their `blocks`.
    fn segment(
        &self,
        segment: &'a str,
        blocked_by: &BTreeSet<&'a str>,
        listed_in_blocks: &BTreeSet<&'a str>,
        findings: &mut Vec<Finding>,
    ) {
        let repo = self.repo;
        let ancestors: Vec<&str> = (self.children.keys().copied())
            .filter(|node| {
                *node != segment && node_and_below(&self.children, node).contains(segment)
            })
            .collect();
        let related = |other: &str| other == segment || ancestors.contains(&other);

        let docs = repo.segment_design_docs(segment);
        self.uncited(
            &docs,
            |owner| related(owner) || self.drift_names(segment, owner),
            findings,
        );

        let declared = self.implied(&docs);
        // Whether a rule stated above the segment binds it takes a reader, so
        // those entries allow an edge without requiring it.
        let above: Vec<&LldDoc> = ancestors
            .iter()
            .flat_map(|node| repo.segment_design_docs(node))
            .chain(&repo.root_hld)
            .collect();
        let allowed = self.implied(&above);

        for other in blocked_by.union(listed_in_blocks).copied() {
            let by_drift = self.drift_names(segment, other) || self.drift_names(other, segment);
            let explained = by_drift || declared.contains_key(other) || allowed.contains_key(other);
            let or_remove = |list: &str, from: &str, item: &str| {
                if by_drift {
                    format!(
                        ", or remove `{item}` from the `{list}` of `{from}` if `drift` says the edge is left out"
                    )
                } else {
                    String::new()
                }
            };
            let named = |docs| pointers(docs).any(|(_, _, p)| p.owner == other);
            let (message, fix) = if !explained
                && self.is_group(other)
                && (named(&docs) || named(&above))
            {
                (
                    format!(
                        "index.yaml has an edge from `{other}` to `{segment}`, but `{other}` has children, so the entry stands for the segments below it that define the specs it cites"
                    ),
                    format!(
                        "remove `{other}` from the `blockedBy` of `{segment}` and `{segment}` from the `blocks` of `{other}`, and list the segments that define those specs instead"
                    ),
                )
            } else if !explained {
                (
                    if blocked_by.contains(other) {
                        format!(
                            "`{segment}` is `blockedBy` `{other}` in index.yaml, but its design doc has no `## Relies on` entry for it"
                        )
                    } else {
                        format!(
                            "`{other}` `blocks` `{segment}` in index.yaml, but the design doc of `{segment}` has no `## Relies on` entry for it"
                        )
                    },
                    format!(
                        "add the entry for what `{segment}` relies on, remove the edge wherever it is listed, or say in `drift` why `{other}` stays"
                    ),
                )
            } else if !listed_in_blocks.contains(other) {
                (
                    format!(
                        "`{segment}` is `blockedBy` `{other}`, but `{other}` does not list `{segment}` in `blocks`"
                    ),
                    format!(
                        "add `{segment}` to the `blocks` of `{other}`{}",
                        or_remove("blockedBy", segment, other)
                    ),
                )
            } else if !blocked_by.contains(other) {
                (
                    format!(
                        "`{other}` `blocks` `{segment}`, but `{segment}` does not list `{other}` in `blockedBy`"
                    ),
                    format!(
                        "add `{other}` to the `blockedBy` of `{segment}`{}",
                        or_remove("blocks", other, segment)
                    ),
                )
            } else {
                continue;
            };
            findings.push(finding(repo, message, fix));
        }

        // Upstream leaves the lists of a grouping node empty.
        if !self.is_group(segment) {
            let listed =
                |other: &'a str| blocked_by.contains(other) || listed_in_blocks.contains(other);
            self.missing(segment, declared, |o| related(o) || listed(o), findings);
        }
    }

    /// Reports each `declared` edge that is not `settled` and that `drift`
    /// does not say is left out.
    fn missing(
        &self,
        segment: &str,
        declared: Implied<'a>,
        settled: impl Fn(&'a str) -> bool,
        findings: &mut Vec<Finding>,
    ) {
        for (other, (doc, entry)) in declared {
            if settled(other) || self.drift_names(segment, other) {
                continue;
            }
            findings.push(Finding {
                location: Some(entry_location(doc, entry)),
                ..finding(
                    self.repo,
                    format!("`{segment}` relies on `{other}`, but is not `blockedBy` it in index.yaml"),
                    format!("add `{other}` to the `blockedBy` of `{segment}` and `{segment}` to the `blocks` of `{other}`, or say in the `drift` of `{segment}` why `{other}` is left out"),
                )
            });
        }
    }

    /// Reports each entry of `docs` on a node with children that cites no spec
    /// defined below it, unless its owner is `accepted`.
    fn uncited(
        &self,
        docs: &[&'a LldDoc],
        accepted: impl Fn(&str) -> bool,
        findings: &mut Vec<Finding>,
    ) {
        for (doc, entry, pointer) in pointers(docs) {
            let owner = pointer.owner.as_str();
            if self.is_group(owner) && !accepted(owner) && self.implied_by(pointer).is_empty() {
                findings.push(Finding {
                    location: Some(entry_location(doc, entry)),
                    ..finding(
                        self.repo,
                        format!("{}: reliance entry on `{owner}`, which has children, cites no spec that they define, so it implies no `blockedBy` edge", node_name(self.repo, doc)),
                        format!("cite the specs below `{owner}` that carry the decision out, or name `{owner}` in the `drift` of the relying segment when there are none"),
                    )
                });
            }
        }
    }

    fn is_group(&self, node: &str) -> bool {
        self.children.contains_key(node)
    }

    fn implied(&self, docs: &[&'a LldDoc]) -> Implied<'a> {
        let mut implied = Implied::new();
        for (doc, entry, pointer) in pointers(docs) {
            for segment in self.implied_by(pointer) {
                implied.entry(segment).or_insert((doc, entry));
            }
        }
        implied
    }

    /// The segments `pointer` stands for: its owner, or for an owner with
    /// children the segments below it that define a spec it cites.
    fn implied_by(&self, pointer: &'a ReliancePointer) -> Vec<&'a str> {
        let owner = pointer.owner.as_str();
        if !self.repo.has_segment(owner) {
            return Vec::new();
        }
        if !self.is_group(owner) {
            return vec![owner];
        }
        let cited: BTreeSet<&SpecId> = pointer
            .spec_refs
            .iter()
            .flat_map(|r| match self.repo.defined_literal(r) {
                Some(id) => std::slice::from_ref(id),
                None => &r.ids,
            })
            .collect();
        node_and_below(&self.children, owner)
            .into_iter()
            .filter(|node| *node != owner)
            .filter(|node| {
                let files = self.repo.segment_spec_files(node);
                let mut specs = files.iter().flat_map(|f| &f.specs);
                specs.any(|spec| cited.contains(&spec.id))
            })
            .collect()
    }

    /// Whether the `drift` of `segment` names `other`, as a whole word:
    /// `billing-api` does not name `billing`.
    fn drift_names(&self, segment: &str, other: &str) -> bool {
        let segments = &self.repo.index.arrows;
        segments
            .iter()
            .find(|(id, _)| id.as_str() == segment)
            .and_then(|(_, s)| s.drift.as_deref())
            .is_some_and(|drift| {
                drift
                    .split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'))
                    .any(|word| word == other)
            })
    }
}

fn pointers<'a>(
    docs: &[&'a LldDoc],
) -> impl Iterator<Item = (&'a LldDoc, &'a RelianceEntry, &'a ReliancePointer)> {
    docs.iter().flat_map(|doc| {
        let entries = doc.relies_on.iter();
        entries.flat_map(move |entry| entry.pointers.iter().map(move |p| (*doc, entry, p)))
    })
}

/// A finding about an edge, at `index.yaml`.
fn finding(repo: &LidRepo, message: String, fix: String) -> Finding {
    Finding {
        check: CheckId::WorkOrdering,
        severity: Severity::Warning,
        category: Category::Dag,
        message,
        location: Some(Location {
            path: repo.root.join("docs").join("arrows").join("index.yaml"),
            line: None,
        }),
        spec: None,
        remediation: Some(fix),
        related: Vec::new(),
    }
}
