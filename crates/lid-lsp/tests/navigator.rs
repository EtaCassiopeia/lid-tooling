//! End-to-end: the Navigator protocol over stdio — `lid/graph`, the
//! `lid.navigator.*` commands and the `lid/graphChanged` notification.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const TIMEOUT: Duration = Duration::from_secs(30);

const INDEX: &str = "\
schema_version: 2
arrows:
  # kept across edits
  auth:
    status: MAPPED
    detail: auth.md
    blocks: [billing]
    blockedBy: []
  billing:
    status: PARTIAL
    detail: billing.md
    blocks: []
    blockedBy: [auth]
";

fn frame(body: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let _ = write!(out, "Content-Length: {}\r\n\r\n", body.len());
    out.extend_from_slice(body.as_bytes());
    out
}

fn read_framed_message<R: Read>(reader: &mut R) -> Option<String> {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        if reader.read(&mut byte).ok()? == 0 {
            return None;
        }
        buf.push(byte[0]);
        if buf.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let headers = String::from_utf8_lossy(&buf).to_string();
    let length: usize = headers
        .lines()
        .find_map(|l| l.strip_prefix("Content-Length:").map(str::trim))?
        .parse()
        .ok()?;
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).ok()?;
    String::from_utf8(body).ok()
}

fn uri(path: &Path) -> String {
    tower_lsp::lsp_types::Url::from_file_path(path)
        .unwrap_or_else(|()| panic!("not an absolute path: {}", path.display()))
        .to_string()
}

/// A project in a temp dir with `auth` and `billing`.
struct Project {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Project {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        let arrows = root.join("docs/arrows");
        fs::create_dir_all(&arrows).unwrap();
        fs::write(arrows.join("index.yaml"), INDEX).unwrap();
        fs::write(arrows.join("auth.md"), "# auth\n").unwrap();
        fs::write(arrows.join("billing.md"), "# billing\n").unwrap();
        Self { _dir: dir, root }
    }

    fn index(&self) -> PathBuf {
        self.root.join("docs/arrows/index.yaml")
    }
}

struct Session {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Value>,
    next_id: RefCell<u64>,
    /// Notifications seen while waiting for a response.
    notifications: RefCell<Vec<Value>>,
    /// Responses that arrived while waiting for something else.
    responses: RefCell<HashMap<u64, Value>>,
    /// Requests from the server to the client, in order.
    server_requests: RefCell<Vec<Value>>,
    /// `publishDiagnostics` params, each with how many `lid/graphChanged`
    /// had arrived before it.
    diagnostics: RefCell<Vec<(usize, Value)>>,
    init: Value,
}

impl Session {
    /// Start with `root` as the workspace and wait for the startup
    /// `lid/graphChanged`, so later waits see only newer ones.
    fn start(root: &Path) -> Self {
        Self::start_with(root, &json!({}))
    }

    /// [`Session::start`] with these client `capabilities`.
    fn start_with(root: &Path, capabilities: &Value) -> Self {
        let s = Self::start_at_with(Some(root), capabilities);
        s.wait_graph_changed(0);
        s
    }

    /// Start with an optional workspace root, without waiting.
    fn start_at(root: Option<&Path>) -> Self {
        Self::start_at_with(root, &json!({}))
    }

