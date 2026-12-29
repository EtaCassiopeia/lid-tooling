//! Ways to look at one project that must not change what `lid-lsp` answers:
//! blank lines in an unsaved buffer, a root opened through a symlink or under
//! another escaping, a file that is a link, a file open under two URIs.
//!
//! The reference is the server's own answer on the plain project: resolved
//! root, the same files open, saved text. A [`View`] says where the variant
//! must put each part of that answer. Nothing is mapped back to the real file
//! or the saved line, which would hide an answer with the wrong URI or one
//! that points into the added lines. The whole answer is compared, so a field
//! this module does not know must not change.
//!
//! The diagnostics of a variant are compared with those of the plain project
//! with no file open: file, code, severity, message, start line and related
//! information of each finding.
//!
//! Intended differences. [`View`] covers all but the last three, which no test
//! meets yet. Handle one here when a test does, rather than leave the case
//! out:
//!
//! - An open file comes back under the URI the client opened it by, a closed
//!   one under its path below the root as the client spelled it. The server
//!   keeps the root as a path, so a closed file has the server's escaping: `@`
//!   where the client sent `%40`.
//! - A linked file is known by its link's path (CORE-053). Opened through its
//!   target it is asked about as usual, but document links and outlines, and
//!   the lenses of a spec file, depend on what the URI looks like: see
//!   [`View::answer`].
//! - Of a file open under two URIs, only one buffer is used: the one the
//!   request came from, else the one under the loaded path, else one whose path
//!   is not a link, else the first by URI.
//! - After an edit only `reverse-orphan`, `coverage` and `spec-status-counts`
//!   follow the buffer; the others keep their saved line until a reload.
//! - A file opened through its link's target gets no workspace findings and no
//!   next-ID completion.
//! - A link and its target that are both loaded define every ID twice.
//! - The live `staleness` findings follow the buffer too (XS-013), but no
//!   generated project has stamps.
//!
//! Hover, go to definition and references of a segment name in the index are
//! not compared: the tests ask about spec IDs only.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::ops::Range;
use std::path::{Path, PathBuf};

use proptest::prelude::*;
use proptest::sample::Index;
use serde_json::{Value, json};

use crate::generate::{POOL, spec_id};
use crate::surfaces::lsp::uri;

/// Text by root-relative path, or by URI.
pub type Texts = BTreeMap<String, String>;

/// How to open a file, and the blank lines to add to it.
#[derive(Debug, Clone)]
struct Change {
    line: Index,
    count: usize,
    /// Open it by its resolved path, even in a root opened through a link.
    resolved: bool,
}

fn arb_change() -> impl Strategy<Value = Change> {
    (any::<Index>(), 1usize..=3, prop::bool::weighted(0.25)).prop_map(|(line, count, resolved)| {
        Change {
            line,
            count,
            resolved,
        }
    })
}

/// The files to open.
#[derive(Debug, Clone)]
pub struct Picks {
    others: Vec<(Index, Change)>,
    /// A spec that is cited: the file that defines it and one that cites it.
    cited: Index,
    pair: [Change; 2],
}

/// One to three files of any kind, and the two of a cited spec. Without
/// those two, few cases have an answer that names a line of another open
/// file. Kept apart from `arb_project`, whose saved seeds would otherwise
/// change meaning.
pub fn arb_picks() -> impl Strategy<Value = Picks> {
    let others = prop::collection::vec((any::<Index>(), arb_change()), 1..=3);
    let pair = [arb_change(), arb_change()];
    (others, any::<Index>(), pair).prop_map(|(others, cited, pair)| Picks {
        others,
        cited,
        pair,
    })
}

/// One `## Relies on` entry: which design doc gets it, and the IDs it names,
/// as in [`crate::generate::spec_id`].
pub type Reliance = (Index, BTreeSet<(usize, u16)>);

