//! `lid-lsp` as a subprocess. A [`Session`] opens and edits documents and
//! sends requests; [`findings`] takes the diagnostics of the first check.
//!
//! The session never sleeps: the server sends `lid/checkSummary` after the
//! diagnostics of a load, diagnostics with the document's version after each
//! open and edit, and diagnostics without a version after a close.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};
use url::Url;

use crate::norm::{Bag, bag, rel};

/// How long to wait for a message before the test fails.
const TIMEOUT: Duration = Duration::from_secs(30);

fn frame(body: &str) -> Vec<u8> {
    let mut out = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend_from_slice(body.as_bytes());
    out
}

fn read_framed<R: Read>(r: &mut R) -> Option<String> {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        if r.read(&mut byte).ok()? == 0 {
            return None;
        }
        buf.push(byte[0]);
    }
    let len: usize = String::from_utf8_lossy(&buf)
        .lines()
        .find_map(|l| {
            l.strip_prefix("Content-Length:")
                .map(|v| v.trim().to_owned())
        })?
        .parse()
        .ok()?;
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).ok()?;
    String::from_utf8(body).ok()
}

/// The `file://` URI of an absolute path, percent-encoded.
pub fn uri(path: &Path) -> String {
    Url::from_file_path(path)
        .unwrap_or_else(|()| panic!("not an absolute path: {}", path.display()))
        .to_string()
}

/// The path a `file://` URI names: [`uri`] reversed.
fn path_of(u: &str) -> String {
    Url::parse(u)
        .ok()
        .and_then(|u| u.to_file_path().ok())
        .map_or_else(|| u.to_owned(), |p| p.to_string_lossy().into_owned())
}

/// Whether `msg` answers the request `id`. The server numbers its own
/// requests too, so the ID alone does not tell.
fn is_answer(msg: &Value, id: i64) -> bool {
    msg["id"] == id && msg.get("method").is_none()
}

/// A running `lid-lsp` with one project loaded. A server keeps the first
/// project it loads, so each project needs its own session.
pub struct Session {
    child: Child,
    stdin: ChildStdin,
    messages: mpsc::Receiver<Value>,
    last_id: i64,
    /// The last version sent of each open document.
    versions: HashMap<String, i64>,
    /// The last diagnostics published per file URI, as sent.
    diagnostics: HashMap<String, Vec<Value>>,
    summary: Value,
}

