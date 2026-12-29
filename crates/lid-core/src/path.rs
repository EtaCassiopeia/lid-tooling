//! Paths as every tool shows them: relative to the project root and
//! `/`-separated on every OS. Paths that open files or build URIs stay
//! native.

use std::path::Path;

/// `path` with `/` separators.
#[must_use]
pub fn slash(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// `path` relative to `root` and `/`-separated; a path outside `root` keeps
/// its own form, with `/` separators.
#[must_use]
pub fn root_relative(path: &Path, root: &Path) -> String {
    slash(path.strip_prefix(root).unwrap_or(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slash_replaces_every_backslash() {
        assert_eq!(slash(Path::new(r"docs\intent\a.md")), "docs/intent/a.md");
        assert_eq!(slash(Path::new("docs/intent/a.md")), "docs/intent/a.md");
    }

    #[test]
    fn root_relative_strips_only_the_root() {
        let root = Path::new("/repo");
        for (path, expected) in [
            (r"/repo/docs\intent\a.md", "docs/intent/a.md"),
            ("/repository/a.md", "/repository/a.md"),
            (r"/elsewhere\a.md", "/elsewhere/a.md"),
            (r"docs\a.md", "docs/a.md"),
        ] {
            assert_eq!(root_relative(Path::new(path), root), expected);
        }
    }
}
