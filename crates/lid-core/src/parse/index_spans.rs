//! Positions of segment keys, `detail:` paths and segment-ID references in
//! a `docs/arrows/index.yaml` buffer, for editor features.
//!
//! [`ArrowIndex`](crate::model::ArrowIndex) keeps no positions, so this is a
//! separate pass over the text: a tolerant line scanner rather than a YAML
//! parser. The file's shape is fixed by the schema, and a scanner keeps
//! working on a half-typed buffer, where a parser stops at the first syntax
//! error. Supported forms:
//!
//! - segment keys under the top-level `arrows:` (bare or quoted);
//! - `status:`, `detail:`, `parent:` and `merged_into:` scalars (bare,
//!   single- or double-quoted, with an optional trailing `# comment`);
//! - `blocks:`, `blockedBy:`, `children:` and `taxonomy:` group lists, in
//!   single-line flow form (`[a, b]`) or block form (`- a` lines);
//! - `null`, `~` and empty values (no reference), CRLF line endings and a
//!   leading BOM.
//!
//! Anything else (anchors, multi-line flow lists) yields no spans, so a
//! feature is missing on that line rather than wrong.

/// A range within one line: 0-based line, byte columns within that line as
/// it appears in the buffer (a leading BOM included).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub line: usize,
    pub start: usize,
    pub end: usize,
}

/// Where a segment ID is mentioned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefField {
    Blocks,
    BlockedBy,
    Children,
    Parent,
    MergedInto,
    /// A member of a `taxonomy:` group.
    Taxonomy,
}

/// One segment under `arrows:`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentSpans {
    pub id: String,
    /// The key, without quotes.
    pub key: Span,
    /// `status:` as written.
    pub status: Option<String>,
    /// `detail:` as written, and the span of the path without quotes.
    pub detail: Option<(String, Span)>,
    /// The last non-blank line of the segment's block.
    pub end_line: usize,
}

/// A mention of a segment ID outside its own key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentRef {
    pub id: String,
    pub field: RefField,
    pub span: Span,
}

/// Everything [`index_spans`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IndexSpans {
    pub segments: Vec<SegmentSpans>,
    pub refs: Vec<SegmentRef>,
}

impl IndexSpans {
    /// The segment ID whose key or reference span contains byte `col` on
    /// `line` (both ends inclusive), and that span.
    #[must_use]
    pub fn id_at(&self, line: usize, col: usize) -> Option<(&str, Span)> {
        let hit = |s: &Span| s.line == line && s.start <= col && col <= s.end;
        self.segments
            .iter()
            .find(|s| hit(&s.key))
            .map(|s| (s.id.as_str(), s.key))
            .or_else(|| {
                self.refs
                    .iter()
                    .find(|r| hit(&r.span))
                    .map(|r| (r.id.as_str(), r.span))
            })
    }

    /// The segment whose key is `id`.
    #[must_use]
    pub fn segment(&self, id: &str) -> Option<&SegmentSpans> {
        self.segments.iter().find(|s| s.id == id)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Arrows,
    Taxonomy,
    Other,
}

/// A block list in progress: `- item` lines at or deeper than `indent`.
#[derive(Clone, Copy)]
struct PendingList {
    field: RefField,
    indent: usize,
}

/// Scan `content` for segment, detail and reference positions. Never fails.
#[must_use]
pub fn index_spans(content: &str) -> IndexSpans {
    let mut scanner = Scanner::default();
    for (line_no, raw) in content.lines().enumerate() {
        scanner.line(line_no, raw);
    }
    scanner.out
}

/// The scanner's state between lines.
#[derive(Default)]
struct Scanner {
    out: IndexSpans,
    section: Option<Section>,
    /// Indent of segment keys under `arrows:`, set by the first one.
    seg_indent: Option<usize>,
    /// Indent of the current segment's fields, set by its first field.
    field_indent: Option<usize>,
    /// Indent of group keys under `taxonomy:`, set by the first one.
    group_indent: Option<usize>,
    /// Index into `out.segments` of the segment being read.
    current: Option<usize>,
    pending: Option<PendingList>,
}

impl Scanner {
    fn line(&mut self, line_no: usize, raw: &str) {
        let bom = if line_no == 0 && raw.starts_with('\u{feff}') {
            '\u{feff}'.len_utf8()
        } else {
            0
        };
        let line = &raw[bom..];
        let indent = line.len() - line.trim_start_matches(' ').len();
        let rest = &line[indent..];
        let at = bom + indent;
        if rest.is_empty() || rest.starts_with('#') {
            return;
        }

        if let Some(p) = self.pending {
            if indent >= p.indent && (rest == "-" || rest.starts_with("- ")) {
                if let Some((id, start, end)) = scalar(&rest[1..], at + 1) {
                    self.push_ref(id, p.field, line_no, start, end);
                }
                self.touch(line_no);
                return;
            }
            self.pending = None;
        }

        if indent == 0 {
            self.current = None;
            self.seg_indent = None;
            self.field_indent = None;
            self.group_indent = None;
            self.section = match key_value(rest, at).map(|kv| kv.key) {
                Some("arrows") => Some(Section::Arrows),
                Some("taxonomy") => Some(Section::Taxonomy),
                _ => Some(Section::Other),
            };
            return;
        }

        match self.section {
            Some(Section::Arrows) => self.arrows_line(line_no, indent, rest, at),
            Some(Section::Taxonomy) => self.taxonomy_line(line_no, indent, rest, at),
            Some(Section::Other) | None => {}
        }
    }