/// Entries to append to the design docs, which `arb_project` writes without.
pub fn arb_reliance() -> impl Strategy<Value = Vec<Reliance>> {
    let ids = prop::collection::btree_set((0..POOL.len(), 1u16..6), 1..=3);
    prop::collection::vec((any::<Index>(), ids), 0..=3)
}

/// The lines that add `entries` to a design doc.
pub fn reliance_section<'a>(entries: impl Iterator<Item = &'a BTreeSet<(usize, u16)>>) -> String {
    let mut out = "\n## Relies on\n\n".to_owned();
    for ids in entries {
        let ids: Vec<String> = ids.iter().map(|&(pool, n)| spec_id(pool, n)).collect();
        let _ = writeln!(out, "- it (`core`; {}).", ids.join(", "));
    }
    out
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

/// The lines of `text` that blank lines may be added before, the one past the
/// end too: below the frontmatter, and not inside a table, which a blank line
/// ends.
fn free_lines(text: &str) -> Vec<usize> {
    let lines: Vec<&str> = text.lines().collect();
    let row = |at: usize| lines.get(at).is_some_and(|l| l.starts_with('|'));
    (first_free_line(text)..=lines.len())
        .filter(|&at| at == 0 || !(row(at - 1) && row(at)))
        .collect()
}

/// A file to open.
#[derive(Debug, Clone, Copy)]
pub struct Buffer {
    added: Added,
    resolved: bool,
}

impl Buffer {
    /// The buffer of a file with the saved text `text`.
    fn new(change: &Change, text: &str) -> Self {
        Self {
            added: Added {
                at: *change.line.get(&free_lines(text)),
                count: change.count,
            },
            resolved: change.resolved,
        }
    }
}

/// The files to open, by path.
pub type Buffers = BTreeMap<String, Buffer>;

/// The buffers `picks` stand for. `files` are the paths to choose
/// from, which must not be empty; `cited` has the defining and the citing
/// file of each cited spec.
pub fn buffers(picks: &Picks, files: &[&str], cited: &[(&str, &str)], texts: &Texts) -> Buffers {
    let mut chosen: Vec<(&str, &Change)> = Vec::new();
    for (file, change) in &picks.others {
        chosen.push((file.get(files), change));
    }
    if !cited.is_empty() {
        let (defining, citing) = picks.cited.get(cited);
        let [first, second] = &picks.pair;
        chosen.extend([(*defining, first), (*citing, second)]);
    }
    chosen
        .into_iter()
        .map(|(rel, change)| (rel.to_owned(), Buffer::new(change, &texts[rel])))
        .collect()
}

/// The buffer of the one file at `rel` with the saved text `text`.
pub fn one_buffer(picks: &Picks, rel: &str, text: &str) -> Buffers {
    BTreeMap::from([(rel.to_owned(), Buffer::new(&picks.pair[0], text))])
}

/// A file the client has open.
#[derive(Debug, Clone)]
struct Open {
    uri: String,
    added: Option<Added>,
    /// The project has a link to this file, but it was opened by its own path.
    by_target: bool,
}

/// How a client sees the project: the root as it spells it, and the files it
/// has open.
#[derive(Debug, Clone)]
pub struct View {
    /// The root as the client sends it.
    pub client_root: String,
    /// The root in the URI of a closed file.
    root: String,
    open: BTreeMap<String, Open>,
}

impl View {
    /// `buffers`, open and saved, all under `root`.
    pub fn new(root: &Path, buffers: &Buffers) -> Self {
        let open = |rel: &String| Open {
            uri: uri(&root.join(rel)),
            added: None,
            by_target: false,
        };
        Self {
            client_root: uri(root),
            root: uri(root),
            open: buffers.keys().map(|rel| (rel.clone(), open(rel))).collect(),
        }
    }

    /// The same through `link`, which leads to `root`. Some files are open by
    /// their resolved path.
    pub fn linked(link: &Path, root: &Path, buffers: &Buffers) -> Self {
        let mut view = Self::new(link, buffers);
        for (rel, _) in buffers.iter().filter(|(_, b)| b.resolved) {
            view = view.opened_as(rel, &root.join(rel));
        }
        view
    }

    /// The same from a client that escapes `@`.
    #[must_use]
    pub fn escaped(mut self) -> Self {
        self.client_root = self.client_root.replace('@', "%40");
        for open in self.open.values_mut() {
            open.uri = open.uri.replace('@', "%40");
        }
        self
    }

    /// The same with the open file `rel` opened by `path`.
    #[must_use]
    pub fn opened_as(mut self, rel: &str, path: &Path) -> Self {
        self.open.get_mut(rel).expect("an open file").uri = uri(path);
        self
    }

    /// The same with the open files at `link` or below it opened by `target`,
    /// where the link leads.
    #[must_use]
    pub fn opened_by_target(mut self, link: &str, target: &Path) -> Self {
        for (rel, open) in &mut self.open {
            let Ok(rest) = Path::new(rel).strip_prefix(link) else {
                continue;
            };
            // Joining an empty path would add a slash.
            let path = target.components().chain(rest.components());
            open.uri = uri(&path.collect::<PathBuf>());
            open.by_target = true;
        }
        self
    }

    /// The same with the blank lines added to the open files that are
    /// `chosen`.
    #[must_use]
    pub fn edited(mut self, buffers: &Buffers, chosen: impl Fn(&str) -> bool) -> Self {
        for (rel, open) in self.open.iter_mut().filter(|(rel, _)| chosen(rel)) {
            open.added = Some(buffers[rel].added);
        }
        self
    }

    /// The URI the server must give the file at `rel`.
    pub fn uri(&self, rel: &str) -> String {
        match self.open.get(rel) {
            Some(open) => open.uri.clone(),
            None => format!("{}/{rel}", self.root),
        }
    }

    /// The lines added to the file at `rel`, if any.
    fn added(&self, rel: &str) -> Option<Added> {
        self.open.get(rel)?.added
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

    /// The path of the file with the URI `uri`, which need not exist.
    fn rel(&self, uri: &str) -> String {
        let mut open = self.open.iter();
        if let Some((rel, _)) = open.find(|(_, open)| open.uri == uri) {
            return rel.clone();
        }
        let rel = uri.strip_prefix(&self.root);
        rel.and_then(|r| r.strip_prefix('/'))
            .unwrap_or_else(|| panic!("not in the project: {uri}"))
            .to_owned()
    }

    /// What this view must get for a request in the file at `asked_from`
    /// which `plain` got `answer` for. Only URIs and lines differ. Lists of
    /// ranges are sorted, see [`unordered`].
    ///
    /// Of a file opened by the target of its link the server sees only that
    /// URI: it is no arrow doc and no index, and a spec file by its name only.
    pub fn answer(&self, plain: &View, method: &str, asked_from: &str, answer: &Value) -> Value {
        let by_target = self.open.get(asked_from).filter(|open| open.by_target);
        let unknown = by_target.is_some_and(|open| match method {
            "textDocument/documentLink" => true,
            "textDocument/codeLens" | "textDocument/documentSymbol" => {
                !open.uri.ends_with("-specs.md")
            }
            _ => false,
        });
        if unknown {
            return Value::Null;
        }
        unordered(self.moved(plain, asked_from, answer))
    }

    /// The diagnostics this view must get when `plain` got `published` with
    /// no file open: file URI, code, severity, message, start line and
    /// related information of each.
    ///
    /// Only the checks a buffer is held to follow its lines. The others keep
    /// the saved line until a reload, and related information always does:
    /// it has the closed file's URI, even of an open file.
    pub fn diagnostics<'a>(
        &self,
        plain: &View,
        published: impl IntoIterator<Item = (&'a String, &'a Vec<Value>)>,
    ) -> Vec<Value> {
        let mut out = Vec::new();
        for (uri, found) in published {
            let rel = plain.rel(uri);
            for finding in found {
                let mut finding = placed(&self.uri(&rel), finding);
                if FOLLOWS_BUFFER.contains(&finding["code"].as_str().unwrap_or_default()) {
                    finding["line"] = json!(self.line(&rel, number(&finding["line"])));
                }
                for info in finding["related"].as_array_mut().into_iter().flatten() {
                    let location = &mut info["location"];
                    let rel = plain.rel(string(&location["uri"]));
                    location["uri"] = json!(format!("{}/{rel}", self.root));
                }
                out.push(finding);
            }
        }
        out.sort_by_cached_key(Value::to_string);
        out
    }

    /// `value`, whose ranges are in the file at `rel` unless it names another.
    fn moved(&self, plain: &View, rel: &str, value: &Value) -> Value {
        let fields = match value {
            Value::Object(fields) => fields,
            Value::Array(items) => {
                return items.iter().map(|v| self.moved(plain, rel, v)).collect();
            }
            _ => return value.clone(),
        };
        if fields.contains_key("start") && fields.contains_key("end") {
            return self.range(rel, value);
        }
        let named = fields.get("uri").map(|uri| plain.rel(string(uri)));
        let rel = named.as_deref().unwrap_or(rel);
        let field = |(key, v): (&String, &Value)| match key.as_str() {
            "uri" | "target" => (key.clone(), json!(self.uri(&plain.rel(string(v))))),
            "changes" => {
                let files = v.as_object().expect("edits by URI").iter();
                let edits = files.map(|(uri, edits)| {
                    let rel = plain.rel(uri);
                    (self.uri(&rel), self.moved(plain, &rel, edits))
                });
                (key.clone(), edits.collect())
            }
            "arguments" => (key.clone(), self.lens_arguments(plain, v)),
            "contents" => {
                let mut contents = v.clone();
                contents["value"] = json!(self.hover_text(string(&v["value"])));
                (key.clone(), contents)
            }
            _ => (key.clone(), self.moved(plain, rel, v)),
        };
        fields.iter().map(field).collect()
    }

    /// A range that ends at the start of a line ends below the line before,
    /// wherever that one went.
    fn range(&self, rel: &str, range: &Value) -> Value {
        let mut out = range.clone();
        let (first, last) = (&range["start"]["line"], &range["end"]["line"]);
        let (first, last) = (number(first), number(last));
        out["start"]["line"] = json!(self.line(rel, first));
        out["end"]["line"] = json!(if last > first && range["end"]["character"] == 0 {
            self.line(rel, last - 1) + 1
        } else {
            self.line(rel, last)
        });
        out
    }

    /// `[URI, position in it, locations]`.
    fn lens_arguments(&self, plain: &View, arguments: &Value) -> Value {
        let rel = plain.rel(string(&arguments[0]));
        let mut at = arguments[1].clone();
        at["line"] = json!(self.line(&rel, number(&at["line"])));
        json!([self.uri(&rel), at, self.moved(plain, &rel, &arguments[2])])
    }

    /// The text of a hover names places as `` `path:line` ``, from line 1.
    fn hover_text(&self, text: &str) -> String {
        let place = |part: &str| {
            let (rel, line) = part.rsplit_once(':')?;
            let line: usize = line.parse().ok()?;
            Some(format!("{rel}:{}", self.line(rel, line - 1) + 1))
        };
        let parts = text.split('`');
        let parts: Vec<String> = parts.map(|p| place(p).unwrap_or(p.to_owned())).collect();
        parts.join("`")
    }
}

fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("not a string: {v}"))
}

