//! Which file a path names, when the path may go through symlinks or name a
//! file that does not exist yet, and which URI and text it has for the
//! client. These functions read the file system.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use lid_core::path::plain;
use lid_core::{DocStore, LidRepo};
use tower_lsp::lsp_types::Url;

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

/// The order in which buffers opened as `path` stand for one file, the
/// lowest first: a path the project loaded, then one that is not a link.
pub(crate) fn buffer_rank(repo: &LidRepo, path: &Path) -> (bool, bool) {
    // Source files are not loaded documents, and are scanned under their real
    // path only.
    let is_link = under_root(&repo.root, path).is_none_or(|p| p != resolved(path));
    (repo.loaded_path(path).is_none(), is_link)
}

/// The client's workspace root.
#[derive(Debug)]
pub(crate) struct ClientRoot {
    resolved: PathBuf,
    /// As the client spells it.
    spelled: PathBuf,
}

impl ClientRoot {
    /// `None` when `spelled` is not on disk.
    pub(crate) fn new(spelled: &Path) -> Option<Self> {
        Some(Self {
            resolved: std::fs::canonicalize(spelled).ok()?,
            spelled: spelled.to_path_buf(),
        })
    }

    /// `path` as the client spells it (`/var/...`, not `/private/var/...`),
    /// when it lies under the root; else its plain form.
    fn path(&self, path: &Path) -> PathBuf {
        path.strip_prefix(&self.resolved)
            .map_or_else(|_| plain(path).into_owned(), |rest| self.spelled.join(rest))
    }
}

/// The project's files as the client has them, for one request: an open file
/// is its buffer, under the URI the client opened it by. Each file has one
/// URI, whatever paths the project loads it under, so that an edit is not
/// made twice.
#[derive(Debug)]
pub(crate) struct ProjectFiles<'a> {
    client_root: Option<&'a ClientRoot>,
    /// The open files by resolved path.
    buffers: HashMap<PathBuf, (Url, Arc<String>)>,
    /// The URIs given to closed files, by resolved path.
    closed: RefCell<HashMap<PathBuf, Url>>,
}

impl<'a> ProjectFiles<'a> {
    /// The files of `repo` for a request from the document `request`, or for
    /// one that comes from no document.
    pub(crate) fn new(
        repo: &LidRepo,
        store: &DocStore,
        client_root: Option<&'a ClientRoot>,
        request: Option<&Url>,
    ) -> Self {
        let mut open: Vec<_> = store
            .snapshot_all()
            .into_iter()
            .filter_map(|doc| {
                let uri = Url::parse(&doc.uri).ok()?;
                // `to_file_path` ignores the scheme, and an old revision of a
                // file (`git:`) is not the file.
                if uri.scheme() != "file" {
                    return None;
                }
                let path = uri.to_file_path().ok()?;
                let real = resolved(&path);
                let rank = (request != Some(&uri), buffer_rank(repo, &path));
                Some((rank, uri, real, Arc::clone(&doc.text)))
            })
            .collect();
        // A file open under several paths is edited in one buffer: the one the
        // request came from, else one under a path the project loaded.
        open.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        let mut buffers = HashMap::new();
        for (_, uri, real, text) in open {
            buffers.entry(real).or_insert((uri, text));
        }
        Self {
            client_root,
            buffers,
            closed: RefCell::default(),
        }
    }

    /// The URI of the file the project loaded at `path`. A closed file loaded
    /// under several paths keeps the first one asked for.
    pub(crate) fn uri(&self, path: &Path) -> Option<Url> {
        let real = resolved(path);
        if let Some((uri, _)) = self.buffers.get(&real) {
            return Some(uri.clone());
        }
        if let Some(uri) = self.closed.borrow().get(&real) {
            return Some(uri.clone());
        }
        let uri = client_uri(self.client_root, path)?;
        self.closed.borrow_mut().insert(real, uri.clone());
        Some(uri)
    }

    /// The text of the file at `path` when it is open.
    pub(crate) fn buffer(&self, path: &Path) -> Option<&str> {
        let (_, text) = self.buffers.get(&resolved(path))?;
        Some(text)
    }

