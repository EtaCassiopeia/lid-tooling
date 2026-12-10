use rmcp::model::ErrorData;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::McpToolError;
use crate::registry::RepoRegistry;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListSpecsInput {
    pub project_root: String,
    /// Only the specs this segment owns: those in its `<segment>-specs.md`
    /// (e.g. "auth"). An unknown segment is an error.
    #[serde(default)]
    pub segment_id: Option<String>,
    /// Only specs with this status: "open", "implemented" or "deferred".
    #[serde(default)]
    pub status: Option<String>,
    /// Include each spec's text (default true). Set false for a compact list.
    #[serde(default)]
    pub include_text: Option<bool>,
}

#[derive(Debug, Serialize)]
struct SpecEntry {
    id: String,
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    file: String,
    line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    prefix: Option<String>,
}

pub async fn lid_list_specs(
    registry: &RepoRegistry,
    input: ListSpecsInput,
) -> Result<String, ErrorData> {
    let repo = registry
        .load(&input.project_root)
        .await
        .map_err(ErrorData::from)?;
    if let Some(status) = input.status.as_deref()
        && !matches!(status, "open" | "implemented" | "deferred")
    {
        return Err(McpToolError::InvalidStatus(status.to_owned()).into());
    }
    let files: Vec<_> = match input.segment_id.as_deref() {
        None => repo.specs.iter().collect(),
        Some(seg) => {
            if !repo.index.arrows.keys().any(|id| id.as_ref() == seg) {
                return Err(McpToolError::SegmentNotFound(seg.to_owned()).into());
            }
            repo.segment_spec_file(seg).into_iter().collect()
        }
    };
    let with_text = input.include_text.unwrap_or(true);

    let entries: Vec<SpecEntry> = files
        .into_iter()
        .flat_map(|sf| sf.specs.iter().map(move |sl| (sf, sl)))
        .filter(|(_, sl)| {
            input
                .status
                .as_deref()
                .is_none_or(|st| sl.status.to_string() == st)
        })
        .map(|(sf, sl)| SpecEntry {
            id: sl.id.to_string(),
            status: sl.status.to_string(),
            text: with_text.then(|| sl.text.clone()),
            file: sf.path.to_string_lossy().into_owned(),
            line: sl.line,
            prefix: sf.prefix.clone(),
        })
        .collect();

    serde_json::to_string_pretty(&entries)
        .map_err(|e| ErrorData::internal_error(e.to_string(), None))
}
