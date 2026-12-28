//! One editor at a time: the lock every edit of a project holds.
//!
//! An edit reads files, changes the text and writes it back. [`LockedRepo`]
//! loads the project after taking its lock, so what the edit validates
//! against and what it patches are both current, and stay so until the
//! `LockedRepo` is dropped. The lock covers threads and processes, and the
//! system releases it when its holder dies.
//!
//! It only orders those who take it. A text editor or `git checkout` can
//! still write in between, and so can another machine that shares the
//! directory over a network.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::LidRepo;
use crate::error::{LidError, Result};
use crate::stamp::Fnv1a;

/// How long an edit waits for the ones before it.
const WAIT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(10);

/// The exclusive lock of the project in one directory, released on drop.
#[derive(Debug)]
#[must_use = "the lock is released when this is dropped"]
pub struct ProjectLock {
    _file: File,
}

impl ProjectLock {
    /// Take the lock of the project whose root directory is `root`, waiting
    /// up to 30 seconds. The project need not exist yet, but `root` must.
    ///
    /// Not reentrant: a thread that takes it twice waits for itself.
    ///
    /// # Errors
    /// [`LidError::Busy`] when another holder kept it all that time,
    /// [`LidError::Lock`] when nothing can be locked, and [`LidError::Io`]
    /// when `root` cannot be resolved.
    pub fn acquire(root: &Path) -> Result<Self> {
        Self::acquire_within(root, WAIT)
    }

    fn acquire_within(root: &Path, wait: Duration) -> Result<Self> {
        // The fallback file is named after the path, so every spelling of
        // the root has to give the same one.
        let root = std::fs::canonicalize(root).map_err(|source| LidError::Io {
            path: root.to_path_buf(),
            source,
        })?;
        let deadline = Instant::now() + wait;
        // The directory itself, so that nothing is created in the project.
        // `index.yaml` will not do: every write replaces it by a rename.
        let directory = File::open(&root).and_then(|dir| lock_by(dir, deadline));
        let locked = match directory {
            Err(e) if cannot_lock_directories(&e) => {
                let path = fallback_path(&root);
                open_fallback(&path)
                    .and_then(|file| lock_by(file, deadline))
                    .map_err(|source| LidError::Lock { path, source })?
            }
            directory => directory.map_err(|source| LidError::Lock {
                path: root.clone(),
                source,
            })?,
        };
        locked
            .map(|file| Self { _file: file })
            .ok_or(LidError::Busy { root, waited: wait })
    }
}

/// Whether `e` means that no process can lock this directory: always on
/// Windows, and on some network file systems. Any other error may be this
/// process's alone, and locking a file instead would not keep out one that
/// did lock the directory.
fn cannot_lock_directories(e: &io::Error) -> bool {
    /// What NFS answers when the directory is open for reading only.
    const EBADF: i32 = 9;
    cfg!(windows)
        || matches!(
            e.kind(),
            io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput
        )
        || e.raw_os_error() == Some(EBADF)
}

/// `file`, locked, or `None` when another holder still had it at `deadline`.
fn lock_by(file: File, deadline: Instant) -> io::Result<Option<File>> {
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(TryLockError::WouldBlock) if Instant::now() >= deadline => return Ok(None),
            Err(TryLockError::WouldBlock) => std::thread::sleep(POLL),
            Err(TryLockError::Error(e)) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(TryLockError::Error(e)) => return Err(e),
        }
    }
}

/// The file locked for `root` where the directory cannot be. It is never
/// deleted: a waiter may have it open, and would then hold a lock that the
/// next process, with a new file, does not see.
fn fallback_path(root: &Path) -> PathBuf {
    let mut hash = Fnv1a::default();
    hash.write(root.as_os_str().as_encoded_bytes());
    std::env::temp_dir().join(format!("lid-{}.lock", hash.hex()))
}

/// Reading comes first: it is enough to lock a file another user created.
fn open_fallback(path: &Path) -> io::Result<File> {
    File::open(path).or_else(|_| {
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
    })
}

/// A project loaded under its [`ProjectLock`], which it holds until dropped.
/// The functions that edit a project take one.
#[derive(Debug)]
pub struct LockedRepo {
    repo: LidRepo,
    /// `None` only for [`LockedRepo::unlocked`].
    _lock: Option<ProjectLock>,
}

impl LockedRepo {
    /// Find the project at or above `start`, take its lock and load it.
    ///
    /// # Errors
    /// Those of [`ProjectLock::acquire`] and [`LidRepo::discover`].
    pub fn open(start: &Path) -> Result<Self> {
        let root = LidRepo::find_root(start)?;
        let lock = ProjectLock::acquire(&root)?;
        Self::load(root, lock)
    }

    fn load(root: PathBuf, lock: ProjectLock) -> Result<Self> {
        let repo = LidRepo::discover(&root)?;
        // The index went away during the wait, and a project further up was
        // found instead: that one is not locked.
        if repo.root != root {
            return Err(LidError::NotALidRepo { start: root });
        }
        Ok(Self {
            repo,
            _lock: Some(lock),
        })
    }

    /// For tests that edit from a snapshot they made stale on purpose.
    #[cfg(test)]
    pub(crate) fn unlocked(repo: LidRepo) -> Self {
        Self { repo, _lock: None }
    }
}

