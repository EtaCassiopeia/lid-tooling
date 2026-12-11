use std::collections::BTreeSet;

use lid_core::baseline::Baseline;
use lid_core::checks::CheckId;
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
    /// unknown ID is an error. When absent the project's `settings.checks`
    /// run, or every check.
    #[serde(default)]
    pub checks: Vec<String>,
    /// Optional baseline file, relative to the project root, as
    /// `lidc check --write-baseline` writes it. The findings it records are
    /// left out of `findings` and the counts; `baseline` says how many.
    /// Defaults to the project's `settings.baseline`; "" means none.
    #[serde(default)]
    pub baseline: Option<String>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    baseline: Option<BaselineOutput>,
    findings: Vec<FindingSummary>,
}

#[derive(Debug, Serialize)]
struct BaselineOutput {
    path: String,
    /// Findings the baseline covered, left out of `findings`.
    baselined: usize,
    /// Recorded findings that no longer occur.
    resolved: usize,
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
    // No `baseline` given: the project's settings.baseline; "" turns it off.
    let configured = repo
        .settings()
        .baseline
        .map(|p| p.to_string_lossy().replace('\\', "/"));
    let baseline = match input.baseline.as_ref().or(configured.as_ref()) {
        Some(rel) if !rel.is_empty() => {
            let file = registry
                .resolve_file(&input.project_root, rel)
                .await
                .map_err(ErrorData::from)?;
            let text = tokio::fs::read_to_string(&file)
                .await
                .map_err(McpToolError::Io)
                .map_err(ErrorData::from)?;
            let parsed = Baseline::parse(&text).map_err(|e| {
                ErrorData::from(McpToolError::InvalidInput(format!("baseline {rel}: {e}")))
            })?;
            Some((rel.clone(), parsed))
        }
        _ => None,
    };
    let root_path = repo.root.clone();
    let root = repo.root.to_string_lossy().into_owned();
    let mut findings = tokio::task::spawn_blocking(move || {
        let requested = (!filter.is_empty()).then_some(filter);
        lid_core::settings::run_checks(&repo, requested.as_ref())
    })
    .await
    .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;

    let baseline = baseline.map(|(path, b)| {
        let split = b.split(std::mem::take(&mut findings), &root_path);
        findings = split.new;
        BaselineOutput {
            path,
            baselined: split.baselined,
            resolved: split.resolved,
        }
    });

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
        baseline,
        findings: summaries,
    };
    serde_json::to_string_pretty(&out).map_err(|e| ErrorData::internal_error(e.to_string(), None))
}
