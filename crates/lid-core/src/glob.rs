//! Searching for the files a glob pattern matches.
//!
//! `*` matches within a path component and `**` across them. Hidden and
//! ignored files are searched too, since a pattern may name build output.
//! Symbolic links are followed. `.git` and `node_modules` are skipped unless
//! the pattern names them.

use std::path::{Component, Path, PathBuf};

/// Why a glob gave no files. The pattern is left to the caller to name.
#[derive(Debug, thiserror::Error)]
pub(crate) enum GlobError {
    #[error("invalid pattern: {0}")]
    Pattern(String),
    /// A directory the search could not read.
    #[error("{0}")]
    Walk(String),
    #[error("no file matches")]
    NoMatch,
}

/// Directories a glob skips unless it names them: they can be large and
/// hold nothing of the project's own.
const PRUNED_DIRS: [&str; 2] = [".git", "node_modules"];

/// Whether `s` holds a glob character: the components of a pattern before
/// the first that does are read literally.
#[must_use]
pub fn is_glob(s: &str) -> bool {
    s.contains(['*', '?', '[', '{'])
}

/// Every file `pattern` matches, sorted, relative to `base` unless absolute.
///
/// # Errors
/// An invalid pattern, one that matches no file, or any directory the search
/// cannot read: leaving its files out would hide them.
pub(crate) fn expand(base: &Path, pattern: &str) -> Result<Vec<PathBuf>, GlobError> {
    let mut files = search(base, pattern, Depth::Full)?.collect::<Result<Vec<_>, _>>()?;
    if files.is_empty() {
        return Err(GlobError::NoMatch);
    }
    files.sort();
    Ok(files)
}

/// Check that `pattern` matches a file, stopping at the first.
///
/// # Errors
/// An invalid pattern, or no match. When part of the tree could not be read
/// the error says so, since a match may be there.
pub(crate) fn require_match(base: &Path, pattern: &str) -> Result<(), GlobError> {
    let mut unread = None;
    for found in search(base, pattern, Depth::OfPattern)? {
        match found {
            Ok(_) => return Ok(()),
            Err(e) => {
                unread.get_or_insert(e);
            }
        }
    }
    Err(unread.unwrap_or(GlobError::NoMatch))
}

/// How deep a search goes. It decides which unreadable directories it meets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Depth {
    Full,
    /// No deeper than the pattern can match.
    OfPattern,
}

/// The files `pattern` matches, in walk order, and each directory that could
/// not be read as an error.
fn search(
    base: &Path,
    pattern: &str,
    depth: Depth,
) -> Result<impl Iterator<Item = Result<PathBuf, GlobError>>, GlobError> {
    let pattern_path = Path::new(pattern);
    // Walk from the deepest directory the pattern names with no glob in it,
    // and match only the rest of the pattern, relative to that directory: the
    // base may itself hold glob characters, and `.` components never appear
    // in walked paths.
    let mut walk_root = if pattern_path.is_absolute() {
        PathBuf::new()
    } else {
        base.to_path_buf()
    };
    let mut rest = Vec::new();
    for c in pattern_path.components() {
        if c == Component::CurDir {
            continue;
        }
        let part = c.as_os_str().to_string_lossy();
        if rest.is_empty() && !is_glob(&part) {
            walk_root.push(c);
        } else {
            rest.push(part.into_owned());
        }
    }
    let glob = globset::GlobBuilder::new(&rest.join("/"))
        .literal_separator(true)
        .build()
        .map_err(|e| GlobError::Pattern(e.kind().to_string()))?
        .compile_matcher();
    if !walk_root.is_dir() {
        return Err(GlobError::NoMatch);
    }
    let full = base.join(pattern_path);
    let pruned: Vec<&str> = PRUNED_DIRS
        .into_iter()
        .filter(|d| !full.components().any(|c| c.as_os_str() == *d))
        .collect();
    let bounded = depth == Depth::OfPattern && !rest.iter().any(|part| part == "**");
    let walk = ignore::WalkBuilder::new(&walk_root)
        .max_depth(bounded.then_some(rest.len()))
        .standard_filters(false)
        .follow_links(true)
        .filter_entry(move |e| {
            !(e.file_type().is_some_and(|t| t.is_dir())
                && pruned.iter().any(|d| e.file_name() == *d))
        })
        .build();
    Ok(walk.filter_map(move |entry| {
        let entry = match entry {
            Ok(entry) => entry,
            // A dangling symlink or a symlink loop hides no file.
            Err(e) if is_dangling_or_loop(&e) => return None,
            Err(e) => return Some(Err(GlobError::Walk(e.to_string()))),
        };
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            return None;
        }
        let path = entry.into_path();
        let matched = path
            .strip_prefix(&walk_root)
            .is_ok_and(|r| glob.is_match(r.to_string_lossy().replace('\\', "/")));
        matched.then_some(Ok(path))
    }))
}

fn is_dangling_or_loop(e: &ignore::Error) -> bool {
    match e {
        ignore::Error::Loop { .. } => true,
        ignore::Error::WithPath { err, .. }
        | ignore::Error::WithDepth { err, .. }
        | ignore::Error::WithLineNumber { err, .. } => is_dangling_or_loop(err),
        _ => e
            .io_error()
            .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound),
    }
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn an_unreadable_directory_matters_only_without_a_match() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        // One on each side of the match, so that either walk order meets one.
        let locked = [root.join("r/a"), root.join("r/z")];
        let chmod = |mode| {
            for d in &locked {
                fs::set_permissions(d, fs::Permissions::from_mode(mode)).unwrap();
            }
        };
        for d in &locked {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(root.join("r/m.xml"), "").unwrap();
        chmod(0o000);
        // Running as root, permissions do not lock anything out.
        let is_root = fs::read_dir(&locked[0]).is_ok();
        let matched = require_match(root, "r/**/*.xml");
        let unmatched = require_match(root, "r/**/*.json");
        let too_deep = require_match(root, "*/*.json");
        chmod(0o755);
        assert!(matched.is_ok(), "{matched:?}");
        if !is_root {
            assert!(
                matches!(unmatched, Err(GlobError::Walk(_))),
                "{unmatched:?}"
            );
        }
        assert!(matches!(too_deep, Err(GlobError::NoMatch)), "{too_deep:?}");
        let readable = require_match(root, "r/**/*.json");
        assert!(matches!(readable, Err(GlobError::NoMatch)), "{readable:?}");
    }
}
