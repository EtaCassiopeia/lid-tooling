//! End-to-end: rename, references, go to definition and the "Add spec" quick
//! fix read the buffer of an open file, and answer with its URI, however the
//! client spells the path.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tower_lsp::lsp_types::Url;

const TIMEOUT: Duration = Duration::from_secs(30);

const SPECS: &str = "- [ ] **AUTH-001**: log in.\n";
const SOURCE: &str = "// @spec AUTH-001\n";
const DESIGN: &str = "## Relies on\n\n- a (`auth`; AUTH-001). Unpinned.\n";

const SPECS_PATH: &str = "docs/intent/auth/auth-specs.md";
const SOURCE_PATH: &str = "src/a.rs";
const DESIGN_PATH: &str = "docs/intent/page/page-design.md";

fn uri(path: &Path) -> String {
    Url::from_file_path(path).unwrap().to_string()
}

fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// A project at `root` with one spec, cited in a source file and relied on by
/// a design doc.
fn project(root: &Path) {
    write(
        root,
        "docs/arrows/index.yaml",
        "schema_version: 2\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n",
    );
    write(root, "docs/arrows/auth.md", "# auth\n");
    write(root, SPECS_PATH, SPECS);
    write(root, SOURCE_PATH, SOURCE);
    write(root, DESIGN_PATH, DESIGN);
}

fn temp() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = fs::canonicalize(dir.path()).unwrap();
    (dir, path)
}

/// A temp folder with a project in it, and a symlink to the project's root.
#[cfg(unix)]
fn aliased_project() -> (tempfile::TempDir, PathBuf) {
    let (dir, top) = temp();
    let (real, alias) = (top.join("real"), top.join("alias"));
    project(&real);
    std::os::unix::fs::symlink(&real, &alias).unwrap();
    (dir, alias)
}

/// Makes `link` of the project at `root` a symlink to its file `target`.
#[cfg(unix)]
fn link(root: &Path, target: &str, link: &str) {
    let link = root.join(link);
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    let _ = fs::remove_file(&link);
    std::os::unix::fs::symlink(root.join(target), link).unwrap();
}

/// `text` as a buffer with an unsaved line above it.
fn unsaved(text: &str) -> String {
    format!("\n{text}")
}

