//! `lid-lsp` must answer the same on a project and on a variant of it: blank
//! lines added to an unsaved buffer, a root opened through a symlink or with
//! another escaping, a linked file, a file open under two URIs.
//!
//! The answers to compare with come from the server itself, on the plain
//! project with its saved text. `lid_conformance::variant` says how each part
//! of them must look in the variant.
//!
//! The diagnostics are compared with those of the first check, when no file
//! is open.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use lid_conformance::generate::{
    GenProject, Layout, POOL, arb_layout, arb_project, spec_id, write_project_in,
};
use lid_conformance::model::{Model, SpecFile};
use lid_conformance::surfaces::cli;
use lid_conformance::surfaces::lsp::{Session, uri};
use lid_conformance::variant::{
    Buffers, Picks, Reliance, Texts, View, apply_edit, arb_picks, arb_reliance, buffers, findings,
    one_buffer, reliance_section, unordered,
};
use proptest::prelude::*;
use proptest::sample::Index;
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

/// A request. It is sent to each variant with the URI and position it has
/// there.
struct Question<'a> {
    method: &'static str,
    /// The file it is asked from. A request about the whole project has none.
    rel: Option<&'a str>,
    at: Option<&'a Mention>,
}

struct Project {
    _dir: tempfile::TempDir,
    root: PathBuf,
    texts: Texts,
    buffers: Buffers,
    /// One mention of each ID in each open file.
    asked: Vec<Mention>,
    /// The IDs of all specs.
    defined: BTreeSet<String>,
    spec_files: BTreeSet<String>,
    /// Those of them that define a spec.
    with_specs: BTreeSet<String>,
}

impl Project {
    /// `None` when the project has no spec ID to ask about.
    fn write(
        project: &GenProject,
        layout: Layout,
        reliance: &[Reliance],
        picks: &Picks,
    ) -> Option<Self> {
        let (dir, root) = temp_root();
        write_project_in(&root, project, layout);
        let model = Model::load(&root);
        let reliant = add_reliance(&root, &model.design_docs, reliance);
        let mut texts = Texts::new();
        read_texts(&root, "", &mut texts);

        let specs = || model.spec_files.iter().flat_map(|f| &f.specs);
        let mut mentions: Vec<Mention> = specs()
            .map(|s| (&s.id, &s.file, s.line))
            .chain(model.citations.iter().map(|c| (&c.id, &c.file, c.line)))
            .map(|(id, rel, line)| mention(id, rel, line - 1, &texts))
            .collect();
        for (rel, id) in &reliant {
            let named = |line: &str| line.starts_with("- it (") && line.contains(id.as_str());
            let line = texts[rel].lines().position(named).unwrap();
            mentions.push(mention(id, rel, line, &texts));
        }
        if mentions.is_empty() {
            return None;
        }
        let mut files: BTreeSet<&str> = mentions.iter().map(|m| m.rel.as_str()).collect();
        files.extend(
            texts
                .keys()
                .filter(|rel| rel.starts_with("docs/"))
                .map(String::as_str),
        );
        let cited: Vec<(&str, &str)> = specs()
            .flat_map(|s| {
                let citations = model.citations.iter().filter(|c| c.id == s.id);
                citations.map(|c| (s.file.as_str(), c.file.as_str()))
            })
            .collect();
        let buffers = buffers(
            picks,
            &files.into_iter().collect::<Vec<_>>(),
            &cited,
            &texts,
        );
        let defined = specs().map(|s| s.id.clone()).collect();
        let with_specs = specs().map(|s| s.file.clone()).collect();
        let mut seen = BTreeSet::new();
        let asked = mentions
            .into_iter()
            .filter(|m| buffers.contains_key(&m.rel) && seen.insert((m.id.clone(), m.rel.clone())))
            .collect();
        Some(Self {
            _dir: dir,
            root,
            texts,
            buffers,
            asked,
            defined,
            with_specs,
            spec_files: model.spec_files.into_iter().map(|f| f.rel).collect(),
        })
    }

    /// The project through `root`, with its files open and saved.
    fn view(&self, root: &Path) -> View {
        View::new(root, &self.buffers)
    }

