//! `lidc` commands that write, run while something else edits the project.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

use lid_core::lock::ProjectLock;

/// Long enough for a command that does not wait for the lock to finish.
const HELD: Duration = Duration::from_secs(1);

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

/// AUTH-001 is implemented and tested; AUTH-002 is tested but marked open,
/// which `lidc fix` changes.
fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "docs/arrows/index.yaml",
        "schema_version: 2\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n",
    );
    write(root, "docs/arrows/auth.md", "# auth\n");
    write(
        root,
        "docs/intent/auth/auth-specs.md",
        "# auth\n\n- [x] **AUTH-001**: The system shall log in.\n- [ ] **AUTH-002**: The system shall log out.\n",
    );
    write(
        root,
        "tests/auth.rs",
        "// @spec AUTH-001\n#[test]\nfn logs_in() {}\n\n// @spec AUTH-002\n#[test]\nfn logs_out() {}\n",
    );
    dir
}

fn spawn(root: &Path, args: &[&str]) -> Child {
    Command::new(env!("CARGO_BIN_EXE_lidc"))
        .arg("--root")
        .arg(root)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

/// Run `args` while the project is locked, check that it waits, then release
/// the lock and return what it did.
fn run_across_a_lock(root: &Path, args: &[&str]) -> Output {
    let lock = ProjectLock::acquire(root).unwrap();
    let mut child = spawn(root, args);
    std::thread::sleep(HELD);
    assert!(
        child.try_wait().unwrap().is_none(),
        "lidc {args:?} did not wait"
    );
    drop(lock);
    child.wait_with_output().unwrap()
}

// @spec CORE-057
#[test]
fn stamp_waits_for_an_edit_in_progress() {
    let dir = project();
    let out = run_across_a_lock(dir.path(), &["stamp", "AUTH-001"]);
    assert!(out.status.success(), "{out:?}");
    let stamps = fs::read_to_string(dir.path().join("docs/arrows/stamps.yaml")).unwrap();
    assert!(stamps.contains("AUTH-001"), "{stamps}");
}

// @spec CORE-057
#[test]
fn fix_apply_waits_for_an_edit_in_progress() {
    let dir = project();
    let out = run_across_a_lock(dir.path(), &["fix", "--apply"]);
    assert!(out.status.success(), "{out:?}");
    let specs = fs::read_to_string(dir.path().join("docs/intent/auth/auth-specs.md")).unwrap();
    assert!(specs.contains("- [x] **AUTH-002**"), "{specs}");
}

/// What to fix is decided once the edits before it are on disk.
// @spec CORE-057
#[test]
fn fix_apply_follows_a_change_made_while_it_waited() {
    let dir = project();
    let specs = dir.path().join("docs/intent/auth/auth-specs.md");
    let before = fs::read_to_string(&specs).unwrap();
    let lock = ProjectLock::acquire(dir.path()).unwrap();
    let mut child = spawn(dir.path(), &["fix", "--apply"]);
    std::thread::sleep(HELD);
    assert!(child.try_wait().unwrap().is_none(), "fix did not wait");
    // Without its test, AUTH-002 is rightly marked open.
    let one_test = "// @spec AUTH-001\n#[test]\nfn logs_in() {}\n";
    write(dir.path(), "tests/auth.rs", one_test);
    drop(lock);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(fs::read_to_string(&specs).unwrap(), before);
}

/// Takes the full 30 seconds.
// @spec CORE-058
#[test]
fn an_edit_that_waited_too_long_exits_2_and_writes_nothing() {
    let dir = project();
    let _lock = ProjectLock::acquire(dir.path()).unwrap();
    let out = spawn(dir.path(), &["stamp", "AUTH-001"])
        .wait_with_output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("is still running after 30 seconds"), "{err}");
    assert!(!dir.path().join("docs/arrows/stamps.yaml").exists());
}

#[test]
fn a_dry_run_fix_does_not_wait() {
    let dir = project();
    let _lock = ProjectLock::acquire(dir.path()).unwrap();
    let out = spawn(dir.path(), &["fix"]).wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("AUTH-002"), "{text}");
}

/// The index appears while `init` waits: it must look again, not go on with
/// what it saw before.
// @spec CORE-057
#[test]
fn init_refuses_a_project_created_while_it_waited() {
    let dir = tempfile::tempdir().unwrap();
    let index = "schema_version: 2\narrows: {}\n";
    let lock = ProjectLock::acquire(dir.path()).unwrap();
    let mut child = spawn(dir.path(), &["init"]);
    std::thread::sleep(HELD);
    assert!(child.try_wait().unwrap().is_none(), "init did not wait");
    write(dir.path(), "docs/arrows/index.yaml", index);
    drop(lock);
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("already exists"), "{err}");
    let kept = fs::read_to_string(dir.path().join("docs/arrows/index.yaml")).unwrap();
    assert_eq!(kept, index);
    assert!(!dir.path().join("AGENTS.md").exists());
}

// @spec CORE-057
#[test]
fn one_of_two_inits_is_refused() {
    for round in 0..10 {
        let dir = tempfile::tempdir().unwrap();
        let children = ["alpha", "beta"].map(|s| (s, spawn(dir.path(), &["init", "--segment", s])));
        let done = children.map(|(s, c)| (s, c.wait_with_output().unwrap()));
        let ok: Vec<&str> = done
            .iter()
            .filter(|(_, out)| out.status.success())
            .map(|(s, _)| *s)
            .collect();
        let [winner] = ok[..] else {
            panic!("round {round}: exactly one init must succeed, got {done:?}");
        };
        let index = fs::read_to_string(dir.path().join("docs/arrows/index.yaml")).unwrap();
        assert!(index.contains(&format!("  {winner}:\n")), "{index}");
        for (segment, out) in &done {
            for tree in ["docs/arrows", "docs/intent"] {
                let exists = dir.path().join(tree).join(segment).exists();
                assert_eq!(exists, *segment == winner, "{tree}/{segment}: {out:?}");
            }
        }
    }
}