fn read_message(reader: &mut impl BufRead) -> Option<Value> {
    let mut length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        if line == "\r\n" {
            break;
        }
        if let Some(value) = line.strip_prefix("Content-Length:") {
            length = value.trim().parse().ok()?;
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

/// One edit: line, start and end column, new text.
type Edit = (u64, u64, u64, String);

/// A range in one line of a file: URI, line, start and end column.
type Place = (String, u64, u64, u64);

struct Session {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Value>,
    next_id: u64,
    /// Code lens refreshes seen while waiting for answers.
    refreshes: usize,
}

impl Session {
    /// A server on the workspace at `root`, as the client spells it.
    fn start(root: &Path) -> Self {
        Self::start_with(root, &json!({}))
    }

    fn start_with(root: &Path, capabilities: &Value) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_lid-lsp"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn lid-lsp");
        let stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            while let Some(msg) = read_message(&mut stdout) {
                if tx.send(msg).is_err() {
                    break;
                }
            }
        });
        let mut s = Self {
            child,
            stdin,
            rx,
            next_id: 0,
            refreshes: 0,
        };
        s.request(
            "initialize",
            &json!({"capabilities": capabilities, "rootUri": uri(root)}),
        );
        s.send(&json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}));
        s
    }

    fn send(&mut self, msg: &Value) {
        let body = msg.to_string();
        write!(self.stdin, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        self.stdin.flush().unwrap();
    }

    /// The result of `method`.
    fn request(&mut self, method: &str, params: &Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let msg = self.rx.recv_timeout(left).expect(method);
            if msg["method"] == "workspace/codeLens/refresh" {
                self.refreshes += 1;
            }
            if msg["id"] == id && msg.get("method").is_none() {
                assert!(msg.get("error").is_none(), "{method}: {msg}");
                return msg["result"].clone();
            }
        }
    }

    fn open(&mut self, uri: &str, text: &str) {
        self.send(
            &json!({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {"textDocument":
            {"uri": uri, "languageId": "x", "version": 1, "text": text}}}),
        );
    }

    /// The edits that rename the ID at `(line, 12)` of `uri` to `new`.
    fn rename(&mut self, uri: &str, line: u32, new: &str) -> BTreeMap<String, Vec<Edit>> {
        let result = self.request(
            "textDocument/rename",
            &json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": 12},
                "newName": new}),
        );
        let edit = |e: &Value| {
            let (start, end) = (&e["range"]["start"], &e["range"]["end"]);
            assert_eq!(start["line"], end["line"]);
            (
                start["line"].as_u64().unwrap(),
                start["character"].as_u64().unwrap(),
                end["character"].as_u64().unwrap(),
                e["newText"].as_str().unwrap().to_owned(),
            )
        };
        result["changes"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(uri, edits)| {
                let edits = edits.as_array().unwrap().iter().map(edit).collect();
                (uri.clone(), edits)
            })
            .collect()
    }

    /// The references to the ID at `(line, 12)` of `uri`, sorted.
    fn references(&mut self, uri: &str, line: u32) -> Vec<Place> {
        let result = self.request(
            "textDocument/references",
            &json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": 12},
                "context": {"includeDeclaration": true}}),
        );
        let mut found: Vec<_> = result
            .as_array()
            .unwrap()
            .iter()
            .map(|l| {
                let (start, end) = (&l["range"]["start"], &l["range"]["end"]);
                assert_eq!(start["line"], end["line"], "{l}");
                (
                    l["uri"].as_str().unwrap().to_owned(),
                    start["line"].as_u64().unwrap(),
                    start["character"].as_u64().unwrap(),
                    end["character"].as_u64().unwrap(),
                )
            })
            .collect();
        found.sort();
        found
    }

    /// The URI and range the ID at `(line, 12)` of `uri` is defined at.
    fn definition(&mut self, uri: &str, line: u32) -> Value {
        self.request(
            "textDocument/definition",
            &json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": 12}}),
        )
    }

    /// Name, URI and line of each spec that matches `query`.
    fn symbols(&mut self, query: &str) -> Vec<(String, String, u64)> {
        self.request("workspace/symbol", &json!({"query": query}))
            .as_array()
            .unwrap()
            .iter()
            .map(|s| {
                (
                    s["name"].as_str().unwrap().to_owned(),
                    s["location"]["uri"].as_str().unwrap().to_owned(),
                    s["location"]["range"]["start"]["line"].as_u64().unwrap(),
                )
            })
            .collect()
    }

    /// The quick fixes for the undefined AUTH-009 cited on line 0 of `uri`:
    /// title, edited URIs and whether it is the preferred one.
    #[cfg(unix)]
    fn add_spec_fixes(&mut self, uri: &str) -> Vec<(String, Vec<String>, bool)> {
        let range = json!({"start": {"line": 0, "character": 9},
            "end": {"line": 0, "character": 17}});
        let result = self.request(
            "textDocument/codeAction",
            &json!({"textDocument": {"uri": uri}, "range": range, "context": {"diagnostics": [
                {"range": range, "source": "lid-lsp", "code": "reverse-orphan", "message": ""}
            ]}}),
        );
        result
            .as_array()
            .unwrap()
            .iter()
            .map(|a| {
                let changes = a["edit"]["changes"].as_object().unwrap();
                (
                    a["title"].as_str().unwrap().to_owned(),
                    changes.keys().cloned().collect(),
                    a["isPreferred"] == true,
                )
            })
            .collect()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The rename to AUTH-101 of the eight-column ID at column `start` of `line`.
fn renamed(line: u64, start: u64) -> Vec<Edit> {
    vec![(line, start, start + 8, "AUTH-101".to_owned())]
}

/// Applies `changes` to the files on disk, one URI after the other.
#[cfg(unix)]
fn apply_to_disk(changes: &BTreeMap<String, Vec<Edit>>) {
    for (uri, edits) in changes {
        let path = Url::parse(uri).unwrap().to_file_path().unwrap();
        let mut lines: Vec<String> = fs::read_to_string(&path)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        for (line, start, end, text) in edits {
            let index = |n: &u64| usize::try_from(*n).unwrap();
            lines[index(line)].replace_range(index(start)..index(end), text);
        }
        fs::write(path, lines.join("\n") + "\n").unwrap();
    }
}

// @spec CORE-055
#[cfg(unix)]
#[test]
fn rename_through_a_symlinked_root_edits_the_open_buffers() {
    let (_dir, alias) = aliased_project();
    let at = |rel: &str| uri(&alias.join(rel));
    let mut s = Session::start(&alias);
    s.open(&at(SPECS_PATH), &unsaved(SPECS));
    s.open(&at(SOURCE_PATH), &unsaved(SOURCE));
    let expected = BTreeMap::from([
        (at(SPECS_PATH), renamed(1, 8)),
        (at(SOURCE_PATH), renamed(1, 9)),
        // Closed, so read from disk.
        (at(DESIGN_PATH), renamed(2, 13)),
    ]);
    assert_eq!(s.rename(&at(SPECS_PATH), 1, "AUTH-101"), expected);
    assert_eq!(s.rename(&at(SOURCE_PATH), 1, "AUTH-101"), expected);
}

// @spec CORE-055
#[cfg(unix)]
#[test]
fn rename_edits_the_buffer_of_a_linked_file_under_the_path_it_was_opened_by() {
    let (_dir, root) = temp();
    project(&root);
    write(&root, "docs/shared/auth.md", SPECS);
    link(&root, "docs/shared/auth.md", SPECS_PATH);
    for opened in ["docs/shared/auth.md", SPECS_PATH] {
        let mut s = Session::start(&root);
        let opened = uri(&root.join(opened));
        s.open(&opened, &unsaved(SPECS));
        let edits = s.rename(&opened, 1, "AUTH-101");
        assert_eq!(
            edits,
            BTreeMap::from([
                (opened, renamed(1, 8)),
                (uri(&root.join(SOURCE_PATH)), renamed(0, 9)),
                (uri(&root.join(DESIGN_PATH)), renamed(2, 13)),
            ])
        );
    }
}

// @spec CORE-055
#[test]
fn rename_keeps_the_escaping_of_the_clients_uri() {
    let (_dir, top) = temp();
    let root = top.join("@scope");
    project(&root);
    let mut s = Session::start(&root);
    let escaped = uri(&root.join(SPECS_PATH)).replace('@', "%40");
    assert!(escaped.contains("%40scope"), "{escaped}");
    s.open(&escaped, &unsaved(SPECS));
    let edits = s.rename(&escaped, 1, "AUTH-101");
    assert_eq!(edits.get(&escaped), Some(&renamed(1, 8)), "{edits:?}");
    assert_eq!(edits.len(), 3, "{edits:?}");
}

/// A project that loads its spec file and its design doc under two paths.
#[cfg(unix)]
fn project_with_both_loaded() -> (tempfile::TempDir, PathBuf) {
    let (dir, root) = temp();
    project(&root);
    link(&root, SPECS_PATH, "docs/intent/login/login-specs.md");
    link(&root, DESIGN_PATH, "docs/intent/copy/copy-design.md");
    (dir, root)
}

// @spec CORE-055
#[cfg(unix)]
#[test]
fn a_file_loaded_under_two_paths_is_edited_and_listed_once() {
    let (_dir, root) = project_with_both_loaded();
    let source = uri(&root.join(SOURCE_PATH));
    let mut s = Session::start(&root);
    s.open(&source, SOURCE);

    let found = s.references(&source, 0);
    assert_eq!(found.len(), 3, "{found:?}");

    let changes = s.rename(&source, 0, "AUTHENTICATION-001");
    assert_eq!(changes.len(), 3, "{changes:?}");
    apply_to_disk(&changes);
    for (rel, before) in [
        (SPECS_PATH, SPECS),
        (SOURCE_PATH, SOURCE),
        (DESIGN_PATH, DESIGN),
    ] {
        assert_eq!(
            fs::read_to_string(root.join(rel)).unwrap(),
            before.replace("AUTH-001", "AUTHENTICATION-001"),
            "{rel}"
        );
    }
}

// @spec CORE-055
#[cfg(unix)]
#[test]
fn of_two_buffers_of_one_file_the_one_asked_from_is_edited() {
    let (_dir, root) = project_with_both_loaded();
    let paths = [SPECS_PATH, "docs/intent/login/login-specs.md"].map(|p| uri(&root.join(p)));
    let mut s = Session::start(&root);
    for path in &paths {
        s.open(path, &unsaved(SPECS));
    }
    for (asked, other) in [(&paths[0], &paths[1]), (&paths[1], &paths[0])] {
        let edits = s.rename(asked, 1, "AUTH-101");
        assert_eq!(edits.get(asked), Some(&renamed(1, 8)), "{edits:?}");
        assert!(!edits.contains_key(other), "{edits:?}");
    }
}

// @spec CORE-055
#[cfg(unix)]
#[test]
fn of_two_buffers_of_one_file_the_one_under_the_loaded_path_is_edited() {
    let (_dir, root) = temp();
    project(&root);
    // Sorts before the link, so the order of the URIs does not decide.
    write(&root, "docs/a/auth.md", SPECS);
    link(&root, "docs/a/auth.md", SPECS_PATH);
    let target = uri(&root.join("docs/a/auth.md"));
    let loaded = uri(&root.join(SPECS_PATH));
    let source = uri(&root.join(SOURCE_PATH));
    let mut s = Session::start(&root);
    s.open(&target, SPECS);
    s.open(&loaded, &unsaved(SPECS));
    s.open(&source, SOURCE);
    let edits = s.rename(&source, 0, "AUTH-101");
    assert_eq!(edits.get(&loaded), Some(&renamed(1, 8)), "{edits:?}");
    assert!(!edits.contains_key(&target), "{edits:?}");
}

// @spec CORE-055
#[cfg(unix)]
#[test]
fn references_through_a_symlinked_root_use_the_clients_uris() {
    let (_dir, alias) = aliased_project();
    let at = |rel: &str| uri(&alias.join(rel));
    let mut s = Session::start(&alias);
    s.open(&at(SOURCE_PATH), SOURCE);
    let expected = sorted(vec![
        (at(SPECS_PATH), 0, 8, 16),
        (at(SOURCE_PATH), 0, 9, 17),
        (at(DESIGN_PATH), 2, 13, 21),
    ]);
    assert_eq!(s.references(&at(SOURCE_PATH), 0), expected);
    assert_eq!(s.definition(&at(SOURCE_PATH), 0)["uri"], at(SPECS_PATH));
}

// @spec CORE-055
#[cfg(unix)]
#[test]
fn add_spec_reads_the_open_spec_buffer_through_a_symlinked_root() {
    let (_dir, alias) = aliased_project();
    let at = |rel: &str| uri(&alias.join(rel));
    let mut s = Session::start(&alias);
    s.open(&at(SOURCE_PATH), "// @spec AUTH-009\n");
    assert_eq!(
        s.add_spec_fixes(&at(SOURCE_PATH)),
        [(
            format!("Add AUTH-009 to {SPECS_PATH}"),
            vec![at(SPECS_PATH)],
            true
        )]
    );
    // Applied to the buffer and not saved: it must not be offered again.
    s.open(
        &at(SPECS_PATH),
        &format!("{SPECS}- [ ] **AUTH-009**: new.\n"),
    );
    assert_eq!(s.add_spec_fixes(&at(SOURCE_PATH)), []);
}

// @spec CORE-055
#[cfg(unix)]
#[test]
fn add_spec_is_offered_once_for_a_file_loaded_under_two_paths() {
    let (_dir, root) = project_with_both_loaded();
    // Without it each path would infer its own prefix.
    write(
        &root,
        SPECS_PATH,
        &format!("---\nprefix: AUTH\n---\n{SPECS}"),
    );
    let source = uri(&root.join(SOURCE_PATH));
    let mut s = Session::start(&root);
    s.open(&source, "// @spec AUTH-009\n");
    let fixes = s.add_spec_fixes(&source);
    assert_eq!(fixes.len(), 1, "{fixes:?}");
    assert!(fixes[0].2, "the only one is preferred: {fixes:?}");
}

// @spec CORE-055
#[test]
fn an_old_revision_open_in_a_diff_is_not_the_file() {
    let (_dir, root) = temp();
    project(&root);
    let file = uri(&root.join(SPECS_PATH));
    let source = uri(&root.join(SOURCE_PATH));
    let mut s = Session::start(&root);
    s.open(&file.replace("file:", "diff:"), &unsaved(SPECS));
    s.open(&source, SOURCE);
    let edits = s.rename(&source, 0, "AUTH-101");
    assert_eq!(edits.get(&file), Some(&renamed(0, 8)), "{edits:?}");
    assert_eq!(edits.len(), 3, "{edits:?}");
}

// @spec CORE-055
#[cfg(unix)]
#[test]
fn a_source_file_is_edited_under_its_real_path_rather_than_a_link() {
    let (_dir, root) = temp();
    project(&root);
    // Sorts before `src/a.rs`, so the order of the URIs does not decide.
    link(&root, SOURCE_PATH, "src/0.rs");
    let (real, linked) = (uri(&root.join(SOURCE_PATH)), uri(&root.join("src/0.rs")));
    let specs = uri(&root.join(SPECS_PATH));
    let mut s = Session::start(&root);
    for path in [&real, &linked] {
        s.open(path, &unsaved(SOURCE));
    }
    s.open(&specs, SPECS);
    let edits = s.rename(&specs, 0, "AUTH-101");
    assert_eq!(edits.get(&real), Some(&renamed(1, 9)), "{edits:?}");
    assert!(!edits.contains_key(&linked), "{edits:?}");
}

/// A project and the URIs of its spec file, source file and design doc.
fn project_uris() -> (tempfile::TempDir, PathBuf, [String; 3]) {
    let (dir, root) = temp();
    project(&root);
    let uris = [SPECS_PATH, SOURCE_PATH, DESIGN_PATH].map(|p| uri(&root.join(p)));
    (dir, root, uris)
}

fn sorted(mut places: Vec<Place>) -> Vec<Place> {
    places.sort();
    places
}

// @spec CORE-059
#[test]
fn a_spec_moved_by_an_unsaved_line_is_found_on_its_new_line() {
    let (_dir, root, [specs, source, design]) = project_uris();
    let mut s = Session::start(&root);
    s.open(&source, SOURCE);
    s.open(&specs, &unsaved(SPECS));
    assert_eq!(
        s.references(&source, 0),
        sorted(vec![
            (specs.clone(), 1, 8, 16),
            (source.clone(), 0, 9, 17),
            (design, 2, 13, 21),
        ])
    );
    assert_eq!(
        s.definition(&source, 0),
        json!({"uri": specs, "range": {"start": {"line": 1, "character": 0},
            "end": {"line": 2, "character": 0}}})
    );
}

// @spec CORE-059
#[test]
fn citations_moved_by_an_unsaved_line_are_each_listed_once() {
    let (_dir, root, [specs, source, design]) = project_uris();
    let text = "// @spec AUTH-001\nfn a() {}\n// @spec AUTH-001\n";
    write(&root, SOURCE_PATH, text);
    let mut s = Session::start(&root);
    s.open(&source, &unsaved(text));
    assert_eq!(
        s.references(&source, 1),
        sorted(vec![
            (specs, 0, 8, 16),
            (source.clone(), 1, 9, 17),
            (source.clone(), 3, 9, 17),
            (design, 2, 13, 21),
        ])
    );
}

// @spec CORE-059
#[test]
fn a_citation_removed_from_the_buffer_is_not_listed() {
    let (_dir, root, [specs, source, design]) = project_uris();
    let mut s = Session::start(&root);
    s.open(&specs, SPECS);
    s.open(&source, "fn a() {}\n");
    assert_eq!(
        s.references(&specs, 0),
        sorted(vec![(specs.clone(), 0, 8, 16), (design, 2, 13, 21)])
    );
}

// @spec CORE-059
#[test]
fn a_spec_removed_from_the_buffer_has_no_definition() {
    let (_dir, root, [specs, source, design]) = project_uris();
    let mut s = Session::start(&root);
    s.open(&source, SOURCE);
    s.open(&specs, "# Auth\n");
    assert_eq!(s.definition(&source, 0), Value::Null);
    assert_eq!(
        s.references(&source, 0),
        sorted(vec![(source.clone(), 0, 9, 17), (design, 2, 13, 21)])
    );
}

/// The project opened through a symlink that is in another folder than the
/// project: every answer names the files as the client does.
#[cfg(unix)]
mod symlinked {
    use super::*;

    const INDEX_PATH: &str = "docs/arrows/index.yaml";
    const ARROW_PATH: &str = "docs/arrows/auth.md";
    const LLD_PATH: &str = "docs/intent/auth/auth-design.md";
    const DECISION_PATH: &str = "docs/intent/auth/decisions/tokens.md";
    const LOGIN_PATH: &str = "docs/intent/login/login-specs.md";

    /// The project at `<top>/a/b/real`, opened as `<top>/alias`.
    fn far_alias() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let (dir, top) = temp();
        let (real, alias) = (top.join("a/b/real"), top.join("alias"));
        project(&real);
        std::os::unix::fs::symlink(&real, &alias).unwrap();
        (dir, top, alias)
    }

    impl Session {
        /// The URIs the first code lens of `uri` opens.
        fn lens_uris(&mut self, uri: &str) -> Vec<String> {
            let lenses = self.request(
                "textDocument/codeLens",
                &json!({"textDocument": {"uri": uri}}),
            );
            lenses[0]["command"]["arguments"][2]
                .as_array()
                .unwrap()
                .iter()
                .map(|l| l["uri"].as_str().unwrap().to_owned())
                .collect()
        }

        /// The targets of the document links in `uri`.
        fn links(&mut self, uri: &str) -> Vec<String> {
            self.request(
                "textDocument/documentLink",
                &json!({"textDocument": {"uri": uri}}),
            )
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["target"].as_str().unwrap().to_owned())
            .collect()
        }

        /// The URI of the related location on `line` in the next diagnostics
        /// published for `uri` that have one there.
        fn related(&mut self, uri: &str, line: u64) -> String {
            let deadline = Instant::now() + TIMEOUT;
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                let msg = self.rx.recv_timeout(left).expect("related location");
                if msg["method"] != "textDocument/publishDiagnostics" || msg["params"]["uri"] != uri
                {
                    continue;
                }
                let found = msg["params"]["diagnostics"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|d| d["relatedInformation"].as_array())
                    .flatten()
                    .map(|r| &r["location"])
                    .find(|l| l["range"]["start"]["line"] == line);
                if let Some(location) = found {
                    return location["uri"].as_str().unwrap().to_owned();
                }
            }
        }
    }

    // @spec CORE-060
    #[test]
    fn definition_symbols_and_lenses_use_the_clients_root() {
        for cited_file_open in [false, true] {
            let (_dir, _top, alias) = far_alias();
            let at = |rel: &str| uri(&alias.join(rel));
            let mut s = Session::start(&alias);
            s.open(&at(SPECS_PATH), SPECS);
            if cited_file_open {
                s.open(&at(SOURCE_PATH), SOURCE);
            }
            assert_eq!(s.lens_uris(&at(SPECS_PATH)), [at(SOURCE_PATH)]);
            assert_eq!(s.symbols(""), [("AUTH-001".to_owned(), at(SPECS_PATH), 0)]);
            s.open(&at("src/new.rs"), SOURCE);
            assert_eq!(s.definition(&at("src/new.rs"), 0)["uri"], at(SPECS_PATH));
        }
    }

    // @spec CORE-060
    #[test]
    fn document_links_use_the_clients_root() {
        let (_dir, top, alias) = far_alias();
        let at = |rel: &str| uri(&alias.join(rel));
        // Next to the real root and not next to the alias.
        write(&top, "a/b/outside.md", "# outside\n");
        let mut s = Session::start(&alias);
        s.open(
            &at(INDEX_PATH),
            "schema_version: 2\narrows:\n  auth:\n    detail: auth.md\n  up:\n    detail: ../intent/auth/auth-specs.md\n  out:\n    detail: ../../../outside.md\n",
        );
        assert_eq!(
            s.links(&at(INDEX_PATH)),
            [
                at(ARROW_PATH),
                at(SPECS_PATH),
                uri(&top.join("a/b/outside.md"))
            ]
        );
        s.open(
            &at(ARROW_PATH),
            "# auth\n\n## References\n\n### EARS\n- docs/intent/auth/auth-specs.md\n\n### Code\n- src/a.rs\n",
        );
        assert_eq!(s.links(&at(ARROW_PATH)), [at(SPECS_PATH), at(SOURCE_PATH)]);
    }

    // @spec CORE-060
    #[test]
    fn related_locations_use_the_clients_root() {
        let (_dir, _top, alias) = far_alias();
        // The ID is defined a second time here.
        write(&alias, LOGIN_PATH, SPECS);
        let at = |rel: &str| uri(&alias.join(rel));
        let mut s = Session::start(&alias);
        assert_eq!(s.related(&at(LOGIN_PATH), 0), at(SPECS_PATH));
        s.open(&at(LOGIN_PATH), SPECS);
        assert_eq!(s.related(&at(LOGIN_PATH), 0), at(SPECS_PATH));
        write(&alias, SPECS_PATH, &unsaved(SPECS));
        s.send(
            &json!({"jsonrpc": "2.0", "method": "textDocument/didSave", "params":
            {"textDocument": {"uri": at(SPECS_PATH)}}}),
        );
        assert_eq!(s.related(&at(LOGIN_PATH), 1), at(SPECS_PATH));
        s.send(
            &json!({"jsonrpc": "2.0", "method": "textDocument/didClose", "params":
            {"textDocument": {"uri": at(LOGIN_PATH)}}}),
        );
        assert_eq!(s.related(&at(LOGIN_PATH), 1), at(SPECS_PATH));
    }

    // @spec CORE-060
    #[test]
    fn graph_paths_use_the_clients_root() {
        let (_dir, _top, alias) = far_alias();
        write(&alias, LLD_PATH, "# auth\n");
        write(&alias, DECISION_PATH, "# tokens\n");
        let mut s = Session::start(&alias);
        let graph = s.request("lid/graph", &json!({}));
        let node = &graph["nodes"][0];
        assert_eq!(node["id"], "auth", "{graph}");
        for (field, rel) in [
            ("specFile", SPECS_PATH),
            ("lldFile", LLD_PATH),
            ("arrowDoc", ARROW_PATH),
        ] {
            assert_eq!(node[field], alias.join(rel).to_str().unwrap(), "{field}");
        }
        assert_eq!(
            node["decisionDocs"],
            json!([alias.join(DECISION_PATH).to_str().unwrap()])
        );
    }

    // @spec CORE-060
    #[test]
    fn a_linked_file_opened_by_its_target_is_named_as_opened() {
        let (_dir, root) = temp();
        project(&root);
        write(&root, "docs/shared/auth.md", SPECS);
        link(&root, "docs/shared/auth.md", SPECS_PATH);
        let (target, source) = (
            uri(&root.join("docs/shared/auth.md")),
            uri(&root.join(SOURCE_PATH)),
        );
        let mut s = Session::start(&root);
        s.open(&target, SPECS);
        s.open(&source, SOURCE);
        assert_eq!(s.definition(&source, 0)["uri"], target);
        assert_eq!(s.symbols(""), [("AUTH-001".to_owned(), target, 0)]);
    }

    // @spec CORE-060
    #[test]
    fn links_name_a_linked_file_by_its_link_until_it_is_opened_by_its_target() {
        let (_dir, root) = temp();
        project(&root);
        write(&root, "docs/shared/auth.md", SPECS);
        link(&root, "docs/shared/auth.md", SPECS_PATH);
        let at = |rel: &str| uri(&root.join(rel));
        let target = at("docs/shared/auth.md");
        let mut s = Session::start(&root);
        s.open(
            &at(INDEX_PATH),
            "schema_version: 2\narrows:\n  auth:\n    detail: ../intent/auth/auth-specs.md\n",
        );
        s.open(
            &at(ARROW_PATH),
            "# auth\n\n## References\n\n### EARS\n- docs/intent/auth/auth-specs.md\n",
        );
        assert_eq!(s.links(&at(INDEX_PATH)), [at(SPECS_PATH)]);
        assert_eq!(s.links(&at(ARROW_PATH)), [at(SPECS_PATH)]);
        s.open(&target, SPECS);
        assert_eq!(s.links(&at(INDEX_PATH)), [target.as_str()]);
        assert_eq!(s.links(&at(ARROW_PATH)), [target.as_str()]);
    }

    // @spec CORE-060
    #[test]
    fn a_lens_opens_a_citing_file_as_the_client_opened_it() {
        let (_dir, root) = temp();
        project(&root);
        link(&root, SOURCE_PATH, "linked/a.rs");
        let (specs, linked) = (uri(&root.join(SPECS_PATH)), uri(&root.join("linked/a.rs")));
        let mut s = Session::start(&root);
        s.open(&specs, SPECS);
        s.open(&linked, SOURCE);
        assert_eq!(s.lens_uris(&specs), [linked]);
    }

    // @spec CORE-060
    #[test]
    fn a_spec_file_loaded_under_two_paths_has_each_symbol_once() {
        let (_dir, root) = project_with_both_loaded();
        let source = uri(&root.join(SOURCE_PATH));
        let mut s = Session::start(&root);
        s.open(&source, SOURCE);
        assert_ne!(s.definition(&source, 0), Value::Null);
        assert_eq!(s.symbols("").len(), 1);
    }
}