/// The checks that `lid-lsp` runs on the text of an open file.
const FOLLOWS_BUFFER: [&str; 3] = ["coverage", "reverse-orphan", "spec-status-counts"];

/// What two views can agree on in a finding published for `uri`. The columns
/// are not among it: in an open file some checks point at the ID only.
fn placed(uri: &str, finding: &Value) -> Value {
    json!({
        "uri": uri,
        "code": finding["code"],
        "severity": finding["severity"],
        "message": finding["message"],
        "line": finding["range"]["start"]["line"],
        "related": finding["relatedInformation"],
    })
}

/// The findings `published`, in the form and order of [`View::diagnostics`].
pub fn findings<'a>(
    published: impl IntoIterator<Item = (&'a String, &'a Vec<Value>)>,
) -> Vec<Value> {
    let mut out: Vec<Value> = published
        .into_iter()
        .flat_map(|(uri, found)| found.iter().map(|finding| placed(uri, finding)))
        .collect();
    out.sort_by_cached_key(Value::to_string);
    out
}

/// `answer` with every list of things that have a place sorted. One listed
/// twice stays twice.
pub fn unordered(answer: Value) -> Value {
    let placed = |v: &Value| {
        let keys = ["uri", "range", "location"];
        keys.iter().any(|key| v.get(key).is_some())
    };
    match answer {
        Value::Array(items) => {
            let mut items: Vec<Value> = items.into_iter().map(unordered).collect();
            if items.iter().all(placed) {
                items.sort_by_cached_key(Value::to_string);
            }
            Value::Array(items)
        }
        Value::Object(fields) => fields
            .into_iter()
            .map(|(key, v)| (key, unordered(v)))
            .collect(),
        other => other,
    }
}