    fn open(&self, view: &View) -> Session {
        let mut lsp = Session::start(&view.client_root);
        for rel in self.buffers.keys() {
            lsp.open(&view.uri(rel), &self.texts[rel]);
        }
        lsp
    }

    /// Adds the blank lines to the open files of `lsp`.
    fn edit(&self, lsp: &mut Session, view: View) -> View {
        let view = view.edited(&self.buffers, |_| true);
        let texts = view.texts(&self.texts);
        for rel in self.buffers.keys() {
            lsp.change(&view.uri(rel), &texts[rel]);
        }
        view
    }

    /// Everything to ask that has a place in its answer, but for the renames.
    fn questions(&self) -> Vec<Question<'_>> {
        let mut out = vec![Question {
            method: "workspace/symbol",
            rel: None,
            at: None,
        }];
        for m in &self.asked {
            out.extend(
                [
                    "textDocument/references",
                    "textDocument/definition",
                    "textDocument/hover",
                    "textDocument/completion",
                ]
                .map(|method| Question {
                    method,
                    rel: Some(&m.rel),
                    at: Some(m),
                }),
            );
        }
        for rel in self.buffers.keys() {
            out.extend(
                [
                    "textDocument/codeLens",
                    "textDocument/documentLink",
                    "textDocument/documentSymbol",
                ]
                .map(|method| Question {
                    method,
                    rel: Some(rel),
                    at: None,
                }),
            );
        }
        out
    }

    /// The answers of the plain project, which a variant must repeat.
    fn plain_answers(&self, lsp: &mut Session, view: &View) -> Vec<Value> {
        let questions = self.questions();
        let answers = questions.iter().map(|q| {
            let answer = send(lsp, view, q, &json!({}));
            self.check_says_something(view, q, &answer);
            answer
        });
        answers.collect()
    }

    /// Two empty answers are equal too.
    fn check_says_something(&self, view: &View, q: &Question, answer: &Value) {
        let empty = answer.as_array().is_none_or(Vec::is_empty);
        let ok = match (q.rel, q.at) {
            (Some(_), Some(m)) => {
                let defined = self.defined.contains(&m.id);
                match q.method {
                    "textDocument/references" => {
                        let start = json!({"line": m.line, "character": m.column});
                        let own = |l: &Value| {
                            l["uri"] == view.uri(&m.rel) && l["range"]["start"] == start
                        };
                        answer.as_array().unwrap().iter().any(own)
                    }
                    "textDocument/hover" => answer.is_null() != defined,
                    // There is nowhere to go to from the definition itself.
                    "textDocument/definition" => {
                        answer.is_null() != (defined && !self.spec_files.contains(&m.rel))
                    }
                    _ => {
                        let line = self.texts[&m.rel].lines().nth(m.line).unwrap();
                        !empty || self.defined.is_empty() || !line.contains("@spec ")
                    }
                }
            }
            (Some(rel), None) => {
                let index = rel == "docs/arrows/index.yaml";
                let expected = match q.method {
                    "textDocument/documentLink" => rel.starts_with("docs/arrows/"),
                    "textDocument/documentSymbol" if index => true,
                    _ => self.with_specs.contains(rel),
                };
                empty != expected
            }
            (None, _) => {
                let symbols = answer.as_array().unwrap().iter();
                let names: BTreeSet<&str> = symbols.map(|s| s["name"].as_str().unwrap()).collect();
                names.iter().eq(self.defined.iter())
            }
        };
        assert!(ok, "{} in {:?}: {answer}", q.method, q.rel);
    }

    /// Asks from each file as `view_from` it.
    fn check_answers_from<'v>(
        &self,
        plain: &[Value],
        lsp: &mut Session,
        view_from: impl Fn(Option<&str>) -> &'v View,
    ) -> Result<(), TestCaseError> {
        let plain_view = self.view(&self.root);
        for (q, answer) in self.questions().iter().zip(plain) {
            let view = view_from(q.rel);
            let expected = view.answer(&plain_view, q.method, q.rel.unwrap_or_default(), answer);
            let actual = unordered(send(lsp, view, q, &json!({})));
            let id = q.at.map(|m| &m.id);
            prop_assert_eq!(expected, actual, "{} of {:?} in {:?}", q.method, id, q.rel);
        }
        Ok(())
    }

    /// Everything the plain project was asked, the same from every file.
    fn check(&self, plain: &Plain, lsp: &mut Session, view: &View) -> Result<(), TestCaseError> {
        self.check_from(plain, lsp, |_| view)
    }

    fn check_from<'v>(
        &self,
        plain: &Plain,
        lsp: &mut Session,
        view_from: impl Fn(Option<&str>) -> &'v View + Copy,
    ) -> Result<(), TestCaseError> {
        self.check_answers_from(&plain.answers, lsp, view_from)?;
        self.check_renames_from(&plain.renames, lsp, view_from)
    }

    fn plain(&self) -> Plain {
        let view = self.view(&self.root);
        let mut lsp = self.open(&view);
        Plain {
            answers: self.plain_answers(&mut lsp, &view),
            renames: self.plain_renames(&mut lsp, &view),
        }
    }

    /// Each rename on the plain project, which a variant must repeat: the
    /// answer, and the texts by path once it is applied.
    fn plain_renames(&self, lsp: &mut Session, view: &View) -> Vec<(Value, Texts)> {
        let saved = view.by_uri(&self.texts);
        let renamed = |m: &Mention, answer: Value| {
            let by_uri = apply_edit(&answer, &saved).unwrap();
            let rels = self.texts.keys();
            let texts: Texts = rels
                .map(|rel| (rel.clone(), by_uri[&view.uri(rel)].clone()))
                .collect();
            let line = texts[&m.rel].lines().nth(m.line).unwrap();
            assert!(line[m.column..].starts_with(NEW_ID), "{}: {line}", m.id);
            (answer, texts)
        };
        let asked = self.asked.iter();
        asked.map(|m| renamed(m, rename(lsp, view, m))).collect()
    }

    fn check_renames_from<'v>(
        &self,
        plain: &[(Value, Texts)],
        lsp: &mut Session,
        view_from: impl Fn(Option<&str>) -> &'v View,
    ) -> Result<(), TestCaseError> {
        let plain_view = self.view(&self.root);
        for (m, (edit, renamed)) in self.asked.iter().zip(plain) {
            let view = view_from(Some(&m.rel));
            let actual = rename(lsp, view, m);
            let applied = apply_edit(&actual, &view.by_uri(&view.texts(&self.texts)))
                .map_err(|e| TestCaseError::fail(format!("rename of {}: {e}", m.id)))?;
            let expected = view.by_uri(&view.texts(renamed));
            prop_assert_eq!(expected, applied, "text after the rename of {}", m.id);
            let expected = view.answer(&plain_view, RENAME, &m.rel, edit);
            prop_assert_eq!(expected, unordered(actual), "rename of {}", m.id);
        }
        Ok(())
    }
}