impl Deref for LockedRepo {
    type Target = LidRepo;

    fn deref(&self) -> &LidRepo {
        &self.repo
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::edit::{UpdateSegment, update_segment};
    use crate::model::SegmentId;
    use crate::test_support::fixture_repo;

    const SHORT: Duration = Duration::from_millis(50);

    // @spec CORE-058
    #[test]
    fn a_lock_held_too_long_is_reported_and_can_be_taken_once_released() {
        let dir = tempfile::tempdir().unwrap();
        let held = ProjectLock::acquire(dir.path()).unwrap();
        let started = Instant::now();
        let err = ProjectLock::acquire_within(dir.path(), SHORT).unwrap_err();
        assert!(started.elapsed() >= SHORT);
        assert!(
            matches!(&err, LidError::Busy { root, waited }
                if *waited == SHORT && *root == dir.path().canonicalize().unwrap()),
            "{err:?}"
        );
        drop(held);
        drop(ProjectLock::acquire(dir.path()).unwrap());
        let left_behind = std::fs::read_dir(dir.path()).unwrap().count();
        assert_eq!(left_behind, 0, "locking must not add files to the project");
    }

    // @spec CORE-058
    #[test]
    fn an_edit_gives_up_after_30_seconds_and_says_so() {
        assert_eq!(WAIT, Duration::from_secs(30));
        let busy = LidError::Busy {
            root: PathBuf::from("/p"),
            waited: WAIT,
        };
        assert_eq!(
            busy.to_string(),
            "another edit of the project at /p is still running after 30 seconds; nothing was written, try again"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_root_reached_through_a_symlink_has_the_same_lock() {
        let dir = tempfile::tempdir().unwrap();
        let (root, link) = (dir.path().join("root"), dir.path().join("link"));
        std::fs::create_dir(&root).unwrap();
        std::os::unix::fs::symlink(&root, &link).unwrap();
        let _held = ProjectLock::acquire(&root).unwrap();
        assert!(matches!(
            ProjectLock::acquire_within(&link, SHORT),
            Err(LidError::Busy { .. })
        ));
    }

    #[test]
    fn a_missing_root_is_an_io_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            ProjectLock::acquire(&dir.path().join("nowhere")),
            Err(LidError::Io { .. })
        ));
    }

    /// Called directly, so that it runs where a directory can be locked too.
    #[test]
    fn the_fallback_file_excludes_a_second_holder() {
        let dir = tempfile::tempdir().unwrap();
        let path = fallback_path(dir.path());
        let open = || open_fallback(&path).unwrap();
        let held = lock_by(open(), Instant::now()).unwrap();
        assert!(held.is_some());
        assert!(lock_by(open(), Instant::now()).unwrap().is_none());
        drop(held);
        // Not at once: a process another test is starting may hold a copy of
        // the file until it runs its program.
        let soon = Instant::now() + Duration::from_secs(5);
        assert!(lock_by(open(), soon).unwrap().is_some());
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn only_an_error_every_process_gets_leads_to_the_fallback() {
        use io::ErrorKind::{InvalidInput, OutOfMemory, PermissionDenied, Unsupported};
        for kind in [Unsupported, InvalidInput] {
            assert!(cannot_lock_directories(&kind.into()), "{kind}");
        }
        assert!(cannot_lock_directories(&io::Error::from_raw_os_error(9)));
        for kind in [PermissionDenied, OutOfMemory] {
            let falls_back = cannot_lock_directories(&kind.into());
            assert_eq!(falls_back, cfg!(windows), "{kind}");
        }
    }

    #[test]
    fn each_root_has_its_own_fallback_file() {
        let name = |root: &str| fallback_path(Path::new(root));
        assert_eq!(name("/a"), name("/a"));
        assert_ne!(name("/a"), name("/b"));
    }

    /// The index went away while an edit waited, and a project further up
    /// was found instead.
    #[test]
    fn a_project_other_than_the_locked_one_is_not_loaded() {
        let (dir, _repo) = fixture_repo();
        let nested = dir.path().join("nested");
        std::fs::create_dir(&nested).unwrap();
        let nested = nested.canonicalize().unwrap();
        let lock = ProjectLock::acquire(&nested).unwrap();
        assert!(matches!(
            LockedRepo::load(nested.clone(), lock),
            Err(LidError::NotALidRepo { start }) if start == nested
        ));
    }

    // @spec CORE-057
    #[test]
    fn edits_from_two_threads_are_both_kept() {
        let (dir, _repo) = fixture_repo();
        let root = dir.path();
        for round in 0..50 {
            std::thread::scope(|s| {
                for id in ["auth", "billing"] {
                    s.spawn(move || {
                        let repo = LockedRepo::open(root).unwrap();
                        let update = UpdateSegment {
                            segment_id: SegmentId::parse(id).unwrap(),
                            status: None,
                            next: Some(format!("{id} {round}.")),
                            drift: None,
                            blocks: None,
                            children: None,
                            parent: None,
                        };
                        update_segment(&repo, &update).unwrap();
                    });
                }
            });
            let index = std::fs::read_to_string(root.join("docs/arrows/index.yaml")).unwrap();
            for id in ["auth", "billing"] {
                assert!(index.contains(&format!("{id} {round}.")), "{index}");
            }
        }
    }
}