fn number(v: &Value) -> usize {
    v.as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or_else(|| panic!("not a position: {v}"))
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
    fn no_line_is_added_inside_a_table() {
        let text = "a\n\n| x |\n| - |\n| y |\nb\n";
        assert_eq!(free_lines(text), [0, 1, 2, 5, 6]);
    }

    /// What a view of `/p` with two lines before line 3 of `a.md`, and one
    /// before line 0 of `b.rs`, must get for `answer`, asked from `a.md`.
    fn moved(answer: &Value) -> Value {
        let buffer = |at, count| Buffer {
            added: Added { at, count },
            resolved: false,
        };
        let buffers = BTreeMap::from([
            ("a.md".to_owned(), buffer(3, 2)),
            ("b.rs".to_owned(), buffer(0, 1)),
        ]);
        let plain = View::new(&root("p"), &buffers);
        let edited = View::new(&root("link"), &buffers).edited(&buffers, |_| true);
        edited.answer(&plain, "", "a.md", answer)
    }

    fn root(name: &str) -> std::path::PathBuf {
        Path::new(if cfg!(windows) { r"C:\" } else { "/" }).join(name)
    }

    fn at(name: &str, rel: &str) -> String {
        uri(&root(name).join(rel))
    }

    fn range(start: (u32, u32), end: (u32, u32)) -> Value {
        json!({"start": {"line": start.0, "character": start.1},
               "end": {"line": end.0, "character": end.1}})
    }

    #[test]
    fn a_location_moves_with_the_lines_of_its_own_file() {
        let answer = json!([
            {"uri": at("p", "b.rs"), "range": range((2, 1), (2, 5))},
            {"uri": at("p", "c.rs"), "range": range((7, 0), (7, 5))},
            {"uri": at("p", "a.md"), "range": range((3, 0), (3, 5))},
        ]);
        let expected = json!([
            {"uri": at("link", "a.md"), "range": range((5, 0), (5, 5))},
            {"uri": at("link", "b.rs"), "range": range((3, 1), (3, 5))},
            {"uri": at("link", "c.rs"), "range": range((7, 0), (7, 5))},
        ]);
        assert_eq!(moved(&answer), unordered(expected));
        assert_eq!(moved(&Value::Null), Value::Null);
    }

    #[test]
    fn an_edit_moves_with_the_file_it_is_in() {
        let answer = json!({"changes": {at("p", "b.rs"): [edit(2, 1, 5, "X")]}});
        let expected = json!({"changes": {at("link", "b.rs"): [edit(3, 1, 5, "X")]}});
        assert_eq!(moved(&answer), expected);
    }

    #[test]
    fn a_range_grows_only_when_lines_are_added_inside_it() {
        for (start, end, new_start, new_end) in [
            ((1, 0), (4, 5), (1, 0), (6, 5)),
            ((2, 0), (3, 0), (2, 0), (3, 0)),
            ((3, 0), (4, 0), (5, 0), (6, 0)),
        ] {
            let symbol = |start, end| json!({"range": range(start, end), "selectionRange": range(start, start)});
            assert_eq!(moved(&symbol(start, end)), symbol(new_start, new_end));
        }
    }

    #[test]
    fn a_code_lens_moves_with_its_arguments() {
        let lens = |root: &str, line: u32, cited: u32| {
            json!({"range": range((line, 6), (line, 9)), "command": {
                "title": "1 citation", "command": "show",
                "arguments": [at(root, "a.md"), {"line": line, "character": 6},
                    [{"uri": at(root, "b.rs"), "range": range((cited, 0), (cited + 1, 0))}]]}})
        };
        assert_eq!(moved(&lens("p", 4, 0)), lens("link", 6, 1));
    }

    #[test]
    fn a_hover_names_the_moved_lines() {
        let hover = |text: &str, line| {
            json!({"contents": {"kind": "markdown", "value": text},
                   "range": range((line, 0), (line, 5))})
        };
        assert_eq!(
            moved(&hover("**`A-001`** at `a.md:4`\n- `b.rs:1`\n- `c.rs:9`", 3)),
            hover("**`A-001`** at `a.md:6`\n- `b.rs:2`\n- `c.rs:9`", 5)
        );
        assert_eq!(
            moved(&hover("No places: `x`", 0)),
            hover("No places: `x`", 0)
        );
    }

    #[test]
    fn an_escaped_root_shows_only_in_the_uris_of_open_files() {
        let buffer = Buffer {
            added: Added { at: 0, count: 1 },
            resolved: false,
        };
        let buffers = BTreeMap::from([("a.md".to_owned(), buffer)]);
        let view = View::new(&root("p@q"), &buffers).escaped();
        assert!(view.client_root.ends_with("/p%40q"));
        assert!(view.uri("a.md").ends_with("/p%40q/a.md"));
        assert!(view.uri("b.md").ends_with("/p@q/b.md"));
    }

    #[test]
    fn a_file_opened_by_its_target_is_known_by_its_name_only() {
        let buffer = Buffer {
            added: Added { at: 0, count: 1 },
            resolved: false,
        };
        let buffers = BTreeMap::from([("d/a-specs.md".to_owned(), buffer)]);
        let plain = View::new(&root("p"), &buffers);
        let lens = "textDocument/codeLens";
        let answer = |link, target: &str, method| {
            let view = plain
                .clone()
                .opened_by_target(link, &root("p").join(target));
            view.answer(&plain, method, "d/a-specs.md", &json!([]))
        };
        assert_eq!(answer("d", "shared", lens), json!([]));
        assert_eq!(answer("d/a-specs.md", "shared.md", lens), Value::Null);
        let link = "textDocument/documentLink";
        assert_eq!(answer("d", "shared", link), Value::Null);
        assert_eq!(answer("other", "shared", link), json!([]));
        let view = plain.opened_by_target("d", &root("p").join("shared"));
        assert_eq!(view.uri("d/a-specs.md"), at("p", "shared/a-specs.md"));
    }

    #[test]
    fn only_lists_of_places_lose_their_order() {
        let at_line = |line| json!({"range": range((line, 0), (line, 1))});
        let (a, b) = (at_line(1), at_line(2));
        assert_eq!(unordered(json!([b, a, b])), json!([a, b, b]));
        let labels = json!([{"label": "b"}, {"label": "a"}]);
        assert_eq!(unordered(labels.clone()), labels);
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
