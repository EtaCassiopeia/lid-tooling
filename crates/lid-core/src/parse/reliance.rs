//! Reader for the `## Relies on` section of a design doc (LID 1.5.0).
//!
//! An entry is prose with a conventional shape, not a grammar:
//!
//! ```markdown
//! - What it relies on (`owner` § Heading, § Other; ABC-001, ABC-003–005).
//!   Pinned by `test_name` in `tests/x.py`.
//! ```
//!
//! Only what matches that shape is read. Anything else is left out rather
//! than guessed at, so that a loosely written entry is never misreported.
//!
//! Text that is not part of a list is blanked, never cut out, so that every
//! offset into an entry leads back to its place in the file.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::LazyLock;

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use regex::{Captures, Match, Regex};

use super::markdown::hidden_lines;
use crate::model::{Pin, RelianceEntry, ReliancePointer, SpecId, SpecRef};

/// A longer range is read as its two ends: it is a typo, not a list.
const MAX_RANGE: u32 = 1000;

/// A spec ID, or anything else in capitals with a number, such as `UTF-8`:
/// only its place, alone between separators, makes it a reference.
const ID: &str = r"[A-Z][A-Z0-9]*(?:-[A-Z0-9]+)*-[A-Z0-9]*[0-9][A-Z0-9]*";

/// Where a heading named in a pointer ends: a `;`, the next `§`, or a comma
/// before a spec ID or an italic part. Another comma belongs to the heading.
#[allow(clippy::expect_used)] // constant pattern; compilation is infallible
static HEADING_END: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r";|(?:,\s*)?(?:\band\s+)?§|,\s*(?:and\s+)?(?:[*_]|`?(?:{ID}|-[0-9]+)\b)"
    ))
    .expect("heading end regex")
});

/// A second owner in the same parentheses. After a comma only a `§` tells it
/// from a heading that goes on with a code span.
#[allow(clippy::expect_used)] // constant pattern; compilation is infallible
static NEXT_OWNER: LazyLock<Regex> = LazyLock::new(|| {
    let owner = "`[a-z][a-z0-9-]*`";
    Regex::new(&format!(
        r"[,;]\s*(?P<comma>{owner}\s*§)|;\s*(?P<semicolon>{owner}\s*[,;]\s*{ID}\b)"
    ))
    .expect("next owner regex")
});

#[allow(clippy::expect_used)] // constant pattern; compilation is infallible
static LIST_SEPARATOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[,;]|\b(?:and|or)\b").expect("list separator regex"));

/// Notes and italic parts, which may name standards and the like.
#[allow(clippy::expect_used)] // constant pattern; compilation is infallible
static ASIDE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\([^()]*\)|\*[^*]+\*|_[^_]+_").expect("aside regex"));

/// A whole list item: a spec ID, or `-029`, short for the previous ID's
/// prefix with that number, either with an optional range end.
#[allow(clippy::expect_used)] // constant pattern; compilation is infallible
static SPEC_REF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^`?(?:(?P<id>{ID})|-(?P<short>[0-9]+))(?:\s*[–-]\s*(?P<end>[0-9]+|{ID}))?`?$"
    ))
    .expect("spec reference regex")
});

const TEST_NAMES: &str = r#"(?:`[^`]+`|"[^"]+")(?:(?:, and |, | and )(?:`[^`]+`|"[^"]+"))*"#;

#[allow(clippy::expect_used)] // constant pattern; compilation is infallible
static PINS: LazyLock<Regex> = LazyLock::new(|| {
    let pin = format!("{TEST_NAMES} in `[^`]+`");
    Regex::new(&format!(
        r"\b[Pp]inned by (?P<pins>{pin}(?:(?:, and |, | and ){pin})*)"
    ))
    .expect("pins regex")
});

#[allow(clippy::expect_used)] // constant pattern; compilation is infallible
static PIN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!("(?P<names>{TEST_NAMES}) in `(?P<path>[^`]+)`")).expect("pin regex")
});

#[allow(clippy::expect_used)] // constant pattern; compilation is infallible
static PIN_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"`([^`]+)`|"([^"]+)""#).expect("pin name regex"));

#[allow(clippy::expect_used)] // constant pattern; compilation is infallible
static CODE_SPAN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("`[^`]*`").expect("code span regex"));

#[allow(clippy::expect_used)] // constant pattern; compilation is infallible
static STATES_PIN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:un)?pinned\b").expect("pin statement regex"));

#[allow(clippy::expect_used)] // constant pattern; compilation is infallible
static NONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\W*None\b").expect("none regex"));

/// A spec ID, or a range of them, written in the spec ID list of a
/// `## Relies on` pointer, and its place in the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelianceMention {
    pub spec_ref: SpecRef,
    /// The first ID as written, without backticks.
    pub first: Span,
    /// The end of a range, which may be only a number.
    pub end: Option<Span>,
    /// Whether the first ID is only a number, `-020`, that takes its prefix
    /// from the mention before it.
    pub short: bool,
}

/// A place within one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    /// 0-based.
    pub line: usize,
    pub bytes: Range<usize>,
}