/// The answers on the plain project, which a variant must repeat.
struct Plain {
    answers: Vec<Value>,
    renames: Vec<(Value, Texts)>,
}

const RENAME: &str = "textDocument/rename";

fn rename(lsp: &mut Session, view: &View, m: &Mention) -> Value {
    let question = Question {
        method: RENAME,
        rel: Some(&m.rel),
        at: Some(m),
    };
    send(lsp, view, &question, &json!({"newName": NEW_ID}))
}

/// A new project folder, with an `@` in its name, which a client may escape in
/// a URI. Resolved, because the temp dir is behind a symlink
/// on macOS.
fn temp_root() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("pro@ject");
    (dir, root)
}

fn mention(id: &str, rel: &str, line: usize, texts: &Texts) -> Mention {
    Mention {
        id: id.to_owned(),
        rel: rel.to_owned(),
        line,
        column: column_of(id, texts[rel].lines().nth(line).unwrap()),
    }
}

/// Appends the entries of `reliance` to the design docs. Returns each doc
/// with each ID it then names.
fn add_reliance(root: &Path, docs: &[String], reliance: &[Reliance]) -> Vec<(String, String)> {
    let mut by_doc: BTreeMap<&String, Vec<&BTreeSet<(usize, u16)>>> = BTreeMap::new();
    if !docs.is_empty() {
        for (doc, ids) in reliance {
            by_doc.entry(doc.get(docs)).or_default().push(ids);
        }
    }
    let mut named = Vec::new();
    for (rel, entries) in by_doc {
        let path = root.join(rel);
        let mut text = std::fs::read_to_string(&path).unwrap();
        text.push_str(&reliance_section(entries.iter().copied()));
        std::fs::write(path, text).unwrap();
        for &(pool, number) in entries.into_iter().flatten() {
            named.push((rel.clone(), spec_id(pool, number)));
        }
    }
    named
}

