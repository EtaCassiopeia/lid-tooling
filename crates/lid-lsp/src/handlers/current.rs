//! Specs and citations on the lines they have now: those of the open buffer,
//! else those of the last load. Closed files are not read, because a change on
//! disk reloads the project.
//!
//! The load decides which files count, as for references: an ID that is new to
//! an open file is found there once the file is saved.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::Path;

use super::files::ProjectFiles;
use lid_core::model::{SpecCitation, SpecFile, SpecLine};
use lid_core::parse::markdown::parse_spec_file;
use lid_core::parse::source::find_citations_in_text;
use lid_core::{LidRepo, SpecId};

/// The specs in `file`.
pub(crate) fn spec_lines<'a>(files: &ProjectFiles<'_>, file: &'a SpecFile) -> Cow<'a, [SpecLine]> {
    match files.buffer(&file.path) {
        Some(text) => Cow::Owned(parse_spec_file(text, &file.path).specs),
        None => Cow::Borrowed(&file.specs),
    }
}

/// The citations of the last load that are `wanted`. For an open file, all
/// the places in its buffer that cite an ID it cited then.
pub(crate) fn citations<'a>(
    repo: &'a LidRepo,
    files: &ProjectFiles<'_>,
    wanted: impl Fn(&SpecCitation) -> bool,
) -> Vec<Cow<'a, SpecCitation>> {
    let mut buffers = HashMap::new();
    let mut listed = HashSet::new();
    let mut found = Vec::new();
    for loaded in repo.citations.iter().filter(|c| wanted(c)) {
        let buffer = buffers.entry(&loaded.file).or_insert_with(|| {
            let text = files.buffer(&loaded.file)?;
            Some(find_citations_in_text(&loaded.file, text))
        });
        match buffer {
            None => found.push(Cow::Borrowed(loaded)),
            Some(in_buffer) if listed.insert((&loaded.file, &loaded.id)) => {
                let same_id = in_buffer.iter().filter(|c| c.id == loaded.id);
                found.extend(same_id.map(|c| {
                    Cow::Owned(SpecCitation {
                        line: c.line + 1,
                        ..loaded.clone()
                    })
                }));
            }
            Some(_) => {}
        }
    }
    found
}

/// The IDs cited in the file at `path` and their lines, sorted: in `text`, or
/// at the last load when there is none.
pub(crate) fn citation_lines(
    repo: &LidRepo,
    path: &Path,
    text: Option<&str>,
) -> Vec<(SpecId, usize)> {
    let mut lines: Vec<_> = match text {
        Some(text) => find_citations_in_text(path, text)
            .into_iter()
            .map(|c| (c.id, c.line + 1))
            .collect(),
        None => (repo.citations.iter())
            .filter(|c| c.file == path)
            .map(|c| (c.id.clone(), c.line))
            .collect(),
    };
    lines.sort();
    lines
}
