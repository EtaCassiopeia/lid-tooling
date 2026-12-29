//! Ways to look at one project that must not change what `lid-lsp` answers:
//! blank lines in an unsaved buffer, and a root opened through a symlink.
//!
//! The reference is the server's own answer on the plain project: resolved
//! root, the same files open, saved text. A [`View`] says where the variant
//! must put each part of that answer. Nothing is mapped back to the real file
//! or the saved line, which would hide an answer with the wrong URI or one
//! that points into the added lines.
//!
//! Intended differences. [`View`] covers the first; no test meets the others
//! yet. Handle one here when a test does, rather than leave the case out:
//!
//! - An open file comes back under the URI the client opened it by, a closed
//!   one under its path below the root as the client spelled it.
//! - A linked file is known by its link's path (CORE-053). Opened through its
//!   target it gets no workspace findings and no next-ID completion.
//! - Of a file open under two URIs, only one buffer is edited: the one the
//!   request came from, else the one under the loaded path, else one whose path
//!   is not a link, else the first by URI.
//! - A link and its target that are both loaded define every ID twice.
//! - After an edit only `reverse-orphan`, `coverage`, `spec-status-counts` and
//!   the live `staleness` findings follow the buffer; the others keep their
//!   saved line until a reload.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;

use proptest::prelude::*;
use proptest::sample::Index;
use serde_json::Value;

use crate::surfaces::lsp::uri;

/// Text by root-relative path, or by URI.
pub type Texts = BTreeMap<String, String>;

/// A file to open, and the blank lines to add to it.
#[derive(Debug, Clone)]
pub struct Pick {
    file: Index,
    line: Index,
    count: usize,
    /// Open it by its resolved path, even in a root opened through a link.
    resolved: bool,
}

/// One to three files to open. Kept apart from `arb_project`, whose saved
/// seeds would otherwise change meaning.
pub fn arb_buffers() -> impl Strategy<Value = Vec<Pick>> {
    let pick = (
        any::<Index>(),
        any::<Index>(),
        1usize..=3,
        prop::bool::weighted(0.25),
    )
        .prop_map(|(file, line, count, resolved)| Pick {
            file,
            line,
            count,
            resolved,
        });
    prop::collection::vec(pick, 1..=3)
}

/// `count` blank lines added before the 0-based line `at`.
#[derive(Debug, Clone, Copy)]
struct Added {
    at: usize,
    count: usize,
}

impl Added {
    /// Where the line that was `line` is now.
    fn shift(self, line: usize) -> usize {
        if line < self.at {
            line
        } else {
            line + self.count
        }
    }

    /// `text`, which must end with a newline, with the lines added.
    fn apply(self, text: &str) -> String {
        let mut lines: Vec<&str> = text.split_inclusive('\n').collect();
        lines.splice(self.at..self.at, std::iter::repeat_n("\n", self.count));
        lines.concat()
    }
}

/// The first line that blank lines may be added before: below the
/// frontmatter, because a line above its `---` changes what the file means.
fn first_free_line(text: &str) -> usize {
    let mut lines = text.lines();
    if lines.next() != Some("---") {
        return 0;
    }
    lines.position(|l| l == "---").map_or(0, |close| close + 2)
}

/// A file the client has open.
#[derive(Debug, Clone, Copy)]
pub struct Buffer {
    added: Added,
    resolved: bool,
}

/// The buffers `picks` stand for, by path. `files` are the paths to choose
/// from, which must not be empty.
pub fn buffers(picks: &[Pick], files: &[&str], texts: &Texts) -> BTreeMap<String, Buffer> {
    picks
        .iter()
        .map(|pick| {
            let rel = *pick.file.get(files);
            let text = &texts[rel];
            let first = first_free_line(text);
            let choices = text.lines().count() - first + 1;
            let added = Added {
                at: first + pick.line.index(choices),
                count: pick.count,
            };
            let buffer = Buffer {
                added,
                resolved: pick.resolved,
            };
            (rel.to_owned(), buffer)
        })
        .collect()
}

