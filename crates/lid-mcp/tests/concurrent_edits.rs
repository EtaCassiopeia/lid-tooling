//! Two edits of one project sent together: both are kept, or the second is
//! refused for what the first left on disk.
//!
//! Each case runs with both calls on one server and with two `lid-mcp`
//! processes, as two agents have.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use lid_core::lock::ProjectLock;
use lid_mcp::server::LidMcpServer;
use rmcp::{
    RoleClient, ServiceError, ServiceExt,
    model::{CallToolRequestParams, CallToolResult},
    service::RunningService,
};
use serde_json::{Value, json};
use tokio::process::{Child, Command};

/// Enough for a lost edit to show: without a lock, one in five to four in
/// five rounds lost one, depending on the calls.
const ROUNDS: usize = 40;
/// Long enough for a call that does not wait for the lock to finish.
const HELD: Duration = Duration::from_millis(500);

type Client = RunningService<RoleClient, ()>;

async fn in_process() -> Client {
    let (server_end, client_end) = tokio::io::duplex(64 * 1024);
    tokio::spawn(async move {
        let server = LidMcpServer::new().serve(server_end).await.unwrap();
        server.waiting().await.unwrap();
    });
    ().serve(client_end).await.unwrap()
}

async fn process() -> (Child, Client) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_lid-mcp"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let io = (child.stdout.take().unwrap(), child.stdin.take().unwrap());
    let client = ().serve(io).await.unwrap();
    (child, client)
}

/// The tool's text, or its error text.
async fn call(client: &Client, name: &'static str, arguments: Value) -> Result<String, String> {
    let Value::Object(arguments) = arguments else {
        panic!("tool arguments must be a JSON object");
    };
    let text = |r: &CallToolResult| r.content[0].as_text().unwrap().text.clone();
    match client
        .call_tool(CallToolRequestParams::new(name).with_arguments(arguments))
        .await
    {
        Ok(r) if r.is_error == Some(true) => Err(text(&r)),
        Ok(r) => Ok(text(&r)),
        Err(ServiceError::McpError(e)) => Err(e.message.into_owned()),
        Err(e) => panic!("{name}: {e}"),
    }
}

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let write = |rel: &str, text: &str| {
        let path = dir.path().join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    write(
        "docs/arrows/index.yaml",
        "schema_version: 2\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n  billing:\n    status: MAPPED\n    detail: billing.md\n",
    );
    write("docs/arrows/auth.md", "# auth\n");
    write("docs/arrows/billing.md", "# billing\n");
    write(
        "docs/intent/auth/auth-specs.md",
        "---\nprefix: AUTH\n---\n# auth\n\n- [ ] **AUTH-001**: The system shall log in.\n- [ ] **AUTH-002**: The system shall log out.\n",
    );
    write("docs/intent/auth/auth-design.md", "# auth design\n");
    write(
        "tests/auth.rs",
        "// @spec AUTH-001\n#[test]\nfn logs_in() {}\n",
    );
    dir
}

fn read(root: &Path, rel: &str) -> String {
    fs::read_to_string(root.join(rel)).unwrap()
}

