use lid_core::edit;
use lid_core::model::SegmentId;
use rmcp::model::ErrorData;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::error::McpToolError;
use crate::registry::RepoRegistry;
use crate::tools::write_spec::{run_edit, write_result};

// ── lid_read_file ─────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReadFileInput {
    pub project_root: String,
    /// Path to the file, relative to the project root (the directory holding
    /// `docs/`, found from `project_root`), e.g.
    /// `"docs/intent/auth/auth-design.md"`. Absolute paths, `..`, hidden
    /// files and symlinks leading out of the project are refused.
    pub path: String,
}

pub async fn lid_read_file(
    registry: &RepoRegistry,
    input: ReadFileInput,
) -> Result<String, ErrorData> {
    let file_path = registry
        .resolve_file(&input.project_root, &input.path)
        .await
        .map_err(ErrorData::from)?;
    tokio::fs::read_to_string(&file_path)
        .await
        .map_err(McpToolError::Io)
        .map_err(ErrorData::from)
}

// ── lid_append_to_design_doc ──────────────────────────────────────────────────

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AppendToDesignDocInput {
    pub project_root: String,
    /// The segment whose design doc to append to (e.g. `"auth"`).
    pub segment_id: String,
    /// Markdown content to append, at the end of the doc. Start it with its
    /// own `## ` heading: without one it joins the doc's last section, which
    /// in a new doc is `## Decisions & Alternatives`. A blank line is
    /// inserted before the content when the file already exists.
    pub content: String,
}

pub async fn lid_append_to_design_doc(
    registry: &RepoRegistry,
    input: AppendToDesignDocInput,
) -> Result<String, ErrorData> {
    let seg = input.segment_id.to_lowercase();
    let id = SegmentId::parse(&seg)
        .map_err(|e| McpToolError::InvalidSegmentId(format!("'{seg}': {e}")))
        .map_err(ErrorData::from)?;

    let content = input.content;

    let action = run_edit(registry, &input.project_root, move |repo| {
        edit::append_to_design_doc(repo, &id, &content)
    })
    .await?;
    write_result(action, None, registry, &input.project_root).await
}
