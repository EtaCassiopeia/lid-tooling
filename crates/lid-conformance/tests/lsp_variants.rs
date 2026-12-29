//! `lid-lsp` must answer the same on a project and on a variant of it: blank
//! lines added to an unsaved buffer, or the root opened through a symlink.
//!
//! The answers to compare with come from the server itself, on the plain
//! project with its saved text. `lid_conformance::variant` says how each part
//! of them must look in the variant.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use lid_conformance::generate::{GenProject, Layout, arb_layout, arb_project, write_project_in};
use lid_conformance::model::Model;
use lid_conformance::surfaces::lsp::Session;
use lid_conformance::variant::{
    Buffer, Pick, Place, Texts, View, apply_edit, arb_buffers, buffers, parse_places,
};
use proptest::prelude::*;
use serde_json::{Value, json};

/// An ID no generated project uses, longer than those it does.
const NEW_ID: &str = "RENAMED-LONGER-001";

fn config() -> ProptestConfig {
    let cases = std::env::var("LID_SURFACE_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(24);
    ProptestConfig {
        // A server that never answers costs its whole timeout in every
        // shrinking step.
        max_shrink_time: 60_000,
        ..ProptestConfig::with_cases(cases)
    }
}

/// Where an ID is, in the saved text: 0-based line, and column.
struct Mention {
    id: String,
    rel: String,
    line: usize,
    column: usize,
}

struct Project {
    _dir: tempfile::TempDir,
    root: PathBuf,
    texts: Texts,
    buffers: BTreeMap<String, Buffer>,
    /// One mention in an open file of each ID that has one.
    asked: Vec<Mention>,
}

impl Project {
    /// `None` when the project has no spec ID to ask about.
    fn write(project: &GenProject, layout: Layout, picks: &[Pick]) -> Option<Self> {
        let dir = tempfile::tempdir().unwrap();
        // Resolved, because the temp dir is behind a symlink on macOS.
        let root = dir.path().canonicalize().unwrap().join("project");
        write_project_in(&root, project, layout);
        let mut texts = Texts::new();
        read_texts(&root, "", &mut texts);

        let model = Model::load(&root);
        let specs = model.spec_files.iter().flat_map(|f| &f.specs);
        let mentions: Vec<Mention> = specs
            .map(|s| (&s.id, &s.file, s.line))
            .chain(model.citations.iter().map(|c| (&c.id, &c.file, c.line)))
            .map(|(id, rel, line)| Mention {
                id: id.clone(),
                rel: rel.clone(),
                line: line - 1,
                column: column_of(id, texts[rel].lines().nth(line - 1).unwrap()),
            })
            .collect();
        let files: BTreeSet<&str> = mentions.iter().map(|m| m.rel.as_str()).collect();
        if files.is_empty() {
            return None;
        }
        let buffers = buffers(picks, &files.into_iter().collect::<Vec<_>>(), &texts);
        let mut seen = BTreeSet::new();
        let asked = mentions
            .into_iter()
            .filter(|m| buffers.contains_key(&m.rel) && seen.insert(m.id.clone()))
            .collect();
        Some(Self {
            _dir: dir,
            root,
            texts,
            buffers,
            asked,
        })
    }

    /// The project through `root`, with its files open and saved.
    fn view<'a>(&'a self, root: &'a Path) -> View<'a> {
        View {
            root,
            resolved_root: &self.root,
            buffers: &self.buffers,
            edited: false,
        }
    }

    fn open(&self, view: &View) -> Session {
        let mut lsp = Session::start(view.root);
        for rel in self.buffers.keys() {
            lsp.open(&view.uri(rel), &self.texts[rel]);
        }
        lsp
    }

    /// Adds the blank lines to the open files of `lsp`.
    fn edit<'a>(&self, lsp: &mut Session, view: View<'a>) -> View<'a> {
        let view = View {
            edited: true,
            ..view
        };
        let texts = view.texts(&self.texts);
        for rel in self.buffers.keys() {
            lsp.change(&view.uri(rel), &texts[rel]);
        }
        view
    }

    fn references(&self, lsp: &mut Session, view: &View) -> Vec<Vec<Place>> {
        self.ask(
            lsp,
            view,
            "textDocument/references",
            &json!({"context": {"includeDeclaration": true}}),
        )
        .iter()
        .map(parse_places)
        .collect()
    }

    /// The text of every file by URI, after each rename.
    fn renames(&self, lsp: &mut Session, view: &View) -> Result<Vec<Texts>, String> {
        let texts = view.by_uri(&view.texts(&self.texts));
        let edits = self.ask(
            lsp,
            view,
            "textDocument/rename",
            &json!({"newName": NEW_ID}),
        );
        self.asked
            .iter()
            .zip(&edits)
            .map(|(m, edit)| apply_edit(edit, &texts).map_err(|e| format!("{}: {e}", m.id)))
            .collect()
    }

    /// The answers to `method`, one for each ID asked about.
    fn ask(&self, lsp: &mut Session, view: &View, method: &str, params: &Value) -> Vec<Value> {
        self.asked
            .iter()
            .map(|m| {
                let mut params = params.clone();
                params["textDocument"] = json!({"uri": view.uri(&m.rel)});
                params["position"] =
                    json!({"line": view.line(&m.rel, m.line), "character": m.column});
                lsp.request(method, &params)
            })
            .collect()
    }

    /// The references on the plain project, by path, which a variant must
    /// repeat.
    fn plain_references(&self, lsp: &mut Session, view: &View) -> Vec<Vec<Place>> {
        let mut answers = self.references(lsp, view);
        for place in answers.iter_mut().flatten() {
            place.file = self.rel(view, &place.file);
        }
        // Two empty answers are equal too.
        for (m, places) in self.asked.iter().zip(&answers) {
            let own = |p: &Place| (&p.file, p.line, p.column) == (&m.rel, m.line, m.column);
            assert!(places.iter().any(own), "{}: {places:?}", m.id);
        }
        answers
    }

    /// The texts after each rename on the plain project, by path, which a
    /// variant must repeat.
    fn plain_renames(&self, lsp: &mut Session, view: &View) -> Vec<Texts> {
        let answers = self.renames(lsp, view).unwrap();
        self.asked
            .iter()
            .zip(answers)
            .map(|(m, by_uri)| {
                let renamed: Texts = self
                    .texts
                    .keys()
                    .map(|rel| (rel.clone(), by_uri[&view.uri(rel)].clone()))
                    .collect();
                let line = renamed[&m.rel].lines().nth(m.line).unwrap();
                assert!(line[m.column..].starts_with(NEW_ID), "{}: {line}", m.id);
                renamed
            })
            .collect()
    }

    fn check_references(
        &self,
        plain: &[Vec<Place>],
        lsp: &mut Session,
        view: &View,
    ) -> Result<(), TestCaseError> {
        let answers = self.references(lsp, view);
        for ((m, expected), actual) in self.asked.iter().zip(plain).zip(answers) {
            prop_assert_eq!(view.places(expected), actual, "references to {}", m.id);
        }
        Ok(())
    }

    fn check_renames(
        &self,
        plain: &[Texts],
        lsp: &mut Session,
        view: &View,
    ) -> Result<(), TestCaseError> {
        let answers = self.renames(lsp, view).map_err(TestCaseError::fail)?;
        for ((m, expected), actual) in self.asked.iter().zip(plain).zip(answers) {
            let expected = view.by_uri(&view.texts(expected));
            prop_assert_eq!(expected, actual, "rename of {}", m.id);
        }
        Ok(())
    }

    /// The path of the file `uri` names in `view`.
    fn rel(&self, view: &View, uri: &str) -> String {
        let mut rels = self.texts.keys();
        rels.find(|rel| view.uri(rel) == uri)
            .unwrap_or_else(|| panic!("not a file of the project: {uri}"))
            .clone()
    }
}