/// The entries of every `## Relies on` section in `content`: its top-level
/// bullets that name something in parentheses, each with its continuation
/// lines. Other bullets, such as `- None.`, state no reliance.
pub(super) fn entries(content: &str) -> Vec<RelianceEntry> {
    bullets(content).into_iter().filter_map(entry).collect()
}

/// Every spec ID and range in the pointers of [`entries`], in source order.
#[must_use]
pub fn reliance_mentions(content: &str) -> Vec<RelianceMention> {
    let mut out = Vec::new();
    for bullet in bullets(content) {
        for pointer in parentheticals(&bullet.text)
            .into_iter()
            .flat_map(|group| group_pointers(&bullet.text, group))
        {
            out.extend(pointer.items.into_iter().map(|item| RelianceMention {
                first: bullet.span(&item.first),
                end: item.end.as_ref().map(|end| bullet.span(end)),
                short: item.short,
                spec_ref: bullet.spec_ref(item),
            }));
        }
    }
    out
}

/// A top-level bullet with its continuation lines.
struct Bullet {
    /// 0-based.
    line: usize,
    /// Its lines, trimmed and joined with spaces.
    text: String,
    lines: Vec<JoinedLine>,
}

/// Where a line of a [`Bullet`] is in its text and in the file.
struct JoinedLine {
    at: usize,
    line: usize,
    /// The bytes trimmed from the line's start.
    indent: usize,
}

impl Bullet {
    /// The place in the file of `range` of the text, which must not cross
    /// lines.
    fn span(&self, range: &Range<usize>) -> Span {
        let after = self.lines.partition_point(|l| l.at <= range.start);
        let of = &self.lines[after.saturating_sub(1)];
        let byte = |offset: usize| offset - of.at + of.indent;
        Span {
            line: of.line,
            bytes: byte(range.start)..byte(range.end),
        }
    }

    fn spec_ref(&self, item: Item) -> SpecRef {
        let end = item.end.as_ref().unwrap_or(&item.first).end;
        SpecRef {
            line: self.span(&item.first).line + 1,
            written: self.text[item.first.start..end].to_owned(),
            literal: item.literal,
            ids: item.ids,
        }
    }
}

/// Each top-level bullet of the section.
fn bullets(content: &str) -> Vec<Bullet> {
    let content = super::strip_bom(content);
    let hidden = hidden_lines(content);
    let headings = headings(content);
    let mut out: Vec<Bullet> = Vec::new();
    let mut in_section = false;
    // The indent of the bullet being read.
    let mut bullet: Option<usize> = None;
    let mut after_blank = false;
    let mut heading_end = 0;
    for (idx, line) in content.lines().enumerate() {
        if hidden[idx] || idx < heading_end {
            continue;
        }
        if let Some(heading) = headings.get(&idx) {
            bullet = None;
            heading_end = heading.end;
            if heading.level <= 2 {
                in_section = heading.level == 2 && heading.text == "Relies on";
            }
            continue;
        }
        if !in_section {
            continue;
        }
        if line.trim().is_empty() {
            after_blank = true;
            continue;
        }
        let text = line.trim_start_matches(' ');
        let indent = line.len() - text.len();
        // Two more columns are what nests a bullet in the one before it.
        let top_level = bullet.map_or(indent <= 3, |of| indent < of + 2);
        let item = ["- ", "* ", "+ "].iter().find_map(|m| text.strip_prefix(m));
        if let (true, Some(item)) = (top_level, item) {
            out.push(Bullet {
                line: idx,
                text: item.trim().to_owned(),
                lines: vec![JoinedLine {
                    at: 0,
                    line: idx,
                    indent: line.len() - item.trim_start().len(),
                }],
            });
            bullet = Some(indent);
        } else if bullet.is_some() && (line.starts_with([' ', '\t']) || !after_blank) {
            if let Some(joined) = out.last_mut() {
                joined.text.push(' ');
                joined.lines.push(JoinedLine {
                    at: joined.text.len(),
                    line: idx,
                    indent: line.len() - line.trim_start().len(),
                });
                joined.text.push_str(line.trim());
            }
        } else {
            bullet = None;
        }
        after_blank = false;
    }
    out
}

struct Heading {
    level: usize,
    text: String,
    /// The 0-based line after it: a setext heading spans several.
    end: usize,
}

/// The headings outside lists and quotes by their 0-based first line.
fn headings(content: &str) -> BTreeMap<usize, Heading> {
    let line_ends: Vec<usize> = content.match_indices('\n').map(|(i, _)| i).collect();
    let line_of = |offset: usize| line_ends.partition_point(|end| *end < offset);
    let mut out = BTreeMap::new();
    let mut nesting = 0_usize;
    let mut text = String::new();
    for (event, range) in Parser::new_ext(content, Options::ENABLE_TABLES).into_offset_iter() {
        match event {
            Event::Start(Tag::Item | Tag::BlockQuote(_)) => nesting += 1,
            Event::End(TagEnd::Item | TagEnd::BlockQuote(_)) => nesting = nesting.saturating_sub(1),
            Event::Start(Tag::Heading { .. }) => text.clear(),
            Event::Text(t) | Event::Code(t) => text.push_str(&t),
            Event::End(TagEnd::Heading(level)) if nesting == 0 => {
                let heading = Heading {
                    level: level as usize,
                    text: text.trim().to_owned(),
                    end: line_of(range.end.saturating_sub(1)) + 1,
                };
                out.insert(line_of(range.start), heading);
            }
            _ => {}
        }
    }
    out
}

