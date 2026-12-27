//! End-to-end: spec IDs in the `## Relies on` entries of a design doc, over
//! stdio.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const TIMEOUT: Duration = Duration::from_secs(30);

/// `AUTH-001` starts at column 13 of line 2, and `-002` at column 23.
const PAGE: &str =
    "## Relies on\n\n- a (`auth`; AUTH-001, -002, AUTH-001–003). Unpinned: AUTH-001.\n";

fn uri(path: &Path) -> String {
    tower_lsp::lsp_types::Url::from_file_path(path)
        .unwrap()
        .to_string()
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

/// A server on a project whose page design doc is open.
struct Session {
    _dir: tempfile::TempDir,
    root: PathBuf,
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Value>,
    next_id: u64,
}

impl Session {
    fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        for (rel, text) in [
            (
                "docs/arrows/index.yaml",
                "schema_version: 2\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n",
            ),
            ("docs/arrows/auth.md", "# auth\n"),
            (
                "docs/intent/auth/auth-specs.md",
                "- [ ] **AUTH-001**: log in.\n- [ ] **AUTH-002**: log out.\n- [ ] **AUTH-003**: expire.\n",
            ),
            ("docs/intent/page/page-design.md", PAGE),
        ] {
            let path = root.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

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
            _dir: dir,
            root,
            child,
            stdin,
            rx,
            next_id: 0,
        };
        let root_uri = uri(&s.root);
        s.request(
            "initialize",
            &json!({"capabilities": {}, "rootUri": root_uri}),
        );
        s.send(&json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}));
        let page = s.page();
        s.send(
            &json!({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {"textDocument":
            {"uri": page, "languageId": "markdown", "version": 1, "text": PAGE}}}),
        );
        s
    }

    fn page(&self) -> String {
        uri(&self.root.join("docs/intent/page/page-design.md"))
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
            if msg["id"] == id && msg.get("method").is_none() {
                assert!(msg.get("error").is_none(), "{method}: {msg}");
                return msg["result"].clone();
            }
        }
    }

    /// The result of `method` at `character` of the entry, with `extra`
    /// params.
    fn at(&mut self, method: &str, character: u32, extra: &Value) -> Value {
        let mut params = json!({"textDocument": {"uri": self.page()},
            "position": {"line": 2, "character": character}});
        for (key, value) in extra.as_object().unwrap() {
            params[key] = value.clone();
        }
        self.request(method, &params)
    }

    /// The entry's line after renaming the ID at `character`.
    fn renamed(&mut self, character: u32, new: &str) -> String {
        let edit = self.at("textDocument/rename", character, &json!({ "newName": new }));
        let edits = edit["changes"][self.page()].as_array().unwrap().clone();
        let column = |v: &Value| usize::try_from(v["character"].as_u64().unwrap()).unwrap();
        // Before the en dash, columns are byte offsets.
        let mut line = PAGE.lines().nth(2).unwrap().to_owned();
        for e in edits.iter().rev() {
            assert_eq!(e["range"]["start"]["line"], 2);
            line.replace_range(
                column(&e["range"]["start"])..column(&e["range"]["end"]),
                e["newText"].as_str().unwrap(),
            );
        }
        line
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// @spec CORE-046
#[test]
fn hover_and_definition_cover_an_id_in_an_entry() {
    let mut s = Session::start();
    let hover = s.at("textDocument/hover", 24, &json!({}));
    assert!(hover.to_string().contains("log out."), "{hover}");
    let definition = s.at("textDocument/definition", 24, &json!({}));
    assert!(
        definition["uri"]
            .as_str()
            .unwrap()
            .ends_with("auth-specs.md")
    );
    assert_eq!(definition["range"]["start"]["line"], 1);
}

// @spec CORE-050
#[test]
fn an_id_in_the_prose_of_an_entry_is_not_covered() {
    let mut s = Session::start();
    let prose = u32::try_from(PAGE.lines().nth(2).unwrap().chars().count()).unwrap() - 3;
    assert_eq!(s.at("textDocument/hover", prose, &json!({})), Value::Null);
}

// @spec CORE-047
#[test]
fn references_list_entries_that_name_the_id_or_a_range_around_it() {
    let mut s = Session::start();
    let found = s.at(
        "textDocument/references",
        24,
        &json!({"context": {"includeDeclaration": false}}),
    );
    let columns: Vec<_> = found
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            assert_eq!(l["uri"], s.page());
            let range = &l["range"];
            (
                range["start"]["character"].as_u64().unwrap(),
                range["end"]["character"].as_u64().unwrap(),
            )
        })
        .collect();
    // `-002`, then the range's first ID.
    assert_eq!(columns, [(23, 27), (29, 37)]);
}

// @spec CORE-048
#[test]
fn rename_writes_the_whole_id_and_leaves_ranges_alone() {
    let mut s = Session::start();
    assert_eq!(
        s.renamed(24, "AUTH-009"),
        "- a (`auth`; AUTH-001, AUTH-009, AUTH-001–003). Unpinned: AUTH-001."
    );
    let offered = s.at("textDocument/prepareRename", 24, &json!({}));
    assert_eq!(offered["placeholder"], "AUTH-002");
}

// @spec CORE-049
#[test]
fn a_short_form_keeps_its_spec_when_the_prefix_before_it_changes() {
    let mut s = Session::start();
    assert_eq!(
        s.renamed(14, "SSO-001"),
        "- a (`auth`; SSO-001, AUTH-002, AUTH-001–003). Unpinned: AUTH-001."
    );
}