/// Symbols, hover and code lens lists give the lines of the open buffers.
mod current_lines {
    use super::*;

    const TEST_PATH: &str = "tests/b_test.rs";
    const TEST: &str = "fn b() {}\n// @spec AUTH-001\n";

    impl Session {
        fn change(&mut self, uri: &str, text: &str) {
            self.send(
                &json!({"jsonrpc": "2.0", "method": "textDocument/didChange", "params":
                {"textDocument": {"uri": uri, "version": 2}, "contentChanges": [{"text": text}]}}),
            );
        }

        fn close(&mut self, uri: &str) {
            self.send(
                &json!({"jsonrpc": "2.0", "method": "textDocument/didClose", "params":
                {"textDocument": {"uri": uri}}}),
            );
        }

        /// The hover text for the ID at `(line, 12)` of `uri`, with `/` in paths.
        fn hover(&mut self, uri: &str, line: u32) -> Option<String> {
            let hover = self.request(
                "textDocument/hover",
                &json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": 12}}),
            );
            Some(hover["contents"]["value"].as_str()?.replace('\\', "/"))
        }

        /// The title of code lens `n` of `uri`, and the URI and line of each
        /// place it opens.
        fn lens(&mut self, uri: &str, n: usize) -> (String, Vec<(String, u64)>) {
            let lenses = self.request(
                "textDocument/codeLens",
                &json!({"textDocument": {"uri": uri}}),
            );
            let command = &lenses[n]["command"];
            let places = command["arguments"][2].as_array().unwrap();
            (
                command["title"].as_str().unwrap().to_owned(),
                places
                    .iter()
                    .map(|l| {
                        (
                            l["uri"].as_str().unwrap().to_owned(),
                            l["range"]["start"]["line"].as_u64().unwrap(),
                        )
                    })
                    .collect(),
            )
        }

