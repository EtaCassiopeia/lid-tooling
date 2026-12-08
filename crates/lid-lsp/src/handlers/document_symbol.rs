//! `textDocument/documentSymbol`: an outline of spec files and of
//! `docs/arrows/index.yaml`.
//!
//! - A `*-specs.md` buffer: one symbol per spec line, named by ID with the
//!   spec text as detail (the text would crowd breadcrumbs as a name). Spec
//!   lines in fences and HTML comments are skipped, as in discovery.
//! - The index: one symbol per segment, named by ID with its status as
//!   detail, spanning the segment's block.

use super::position::{byte_range_to_lsp_range, byte_to_utf16};
use super::segment::span_range;
use lid_core::parse::index_spans::index_spans;
use lid_core::parse::markdown::spec_line_matches;
use tower_lsp::lsp_types::{DocumentSymbol, Position, Range, SymbolKind};

#[allow(deprecated)] // `deprecated` is a required field of the struct
fn symbol(
    name: String,
    detail: Option<String>,
    kind: SymbolKind,
    range: Range,
    selection: Range,
) -> DocumentSymbol {
    DocumentSymbol {
        name,
        detail,
        kind,
        tags: None,
        deprecated: None,
        range,
        selection_range: selection,
        children: None,
    }
}

/// The whole of line `idx` of `text`.
fn line_range(lines: &[&str], idx: usize) -> Option<Range> {
    let line = lines.get(idx)?;
    let i = u32::try_from(idx).ok()?;
    Some(Range {
        start: Position {
            line: i,
            character: 0,
        },
        end: Position {
            line: i,
            character: byte_to_utf16(line, line.len()),
        },
    })
}

/// One symbol per spec line of the spec-file buffer `text`.
#[must_use]
pub fn symbols_for_spec_buffer(text: &str) -> Vec<DocumentSymbol> {
    let lines: Vec<&str> = text.lines().collect();
    spec_line_matches(text)
        .filter_map(|(idx, m)| {
            let line = lines.get(idx)?;
            let id = byte_range_to_lsp_range(u32::try_from(idx).ok()?, line, &m.id_byte_range);
            Some(symbol(
                m.id.to_string(),
                Some(m.text),
                SymbolKind::CONSTANT,
                line_range(&lines, idx)?,
                id,
            ))
        })
        .collect()
}

/// One symbol per segment of the index buffer `text`.
#[must_use]
pub fn symbols_for_index(text: &str) -> Vec<DocumentSymbol> {
    let lines: Vec<&str> = text.lines().collect();
    index_spans(text)
        .segments
        .into_iter()
        .filter_map(|s| {
            let start = line_range(&lines, s.key.line)?.start;
            let end = line_range(&lines, s.end_line)?.end;
            Some(symbol(
                s.id,
                s.status,
                SymbolKind::MODULE,
                Range { start, end },
                span_range(text, &s.key)?,
            ))
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    fn range(l0: u32, c0: u32, l1: u32, c1: u32) -> Range {
        Range {
            start: Position {
                line: l0,
                character: c0,
            },
            end: Position {
                line: l1,
                character: c1,
            },
        }
    }

    #[test]
    fn spec_outline_lists_each_spec_by_id() {
        let text = "# auth\n\n- [x] **AUTH-001**: Hash — passwords.\n- [ ] **AUTH-002**: Lock.\n\n```\n- [x] **AUTH-009**: example\n```\n- [D] **AUTH-003**: Keys.\n- [x] **AUTH-004**: Expire.\n";
        let syms = symbols_for_spec_buffer(text);
        let names: Vec<&str> = syms.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["AUTH-001", "AUTH-002", "AUTH-003", "AUTH-004"]);
        assert_eq!(syms[0].detail.as_deref(), Some("Hash — passwords."));
        assert_eq!(syms[0].kind, SymbolKind::CONSTANT);
        assert_eq!(syms[0].selection_range, range(2, 8, 2, 16));
        // "- [x] **AUTH-001**: Hash — passwords." is 37 UTF-16 units.
        assert_eq!(syms[0].range, range(2, 0, 2, 37));
    }

    #[test]
    fn index_outline_lists_each_segment_over_its_block() {
        let text = "schema_version: 2\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n\n  billing:\n    status: PARTIAL\n    detail: billing.md\n";
        let syms = symbols_for_index(text);
        let got: Vec<(&str, Option<&str>, Range, Range)> = syms
            .iter()
            .map(|s| {
                (
                    s.name.as_str(),
                    s.detail.as_deref(),
                    s.range,
                    s.selection_range,
                )
            })
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    "auth",
                    Some("MAPPED"),
                    range(2, 0, 4, 19),
                    range(2, 2, 2, 6)
                ),
                (
                    "billing",
                    Some("PARTIAL"),
                    range(6, 0, 8, 22),
                    range(6, 2, 6, 9)
                ),
            ]
        );
        assert!(syms.iter().all(|s| s.kind == SymbolKind::MODULE));
    }
}