fn send(lsp: &mut Session, view: &View, q: &Question, params: &Value) -> Value {
    let mut params = params.clone();
    match q.rel {
        Some(rel) => params["textDocument"] = json!({"uri": view.uri(rel)}),
        None => params["query"] = json!(""),
    }
    if let Some(m) = q.at {
        params["position"] = json!({"line": view.line(&m.rel, m.line), "character": m.column});
    }
    if q.method == "textDocument/references" {
        params["context"] = json!({"includeDeclaration": true});
    }
    lsp.request(q.method, &params)
}

/// The root, and a link to it. Making a link needs a privilege on Windows, so
/// there is none there.
#[cfg(unix)]
fn spellings(root: &Path) -> Vec<PathBuf> {
    let link = root.with_file_name("link");
    std::os::unix::fs::symlink(root, &link).unwrap();
    vec![root.to_path_buf(), link]
}

#[cfg(not(unix))]
fn spellings(root: &Path) -> Vec<PathBuf> {
    vec![root.to_path_buf()]
}

/// A spec line whose ID is still to be typed.
const NEW_LINE: &str = "- [ ] **";

const COMPLETION: &str = "textDocument/completion";

/// The completion on a [`NEW_LINE`] at the end of the open file `rel`, whose
/// saved text has `lines` lines.
fn next_id(lsp: &mut Session, view: &View, rel: &str, lines: usize) -> Value {
    lsp.request(
        COMPLETION,
        &json!({"textDocument": {"uri": view.uri(rel)},
            "position": {"line": view.line(rel, lines), "character": NEW_LINE.len()}}),
    )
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
        project in arb_project(), layout in arb_layout(), reliance in arb_reliance(),
        picks in arb_picks()
    ) {
        let Some(project) = Project::write(&project, layout, &reliance, &picks) else {
            return Err(TestCaseError::reject("no spec ID to ask about"));
        };
        let saved = project.view(&project.root);
        let mut lsp = project.open(&saved);
        let renames = project.plain_renames(&mut lsp, &saved);
        let edited = project.edit(&mut lsp, saved);
        project.check_renames_from(&renames, &mut lsp, |_| &edited)?;
    }

    // @spec XS-017, XS-022
    #[test]
    fn answers_follow_unsaved_lines(
        project in arb_project(), layout in arb_layout(), reliance in arb_reliance(),
        picks in arb_picks()
    ) {
        let Some(project) = Project::write(&project, layout, &reliance, &picks) else {
            return Err(TestCaseError::reject("no spec ID to ask about"));
        };
        let saved = project.view(&project.root);
        let mut lsp = project.open(&saved);
        let answers = project.plain_answers(&mut lsp, &saved);
        let edited = project.edit(&mut lsp, saved);
        project.check_answers_from(&answers, &mut lsp, |_| &edited)?;
    }

    // @spec XS-022, XS-023
    #[test]
    fn the_next_id_does_not_depend_on_unsaved_lines_or_the_root(
        project in arb_project(), layout in arb_layout(), file in any::<Index>(),
        picks in arb_picks()
    ) {
        let (_dir, root) = temp_root();
        write_project_in(&root, &project, layout);
        let model = Model::load(&root);
        let file = file.get(&model.spec_files);
        let rel = file.rel.as_str();
        let path = root.join(rel);
        let saved = std::fs::read_to_string(&path).unwrap();
        let lines = saved.lines().count();
        let typed = format!("{saved}{NEW_LINE}\n");
        let buffers = one_buffer(&picks, rel, &saved);
        let plain = View::new(&root, &buffers);

        std::fs::write(&path, &typed).unwrap();
        let mut lsp = Session::start(&uri(&root));
        lsp.open(&plain.uri(rel), &typed);
        let answer = next_id(&mut lsp, &plain, rel, lines);
        prop_assert!(!answer.is_null() || file.declared.is_none(), "no ID for {rel}");

        std::fs::write(&path, &saved).unwrap();
        for spelled in &spellings(&root) {
            let view = View::linked(spelled, &root, &buffers).edited(&buffers, |_| true);
            let mut lsp = Session::start(&view.client_root);
            lsp.open(&view.uri(rel), &saved);
            let texts = view.texts(&Texts::from([(rel.to_owned(), typed.clone())]));
            lsp.change(&view.uri(rel), &texts[rel]);
            let actual = next_id(&mut lsp, &view, rel, lines);
            prop_assert_eq!(view.answer(&plain, COMPLETION, rel, &answer), actual, "{} in {:?}", rel, spelled);
        }
    }

    // @spec XS-024, XS-030
    #[test]
    fn the_next_id_is_the_one_of_lidc(project in arb_project(), layout in arb_layout()) {
        let (_dir, root) = temp_root();
        write_project_in(&root, &project, layout);
        let model = Model::load(&root);
        let view = View::new(&root, &BTreeMap::new());
        let mut lsp = Session::start(&uri(&root));
        let mut opened = BTreeSet::new();
        for segment in &model.segments {
            let out = cli::run(&["--root", root.to_str().unwrap(), "--json", "next-id", segment]);
            if !out.status.success() {
                let message = String::from_utf8_lossy(&out.stdout);
                // The ID would belong to another file: the editor offers none.
                let refused = |f: &&SpecFile| {
                    message.contains(&format!("the next ID for {} would be ", f.rel))
                };
                if let Some(file) = model.spec_files.iter().find(refused) {
                    prop_assert!(file.declared.is_none(), "{segment}: {out:?}");
                    if opened.insert(file.rel.clone()) {
                        let saved = std::fs::read_to_string(root.join(&file.rel)).unwrap();
                        lsp.open(&view.uri(&file.rel), &format!("{saved}{NEW_LINE}\n"));
                        let answer = next_id(&mut lsp, &view, &file.rel, saved.lines().count());
                        prop_assert!(answer[0]["label"].is_null(), "{}: {answer}", file.rel);
                    }
                    continue;
                }
                prop_assert!(message.contains("no usable spec prefix"), "{segment}: {out:?}");
                let def = POOL.iter().find(|def| def.id == segment).unwrap();
                let mut files = model.listed.get(segment).cloned().unwrap_or_default();
                files.push(def.specs_rel_in(layout));
                let mut of_segment = model.spec_files.iter().filter(|f| files.contains(&f.rel));
                let unnamed = |rel: &str| !rel.ends_with("-specs.md");
                prop_assert!(
                    of_segment.any(|f| f.declared.is_none() && f.specs.is_empty() && unnamed(&f.rel)),
                    "{segment}: {out:?}"
                );
                continue;
            }
            let lidc: Value = serde_json::from_slice(&out.stdout).unwrap();
            // An arrow doc of the flat layout can list another segment's file.
            let rel = lidc["file"].as_str().unwrap();
            if !opened.insert(rel.to_owned()) {
                continue;
            }
            let saved = std::fs::read_to_string(root.join(rel)).unwrap();
            lsp.open(&view.uri(rel), &format!("{saved}{NEW_LINE}\n"));
            let answer = next_id(&mut lsp, &view, rel, saved.lines().count());
            prop_assert_eq!(&answer[0]["label"], &lidc["spec_id"], "{}", rel);
        }
    }

    // @spec XS-025
    #[test]
    fn an_escaped_root_changes_only_the_uris(
        project in arb_project(), layout in arb_layout(), reliance in arb_reliance(),
        picks in arb_picks()
    ) {
        let Some(project) = Project::write(&project, layout, &reliance, &picks) else {
            return Err(TestCaseError::reject("no spec ID to ask about"));
        };
        let plain = project.plain();
        let saved = project.view(&project.root).escaped();
        let mut lsp = project.open(&saved);
        project.check(&plain, &mut lsp, &saved)?;
        let edited = project.edit(&mut lsp, saved);
        project.check(&plain, &mut lsp, &edited)?;
    }
}