/// A place in a file, as a location in an answer gives it. Lines are 0-based.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    /// A URI, or a root-relative path in an answer that was read back.
    pub file: String,
    pub line: usize,
    pub column: usize,
    /// How many lines further down it ends.
    pub line_span: usize,
    pub end_column: usize,
}

/// How a client sees the project: the root as it spells it, the files it has
/// open, and whether their blank lines have been added.
#[derive(Debug, Clone, Copy)]
pub struct View<'a> {
    pub root: &'a Path,
    pub resolved_root: &'a Path,
    pub buffers: &'a BTreeMap<String, Buffer>,
    pub edited: bool,
}

impl View<'_> {
    /// The URI the server must give the file at `rel`.
    pub fn uri(&self, rel: &str) -> String {
        let root = match self.buffers.get(rel) {
            Some(buffer) if buffer.resolved => self.resolved_root,
            _ => self.root,
        };
        uri(&root.join(rel))
    }

    /// The lines added to the file at `rel`, if any.
    fn added(&self, rel: &str) -> Option<Added> {
        let buffer = self.buffers.get(rel).filter(|_| self.edited)?;
        Some(buffer.added)
    }

    /// The line that `line` of the saved file at `rel` is on.
    pub fn line(&self, rel: &str, line: usize) -> usize {
        self.added(rel).map_or(line, |added| added.shift(line))
    }

    /// `texts` by path, as the client sees them.
    pub fn texts(&self, texts: &Texts) -> Texts {
        texts
            .iter()
            .map(|(rel, text)| {
                let text = match self.added(rel) {
                    Some(added) => added.apply(text),
                    None => text.clone(),
                };
                (rel.clone(), text)
            })
            .collect()
    }

    /// The same texts by URI.
    pub fn by_uri(&self, texts: &Texts) -> Texts {
        texts
            .iter()
            .map(|(rel, text)| (self.uri(rel), text.clone()))
            .collect()
    }

    /// `places` of the saved project, by path, as this view must show them.
    pub fn places(&self, places: &[Place]) -> Vec<Place> {
        let mut out: Vec<Place> = places
            .iter()
            .map(|p| Place {
                file: self.uri(&p.file),
                line: self.line(&p.file, p.line),
                ..p.clone()
            })
            .collect();
        out.sort();
        out
    }
}

fn number(v: &Value) -> usize {
    v.as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or_else(|| panic!("not a position: {v}"))
}

/// The locations of a references answer, sorted. One listed twice stays twice.
pub fn parse_places(answer: &Value) -> Vec<Place> {
    let locations = answer.as_array().expect("a list of locations");
    let mut out: Vec<Place> = locations
        .iter()
        .map(|l| {
            let (start, end) = (&l["range"]["start"], &l["range"]["end"]);
            Place {
                file: l["uri"].as_str().unwrap().to_owned(),
                line: number(&start["line"]),
                column: number(&start["character"]),
                line_span: number(&end["line"]) - number(&start["line"]),
                end_column: number(&end["character"]),
            }
        })
        .collect();
    out.sort();
    out
}

/// The byte offset of an LSP position, whose column counts UTF-16 units.
fn offset(text: &str, position: &Value) -> Result<usize, String> {
    let (line, column) = (number(&position["line"]), number(&position["character"]));
    let outside = || format!("{line}:{column} is outside the text");
    let mut lines = text.split('\n');
    let start: usize = lines.by_ref().take(line).map(|l| l.len() + 1).sum();
    let content = lines.next().ok_or_else(outside)?;
    let mut units = 0;
    for (byte, c) in content.char_indices() {
        if units == column {
            return Ok(start + byte);
        }
        units += c.len_utf16();
        if units > column {
            return Err(format!("{line}:{column} is inside a character"));
        }
    }
    if units == column {
        Ok(start + content.len())
    } else {
        Err(outside())
    }
}