fn read_texts(root: &Path, below: &str, texts: &mut Texts) {
    for entry in std::fs::read_dir(root.join(below)).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        let rel = if below.is_empty() {
            name
        } else {
            format!("{below}/{name}")
        };
        if entry.file_type().unwrap().is_dir() {
            read_texts(root, &rel, texts);
        } else {
            texts.insert(rel, std::fs::read_to_string(entry.path()).unwrap());
        }
    }
}

/// The column of `id` in `line`, not as a part of a longer ID.
fn column_of(id: &str, line: &str) -> usize {
    let in_id = |c: char| c.is_ascii_alphanumeric() || c == '-';
    let (column, _) = line
        .match_indices(id)
        .find(|(at, _)| !line[..*at].ends_with(in_id) && !line[at + id.len()..].starts_with(in_id))
        .unwrap_or_else(|| panic!("no {id} in {line}"));
    // The byte column is then the UTF-16 column that LSP counts.
    assert!(line[..column].is_ascii(), "{line}");
    column
}

proptest! {
    #![proptest_config(config())]

    // @spec XS-016
    #[test]
    fn unsaved_lines_do_not_change_a_rename(
        project in arb_project(), layout in arb_layout(), picks in arb_buffers()
    ) {
        let Some(project) = Project::write(&project, layout, &picks) else {
            return Err(TestCaseError::reject("no spec ID to ask about"));
        };
        let saved = project.view(&project.root);
        let mut lsp = project.open(&saved);
        let renames = project.plain_renames(&mut lsp, &saved);
        let edited = project.edit(&mut lsp, saved);
        project.check_renames(&renames, &mut lsp, &edited)?;
    }

    // @spec XS-017
    #[test]
    fn references_follow_unsaved_lines(
        project in arb_project(), layout in arb_layout(), picks in arb_buffers()
    ) {
        let Some(project) = Project::write(&project, layout, &picks) else {
            return Err(TestCaseError::reject("no spec ID to ask about"));
        };
        let saved = project.view(&project.root);
        let mut lsp = project.open(&saved);
        let references = project.plain_references(&mut lsp, &saved);
        let edited = project.edit(&mut lsp, saved);
        project.check_references(&references, &mut lsp, &edited)?;
    }
}

#[cfg(unix)]
proptest! {
    #![proptest_config(config())]

    // @spec XS-018
    #[test]
    fn a_linked_root_changes_only_the_uris(
        project in arb_project(), layout in arb_layout(), picks in arb_buffers()
    ) {
        let Some(project) = Project::write(&project, layout, &picks) else {
            return Err(TestCaseError::reject("no spec ID to ask about"));
        };
        let plain = project.view(&project.root);
        let mut lsp = project.open(&plain);
        let references = project.plain_references(&mut lsp, &plain);
        let renames = project.plain_renames(&mut lsp, &plain);

        let link = project.root.with_file_name("link");
        std::os::unix::fs::symlink(&project.root, &link).unwrap();
        let saved = project.view(&link);
        let mut lsp = project.open(&saved);
        project.check_references(&references, &mut lsp, &saved)?;
        project.check_renames(&renames, &mut lsp, &saved)?;
        let edited = project.edit(&mut lsp, saved);
        project.check_references(&references, &mut lsp, &edited)?;
        project.check_renames(&renames, &mut lsp, &edited)?;
    }
}