fn entry(bullet: Bullet) -> Option<RelianceEntry> {
    let text = &bullet.text;
    let mut pointers = Vec::new();
    // The entry's own words: a heading may be named "pinned".
    let mut prose = text.clone();
    let groups = parentheticals(text);
    for group in &groups {
        let found = group_pointers(text, group.clone());
        if !found.is_empty() {
            prose.replace_range(group.clone(), &take_headings(&text[group.clone()]).1);
        }
        pointers.extend(found.into_iter().map(|p| ReliancePointer {
            owner: p.owner,
            headings: p.headings,
            spec_refs: p.items.into_iter().map(|i| bullet.spec_ref(i)).collect(),
        }));
    }
    if groups.is_empty() || (pointers.is_empty() && NONE.is_match(text)) {
        return None;
    }
    let pins: Vec<Pin> = PINS
        .captures_iter(text)
        .flat_map(|all| {
            PIN.captures_iter(all.name("pins").map_or("", |m| m.as_str()))
                .map(|pin| Pin {
                    path: pin["path"].to_owned(),
                    tests: PIN_NAME
                        .captures_iter(&pin["names"])
                        .filter_map(|n| n.get(1).or_else(|| n.get(2)))
                        .map(|m| m.as_str().to_owned())
                        .collect(),
                })
                .collect::<Vec<_>>()
        })
        .collect();
    let states_pin = !pins.is_empty() || STATES_PIN.is_match(&CODE_SPAN.replace_all(&prose, ""));
    Some(RelianceEntry {
        line: bullet.line + 1,
        text: bullet.text,
        pointers,
        pins,
        states_pin,
    })
}

/// The inside of each outermost balanced `(…)` in `text`. Parentheses in
/// code spans and link targets do not count.
fn parentheticals(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut in_code = false;
    let mut depth = 0_usize;
    let mut start = 0;
    for (i, c) in text.char_indices() {
        match c {
            '`' => in_code = !in_code,
            '(' if !in_code => {
                if depth == 0 {
                    start = i + 1;
                }
                depth += 1;
            }
            ')' if !in_code && depth > 0 => {
                depth -= 1;
                if depth == 0 && !text[..start - 1].ends_with(']') {
                    out.push(start..i);
                }
            }
            _ => {}
        }
    }
    out
}

/// A [`ReliancePointer`] whose spec IDs still have their place.
struct Pointer {
    owner: String,
    headings: Vec<String>,
    items: Vec<Item>,
}

/// One item of a pointer's spec ID list, with offsets into the entry's text.
struct Item {
    /// As in [`SpecRef`].
    literal: Option<SpecId>,
    ids: Vec<SpecId>,
    first: Range<usize>,
    end: Option<Range<usize>>,
    short: bool,
}

/// The pointers in one parenthetical of `text`, usually a single one.
fn group_pointers(text: &str, group: Range<usize>) -> Vec<Pointer> {
    let mut out = Vec::new();
    let mut start = group.start;
    for next in NEXT_OWNER
        .captures_iter(&text[group.clone()])
        .filter_map(|c| c.name("comma").or_else(|| c.name("semicolon")))
    {
        let next = group.start + next.start();
        let one = text[start..next].trim_end();
        out.extend(pointer(one.trim_end_matches([',', ';']), start));
        start = next;
    }
    out.extend(pointer(&text[start..group.end], start));
    out
}

/// Read `` `owner` § Heading; ABC-001 ``, found at offset `at`. `None` when
/// the text does not start with a code span that a heading or a spec ID
/// follows: it names an owner outside the project, or is an aside.
fn pointer(inner: &str, at: usize) -> Option<Pointer> {
    let (owner, rest) = inner.trim_start().strip_prefix('`')?.split_once('`')?;
    let rest = rest.trim_start();
    if !rest.starts_with(['§', ',', ';']) {
        return None;
    }
    let (headings, others) = take_headings(rest);
    let items = items(&others, at + inner.len() - rest.len());
    if headings.is_empty() && items.is_empty() {
        return None;
    }
    Some(Pointer {
        owner: owner.trim().to_owned(),
        headings,
        items,
    })
}

/// The headings `text` names after `§`, and what is left with each of them
/// blanked to a separator of the same length.
fn take_headings(text: &str) -> (Vec<String>, String) {
    let mut headings = Vec::new();
    let mut others = String::new();
    let mut tail = text;
    while let Some((before, after)) = tail.split_once('§') {
        others.push_str(before);
        let end = HEADING_END.find(after).map_or(after.len(), |m| m.start());
        others.push(';');
        blank(&mut others, '§'.len_utf8() - 1 + end);
        let mut heading = after[..end].trim();
        // Emphasis around the whole heading; the doc's text has none.
        while let Some(inner) = heading.strip_prefix('*').and_then(|h| h.strip_suffix('*')) {
            heading = inner;
        }
        let heading = heading_key(heading);
        if !heading.is_empty() {
            headings.push(heading);
        }
        tail = &after[end..];
    }
    others.push_str(tail);
    (headings, others)
}

