//! Queries over a loaded project, shared by `lidc` and `lid-mcp` so the two
//! answer the same question the same way: which specs match a filter, which
//! files cite a spec, and what a set of changed files touches.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

use crate::LidRepo;
use serde::Serialize;

use crate::model::spec::{SpecFile, SpecLine, SpecStatus};
use crate::model::{LldDoc, SegmentId, SpecCitation, SpecId, SpecRef};
use crate::path;
use crate::repo::lexically_under_root;

/// Why a query was refused. Every variant is bad input, not a broken project.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum QueryError {
    #[error("segment not found: {0}")]
    UnknownSegment(String),
    #[error("spec not defined: {0}")]
    UnknownSpec(String),
    #[error("segment '{0}' has no specs file")]
    NoSpecsFile(String),
    #[error("segment '{0}' has no usable spec prefix")]
    NoPrefix(String),
    #[error(
        "the next ID for {file} would be {id}, which belongs to {owner} (prefix {prefix}); declare a `prefix:` in {file}"
    )]
    NextIdOfOtherFile {
        id: String,
        file: String,
        owner: String,
        prefix: String,
    },
    #[error("`next:` in {file} is `{value}`, not a whole number")]
    InvalidNext { file: String, value: String },
}

/// A filter over every spec line in the project. Every field that is set
/// must match; an empty query matches every spec.
#[derive(Debug, Clone, Default)]
pub struct SpecQuery {
    /// Only the specs in this segment's `<segment>-specs.md`.
    pub segment: Option<String>,
    /// Only IDs whose whole prefix ([`SpecId::prefix`]) is this one, so
    /// `TASK` matches `TASK-001` and not `TASK-TRACKER-001`.
    pub prefix: Option<String>,
    pub status: Option<SpecStatus>,
    /// Only these IDs. Each must be defined somewhere in the project.
    pub ids: Vec<SpecId>,
}

/// One spec line that matched, with the file that defines it.
#[derive(Debug, Clone, Copy)]
pub struct SpecHit<'r> {
    pub file: &'r SpecFile,
    pub spec: &'r SpecLine,
}

/// One place where a `## Relies on` entry names a spec. Serializes to the
/// shape `lidc --json refs` and `lid_find_spec_references` share.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Reliance {
    /// The segments the design doc belongs to. Empty for the root design,
    /// unless a schema-1 arrow doc lists it.
    pub segments: BTreeSet<SegmentId>,
    /// The design doc, as [`LidRepo::display_path`] gives it.
    pub file: String,
    /// 1-based line of the ID itself.
    pub line: usize,
    /// The ID, short form or range as the entry has it.
    pub written: String,
}

/// What a set of changed files touches. Serializes to the shape
/// `lidc --json impact` and `lid_impact` share.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Impact {
    /// One entry per input file that maps to something, in input order.
    pub files: Vec<FileImpact>,
    /// Every spec ID touched, cited or defined.
    pub specs: BTreeSet<SpecId>,
    /// Every segment touched directly.
    pub segments: BTreeSet<SegmentId>,
    /// Segments reached from `segments` that are not themselves in it.
    pub dependents: BTreeSet<SegmentId>,
    /// Input files that map to no spec and no segment, root-relative and
    /// `/`-separated.
    pub unmapped: Vec<PathBuf>,
}

/// What one changed file touches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileImpact {
    /// Root-relative path, `/`-separated.
    pub path: PathBuf,
    pub specs: BTreeSet<SpecId>,
    pub segments: BTreeSet<SegmentId>,
}

/// The absolute `path` as a path below the canonical `root`, when `known`
/// accepts it relative to the root, else `None`. Links above the root are
/// resolved, as the root is; links below it are kept. Reads the file system.
#[must_use]
pub fn path_below_root(root: &Path, path: &Path, known: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let below = |top: &Path| {
        let rel = path.strip_prefix(top).ok()?;
        // Compared first: it needs no system call.
        let found =
            known(rel) && (top == root || top.canonicalize().is_ok_and(|real| real == root));
        found.then(|| root.join(rel))
    };
    // The outermost match: a link inside the project may lead back to the
    // root, and it is part of the name the file is known by.
    path.ancestors().skip(1).filter_map(below).last()
}