        /// Waits until `n` code lens refreshes have arrived, and no more.
        fn wait_refreshes(&mut self, n: usize) {
            let deadline = Instant::now() + TIMEOUT;
            while self.refreshes < n {
                assert!(Instant::now() < deadline, "{} refreshes", self.refreshes);
                self.request("lid/graph", &json!({}));
                std::thread::sleep(Duration::from_millis(5));
            }
            // Refreshes are sent from a task of their own.
            std::thread::sleep(Duration::from_millis(50));
            self.request("lid/graph", &json!({}));
            assert_eq!(self.refreshes, n);
        }
    }

    /// A project whose spec is cited in a source file and in a test, and a
    /// server that has loaded it for a client with lens refresh.
    fn loaded() -> (tempfile::TempDir, PathBuf, Session) {
        let (dir, root) = temp();
        project(&root);
        write(&root, TEST_PATH, TEST);
        let mut s = Session::start_with(&root, &lens_refresh());
        s.request("lid/graph", &json!({}));
        (dir, root, s)
    }

    /// The capabilities of a client with lens refresh.
    fn lens_refresh() -> Value {
        json!({"workspace": {"codeLens": {"refreshSupport": true}}})
    }

    fn places(found: &[(&str, u64)]) -> Vec<(String, u64)> {
        found.iter().map(|(u, l)| ((*u).to_owned(), *l)).collect()
    }

