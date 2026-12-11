//! Parse `docs/arrows/index.yaml` into an [`ArrowIndex`].
//!
//! The schema is fixed by `model::arrow`; this module only adds the
//! `fs::read_to_string` boilerplate and a single conversion point from
//! `serde_yaml_ng` errors into [`LidError`].

use std::fs;
use std::path::Path;

use crate::error::{LidError, Result};
use serde_yaml_ng::Value;

use crate::model::{ArrowIndex, IndexProblem, SegmentId};

/// Load an [`ArrowIndex`] from a YAML file on disk.
///
/// # Errors
/// Returns [`LidError::Io`] when the file cannot be read, or
/// [`LidError::Yaml`] when the contents do not match the schema.
pub fn load_from_path(path: &Path) -> Result<ArrowIndex> {
    let content = fs::read_to_string(path).map_err(|source| LidError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    load_from_str(&content, path)
}

/// Parse an [`ArrowIndex`] from an in-memory YAML string. The `source_path`
/// is only used to make error messages locatable; it doesn't need to exist
/// on disk.
///
/// # Errors
/// Returns [`LidError::Yaml`] when the contents do not match the schema.
pub fn load_from_str(content: &str, source_path: &Path) -> Result<ArrowIndex> {
    let content = super::strip_bom(content);
    let located = |source| LidError::Yaml {
        path: source_path.to_path_buf(),
        source: Box::new(source),
    };
    let mut value: Value = serde_yaml_ng::from_str(content).map_err(located)?;
    let problems = repair(&mut value);
    // The data comes from the text: a parsed `Value` would turn an unquoted
    // `audited_sha: 8527123` into a number, and lose the error's line.
    let mut index: ArrowIndex = serde_yaml_ng::from_str(content).map_err(located)?;
    index.problems = problems;
    index
        .problems
        .extend(crate::settings::resolve(&index.settings).1);
    Ok(index)
}

const STATUSES: [&str; 9] = [
    "UNMAPPED", "MAPPED", "AUDITED", "OK", "PARTIAL", "BROKEN", "STALE", "OBSOLETE", "MERGED",
];

/// Find what the lenient fields of [`ArrowIndex`] repair, so each repair is
/// reported. The rules here and there must agree:
///
/// - `taxonomy.<cluster>: standalone` is a single-segment cluster (upstream
///   LID's index schema) and becomes `[<cluster>]`;
/// - any other taxonomy value that is not a list of names is dropped;
/// - a segment's unknown or missing `status` is read as `UNMAPPED`.
///
/// Taxonomy is organisational only, and one bad status should not hide every
/// other segment's findings.
fn repair(value: &mut Value) -> Vec<IndexProblem> {
    let mut problems = Vec::new();
    let Some(root) = value.as_mapping_mut() else {
        return problems;
    };
    if let Some(Value::Mapping(taxonomy)) = root.get_mut("taxonomy") {
        let mut drop = Vec::new();
        for (cluster, members) in taxonomy.iter_mut() {
            let name = cluster.as_str().unwrap_or_default().to_owned();
            match members {
                Value::String(s) if s == "standalone" && SegmentId::parse(&name).is_ok() => {
                    *members = Value::Sequence(vec![Value::String(name)]);
                }
                Value::Sequence(items)
                    if items
                        .iter()
                        .all(|i| i.as_str().is_some_and(|s| SegmentId::parse(s).is_ok())) => {}
                Value::Null => *members = Value::Sequence(Vec::new()),
                _ => {
                    problems.push(IndexProblem {
                        key: format!("taxonomy.{name}"),
                        message: format!(
                            "taxonomy cluster `{name}` must be a list of segment IDs or `standalone`; it was ignored"
                        ),
                    });
                    drop.push(cluster.clone());
                }
            }
        }
        for k in drop {
            taxonomy.remove(&k);
        }
    }
    if let Some(Value::Mapping(arrows)) = root.get_mut("arrows") {
        for (seg, entry) in arrows.iter_mut() {
            let name = seg.as_str().unwrap_or_default().to_owned();
            let Value::Mapping(fields) = entry else {
                continue;
            };
            let status = fields.get("status").cloned();
            let message = match &status {
                None | Some(Value::Null) => Some(format!(
                    "segment `{name}` has no `status`; it was read as UNMAPPED"
                )),
                Some(Value::String(s)) if STATUSES.contains(&s.as_str()) => None,
                Some(other) => Some(format!(
                    "segment `{name}` has status `{}`, which is not one of {}; it was read as UNMAPPED",
                    serde_yaml_ng::to_string(other).unwrap_or_default().trim(),
                    STATUSES.join(", ")
                )),
            };
            if let Some(message) = message {
                fields.insert(Value::from("status"), Value::from("UNMAPPED"));
                problems.push(IndexProblem {
                    key: format!("arrows.{name}.status"),
                    message,
                });
            }
        }
    }
    problems
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::model::{SegmentId, Status};

    fn parse(content: &str) -> Result<ArrowIndex> {
        load_from_str(content, &PathBuf::from("<inline>"))
    }

    /// Minimal valid YAML — exercises the path where most fields default.
    const MINIMAL: &str = r"
schema_version: 1
arrows: {}
";

    /// Mirrors the upstream LID repository's `docs/arrows/index.yaml`
    /// shape (subset). Asserts the cross-module wiring works end to end.
    const UPSTREAM_SHAPED: &str = r"
schema_version: 1
last_updated: 2026-05-18

taxonomy:
  core:
    - linked-intent-dev
    - arrow-maintenance

arrows:
  linked-intent-dev:
    status: MAPPED
    sampled: 2026-05-05
    audited: null
    audited_sha: null
    blocks: [arrow-maintenance]
    blockedBy: []
    detail: linked-intent-dev.md
    next: null
    drift: null

  arrow-maintenance:
    status: MAPPED
    sampled: 2026-04-25
    blocks: []
    blockedBy: [linked-intent-dev]
    detail: arrow-maintenance.md

unmapped:
  docs:
    llds: []
    specs: []
";

    fn seg(id: &str) -> SegmentId {
        SegmentId::parse(id).unwrap()
    }

    #[test]
    fn parses_minimal_yaml() {
        let idx = parse(MINIMAL).unwrap();
        assert_eq!(idx.schema_version, 1);
        assert!(idx.arrows.is_empty());
        assert!(idx.taxonomy.is_empty());
    }

    #[test]
    fn parses_upstream_shaped_yaml() {
        let idx = parse(UPSTREAM_SHAPED).unwrap();
        assert_eq!(idx.schema_version, 1);
        assert_eq!(idx.arrows.len(), 2);

        let lid_dev = idx.arrows.get(&seg("linked-intent-dev")).unwrap();
        assert_eq!(lid_dev.status, Status::Mapped);
        assert_eq!(lid_dev.blocks, vec![seg("arrow-maintenance")]);
        assert!(lid_dev.blocked_by.is_empty(), "{:?}", lid_dev.blocked_by);
        assert_eq!(lid_dev.detail.to_string_lossy(), "linked-intent-dev.md");
        assert!(lid_dev.audited.is_none());
        assert!(lid_dev.audited_sha.is_none());

        let am = idx.arrows.get(&seg("arrow-maintenance")).unwrap();
        assert_eq!(am.blocked_by, vec![seg("linked-intent-dev")]);

        assert_eq!(
            idx.taxonomy.get("core"),
            Some(&vec![seg("linked-intent-dev"), seg("arrow-maintenance")])
        );
    }

    #[test]
    fn invalid_status_loads_as_unmapped_with_a_problem() {
        let bad = r"
schema_version: 1
arrows:
  auth:
    status: BOGUS
    detail: auth.md
  billing:
    detail: billing.md
";
        let idx = parse(bad).unwrap();
        let auth = &idx.arrows[&SegmentId::parse("auth").unwrap()];
        assert_eq!(auth.status, Status::Unmapped);
        let keys: Vec<&str> = idx.problems.iter().map(|p| p.key.as_str()).collect();
        assert_eq!(keys, ["arrows.auth.status", "arrows.billing.status"]);
        assert!(
            idx.problems[0].message.contains("BOGUS"),
            "{:?}",
            idx.problems
        );
    }

    #[test]
    fn standalone_taxonomy_cluster_is_its_own_segment() {
        let idx = parse(
            "schema_version: 2\ntaxonomy:\n  core: [auth]\n  billing: standalone\n  bad: {x: 1}\n  Worse: standalone\narrows:\n  auth:\n    status: OK\n    detail: auth.md\n",
        )
        .unwrap();
        assert_eq!(
            idx.taxonomy["billing"],
            vec![SegmentId::parse("billing").unwrap()]
        );
        assert_eq!(
            idx.taxonomy["core"],
            vec![SegmentId::parse("auth").unwrap()]
        );
        assert!(!idx.taxonomy.contains_key("bad") && !idx.taxonomy.contains_key("Worse"));
        let keys: Vec<&str> = idx.problems.iter().map(|p| p.key.as_str()).collect();
        assert_eq!(keys, ["taxonomy.bad", "taxonomy.Worse"]);
    }

    #[test]
    fn a_shape_error_after_a_repaired_value_is_the_one_reported() {
        let err = parse(
            "schema_version: 2\narrows:\n  auth:\n    status: BOGUS\n    detail: auth.md\n    blocks: {x: 1}\n",
        )
        .unwrap_err();
        let text = err.to_string();
        assert!(text.contains("expected a sequence"), "{text}");
        assert!(!text.contains("BOGUS"), "{text}");
    }

    #[test]
    fn scalars_that_look_like_numbers_keep_their_text() {
        for sha in ["8527123", "1234e56", "0012345"] {
            let idx = parse(&format!(
                "schema_version: 2\narrows:\n  auth:\n    status: OK\n    detail: auth.md\n    audited_sha: {sha}\n    next: 12\n"
            ))
            .unwrap();
            let auth = &idx.arrows[&SegmentId::parse("auth").unwrap()];
            assert_eq!(auth.audited_sha.as_ref().unwrap().as_str(), sha);
            assert_eq!(auth.next.as_deref(), Some("12"));
            assert!(idx.problems.is_empty(), "{:?}", idx.problems);
        }
    }

    #[test]
    fn the_data_and_the_reported_repairs_agree() {
        let idx = parse(
            "schema_version: 2\ntaxonomy:\n  core: [auth]\n  solo: standalone\n  empty:\n  mixed: [auth, Bad]\n  odd: 3\narrows:\n  auth:\n    status: ok\n    detail: auth.md\n    audited_sha: 8527123\n  solo:\n    status: {x: 1}\n    detail: solo.md\n",
        )
        .unwrap();
        let st = |s: &str| idx.arrows[&SegmentId::parse(s).unwrap()].status;
        assert_eq!(
            (st("auth"), st("solo")),
            (Status::Unmapped, Status::Unmapped)
        );
        let clusters: Vec<&str> = idx.taxonomy.keys().map(String::as_str).collect();
        assert_eq!(clusters, ["core", "empty", "solo"]);
        let keys: Vec<&str> = idx.problems.iter().map(|p| p.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "taxonomy.mixed",
                "taxonomy.odd",
                "arrows.auth.status",
                "arrows.solo.status"
            ]
        );
    }

    #[test]
    fn a_shape_error_keeps_its_line_number() {
        let err = parse("schema_version: 2\narrows:\n  - auth\n").unwrap_err();
        assert!(err.to_string().contains("line 3"), "{err}");
    }

    #[test]
    fn invalid_segment_name_in_blocks_returns_yaml_error() {
        let bad = r"
schema_version: 1
arrows:
  auth:
    status: MAPPED
    blocks: [Capital-Letters]
    detail: auth.md
";
        let err = parse(bad).unwrap_err();
        assert!(matches!(err, LidError::Yaml { .. }), "got {err:?}");
    }

    #[test]
    fn missing_required_field_returns_yaml_error() {
        // No `schema_version`.
        let bad = r"
arrows: {}
";
        let err = parse(bad).unwrap_err();
        assert!(matches!(err, LidError::Yaml { .. }), "got {err:?}");
    }

    #[test]
    fn leading_byte_order_mark_is_ignored() {
        let idx = parse("\u{feff}schema_version: 1\narrows: {}\n").unwrap();
        assert_eq!(idx.schema_version, 1);
        assert!(idx.arrows.is_empty());

        let with_bom = parse(&format!("\u{feff}{}", UPSTREAM_SHAPED.trim_start())).unwrap();
        assert_eq!(with_bom, parse(UPSTREAM_SHAPED).unwrap());
    }

    #[test]
    fn io_error_when_file_missing() {
        let path = PathBuf::from("/definitely/does/not/exist.yaml");
        let err = load_from_path(&path).unwrap_err();
        assert!(matches!(err, LidError::Io { .. }), "got {err:?}");
    }
}
