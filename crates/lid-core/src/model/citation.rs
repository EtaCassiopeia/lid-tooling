//! Citations — references to spec IDs found in source files: `@spec` in a
//! comment, or a `spec_ids` entry in a JSON file.
//!
//! Produced by the scanner in `parse::source`. The coherence checks use
//! these to detect *reverse orphans* (citations in code or tests with no
//! matching spec line) and *uncovered specs* (spec lines no test file
//! cites).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::ids::SpecId;

/// Where on disk a `@spec` citation appears, and the role of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CitationKind {
    /// A regular source file under the project's code tree.
    Code,
    /// A test file — used by the coverage check to credit a citation as
    /// satisfying a spec's eval-assertion requirement, and, like `Code`,
    /// counted as evidence of implementation by the status checks. Chosen by
    /// a path convention (a `tests`, `test` or `evals` directory, or a
    /// test file name) or by an arrow doc listing the path under `### Tests`.
    Test,
    /// Inside a specs directory (`docs/…/specs`) — only seen as the
    /// methodology's LID-on-LID inverted pointer, not as evidence of
    /// implementation.
    Spec,
    /// Anywhere else (docs prose, examples, fixtures).
    Other,
}

impl CitationKind {
    /// Return the canonical lowercase string matching the serde representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::Test => "test",
            Self::Spec => "spec",
            Self::Other => "other",
        }
    }

    /// Whether a citation of this kind is a real reference to the spec.
    ///
    /// The methodology puts `@spec` in code and tests only, so those are
    /// the citations that show a spec was implemented or exercised. Hits in
    /// specs files and other documentation (`Spec`, `Other`) are examples
    /// or cross-references, and checks must not treat them as evidence.
    #[must_use]
    pub const fn is_source_reference(self) -> bool {
        matches!(self, Self::Code | Self::Test)
    }
}

impl std::fmt::Display for CitationKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One cited spec ID in some file: an ID after `@spec`, or a `spec_ids`
/// entry in a JSON file.
///
/// A single line in a source file may produce *multiple* citations when
/// the author writes `@spec A-001, A-002`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SpecCitation {
    pub id: SpecId,
    /// Path on disk, repo-relative when produced by `LidRepo::discover`.
    pub file: PathBuf,
    /// 1-based line number in the source file.
    pub line: usize,
    pub kind: CitationKind,
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn only_code_and_test_are_source_references() {
        assert!(CitationKind::Code.is_source_reference());
        assert!(CitationKind::Test.is_source_reference());
        assert!(!CitationKind::Spec.is_source_reference());
        assert!(!CitationKind::Other.is_source_reference());
    }

    #[test]
    fn citation_round_trips() {
        let cite = SpecCitation {
            id: SpecId::parse("AUTH-001").unwrap(),
            file: PathBuf::from("src/auth/login.ts"),
            line: 12,
            kind: CitationKind::Code,
        };
        let json = serde_json::to_string(&cite).unwrap();
        let back: SpecCitation = serde_json::from_str(&json).unwrap();
        assert_eq!(back, cite);
    }

    #[test]
    fn citation_kind_as_str_matches_serde() {
        for (k, _) in [
            (CitationKind::Code, "\"code\""),
            (CitationKind::Test, "\"test\""),
            (CitationKind::Spec, "\"spec\""),
            (CitationKind::Other, "\"other\""),
        ] {
            let serde_form = serde_json::to_string(&k).unwrap();
            let serde_str = serde_form.trim_matches('"');
            assert_eq!(k.as_str(), serde_str);
            assert_eq!(k.to_string(), serde_str);
        }
    }

    #[test]
    fn citation_kind_serializes_lowercase() {
        for (k, expected) in [
            (CitationKind::Code, "\"code\""),
            (CitationKind::Test, "\"test\""),
            (CitationKind::Spec, "\"spec\""),
            (CitationKind::Other, "\"other\""),
        ] {
            assert_eq!(serde_json::to_string(&k).unwrap(), expected);
        }
    }
}
