use std::path::Path;

use lid_core::edit::{self, EditError};
use lid_core::lock::LockedRepo;
use lid_core::model::{SegmentId, SpecId, SpecStatus};
use rmcp::model::ErrorData;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::McpToolError;
use crate::registry::RepoRegistry;

// ── lid_update_spec_status ────────────────────────────────────────────────────

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateSpecStatusInput {
    pub project_root: String,
    /// The spec ID to update (e.g. "AUTH-UI-001").
    pub spec_id: String,
    /// New status: "open", "implemented", or "deferred".
    pub status: String,
}

#[derive(Debug, Serialize)]
pub struct WriteResult {
    pub action: String,
    /// Something the edit did that the caller should know about, such as
    /// adding a spec ID below the file's `next:`. Absent when there is none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    pub rediscover_error: Option<String>,
}

pub async fn lid_update_spec_status(
    registry: &RepoRegistry,
    input: UpdateSpecStatusInput,
) -> Result<String, ErrorData> {
    let new_status = parse_status(&input.status).map_err(ErrorData::from)?;
    let spec_id = SpecId::parse(&input.spec_id)
        .map_err(|_| McpToolError::InvalidSpecId(input.spec_id.clone()))
        .map_err(ErrorData::from)?;

    let action = run_edit(registry, &input.project_root, move |repo| {
        edit::set_spec_status(repo, &spec_id, new_status)
    })
    .await?;
    write_result(action, registry, &input.project_root).await
}

// ── lid_update_spec_text ──────────────────────────────────────────────────────

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateSpecTextInput {
    pub project_root: String,
    /// The spec ID whose text to update (e.g. "AUTH-001").
    pub spec_id: String,
    /// The new requirement text (without the ID prefix).
    pub new_text: String,
}

pub async fn lid_update_spec_text(
    registry: &RepoRegistry,
    input: UpdateSpecTextInput,
) -> Result<String, ErrorData> {
    let spec_id = SpecId::parse(&input.spec_id)
        .map_err(|_| McpToolError::InvalidSpecId(input.spec_id.clone()))
        .map_err(ErrorData::from)?;

    let text = input.new_text;

    let action = run_edit(registry, &input.project_root, move |repo| {
        edit::set_spec_text(repo, &spec_id, &text)
    })
    .await?;
    write_result(action, registry, &input.project_root).await
}

// ── lid_add_spec ──────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AddSpecInput {
    pub project_root: String,
    /// The segment this spec belongs to (e.g. "auth").
    pub segment_id: String,
    /// The new spec ID (e.g. "AUTH-UI-042").
    pub spec_id: String,
    /// The requirement text (without the ID prefix).
    pub text: String,
    /// Optional heading in the specs file (e.g. "Sessions") to add the spec
    /// under, after its last spec. Without it the spec goes at the end.
    #[serde(default)]
    pub section: Option<String>,
}

pub async fn lid_add_spec(
    registry: &RepoRegistry,
    input: AddSpecInput,
) -> Result<String, ErrorData> {
    let spec_id = SpecId::parse(&input.spec_id)
        .map_err(|_| McpToolError::InvalidSpecId(input.spec_id.clone()))
        .map_err(ErrorData::from)?;
    let segment = SegmentId::parse(&input.segment_id.to_lowercase())
        .map_err(|_| McpToolError::InvalidSegmentId(input.segment_id.clone()))
        .map_err(ErrorData::from)?;
    let text = input.text.clone();
    let section = input.section.clone();

    let added = run_edit(registry, &input.project_root, move |repo| {
        edit::add_spec_in(repo, &segment, &spec_id, &text, section.as_deref())
    })
    .await?;
    let rediscover_error = registry.reload_error(Path::new(&input.project_root)).await;
    let out = WriteResult {
        action: added.action,
        warning: added.warning,
        rediscover_error,
    };
    serde_json::to_string_pretty(&out).map_err(|e| ErrorData::internal_error(e.to_string(), None))
}

// ── helpers ───────────────────────────────────────────────────────────────────

fn parse_status(s: &str) -> Result<SpecStatus, McpToolError> {
    match s.to_lowercase().as_str() {
        "open" => Ok(SpecStatus::Open),
        "implemented" => Ok(SpecStatus::Implemented),
        "deferred" => Ok(SpecStatus::Deferred),
        other => Err(McpToolError::InvalidStatus(other.to_owned())),
    }
}

/// Run a blocking edit on the locked project, as it is on disk now.
pub(crate) async fn run_edit<T, F>(
    registry: &RepoRegistry,
    project_root: &str,
    edit_fn: F,
) -> Result<T, ErrorData>
where
    T: Send + 'static,
    F: FnOnce(&LockedRepo) -> Result<T, EditError> + Send + 'static,
{
    registry
        .with_locked(project_root, edit_fn)
        .await?
        .map_err(|e| McpToolError::from(e).into())
}

/// Reload the project after an edit and render the tool result.
pub(crate) async fn write_result(
    action: String,
    registry: &RepoRegistry,
    project_root: &str,
) -> Result<String, ErrorData> {
    let rediscover_error = registry.reload_error(Path::new(project_root)).await;
    let out = WriteResult {
        action,
        warning: None,
        rediscover_error,
    };
    serde_json::to_string_pretty(&out).map_err(|e| ErrorData::internal_error(e.to_string(), None))
}