    /// A line under `arrows:`: a segment key or one of its fields.
    fn arrows_line(&mut self, line_no: usize, indent: usize, rest: &str, at: usize) {
        if self.seg_indent.is_none_or(|s| indent == s) {
            self.seg_indent = Some(indent);
            self.field_indent = None;
            self.current = None;
            if let Some(kv) = key_value(rest, at) {
                self.out.segments.push(SegmentSpans {
                    id: kv.key.to_owned(),
                    key: Span {
                        line: line_no,
                        start: kv.key_start,
                        end: kv.key_start + kv.key.len(),
                    },
                    status: None,
                    detail: None,
                    end_line: line_no,
                });
                self.current = Some(self.out.segments.len() - 1);
            }
            return;
        }
        let Some(current) = self.current else {
            return;
        };
        if self.seg_indent.is_some_and(|s| indent < s) {
            return;
        }
        self.touch(line_no);
        if indent != *self.field_indent.get_or_insert(indent) {
            return;
        }
        if let Some(kv) = key_value(rest, at) {
            self.field(current, line_no, indent, &kv);
        }
    }

    /// A field line of segment `current`.
    fn field(&mut self, current: usize, line_no: usize, indent: usize, kv: &KeyValue<'_>) {
        let span = |start, end| Span {
            line: line_no,
            start,
            end,
        };
        match kv.key {
            "status" => {
                if let Some((v, ..)) = scalar(kv.value, kv.value_start) {
                    self.out.segments[current].status = Some(v);
                }
            }
            "detail" => {
                if let Some((v, start, end)) = scalar(kv.value, kv.value_start) {
                    self.out.segments[current].detail = Some((v, span(start, end)));
                }
            }
            "parent" | "merged_into" => {
                let field = if kv.key == "parent" {
                    RefField::Parent
                } else {
                    RefField::MergedInto
                };
                if let Some((id, start, end)) = scalar(kv.value, kv.value_start) {
                    self.push_ref(id, field, line_no, start, end);
                }
            }
            "blocks" | "blockedBy" | "children" => {
                let field = match kv.key {
                    "blocks" => RefField::Blocks,
                    "blockedBy" => RefField::BlockedBy,
                    _ => RefField::Children,
                };
                self.list(field, line_no, indent, kv);
            }
            _ => {}
        }
    }

    /// A group line under `taxonomy:`.
    fn taxonomy_line(&mut self, line_no: usize, indent: usize, rest: &str, at: usize) {
        if indent != *self.group_indent.get_or_insert(indent) {
            return;
        }
        if let Some(kv) = key_value(rest, at) {
            self.list(RefField::Taxonomy, line_no, indent, &kv);
        }
    }

    /// A list-valued key: a flow list on this line, or a block list on the
    /// lines that follow when the value is empty.
    fn list(&mut self, field: RefField, line_no: usize, indent: usize, kv: &KeyValue<'_>) {
        for (id, start, end) in flow_items(kv.value, kv.value_start) {
            self.push_ref(id, field, line_no, start, end);
        }
        if is_empty_value(kv.value) {
            self.pending = Some(PendingList { field, indent });
        }
    }