/// `texts`, by URI, after a rename's `WorkspaceEdit`.
///
/// # Errors
///
/// When the edit names a URI that is not in `texts`, a position outside its
/// text, or two edits that overlap.
pub fn apply_edit(edit: &Value, texts: &Texts) -> Result<Texts, String> {
    let changes = edit["changes"].as_object().ok_or("no changes")?;
    let mut out = texts.clone();
    for (uri, edits) in changes {
        let text = out
            .get_mut(uri)
            .ok_or_else(|| format!("an edit in an unexpected URI: {uri}"))?;
        let mut replacements: Vec<(Range<usize>, &str)> = Vec::new();
        for e in edits.as_array().ok_or("edits are not a list")? {
            let start = offset(text, &e["range"]["start"])?;
            let end = offset(text, &e["range"]["end"])?;
            let new = e["newText"].as_str().ok_or("no newText")?;
            replacements.push((start..end, new));
        }
        replacements.sort_by_key(|(range, _)| range.start);
        if let Some(w) = replacements.windows(2).find(|w| w[1].0.start < w[0].0.end) {
            return Err(format!("overlapping edits in {uri}: {w:?}"));
        }
        for (range, new) in replacements.into_iter().rev() {
            text.replace_range(range, new);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn edit(line: u32, start: u32, end: u32, new: &str) -> Value {
        json!({"range": {"start": {"line": line, "character": start},
                         "end": {"line": line, "character": end}}, "newText": new})
    }

    fn applied(text: &str, edits: &[Value]) -> Result<String, String> {
        let texts = Texts::from([("file:///a".to_owned(), text.to_owned())]);
        let mut out = apply_edit(&json!({"changes": {"file:///a": edits}}), &texts)?;
        Ok(out.remove("file:///a").unwrap())
    }

    #[test]
    fn only_lines_from_the_insertion_point_on_move() {
        let added = Added { at: 2, count: 3 };
        assert_eq!([1, 2, 3].map(|l| added.shift(l)), [1, 5, 6]);
        assert_eq!(added.apply("a\nb\nc\nd\n"), "a\nb\n\n\n\nc\nd\n");
        assert_eq!(Added { at: 0, count: 1 }.apply("a\n"), "\na\n");
        assert_eq!(Added { at: 1, count: 1 }.apply("a\n"), "a\n\n");
    }

    #[test]
    fn lines_are_added_below_the_frontmatter() {
        assert_eq!(first_free_line("---\nprefix: A\n---\n\n# a\n"), 3);
        assert_eq!(first_free_line("# a\n\n---\n"), 0);
        assert_eq!(first_free_line("---\nnever closed\n"), 0);
    }

    #[test]
    fn two_edits_on_one_line_both_apply() {
        let edits = [edit(1, 9, 14, "LONGER-001"), edit(1, 16, 21, "LONGER-001")];
        assert_eq!(
            applied("x\n// @spec A-001, A-001 end\n", &edits).unwrap(),
            "x\n// @spec LONGER-001, LONGER-001 end\n"
        );
    }

    #[test]
    fn columns_count_utf16_units() {
        assert_eq!(
            applied("😀é A\n", &[edit(0, 4, 5, "B")]).unwrap(),
            "😀é B\n"
        );
        for text in ["😀 A\n", "😀\n"] {
            let inside = applied(text, &[edit(0, 0, 1, "B")]).unwrap_err();
            assert!(inside.contains("inside a character"), "{inside}");
        }
    }

    #[test]
    fn a_bad_edit_is_refused() {
        let overlap = [edit(0, 0, 3, "x"), edit(0, 2, 4, "y")];
        let overlap = applied("abcdef\n", &overlap).unwrap_err();
        assert!(overlap.contains("overlapping"), "{overlap}");
        for (line, end) in [(0, 7), (2, 0)] {
            let past = applied("abcdef\n", &[edit(line, 0, end, "x")]).unwrap_err();
            assert!(past.contains("outside the text"), "{past}");
        }
        let unknown = json!({"changes": {"file:///b": [edit(0, 0, 1, "x")]}});
        let unknown = apply_edit(&unknown, &Texts::new()).unwrap_err();
        assert!(unknown.contains("unexpected URI"), "{unknown}");
    }
}
