use std::path::{Component, Path, PathBuf};

use lid_core::{LidError, LidRepo};

use crate::error::McpToolError;

/// Loads LID projects for the tools.
///
/// Every call reads the project from disk. Agents edit spec files, design docs
/// and code with their own file tools between calls, and the server gets no
/// file events, so a kept snapshot would answer from files that have changed.
#[derive(Debug, Default)]
pub struct RepoRegistry;

impl RepoRegistry {
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    /// Discover the project containing `path`, as it is on disk now.
    pub async fn load(&self, path: &str) -> Result<LidRepo, McpToolError> {
        let canonical =
            std::fs::canonicalize(path).map_err(|_| McpToolError::NotALidRepo(path.to_owned()))?;

        tokio::task::spawn_blocking(move || LidRepo::discover(&canonical))
            .await
            .map_err(|e| McpToolError::NotALidRepo(e.to_string()))?
            .map_err(|e| match e {
                LidError::NotALidRepo { .. } => McpToolError::NotALidRepo(path.to_owned()),
                LidError::UnsupportedSchemaVersion { found, supported } => {
                    McpToolError::UnsupportedSchemaVersion { found, supported }
                }
                other => McpToolError::NotALidRepo(other.to_string()),
            })
    }

    /// Resolve `path`, relative to the root of the project containing
    /// `project_root`, to a file inside that project.
    ///
    /// Refuses absolute paths and `..`, and canonicalizes the result so a
    /// symlink cannot lead out of the project. `project_root` must be in a
    /// LID project; any other directory is refused.
    pub async fn resolve_file(
        &self,
        project_root: &str,
        path: &str,
    ) -> Result<PathBuf, McpToolError> {
        let rel = Path::new(path);
        if rel
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(McpToolError::PathOutsideProject(format!(
                "'{path}' must be relative to the project root, without '..'"
            )));
        }
        // LID never reads hidden files (docs/project-layout.md §Ignore rules),
        // and they are where secrets live: `.env`, `.git/config`, `.npmrc`.
        if rel
            .components()
            .any(|c| matches!(c, Component::Normal(n) if n.to_string_lossy().starts_with('.')))
        {
            return Err(McpToolError::PathOutsideProject(format!(
                "'{path}' is a hidden file or under a hidden directory"
            )));
        }
        let root = self.load(project_root).await?.root;
        let root = std::fs::canonicalize(&root)?;
        let file = std::fs::canonicalize(root.join(rel))?;
        if !file.starts_with(&root) {
            return Err(McpToolError::PathOutsideProject(path.to_owned()));
        }
        Ok(file)
    }

    /// Load the project at `root` after a write, returning why it no longer
    /// loads, if it doesn't, so the write tool can report it.
    pub async fn reload_error(&self, root: &Path) -> Option<String> {
        self.load(&root.to_string_lossy())
            .await
            .err()
            .map(|e| e.to_string())
    }
}