    fn push_ref(&mut self, id: String, field: RefField, line: usize, start: usize, end: usize) {
        self.out.refs.push(SegmentRef {
            id,
            field,
            span: Span { line, start, end },
        });
    }

    /// Extend the current segment's block to `line`.
    fn touch(&mut self, line: usize) {
        if let Some(i) = self.current {
            self.out.segments[i].end_line = line;
        }
    }
}

/// `key: value` on one line, with byte offsets relative to the line.
struct KeyValue<'a> {
    key: &'a str,
    key_start: usize,
    value: &'a str,
    value_start: usize,
}

/// Split `rest` (a line after its indent, starting at byte `at`) into a
/// bare or quoted key and the text after its `:`.
fn key_value(rest: &str, at: usize) -> Option<KeyValue<'_>> {
    let first = rest.chars().next()?;
    let (key, key_start, after) = if first == '"' || first == '\'' {
        let close = rest[1..].find(first)? + 1;
        (&rest[1..close], at + 1, close + 1)
    } else {
        let colon = rest
            .char_indices()
            .find(|&(i, c)| c == ':' && rest[i + 1..].chars().next().is_none_or(|n| n == ' '))?
            .0;
        (rest[..colon].trim_end(), at, colon)
    };
    let tail = rest[after..].strip_prefix(':')?;
    if !tail.is_empty() && !tail.starts_with(' ') {
        return None;
    }
    if key.is_empty() {
        return None;
    }
    Some(KeyValue {
        key,
        key_start,
        value: tail,
        value_start: at + after + 1,
    })
}

/// `value` without a trailing ` # comment` (a `#` outside quotes that
/// starts the value or follows whitespace).
fn strip_comment(value: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut prev_space = true;
    for (i, c) in value.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '#' && prev_space => return &value[..i],
            _ => {}
        }
        prev_space = c == ' ' || c == '\t';
    }
    value
}

fn is_empty_value(value: &str) -> bool {
    strip_comment(value).trim().is_empty()
}

/// A scalar starting at byte `at`: its text without quotes and the span of
/// that text. `None` for empty, `null` and `~`.
fn scalar(value: &str, at: usize) -> Option<(String, usize, usize)> {
    let v = strip_comment(value);
    let lead = v.len() - v.trim_start().len();
    let t = v.trim();
    let start = at + lead;
    let (text, start) = match t.chars().next()? {
        q @ ('"' | '\'') if t.len() >= 2 && t.ends_with(q) => (&t[1..t.len() - 1], start + 1),
        _ => (t, start),
    };
    if text.is_empty() || text == "null" || text == "~" {
        return None;
    }
    Some((text.to_owned(), start, start + text.len()))
}

/// The items of a single-line flow list `[a, b]` starting at byte `at`.
/// Empty for anything else, an unclosed `[` included.
fn flow_items(value: &str, at: usize) -> Vec<(String, usize, usize)> {
    let v = strip_comment(value);
    let lead = v.len() - v.trim_start().len();
    let t = v.trim();
    let Some(inner) = t.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut offset = at + lead + 1;
    for item in inner.split(',') {
        if let Some(found) = scalar(item, offset) {
            out.push(found);
        }
        offset += item.len() + 1;
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    fn text_of<'a>(content: &'a str, s: &Span) -> &'a str {
        &content.lines().nth(s.line).unwrap()[s.start..s.end]
    }

    fn refs(content: &str) -> Vec<(String, RefField, String)> {
        index_spans(content)
            .refs
            .iter()
            .map(|r| (r.id.clone(), r.field, text_of(content, &r.span).to_owned()))
            .collect()
    }

    const INDEX: &str = "\
schema_version: 2
taxonomy:
  core:
    - auth
    - billing
  edge: [reports]