/// `edits(round)` gives two calls to send together. Each must succeed and
/// leave its own marker in `file`.
async fn both_kept(
    a: &Client,
    b: &Client,
    file: &str,
    edits: impl Fn(&str, usize) -> [(&'static str, Value, String); 2],
) {
    let dir = project();
    let root = dir.path().to_str().unwrap();
    for round in 0..ROUNDS {
        let [(tool_a, args_a, marker_a), (tool_b, args_b, marker_b)] = edits(root, round);
        let (ra, rb) = tokio::join!(call(a, tool_a, args_a), call(b, tool_b, args_b));
        ra.unwrap();
        rb.unwrap();
        let text = read(dir.path(), file);
        for marker in [marker_a, marker_b] {
            assert!(
                text.contains(&marker),
                "round {round}: {marker:?} was lost from {file}:\n{text}"
            );
        }
    }
}

async fn every_pair_of_edits_is_kept(a: &Client, b: &Client) {
    both_kept(a, b, "docs/arrows/index.yaml", |root, n| {
        ["auth", "billing"].map(|id| {
            let next = format!("{id} step {n}.");
            let args = json!({"project_root": root, "segment_id": id, "next": next});
            ("lid_update_segment", args, next)
        })
    })
    .await;
    both_kept(a, b, "docs/intent/auth/auth-specs.md", |root, n| {
        [100 + n, 500 + n].map(|number| {
            let id = format!("AUTH-{number}");
            let args = json!({
                "project_root": root, "segment_id": "auth", "spec_id": id,
                "text": "The system shall do it.",
            });
            ("lid_add_spec", args, format!("**{id}**"))
        })
    })
    .await;
    both_kept(a, b, "docs/intent/auth/auth-design.md", |root, n| {
        ["one", "two"].map(|who| {
            let heading = format!("## Note {who} {n}.");
            let args = json!({"project_root": root, "segment_id": "auth", "content": heading});
            ("lid_append_to_design_doc", args, heading)
        })
    })
    .await;
    both_kept(a, b, "docs/intent/auth/auth-specs.md", |root, n| {
        let text = format!("The system shall log in within {n} seconds.");
        let (status, mark) = [("open", "[ ]"), ("implemented", "[x]")][n % 2];
        [
            (
                "lid_update_spec_text",
                json!({"project_root": root, "spec_id": "AUTH-001", "new_text": text}),
                format!("**AUTH-001**: {text}"),
            ),
            (
                "lid_update_spec_status",
                json!({"project_root": root, "spec_id": "AUTH-001", "status": status}),
                format!("- {mark} **AUTH-001**"),
            ),
        ]
    })
    .await;
}

async fn one_of_two_same_ids_is_refused(a: &Client, b: &Client) {
    let dir = project();
    let root = dir.path().to_str().unwrap();
    for n in 100..100 + ROUNDS {
        let id = format!("AUTH-{n}");
        let args = |text: &str| {
            json!({
                "project_root": root, "segment_id": "auth", "spec_id": id, "text": text,
            })
        };
        let results = tokio::join!(
            call(a, "lid_add_spec", args("The system shall do one thing.")),
            call(b, "lid_add_spec", args("The system shall do another.")),
        );
        let ((Ok(_), Err(refused)) | (Err(refused), Ok(_))) = &results else {
            panic!("{id}: exactly one call must succeed, got {results:?}");
        };
        assert!(
            refused.contains(&format!("spec already exists: {id}")),
            "{refused}"
        );
        let specs = read(dir.path(), "docs/intent/auth/auth-specs.md");
        assert_eq!(specs.matches(&format!("**{id}**")).count(), 1, "{specs}");
    }
}

async fn one_of_two_inits_is_refused(a: &Client, b: &Client) {
    for round in 0..ROUNDS / 2 {
        let dir = tempfile::tempdir().unwrap();
        let args = |segment: &str| json!({"path": dir.path(), "segment": segment});
        let results = tokio::join!(
            call(a, "lid_init", args("alpha")),
            call(b, "lid_init", args("beta")),
        );
        let (winner, loser, refused) = match &results {
            (Ok(_), Err(e)) => ("alpha", "beta", e),
            (Err(e), Ok(_)) => ("beta", "alpha", e),
            other => panic!("round {round}: exactly one init must succeed, got {other:?}"),
        };
        assert!(refused.contains("already exists"), "{refused}");
        assert!(read(dir.path(), "docs/arrows/index.yaml").contains(&format!("  {winner}:\n")));
        for tree in ["docs/arrows", "docs/intent"] {
            assert!(dir.path().join(tree).join(winner).is_dir());
            assert!(!dir.path().join(tree).join(loser).exists(), "{loser}");
        }
    }
}

// @spec CORE-057
#[tokio::test]
async fn edits_sent_together_to_one_server_are_all_kept() {
    let client = in_process().await;
    every_pair_of_edits_is_kept(&client, &client).await;
}

// @spec CORE-057
#[tokio::test]
async fn edits_sent_together_to_two_processes_are_all_kept() {
    let ((_a, a), (_b, b)) = (process().await, process().await);
    every_pair_of_edits_is_kept(&a, &b).await;
}

// @spec MCP-078
#[tokio::test]
async fn one_server_refuses_the_second_of_two_same_ids() {
    let client = in_process().await;
    one_of_two_same_ids_is_refused(&client, &client).await;
}

// @spec MCP-078
#[tokio::test]
async fn two_processes_refuse_the_second_of_two_same_ids() {
    let ((_a, a), (_b, b)) = (process().await, process().await);
    one_of_two_same_ids_is_refused(&a, &b).await;
}

// @spec CORE-057
#[tokio::test]
async fn one_server_refuses_the_second_of_two_inits() {
    let client = in_process().await;
    one_of_two_inits_is_refused(&client, &client).await;
}

// @spec CORE-057
#[tokio::test]
async fn two_processes_refuse_the_second_of_two_inits() {
    let ((_a, a), (_b, b)) = (process().await, process().await);
    one_of_two_inits_is_refused(&a, &b).await;
}

/// Every tool that writes waits while something else holds the project, and
/// goes through once it is released.
// @spec CORE-057
#[tokio::test]
async fn every_write_tool_waits_for_the_lock() {
    let client = in_process().await;
    let dir = project();
    let root = dir.path().to_str().unwrap();
    let with = |extra: Value| {
        let mut args = json!({"project_root": root});
        args.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        args
    };
    let calls = [
        (
            "lid_add_segment",
            with(json!({"segment_id": "new", "status": "UNMAPPED", "detail": "new.md"})),
        ),
        (
            "lid_update_segment",
            with(json!({"segment_id": "auth", "next": "ship"})),
        ),
        (
            "lid_add_spec",
            with(json!({"segment_id": "auth", "spec_id": "AUTH-003", "text": "The system shall."})),
        ),
        (
            "lid_update_spec_text",
            with(json!({"spec_id": "AUTH-001", "new_text": "The system shall log in."})),
        ),
        (
            "lid_append_to_design_doc",
            with(json!({"segment_id": "auth", "content": "## Note"})),
        ),
        ("lid_fix", with(json!({"apply": true}))),
        (
            "lid_update_spec_status",
            with(json!({"spec_id": "AUTH-001", "status": "implemented"})),
        ),
        ("lid_stamp", with(json!({"ids": ["AUTH-001"]}))),
    ];
    for (tool, args) in calls {
        let lock = ProjectLock::acquire(dir.path()).unwrap();
        let mut running = std::pin::pin!(call(&client, tool, args));
        let early = tokio::time::timeout(HELD, &mut running).await;
        assert!(early.is_err(), "{tool} did not wait: {early:?}");
        drop(lock);
        running.await.unwrap_or_else(|e| panic!("{tool}: {e}"));
    }
}

/// Send `name` while `root` is locked, run `meanwhile` once it waits, then
/// release the lock and return the answer.
async fn call_across_a_change(
    root: &Path,
    name: &'static str,
    args: Value,
    meanwhile: impl FnOnce(),
) -> Result<String, String> {
    let client = in_process().await;
    let lock = ProjectLock::acquire(root).unwrap();
    let mut running = std::pin::pin!(call(&client, name, args));
    let early = tokio::time::timeout(HELD, &mut running).await;
    assert!(early.is_err(), "{name} did not wait: {early:?}");
    meanwhile();
    drop(lock);
    running.await
}

/// What to fix is decided once the edits before it are on disk.
// @spec CORE-057
#[tokio::test]
async fn fix_follows_a_change_made_while_it_waited() {
    let dir = project();
    let specs = "docs/intent/auth/auth-specs.md";
    let before = read(dir.path(), specs);
    let args = json!({"project_root": dir.path(), "apply": true});
    // Without its test, AUTH-001 is rightly marked open.
    call_across_a_change(dir.path(), "lid_fix", args, || {
        fs::write(dir.path().join("tests/auth.rs"), "").unwrap();
    })
    .await
    .unwrap();
    assert_eq!(read(dir.path(), specs), before);
}

// @spec CORE-057
#[tokio::test]
async fn init_refuses_a_project_created_while_it_waited() {
    let dir = tempfile::tempdir().unwrap();
    let index = dir.path().join("docs/arrows/index.yaml");
    let theirs = "schema_version: 2\narrows: {}\n";
    let args = json!({"path": dir.path()});
    let refused = call_across_a_change(dir.path(), "lid_init", args, || {
        fs::create_dir_all(index.parent().unwrap()).unwrap();
        fs::write(&index, theirs).unwrap();
    })
    .await
    .unwrap_err();
    assert!(refused.contains("already exists"), "{refused}");
    assert_eq!(fs::read_to_string(&index).unwrap(), theirs);
    assert!(!dir.path().join("AGENTS.md").exists());
}

#[tokio::test]
async fn new_text_for_an_unknown_spec_is_refused() {
    let dir = project();
    let specs = "docs/intent/auth/auth-specs.md";
    let before = read(dir.path(), specs);
    let args = json!({
        "project_root": dir.path(), "spec_id": "AUTH-999", "new_text": "The system shall.",
    });
    let refused = call(&in_process().await, "lid_update_spec_text", args)
        .await
        .unwrap_err();
    assert!(refused.contains("spec not found: AUTH-999"), "{refused}");
    assert_eq!(read(dir.path(), specs), before);
}

#[tokio::test]
async fn reading_and_a_dry_run_fix_do_not_wait_for_the_lock() {
    let client = in_process().await;
    let dir = project();
    let _lock = ProjectLock::acquire(dir.path()).unwrap();
    for tool in ["lid_fix", "lid_status", "lid_next_spec_id"] {
        let args = json!({"project_root": dir.path(), "segment_id": "auth"});
        tokio::time::timeout(Duration::from_secs(20), call(&client, tool, args))
            .await
            .unwrap_or_else(|_| panic!("{tool} waited for the lock"))
            .unwrap();
    }
}
