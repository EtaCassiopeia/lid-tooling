//! End-to-end: the Navigator protocol over stdio — `lid/graph`, the
//! `lid.navigator.*` commands and the `lid/graphChanged` notification.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::cell::RefCell;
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
    format!("file://{}", path.to_string_lossy().replace('\\', "/"))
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
    init: Value,
}

impl Session {
    fn start(root: &Path) -> Self {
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
            init: Value::Null,
        };
        let init = s.request(
            "initialize",
            &json!({"capabilities": {}, "rootUri": uri(root)}),
        );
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

    /// The response to request `id`; other messages are kept or dropped.
    fn await_response(&self, id: u64) -> Value {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let msg = self
                .rx
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("timeout waiting for response {id}"));
            if msg["id"] == id && msg.get("method").is_none() {
                return msg;
            }
            if msg["method"] == "lid/graphChanged" {
                self.notifications.borrow_mut().push(msg);
            }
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
            if msg["method"] == "lid/graphChanged" {
                assert_eq!(msg["params"], json!({}));
                self.notifications.borrow_mut().push(msg);
            }
        }
    }

    fn graph_changed_count(&self) -> usize {
        self.notifications.borrow().len()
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

#[test]
fn external_write_with_watched_files_event_sends_graph_changed() {
    let p = Project::new();
    let mut s = Session::start(&p.root);
    let seen = s.graph_changed_count();
    fs::write(p.index(), INDEX.replace("PARTIAL", "BROKEN")).unwrap();
    s.notify(
        "workspace/didChangeWatchedFiles",
        &json!({"changes": [{"uri": uri(&p.index()), "type": 2}]}),
    );
    s.wait_graph_changed(seen);
    assert_eq!(status_of(&s.graph(), "billing"), "BROKEN");
}