    // @spec CORE-061
    #[test]
    fn symbols_list_the_specs_of_open_buffers() {
        let (_dir, root) = temp();
        project(&root);
        write(
            &root,
            "docs/intent/login/login-specs.md",
            "- [ ] **LOGIN-001**: a.\n",
        );
        let mut s = Session::start(&root);
        s.request("lid/graph", &json!({}));
        let specs = uri(&root.join(SPECS_PATH));
        let login = (
            "LOGIN-001".to_owned(),
            uri(&root.join("docs/intent/login/login-specs.md")),
            0,
        );
        let auth = |id: &str, line| (id.to_owned(), specs.clone(), line);

        s.open(&specs, &unsaved(SPECS));
        assert_eq!(s.symbols(""), [auth("AUTH-001", 1), login.clone()]);
        s.change(&specs, "\n- [ ] **AUTH-002**: b.\n");
        assert_eq!(s.symbols(""), [auth("AUTH-002", 1), login.clone()]);
        assert_eq!(s.symbols("AUTH-001"), []);
        s.close(&specs);
        assert_eq!(s.symbols(""), [auth("AUTH-001", 0), login]);
    }

    // @spec CORE-061
    #[test]
    fn hover_on_a_citation_shows_the_spec_as_it_is_in_the_buffer() {
        let (_dir, root, mut s) = loaded();
        let (specs, source) = (uri(&root.join(SPECS_PATH)), uri(&root.join(SOURCE_PATH)));
        s.open(&source, SOURCE);
        s.open(&specs, "\n- [x] **AUTH-001**: sign in.\n");
        assert_eq!(
            s.hover(&source, 0).unwrap(),
            "**`AUTH-001`** — `[x]` implemented\n\n> sign in.\n\nDefined at `docs/intent/auth/auth-specs.md:2`"
        );
        s.change(&specs, "\n");
        assert_eq!(s.hover(&source, 0), None);
        s.close(&specs);
        assert_eq!(
            s.hover(&source, 0).unwrap(),
            "**`AUTH-001`** — `[ ]` open\n\n> log in.\n\nDefined at `docs/intent/auth/auth-specs.md:1`"
        );
    }