arrows:
  auth:
    status: MAPPED
    detail: auth.md
    blocks: [billing, \"reports\"]
    blockedBy: []
    next: |
      arrows:
        nested: x
  'billing':
    status: PARTIAL
    detail: \"billing.md\"  # the doc
    blockedBy:
      - auth
    parent: auth
    merged_into: ~
    children:
    - reports
  reports:
    status: UNMAPPED
    detail: reports.md
";

    #[test]
    fn segment_keys_bare_and_quoted() {
        let s = index_spans(INDEX);
        let keys: Vec<(&str, &str, usize)> = s
            .segments
            .iter()
            .map(|g| (g.id.as_str(), text_of(INDEX, &g.key), g.key.line))
            .collect();
        assert_eq!(
            keys,
            vec![
                ("auth", "auth", 7),
                ("billing", "billing", 15),
                ("reports", "reports", 24)
            ]
        );
        assert_eq!(s.segments[0].status.as_deref(), Some("MAPPED"));
        assert_eq!(s.segments[0].end_line, 14);
        assert_eq!(s.segments[1].end_line, 23);
        assert_eq!(s.segments[2].end_line, 26);
    }

    #[test]
    fn detail_span_excludes_quotes_and_comment() {
        let s = index_spans(INDEX);
        let (path, span) = s.segments[1].detail.clone().unwrap();
        assert_eq!(path, "billing.md");
        assert_eq!(text_of(INDEX, &span), "billing.md");
        assert_eq!(s.segments[0].detail.as_ref().unwrap().0, "auth.md");
    }

    #[test]
    fn references_in_flow_and_block_lists_and_scalars() {
        let got = refs(INDEX);
        let want: Vec<(String, RefField, String)> = [
            ("auth", RefField::Taxonomy),
            ("billing", RefField::Taxonomy),
            ("reports", RefField::Taxonomy),
            ("billing", RefField::Blocks),
            ("reports", RefField::Blocks),
            ("auth", RefField::BlockedBy),
            ("auth", RefField::Parent),
            ("reports", RefField::Children),
        ]
        .iter()
        .map(|(id, f)| ((*id).to_owned(), *f, (*id).to_owned()))
        .collect();
        assert_eq!(got, want);
    }

    #[test]
    fn nested_arrows_key_inside_a_segment_is_not_top_level() {
        let s = index_spans(INDEX);
        assert!(s.segment("nested").is_none());
        assert!(s.segment("arrows").is_none());
    }

    #[test]
    fn crlf_and_bom() {
        let crlf = INDEX.replace('\n', "\r\n");
        assert_eq!(refs(&crlf), refs(INDEX));
        assert_eq!(index_spans(&crlf).segments, index_spans(INDEX).segments);

        let bom = format!("\u{feff}{INDEX}");
        let s = index_spans(&bom);
        assert_eq!(s.segments, index_spans(INDEX).segments);
        let first = "\u{feff}arrows:\n  a:\n    blocks: [b]\n";
        let s = index_spans(first);
        assert_eq!(
            s.refs[0].span,
            Span {
                line: 2,
                start: 13,
                end: 14
            }
        );
    }

    #[test]
    fn empty_and_null_values_give_no_refs() {
        let c = "arrows:\n  a:\n    blocks: []\n    blockedBy: null\n    parent: ~\n    children:\n    merged_into:\n";
        assert_eq!(refs(c), vec![]);
        assert_eq!(index_spans(c).segments.len(), 1);
    }

    #[test]
    fn half_typed_buffer_keeps_well_formed_segments() {
        let c = "arrows:\n  a:\n    status: MAPPED\n    blocks: [b, \n    detail: a.md\n  b\n  c:\n    blockedBy: [a]\n    detail:\n";
        let s = index_spans(c);
        let ids: Vec<&str> = s.segments.iter().map(|g| g.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "c"]);
        assert_eq!(s.segments[0].detail.as_ref().unwrap().0, "a.md");
        assert_eq!(refs(c), vec![("a".into(), RefField::BlockedBy, "a".into())]);
        assert_eq!(s.segments[1].detail, None);
    }

    #[test]
    fn id_at_finds_keys_and_references_inclusively() {
        let s = index_spans(INDEX);
        // "    blocks: [billing, ..." — billing at 13..20.
        assert_eq!(s.id_at(10, 13).map(|(id, _)| id), Some("billing"));
        assert_eq!(s.id_at(10, 20).map(|(id, _)| id), Some("billing"));
        assert_eq!(s.id_at(10, 12), None);
        assert_eq!(s.id_at(7, 2).map(|(id, _)| id), Some("auth"));
        assert_eq!(s.id_at(8, 6), None);
    }
}