    fn start_at_with(root: Option<&Path>, capabilities: &Value) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_lid-lsp"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn lid-lsp");
        let stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            while let Some(msg) = read_framed_message(&mut stdout) {
                if tx.send(serde_json::from_str(&msg).unwrap()).is_err() {
                    break;
                }
            }
        });
        let mut s = Self {
            child,
            stdin,
            rx,
            next_id: RefCell::new(1),
            notifications: RefCell::new(Vec::new()),
            responses: RefCell::new(HashMap::new()),
            server_requests: RefCell::new(Vec::new()),
            diagnostics: RefCell::new(Vec::new()),
            init: Value::Null,
        };
        let params = root.map_or_else(
            || json!({"capabilities": capabilities}),
            |r| json!({"capabilities": capabilities, "rootUri": uri(r)}),
        );
        let init = s.request("initialize", &params);
        s.init = init["result"].clone();
        s.notify("initialized", &json!({}));
        s
    }

    fn send(&mut self, msg: &Value) {
        self.stdin.write_all(&frame(&msg.to_string())).unwrap();
        self.stdin.flush().unwrap();
    }

    fn notify(&mut self, method: &str, params: &Value) {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn send_request(&mut self, method: &str, params: Option<&Value>) -> u64 {
        let id = {
            let mut n = self.next_id.borrow_mut();
            *n += 1;
            *n
        };
        let mut msg = json!({"jsonrpc": "2.0", "id": id, "method": method});
        if let Some(p) = params {
            msg["params"] = p.clone();
        }
        self.send(&msg);
        id
    }

    /// The response to request `id`. Concurrent requests can be answered
    /// out of order, so other responses are kept for their own wait.
    fn await_response(&self, id: u64) -> Value {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            if let Some(msg) = self.responses.borrow_mut().remove(&id) {
                return msg;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            let msg = self
                .rx
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("timeout waiting for response {id}"));
            self.keep(msg);
        }
    }

    /// File a message from the server: responses by id, server requests,
    /// `publishDiagnostics` and `lid/graphChanged` in order; other
    /// notifications are not under test.
    fn keep(&self, msg: Value) {
        if msg.get("method").is_none() {
            if let Some(id) = msg["id"].as_u64() {
                self.responses.borrow_mut().insert(id, msg);
            }
        } else if msg.get("id").is_some() {
            self.server_requests.borrow_mut().push(msg);
        } else if msg["method"] == "lid/graphChanged" {
            assert_eq!(msg["params"], json!({}));
            self.notifications.borrow_mut().push(msg);
        } else if msg["method"] == "textDocument/publishDiagnostics" {
            let seen = self.notifications.borrow().len();
            self.diagnostics
                .borrow_mut()
                .push((seen, msg["params"].clone()));
        }
    }

    fn request(&mut self, method: &str, params: &Value) -> Value {
        let id = self.send_request(method, Some(params));
        self.await_response(id)
    }

    fn command(&mut self, command: &str, argument: &Value) -> Value {
        self.request(
            "workspace/executeCommand",
            &json!({"command": command, "arguments": [argument]}),
        )
    }

    fn graph(&mut self) -> Value {
        self.request("lid/graph", &json!({}))["result"].clone()
    }

    /// Wait for one more `lid/graphChanged` than `seen` already counted.
    fn wait_graph_changed(&self, seen: usize) {
        let deadline = Instant::now() + TIMEOUT;
        while self.notifications.borrow().len() <= seen {
            let left = deadline.saturating_duration_since(Instant::now());
            let msg = self
                .rx
                .recv_timeout(left)
                .expect("timeout waiting for lid/graphChanged");
            self.keep(msg);
        }
    }

    fn watched(&mut self, path: &Path) {
        self.notify(
            "workspace/didChangeWatchedFiles",
            &json!({"changes": [{"uri": uri(path), "type": 2}]}),
        );
    }

    fn graph_changed_count(&self) -> usize {
        self.notifications.borrow().len()
    }

    /// How many server requests named `method` have arrived so far.
    fn server_request_count(&self, method: &str) -> usize {
        self.server_requests
            .borrow()
            .iter()
            .filter(|m| m["method"] == method)
            .count()
    }

    /// Wait for one more server request named `method` than `seen`, then
    /// answer it with a null result.
    fn answer_server_request(&mut self, method: &str, seen: usize) {
        let deadline = Instant::now() + TIMEOUT;
        while self.server_request_count(method) <= seen {
            let left = deadline.saturating_duration_since(Instant::now());
            let msg = self
                .rx
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("timeout waiting for {method}"));
            self.keep(msg);
        }
        let id = self
            .server_requests
            .borrow()
            .iter()
            .rfind(|m| m["method"] == method)
            .map(|m| m["id"].clone())
            .unwrap();
        self.send(&json!({"jsonrpc": "2.0", "id": id, "result": null}));
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn status_of(graph: &Value, id: &str) -> String {
    graph["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap_or_else(|| panic!("no node {id}"))["status"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn initialize_advertises_the_commands_and_protocol_version() {
    let p = Project::new();
    let s = Session::start(&p.root);
    let commands: Vec<&str> = s.init["capabilities"]["executeCommandProvider"]["commands"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(
        commands,
        [
            "lid.navigator.addSegment",
            "lid.navigator.updateSegment",
            "lid.navigator.removeConnection",
            "lid.navigator.addSpec",
            "lid.navigator.setSpecStatus",
        ]
    );
    assert_eq!(
        s.init["capabilities"]["experimental"]["lidNavigator"]["version"],
        1
    );
}

#[test]
fn graph_with_empty_params_returns_the_nodes() {
    let p = Project::new();
    let mut s = Session::start(&p.root);
    let graph = s.graph();
    assert_eq!(graph["nodes"].as_array().unwrap().len(), 2);
    assert_eq!(status_of(&graph, "auth"), "MAPPED");
    assert_eq!(status_of(&graph, "billing"), "PARTIAL");
    assert_eq!(graph["edges"].as_array().unwrap().len(), 1);
}

#[test]
fn graph_without_params_is_invalid_params() {
    let p = Project::new();
    let mut s = Session::start(&p.root);
    let id = s.send_request("lid/graph", None);
    let resp = s.await_response(id);
    assert_eq!(resp["error"]["code"], -32602, "{resp}");
}

#[test]
fn update_segment_writes_disk_notifies_and_shows_in_graph() {
    let p = Project::new();
    let mut s = Session::start(&p.root);
    let seen = s.graph_changed_count();
    let resp = s.command(
        "lid.navigator.updateSegment",
        &json!({"segmentId": "auth", "status": "AUDITED"}),
    );
    assert!(resp["error"].is_null(), "{resp}");
    assert!(resp["result"]["message"].is_string(), "{resp}");

    let on_disk = fs::read_to_string(p.index()).unwrap();
    assert!(on_disk.contains("# kept across edits"));
    assert!(on_disk.contains("status: AUDITED"), "{on_disk}");

    s.wait_graph_changed(seen);
    assert_eq!(status_of(&s.graph(), "auth"), "AUDITED");
}

#[test]
fn invalid_status_is_invalid_params_and_leaves_the_file_alone() {
    let p = Project::new();
    let mut s = Session::start(&p.root);
    let before = fs::read(p.index()).unwrap();
    let resp = s.command(
        "lid.navigator.updateSegment",
        &json!({"segmentId": "auth", "status": "NOPE"}),
    );
    assert_eq!(resp["error"]["code"], -32602, "{resp}");
    assert!(resp["error"]["message"].as_str().unwrap().contains("NOPE"));
    assert_eq!(fs::read(p.index()).unwrap(), before);
}

#[test]
fn unknown_command_is_invalid_params() {
    let p = Project::new();
    let mut s = Session::start(&p.root);
    let resp = s.command("lid.navigator.nope", &json!({}));
    assert_eq!(resp["error"]["code"], -32602, "{resp}");
}

#[test]
fn concurrent_updates_both_persist() {
    let p = Project::new();
    let mut s = Session::start(&p.root);
    let args = |c: &str, a: Value| json!({"command": c, "arguments": [a]});
    let a = s.send_request(
        "workspace/executeCommand",
        Some(&args(
            "lid.navigator.updateSegment",
            json!({"segmentId": "auth", "next": "ship it"}),
        )),
    );
    let b = s.send_request(
        "workspace/executeCommand",
        Some(&args(
            "lid.navigator.updateSegment",
            json!({"segmentId": "billing", "drift": "slow"}),
        )),
    );
    for id in [a, b] {
        let resp = s.await_response(id);
        assert!(resp["error"].is_null(), "{resp}");
    }
    let on_disk = fs::read_to_string(p.index()).unwrap();
    assert!(on_disk.contains("ship it"), "{on_disk}");
    assert!(on_disk.contains("slow"), "{on_disk}");
}

/// `edit_lock` orders the edits of one server. This one is made elsewhere, as
/// `lid-mcp` makes it.
// @spec CORE-057
#[test]
fn an_edit_and_one_made_by_another_program_both_persist() {
    let p = Project::new();
    let mut s = Session::start(&p.root);
    for round in 0..20 {
        let (ours, theirs) = (format!("ours {round}."), format!("theirs {round}."));
        let resp = std::thread::scope(|scope| {
            let other = scope.spawn(|| {
                let repo = lid_core::lock::LockedRepo::open(&p.root).unwrap();
                lid_core::edit::update_segment(
                    &repo,
                    &lid_core::edit::UpdateSegment {
                        segment_id: lid_core::SegmentId::parse("auth").unwrap(),
                        status: None,
                        next: Some(theirs.clone()),
                        drift: None,
                        blocks: None,
                        children: None,
                        parent: None,
                    },
                )
                .unwrap();
            });
            let resp = s.command(
                "lid.navigator.updateSegment",
                &json!({"segmentId": "billing", "next": ours}),
            );
            other.join().unwrap();
            resp
        });
        assert!(resp["error"].is_null(), "{resp}");
        let on_disk = fs::read_to_string(p.index()).unwrap();
        assert!(on_disk.contains(&ours), "round {round}: {on_disk}");
        assert!(on_disk.contains(&theirs), "round {round}: {on_disk}");
    }
}

#[test]
fn a_navigator_command_waits_for_the_lock() {
    let p = Project::new();
    let mut s = Session::start(&p.root);
    let before = fs::read(p.index()).unwrap();
    let lock = lid_core::lock::ProjectLock::acquire(&p.root).unwrap();
    let id = s.send_request(
        "workspace/executeCommand",
        Some(&json!({
            "command": "lid.navigator.updateSegment",
            "arguments": [{"segmentId": "auth", "next": "ship it"}],
        })),
    );
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(fs::read(p.index()).unwrap(), before);
    drop(lock);
    let resp = s.await_response(id);
    assert!(resp["error"].is_null(), "{resp}");
    assert!(fs::read_to_string(p.index()).unwrap().contains("ship it"));
}

#[test]
fn external_write_with_watched_files_event_sends_graph_changed() {
    let p = Project::new();
    let mut s = Session::start(&p.root);
    let seen = s.graph_changed_count();
    fs::write(p.index(), INDEX.replace("PARTIAL", "BROKEN")).unwrap();
    s.watched(&p.index());
    s.wait_graph_changed(seen);
    assert_eq!(status_of(&s.graph(), "billing"), "BROKEN");
}

const LENS_REFRESH: &str = "workspace/codeLens/refresh";

#[test]
fn code_lens_refresh_is_requested_after_reload_when_supported() {
    let p = Project::new();
    let mut s = Session::start_with(
        &p.root,
        &json!({"workspace": {"codeLens": {"refreshSupport": true}}}),
    );
    // Drain the refresh the startup load may have asked for.
    s.graph();
    let seen = s.server_request_count(LENS_REFRESH);
    fs::write(p.index(), INDEX.replace("PARTIAL", "BROKEN")).unwrap();
    s.watched(&p.index());
    s.answer_server_request(LENS_REFRESH, seen);
}

const TOKENS_REFRESH: &str = "workspace/semanticTokens/refresh";

#[test]
fn highlighting_is_refreshed_when_a_load_finds_a_new_schema_1_spec_file() {
    let (_dir, root) = flat_project(1, &["docs/specs/auth.md"]);
    let mut s = Session::start_with(
        &root,
        &json!({"workspace": {"semanticTokens": {"refreshSupport": true}}}),
    );
    // A reload that finds the same spec files asks for nothing.
    let seen = s.graph_changed_count();
    let arrow = root.join("docs/arrows/auth.md");
    fs::write(&arrow, "# auth\n").unwrap();
    s.watched(&arrow);
    s.wait_graph_changed(seen);
    s.graph();
    assert_eq!(s.server_request_count(TOKENS_REFRESH), 0);

    let new = root.join("docs/specs/new.md");
    fs::write(&new, "- [ ] **NEW-001**: a.\n").unwrap();
    s.watched(&new);
    s.answer_server_request(TOKENS_REFRESH, 0);
}

#[test]
fn code_lens_refresh_is_not_requested_without_client_support() {
    let p = Project::new();
    let mut s = Session::start(&p.root);
    let seen = s.graph_changed_count();
    fs::write(p.index(), INDEX.replace("PARTIAL", "BROKEN")).unwrap();
    s.watched(&p.index());
    s.wait_graph_changed(seen);
    // A round trip after the reload, so a spawned refresh would have arrived.
    s.graph();
    assert_eq!(s.server_request_count(LENS_REFRESH), 0);
}

#[test]
fn code_lens_only_for_spec_buffers() {
    let p = Project::new();
    let mut s = Session::start(&p.root);
    let text = "# auth\n\n- [ ] **AUTH-001**: The system MUST log in.\n";
    let lenses = |s: &mut Session, name: &str| {
        let doc = uri(&p.root.join("docs").join(name));
        s.notify(
            "textDocument/didOpen",
            &json!({"textDocument": {
                "uri": doc, "languageId": "markdown", "version": 1, "text": text,
            }}),
        );
        s.request(
            "textDocument/codeLens",
            &json!({"textDocument": {"uri": doc}}),
        )["result"]
            .clone()
    };
    // The control: the same line in a spec file does get a lens.
    let spec = lenses(&mut s, "auth-specs.md");
    assert_eq!(spec.as_array().map(Vec::len), Some(1), "{spec}");
    let notes = lenses(&mut s, "notes.md");
    assert!(notes.is_null(), "{notes}");
}

fn node<'a>(graph: &'a Value, id: &str) -> &'a Value {
    graph["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap_or_else(|| panic!("no node {id}"))
}

fn spec_items(graph: &Value, id: &str) -> Vec<(String, String)> {
    node(graph, id)["specItems"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .map(|i| {
                    (
                        i["id"].as_str().unwrap().to_owned(),
                        i["marker"].as_str().unwrap().to_owned(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn add_spec_and_set_spec_status_round_trip_through_the_graph() {
    let p = Project::new();
    let mut s = Session::start(&p.root);
    let resp = s.command(
        "lid.navigator.addSpec",
        &json!({"segmentId": "auth", "specId": "AUTH-001", "text": "login works"}),
    );
    assert!(resp["error"].is_null(), "{resp}");
    assert_eq!(
        spec_items(&s.graph(), "auth"),
        [("AUTH-001".to_owned(), "open".to_owned())]
    );

    let resp = s.command(
        "lid.navigator.setSpecStatus",
        &json!({"specId": "AUTH-001", "status": "implemented"}),
    );
    assert!(resp["error"].is_null(), "{resp}");
    assert_eq!(
        spec_items(&s.graph(), "auth"),
        [("AUTH-001".to_owned(), "done".to_owned())]
    );

    let resp = s.command(
        "lid.navigator.setSpecStatus",
        &json!({"specId": "AUTH-999", "status": "open"}),
    );
    assert_eq!(resp["error"]["code"], -32602, "{resp}");
}

#[test]
fn remove_connection_drops_both_sides() {
    let p = Project::new();
    let mut s = Session::start(&p.root);
    let resp = s.command(
        "lid.navigator.removeConnection",
        &json!({"kind": "blocks", "segmentId": "auth", "target": "billing"}),
    );
    assert!(resp["error"].is_null(), "{resp}");
    let on_disk = fs::read_to_string(p.index()).unwrap();
    assert!(!on_disk.contains("blocks: [billing]"), "{on_disk}");
    assert!(!on_disk.contains("blockedBy: [auth]"), "{on_disk}");
    assert_eq!(s.graph()["edges"].as_array().unwrap().len(), 0);
}

#[test]
fn an_edit_of_derived_blocks_answers_with_a_warning() {
    let p = Project::new();
    let design = p.root.join("docs/intent/billing/billing-design.md");
    fs::create_dir_all(design.parent().unwrap()).unwrap();
    fs::write(
        design,
        "# billing\n\n## Relies on\n\n- a (`auth`; AUTH-001). Unpinned.\n",
    )
    .unwrap();
    let mut s = Session::start(&p.root);
    let status = s.command(
        "lid.navigator.updateSegment",
        &json!({"segmentId": "auth", "status": "AUDITED"}),
    );
    assert_eq!(status["result"], json!({"message": "updated segment auth"}));
    let removed = s.command(
        "lid.navigator.removeConnection",
        &json!({"kind": "blocks", "segmentId": "auth", "target": "billing"}),
    );
    assert_eq!(
        removed["result"]["message"], "removed connection auth -> billing",
        "{removed}"
    );
    let warning = removed["result"]["warning"].as_str().unwrap();
    assert!(
        warning.contains("derived from the `## Relies on`"),
        "{warning}"
    );
}

#[test]
fn graph_root_hint_discovers_the_project_before_any_repo_is_loaded() {
    let p = Project::new();
    let mut s = Session::start_at(None);
    let hint = p.root.join("docs/arrows/auth.md");
    let resp = s.request("lid/graph", &json!({"root": uri(&hint)}));
    assert!(resp["error"].is_null(), "{resp}");
    assert_eq!(resp["result"]["nodes"].as_array().unwrap().len(), 2);
}

#[test]
fn graph_reports_a_load_error_until_the_index_is_fixed() {
    let p = Project::new();
    let mut s = Session::start(&p.root);
    let seen = s.graph_changed_count();
    fs::write(p.index(), "schema_version: 2\narrows: [\n").unwrap();
    s.watched(&p.index());
    s.wait_graph_changed(seen);
    let resp = s.request("lid/graph", &json!({}));
    assert!(resp["error"].is_object(), "{resp}");
    assert_ne!(resp["error"]["message"].as_str().unwrap(), "");

    let seen = s.graph_changed_count();
    fs::write(p.index(), INDEX).unwrap();
    s.watched(&p.index());
    s.wait_graph_changed(seen);
    assert_eq!(s.graph()["nodes"].as_array().unwrap().len(), 2);
}

/// A reload superseded by the client's watcher (reporting the server's own
/// write) must not leave the cached repo behind the disk: the next command
/// has to see the first one's spec.
#[test]
fn a_command_after_a_superseded_reload_sees_the_previous_edit() {
    let p = Project::new();
    // Large spec files slow every load, so the watcher events land
    // while the command's reload is running.
    let dir = p.root.join("docs/intent/billing");
    fs::create_dir_all(&dir).unwrap();
    for k in 0..40 {
        let mut body = String::new();
        for j in 0..200 {
            use std::fmt::Write as _;
            let _ = writeln!(body, "- [ ] **X{k}-{j:03}**: thing {j}");
        }
        fs::write(dir.join(format!("x{k}-specs.md")), body).unwrap();
    }
    let mut s = Session::start(&p.root);
    let first = s.send_request(
        "workspace/executeCommand",
        Some(&json!({"command": "lid.navigator.addSpec",
            "arguments": [{"segmentId": "auth", "specId": "AUTH-001", "text": "one"}]})),
    );
    for _ in 0..40 {
        s.watched(&p.index());
        std::thread::sleep(Duration::from_millis(3));
    }
    let r1 = s.await_response(first);
    assert!(r1["error"].is_null(), "{r1}");
    let r2 = s.command(
        "lid.navigator.addSpec",
        &json!({"segmentId": "auth", "specId": "AUTH-001", "text": "two"}),
    );
    assert_eq!(r2["error"]["code"], -32602, "{r2}");
    assert!(
        r2["error"]["message"]
            .as_str()
            .unwrap()
            .contains("AUTH-001")
    );
}

#[test]
fn add_segment_writes_disk_and_shows_in_graph() {
    let p = Project::new();
    let mut s = Session::start(&p.root);
    let resp = s.command(
        "lid.navigator.addSegment",
        &json!({"segmentId": "search", "status": "MAPPED", "detail": "search.md",
            "blocks": ["auth"], "specPrefix": "FIND", "parent": "billing"}),
    );
    assert!(resp["error"].is_null(), "{resp}");
    let on_disk = fs::read_to_string(p.index()).unwrap();
    assert!(on_disk.contains("search:"), "{on_disk}");
    assert!(on_disk.contains("children: [search]"), "{on_disk}");
    let message = resp["result"]["message"].as_str().unwrap();
    assert!(message.contains("prefix: FIND"), "{message}");

    let graph = s.graph();
    let search = node(&graph, "search");
    assert_eq!(search["specPrefix"], "FIND", "{search}");
    assert_eq!(search["parent"], "billing", "{search}");
    let edges = graph["edges"].as_array().unwrap();
    assert!(
        edges
            .iter()
            .any(|e| e["source"] == "search" && e["target"] == "auth" && e["kind"] == "blocks"),
        "{graph}"
    );
}

#[test]
fn add_segment_with_a_bad_blocks_id_is_invalid_params() {
    let p = Project::new();
    let mut s = Session::start(&p.root);
    let before = fs::read(p.index()).unwrap();
    let resp = s.command(
        "lid.navigator.addSegment",
        &json!({"segmentId": "search", "status": "MAPPED", "detail": "d",
            "blocks": ["Bad Id"]}),
    );
    assert_eq!(resp["error"]["code"], -32602, "{resp}");
    assert_eq!(fs::read(p.index()).unwrap(), before);
}

#[test]
fn command_against_a_broken_index_is_internal_error() {
    let p = Project::new();
    let mut s = Session::start(&p.root);
    let seen = s.graph_changed_count();
    fs::write(p.index(), "schema_version: 2\narrows: [\n").unwrap();
    s.watched(&p.index());
    s.wait_graph_changed(seen);
    let resp = s.command(
        "lid.navigator.updateSegment",
        &json!({"segmentId": "auth", "status": "AUDITED"}),
    );
    assert_eq!(resp["error"]["code"], -32603, "{resp}");
    assert_ne!(resp["error"]["message"].as_str().unwrap(), "", "{resp}");
}

#[test]
fn a_command_publishes_the_diagnostics_its_edit_causes() {
    let p = Project::new();
    let mut s = Session::start(&p.root);
    let seen = s.graph_changed_count();
    let resp = s.command(
        "lid.navigator.addSpec",
        &json!({"segmentId": "auth", "specId": "AUTH-001", "text": "login works"}),
    );
    assert!(resp["error"].is_null(), "{resp}");
    s.wait_graph_changed(seen);
    // The new spec file is cited by no arrow doc: its orphan finding is
    // published before the command's `lid/graphChanged`.
    let diagnostics = s.diagnostics.borrow();
    let published = diagnostics.iter().find(|(_, d)| {
        d["uri"]
            .as_str()
            .unwrap()
            .ends_with("docs/intent/auth/auth-specs.md")
            && d["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["code"] == "orphan")
    });
    let (before, _) = published.expect("no orphan diagnostics for the new spec file");
    assert_eq!(*before, seen);
}

fn open(s: &mut Session, path: &Path, language: &str, text: &str) {
    s.notify(
        "textDocument/didOpen",
        &json!({"textDocument": {
            "uri": uri(path), "languageId": language, "version": 1, "text": text,
        }}),
    );
}

#[test]
fn references_on_a_segment_in_the_index_list_its_key_and_mentions() {
    let p = Project::new();
    let mut s = Session::start(&p.root);
    open(&mut s, &p.index(), "yaml", INDEX);
    // `billing` in `    blocks: [billing]`.
    let resp = s.request(
        "textDocument/references",
        &json!({
            "textDocument": {"uri": uri(&p.index())},
            "position": {"line": 6, "character": 14},
            "context": {"includeDeclaration": true},
        }),
    );
    let mut got: Vec<(u64, u64, u64)> = resp["result"]
        .as_array()
        .unwrap_or_else(|| panic!("{resp}"))
        .iter()
        .map(|l| {
            assert_eq!(l["uri"], uri(&p.index()));
            let r = &l["range"];
            assert_eq!(r["start"]["line"], r["end"]["line"]);
            (
                r["start"]["line"].as_u64().unwrap(),
                r["start"]["character"].as_u64().unwrap(),
                r["end"]["character"].as_u64().unwrap(),
            )
        })
        .collect();
    got.sort_unstable();
    assert_eq!(got, [(6, 13, 20), (8, 2, 9)]);
}

#[test]
fn document_symbols_for_other_markdown_are_null_not_empty() {
    // An empty list would hide the editor's own heading outline.
    let p = Project::new();
    let readme = p.root.join("README.md");
    fs::write(&readme, "# Readme\n\n## Usage\n").unwrap();
    let mut s = Session::start(&p.root);
    open(&mut s, &readme, "markdown", "# Readme\n\n## Usage\n");
    let resp = s.request(
        "textDocument/documentSymbol",
        &json!({"textDocument": {"uri": uri(&readme)}}),
    );
    assert!(resp["error"].is_null(), "{resp}");
    assert!(resp["result"].is_null(), "{resp}");
}

/// The spec files of [`flat_project`], the last one known only from an arrow
/// doc's `### EARS` list, each with its next free ID.
const FLAT_SPEC_FILES: [(&str, &str); 3] = [
    ("docs/specs/auth.md", "AUTH-002"),
    ("docs/specs/ctl-specs.md", "CTL-002"),
    ("docs/other/extra.md", "EXTRA-002"),
];

const FLAT_RELIES: &str = "# auth\n\n## Relies on\n\n- a (`auth`; EXTRA-001). Unpinned.\n";

/// A project with one spec line in each of `files`. In schema 1 its arrow
/// doc lists `docs/other/extra.md`.
fn flat_project(schema: u8, files: &[&str]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    let write = |rel: &str, text: &str| {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    write(
        "docs/arrows/index.yaml",
        &format!(
            "schema_version: {schema}\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n"
        ),
    );
    write(
        "docs/arrows/auth.md",
        "# auth\n\n## References\n\n### EARS\n- docs/other/extra.md\n",
    );
    write("docs/llds/auth.md", FLAT_RELIES);
    for rel in files {
        write(rel, &spec_line(rel));
    }
    (dir, root)
}

/// `- [x] **AUTH-001**: a.` for `docs/specs/auth.md`.
fn spec_line(rel: &str) -> String {
    let stem = Path::new(rel).file_stem().unwrap().to_str().unwrap();
    let prefix = stem.trim_end_matches("-specs").to_uppercase();
    format!("- [x] **{prefix}-001**: a.\n")
}

fn has_tokens(response: &Value) -> bool {
    let data = response["result"]["data"].as_array();
    data.is_some_and(|d| !d.is_empty())
}

// @spec CORE-051
#[test]
fn every_spec_file_of_a_schema_1_project_gets_the_spec_file_features() {
    let files = FLAT_SPEC_FILES.map(|(rel, _)| rel);
    let (_dir, root) = flat_project(1, &files);
    let mut s = Session::start(&root);
    for (rel, next) in FLAT_SPEC_FILES {
        let path = root.join(rel);
        let doc = json!({"textDocument": {"uri": uri(&path)}});
        open(
            &mut s,
            &path,
            "markdown",
            &format!("{}- [ ] **\n", spec_line(rel)),
        );
        let lenses = s.request("textDocument/codeLens", &doc);
        assert_eq!(
            lenses["result"].as_array().map(Vec::len),
            Some(1),
            "{rel}: {lenses}"
        );
        let outline = s.request("textDocument/documentSymbol", &doc);
        assert_eq!(
            outline["result"].as_array().map(Vec::len),
            Some(1),
            "{rel}: {outline}"
        );
        let full = s.request("textDocument/semanticTokens/full", &doc);
        assert!(has_tokens(&full), "{rel}: {full}");
        let mut lines = doc.clone();
        lines["range"] =
            json!({"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 9}});
        let range = s.request("textDocument/semanticTokens/range", &lines);
        assert!(has_tokens(&range), "{rel}: {range}");
        let mut at = doc.clone();
        at["position"] = json!({"line": 1, "character": 8});
        let completion = s.request("textDocument/completion", &at);
        let items = completion["result"].to_string();
        assert!(items.contains(next), "{rel}: {items}");
    }
}

#[cfg(unix)]
#[test]
fn a_schema_1_spec_file_opened_through_a_symlink_is_a_spec_file() {
    let rel = "docs/specs/auth.md";
    let (dir, root) = flat_project(1, &[rel]);
    let alias = dir.path().join("alias");
    std::os::unix::fs::symlink(&root, &alias).unwrap();
    let mut s = Session::start(&alias);
    let path = alias.join(rel);
    open(&mut s, &path, "markdown", &spec_line(rel));
    let lenses = s.request(
        "textDocument/codeLens",
        &json!({"textDocument": {"uri": uri(&path)}}),
    );
    assert_eq!(
        lenses["result"].as_array().map(Vec::len),
        Some(1),
        "{lenses}"
    );
}

// @spec CORE-053
#[cfg(unix)]
#[test]
fn a_linked_spec_file_gets_the_spec_file_features() {
    let flat = "docs/specs/auth.md";
    let nested = "docs/intent/auth/auth-specs.md";
    for (schema, rel, link, target) in [
        (1, flat, flat, "../shared/auth.md"),
        (1, flat, "docs/specs", "shared"),
        (2, nested, nested, "../../shared/auth.md"),
    ] {
        let (_dir, root) = flat_project(schema, &["docs/shared/auth.md"]);
        let at = root.join(link);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(target, &at).unwrap();
        let path = root.join(rel);
        let doc = json!({"textDocument": {"uri": uri(&path)}});
        let mut s = Session::start(&root);
        open(
            &mut s,
            &path,
            "markdown",
            "- [x] **AUTH-001**: a.\n- [ ] **\n",
        );
        for method in ["textDocument/codeLens", "textDocument/documentSymbol"] {
            let resp = s.request(method, &doc);
            assert_eq!(
                resp["result"].as_array().map(Vec::len),
                Some(1),
                "{schema} {link} {method}: {resp}"
            );
        }
        let full = s.request("textDocument/semanticTokens/full", &doc);
        assert!(has_tokens(&full), "{schema} {link}: {full}");
        let mut cursor = doc.clone();
        cursor["position"] = json!({"line": 1, "character": 8});
        let completion = s.request("textDocument/completion", &cursor);
        assert!(
            completion["result"].to_string().contains("AUTH-002"),
            "{schema} {link}: {completion}"
        );
    }
}

// @spec CORE-053
#[cfg(unix)]
#[test]
fn a_linked_arrow_doc_is_offered_section_names() {
    let (_dir, root) = flat_project(2, &[]);
    let path = root.join("docs/arrows/auth.md");
    fs::create_dir_all(root.join("docs/shared")).unwrap();
    fs::rename(&path, root.join("docs/shared/auth-arrow.md")).unwrap();
    std::os::unix::fs::symlink("../shared/auth-arrow.md", &path).unwrap();
    let mut s = Session::start(&root);
    open(
        &mut s,
        &path,
        "markdown",
        "# auth\n\n## References\n\n### \n",
    );
    let completion = s.request(
        "textDocument/completion",
        &json!({"textDocument": {"uri": uri(&path)}, "position": {"line": 4, "character": 4}}),
    );
    assert!(
        completion["result"].to_string().contains("### EARS"),
        "{completion}"
    );
}

#[test]
fn a_spec_id_a_schema_1_design_doc_relies_on_has_a_hover() {
    let (_dir, root) = flat_project(1, &["docs/other/extra.md"]);
    let mut s = Session::start(&root);
    let lld = root.join("docs/llds/auth.md");
    open(&mut s, &lld, "markdown", FLAT_RELIES);
    let hover = s.request(
        "textDocument/hover",
        &json!({"textDocument": {"uri": uri(&lld)}, "position": {"line": 4, "character": 14}}),
    );
    assert!(hover["result"].to_string().contains("EXTRA-001"), "{hover}");
}

// @spec CORE-051
#[test]
fn markdown_the_project_does_not_load_as_specs_gets_no_spec_features() {
    for (schema, rel) in [
        (1, "docs/specs/README.md"),
        (1, "docs/specs/_draft.md"),
        (1, "docs/notes.md"),
        (2, "docs/specs/auth.md"),
    ] {
        let (_dir, root) = flat_project(schema, &[rel]);
        let mut s = Session::start(&root);
        // The project loads: a failed load would give no lenses either.
        assert_eq!(status_of(&s.graph(), "auth"), "MAPPED");
        let path = root.join(rel);
        open(&mut s, &path, "markdown", "- [x] **AUTH-001**: a.\n");
        for method in ["textDocument/codeLens", "textDocument/documentSymbol"] {
            let resp = s.request(method, &json!({"textDocument": {"uri": uri(&path)}}));
            assert!(resp["error"].is_null(), "{rel} {method}: {resp}");
            assert!(resp["result"].is_null(), "{rel} {method}: {resp}");
        }
    }
}

#[test]
fn a_file_named_as_specs_is_highlighted_while_the_index_does_not_load() {
    let rel = "docs/specs/ctl-specs.md";
    let (_dir, root) = flat_project(1, &[rel]);
    fs::write(root.join("docs/arrows/index.yaml"), "arrows: [\n").unwrap();
    let mut s = Session::start_at(Some(&root));
    let path = root.join(rel);
    open(&mut s, &path, "markdown", &spec_line(rel));
    let tokens = s.request(
        "textDocument/semanticTokens/full",
        &json!({"textDocument": {"uri": uri(&path)}}),
    );
    assert!(has_tokens(&tokens), "{tokens}");
}

// @spec CORE-054
#[cfg(unix)]
#[test]
fn an_unsaved_spec_file_gets_the_next_id_through_a_symlinked_root() {
    let p = Project::new();
    let links = tempfile::tempdir().unwrap();
    let alias = links.path().join("alias");
    std::os::unix::fs::symlink(&p.root, &alias).unwrap();
    let mut s = Session::start(&alias);
    let doc = uri(&alias.join("docs/intent/new/new-specs.md"));
    s.notify(
        "textDocument/didOpen",
        &json!({"textDocument": {
            "uri": doc, "languageId": "markdown", "version": 1, "text": "- [ ] **",
        }}),
    );
    let completion = s.request(
        "textDocument/completion",
        &json!({"textDocument": {"uri": doc}, "position": {"line": 0, "character": 8}}),
    );
    assert_eq!(completion["result"][0]["label"], "NEW-001", "{completion}");
}

/// The paths in `lid/graph` and the message of a load error, as the client
/// gets them.
// @spec XS-019
#[test]
fn paths_have_no_verbatim_prefix_without_a_workspace_root_above_them() {
    let p = Project::new();
    let sub = p.root.join("src");
    fs::create_dir_all(&sub).unwrap();
    let arrow_doc = lid_core::path::plain(&p.root).join("docs/arrows/auth.md");
    for workspace in [None, Some(sub.as_path())] {
        let mut s = Session::start_at(workspace);
        let resp = s.request("lid/graph", &json!({"root": uri(&p.index())}));
        let shown = PathBuf::from(node(&resp["result"], "auth")["arrowDoc"].as_str().unwrap());
        assert_eq!(shown, arrow_doc, "{workspace:?}");
        assert!(!resp.to_string().contains(r"\\?\"), "{resp}");
    }

    fs::write(p.index(), "schema_version: 2\narrows: [\n").unwrap();
    let mut s = Session::start(&p.root);
    let resp = s.request("lid/graph", &json!({}));
    let message = resp["error"]["message"].as_str().unwrap();
    assert!(message.contains("index.yaml"), "{message}");
    assert!(!message.contains(r"\\?\"), "{message}");
    let diagnostics = s.diagnostics.borrow();
    let shown = diagnostics
        .iter()
        .flat_map(|(_, params)| params["diagnostics"].as_array().unwrap())
        .filter_map(|d| d["message"].as_str())
        .find(|m| m.contains("index.yaml"))
        .expect("a load diagnostic");
    assert!(!shown.contains(r"\\?\"), "{shown}");
}