    // @spec CORE-061
    #[test]
    fn hover_shows_the_first_loaded_definition_that_is_still_there() {
        const FIRST: &str = "docs/intent/a/a-specs.md";
        const LAST: &str = "docs/intent/z/z-specs.md";
        let (_dir, root) = temp();
        project(&root);
        write(&root, FIRST, "- [ ] **OTHER-001**: other.\n");
        write(&root, LAST, "- [ ] **AUTH-001**: again.\n");
        let at = |rel: &str| uri(&root.join(rel));
        let mut s = Session::start(&root);
        s.request("lid/graph", &json!({}));
        s.open(&at(SOURCE_PATH), SOURCE);
        // Not a file that defined it at the last load.
        s.open(&at(FIRST), "- [ ] **AUTH-001**: new.\n");
        let hover = s.hover(&at(SOURCE_PATH), 0).unwrap();
        assert!(hover.contains("> log in."), "{hover}");
        s.open(&at(SPECS_PATH), "\n");
        let hover = s.hover(&at(SOURCE_PATH), 0).unwrap();
        assert!(hover.contains("> again."), "{hover}");
    }

    // @spec CORE-061
    #[test]
    fn opening_an_unchanged_spec_file_lists_the_same_symbols() {
        let (_dir, root) = temp();
        project(&root);
        let text = format!("---\n- [ ] **AUTH-009**: in the frontmatter.\n---\n{SPECS}");
        write(&root, SPECS_PATH, &text);
        let specs = uri(&root.join(SPECS_PATH));
        let mut s = Session::start(&root);
        s.request("lid/graph", &json!({}));
        let closed = s.symbols("");
        assert_eq!(closed, [("AUTH-001".to_owned(), specs.clone(), 3)]);
        s.open(&specs, &text);
        assert_eq!(s.symbols(""), closed);
    }

