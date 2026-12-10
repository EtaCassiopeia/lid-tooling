use std::path::Path;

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

    /// Load the project at `root` after a write, returning why it no longer
    /// loads, if it doesn't, so the write tool can report it.
    pub async fn reload_error(&self, root: &Path) -> Option<String> {
        self.load(&root.to_string_lossy())
            .await
            .err()
            .map(|e| e.to_string())
    }
}
