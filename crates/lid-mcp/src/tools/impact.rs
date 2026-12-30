use std::path::PathBuf;

use rmcp::model::ErrorData;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::registry::RepoRegistry;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ImpactInput {
    pub project_root: String,
    /// Changed files, relative to the project root or absolute. An absolute
    /// path may lead to the project through a symlink, and the file may be
    /// deleted.
    pub files: Vec<String>,
    /// Follow `blocks` / `children` / `blockedBy` edges every hop, not just one.
    #[serde(default)]
    pub transitive: bool,
}

pub async fn lid_impact(registry: &RepoRegistry, input: ImpactInput) -> Result<String, ErrorData> {
    let repo = registry
        .load(&input.project_root)
        .await
        .map_err(ErrorData::from)?;
    let files: Vec<PathBuf> = input.files.iter().map(PathBuf::from).collect();
    serde_json::to_string_pretty(&repo.impact(&files, input.transitive))
        .map_err(|e| ErrorData::internal_error(e.to_string(), None))
}
