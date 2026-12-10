//! Drivers for each surface, reduced to [`crate::norm::Norm`].

pub mod cli;
pub mod core;
pub mod lsp;
pub mod mcp;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;

/// Packages already built by this test process.
static BUILT: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());

/// Path of a workspace binary, built from the current sources.
///
/// Integration tests only get `CARGO_BIN_EXE_*` for their own package, so the
/// harness builds the binary's package itself, once per test process. Cargo
/// makes that a no-op when nothing changed, and it keeps a stale binary from
/// being tested against changed sources, as under cargo-mutants. Set
/// `LID_BIN_DIR` to test prebuilt binaries instead.
pub fn bin(name: &str) -> PathBuf {
    if let Ok(dir) = std::env::var("LID_BIN_DIR") {
        return PathBuf::from(dir).join(name);
    }
    let package = match name {
        "lidc" => "lid-cli",
        "lid-mcp" => "lid-mcp",
        "lid-lsp" => "lid-lsp",
        other => panic!("unknown binary {other}"),
    };
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    {
        let mut built = BUILT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !built.contains(package) {
            let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
            let status = Command::new(cargo)
                .args(["build", "--quiet", "-p", package, "--bins"])
                .current_dir(&workspace)
                .status()
                .expect("run cargo build");
            assert!(status.success(), "cargo build -p {package} failed");
            built.insert(package);
        }
    }
    let target =
        std::env::var("CARGO_TARGET_DIR").map_or_else(|_| workspace.join("target"), PathBuf::from);
    target.join("debug").join(name)
}