impl Session {
    /// Starts the server on the root with the URI `root`, spelled and escaped
    /// as the client would, and waits for its first check.
    pub fn start(root: &str) -> Self {
        let mut child = Command::new(super::bin("lid-lsp"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn lid-lsp");
        let stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let (tx, messages) = mpsc::channel::<Value>();
        std::thread::spawn(move || {
            while let Some(m) = read_framed(&mut stdout) {
                if tx.send(serde_json::from_str(&m).unwrap()).is_err() {
                    break;
                }
            }
        });
        let mut session = Self {
            child,
            stdin,
            messages,
            last_id: 0,
            versions: HashMap::new(),
            diagnostics: HashMap::new(),
            summary: Value::Null,
        };
        session.request(
            "initialize",
            &json!({"capabilities": {}, "rootUri": root,
                "initializationOptions": {"checkSummary": true}}),
        );
        session.notify("initialized", &json!({}));
        while session.summary.is_null() {
            session.receive("lid/checkSummary");
        }
        session
    }

    /// Opens the document `uri` with `text`.
    pub fn open(&mut self, uri: &str, text: &str) {
        let known = self.versions.insert(uri.to_owned(), 1);
        assert!(known.is_none(), "{uri} is already open");
        self.notify(
            "textDocument/didOpen",
            &json!({"textDocument":
                {"uri": uri, "languageId": "plaintext", "version": 1, "text": text}}),
        );
        self.wait_until_published(uri, Some(1));
    }

    /// Replaces the text of the open document `uri`, without saving it.
    pub fn change(&mut self, uri: &str, text: &str) {
        let version = self.versions.get_mut(uri).expect("an open document");
        *version += 1;
        let version = *version;
        self.notify(
            "textDocument/didChange",
            &json!({"textDocument": {"uri": uri, "version": version},
                "contentChanges": [{"text": text}]}),
        );
        self.wait_until_published(uri, Some(version));
    }

    /// Closes the document `uri` without saving it. Its findings then go
    /// under `shown_as`, the URI of the closed file.
    pub fn close(&mut self, uri: &str, shown_as: &str) {
        let known = self.versions.remove(uri);
        assert!(known.is_some(), "{uri} is not open");
        self.notify(
            "textDocument/didClose",
            &json!({"textDocument": {"uri": uri}}),
        );
        self.wait_until_published(shown_as, None);
    }

    /// The last diagnostics published per file URI, as sent.
    pub fn diagnostics(&self) -> &HashMap<String, Vec<Value>> {
        &self.diagnostics
    }

    /// The result of a request.
    ///
    /// # Panics
    ///
    /// When the server answers with an error, exits, or does not answer.
    pub fn request(&mut self, method: &str, params: &Value) -> Value {
        self.last_id += 1;
        let id = self.last_id;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let mut msg = self.receive(method);
            if is_answer(&msg, id) {
                assert!(msg.get("error").is_none(), "{method} {params}: {msg}");
                return msg["result"].take();
            }
        }
    }

    fn notify(&mut self, method: &str, params: &Value) {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn send(&mut self, msg: &Value) {
        self.stdin.write_all(&frame(&msg.to_string())).unwrap();
        self.stdin.flush().unwrap();
    }

    /// Waits for diagnostics of `uri` with `version`, which are those of an
    /// open document, or without one.
    fn wait_until_published(&mut self, uri: &str, version: Option<i64>) {
        loop {
            let msg = self.receive("textDocument/publishDiagnostics");
            let params = &msg["params"];
            if msg["method"] == "textDocument/publishDiagnostics"
                && params["uri"] == uri
                && params["version"].as_i64() == version
            {
                return;
            }
        }
    }

    /// The next message, after noting what it publishes or answering what it
    /// asks. `awaited` is what the caller waits for, to name in a failure.
    fn receive(&mut self, awaited: &str) -> Value {
        let msg = self
            .messages
            .recv_timeout(TIMEOUT)
            .unwrap_or_else(|e| panic!("lid-lsp: waiting for {awaited}: {e}"));
        match msg["method"].as_str() {
            Some("textDocument/publishDiagnostics") => {
                let uri = msg["params"]["uri"].as_str().unwrap().to_owned();
                let published = msg["params"]["diagnostics"].as_array().unwrap().clone();
                self.diagnostics.insert(uri, published);
            }
            Some("lid/checkSummary") => self.summary = msg["params"].clone(),
            Some(_) if msg.get("id").is_some() => {
                self.send(&json!({"jsonrpc": "2.0", "id": msg["id"], "result": null}));
            }
            _ => {}
        }
        msg
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct Published {
    pub diagnostics: Bag,
    pub summary: Value,
    /// The last diagnostics published per file URI, as sent.
    pub raw: HashMap<String, Vec<Value>>,
}

pub fn findings(root: &Path) -> Published {
    let root = root.canonicalize().unwrap();
    let mut session = Session::start(&uri(&root));
    let latest = std::mem::take(&mut session.diagnostics);
    let summary = session.summary.take();
    let sev = |n: u64| match n {
        1 => "error",
        2 => "warning",
        3 => "info",
        _ => "hint",
    };
    let diagnostics = bag(latest.iter().flat_map(|(u, ds)| {
        let path = path_of(u);
        let root = root.clone();
        ds.iter()
            .filter(|d| d["source"] == "lid-lsp")
            .map(move |d| {
                (
                    d["code"].as_str().unwrap_or_default().to_owned(),
                    sev(d["severity"].as_u64().unwrap_or(0)).to_owned(),
                    Some(rel(&root, &path)),
                    d["range"]["start"]["line"]
                        .as_u64()
                        .map(|l| usize::try_from(l).unwrap() + 1),
                )
            })
            .collect::<Vec<_>>()
    }));
    Published {
        diagnostics,
        summary,
        raw: latest,
    }
}

#[cfg(test)]
mod tests {
    use super::{is_answer, path_of, uri};
    use serde_json::json;
    use std::path::Path;

    #[test]
    fn a_request_of_the_server_with_the_same_id_is_not_an_answer() {
        let asked = json!({"jsonrpc": "2.0", "id": 2, "method": "client/registerCapability"});
        assert!(!is_answer(&asked, 2));
        assert!(is_answer(
            &json!({"jsonrpc": "2.0", "id": 2, "result": null}),
            2
        ));
        assert!(!is_answer(
            &json!({"jsonrpc": "2.0", "id": 1, "result": null}),
            2
        ));
    }

    #[test]
    fn uri_of_a_plain_absolute_path() {
        let (path, expected) = if cfg!(windows) {
            (r"C:\x\y", "file:///C:/x/y")
        } else {
            ("/x/y", "file:///x/y")
        };
        assert_eq!(uri(Path::new(path)), expected);
        assert_eq!(path_of(expected), path);
    }

    #[test]
    fn uri_percent_encodes_and_path_of_decodes() {
        let cases = if cfg!(windows) {
            [
                (r"C:\a b\c", "file:///C:/a%20b/c"),
                (r"C:\x\#y\%z", "file:///C:/x/%23y/%25z"),
            ]
        } else {
            [
                ("/a b/c", "file:///a%20b/c"),
                ("/x/#y/%z", "file:///x/%23y/%25z"),
            ]
        };
        for (path, expected) in cases {
            assert_eq!(uri(Path::new(path)), expected);
            assert_eq!(path_of(expected), path);
        }
    }

    #[cfg(unix)]
    #[test]
    fn path_of_keeps_the_root_of_a_dir_that_looks_like_a_drive() {
        assert_eq!(path_of("file:///a:b/x"), "/a:b/x");
    }

    #[cfg(windows)]
    #[test]
    fn uri_round_trips_a_canonical_temp_dir() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        let u = uri(&root);
        assert!(u.starts_with("file:///"), "{u}");
        assert!(!u.contains('?'), "{u}");
        assert!(Path::new(&path_of(&u)).ends_with(root.file_name().unwrap()));
    }
}
