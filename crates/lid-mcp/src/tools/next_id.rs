use rmcp::model::ErrorData;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::McpToolError;
use crate::registry::RepoRegistry;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct NextSpecIdInput {
    pub project_root: String,
    /// The segment to issue an ID for (e.g. "auth").
    pub segment_id: String,
}

#[derive(Debug, Serialize)]
struct NextSpecId {
    spec_id: String,
    file: String,
}

pub async fn lid_next_spec_id(
    registry: &RepoRegistry,
    input: NextSpecIdInput,
) -> Result<String, ErrorData> {
    let repo = registry
        .load(&input.project_root)
        .await
        .map_err(ErrorData::from)?;
    let seg = &input.segment_id;
    let file = repo
        .segment_spec_file(seg)
        .ok_or_else(|| McpToolError::SegmentNotFound(seg.clone()))?;
    let id = repo.next_spec_id(file).ok_or_else(|| {
        McpToolError::InvalidInput(format!("segment '{seg}' has no usable spec prefix"))
    })?;
    let out = NextSpecId {
        spec_id: id.to_string(),
        file: file.path.to_string_lossy().into_owned(),
    };
    serde_json::to_string_pretty(&out).map_err(|e| ErrorData::internal_error(e.to_string(), None))
}