/// The relative `path` with `.` and `..` resolved by name; `None` when it
/// climbs out of where it starts.
fn by_name(path: &Path) -> Option<PathBuf> {
    lexically_under_root(Path::new(""), path)
}

fn same_but_for_case(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

impl LidRepo {
    /// `path` as an absolute path under the root: stored paths may be either.
    fn absolute(&self, path: &Path) -> PathBuf {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        }
    }

    /// `path` relative to the root, whichever form it was stored or given in,
    /// with `.` and `..` resolved by name. A relative `path` is
    /// root-relative, never cwd-relative. The file need not exist. Links
    /// below the root keep their name, unless the project knows the file only
    /// by its own place.
    /// An absolute path outside the root, or a relative one that climbs out
    /// of it, is returned unchanged.
    ///
    /// Reads the file system only for an absolute path that does not start
    /// with the stored root or climbs out of it.
    #[must_use]
    pub fn relative(&self, path: &Path) -> PathBuf {
        let rel = if path.is_absolute() {
            path.strip_prefix(&self.root)
                .ok()
                .and_then(by_name)
                .or_else(|| self.resolved_below_root(path))
        } else {
            by_name(path)
        };
        rel.unwrap_or_else(|| path.to_path_buf())
    }

    /// The absolute `path` relative to the root, when it reaches the root by
    /// another spelling than the stored one.
    fn resolved_below_root(&self, path: &Path) -> Option<PathBuf> {
        let below = |p: PathBuf| by_name(p.strip_prefix(&self.root).ok()?);
        let named = path_below_root(&self.root, path, |rel| by_name(rel).is_some()).and_then(below);
        // Through a link to a folder below the root, or in another case.
        let real = path
            .ancestors()
            .find_map(|top| {
                let rest = path.strip_prefix(top).ok()?;
                Some(top.canonicalize().ok()?.join(rest))
            })
            .and_then(below);
        match (named, real) {
            (Some(named), Some(real))
                if !same_but_for_case(&named, &real)
                    && (self.is_read(&named) || !self.is_read(&real)) =>
            {
                Some(named)
            }
            (named, real) => real.or(named),
        }
    }

    /// Whether the root-relative `rel` is a file the project knows: one of
    /// its documents, or a file with a citation. Documents are known by the
    /// links that lead to them; the citation scan follows none.
    fn is_read(&self, rel: &Path) -> bool {
        let cited = |c: &SpecCitation| c.file.strip_prefix(&self.root).unwrap_or(&c.file) == rel;
        self.is_loaded(rel) || self.citations.iter().any(cited)
    }

    /// `path` as every lidc and lid-mcp output gives it: relative to the
    /// root and `/`-separated on every OS. An absolute path outside the
    /// root keeps its own form, with `/` separators.
    #[must_use]
    pub fn display_path(&self, path: &Path) -> String {
        path::slash(&self.relative(path))
    }

    /// Whether `segment` is registered in `index.yaml`.
    #[must_use]
    pub fn has_segment(&self, segment: &str) -> bool {
        self.index.arrows.keys().any(|id| id.as_ref() == segment)
    }

    /// Whether any design doc has a `## Relies on` entry (LID 1.5.0). Then
    /// `blocks` and `blockedBy` in `index.yaml` are derived from the entries.
    #[must_use]
    pub fn declares_reliance(&self) -> bool {
        self.design_docs().any(|d| !d.relies_on.is_empty())
    }

    /// Whether some spec file defines `id`.
    #[must_use]
    pub fn is_defined(&self, id: &SpecId) -> bool {
        self.specs
            .iter()
            .any(|f| f.specs.iter().any(|s| s.id == *id))
    }

    /// Whether the project loaded the file at the absolute `path` as a spec
    /// file. In a schema-1 project the name alone does not tell: it loads the
    /// Markdown files under `docs/specs/` and those an arrow doc lists.
    #[must_use]
    pub fn is_spec_file(&self, path: &Path) -> bool {
        self.specs.iter().any(|f| self.absolute(&f.path) == path)
    }

    /// The path the project loaded the file at the absolute `path` under, or
    /// `None` when it loaded no document by that name. Links above the root
    /// are resolved, as the root is; links below it are kept, because a linked
    /// file is known by the path of its link, not of its target. Reads the
    /// file system.
    #[must_use]
    pub fn loaded_path(&self, path: &Path) -> Option<PathBuf> {
        path_below_root(&self.root, path, |rel| self.is_loaded(rel))
    }

    /// Whether the root-relative `rel` is a document a load reads: the index,
    /// the stamps, or a spec, design, arrow or decision doc.
    fn is_loaded(&self, rel: &Path) -> bool {
        let index = Path::new("docs/arrows/index.yaml");
        [index, Path::new(crate::stamp::STAMPS_PATH)]
            .into_iter()
            .chain(self.specs.iter().map(|f| f.path.as_path()))
            .chain(self.llds.iter().map(|d| d.path.as_path()))
            .chain(self.root_hld.iter().map(|d| d.path.as_path()))
            .chain(self.arrow_docs.iter().map(|d| d.path.as_path()))
            .chain(self.decision_docs.iter().map(|d| d.path.as_path()))
            .any(|loaded| loaded.strip_prefix(&self.root).unwrap_or(loaded) == rel)
    }

    /// The spec lines `query` selects, in file order.
    ///
    /// # Errors
    /// [`QueryError::UnknownSegment`] when the segment is not in the index,
    /// [`QueryError::NoSpecsFile`] when it has no `<segment>-specs.md`, so a
    /// missing file is not mistaken for one with no matching specs, and
    /// [`QueryError::UnknownSpec`] when one of `query.ids` is not defined.
    pub fn specs_matching(&self, query: &SpecQuery) -> Result<Vec<SpecHit<'_>>, QueryError> {
        let files: Vec<&SpecFile> = match query.segment.as_deref() {
            None => self.specs.iter().collect(),
            Some(seg) => {
                if !self.has_segment(seg) {
                    return Err(QueryError::UnknownSegment(seg.to_owned()));
                }
                let file = self
                    .segment_spec_file(seg)
                    .ok_or_else(|| QueryError::NoSpecsFile(seg.to_owned()))?;
                vec![file]
            }
        };
        if let Some(missing) = query.ids.iter().find(|id| !self.is_defined(id)) {
            return Err(QueryError::UnknownSpec(missing.to_string()));
        }
        Ok(files
            .into_iter()
            .flat_map(|file| file.specs.iter().map(move |spec| SpecHit { file, spec }))
            .filter(|h| query.status.is_none_or(|s| h.spec.status == s))
            .filter(|h| {
                query
                    .prefix
                    .as_deref()
                    .is_none_or(|p| h.spec.id.prefix() == Some(p))
            })
            .filter(|h| query.ids.is_empty() || query.ids.contains(&h.spec.id))
            .collect())
    }

    /// Every citation of any of `ids` from any file, in `(file, line)` order.
    #[must_use]
    pub fn references(&self, ids: &[SpecId]) -> Vec<&SpecCitation> {
        self.citations
            .iter()
            .filter(|c| ids.contains(&c.id))
            .collect()
    }

    /// Every place where a `## Relies on` entry names `id`, itself or within
    /// a range, by file, then in source order. These are not citations:
    /// relying on a spec neither implements nor tests it.
    #[must_use]
    pub fn relied_on_by(&self, id: &SpecId) -> Vec<Reliance> {
        let mut out = Vec::new();
        for doc in self.design_docs() {
            let pointers = doc.relies_on.iter().flat_map(|e| &e.pointers);
            for spec_ref in pointers.flat_map(|p| &p.spec_refs) {
                let names_id = match self.defined_literal(spec_ref) {
                    Some(literal) => literal == id,
                    None => spec_ref.ids.contains(id),
                };
                if names_id {
                    out.push(Reliance {
                        segments: self.segments_of_design_doc(doc),
                        file: self.display_path(&doc.path),
                        line: spec_ref.line,
                        written: spec_ref.written.clone(),
                    });
                }
            }
        }
        out.sort_by(|a, b| a.file.cmp(&b.file));
        out
    }

    /// `spec_ref` read as one ID, when it could be a range too and some spec
    /// file defines that ID: `A-10-12` is then not `A-10` to `A-12`.
    #[must_use]
    pub fn defined_literal<'s>(&self, spec_ref: &'s SpecRef) -> Option<&'s SpecId> {
        spec_ref.literal.as_ref().filter(|id| self.is_defined(id))
    }

    /// The next ID for `segment` and the specs file it belongs in, as
    /// `lid_add_spec` would assign it. Reads only.
    ///
    /// # Errors
    /// When the segment is unknown, has no specs file, no usable prefix, or a
    /// `next:` that is not a whole number, or when the ID suggested for a file
    /// with no effective prefix belongs to another file.
    pub fn next_spec_id_for(&self, segment: &str) -> Result<(SpecId, &SpecFile), QueryError> {
        if !self.has_segment(segment) {
            return Err(QueryError::UnknownSegment(segment.to_owned()));
        }
        let file = self
            .segment_spec_file(segment)
            .ok_or_else(|| QueryError::NoSpecsFile(segment.to_owned()))?;
        let text = std::fs::read_to_string(self.root.join(&file.path)).unwrap_or_default();
        if let Err(value) = crate::spec_ids::recorded_next(&text) {
            return Err(QueryError::InvalidNext {
                file: self.display_path(&file.path),
                value,
            });
        }
        let id = self
            .next_spec_id(file)
            .ok_or_else(|| QueryError::NoPrefix(segment.to_owned()))?;
        if let Some(owner) = self.other_owner(&id, file.prefix.as_deref(), &file.path) {
            return Err(QueryError::NextIdOfOtherFile {
                id: id.to_string(),
                file: self.display_path(&file.path),
                owner: self.display_path(&owner.path),
                prefix: self.effective_prefix(owner).unwrap_or_default(),
            });
        }
        Ok((id, file))
    }

    /// The registered segments a specs file or design doc belongs to: in
    /// a schema-1 project every segment whose arrow doc lists it under
    /// `### EARS` or `### LLD`, then by its `<segment>-specs.md` or
    /// `<segment>-design.md` file name.
    fn segments_of_intent_file(&self, path: &Path, suffix: &str) -> BTreeSet<SegmentId> {
        let listing = self.segments_listing(path);
        if !listing.is_empty() {
            return listing;
        }
        let Some(stem) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(suffix))
        else {
            return BTreeSet::new();
        };
        self.index
            .arrows
            .keys()
            .filter(|id| id.as_ref() == stem)
            .cloned()
            .collect()
    }

    fn segments_of_design_doc(&self, doc: &LldDoc) -> BTreeSet<SegmentId> {
        // `high-level-design.md` is not named after a segment `high-level`.
        if self.root_hld.as_ref().is_some_and(|r| r.path == doc.path) {
            return self.segments_listing(&doc.path);
        }
        self.segments_of_intent_file(&doc.path, "-design.md")
    }

    /// In a schema-1 project, every segment whose arrow doc lists `path`
    /// under `### EARS` or `### LLD`, else the segment `path` is named after
    /// as `docs/specs/<seg>.md` or `docs/llds/<seg>.md`.
    fn segments_listing(&self, path: &Path) -> BTreeSet<SegmentId> {
        if self.layout() != crate::repo::Layout::Flat {
            return BTreeSet::new();
        }
        let file = self.absolute(path);
        let listed: BTreeSet<SegmentId> = self
            .index
            .arrows
            .iter()
            .filter_map(|(id, seg)| {
                let doc = self.arrow_doc_of(seg)?;
                doc.references
                    .ears
                    .iter()
                    .chain(&doc.references.lld)
                    .filter_map(|raw| crate::repo::listed_path(&self.root, raw))
                    .any(|listed| listed == file)
                    .then(|| id.clone())
            })
            .collect();
        if !listed.is_empty() {
            return listed;
        }
        let docs = self.root.join("docs");
        self.index
            .arrows
            .keys()
            .filter(|id| {
                let name = format!("{id}.md");
                ["specs", "llds"]
                    .iter()
                    .any(|kind| docs.join(kind).join(&name) == file)
            })
            .cloned()
            .collect()
    }

    /// The segments whose specs file defines `id`.
    fn segments_defining(&self, id: &SpecId) -> BTreeSet<SegmentId> {
        self.specs
            .iter()
            .filter(|f| f.specs.iter().any(|s| s.id == *id))
            .flat_map(|f| self.segments_of_intent_file(&f.path, "-specs.md"))
            .collect()
    }

    /// Map changed files to the specs and segments they touch, then to the
    /// segments that depend on those: the targets of their `blocks` and
    /// `children` edges, and the segments that list them in `blockedBy`.
    /// One hop, or every hop with `transitive`.
    ///
    /// A code or test file touches the specs it cites. A specs file touches
    /// the specs it defines. A specs file, design doc or arrow doc touches its
    /// segment (in a schema-1 project, every segment whose arrow doc lists
    /// it), and a cited spec touches the segments that define it.
    #[must_use]
    pub fn impact(&self, files: &[PathBuf], transitive: bool) -> Impact {
        let mut out = Impact::default();
        for given in files {
            let rel = self.relative(given);
            let abs = self.absolute(&rel);
            let shown = PathBuf::from(path::slash(&rel));
            let mut specs = BTreeSet::new();
            let mut segments = BTreeSet::new();

            for c in &self.citations {
                if c.kind.is_source_reference() && self.absolute(&c.file) == abs {
                    specs.insert(c.id.clone());
                }
            }
            for f in &self.specs {
                if self.absolute(&f.path) == abs {
                    specs.extend(f.specs.iter().map(|s| s.id.clone()));
                    segments.extend(self.segments_of_intent_file(&f.path, "-specs.md"));
                }
            }
            for d in &self.llds {
                if self.absolute(&d.path) == abs {
                    segments.extend(self.segments_of_intent_file(&d.path, "-design.md"));
                }
            }
            for (id, seg) in &self.index.arrows {
                if self.detail_path(seg).is_some_and(|detail| detail == abs) {
                    segments.insert(id.clone());
                }
            }
            for id in &specs {
                segments.extend(self.segments_defining(id));
            }

            if specs.is_empty() && segments.is_empty() {
                out.unmapped.push(shown);
                continue;
            }
            out.specs.extend(specs.iter().cloned());
            out.segments.extend(segments.iter().cloned());
            out.files.push(FileImpact {
                path: shown,
                specs,
                segments,
            });
        }
        out.dependents = self.dependents_of(&out.segments, transitive);
        out
    }

    /// The segments that depend on `from`, excluding `from` itself.
    fn dependents_of(&self, from: &BTreeSet<SegmentId>, transitive: bool) -> BTreeSet<SegmentId> {
        let mut edges: BTreeMap<&SegmentId, BTreeSet<&SegmentId>> = BTreeMap::new();
        for (id, seg) in &self.index.arrows {
            let out = edges.entry(id).or_default();
            out.extend(seg.blocks.iter());
            out.extend(seg.children.iter());
            for upstream in &seg.blocked_by {
                edges.entry(upstream).or_default().insert(id);
            }
        }
        let mut reached = BTreeSet::new();
        let mut queue: VecDeque<(&SegmentId, usize)> = from.iter().map(|s| (s, 0)).collect();
        let mut seen: BTreeSet<&SegmentId> = from.iter().collect();
        while let Some((seg, depth)) = queue.pop_front() {
            if !transitive && depth == 1 {
                continue;
            }
            for next in edges.get(seg).into_iter().flatten() {
                if seen.insert(next) {
                    reached.insert((*next).clone());
                    queue.push_back((next, depth + 1));
                }
            }
        }
        reached
    }
}
