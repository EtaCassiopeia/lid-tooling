//! `lidc`, as a subprocess.

use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;

use crate::norm::{Bag, bag, rel};

pub fn run(args: &[&str]) -> Output {
    Command::new(super::bin("lidc"))
        .args(args)
        .output()
        .expect("spawn lidc")
}

/// `lidc --root R --json check`, parsed.
pub fn check_json(root: &Path) -> Value {
    let out = run(&["--root", root.to_str().unwrap(), "--json", "check"]);
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "lidc --json check is not JSON ({e}): {}",
            String::from_utf8_lossy(&out.stdout)
        )
    })
}

pub fn findings(root: &Path) -> Bag {
    let v = check_json(root);
    bag(v["findings"].as_array().unwrap().iter().map(|f| {
        (
            f["check"].as_str().unwrap().to_owned(),
            f["severity"].as_str().unwrap().to_owned(),
            f["location"]["path"].as_str().map(|p| rel(root, p)),
            f["location"]["line"]
                .as_u64()
                .map(|l| usize::try_from(l).unwrap()),
        )
    }))
}
