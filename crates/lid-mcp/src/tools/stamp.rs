use std::path::Path;

use lid_core::model::SpecId;
use lid_core::stamp::{self, StampError, Stamped};
use rmcp::model::ErrorData;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::McpToolError;
use crate::registry::RepoRegistry;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StampInput {
    pub project_root: String,
    /// The specs to stamp (e.g. `["AUTH-001"]`). Each must be defined and
    /// implemented. When absent every implemented spec a test cites is
    /// stamped.
    #[serde(default)]
    pub ids: Vec<String>,
    /// The verdict to record with each stamp. Defaults to `ok`.
    #[serde(default)]
    pub verdict: Option<String>,
}

#[derive(Debug, Serialize)]
struct StampOutput {
    #[serde(flatten)]
    stamped: Stamped,
    rediscover_error: Option<String>,
}

pub async fn lid_stamp(registry: &RepoRegistry, input: StampInput) -> Result<String, ErrorData> {
    let ids = input
        .ids
        .iter()
        .map(|raw| {
            SpecId::parse(raw)
                .map_err(|_| ErrorData::from(McpToolError::InvalidSpecId(raw.clone())))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let verdict = input
        .verdict
        .clone()
        .unwrap_or_else(|| stamp::DEFAULT_VERDICT.to_owned());
    let repo = registry
        .load(&input.project_root)
        .await
        .map_err(ErrorData::from)?;
    let stamped = tokio::task::spawn_blocking(move || {
        let ids = (!ids.is_empty()).then_some(ids.as_slice());
        stamp::stamp(&repo, ids, &verdict)
    })
    .await
    .map_err(|e| ErrorData::internal_error(e.to_string(), None))?
    .map_err(|e| {
        ErrorData::from(match e {
            StampError::UnknownSpec(id) => McpToolError::SpecNotFound(id),
            StampError::Io(e) => McpToolError::Io(e),
            other => McpToolError::InvalidInput(other.to_string()),
        })
    })?;

    let rediscover_error = registry.reload_error(Path::new(&input.project_root)).await;
    let out = StampOutput {
        stamped,
        rediscover_error,
    };
    serde_json::to_string_pretty(&out).map_err(|e| ErrorData::internal_error(e.to_string(), None))
}
