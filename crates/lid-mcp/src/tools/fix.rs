use std::collections::BTreeSet;
use std::path::Path;

use lid_core::fix;
use lid_core::{CheckId, LidRepo};
use rmcp::model::ErrorData;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::McpToolError;
use crate::registry::RepoRegistry;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct FixInput {
    pub project_root: String,
    /// Only fix findings of these checks (kebab-case IDs, e.g. "coverage").
    /// When absent every fixable finding is considered. An unknown ID is an
    /// error.
    #[serde(default)]
    pub checks: Vec<String>,
    /// Write the fixes. When false (the default) they are only listed.
    #[serde(default)]
    pub apply: bool,
}

#[derive(Debug, Serialize)]
struct FixOutput {
    applied: bool,
    fixes: Vec<FixSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rediscover_error: Option<String>,
}

#[derive(Debug, Serialize)]
struct FixSummary {
    check: String,
    spec: String,
    path: String,
    line: usize,
    from: &'static str,
    to: &'static str,
    title: String,
}

pub async fn lid_fix(registry: &RepoRegistry, input: FixInput) -> Result<String, ErrorData> {
    let mut filter = BTreeSet::new();
    for raw in &input.checks {
        let id: CheckId = raw.parse().map_err(|e: String| {
            ErrorData::from(McpToolError::InvalidInput(format!("checks: {e}")))
        })?;
        filter.insert(id);
    }
    let requested = (!filter.is_empty()).then_some(filter);
    let plan = move |repo: &LidRepo| {
        let findings = lid_core::settings::run_checks(repo, requested.as_ref());
        fix::fixes(repo, &findings)
    };
    let apply = input.apply;
    let planned = if apply {
        registry
            .with_locked(&input.project_root, move |repo| {
                let planned = plan(repo);
                fix::apply(repo, &planned).map(|()| planned)
            })
            .await?
    } else {
        let repo = registry
            .load(&input.project_root)
            .await
            .map_err(ErrorData::from)?;
        Ok(tokio::task::spawn_blocking(move || plan(&repo))
            .await
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?)
    };
    let planned = match planned {
        Ok(planned) => planned,
        // Some fixes may be written: say which, and whether the project
        // still loads after them.
        Err(e) => {
            return Err(partly_written(registry, Path::new(&input.project_root), &e)
                .await
                .into());
        }
    };

    let rediscover_error = if apply && !planned.is_empty() {
        registry.reload_error(Path::new(&input.project_root)).await
    } else {
        None
    };
    let out = FixOutput {
        applied: apply,
        fixes: planned
            .iter()
            .map(|f| FixSummary {
                check: f.check.to_string(),
                spec: f.spec.to_string(),
                path: f.path_str(),
                line: f.line,
                from: fix::status_word(f.from),
                to: fix::status_word(f.to),
                title: f.title(),
            })
            .collect(),
        rediscover_error,
    };
    serde_json::to_string_pretty(&out).map_err(|e| ErrorData::internal_error(e.to_string(), None))
}

/// The error for an apply that failed after writing `e.written`, naming
/// why the project at `root` no longer loads, if it doesn't.
async fn partly_written(registry: &RepoRegistry, root: &Path, e: &fix::ApplyError) -> McpToolError {
    let mut message = e.to_string();
    if !e.written.is_empty()
        && let Some(re) = registry.reload_error(root).await
    {
        message = format!("{message}; after the written fixes the project does not load: {re}");
    }
    McpToolError::FixesPartlyWritten(message)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use std::fs;
    use std::io;
    use std::path::PathBuf;

    use lid_core::SpecId;
    use lid_core::edit::EditError;
    use lid_core::model::SpecStatus;

    use super::*;

    fn planned(spec: &str, line: usize) -> fix::Fix {
        fix::Fix {
            check: CheckId::SpecStatusCounts,
            spec: SpecId::parse(spec).unwrap(),
            path: PathBuf::from("docs/intent/auth/auth-specs.md"),
            line,
            from: SpecStatus::Open,
            to: SpecStatus::Implemented,
        }
    }

    /// A project whose `index.yaml` no longer parses.
    fn unloadable() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("docs/arrows")).unwrap();
        fs::write(
            dir.path().join("docs/arrows/index.yaml"),
            "schema_version: 2\narrows: [not, a, map\n",
        )
        .unwrap();
        dir
    }

    /// A project that loads.
    fn loadable() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("docs/arrows")).unwrap();
        fs::create_dir_all(dir.path().join("docs/intent/auth")).unwrap();
        fs::write(
            dir.path().join("docs/arrows/index.yaml"),
            "schema_version: 2\narrows:\n  auth:\n    status: MAPPED\n    detail: auth/core.md\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("docs/intent/auth/auth-specs.md"),
            "- [x] **AUTH-001**: the system shall authenticate users.\n- [ ] **AUTH-002**: sessions shall expire.\n",
        )
        .unwrap();
        dir
    }

    fn apply_error(written: Vec<fix::Fix>) -> fix::ApplyError {
        fix::ApplyError {
            written,
            failed: planned("AUTH-002", 4),
            planned: 2,
            source: EditError::Io(io::Error::other("disk full")),
        }
    }

    async fn error_text(dir: &tempfile::TempDir, e: &fix::ApplyError) -> String {
        match partly_written(&RepoRegistry::new(), dir.path(), e).await {
            McpToolError::FixesPartlyWritten(message) => message,
            other => panic!("not FixesPartlyWritten: {other:?}"),
        }
    }

    #[tokio::test]
    async fn names_the_load_error_when_written_fixes_leave_the_project_unloadable() {
        let dir = unloadable();
        let message = error_text(&dir, &apply_error(vec![planned("AUTH-001", 3)])).await;
        assert!(
            message.contains("failed after 1 of 2 fixes were written (Mark AUTH-001"),
            "{message}"
        );
        assert!(
            message.contains("; after the written fixes the project does not load: "),
            "{message}"
        );
        assert!(message.contains("index.yaml"), "{message}");
    }

    #[tokio::test]
    async fn says_nothing_of_loading_when_no_fix_was_written() {
        let dir = unloadable();
        let message = error_text(&dir, &apply_error(vec![])).await;
        assert!(
            message.contains("failed after 0 of 2 fixes were written"),
            "{message}"
        );
        assert!(!message.contains("does not load"), "{message}");
    }

    #[tokio::test]
    async fn says_nothing_of_loading_when_the_project_still_loads() {
        let dir = loadable();
        let message = error_text(&dir, &apply_error(vec![planned("AUTH-001", 3)])).await;
        assert!(
            message.contains("failed after 1 of 2 fixes were written (Mark AUTH-001"),
            "{message}"
        );
        assert!(!message.contains("does not load"), "{message}");
    }
}
