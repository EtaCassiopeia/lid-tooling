//! Parsers for LID artifact formats.
//!
//! Each submodule is a thin layer over a third-party parser plus light
//! validation; the typed output lives in `crate::model`. Parsers never
//! consult the filesystem beyond the single file they are given — file
//! discovery is the responsibility of `crate::repo`.

pub mod index_spans;
pub mod markdown;
pub mod reliance;
pub mod source;
pub mod yaml;

/// Drop a UTF-8 byte-order mark at the very start of `s`.
///
/// Editors on Windows often save files with a BOM. It is an encoding
/// signature, not content, but YAML reads it as an extra document and the
/// line-level Markdown scanners see it glued to line 1. Only a leading BOM
/// is removed: a U+FEFF anywhere else is a zero-width no-break space that
/// belongs to the text. Line numbers are unaffected.
pub(crate) fn strip_bom(s: &str) -> &str {
    s.strip_prefix('\u{feff}').unwrap_or(s)
}

#[cfg(test)]
mod tests {
    use super::strip_bom;

    #[test]
    fn strips_only_one_leading_bom() {
        assert_eq!(strip_bom(""), "");
        assert_eq!(strip_bom("\u{feff}"), "");
        assert_eq!(strip_bom("\u{feff}x"), "x");
        assert_eq!(strip_bom("\u{feff}\u{feff}x"), "\u{feff}x");
        assert_eq!(strip_bom("x\u{feff}"), "x\u{feff}");
    }
}