    // @spec CORE-062
    #[cfg(unix)]
    #[test]
    fn lenses_are_refreshed_when_another_buffer_of_a_file_takes_over() {
        let (_dir, root) = temp();
        project(&root);
        link(&root, SOURCE_PATH, "linked/a.rs");
        let at = |rel: &str| uri(&root.join(rel));
        let (specs, source, linked) = (at(SPECS_PATH), at(SOURCE_PATH), at("linked/a.rs"));
        let mut s = Session::start_with(&root, &lens_refresh());
        s.request("lid/graph", &json!({}));
        s.open(&specs, SPECS);
        s.open(&linked, &unsaved(SOURCE));
        s.wait_refreshes(1);
        assert_eq!(s.lens(&specs, 0).1, places(&[(&linked, 1)]));
        // Its text is the loaded one, but not the one the lens was made from.
        s.open(&source, SOURCE);
        s.wait_refreshes(2);
        assert_eq!(s.lens(&specs, 0).1, places(&[(&source, 0)]));
        s.close(&source);
        s.wait_refreshes(3);
        assert_eq!(s.lens(&specs, 0).1, places(&[(&linked, 1)]));
    }

    // @spec CORE-061
    #[test]
    fn hover_on_a_spec_lists_citations_on_their_current_lines() {
        let (_dir, root, mut s) = loaded();
        let (specs, source) = (uri(&root.join(SPECS_PATH)), uri(&root.join(SOURCE_PATH)));
        s.open(&specs, SPECS);
        s.open(&source, &unsaved(&unsaved(SOURCE)));
        let cited = |s: &mut Session| {
            let text = s.hover(&specs, 0).unwrap();
            text.split_once("\n\nCited in ").unwrap().1.to_owned()
        };
        assert_eq!(
            cited(&mut s),
            "2 places:\n- `src/a.rs:3`\n- `tests/b_test.rs:2`"
        );
        s.change(&source, "\n");
        assert_eq!(cited(&mut s), "1 place:\n- `tests/b_test.rs:2`");
        s.close(&source);
        assert_eq!(
            cited(&mut s),
            "2 places:\n- `src/a.rs:1`\n- `tests/b_test.rs:2`"
        );
    }

