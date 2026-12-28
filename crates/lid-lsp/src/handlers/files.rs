//! Which file a path names, when the path may go through symlinks or name a
//! file that does not exist yet. These functions read the file system.

use std::path::{Path, PathBuf};

/// `path` with its deepest existing ancestor canonicalized, so a file that is
/// not on disk, in a folder that may not be either, still lies under the root.
pub(crate) fn resolved(path: &Path) -> PathBuf {
    path.ancestors()
        .find_map(|dir| {
            let canonical = std::fs::canonicalize(dir).ok()?;
            let rest = path.strip_prefix(dir).ok()?;
            // Joining an empty path adds a trailing slash, which ignore
            // patterns for a file name do not match.
            Some(if rest.as_os_str().is_empty() {
                canonical
            } else {
                canonical.join(rest)
            })
        })
        .unwrap_or_else(|| path.to_path_buf())
}

/// `path` with the part that leads to the canonical `root` replaced by
/// `root`, or `None` when it does not lead there. Links below the root are
/// kept: a linked file is known by the path of its link.
pub(crate) fn under_root(root: &Path, path: &Path) -> Option<PathBuf> {
    // The nearest match: a project opened through a link inside it that leads
    // back to the root has the root twice in its paths.
    let top = path
        .ancestors()
        .find(|dir| *dir == root || dir.canonicalize().is_ok_and(|real| real == root))?;
    Some(root.join(path.strip_prefix(top).ok()?))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use std::fs;

    /// A canonical temp folder.
    fn temp() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = fs::canonicalize(dir.path()).unwrap();
        (dir, path)
    }

    #[cfg(unix)]
    #[test]
    fn resolved_follows_links_as_far_as_the_path_exists() {
        let (_dir, top) = temp();
        fs::create_dir_all(top.join("real/sub")).unwrap();
        fs::write(top.join("real/sub/a.md"), "").unwrap();
        std::os::unix::fs::symlink(top.join("real"), top.join("alias")).unwrap();
        for below in ["sub/a.md", "sub/new.md", "no/such/new.md"] {
            // As strings: `Path` equality ignores a trailing slash.
            assert_eq!(
                resolved(&top.join("alias").join(below)).as_os_str(),
                top.join("real").join(below).as_os_str()
            );
        }
    }

    #[test]
    fn a_path_outside_the_root_is_not_under_it() {
        let (_dir, top) = temp();
        fs::create_dir_all(top.join("root")).unwrap();
        assert_eq!(under_root(&top.join("root"), &top.join("other/a.md")), None);
    }

    #[cfg(unix)]
    #[test]
    fn under_root_replaces_the_link_to_the_root_and_keeps_those_below_it() {
        let (_dir, top) = temp();
        let root = top.join("root");
        fs::create_dir_all(root.join("shared")).unwrap();
        std::os::unix::fs::symlink(&root, top.join("alias")).unwrap();
        std::os::unix::fs::symlink("shared", root.join("linked")).unwrap();
        for spelled in [&root, &top.join("alias")] {
            assert_eq!(
                under_root(&root, &spelled.join("linked/new.md")),
                Some(root.join("linked/new.md"))
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn under_root_takes_the_nearest_ancestor_that_is_the_root() {
        let (_dir, root) = temp();
        std::os::unix::fs::symlink(&root, root.join("loop")).unwrap();
        assert_eq!(
            under_root(&root, &root.join("loop/docs/new.md")),
            Some(root.join("docs/new.md"))
        );
    }
}
