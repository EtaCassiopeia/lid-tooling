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

use std::collections::BTreeMap;
use std::sync::LazyLock;

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use regex::Regex;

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

/// The entries of every `## Relies on` section in `content`: its top-level
/// bullets that name something in parentheses, each with its continuation
/// lines. Other bullets, such as `- None.`, state no reliance.
pub(super) fn entries(content: &str) -> Vec<RelianceEntry> {
    bullets(content)
        .into_iter()
        .filter_map(|(line, text)| entry(line, text))
        .collect()
}

/// Each top-level bullet of the section as its 1-based line and joined text.
fn bullets(content: &str) -> Vec<(usize, String)> {
    let hidden = hidden_lines(content);
    let headings = headings(content);
    let mut out: Vec<(usize, String)> = Vec::new();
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
            out.push((idx + 1, item.trim().to_owned()));
            bullet = Some(indent);
        } else if bullet.is_some() && (line.starts_with([' ', '\t']) || !after_blank) {
            if let Some((_, joined)) = out.last_mut() {
                joined.push(' ');
                joined.push_str(line.trim());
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

fn entry(line: usize, text: String) -> Option<RelianceEntry> {
    let mut pointers = Vec::new();
    // The entry's own words: a heading may be named "pinned".
    let mut prose = text.clone();
    let groups = parentheticals(&text);
    for group in &groups {
        let found = group_pointers(group);
        if !found.is_empty() {
            prose = prose.replacen(group, &take_headings(group).1, 1);
        }
        pointers.extend(found);
    }
    if groups.is_empty() || (pointers.is_empty() && NONE.is_match(&text)) {
        return None;
    }
    let pins: Vec<Pin> = PINS
        .captures_iter(&text)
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
        line,
        text,
        pointers,
        pins,
        states_pin,
    })
}

/// The inside of each outermost balanced `(…)` in `text`. Parentheses in
/// code spans and link targets do not count.
fn parentheticals(text: &str) -> Vec<&str> {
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
                    out.push(&text[start..i]);
                }
            }
            _ => {}
        }
    }
    out
}

/// The pointers in one parenthetical, usually a single one.
fn group_pointers(inner: &str) -> Vec<ReliancePointer> {
    let mut out = Vec::new();
    let mut start = 0;
    for next in NEXT_OWNER
        .captures_iter(inner)
        .filter_map(|c| c.name("comma").or_else(|| c.name("semicolon")))
    {
        let one = inner[start..next.start()].trim_end();
        out.extend(pointer(one.trim_end_matches([',', ';'])));
        start = next.start();
    }
    out.extend(pointer(&inner[start..]));
    out
}

/// Read `` `owner` § Heading; ABC-001 ``. `None` when the text does not
/// start with a code span that a heading or a spec ID follows: it names an
/// owner outside the project, or is an aside.
fn pointer(inner: &str) -> Option<ReliancePointer> {
    let (owner, rest) = inner.trim_start().strip_prefix('`')?.split_once('`')?;
    let rest = rest.trim_start();
    if !rest.starts_with(['§', ',', ';']) {
        return None;
    }
    let (headings, others) = take_headings(rest);
    let spec_refs = spec_refs(&others);
    if headings.is_empty() && spec_refs.is_empty() {
        return None;
    }
    Some(ReliancePointer {
        owner: owner.trim().to_owned(),
        headings,
        spec_refs,
    })
}

/// The headings `text` names after `§`, and what is left without them.
fn take_headings(text: &str) -> (Vec<String>, String) {
    let mut headings = Vec::new();
    let mut others = String::new();
    let mut tail = text;
    while let Some((before, after)) = tail.split_once('§') {
        others.push_str(before);
        others.push(';');
        let end = HEADING_END.find(after).map_or(after.len(), |m| m.start());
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

/// The items of the list `text` that are spec IDs or ranges of them.
fn spec_refs(text: &str) -> Vec<SpecRef> {
    let mut out = Vec::new();
    let mut last_prefix: Option<String> = None;
    for item in LIST_SEPARATOR.split(&ASIDE.replace_all(text, "")) {
        let Some(c) = SPEC_REF.captures(item.trim()) else {
            continue;
        };
        let first = if let Some(id) = c.name("id") {
            id.as_str().to_owned()
        } else if let (Some(prefix), Some(short)) = (&last_prefix, c.name("short")) {
            format!("{prefix}-{}", short.as_str())
        } else {
            continue;
        };
        // The ID pattern takes `A-001-003` whole; it may be a range.
        let (written, first, end) = match (c.name("end"), split_hyphen_range(&first)) {
            (Some(end), _) => (None, first, Some(end.as_str().to_owned())),
            (None, Some((start, end))) => (Some(first), start, Some(end)),
            (None, None) => (None, first, None),
        };
        let Ok(first_id) = SpecId::parse(&first) else {
            continue;
        };
        last_prefix = first_id.prefix().map(str::to_owned);
        let ids = end.map_or_else(|| vec![first_id.clone()], |end| range(&first_id, &end));
        out.push(SpecRef {
            literal: written.and_then(|w| SpecId::parse(&w).ok()),
            ids,
        });
    }
    out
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
