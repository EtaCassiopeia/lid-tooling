//! Paths as every tool shows them: a project file relative to the project root
//! and `/`-separated on every OS, and a full path without the Windows `\\?\`
//! prefix. Paths that open files or build URIs stay native.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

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

/// `path` without the Windows `\\?\` prefix `fs::canonicalize` adds, for
/// output only: a path that is compared with the project root or opened stays
/// canonical. The prefix is kept where the path could name another file
/// without it, and on a volume path, which has no other form. This works on
/// the text, so it is the same on every OS.
#[must_use]
pub fn plain(path: &Path) -> Cow<'_, Path> {
    path.to_str()
        .and_then(without_verbatim)
        .map_or(Cow::Borrowed(path), |p| Cow::Owned(PathBuf::from(p)))
}

/// `path` without its verbatim prefix, or `None` when it has none or needs it.
fn without_verbatim(path: &str) -> Option<String> {
    let rest = path.strip_prefix(r"\\?\")?;
    let (plain, names) = if let Some(share) = rest.strip_prefix(r"UNC\") {
        (format!(r"\\{share}"), share)
    } else {
        let (drive, names) = rest.split_once('\\')?;
        let is_drive = matches!(drive.as_bytes(), [letter, b':'] if letter.is_ascii_alphabetic());
        (is_drive.then(|| rest.to_owned())?, names)
    };
    (!names.split('\\').any(needs_verbatim)).then_some(plain)
}

/// Whether Windows reads the file name `name` as another one in a path
/// without the prefix: it drops final dots and spaces, takes `/` for a
/// separator, and reads `aux` or `com1.txt` as a device.
fn needs_verbatim(name: &str) -> bool {
    if name.ends_with(['.', ' ']) || name.contains('/') {
        return true;
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let stem = stem.to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    ["COM", "LPT"]
        .iter()
        .filter_map(|port| stem.strip_prefix(port))
        .any(|n| {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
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

    fn plain_str(path: &str) -> String {
        plain(Path::new(path)).to_str().unwrap().to_owned()
    }

    // @spec XS-019
    #[test]
    fn plain_drops_a_prefix_the_path_does_not_need() {
        let long = format!(r"C:\{}", [r"a-long-folder-name"; 20].join(r"\"));
        assert!(long.len() > 260);
        for (path, expected) in [
            (r"\\?\C:\work\p", r"C:\work\p"),
            (r"\\?\C:\", r"C:\"),
            (r"\\?\UNC\server\share\p", r"\\server\share\p"),
            (r"\\?\C:\console\com10\nul-1", r"C:\console\com10\nul-1"),
            (&format!(r"\\?\{long}"), &long),
        ] {
            assert_eq!(plain_str(path), expected);
        }
    }

    // @spec XS-019
    #[test]
    fn plain_keeps_a_prefix_the_path_needs() {
        for path in [
            r"\\?\C:\work\aux\p",
            r"\\?\C:\work\Com1.txt",
            r"\\?\C:\work\nul .txt",
            r"\\?\C:\work.\p",
            r"\\?\C:\work \p",
            r"\\?\C:\work\..\p",
            r"\\?\C:\work/p",
            r"\\?\UNC\server\share\lpt9",
            r"\\?\Volume{b75e2c83-0000-0000-0000-602f00000000}\p",
            r"\\?\C:",
        ] {
            assert_eq!(plain_str(path), path);
        }
    }

    #[test]
    fn plain_leaves_other_paths_alone() {
        for path in [r"C:\work\p", r"\\server\share", "/work/p", "docs/a.md", ""] {
            assert_eq!(plain_str(path), path);
        }
    }

    // @spec XS-019
    #[cfg(windows)]
    #[test]
    fn the_plain_form_of_a_canonical_path_leads_to_the_same_file() {
        let dir = tempfile::tempdir().unwrap();
        let canonical = std::fs::canonicalize(dir.path()).unwrap();
        let shown = plain(&canonical);
        assert!(!shown.to_str().unwrap().contains(r"\\?\"), "{shown:?}");
        assert_eq!(std::fs::canonicalize(&shown).unwrap(), canonical);
    }
}
