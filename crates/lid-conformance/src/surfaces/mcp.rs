//! `lid-mcp` over stdio, speaking newline-delimited JSON-RPC directly so the
//! raw result (including `isError`) is visible, as an agent's client sees it.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{Value, json};

use crate::norm::{Bag, bag, rel};

pub struct Mcp {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
    pub init: Value,
}

/// One `tools/call` result.
#[derive(Debug, Clone)]
pub struct ToolResult {
    pub is_error: bool,
    pub text: String,
    pub raw: Value,
}

impl ToolResult {
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.text)
            .unwrap_or_else(|e| panic!("tool text is not JSON ({e}): {}", self.text))
    }

    /// True when the call failed, by either signal: the protocol's `isError`
    /// or the server's `error:` text prefix.
    pub fn failed(&self) -> bool {
        self.is_error || self.text.starts_with("error:")
    }
}

impl Mcp {
    pub fn start() -> Self {
        let mut child = Command::new(super::bin("lid-mcp"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn lid-mcp");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let mut m = Self {
            child,
            stdin,
            stdout,
            next_id: 0,
            init: Value::Null,
        };
        m.init = m.request(
            "initialize",
            &json!({"protocolVersion": "2025-06-18", "capabilities": {},
                    "clientInfo": {"name": "lid-conformance", "version": "0"}}),
        );
        m.notify("notifications/initialized", &json!({}));
        m
    }

    fn send(&mut self, v: &Value) {
        writeln!(self.stdin, "{v}").unwrap();
        self.stdin.flush().unwrap();
    }

    fn notify(&mut self, method: &str, params: &Value) {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    /// Send a request and return its `result` (or the whole message when it
    /// carries an `error`).
    pub fn request(&mut self, method: &str, params: &Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let mut line = String::new();
            assert!(
                self.stdout.read_line(&mut line).unwrap() > 0,
                "lid-mcp closed stdout"
            );
            let msg: Value = serde_json::from_str(&line).unwrap();
            if msg["id"] == id {
                return if msg.get("error").is_some() {
                    msg
                } else {
                    msg["result"].clone()
                };
            }
        }
    }

    pub fn call(&mut self, tool: &str, args: &Value) -> ToolResult {
        let raw = self.request("tools/call", &json!({"name": tool, "arguments": args}));
        let text = raw["content"].as_array().map_or_else(
            || raw.to_string(),
            |c| {
                c.iter()
                    .filter_map(|b| b["text"].as_str())
                    .collect::<String>()
            },
        );
        ToolResult {
            is_error: raw["isError"].as_bool().unwrap_or(false),
            text,
            raw,
        }
    }

    pub fn tools(&mut self) -> Vec<Value> {
        self.request("tools/list", &json!({}))["tools"]
            .as_array()
            .unwrap()
            .clone()
    }

    /// Findings from `lid_check`. MCP gives the location as a bare path
    /// string, so the line is whatever the payload carries (today: none).
    pub fn findings(&mut self, root: &Path) -> Bag {
        let r = self.call("lid_check", &json!({"project_root": root}));
        assert!(!r.failed(), "lid_check failed: {}", r.text);
        let v = r.json();
        bag(v["findings"].as_array().unwrap().iter().map(|f| {
            let (path, line) = match &f["location"] {
                Value::String(p) => (Some(rel(root, p)), None),
                Value::Object(o) => (
                    o.get("path").and_then(Value::as_str).map(|p| rel(root, p)),
                    o.get("line")
                        .and_then(Value::as_u64)
                        .map(|l| usize::try_from(l).unwrap()),
                ),
                _ => (None, None),
            };
            (
                f["check"].as_str().unwrap().to_owned(),
                f["severity"].as_str().unwrap().to_owned(),
                path,
                line,
            )
        }))
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