/// A heading as pointers and docs are compared: without its backticks.
pub(super) fn heading_key(text: &str) -> String {
    text.replace('`', "").trim().to_owned()
}

/// Append `len` spaces to `out`.
fn blank(out: &mut String, len: usize) {
    out.extend(std::iter::repeat_n(' ', len));
}

/// The items of the list `text`, found at offset `at`, that are spec IDs or
/// ranges of them.
fn items(text: &str, at: usize) -> Vec<Item> {
    let list = ASIDE.replace_all(text, |c: &Captures| " ".repeat(c[0].len()));
    let mut out = Vec::new();
    let mut last_prefix: Option<String> = None;
    let mut next_start = 0;
    let separators = LIST_SEPARATOR
        .find_iter(&list)
        .map(|m| m.range())
        .chain(std::iter::once(list.len()..list.len()));
    for separator in separators {
        let item = list[next_start..separator.start].trim_start();
        let item_at = at + separator.start - item.len();
        next_start = separator.end;
        let Some(c) = SPEC_REF.captures(item.trim_end()) else {
            continue;
        };
        let place = |m: Match| item_at + m.start()..item_at + m.end();
        let (first, written_at) = if let Some(id) = c.name("id") {
            (id.as_str().to_owned(), place(id))
        } else if let (Some(prefix), Some(short)) = (&last_prefix, c.name("short")) {
            let number = place(short);
            // The `-` before the number is part of the short form.
            (
                format!("{prefix}-{}", short.as_str()),
                number.start - 1..number.end,
            )
        } else {
            continue;
        };
        // The ID pattern takes `A-001-003` whole; it may be a range. A short
        // form is one number, so it is one ID even after `A-10-5`.
        let whole = c.name("id").and_then(|_| split_hyphen_range(&first));
        let (literal, first, end) = match (c.name("end"), whole) {
            (Some(end), _) => (None, first, Some((end.as_str().to_owned(), place(end)))),
            (None, Some((start, end))) => {
                let end_at = written_at.end - end.len()..written_at.end;
                (Some(first), start, Some((end, end_at)))
            }
            (None, None) => (None, first, None),
        };
        let first_at = match (&literal, &end) {
            (Some(_), Some((_, end_at))) => written_at.start..end_at.start - 1,
            _ => written_at,
        };
        let Ok(first_id) = SpecId::parse(&first) else {
            continue;
        };
        last_prefix = first_id.prefix().map(str::to_owned);
        let (end, end_at) = end.unzip();
        let ids = end.map_or_else(|| vec![first_id.clone()], |end| range(&first_id, &end));
        out.push(Item {
            literal: literal.and_then(|w| SpecId::parse(&w).ok()),
            ids,
            first: first_at,
            end: end_at,
            short: c.name("short").is_some(),
        });
    }
    out
}

/// The prefix a short form written after `id` takes. `A-001-003` is read as a
/// range there, so it hands on `A`.
#[must_use]
pub fn short_form_prefix(id: &SpecId) -> Option<String> {
    let range = split_hyphen_range(id.as_str());
    let first = range.map_or_else(|| Some(id.clone()), |(first, _)| SpecId::parse(&first).ok())?;
    first.prefix().map(str::to_owned)
}

/// `A-001-003` as `A-001` and `003`, when its last two groups are numbers of
/// one width in increasing order.
fn split_hyphen_range(id: &str) -> Option<(String, String)> {
    let (start, end) = id.rsplit_once('-')?;
    let (prefix, first) = start.rsplit_once('-')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    (!prefix.is_empty() && digits(first) && digits(end) && first.len() == end.len() && first < end)
        .then(|| (start.to_owned(), end.to_owned()))
}