const INDEX: &str = "docs/arrows/index.yaml";

/// What the server publishes for the plain project, where no file is open.
/// `None` when it finds nothing.
fn plain_findings(project: &Project) -> Option<HashMap<String, Vec<Value>>> {
    let lsp = Session::start(&uri(&project.root));
    let published = lsp.diagnostics().clone();
    published
        .values()
        .any(|f| !f.is_empty())
        .then_some(published)
}

proptest! {
    #![proptest_config(config())]

    // @spec XS-028
    #[test]
    fn diagnostics_follow_an_open_an_edit_and_a_close(
        project in arb_project(), layout in arb_layout(), picks in arb_picks(),
        found in any::<Index>(), linked_index in any::<bool>()
    ) {
        let Some(mut project) = Project::write(&project, layout, &[], &picks) else {
            return Err(TestCaseError::reject("no spec ID to ask about"));
        };
        let Some(published) = plain_findings(&project) else {
            return Err(TestCaseError::reject("no findings"));
        };
        let plain = project.view(&project.root);
        let found_in = |rel: &&String| {
            published.get(&plain.uri(rel)).is_some_and(|found| !found.is_empty())
        };
        let with_findings: Vec<&String> = project.texts.keys().filter(found_in).collect();
        let mut opened = vec![found.get(&with_findings).as_str()];
        if linked_index && link_index(&project.root) {
            opened.push(INDEX);
        }
        for rel in opened {
            let buffer = one_buffer(&picks, rel, &project.texts[rel]);
            project.buffers.extend(buffer);
        }

        for root in &spellings(&project.root) {
            let saved = project.view(root);
            let mut lsp = Session::start(&saved.client_root);
            let started = lsp.diagnostics().clone();
            let expected = saved.diagnostics(&plain, &published);
            prop_assert_eq!(&expected, &findings(&started), "start");
            for rel in project.buffers.keys() {
                lsp.open(&saved.uri(rel), &project.texts[rel]);
            }
            prop_assert_eq!(&expected, &findings(lsp.diagnostics()), "open");
            let edited = project.edit(&mut lsp, saved);
            let expected = edited.diagnostics(&plain, &published);
            prop_assert_eq!(expected, findings(lsp.diagnostics()), "edit");
            for rel in project.buffers.keys() {
                let uri = edited.uri(rel);
                lsp.close(&uri, &uri);
            }
            let mut closed = lsp.diagnostics().clone();
            closed.retain(|uri, found| started.contains_key(uri) || !found.is_empty());
            prop_assert_eq!(started, closed, "close");
        }
    }
}

