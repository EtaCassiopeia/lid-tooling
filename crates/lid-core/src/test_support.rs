//! Shared fixtures for unit tests.
#![allow(clippy::unwrap_used)]

use std::path::Path;

use crate::LidRepo;
use crate::lock::LockedRepo;

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let dest = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &dest);
        } else {
            std::fs::copy(entry.path(), dest).unwrap();
        }
    }
}

/// A tempdir copy of `extensions/test-fixtures/lid-project` with a comment
/// line added to `index.yaml`, loaded as a repo.
#[allow(clippy::unwrap_used)]
pub(crate) fn fixture_repo() -> (tempfile::TempDir, LockedRepo) {
    let src =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extensions/test-fixtures/lid-project");
    let dir = tempfile::tempdir().unwrap();
    copy_dir(&src, dir.path());
    let index = dir.path().join("docs/arrows/index.yaml");
    let raw = std::fs::read_to_string(&index).unwrap();
    let raw = raw.replacen("arrows:\n", "# keep me\narrows:\n", 1);
    std::fs::write(&index, raw).unwrap();
    let repo = LidRepo::discover(dir.path()).unwrap();
    (dir, LockedRepo::unlocked(repo))
}