    /// The URI of the file at `path` and its text: the buffer when it is
    /// open, else the file on disk. `None` when it is not readable, for a
    /// caller that can answer without the file; see [`Self::try_read`].
    pub(crate) fn read(&self, path: &Path) -> Option<(Url, Arc<String>)> {
        let read = self
            .try_read(path)
            .inspect_err(|e| tracing::warn!(path = %plain(path).display(), "not readable: {e}"))
            .ok()?;
        if read.is_none() {
            tracing::warn!(path = %plain(path).display(), "not readable: it is gone");
        }
        read
    }

    /// Like [`Self::read`], but `None` only when no file is there any more.
    ///
    /// # Errors
    ///
    /// The file exists, or may exist, and cannot be read.
    pub(crate) fn try_read(&self, path: &Path) -> io::Result<Option<(Url, Arc<String>)>> {
        if let Some(buffer) = self.buffers.get(&resolved(path)) {
            return Ok(Some(buffer.clone()));
        }
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if is_gone(path, &e) => return Ok(None),
            Err(e) => return Err(e),
        };
        let uri = self
            .uri(path)
            .ok_or_else(|| io::Error::other("its path has no file URI"))?;
        Ok(Some((uri, Arc::new(text))))
    }
}

/// Whether reading `path` failed with `error` because no file is there. Not
/// `!path.is_file()`, which also holds when a folder above it is not
/// searchable. A folder is asked for by its metadata: Windows reports one as
/// "permission denied".
fn is_gone(path: &Path, error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    ) || std::fs::metadata(path).is_ok_and(|m| m.is_dir())
}

/// The URI of `path` as the client spells it: rebased onto its workspace root
/// when there is one and `path` lies under it.
pub(crate) fn client_uri(root: Option<&ClientRoot>, path: &Path) -> Option<Url> {
    Url::from_file_path(client_path(root, path)).ok()
}

/// `path` for the client: as [`ClientRoot::path`] gives it when there is a
/// workspace root, else its plain form.
pub(crate) fn client_path(root: Option<&ClientRoot>, path: &Path) -> PathBuf {
    root.map_or_else(|| plain(path).into_owned(), |root| root.path(path))
}

#[cfg(test)]
impl ProjectFiles<'_> {
    /// The files for a request that comes from no document.
    pub(crate) fn of(repo: &LidRepo, store: &DocStore) -> Self {
        Self::new(repo, store, None, None)
    }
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

    // @spec CORE-055
    #[cfg(unix)]
    #[test]
    fn the_buffer_of_a_file_deleted_from_disk_is_still_found() {
        let (_dir, top) = temp();
        let (root, alias) = (top.join("root"), top.join("alias"));
        let rel = "docs/intent/auth/auth-specs.md";
        for (path, text) in [
            ("docs/arrows/index.yaml", "schema_version: 2\narrows: {}\n"),
            (rel, "- [ ] **AUTH-001**: saved.\n"),
        ] {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        std::os::unix::fs::symlink(&root, &alias).unwrap();
        let repo = LidRepo::discover(&root).unwrap();
        let store = DocStore::new();
        let uri = Url::from_file_path(alias.join(rel)).unwrap();
        store.upsert(uri.as_str(), "unsaved".to_owned(), 1);
        fs::remove_dir_all(root.join("docs/intent/auth")).unwrap();
        let (found, text) = ProjectFiles::of(&repo, &store)
            .read(&root.join(rel))
            .unwrap();
        assert_eq!((found, text.as_str()), (uri, "unsaved"));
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

    // @spec XS-019
    #[test]
    fn a_path_outside_the_client_root_has_no_verbatim_prefix() {
        let (_dir, top) = temp();
        let path = Path::new(r"\\?\C:\p\a.md");
        let root = ClientRoot::new(&top).unwrap();
        for root in [None, Some(&root)] {
            assert_eq!(client_path(root, path), Path::new(r"C:\p\a.md"));
        }
        assert_eq!(
            client_path(Some(&root), &top.join("a.md")),
            top.join("a.md")
        );
    }
}
