use std::collections::BTreeSet;

use lid_core::checks::{self, CheckId};
use rmcp::model::ErrorData;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::McpToolError;
use crate::registry::RepoRegistry;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CheckInput {
    /// Absolute path to the LID project root.
    pub project_root: String,
    /// Optional list of check IDs to run, kebab-case as `lidc check --only`
    /// takes them (e.g. "reverse-orphan"). When absent all checks run. An
    /// unknown ID is an error.
    #[serde(default)]
    pub checks: Vec<String>,
}

#[derive(Debug, Serialize)]
struct FindingSummary {
    check: String,
    severity: String,
    category: String,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    location: Option<LocationSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    spec: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    remediation: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    related: Vec<LocationSummary>,
}

#[derive(Debug, Serialize)]
struct LocationSummary {
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<usize>,
}

#[derive(Debug, Serialize)]
struct CheckOutput {
    root: String,
    total: usize,
    errors: usize,
    warnings: usize,
    infos: usize,
    findings: Vec<FindingSummary>,
}

pub async fn lid_check(registry: &RepoRegistry, input: CheckInput) -> Result<String, ErrorData> {
    let repo = registry
        .load(&input.project_root)
        .await
        .map_err(ErrorData::from)?;

    let mut filter = BTreeSet::new();
    for raw in &input.checks {
        let id: CheckId = raw.parse().map_err(|e: String| {
            ErrorData::from(McpToolError::InvalidInput(format!("checks: {e}")))
        })?;
        filter.insert(id);
    }
    let root = repo.root.to_string_lossy().into_owned();
    let findings = tokio::task::spawn_blocking(move || {
        let mut all = Vec::new();
        for check in checks::default_checks() {
            if !filter.is_empty() && !filter.contains(&check.id()) {
                continue;
            }
            all.extend(check.run(&repo));
        }
        all
    })
    .await
    .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;

    let errors = findings
        .iter()
        .filter(|f| f.severity == lid_core::Severity::Error)
        .count();
    let warnings = findings
        .iter()
        .filter(|f| f.severity == lid_core::Severity::Warning)
        .count();
    let infos = findings
        .iter()
        .filter(|f| f.severity == lid_core::Severity::Info)
        .count();
    let total = findings.len();

    let summaries = findings
        .into_iter()
        .map(|f| FindingSummary {
            check: f.check.to_string(),
            severity: f.severity.to_string(),
            category: f.category.to_string(),
            message: f.message,
            location: f.location.map(|l| LocationSummary {
                path: l.path.to_string_lossy().into_owned(),
                line: l.line,
            }),
            spec: f.spec.map(|s| s.to_string()),
            remediation: f.remediation,
            related: f
                .related
                .into_iter()
                .map(|l| LocationSummary {
                    path: l.path.to_string_lossy().into_owned(),
                    line: l.line,
                })
                .collect(),
        })
        .collect();

    let out = CheckOutput {
        root,
        total,
        errors,
        warnings,
        infos,
        findings: summaries,
    };
    serde_json::to_string_pretty(&out).map_err(|e| ErrorData::internal_error(e.to_string(), None))
}