/// Moves the index away and links to it. Whether it did: see [`spellings`].
#[cfg(unix)]
fn link_index(root: &Path) -> bool {
    let target = root.join("shared-index.yaml");
    std::fs::rename(root.join(INDEX), &target).unwrap();
    std::os::unix::fs::symlink(target, root.join(INDEX)).unwrap();
    true
}

#[cfg(not(unix))]
fn link_index(_root: &Path) -> bool {
    false
}

#[cfg(unix)]
proptest! {
    #![proptest_config(config())]

    // For XS-029, which is open.
    #[test]
    #[ignore = "gap: #311"]
    fn a_file_opened_by_another_path_has_its_findings_once(
        project in arb_project(), layout in arb_layout(), picks in arb_picks(),
        found in any::<Index>()
    ) {
        let Some(mut project) = Project::write(&project, layout, &[], &picks) else {
            return Err(TestCaseError::reject("no spec ID to ask about"));
        };
        let Some(published) = plain_findings(&project) else {
            return Err(TestCaseError::reject("no findings"));
        };
        let plain = project.view(&project.root);
        let found_in = |rel: &&String| {
            published.get(&plain.uri(rel)).is_some_and(|found| !found.is_empty())
        };
        let with_findings: Vec<&String> = project.texts.keys().filter(found_in).collect();
        let rel = found.get(&with_findings).as_str();
        project.buffers = one_buffer(&picks, rel, &project.texts[rel]);

        let link = &spellings(&project.root)[1];
        let closed = project.view(link);
        let open = closed.clone().opened_as(rel, &project.root.join(rel));
        let mut lsp = Session::start(&closed.client_root);
        lsp.open(&open.uri(rel), &project.texts[rel]);
        let expected = open.diagnostics(&plain, &published);
        prop_assert_eq!(expected, findings(lsp.diagnostics()), "open");
        lsp.close(&open.uri(rel), &closed.uri(rel));
        let expected = closed.diagnostics(&plain, &published);
        prop_assert_eq!(expected, findings(lsp.diagnostics()), "close");
    }
}

