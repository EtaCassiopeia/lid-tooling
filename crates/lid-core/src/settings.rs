//! Project settings: the `settings:` block of `index.yaml`, which every
//! front end reads so the editor, CI and agents agree on what is checked.
//!
//! ```yaml
//! settings:
//!   checks: [reverse-orphan, coverage]   # run when none are asked for
//!   fail_on: warning                     # lidc check's default --fail-on
//!   baseline: lid-baseline.json          # findings it records are set aside
//! ```
//!
//! An entry that cannot be used is ignored and reported as a `schema`
//! finding, like the loader's other repairs, so one typo does not stop the
//! project from being checked.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use crate::LidRepo;
use crate::baseline::{Baseline, Split};
use crate::checks::{CheckId, Finding, Severity, default_checks};
use crate::model::{IndexProblem, Settings};

/// The usable part of a project's settings.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProjectSettings {
    /// The checks to run by default; `None` means all of them.
    pub checks: Option<BTreeSet<CheckId>>,
    pub fail_on: Option<Severity>,
    /// The baseline file, relative to the project root.
    pub baseline: Option<PathBuf>,
}

/// Validate `raw`: the usable settings, and a problem for each entry left out.
#[must_use]
pub fn resolve(raw: &Settings) -> (ProjectSettings, Vec<IndexProblem>) {
    let mut problems = Vec::new();
    let mut checks = BTreeSet::new();
    for id in &raw.checks {
        match id.parse::<CheckId>() {
            Ok(c) => {
                checks.insert(c);
            }
            Err(e) => problems.push(IndexProblem {
                key: "settings.checks".into(),
                message: format!("settings.checks: {e}; it was ignored"),
            }),
        }
    }
    let fail_on = raw.fail_on.as_deref().and_then(|v| {
        v.parse::<Severity>()
            .map_err(|e| {
                problems.push(IndexProblem {
                    key: "settings.fail_on".into(),
                    message: format!("settings.fail_on: {e}; it was ignored"),
                });
            })
            .ok()
    });
    let baseline = raw.baseline.as_deref().and_then(|v| {
        let p = Path::new(v);
        let inside = !v.is_empty()
            && p.components()
                .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
        if inside {
            Some(p.to_path_buf())
        } else {
            problems.push(IndexProblem {
                key: "settings.baseline".into(),
                message: format!(
                    "settings.baseline `{v}` must be a path relative to the project root, without `..`; it was ignored"
                ),
            });
            None
        }
    });
    let settings = ProjectSettings {
        checks: (!raw.checks.is_empty() && !checks.is_empty()).then_some(checks),
        fail_on,
        baseline,
    };
    (settings, problems)
}

impl LidRepo {
    /// The project's usable settings; see [`crate::settings`].
    #[must_use]
    pub fn settings(&self) -> ProjectSettings {
        resolve(&self.index.settings).0
    }
}

/// Run `requested` checks, or the project's default checks when it is `None`.
#[must_use]
pub fn run_checks(repo: &LidRepo, requested: Option<&BTreeSet<CheckId>>) -> Vec<Finding> {
    let configured = repo.settings().checks;
    let filter = requested.or(configured.as_ref());
    default_checks()
        .iter()
        .filter(|c| filter.is_none_or(|f| f.contains(&c.id())))
        .flat_map(|c| c.run(repo))
        .collect()
}

/// Why a baseline could not be applied.
#[derive(Debug, thiserror::Error)]
pub enum ApplyBaselineError {
    #[error("reading baseline {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("reading baseline {path}: {source}")]
    Parse {
        path: PathBuf,
        source: crate::baseline::BaselineError,
    },
}

/// Split `findings` by the baseline at `path` (relative paths are taken from
/// the project root).
///
/// # Errors
/// When the file cannot be read or is not a baseline.
pub fn split_by_baseline(
    repo: &LidRepo,
    findings: Vec<Finding>,
    path: &Path,
) -> Result<Split, ApplyBaselineError> {
    let file = repo.root.join(path);
    let text = std::fs::read_to_string(&file).map_err(|source| ApplyBaselineError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    let baseline = Baseline::parse(&text).map_err(|source| ApplyBaselineError::Parse {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(baseline.split(findings, &repo.root))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn raw(checks: &[&str], fail_on: Option<&str>, baseline: Option<&str>) -> Settings {
        Settings {
            checks: checks.iter().map(|s| (*s).to_owned()).collect(),
            fail_on: fail_on.map(str::to_owned),
            baseline: baseline.map(str::to_owned),
        }
    }

    #[test]
    fn valid_settings_resolve_without_problems() {
        let (s, problems) = resolve(&raw(
            &["coverage", "reverse-orphan"],
            Some("warning"),
            Some("lid-baseline.json"),
        ));
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(
            s.checks.unwrap().into_iter().collect::<Vec<_>>(),
            [CheckId::Coverage, CheckId::ReverseOrphan]
        );
        assert_eq!(s.fail_on, Some(Severity::Warning));
        assert_eq!(s.baseline, Some(PathBuf::from("lid-baseline.json")));
    }

    #[test]
    fn unusable_entries_are_ignored_and_reported() {
        let (s, problems) = resolve(&raw(
            &["coverage", "reverse_orphan"],
            Some("fatal"),
            Some("../outside.json"),
        ));
        let keys: Vec<&str> = problems.iter().map(|p| p.key.as_str()).collect();
        assert_eq!(
            keys,
            ["settings.checks", "settings.fail_on", "settings.baseline"]
        );
        assert_eq!(s.checks.unwrap().len(), 1);
        assert_eq!((s.fail_on, s.baseline), (None, None));
    }

    #[test]
    fn a_list_of_only_unknown_checks_means_all_checks() {
        let (s, problems) = resolve(&raw(&["nope"], None, None));
        assert_eq!(s.checks, None);
        assert_eq!(problems.len(), 1);
    }
}