    // @spec CORE-061, CORE-062
    #[test]
    fn a_lens_follows_the_citations_and_is_refreshed_when_they_move() {
        let (_dir, root, mut s) = loaded();
        let at = |rel: &str| uri(&root.join(rel));
        let (specs, source, test) = (at(SPECS_PATH), at(SOURCE_PATH), at(TEST_PATH));
        let on_disk = (
            "2 citations · 1 test".to_owned(),
            places(&[(&source, 0), (&test, 1)]),
        );
        s.open(&specs, SPECS);
        assert_eq!(s.lens(&specs, 0), on_disk);

        // Neither changes where the file cites the spec.
        s.open(&source, SOURCE);
        s.change(&source, &format!("{SOURCE}fn a() {{}}\n"));
        s.wait_refreshes(0);

        s.change(&source, &unsaved(&unsaved(SOURCE)));
        s.wait_refreshes(1);
        assert_eq!(
            s.lens(&specs, 0),
            (
                "2 citations · 1 test".to_owned(),
                places(&[(&source, 2), (&test, 1)])
            )
        );
        s.change(&source, "\n");
        s.wait_refreshes(2);
        assert_eq!(
            s.lens(&specs, 0),
            ("1 citation · 1 test".to_owned(), places(&[(&test, 1)]))
        );
        s.close(&source);
        s.wait_refreshes(3);
        assert_eq!(s.lens(&specs, 0), on_disk);
    }

    // @spec CORE-062
    #[test]
    fn opening_a_file_with_unsaved_lines_refreshes_the_lenses() {
        let (_dir, root, mut s) = loaded();
        let source = uri(&root.join(SOURCE_PATH));
        // An old revision open in a diff is not the file.
        s.open(&source.replacen("file:", "git:", 1), &unsaved(SOURCE));
        s.wait_refreshes(0);
        s.open(&source, &unsaved(SOURCE));
        s.wait_refreshes(1);
        // The same line cites another spec.
        s.change(&source, &unsaved("// @spec AUTH-002\n"));
        s.wait_refreshes(2);
    }

    // @spec CORE-062
    #[test]
    fn a_client_without_lens_refresh_is_not_asked() {
        let (_dir, root) = temp();
        project(&root);
        let mut s = Session::start(&root);
        s.request("lid/graph", &json!({}));
        let (specs, source) = (uri(&root.join(SPECS_PATH)), uri(&root.join(SOURCE_PATH)));
        s.open(&source, &unsaved(SOURCE));
        s.open(&specs, SPECS);
        assert_eq!(s.lens(&specs, 0).1, places(&[(&source, 1)]));
        s.wait_refreshes(0);
    }

    // @spec CORE-061
    #[test]
    fn two_citations_on_one_line_of_a_buffer_count_as_two() {
        let (_dir, root) = temp();
        project(&root);
        let twice = "// @spec AUTH-001, AUTH-001\n";
        write(&root, TEST_PATH, twice);
        let mut s = Session::start_with(&root, &lens_refresh());
        s.request("lid/graph", &json!({}));
        let at = |rel: &str| uri(&root.join(rel));
        let (specs, test) = (at(SPECS_PATH), at(TEST_PATH));
        s.open(&specs, SPECS);
        assert_eq!(s.lens(&specs, 0).0, "3 citations · 2 tests");
        s.open(&test, &unsaved(twice));
        assert_eq!(
            s.lens(&specs, 0),
            (
                "3 citations · 2 tests".to_owned(),
                places(&[(&at(SOURCE_PATH), 0), (&test, 1), (&test, 1)])
            )
        );
        let hover = s.hover(&specs, 0).unwrap();
        assert!(hover.contains("Cited in 3 places:"), "{hover}");
        s.wait_refreshes(1);
        s.change(&test, "\n// @spec AUTH-001\n");
        s.wait_refreshes(2);
    }

    // @spec CORE-061
    #[test]
    fn an_id_new_to_an_open_file_is_not_listed_before_it_is_saved() {
        let (_dir, root) = temp();
        project(&root);
        let two = format!("{SPECS}- [ ] **AUTH-002**: log out.\n");
        write(&root, SPECS_PATH, &two);
        write(&root, "src/c.rs", "fn c() {}\n");
        write(&root, "docs/notes.md", "See @spec AUTH-001.\n");
        let mut s = Session::start_with(&root, &lens_refresh());
        s.request("lid/graph", &json!({}));
        let at = |rel: &str| uri(&root.join(rel));
        let (specs, source) = (at(SPECS_PATH), at(SOURCE_PATH));
        s.open(&specs, &two);
        s.open(&at("src/c.rs"), SOURCE);
        s.open(&at("docs/notes.md"), "\nSee @spec AUTH-001.\n");
        s.open(&source, "// @spec AUTH-002, AUTH-001\n");
        assert_eq!(s.lens(&specs, 0).1, places(&[(&source, 0)]));
        assert_eq!(s.lens(&specs, 1), ("no citations".to_owned(), vec![]));
        // For the source file. Lenses do not list the other two.
        s.wait_refreshes(1);
    }

    // @spec CORE-061
    #[test]
    fn an_open_file_that_is_gone_from_disk_answers_from_its_buffer() {
        let (_dir, root, mut s) = loaded();
        let at = |rel: &str| uri(&root.join(rel));
        s.open(&at(SPECS_PATH), SPECS);
        s.open(&at(SOURCE_PATH), &unsaved(SOURCE));
        fs::remove_file(root.join(SOURCE_PATH)).unwrap();
        assert_eq!(
            s.lens(&at(SPECS_PATH), 0).1,
            places(&[(&at(SOURCE_PATH), 1), (&at(TEST_PATH), 1)])
        );
    }
}