#[cfg(unix)]
proptest! {
    #![proptest_config(config())]

    // @spec XS-018, XS-023
    #[test]
    fn a_linked_root_changes_only_the_uris(
        project in arb_project(), layout in arb_layout(), reliance in arb_reliance(),
        picks in arb_picks()
    ) {
        let Some(project) = Project::write(&project, layout, &reliance, &picks) else {
            return Err(TestCaseError::reject("no spec ID to ask about"));
        };
        let plain = project.plain();
        let roots = spellings(&project.root);
        let saved = View::linked(&roots[1], &project.root, &project.buffers);
        let mut lsp = project.open(&saved);
        project.check(&plain, &mut lsp, &saved)?;
        let edited = project.edit(&mut lsp, saved);
        project.check(&plain, &mut lsp, &edited)?;
    }

    // @spec XS-026
    #[test]
    fn a_linked_file_answers_as_a_plain_one(
        project in arb_project(), layout in arb_layout(), reliance in arb_reliance(),
        picks in arb_picks(), linked in any::<Index>(), folder in any::<bool>(),
        renamed in any::<bool>()
    ) {
        let Some(project) = Project::write(&project, layout, &reliance, &picks) else {
            return Err(TestCaseError::reject("no spec ID to ask about"));
        };
        let docs: Vec<&String> =
            project.buffers.keys().filter(|rel| rel.starts_with("docs/")).collect();
        if docs.is_empty() {
            return Err(TestCaseError::reject("no document is open"));
        }
        let plain = project.plain();

        let mut link = Path::new(linked.get(&docs));
        if folder && link.starts_with("docs/intent") {
            link = link.parent().unwrap();
        }
        let mut target = project.root.join("shared").join(link.file_name().unwrap());
        if renamed {
            target.set_file_name("linked");
            if let Some(extension) = link.extension() {
                target.set_extension(extension);
            }
        }
        std::fs::create_dir(project.root.join("shared")).unwrap();
        std::fs::rename(project.root.join(link), &target).unwrap();
        std::os::unix::fs::symlink(&target, project.root.join(link)).unwrap();

        let by_link = project.view(&project.root);
        let by_target = by_link.clone().opened_by_target(link.to_str().unwrap(), &target);
        for saved in [by_link, by_target] {
            let mut lsp = project.open(&saved);
            project.check(&plain, &mut lsp, &saved)?;
            let edited = project.edit(&mut lsp, saved);
            project.check(&plain, &mut lsp, &edited)?;
        }
    }

    // @spec XS-027
    #[test]
    fn a_file_open_under_two_uris_answers_from_the_one_asked(
        project in arb_project(), layout in arb_layout(), reliance in arb_reliance(),
        picks in arb_picks(), twice in any::<Index>(), edit_first in any::<bool>()
    ) {
        let Some(project) = Project::write(&project, layout, &reliance, &picks) else {
            return Err(TestCaseError::reject("no spec ID to ask about"));
        };
        let plain = project.plain();
        let files: Vec<&String> = project.buffers.keys().collect();
        let rel = twice.get(&files).as_str();

        let link = &spellings(&project.root)[1];
        let view = View::linked(link, &project.root, &project.buffers);
        let mut views = [link, &project.root].map(|root| view.clone().opened_as(rel, &root.join(rel)));
        let mut lsp = project.open(&views[0]);
        lsp.open(&views[1].uri(rel), &project.texts[rel]);

        for edited in [false, true] {
            if edited {
                let view = &mut views[usize::from(!edit_first)];
                *view = view.clone().edited(&project.buffers, |open| open == rel);
                lsp.change(&view.uri(rel), &view.texts(&project.texts)[rel]);
            }
            let [first, second] = &views;
            prop_assert!(first.uri(rel) < second.uri(rel));
            for own in [first, second] {
                // Another file has no buffer to prefer, and gets the first by URI.
                let view_from = |from: Option<&str>| if from == Some(rel) { own } else { first };
                project.check_from(&plain, &mut lsp, view_from)?;
            }
        }
    }
}
