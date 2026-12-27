//! Typed model for design documents: node design docs
//! (`docs/intent/**/*-design.md`) and the root high-level design
//! (`docs/high-level-design.md`).
//!
//! The model captures only the structured pieces the coherence checks
//! consult — the Decisions & Alternatives table, the headings, the
//! `## Relies on` entries and any EARS spec lines that belong in a specs
//! file instead — and leaves the rest as opaque prose. The parser in `parse::markdown` populates
//! these types.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::{SpecId, SpecLine};

/// A row in an LLD's `Decisions & Alternatives` table.
///
/// Marked `inferred` when the row text contains an `[inferred]` tag, a
/// brownfield-import convention indicating the entry was reconstructed
/// from existing code rather than authored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionRow {
    pub decision: String,
    pub chosen: String,
    pub alternatives: String,
    pub rationale: String,
    #[serde(default)]
    pub inferred: bool,
}

/// One entry of a design doc's `## Relies on` section (LID 1.5.0): a
/// decision of another node that this one relies on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelianceEntry {
    /// 1-based line of the entry's bullet.
    pub line: usize,
    /// The whole entry, continuation lines joined with spaces.
    pub text: String,
    /// Where the decisions are stated. Empty when the entry names no node,
    /// as one relying on something outside the project does not.
    pub pointers: Vec<ReliancePointer>,
    /// The tests the entry says pin the reliance.
    pub pins: Vec<Pin>,
    /// Whether the entry says it is pinned or unpinned, in any wording.
    pub states_pin: bool,
}

/// `` (`owner` § Heading; ABC-001) ``: the node that owns a decision and
/// where it states it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReliancePointer {
    pub owner: String,
    /// Headings of the owner's design doc, without backticks.
    pub headings: Vec<String>,
    pub spec_refs: Vec<SpecRef>,
}

/// One item of a pointer's spec ID list: an ID or a range of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecRef {
    /// The item read as one ID, when it was also read as a range:
    /// `A-001-003` may be either.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub literal: Option<SpecId>,
    pub ids: Vec<SpecId>,
    /// 1-based line it starts on, which may be a continuation line of the
    /// entry.
    pub line: usize,
    /// As the entry's text has it, without backticks: `-002` for a short form.
    pub written: String,
}

/// `` Pinned by `test` in `path` ``.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pin {
    /// The test file, as written.
    pub path: String,
    pub tests: Vec<String>,
}

/// A parsed LLD document.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LldDoc {
    /// Path on disk, repo-relative when produced by `LidRepo::discover`.
    pub path: PathBuf,
    /// The frontmatter `prefix:`: in LID 1.4 the design doc names the spec
    /// prefix of its segment, which need not match the folder name.
    #[serde(default)]
    pub prefix: Option<String>,
    /// Whether the `## Decisions & Alternatives` section holds a table, even
    /// one with only its header row.
    #[serde(default)]
    pub decisions_table: bool,
    /// Rows in the `Decisions & Alternatives` table, in source order.
    /// Empty when the section is absent.
    #[serde(default)]
    pub decisions: Vec<DecisionRow>,
    /// Spec-shaped requirement lines (`- [x] **ID**: …`) found in the doc,
    /// in source order. Lines inside fenced code blocks and HTML comments
    /// are skipped. Requirements belong in a specs file, so any entry here
    /// is a misplaced definition.
    #[serde(default)]
    pub spec_lines: Vec<SpecLine>,
    /// The text of every heading, in source order, without backticks.
    #[serde(default)]
    pub headings: Vec<String>,
    /// The entries of the `## Relies on` section, in source order.
    #[serde(default)]
    pub relies_on: Vec<RelianceEntry>,
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn decision_row_defaults_inferred_to_false() {
        let json = r#"{
            "decision": "Storage layer",
            "chosen": "PostgreSQL",
            "alternatives": "SQLite, DynamoDB",
            "rationale": "Existing infra"
        }"#;
        let row: DecisionRow = serde_json::from_str(json).unwrap();
        assert!(!row.inferred);
    }

    #[test]
    fn lld_doc_round_trips() {
        let lld = LldDoc {
            path: PathBuf::from("docs/llds/auth.md"),
            prefix: None,
            decisions_table: true,
            decisions: vec![DecisionRow {
                decision: "Session store".to_owned(),
                chosen: "Redis".to_owned(),
                alternatives: "Memcached, DB session table".to_owned(),
                rationale: "Latency and TTL semantics".to_owned(),
                inferred: true,
            }],
            ..LldDoc::default()
        };
        let json = serde_json::to_string(&lld).unwrap();
        let back: LldDoc = serde_json::from_str(&json).unwrap();
        assert_eq!(back, lld);
    }
}