/// Every ID from `first` to `end`, a number or a whole ID, or only those two
/// when they are out of order or implausibly far apart.
fn range(first: &SpecId, end: &str) -> Vec<SpecId> {
    let Some((prefix, start)) = first.as_str().rsplit_once('-') else {
        return vec![first.clone()];
    };
    let end = end
        .strip_prefix(prefix)
        .and_then(|e| e.strip_prefix('-'))
        .unwrap_or(end);
    let last = if end.bytes().all(|b| b.is_ascii_digit()) {
        SpecId::parse(&format!("{prefix}-{end}"))
    } else {
        SpecId::parse(end)
    };
    let width = start.len();
    match (start.parse::<u32>(), end.parse::<u32>()) {
        // No number is wider than ten digits but one padded with zeros.
        (Ok(a), Ok(b)) if a <= b && b - a <= MAX_RANGE && width <= 10 => (a..=b)
            .filter_map(|n| SpecId::parse(&format!("{prefix}-{n:0width$}")).ok())
            .collect(),
        _ => std::iter::once(first.clone()).chain(last.ok()).collect(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn one(bullet: &str) -> RelianceEntry {
        let mut got = entries(&format!("## Relies on\n\n- {bullet}\n"));
        assert_eq!(got.len(), 1, "{got:?}");
        got.remove(0)
    }

    /// Each pointer as `(owner, headings, every ID named)`.
    fn pointers(bullet: &str) -> Vec<(String, Vec<String>, Vec<String>)> {
        one(bullet)
            .pointers
            .into_iter()
            .map(|p| {
                let ids = p.spec_refs.iter().flat_map(|r| &r.ids);
                (p.owner, p.headings, ids.map(ToString::to_string).collect())
            })
            .collect()
    }

    fn expected(
        owner: &str,
        headings: &[&str],
        ids: &[&str],
    ) -> (String, Vec<String>, Vec<String>) {
        let own = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect();
        (owner.to_owned(), own(headings), own(ids))
    }

    // The bullets below are upstream's own, at v1.5.0, some shortened.

    #[test]
    fn headings_end_at_the_next_heading_group_italic_part_or_spec_id() {
        assert_eq!(
            pointers(
                "Marks each finding (`core` § Cascade discipline, *Cascade and inconsistent arrows*; § Decisions other nodes rely on, *Declaring reliance*, *Carrying the cascade*; LID-CORE-033, LID-CORE-105). Unpinned."
            ),
            [expected(
                "core",
                &["Cascade discipline", "Decisions other nodes rely on"],
                &["LID-CORE-033", "LID-CORE-105"]
            )]
        );
        assert_eq!(
            pointers(
                "The topics (`linked-intent-dev` § Mode Detection Mechanics, LID-CORE-147, LID-UPDATE-009; § Capability Flags, LID-CORE-058–060, LID-CORE-149). Unpinned."
            ),
            [expected(
                "linked-intent-dev",
                &["Mode Detection Mechanics", "Capability Flags"],
                &[
                    "LID-CORE-147",
                    "LID-UPDATE-009",
                    "LID-CORE-058",
                    "LID-CORE-059",
                    "LID-CORE-060",
                    "LID-CORE-149"
                ]
            )]
        );
    }

    #[test]
    fn a_heading_keeps_its_own_commas_parentheses_and_code() {
        assert_eq!(
            pointers(
                "The command (`packaging-checks` § When it runs, and the record, § Workflow-doc assembly; PKG-CHECK-033). Unpinned."
            ),
            [expected(
                "packaging-checks",
                &["When it runs, and the record", "Workflow-doc assembly"],
                &["PKG-CHECK-033"]
            )]
        );
        assert_eq!(
            pointers(
                "Artifacts (`arrow-maintenance` § Experiment-produced Artifacts (reserved namespace), § `index.yaml` Schema; SCALE-MAINT-046). Unpinned."
            ),
            [expected(
                "arrow-maintenance",
                &[
                    "Experiment-produced Artifacts (reserved namespace)",
                    "index.yaml Schema"
                ],
                &["SCALE-MAINT-046"]
            )]
        );
    }

    #[test]
    fn id_lists_expand_ranges_and_short_forms() {
        assert_eq!(
            pointers(
                "Checks (`project-structure` § Versions; PROJ-STRUCT-020, -029, -044–046, -054). Unpinned."
            ),
            [expected(
                "project-structure",
                &["Versions"],
                &[
                    "PROJ-STRUCT-020",
                    "PROJ-STRUCT-029",
                    "PROJ-STRUCT-044",
                    "PROJ-STRUCT-045",
                    "PROJ-STRUCT-046",
                    "PROJ-STRUCT-054"
                ]
            )]
        );
        assert_eq!(
            pointers("a (`core`; A-B-098–101). Unpinned."),
            [expected(
                "core",
                &[],
                &["A-B-098", "A-B-099", "A-B-100", "A-B-101"]
            )]
        );
    }

    #[test]
    fn a_hyphen_range_may_also_be_one_id() {
        let entry = one("a (`core`; LID-CORE-107-109, A-1-20). Unpinned.");
        let refs = &entry.pointers[0].spec_refs;
        assert_eq!(
            refs[0].literal.as_ref().unwrap().as_str(),
            "LID-CORE-107-109"
        );
        assert_eq!(refs[0].ids.len(), 3);
        // Different widths: not a range.
        assert_eq!(refs[1].literal, None);
        assert_eq!(refs[1].ids[0].as_str(), "A-1-20");
    }

    #[test]
    fn an_implausible_range_is_its_two_ends() {
        assert_eq!(
            pointers("a (`core`; A-001–999999999, A-009–003). Unpinned."),
            [expected(
                "core",
                &[],
                &["A-001", "A-999999999", "A-009", "A-003"]
            )]
        );
    }

    #[test]
    fn an_entry_may_hold_several_pointers_and_be_both_pinned_and_unpinned() {
        let bullet = "The path describes `/linked-intent-dev` (`core`, Phase 1 bootstrap, LID-CORE-008). Its name (`linked-intent-dev` § Plugin Structure, LID-CORE-148) is pinned by \"names each skill by the name its plugin ships it under\" in `site/tests/site.test.js`, this page's own requirement (ONB-SITE-003); what it does is unpinned.";
        assert_eq!(
            pointers(bullet),
            [
                expected("core", &[], &["LID-CORE-008"]),
                expected(
                    "linked-intent-dev",
                    &["Plugin Structure"],
                    &["LID-CORE-148"]
                ),
            ]
        );
        let entry = one(bullet);
        assert!(entry.states_pin);
        assert_eq!(
            entry.pins,
            [Pin {
                path: "site/tests/site.test.js".to_owned(),
                tests: vec!["names each skill by the name its plugin ships it under".to_owned()],
            }]
        );
    }

    #[test]
    fn a_pin_may_name_several_tests() {
        let entry = one(
            "a (`alt-model-evals` § Module interface). Pinned by `test_a`, `test_b` and `test_c` in `tools/test_x.py`.",
        );
        assert_eq!(entry.pins[0].path, "tools/test_x.py");
        assert_eq!(entry.pins[0].tests, ["test_a", "test_b", "test_c"]);
        assert_eq!(one("a (`b` § C). Unpinned, for the same reason.").pins, []);
    }

    // @spec CORE-044
    #[test]
    fn parentheticals_that_name_no_node_are_not_pointers() {
        for bullet in [
            "Each run (Claude Code, by Anthropic: `claude -p`, in its CLI reference). Unpinned.",
            "The rule (LID-CORE-058, LID-CORE-149). Unpinned.",
            "The flag (`--effort`, high by default). Unpinned.",
            "The flag (`--effort`). Unpinned.",
        ] {
            let entry = one(bullet);
            assert_eq!(entry.pointers, [], "{bullet}");
            assert!(entry.states_pin);
        }
    }

    #[test]
    fn a_section_ends_at_the_next_h2_and_skips_what_is_not_an_entry() {
        let doc = "## Relies on

Intro (`x` § Y).

- one (`a` § B),
continued. Unpinned.

  More of one (`c` § D).
- None.
```
- fenced (`a` § B)
```
<!--
- hidden (`a` § B)
-->

Prose (`e` § F).

### Below

* two (`a` § B)

## Other

- not here (`a` § B)
";
        let got: Vec<(usize, String)> =
            entries(doc).into_iter().map(|e| (e.line, e.text)).collect();
        assert_eq!(
            got,
            [
                (
                    5,
                    "one (`a` § B), continued. Unpinned. More of one (`c` § D).".to_owned()
                ),
                (21, "two (`a` § B)".to_owned()),
            ]
        );
        assert_eq!(entries("## Relies on others\n\n- a (`a` § B)\n"), []);
    }

    #[test]
    fn a_heading_ends_at_a_short_id_an_italic_part_or_another_heading() {
        assert_eq!(
            pointers("a (`a` § Sessions, AUTH-001, § Tokens, -002). Unpinned."),
            [expected(
                "a",
                &["Sessions", "Tokens"],
                &["AUTH-001", "AUTH-002"]
            )]
        );
        assert_eq!(
            pointers("a (`a` § Sessions, _One_, *Two* and *Three*; AUTH-001). Unpinned."),
            [expected("a", &["Sessions"], &["AUTH-001"])]
        );
        assert_eq!(
            pointers("a (`a` § Sessions and § *Tokens*, and AUTH-001 and AUTH-002). Unpinned."),
            [expected(
                "a",
                &["Sessions", "Tokens"],
                &["AUTH-001", "AUTH-002"]
            )]
        );
        for ids in [
            "AUTH-001 (the rule, in short), AUTH-002",
            "AUTH-001 or AUTH-002",
            "AUTH-001 (tokens, ISO-8601, and more), AUTH-002",
            "*Errors, HTTP-2 and TLS*, _UTF-8, or so_; AUTH-001, AUTH-002",
            "**Bold lead**; AUTH-001, AUTH-002",
            "*Lead* paragraph; AUTH-001, AUTH-002",
            "*One*, *Two* or *Three*; AUTH-001 – 002",
        ] {
            assert_eq!(
                pointers(&format!("a (`a` § Sessions, {ids}). Unpinned.")),
                [expected("a", &["Sessions"], &["AUTH-001", "AUTH-002"])],
                "{ids}"
            );
        }
        assert_eq!(
            pointers("a (`a` § Loading `src/**`, § **Bold**). Unpinned."),
            [expected("a", &["Loading src/**", "Bold"], &[])]
        );
    }

    // @spec CORE-044
    #[test]
    fn only_a_whole_list_item_is_a_spec_id() {
        assert_eq!(
            pointers("a (`a` § Encoding; files are UTF-8, AUTH-001a, `AUTH-002`). Unpinned."),
            [expected("a", &["Encoding"], &["AUTH-002"])]
        );
        assert_eq!(
            pointers("a (`a` § Sessions, *Hashing with SHA-256*; AUTH-001). Unpinned."),
            [expected("a", &["Sessions"], &["AUTH-001"])]
        );
        // Nothing left to check: an aside.
        assert_eq!(pointers("a (`a`, sent as JSON over HTTP-2). Unpinned."), []);
        // Short for no ID.
        assert_eq!(pointers("a (`a`, -029). Unpinned."), []);
    }

    #[test]
    fn a_range_may_end_in_a_whole_id_and_has_limits() {
        assert_eq!(
            pointers("a (`a`; AUTH-001–AUTH-003, AUTH-007–API-002). Unpinned."),
            [expected(
                "a",
                &[],
                &["AUTH-001", "AUTH-002", "AUTH-003", "AUTH-007", "API-002"]
            )]
        );
        let count = |ids: &str| {
            one(&format!("a (`a`; {ids}). Unpinned.")).pointers[0].spec_refs[0]
                .ids
                .len()
        };
        assert_eq!(count("A-0001–1001"), 1001);
        assert_eq!(count("A-0001–1002"), 2);
        // Decreasing, so not a range.
        assert_eq!(count("A-003-001"), 1);
        // A width no number needs must not reach the formatter.
        assert_eq!(count(&format!("A-{}1–2", "0".repeat(70_000))), 2);
    }

    #[test]
    fn one_group_may_name_two_owners() {
        assert_eq!(
            pointers("a (`a` § A, `billing` § B; `api`, API-001). Unpinned."),
            [
                expected("a", &["A"], &[]),
                expected("billing", &["B"], &[]),
                expected("api", &[], &["API-001"]),
            ]
        );
        assert_eq!(
            pointers("a (`a` § Fields, `b`, AUTH-001; `AUTH-002`, AUTH-003). Unpinned."),
            [expected(
                "a",
                &["Fields, b"],
                &["AUTH-001", "AUTH-002", "AUTH-003"]
            )]
        );
        assert_eq!(
            pointers("a (`a` § A; AUTH-001; `billing` § B; BILL-001). Unpinned."),
            [
                expected("a", &["A"], &["AUTH-001"]),
                expected("billing", &["B"], &["BILL-001"]),
            ]
        );
    }

    /// What each mention's spans cover in `content`, and the IDs it names.
    fn mentioned(content: &str) -> Vec<(String, Option<String>, Vec<String>)> {
        let lines: Vec<&str> = content.lines().collect();
        let text = |span: &Span| lines[span.line][span.bytes.clone()].to_owned();
        reliance_mentions(content)
            .iter()
            .map(|m| {
                let ids = m.spec_ref.ids.iter().map(ToString::to_string).collect();
                (text(&m.first), m.end.as_ref().map(text), ids)
            })
            .collect()
    }

    fn mention(
        first: &str,
        end: Option<&str>,
        ids: &[&str],
    ) -> (String, Option<String>, Vec<String>) {
        (
            first.to_owned(),
            end.map(str::to_owned),
            ids.iter().map(|s| (*s).to_owned()).collect(),
        )
    }

    // @spec CORE-046
    #[test]
    fn every_mention_leads_back_to_its_text_in_the_file() {
        let doc = "# é

## Relies on

- Ünicode (`a` § Sessions – café, *Aside AUTH-900*; AUTH-001 (see ISO-8601), `AUTH-002`,
  -020, and AUTH-030–032;
\tAUTH-040–AUTH-042 or -050-052). Unpinned.
* two (`b`, B-1; `c` § D, C-2), more (`d` § E; D-3 –
  5).
";
        let want = [
            mention("AUTH-001", None, &["AUTH-001"]),
            mention("AUTH-002", None, &["AUTH-002"]),
            mention("-020", None, &["AUTH-020"]),
            mention(
                "AUTH-030",
                Some("032"),
                &["AUTH-030", "AUTH-031", "AUTH-032"],
            ),
            mention(
                "AUTH-040",
                Some("AUTH-042"),
                &["AUTH-040", "AUTH-041", "AUTH-042"],
            ),
            mention("-050", Some("052"), &["AUTH-050", "AUTH-051", "AUTH-052"]),
            mention("B-1", None, &["B-1"]),
            mention("C-2", None, &["C-2"]),
            mention("D-3", Some("5"), &["D-3", "D-4", "D-5"]),
        ];
        assert_eq!(mentioned(doc), want);
        assert_eq!(mentioned(&doc.replace('\n', "\r\n")), want);

        let mentions = reliance_mentions(doc);
        let lines: Vec<usize> = mentions.iter().map(|m| m.first.line).collect();
        assert_eq!(lines, [4, 4, 5, 5, 6, 6, 7, 7, 7]);
        assert_eq!(mentions[8].end.as_ref().unwrap().line, 8);
        let short: Vec<bool> = mentions.iter().map(|m| m.short).collect();
        assert_eq!(
            short,
            [false, false, true, false, false, true, false, false, false]
        );
    }

    #[test]
    fn a_hyphenated_mention_keeps_both_readings() {
        let doc = "## Relies on\n\n- a (`a`; SITE-10-12). Unpinned.\n";
        assert_eq!(
            mentioned(doc),
            [mention(
                "SITE-10",
                Some("12"),
                &["SITE-10", "SITE-11", "SITE-12"]
            )]
        );
        let literal = &reliance_mentions(doc)[0].spec_ref.literal;
        assert_eq!(literal.as_ref().unwrap().as_str(), "SITE-10-12");
    }

    #[test]
    fn a_spec_ref_keeps_its_line_and_text() {
        let doc = "\u{feff}# é

## Relies on

- é (`a`; `AUTH-001`, -020,
  AUTH-030–032; `AUTH-040-042` (see AUTH-9), AUTH-050 –
  052 and AUTH-060–AUTH-062). Unpinned.
";
        let want = [
            (5, "AUTH-001"),
            (5, "-020"),
            (6, "AUTH-030–032"),
            (6, "AUTH-040-042"),
            (6, "AUTH-050 – 052"),
            (7, "AUTH-060–AUTH-062"),
        ]
        .map(|(line, text)| (line, text.to_owned()));
        let place = |r: &SpecRef| (r.line, r.written.clone());
        let mentions = reliance_mentions(doc);
        let in_mentions: Vec<_> = mentions.iter().map(|m| place(&m.spec_ref)).collect();
        assert_eq!(in_mentions, want);
        let refs = &entries(doc)[0].pointers[0].spec_refs;
        assert_eq!(refs.iter().map(place).collect::<Vec<_>>(), want);
    }

    #[test]
    fn a_short_form_after_a_numbered_prefix_is_one_id() {
        let doc = "## Relies on\n\n- a (`a`; A-10-5, -12, -13). Unpinned.\n";
        assert_eq!(
            mentioned(doc),
            [
                mention("A-10-5", None, &["A-10-5"]),
                mention("-12", None, &["A-10-12"]),
                mention("-13", None, &["A-10-13"]),
            ]
        );
    }

    #[test]
    fn a_byte_order_mark_moves_no_mention() {
        let doc = "\u{feff}## Relies on\n- a (`a`; AUTH-001). Unpinned.\n";
        assert_eq!(mentioned(doc), [mention("AUTH-001", None, &["AUTH-001"])]);
        assert_eq!(entries(doc).len(), 1);
    }

    // @spec CORE-050
    #[test]
    fn an_id_outside_a_pointers_list_is_not_a_mention() {
        for text in [
            "## Design\n\n- a (`a`; AUTH-001).\n",
            "## Relies on\n\nProse (`a`; AUTH-001).\n",
            "## Relies on\n\n- The AUTH-001 rule (AUTH-001). Unpinned: see AUTH-001.\n",
            "## Relies on\n\n- a (`a` § The AUTH-001 rule, *AUTH-001*; see AUTH-001).\n",
            "## Relies on\n\n```\n- a (`a`; AUTH-001).\n```\n",
            "## Relies on\n\n<!--\n- a (`a`; AUTH-001).\n-->\n",
        ] {
            assert_eq!(reliance_mentions(text), [], "{text}");
        }
    }

    #[test]
    fn every_pin_of_an_entry_is_read() {
        let entry = one(
            "a (`a` § A). Pinned by `x` and `y` in `t.rs` and `z` in `u.rs`. Pinned by \"w\" in `v.js`.",
        );
        let pins: Vec<(&str, Vec<&str>)> = entry
            .pins
            .iter()
            .map(|p| {
                (
                    p.path.as_str(),
                    p.tests.iter().map(String::as_str).collect(),
                )
            })
            .collect();
        assert_eq!(
            pins,
            [
                ("t.rs", vec!["x", "y"]),
                ("u.rs", vec!["z"]),
                ("v.js", vec!["w"]),
            ]
        );
    }

    // @spec CORE-042
    #[test]
    fn a_heading_or_test_called_pinned_does_not_state_a_pin() {
        assert!(!one("a (`a` § Pinned versions).").states_pin);
        assert!(!one("a, as `unpinned` says (`a` § A).").states_pin);
        assert!(one("a (`a` § Pinned versions). unpinned").states_pin);
        assert!(one("a (`a` § A) (unpinned).").states_pin);
        assert!(one("a (`a` § A; unpinned).").states_pin);
        let inside = one("a (`a` § A; AUTH-001; pinned by `x` in `t.rs`).");
        assert!(inside.states_pin);
        assert_eq!(inside.pins.len(), 1);
    }

    // @spec CORE-044
    #[test]
    fn links_and_none_are_not_entries() {
        for bullet in [
            "See [the HLD](../x.md).",
            "None (this node stands alone).",
            "*None* (yet).",
            "an unclosed (`a` § B",
        ] {
            let doc = format!("## Relies on\n\n- {bullet}\n");
            assert_eq!(entries(&doc), [], "{bullet}");
        }
        assert_eq!(
            one("None of it moves (`a` § B). Unpinned.").pointers.len(),
            1
        );
    }

    #[test]
    fn sections_and_bullets_are_read_as_markdown_does() {
        let lines = |doc: &str| entries(doc).iter().map(|e| e.line).collect::<Vec<_>>();
        assert_eq!(lines("Relies on\n---------\n\n- a (`a` § B)\n"), [4]);
        assert_eq!(
            lines("## Relies on ##\n\n- a (`a` § B)\n\nOther\n-----\n\n- b (`a` § B)\n"),
            [3]
        );
        assert_eq!(
            lines("## Relies on\n\n- a (`a` § B)\n\n# Next\n\n- b (`a` § B)\n"),
            [3]
        );
        assert_eq!(
            lines(
                "## Relies on\n\n  - a (`a` § B)\n    - nested (`a` § B)\n  - b (`a` § B)\n- c (`a` § B)\n"
            ),
            [3, 5, 6]
        );
        let crlf = entries("## Relies on\r\n\r\n- a (`a`\r\n  § B). Unpinned.\r\n");
        assert_eq!(crlf[0].line, 3);
        assert_eq!(crlf[0].text, "a (`a` § B). Unpinned.");
    }
}
