//! Conversion between LSP positions and byte offsets.
//!
//! LSP columns (`Position.character`) count UTF-16 code units, the
//! protocol default; the server never negotiates another encoding.
//! `lid-core` reports byte ranges into the line. Every handler converts
//! at this boundary, so a line with non-ASCII text before a token still
//! gets the right columns, and a cursor never slices inside a character.

use std::ops::Range as ByteRange;
use std::path::Path;

use lid_core::parse::source::{TextCitation, find_citations_in_text};
use tower_lsp::lsp_types::{Position, Range};

/// Byte offset in `line` for the UTF-16 column `col`.
///
/// A column inside a character (the middle of a surrogate pair) snaps
/// down to that character's start. A column at or past the end of the
/// line clamps to `line.len()`. The result is always a char boundary.
#[must_use]
pub fn utf16_to_byte(line: &str, col: u32) -> usize {
    let col = usize::try_from(col).unwrap_or(usize::MAX);
    let mut units = 0;
    for (byte, ch) in line.char_indices() {
        units += ch.len_utf16();
        if units > col {
            return byte;
        }
    }
    line.len()
}

/// UTF-16 column in `line` for the byte offset `byte`.
///
/// An offset inside a character snaps down to that character's start;
/// an offset past the end clamps to the end of the line.
#[must_use]
pub fn byte_to_utf16(line: &str, byte: usize) -> u32 {
    let mut end = byte.min(line.len());
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    u32::try_from(line[..end].encode_utf16().count()).unwrap_or(u32::MAX)
}

/// LSP range on line `line_idx` covering `bytes` of `line`.
#[must_use]
pub fn byte_range_to_lsp_range(line_idx: u32, line: &str, bytes: &ByteRange<usize>) -> Range {
    Range {
        start: Position {
            line: line_idx,
            character: byte_to_utf16(line, bytes.start),
        },
        end: Position {
            line: line_idx,
            character: byte_to_utf16(line, bytes.end),
        },
    }
}

/// The line under `position` in `text` and the cursor's byte offset in
/// it. `None` when the line is past the end of the text.
#[must_use]
pub fn line_and_cursor(text: &str, position: Position) -> Option<(&str, usize)> {
    let line = text.lines().nth(usize::try_from(position.line).ok()?)?;
    Some((line, utf16_to_byte(line, position.character)))
}

/// The citation under `position` in `text`, the content of the file at
/// `path`, and the line it is on. The cursor may sit at either end of the
/// ID. Citations are found with `find_citations_in_text`, so a `spec_ids`
/// entry in a JSON file counts and `@spec` text there does not.
#[must_use]
pub fn citation_at<'a>(
    path: &Path,
    text: &'a str,
    position: Position,
) -> Option<(&'a str, TextCitation)> {
    let (line, cursor) = line_and_cursor(text, position)?;
    let idx = usize::try_from(position.line).ok()?;
    find_citations_in_text(path, text)
        .into_iter()
        .find(|c| c.line == idx && c.byte_range.start <= cursor && cursor <= c.byte_range.end)
        .map(|c| (line, c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_columns_equal_bytes() {
        assert_eq!(utf16_to_byte("abc", 2), 2);
        assert_eq!(byte_to_utf16("abc", 2), 2);
    }

    #[test]
    fn multibyte_characters_count_by_utf16_units() {
        // é = 2 bytes / 1 unit, — = 3 bytes / 1 unit, 😀 = 4 bytes / 2 units.
        let line = "é—😀x";
        assert_eq!(utf16_to_byte(line, 4), 9);
        assert_eq!(byte_to_utf16(line, 9), 4);
        assert_eq!(utf16_to_byte(line, 1), 2);
        assert_eq!(utf16_to_byte(line, 2), 5);
        assert_eq!(byte_to_utf16(line, 5), 2);
    }

    #[test]
    fn column_inside_a_surrogate_pair_snaps_to_the_character_start() {
        assert_eq!(utf16_to_byte("😀x", 1), 0);
    }

    #[test]
    fn byte_inside_a_character_snaps_to_its_start() {
        assert_eq!(byte_to_utf16("é", 1), 0);
        assert_eq!(byte_to_utf16("a—b", 2), 1);
    }

    #[test]
    fn out_of_range_values_clamp_to_the_line_end() {
        assert_eq!(utf16_to_byte("ab", 99), 2);
        assert_eq!(byte_to_utf16("ab", 99), 2);
        assert_eq!(utf16_to_byte("é", u32::MAX), 2);
    }

    #[test]
    fn empty_line_is_zero_both_ways() {
        assert_eq!(utf16_to_byte("", 3), 0);
        assert_eq!(byte_to_utf16("", 3), 0);
    }

    #[test]
    fn range_conversion_uses_utf16_columns() {
        let r = byte_range_to_lsp_range(3, "// é — @spec A-1", &(16..19));
        assert_eq!(
            r.start,
            Position {
                line: 3,
                character: 13
            }
        );
        assert_eq!(
            r.end,
            Position {
                line: 3,
                character: 16
            }
        );
    }

    #[test]
    fn line_and_cursor_converts_the_column() {
        let text = "first\n// é @spec A-1\n";
        assert_eq!(
            line_and_cursor(
                text,
                Position {
                    line: 1,
                    character: 11
                }
            ),
            Some(("// é @spec A-1", 12))
        );
        assert_eq!(
            line_and_cursor(
                text,
                Position {
                    line: 5,
                    character: 0
                }
            ),
            None
        );
    }
}
