//! The LSP server type.
//!
//! `LidServer` implements [`tower_lsp::LanguageServer`]. State that
//! the handlers consult (the [`DocStore`] and the live-reloadable
//! [`LidRepo`]) lives on the server itself so the impl methods stay
//! short and the unit-testable logic sits in `crate::handlers`.
//!
//! ## Live reload
//!
//! The repo is kept in an `Arc` inside an `RwLock` so it can be swapped on
//! reload without blocking in-flight handlers. It is first discovered in
//! `initialized` from the workspace root (or on the first request), then
//! reloaded on:
//!
//! * **`didSave`** — the editor flushed a buffer to disk;
//! * **`workspace/didChangeWatchedFiles`** — something outside the editor
//!   (an AI agent, `git checkout`) changed files. Watchers for every file
//!   a finding can come from are registered in `initialized`
//!   ([`watcher_globs`]) and on each load ([`evidence_globs`]). Once the
//!   client watches them, one reload reads what changed before that.
//!
//! All go through one trailing debounce ([`RELOAD_DEBOUNCE`]) with a
//! generation counter, so a burst of events causes one reload and an older
//! reload never overwrites a newer one.
//!
//! ## Navigator
//!
//! The Intent Navigator's protocol (see [`crate::navigator`]) rides on the
//! same repo: `lid/graph` reads the current snapshot, and each
//! `lid.navigator.*` command edits files on disk under `edit_lock`, then
//! reloads through the path above, so diagnostics, `lid/checkSummary` and
//! `lid/graphChanged` follow an edit as they follow any other change.
//! `lid/graphChanged` is sent after every successful reload or discovery.
//!
//! ## Diagnostics
//!
//! Every load runs `lid-core`'s full check suite and publishes each finding
//! on its file, open or not (see `handlers::workspace_diagnostics`). Open
//! buffers add the per-buffer producers' diagnostics, which see unsaved
//! edits. When loading fails (say `index.yaml` no longer parses), one
//! `load` error replaces the findings, as in `lidc check`; the per-buffer
//! producers keep using the last good snapshot.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, PoisonError};
use std::time::Duration;

use lid_core::checks::{CheckId, Finding, Severity};
use lid_core::git::GitDirs;
use lid_core::lock::LockedRepo;
use lid_core::lost_links::BaseCache;
use lid_core::settings::EvidenceError;
use lid_core::store::Document;
use lid_core::{DocStore, LidError, LidRepo};
use tokio::sync::{Mutex, OnceCell, RwLock, watch};
use tower_lsp::jsonrpc::{Error, Result};
use tower_lsp::lsp_types::{
    ClientCapabilities, CodeActionKind, CodeActionOptions, CodeActionParams,
    CodeActionProviderCapability, CodeActionResponse, CodeLens, CodeLensOptions, CodeLensParams,
    CompletionOptions, CompletionParams, CompletionResponse, Diagnostic,
    DidChangeTextDocumentParams, DidChangeWatchedFilesParams,
    DidChangeWatchedFilesRegistrationOptions, DidCloseTextDocumentParams,
    DidOpenTextDocumentParams, DidSaveTextDocumentParams, DocumentLink, DocumentLinkOptions,
    DocumentLinkParams, DocumentSymbolParams, DocumentSymbolResponse, ExecuteCommandOptions,
    ExecuteCommandParams, FileSystemWatcher, GlobPattern, GotoDefinitionParams,
    GotoDefinitionResponse, Hover, HoverParams, HoverProviderCapability, InitializeParams,
    InitializeResult, InitializedParams, Location, MessageType, OneOf, PrepareRenameResponse,
    ReferenceParams, Registration, RelativePattern, RenameOptions, RenameParams,
    SemanticTokensFullOptions, SemanticTokensOptions, SemanticTokensParams,
    SemanticTokensRangeParams, SemanticTokensRangeResult, SemanticTokensResult,
    SemanticTokensServerCapabilities, ServerCapabilities, ServerInfo, SymbolInformation,
    TextDocumentPositionParams, TextDocumentSyncCapability, TextDocumentSyncKind, Unregistration,
    Url, WorkDoneProgressOptions, WorkspaceEdit, WorkspaceSymbolParams,
};
use tower_lsp::{Client, LanguageServer};

use crate::handlers;
use crate::handlers::check_summary::{self, CheckSummary, CheckSummaryParams};
use crate::handlers::files::{ClientRoot, ProjectFiles};
use crate::handlers::workspace_diagnostics::{self as wsd, WorkspaceDiagnostic, WorkspaceMap};
use crate::navigator::{self, COMMANDS, Command, GraphChanged, GraphParams, PROTOCOL_VERSION};

/// How long reload waits for further saves or file events before running.
/// Below what people notice after a save, above a client's batch of
/// watcher events.
const RELOAD_DEBOUNCE: Duration = Duration::from_millis(300);

/// The `warning` of a Navigator command whose edit was written but whose
/// reload afterwards failed.
const RELOAD_FAILED_WARNING: &str = "the edit was written, but reloading the project after it failed (see the lid-lsp log); diagnostics may be out of date until the next reload";

/// What became of a reload request.
#[derive(Debug, PartialEq, Eq)]
enum Reload {
    Applied,
    /// A newer reload was requested, or a discovery found the project, while
    /// this one loaded.
    Superseded,
    /// Nothing to load: the repo root is not known yet.
    Skipped,
    /// The load task panicked. The previous snapshot still serves the
    /// editor features and its published findings stay, but `lid/graph`
    /// answers the load error until a load succeeds.
    Panicked,
}

/// How the server loads the repo: [`load`], or a stand-in in tests.
type Loader = fn(&Path, &StdMutex<BaseCache>) -> Load;

/// How the server computes the live staleness: [`live_staleness`], or a
/// stand-in in tests.
type LiveCheck = fn(&LidRepo, &[Arc<Document>]) -> WorkspaceMap;

/// The outcome of loading the repo and running every check.
enum Load {
    /// The repo, its findings, and with `settings.base` where git keeps
    /// its refs.
    Loaded(Box<LidRepo>, WorkspaceMap, Option<GitDirs>),
    /// No `docs/arrows/index.yaml` at or above the start path.
    NotALidRepo,
    /// The repo at `root` failed to load: the error as diagnostics.
    Failed {
        root: PathBuf,
        map: WorkspaceMap,
        /// The load error's text.
        message: String,
    },
}

/// A JSON-RPC "invalid request" error carrying `message` for the client to show.
fn invalid_request(message: String) -> Error {
    Error {
        code: tower_lsp::jsonrpc::ErrorCode::InvalidRequest,
        message: message.into(),
        data: None,
    }
}

/// Discover the repo above `start` and run its checks: the project's
/// `settings.checks` (or all), with what `settings.base` and
/// `settings.results` add, less what `settings.baseline` records. The base
/// project is taken from `base_cache` while `settings.base` names the same
/// commit. Blocking: call it from `spawn_blocking`.
fn load(start: &Path, base_cache: &StdMutex<BaseCache>) -> Load {
    match LidRepo::discover(start) {
        Ok(repo) => {
            let mut findings: Vec<Finding> = lid_core::settings::run_checks(&repo, None);
            let base = {
                // A load that panicked with the lock held left a whole
                // cache entry or none: still usable.
                let mut cache = base_cache.lock().unwrap_or_else(PoisonError::into_inner);
                lid_core::settings::base_findings_cached(&repo, &mut cache)
            };
            // Results or a revision that cannot be read add none of their
            // findings; the others are still shown, and one more says why,
            // since `lidc check` fails on it.
            let mut unapplied = Vec::new();
            for extra in [base, lid_core::settings::results_findings(&repo)] {
                match extra {
                    Ok(more) => findings.extend(more),
                    Err(e) => {
                        tracing::warn!(error = %e, "setting not applied");
                        unapplied.push(unapplied_evidence(&repo, &e));
                    }
                }
            }
            if let Some(path) = repo.settings().baseline {
                // A baseline that cannot be read hides nothing: every finding
                // is shown rather than none, and one more says why, since
                // `lidc check` stops on it.
                match lid_core::settings::split_by_baseline(&repo, findings.clone(), &path) {
                    Ok(split) => findings = split.new,
                    Err(e) => {
                        tracing::warn!(error = %e, "settings.baseline not applied");
                        findings.push(unreadable_baseline(&repo, &e));
                    }
                }
            }
            // After the baseline, which cannot hide them.
            findings.extend(unapplied);
            findings.extend(missing_evidence(&repo));
            let map = wsd::group_findings(&repo.root, &findings);
            let git = repo.settings().base.is_some().then(|| {
                lid_core::git::git_dirs(&repo.root)
                    .inspect_err(
                        |e| tracing::warn!(error = %e, "the base's git refs are not watched"),
                    )
                    .ok()
            });
            Load::Loaded(Box::new(repo), map, git.flatten())
        }
        Err(LidError::NotALidRepo { .. }) => Load::NotALidRepo,
        Err(e) => {
            tracing::warn!(error = %e, "LID repo failed to load");
            match LidRepo::find_root(start) {
                Ok(root) => {
                    let map = wsd::load_error_diagnostics(&root, &e);
                    Load::Failed {
                        root,
                        map,
                        message: e.to_string(),
                    }
                }
                Err(root_err) => {
                    tracing::warn!(error = %root_err, "no LID repo root for the load error");
                    Load::NotALidRepo
                }
            }
        }
    }
}

/// The `schema` error on `index.yaml`'s `baseline:` line for a
/// `settings.baseline` that cannot be applied: the editor then shows every
/// finding, while `lidc check` stops with this error.
fn unreadable_baseline(repo: &LidRepo, error: &lid_core::settings::ApplyBaselineError) -> Finding {
    settings_finding(
        repo,
        "baseline",
        Severity::Error,
        format!(
            "settings.baseline is not applied ({error}), so every finding is shown; `lidc check` fails on this"
        ),
        "point settings.baseline at a baseline file, or write one with `lidc check --write-baseline`",
    )
}

/// The `schema` error on `index.yaml`'s `results:` or `base:` line for a
/// `settings.results` or `settings.base` that cannot be applied: the editor
/// then shows the other findings without its, while `lidc check` fails on
/// this error.
fn unapplied_evidence(repo: &LidRepo, error: &EvidenceError) -> Finding {
    let (key, check, remediation) = match error {
        EvidenceError::Base { .. } => (
            "base",
            CheckId::LostLinks,
            "point settings.base at a revision git can read",
        ),
        EvidenceError::Results(_) | EvidenceError::Outside { .. } => (
            "results",
            CheckId::ProvenCoverage,
            "run the tests so the JUnit files exist, or fix settings.results",
        ),
    };
    settings_finding(
        repo,
        key,
        Severity::Error,
        format!(
            "{error}; not applied, so its {check} findings are not shown; `lidc check` fails on this"
        ),
        remediation,
    )
}

/// The `schema` warnings for the evidence checks the settings select without
/// their input, which report nothing then: on the line that selects the
/// check, `checks:` if it names it, else `enable:`. An input that is set but
/// cannot be read is [`unapplied_evidence`]'s error instead.
fn missing_evidence(repo: &LidRepo) -> Vec<Finding> {
    let settings = repo.settings();
    lid_core::settings::missing_evidence(
        &settings,
        None,
        settings.base.is_some(),
        !settings.results.is_empty(),
    )
    .into_iter()
    .map(|id| {
        let key = if settings.checks.as_ref().is_some_and(|c| c.contains(&id)) {
            "checks"
        } else {
            "enable"
        };
        let (input, remediation) = match id {
            CheckId::LostLinks => (
                "settings.base",
                "set settings.base to a git revision such as main, or stop naming lost-links",
            ),
            CheckId::ProvenCoverage => (
                "settings.results",
                "set settings.results to the JUnit XML files the tests write, or stop naming proven-coverage",
            ),
            _ => ("its input", "give it its input, or stop naming it"),
        };
        settings_finding(
            repo,
            key,
            Severity::Warning,
            format!("{id} reports nothing without {input}"),
            remediation,
        )
    })
    .collect()
}

/// A `schema` finding of `severity` with `message` on the line of `key` in
/// `index.yaml`'s `settings:` block (see [`settings_key_line`]).
fn settings_finding(
    repo: &LidRepo,
    key: &str,
    severity: Severity,
    message: String,
    remediation: &str,
) -> Finding {
    let index = repo.root.join("docs").join("arrows").join("index.yaml");
    let line = std::fs::read_to_string(&index)
        .ok()
        .and_then(|text| settings_key_line(&text, key));
    Finding {
        check: CheckId::Schema,
        severity,
        category: lid_core::checks::Category::Schema,
        message,
        location: Some(lid_core::checks::Location { path: index, line }),
        spec: None,
        remediation: Some(remediation.to_owned()),
        related: Vec::new(),
    }
}

/// The 1-based line of `key:` in the top-level `settings:` block of
/// `index.yaml`'s `text`, else the `settings:` line itself (a flow mapping
/// such as `settings: {baseline: x}` has no line of its own for the key).
fn settings_key_line(text: &str, key: &str) -> Option<usize> {
    let mut in_settings = false;
    let mut settings_line = None;
    for (i, line) in text.lines().enumerate() {
        if !line.starts_with([' ', '\t', '#']) && !line.trim().is_empty() {
            in_settings = yaml_key(line) == Some("settings");
            if in_settings && settings_line.is_none() {
                settings_line = Some(i + 1);
            }
            continue;
        }
        if in_settings && yaml_key(line) == Some(key) {
            return Some(i + 1);
        }
    }
    settings_line
}

/// The mapping key `line` opens, unquoted.
fn yaml_key(line: &str) -> Option<&str> {
    let (key, _) = line.trim().split_once(':')?;
    let key = key.trim_end();
    Some(
        ['"', '\'']
            .iter()
            .find_map(|q| key.strip_prefix(*q)?.strip_suffix(*q))
            .unwrap_or(key),
    )
}

/// The path that identifies the file behind `uri`, so that an open file and
/// a finding about it compare equal: the one `repo` loaded it under, which
/// may be a symlink's, else the resolved one (a client may say `/var/...`
/// where the root is `/private/var/...`).
fn project_path(repo: Option<&LidRepo>, uri: &Url) -> Option<PathBuf> {
    let path = uri.to_file_path().ok()?;
    if let Some(loaded) = repo.and_then(|r| r.loaded_path(&path)) {
        return Some(loaded);
    }
    Some(handlers::files::resolved(&path))
}

/// The path under which `map` holds the findings about the file behind `uri`.
/// Without a project there is no [`LidRepo::loaded_path`] to ask, but a failed
/// load of `root` stored its error under a path that may be a symlink's. An
/// old revision (`git:`) is not the file, and has none.
fn finding_path(
    repo: Option<&LidRepo>,
    root: Option<&Path>,
    map: &WorkspaceMap,
    uri: &Url,
) -> Option<PathBuf> {
    if uri.scheme() != "file" {
        return None;
    }
    if repo.is_none()
        && let Some(root) = root
        && let Ok(path) = uri.to_file_path()
        && let Some(found) =
            lid_core::query::path_below_root(root, &path, |rel| map.contains_key(&root.join(rel)))
    {
        return Some(found);
    }
    project_path(repo, uri)
}

/// Whether an edit of the file at `path` can change `staleness`: the
/// stamps file, a spec file, or a test file.
fn affects_staleness(repo: &LidRepo, path: &Path) -> bool {
    let Ok(rel) = path.strip_prefix(&repo.root) else {
        return false;
    };
    rel == Path::new(lid_core::stamp::STAMPS_PATH)
        || repo.is_spec_file(path)
        || lid_core::parse::source::PathClassifier::from_arrow_docs(&repo.arrow_docs).classify(rel)
            == lid_core::model::CitationKind::Test
}

/// The open buffers of `docs` by the path of their file. A file open under
/// several URIs has one that counts: a changed one before one that is as on
/// disk, then as [`ProjectFiles`] chooses, so that it does not depend on the
/// order of `docs`. An old revision (`git:`) is not the file. Reads the file
/// system.
fn buffers_by_path(repo: &LidRepo, docs: &[Arc<Document>]) -> lid_core::stamp::Buffers {
    let mut open: BTreeMap<PathBuf, Vec<(Url, &Document)>> = BTreeMap::new();
    for doc in docs {
        if let Ok(uri) = Url::parse(&doc.uri)
            && uri.scheme() == "file"
            && let Some(path) = project_path(Some(repo), &uri)
        {
            open.entry(path).or_default().push((uri, doc));
        }
    }
    open.into_iter()
        .filter_map(|(path, mut docs)| {
            if docs.len() > 1 {
                // Without a file on disk no buffer is as on disk.
                let saved = std::fs::read_to_string(&path).ok();
                docs.sort_by_cached_key(|(uri, doc)| {
                    let unchanged = saved.as_ref() == Some(&*doc.text);
                    let rank = (uri.to_file_path().ok())
                        .map(|path| handlers::files::buffer_rank(repo, &path));
                    (unchanged, rank, uri.clone())
                });
            }
            let (_, doc) = docs.first()?;
            Some((path, doc.text.as_str().to_owned()))
        })
        .collect()
}

/// The `staleness` diagnostics of `repo` with every open buffer of `store`
/// read in place of its file, as the last load's would be: none when the
/// project's settings leave the check out, less what the baseline records.
/// Blocking: call it from `spawn_blocking`.
fn live_staleness(repo: &LidRepo, docs: &[Arc<Document>]) -> WorkspaceMap {
    if !lid_core::settings::runs_by_default(repo, CheckId::Staleness) {
        return WorkspaceMap::new();
    }
    let mut findings = lid_core::stamp::staleness_with(repo, &buffers_by_path(repo, docs));
    if let Some(path) = repo.settings().baseline {
        // As in `load`: a baseline that cannot be read hides nothing. Debug
        // level, as this runs on every edit; the load warns once.
        match lid_core::settings::split_by_baseline(repo, findings.clone(), &path) {
            Ok(split) => findings = split.new,
            Err(e) => tracing::debug!(error = %e, "settings.baseline not applied"),
        }
    }
    wsd::group_findings(&repo.root, &findings)
}

/// The `staleness` entries of `map`, the stored diagnostics of a load.
fn saved_staleness(map: &WorkspaceMap) -> WorkspaceMap {
    map.iter()
        .map(|(path, entries)| {
            let stale = |w: &&WorkspaceDiagnostic| w.check == Some(CheckId::Staleness);
            (
                path.clone(),
                entries.iter().filter(stale).cloned().collect(),
            )
        })
        .filter(|(_, entries): &(PathBuf, Vec<WorkspaceDiagnostic>)| !entries.is_empty())
        .collect()
}

/// `workspace` with its `staleness` entries replaced by `live`.
fn with_live(
    workspace: &[WorkspaceDiagnostic],
    live: Option<&Vec<WorkspaceDiagnostic>>,
) -> Vec<WorkspaceDiagnostic> {
    workspace
        .iter()
        .filter(|w| w.check != Some(CheckId::Staleness))
        .chain(live.into_iter().flatten())
        .cloned()
        .collect()
}

/// The per-buffer producers' diagnostics for the open buffer `text`.
fn buffer_diagnostics(
    repo: &LidRepo,
    uri: &Url,
    text: &str,
) -> Vec<tower_lsp::lsp_types::Diagnostic> {
    let path = project_path(Some(repo), uri).unwrap_or_else(|| PathBuf::from(uri.path()));
    if has_spec_file_name(uri) || repo.is_spec_file(&path) {
        handlers::diagnostics::diagnostics_for_spec_buffer(repo, &path, text)
    } else {
        handlers::diagnostics::diagnostics_for_buffer(repo, &path, text)
    }
}

/// [`buffer_diagnostics`] on the blocking pool: it reads the file system
/// (the baseline, ignore files), which must not stall the server's tasks.
async fn buffer_diagnostics_async(
    repo: &Arc<LidRepo>,
    uri: &Url,
    text: &str,
) -> Vec<tower_lsp::lsp_types::Diagnostic> {
    let (repo, uri, text) = (Arc::clone(repo), uri.clone(), text.to_owned());
    match tokio::task::spawn_blocking(move || buffer_diagnostics(&repo, &uri, &text)).await {
        Ok(diagnostics) => diagnostics,
        Err(e) => {
            tracing::error!(error = %e, "buffer diagnostics task failed — showing none");
            Vec::new()
        }
    }
}

/// Whether `uri` is a file a load of `repo` does not read: JSON or code,
/// not its baseline, and not one the citation scan reads. Every other kind
/// of file (Markdown, YAML, `settings.results`, git refs) counts as read,
/// wherever it is. Blocking.
fn is_unread(repo: &LidRepo, uri: &Url) -> bool {
    let Ok(path) = uri.to_file_path() else {
        return false;
    };
    let path = handlers::files::resolved(&path);
    (lid_core::parse::source::is_json(&path) || has_code_extension(&path))
        && baseline_path(repo).is_none_or(|baseline| baseline != path)
        && !lid_core::parse::source::would_scan(&repo.root, &path)
}

/// The file `settings.baseline` names.
fn baseline_path(repo: &LidRepo) -> Option<PathBuf> {
    let baseline = repo.settings().baseline?;
    Some(repo.root.join(baseline))
}

/// Whether `path` has an extension `lid-core` counts as code.
fn has_code_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| lid_core::parse::source::CODE_EXTENSIONS.contains(&e))
}

/// Whether `uri` is named like a spec file. A schema-1 project may have
/// others: see [`State::is_spec_buffer`].
fn has_spec_file_name(uri: &Url) -> bool {
    uri.path().ends_with("-specs.md")
}

/// The spec files only a load of the project can tell: when they change, so
/// does the highlighting of open files.
fn spec_files_without_the_name(repo: Option<&LidRepo>) -> BTreeSet<PathBuf> {
    let files = repo.into_iter().flat_map(|r| &r.specs);
    files
        .map(|f| f.path.clone())
        .filter(|p| !p.to_string_lossy().ends_with("-specs.md"))
        .collect()
}

fn is_markdown(uri: &Url) -> bool {
    Path::new(uri.path())
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("md"))
}

/// `docs/arrows/index.yaml`. `IntelliJ` maps every `index.yaml` (and every
/// YAML file) to the server, so the path decides, not the file name.
fn is_index_buffer(uri: &Url) -> bool {
    uri.path().ends_with("/docs/arrows/index.yaml")
}

/// An arrow doc: a Markdown file under `docs/arrows/`.
fn is_arrow_doc_buffer(uri: &Url) -> bool {
    is_markdown(uri) && uri.path().contains("/docs/arrows/")
}

/// The files whose change on disk can change a finding, as watcher globs:
/// Markdown, the YAML under `docs/arrows/` (`index.yaml`, `stamps.yaml`),
/// JSON (`spec_ids` citations), every extension `lid-core` counts as code,
/// and every file `lid-core` counts as a test by its path, whatever its
/// extension. The test and code paths the arrow docs declare and the
/// baseline are in [`evidence_globs`].
fn watcher_globs() -> Vec<String> {
    [
        "**/*.md",
        "**/docs/arrows/*.yaml",
        "**/*.json",
        "**/tests/**",
        "**/test/**",
        "**/evals/**",
        "**/*.test.*",
        "**/*.spec.*",
        "**/*_test.*",
        "**/test_*",
    ]
    .into_iter()
    .map(str::to_owned)
    .chain(
        lid_core::parse::source::CODE_EXTENSIONS
            .iter()
            .map(|ext| format!("**/*.{ext}")),
    )
    .collect()
}

/// `path` as a glob that matches only itself: each metacharacter that can
/// open a pattern (`*`, `?`, `[`, `{`, `}`) sits alone in a class. A `]` is
/// literal once no `[` is left open.
fn glob_literal(path: &str) -> String {
    let mut glob = String::with_capacity(path.len());
    for ch in path.chars() {
        if matches!(ch, '*' | '?' | '[' | '{' | '}') {
            glob.extend(['[', ch, ']']);
        } else {
            glob.push(ch);
        }
    }
    glob
}

/// The registration ID of [`evidence_globs`]' watchers.
const EVIDENCE_WATCHER: &str = "lid-evidence-watcher";

/// A file watcher's glob.
#[derive(Debug, Clone, PartialEq, Eq)]
enum WatchGlob {
    /// A glob matched against the workspace's files.
    Workspace(String),
    /// `pattern` under the directory `dir`, which is taken literally and
    /// may lie outside the workspace.
    Under { dir: PathBuf, pattern: &'static str },
}

impl WatchGlob {
    /// The glob as one string, the directory of [`Self::Under`] escaped
    /// with [`glob_literal`].
    fn plain(&self) -> String {
        match self {
            Self::Workspace(glob) => glob.clone(),
            // Not `Path::join`: in a glob `\` escapes, it does not separate.
            Self::Under { dir, pattern } => {
                format!("{}/{pattern}", glob_literal(&lid_core::path::slash(dir)))
            }
        }
    }
}

/// `path`, relative to the project root, as a glob that matches only that
/// file: `./` would match nothing, and `\` is an escape in a glob.
fn file_glob(path: &Path) -> String {
    path.components()
        .filter_map(|part| match part {
            Component::Normal(name) => Some(glob_literal(&name.to_string_lossy())),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// `pattern`, a `settings.results` entry, as a glob matching the files
/// `lid-core` reads for it: the components before the first with a glob
/// character are literal ([`lid_core::junit::is_glob`]), so a path with
/// none names one file.
fn results_glob(pattern: &str) -> String {
    let mut literal = true;
    pattern
        .split('/')
        // `lid-core` skips `.` components.
        .filter(|part| !part.is_empty() && *part != ".")
        .map(|part| {
            literal &= !lid_core::junit::is_glob(part);
            if literal {
                glob_literal(part)
            } else {
                part.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// What the project reads that only its own files name, as watcher globs:
/// the test and code paths its arrow docs declare, which hold citations in
/// files of any extension; the JUnit files `settings.results` names; the
/// file `settings.baseline` names; and with `settings.base` the git refs that
/// can move it, under their directories in `git` (a linked worktree or a
/// submodule keeps them outside the workspace). A change there reloads the
/// project, so re-running the tests or moving the base refreshes
/// `proven-coverage` and `lost-links`, and another baseline hides other
/// findings.
fn evidence_globs(repo: &LidRepo, git: Option<&GitDirs>) -> Vec<WatchGlob> {
    let settings = repo.settings();
    let classifier = lid_core::parse::source::PathClassifier::from_arrow_docs(&repo.arrow_docs);
    let mut globs: Vec<WatchGlob> = classifier
        .declared()
        .map(|p| glob_literal(&p.to_string_lossy()))
        .flat_map(|p| [format!("**/{p}"), format!("**/{p}/**")])
        .map(WatchGlob::Workspace)
        .collect();
    // Relative to the project root, which may sit anywhere in the
    // workspace: `lid-core` takes no absolute entry.
    globs.extend(
        settings
            .results
            .iter()
            .map(|p| WatchGlob::Workspace(format!("**/{}", results_glob(p)))),
    );
    globs.extend(
        settings
            .baseline
            .iter()
            .map(|p| WatchGlob::Workspace(format!("**/{}", file_glob(Path::new(p))))),
    );
    if settings.base.is_some() {
        match git {
            Some(git) => globs.extend([
                WatchGlob::Under {
                    dir: git.git_dir.clone(),
                    pattern: "HEAD",
                },
                WatchGlob::Under {
                    dir: git.common_dir.join("refs"),
                    pattern: "**",
                },
                WatchGlob::Under {
                    dir: git.common_dir.clone(),
                    pattern: "packed-refs",
                },
            ]),
            // Git could not say: where a plain checkout keeps them.
            None => globs.extend(
                ["**/.git/HEAD", "**/.git/refs/**", "**/.git/packed-refs"]
                    .map(|g| WatchGlob::Workspace(g.to_owned())),
            ),
        }
    }
    globs
}

/// `glob` as a watcher. A client matches a plain glob only inside the
/// workspace, so one under a directory, which may lie outside it, becomes
/// a pattern relative to that directory when the client takes those.
fn watcher(glob: &WatchGlob, relative_patterns: bool) -> FileSystemWatcher {
    let relative = match glob {
        WatchGlob::Under { dir, pattern } if relative_patterns => Url::from_directory_path(dir)
            .ok()
            .map(|base| RelativePattern {
                base_uri: OneOf::Right(base),
                pattern: (*pattern).to_owned(),
            }),
        _ => None,
    };
    FileSystemWatcher {
        glob_pattern: relative
            .map_or_else(|| GlobPattern::String(glob.plain()), GlobPattern::Relative),
        kind: None,
    }
}

/// The language server: a handle on [`State`], which a spawned reload can
/// share without holding up tower-lsp's dispatch loop.
#[derive(Debug)]
pub struct LidServer {
    state: Arc<State>,
}

impl std::ops::Deref for LidServer {
    type Target = Arc<State>;
    fn deref(&self) -> &Arc<State> {
        &self.state
    }
}

#[derive(Debug)]
pub struct State {
    client: Client,
    store: DocStore,
    /// Current LID repository snapshot. Wrapped in `Arc` so handlers
    /// can clone a cheap reference without holding the lock across I/O.
    repo: RwLock<Option<Arc<LidRepo>>>,
    /// Path used as the starting hint for repo discovery, cached on
    /// first successful load so reloads know where to look.
    repo_root: OnceCell<PathBuf>,
    /// Whether the client accepts snippet completions, from `initialize`.
    /// The LSP spec forbids sending snippets to a client that did not say so.
    snippet_support: AtomicBool,
    /// Whether the client takes relative watcher patterns, from `initialize`.
    relative_pattern_support: AtomicBool,
    /// Whether the client accepts `workspace/codeLens/refresh`, from `initialize`.
    code_lens_refresh: AtomicBool,
    /// Whether the client accepts `workspace/semanticTokens/refresh`, from
    /// `initialize`.
    semantic_tokens_refresh: AtomicBool,
    /// Whether the client asked for `lid/checkSummary`
    /// (`initializationOptions.checkSummary`), from `initialize`.
    check_summary: AtomicBool,
    /// The last `lid/checkSummary` sent, so an unchanged one is not resent.
    last_summary: Mutex<Option<CheckSummaryParams>>,
    /// The full check suite's diagnostics from the last load, by file.
    workspace_diags: RwLock<WorkspaceMap>,
    /// The URIs whose last publish had diagnostics. Only
    /// [`State::publish`] writes it, under `publish_lock`.
    shown: Mutex<BTreeSet<Url>>,
    /// The `staleness` diagnostics computed from the open buffers, which
    /// replace the last load's: a stamped spec or its test block edited and
    /// not yet saved shows as stale, and undoing the edit clears it.
    live_staleness: RwLock<WorkspaceMap>,
    /// Bumped by every reload request; a reload only applies its result
    /// while it is still the latest.
    reload_gen: AtomicU64,
    /// How many discoveries are in progress. A file change waits for them,
    /// as only a loaded project tells whether it reads the file.
    discovering: watch::Sender<usize>,
    /// Held while computing and sending diagnostics, so publishes reach the
    /// client in the order their inputs were read. A reload runs alongside
    /// the handlers: without this, its publish of an open buffer, computed
    /// from text read before an edit, could land after the edit's own
    /// publish and leave stale diagnostics.
    publish_lock: Mutex<()>,
    /// Serializes Navigator edits: each reads `index.yaml`, patches it and
    /// writes it back, so two at once would lose one.
    edit_lock: Mutex<()>,
    /// The error of the last load while it is failing; `lid/graph` answers
    /// with it instead of the last good snapshot.
    last_load_error: Mutex<Option<String>>,
    /// The client's workspace root, from `initialize`: where to discover
    /// the repo before any file is opened.
    workspace_root: OnceCell<PathBuf>,
    /// The workspace root as the client spells it, so files are published
    /// under the client's spelling.
    client_root: OnceCell<ClientRoot>,
    /// The `settings.base` project of the last load, by the commit it
    /// named: a reload that has not moved it skips `git archive`.
    base_cache: Arc<StdMutex<BaseCache>>,
    /// The [`evidence_globs`] registered with the client, so they are
    /// registered again only when they change.
    evidence_watchers: Mutex<Vec<WatchGlob>>,
    /// Loads the repo; [`load`] but in tests.
    loader: Loader,
    /// Computes the live staleness; [`live_staleness`] but in tests.
    live_check: LiveCheck,
}

impl LidServer {
    pub(crate) fn new(client: Client) -> Self {
        Self::with_loader(client, load)
    }

    /// Run `f` on a blocking thread with the server state. For handlers
    /// that read files from disk (references, rename and code actions read
    /// every file citing a spec, and go to definition reads the one defining
    /// it) or resolve paths there (hover, workspace symbols, code lenses and
    /// document links), so a large project does not hold up an async worker
    /// serving other requests.
    async fn blocking<T: Send + 'static>(
        &self,
        f: impl FnOnce(&State) -> T + Send + 'static,
    ) -> Result<T> {
        let state = Arc::clone(&self.state);
        tokio::task::spawn_blocking(move || f(&state))
            .await
            .map_err(|e| internal(format!("request task failed: {e}")))
    }

    fn with_loader(client: Client, loader: Loader) -> Self {
        Self {
            state: Arc::new(State::new(client, loader, live_staleness)),
        }
    }
}

/// One discovery in progress, counted until it is dropped: a request that
/// the client cancels drops its handler in the middle of one.
struct Discovering<'a>(&'a watch::Sender<usize>);

impl<'a> Discovering<'a> {
    fn start(count: &'a watch::Sender<usize>) -> Self {
        count.send_modify(|count| *count += 1);
        Self(count)
    }
}

impl Drop for Discovering<'_> {
    fn drop(&mut self) {
        self.0.send_modify(|count| *count -= 1);
    }
}

impl State {
    fn new(client: Client, loader: Loader, live_check: LiveCheck) -> Self {
        Self {
            client,
            loader,
            live_check,
            store: DocStore::new(),
            repo: RwLock::new(None),
            repo_root: OnceCell::new(),
            snippet_support: AtomicBool::new(false),
            relative_pattern_support: AtomicBool::new(false),
            code_lens_refresh: AtomicBool::new(false),
            semantic_tokens_refresh: AtomicBool::new(false),
            check_summary: AtomicBool::new(false),
            last_summary: Mutex::new(None),
            shown: Mutex::new(BTreeSet::new()),
            live_staleness: RwLock::new(WorkspaceMap::new()),
            workspace_diags: RwLock::new(WorkspaceMap::new()),
            reload_gen: AtomicU64::new(0),
            discovering: watch::Sender::new(0),
            publish_lock: Mutex::new(()),
            edit_lock: Mutex::new(()),
            last_load_error: Mutex::new(None),
            workspace_root: OnceCell::new(),
            client_root: OnceCell::new(),
            base_cache: Arc::new(StdMutex::new(BaseCache::default())),
            evidence_watchers: Mutex::new(Vec::new()),
        }
    }

    /// Load the repo above `start` on a blocking thread.
    async fn load_blocking(
        &self,
        start: PathBuf,
    ) -> std::result::Result<Load, tokio::task::JoinError> {
        let cache = Arc::clone(&self.base_cache);
        let loader = self.loader;
        tokio::task::spawn_blocking(move || loader(&start, &cache)).await
    }

    /// Watch what only `repo`'s own files name ([`evidence_globs`]),
    /// replacing the watchers registered for the previous load, then reload:
    /// a change since the load that named them sent no event. Spawned, as a
    /// handler that waits for the client holds up other requests.
    fn watch_evidence(self: &Arc<Self>, repo: &LidRepo, git: Option<&GitDirs>) {
        let globs = evidence_globs(repo, git);
        let relative_patterns = self.relative_pattern_support.load(Ordering::Relaxed);
        let state = Arc::clone(self);
        tokio::spawn(async move {
            let client = &state.client;
            let mut registered = state.evidence_watchers.lock().await;
            if *registered == globs {
                return;
            }
            if !registered.is_empty() {
                let gone = Unregistration {
                    id: EVIDENCE_WATCHER.to_owned(),
                    method: "workspace/didChangeWatchedFiles".to_owned(),
                };
                if let Err(e) = client.unregister_capability(vec![gone]).await {
                    tracing::warn!(error = %e, "could not unregister the evidence watchers");
                }
            }
            registered.clear();
            if globs.is_empty() {
                return;
            }
            let watchers = globs
                .iter()
                .map(|glob| watcher(glob, relative_patterns))
                .collect();
            let opts = DidChangeWatchedFilesRegistrationOptions { watchers };
            let reg = Registration {
                id: EVIDENCE_WATCHER.to_owned(),
                method: "workspace/didChangeWatchedFiles".to_owned(),
                register_options: serde_json::to_value(opts).ok(),
            };
            // A client that cannot register watchers is not asked again
            // until the globs change.
            let watching = client.register_capability(vec![reg]).await;
            *registered = globs;
            match watching {
                Ok(()) => state.schedule_reload(),
                Err(e) => {
                    tracing::warn!(error = %e, "could not register the evidence watchers");
                }
            }
        });
    }

    /// Ask the client to watch the files of any project ([`watcher_globs`]).
    /// Once it does, and the project's first load is applied, reload: a
    /// change before that sent no event.
    fn watch_files(self: &Arc<Self>) {
        let watchers = watcher_globs()
            .into_iter()
            .map(|glob| FileSystemWatcher {
                glob_pattern: GlobPattern::String(glob),
                kind: None,
            })
            .collect();
        let opts = DidChangeWatchedFilesRegistrationOptions { watchers };
        let reg = Registration {
            id: "lid-file-watcher".to_owned(),
            method: "workspace/didChangeWatchedFiles".to_owned(),
            register_options: serde_json::to_value(opts).ok(),
        };
        let state = Arc::clone(self);
        tokio::spawn(async move {
            if let Err(e) = state.client.register_capability(vec![reg]).await {
                tracing::warn!(error = %e, "could not register file watchers");
                return;
            }
            state.discovered().await;
            state.schedule_reload();
        });
    }

    // ── Repo access ────────────────────────────────────────────────────────────

    /// Return the current repo snapshot (cheap `Arc` clone). If no repo
    /// has been discovered yet, attempt discovery using `hint` as the
    /// starting path. Returns `None` when the URI is not a file path or
    /// no LID repo exists above it.
    async fn get_repo(self: &Arc<Self>, hint: &Url) -> Option<Arc<LidRepo>> {
        // Fast path: already loaded.
        {
            let guard = self.repo.read().await;
            if guard.is_some() {
                return guard.clone();
            }
        }

        // Slow path: first discovery.
        let Ok(path) = hint.to_file_path() else {
            tracing::debug!(uri = %hint, "uri is not a file path; skipping repo discovery");
            return None;
        };
        self.discover_and_store(path).await
    }

    /// The open document at `uri`. A request on a document the client never
    /// opened is the client's mistake: say so rather than answer `null`.
    fn open_document(&self, uri: &Url, request: &str) -> Result<Arc<Document>> {
        self.store.get(uri.as_str()).ok_or_else(|| {
            let message = format!("{uri} is not open in lid-lsp");
            tracing::warn!("{request}: {message}");
            invalid_request(message)
        })
    }

    /// Whether the buffer `uri` is a spec file: by its name, or because the
    /// project loaded it as one. The name is checked first: it needs no
    /// repo, so a `*-specs.md` file is recognised even when `index.yaml` is
    /// broken. Only other Markdown files wait for a load.
    async fn is_spec_buffer(self: &Arc<Self>, uri: &Url) -> bool {
        if has_spec_file_name(uri) {
            return true;
        }
        if !is_markdown(uri) {
            return false;
        }
        let Some(repo) = self.get_repo(uri).await else {
            return false;
        };
        project_path(Some(&repo), uri).is_some_and(|path| repo.is_spec_file(&path))
    }

    /// Load the repo above `hint` on a blocking thread, store it and
    /// publish its findings. A load error is published in their place;
    /// `None` is returned unless a repo loaded. If a reload was requested
    /// meanwhile, that one loads the project, or a new one if it may not
    /// have known the root.
    async fn discover_and_store(self: &Arc<Self>, hint: PathBuf) -> Option<Arc<LidRepo>> {
        let _discovering = Discovering::start(&self.discovering);
        let generation = self.reload_gen.load(Ordering::SeqCst);
        let loaded = self.load_blocking(hint).await;
        // A reload requested meanwhile, or another discovery that already
        // stored a repo, has newer state: keep it. Checked under
        // publish_lock and held through the store and publish, as in
        // `reload_now`.
        let publishing = self.publish_lock.lock().await;
        if self.reload_gen.load(Ordering::SeqCst) != generation || self.repo.read().await.is_some()
        {
            // That reload may have started without this root: skipped, or
            // from a workspace root above the project. Unless the root was
            // known, request one that starts from it.
            let root = match &loaded {
                Ok(Load::Loaded(repo, ..)) => Some(repo.root.clone()),
                Ok(Load::Failed { root, .. }) => Some(root.clone()),
                Ok(Load::NotALidRepo) => None,
                Err(e) => {
                    tracing::error!(error = %e, "superseded LID repo discovery task panicked");
                    None
                }
            };
            if root.is_some_and(|root| self.repo_root.set(root).is_ok()) {
                self.schedule_reload();
            }
            let stored = self.repo.read().await.clone();
            tracing::info!(
                loaded = stored.is_some(),
                "discovery superseded by a reload or another discovery"
            );
            return stored;
        }
        match loaded {
            Ok(Load::Loaded(repo, map, git)) => {
                tracing::info!(root = %lid_core::path::plain(&repo.root).display(), "LID repo discovered");
                *self.last_load_error.lock().await = None;
                self.watch_evidence(&repo, git.as_ref());
                let arc = self.store_repo(repo).await;
                // Publish even if the findings are the stored ones: there was
                // no repo until now, and those of the open buffers need one.
                let summary = self.summarize(&map);
                self.publish_workspace_locked(map, false, summary).await;
                drop(publishing);
                self.send_graph_changed().await;
                Some(arc)
            }
            Ok(Load::NotALidRepo) => {
                // Finding nothing here says nothing about a project already
                // known. A load error without a root is from a panic: keep
                // it if a reload can start from the workspace root and
                // settle it, else nothing would ever clear it.
                let mut error = self.last_load_error.lock().await;
                if self.repo_root.get().is_none()
                    && (error.is_none() || self.workspace_root.get().is_none())
                {
                    *error = None;
                    // Under the lock, in order with a reload's publishes.
                    self.send_summary(check_summary::no_project()).await;
                }
                None
            }
            Ok(Load::Failed { root, map, message }) => {
                *self.last_load_error.lock().await = Some(message);
                // Remember the root so saves reload it once it is fixed.
                let _ = self.repo_root.get_or_init(|| async { root }).await;
                // Requests retry discovery while there is no repo; publish
                // the error once, not on every hover.
                let summary = self.summarize(&map);
                self.publish_workspace_locked(map, true, summary).await;
                drop(publishing);
                self.send_graph_changed().await;
                None
            }
            Err(e) => {
                // A defect in loading: say so in the status bar rather than
                // leave it waiting for a first check that never comes.
                tracing::error!(error = %e, "LID repo discovery task panicked");
                let summary = check_summary::internal_error();
                *self.last_load_error.lock().await = summary.message.clone();
                self.send_summary(summary).await;
                None
            }
        }
    }

    async fn store_repo(&self, repo: Box<LidRepo>) -> Arc<LidRepo> {
        let _ = self
            .repo_root
            .get_or_init(|| async { repo.root.clone() })
            .await;
        let arc = Arc::from(repo);
        *self.repo.write().await = Some(Arc::clone(&arc));
        arc
    }

    /// Wait until no discovery is in progress.
    async fn discovered(&self) {
        let mut discovering = self.discovering.subscribe();
        // It fails only once the sender is gone, and `self` holds that.
        let _ = discovering.wait_for(|count| *count == 0).await;
    }

    /// Reload after the files `uris` changed on disk, unless the project
    /// reads none of them. The event does not replace a first load in
    /// progress: a build that keeps writing could keep it from ever finishing.
    async fn files_changed(self: &Arc<Self>, uris: Vec<Url>) {
        self.discovered().await;
        // JSON and code are watched everywhere, so build output and
        // dependencies (`target/`, `node_modules/`) send events for files
        // no load reads.
        if let Some(repo) = self.repo.read().await.clone() {
            let unread = tokio::task::spawn_blocking(move || {
                !uris.is_empty() && uris.iter().all(|uri| is_unread(&repo, uri))
            })
            .await;
            if unread.unwrap_or(false) {
                return;
            }
        }
        self.schedule_reload();
    }

    /// Reload after a save, a file change, new watchers, a superseded
    /// discovery or a reload that moved the baseline. Debounced in a spawned
    /// task, so that the caller goes on at once: wait [`RELOAD_DEBOUNCE`],
    /// and give up if another reload was requested meanwhile, or once loaded
    /// if one was requested while loading.
    fn schedule_reload(self: &Arc<Self>) {
        let generation = self.reload_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let state = Arc::clone(self);
        tokio::spawn(async move { state.reload(generation).await });
    }

    /// The reload requested as `generation` by [`State::schedule_reload`].
    async fn reload(self: &Arc<Self>, generation: u64) {
        let current = || self.reload_gen.load(Ordering::SeqCst) == generation;
        tokio::time::sleep(RELOAD_DEBOUNCE).await;
        if !current() {
            return;
        }
        self.reload_now(generation).await;
    }

    /// Load the repo again without waiting, and apply the result unless a
    /// newer reload was requested, or a discovery found the project,
    /// meanwhile. That discovery read the disk after the change that asked
    /// for this reload, or it would have been superseded itself.
    async fn reload_now(self: &Arc<Self>, generation: u64) -> Reload {
        let known = self.repo_root.get();
        let current = || {
            self.reload_gen.load(Ordering::SeqCst) == generation
                && known.is_some() == self.repo_root.get().is_some()
        };
        let Some(root) = known.or_else(|| self.workspace_root.get()).cloned() else {
            tracing::debug!("reload skipped: repo root not yet known");
            return Reload::Skipped;
        };
        let loaded = match self.load_blocking(root).await {
            Ok(loaded) => loaded,
            Err(e) => {
                tracing::error!(error = %e, "repo reload task panicked — keeping previous snapshot");
                let _publishing = self.publish_lock.lock().await;
                if !current() {
                    return Reload::Superseded;
                }
                // A failed load, like `Load::Failed`: the snapshot may be
                // behind an edit just written, so lid/graph must not draw it.
                let summary = check_summary::internal_error();
                *self.last_load_error.lock().await = summary.message.clone();
                self.send_summary(summary).await;
                return Reload::Panicked;
            }
        };
        // The generation check, the store and the publish are one step under
        // publish_lock: checked first and stored later, a reload that a newer
        // one overtook in between would store its older snapshot over the
        // newer one (formal/lid-lsp/LspReload.tla, NoOlderOverwrite).
        let publishing = self.publish_lock.lock().await;
        if !current() {
            return Reload::Superseded;
        }
        let before = spec_files_without_the_name(self.repo.read().await.as_deref());
        match loaded {
            Load::Loaded(repo, map, git) => {
                tracing::info!(root = %lid_core::path::plain(&repo.root).display(), "LID repo reloaded");
                *self.last_load_error.lock().await = None;
                self.watch_evidence(&repo, git.as_ref());
                let replaced = self.repo.read().await.clone();
                let repo = self.store_repo(repo).await;
                // Until now events were judged by the replaced snapshot, and
                // `is_unread` dropped one for a baseline it does not name.
                // This load may have read the disk before that write.
                if replaced.is_some_and(|old| baseline_path(&old) != baseline_path(&repo)) {
                    self.schedule_reload();
                }
                let summary = self.summarize(&map);
                self.publish_workspace_locked(map, false, summary).await;
                self.send_graph_changed().await;
            }
            // `index.yaml` is gone: this is no longer a LID repo. Drop the
            // snapshot too, or open buffers keep its diagnostics.
            Load::NotALidRepo => {
                *self.last_load_error.lock().await = None;
                *self.repo.write().await = None;
                self.publish_workspace_locked(
                    WorkspaceMap::new(),
                    false,
                    check_summary::no_project(),
                )
                .await;
                self.send_graph_changed().await;
            }
            Load::Failed { root, map, message } => {
                *self.last_load_error.lock().await = Some(message);
                let _ = self.repo_root.get_or_init(|| async { root }).await;
                let summary = self.summarize(&map);
                self.publish_workspace_locked(map, false, summary).await;
                self.send_graph_changed().await;
            }
        }
        let after = spec_files_without_the_name(self.repo.read().await.as_deref());
        drop(publishing);
        self.refresh_code_lenses();
        if before != after {
            self.refresh_semantic_tokens();
        }
        Reload::Applied
    }

    /// Tell the client to re-request `lid/graph`.
    async fn send_graph_changed(&self) {
        self.client
            .send_notification::<GraphChanged>(serde_json::json!({}))
            .await;
    }

    // ── Navigator ──────────────────────────────────────────────────────────────

    /// The repo for a Navigator request: the loaded one, else discovered
    /// from `root`, else from the workspace root. The error is the load
    /// error, or "not a LID project".
    async fn navigator_repo(self: &Arc<Self>, root: Option<&Url>) -> Result<Arc<LidRepo>> {
        if let Some(repo) = self.repo.read().await.clone() {
            return Ok(repo);
        }
        let hint = root
            .and_then(|u| u.to_file_path().ok())
            .or_else(|| self.workspace_root.get().cloned())
            .ok_or_else(|| Error::invalid_params("no project root: pass `root`".to_owned()))?;
        if let Some(repo) = self.discover_and_store(hint.clone()).await {
            return Ok(repo);
        }
        // Discovery published its findings; say why it found no repo.
        match tokio::task::spawn_blocking(move || LidRepo::discover(&hint)).await {
            Ok(Ok(repo)) => Ok(Arc::new(repo)),
            Ok(Err(e)) => Err(navigator::load_error(&e)),
            Err(e) => Err(internal(format!("repo discovery task failed: {e}"))),
        }
    }

    /// Run one Navigator command: parse, edit on a blocking thread under
    /// the edit lock, reload so diagnostics and `lid/graphChanged` follow,
    /// and answer with the edit's message.
    ///
    /// The edit validates against the disk, not the cached snapshot, which
    /// a superseded reload can leave behind a previous edit. Run it in a
    /// spawned task: a cancelled request must not skip the reload.
    async fn run_navigator_command(
        self: Arc<Self>,
        name: String,
        argument: serde_json::Value,
    ) -> Result<serde_json::Value> {
        let command = Command::parse(&name, argument)?;
        let _editing = self.edit_lock.lock().await;
        let hint = self
            .repo_root
            .get()
            .or_else(|| self.workspace_root.get())
            .cloned()
            .ok_or_else(|| Error::invalid_params("no project root".to_owned()))?;
        let edited = tokio::task::spawn_blocking(move || {
            let repo = LockedRepo::open(&hint).map_err(|e| navigator::load_error(&e))?;
            command.run(&repo).map_err(|e| navigator::edit_error(&e))
        })
        .await
        .map_err(|e| internal(format!("edit task failed: {e}")))??;
        // Until the edit is in the cached snapshot, the next request would
        // validate against a stale one: retry past superseding reloads.
        let reload = loop {
            let generation = self.reload_gen.fetch_add(1, Ordering::SeqCst) + 1;
            let reload = self.reload_now(generation).await;
            if reload != Reload::Superseded {
                break reload;
            }
        };
        if reload == Reload::Panicked {
            // The edit is on disk, so an error would misreport it; the cached
            // snapshot is behind it. Have the client read the graph again: it
            // gets the load error until the next reload succeeds.
            self.send_graph_changed().await;
        }
        let reload_failed = (reload == Reload::Panicked).then(|| RELOAD_FAILED_WARNING.to_owned());
        let warnings: Vec<String> = edited.warning.into_iter().chain(reload_failed).collect();
        let mut result = serde_json::json!({ "message": edited.action });
        if !warnings.is_empty() {
            result["warning"] = warnings.join("; ").into();
        }
        Ok(result)
    }

    // ── Diagnostics ────────────────────────────────────────────────────────────

    /// The URI of `path` as the client spells it: rebased onto the client's
    /// workspace root when it lies under the resolved one.
    fn client_uri(&self, path: &Path) -> Option<Url> {
        handlers::files::client_uri(self.client_root.get(), path)
    }

    /// The files of `repo` for a request from the document `uri`, if it comes
    /// from one. Blocking.
    fn project_files(&self, repo: &LidRepo, uri: Option<&Url>) -> ProjectFiles<'_> {
        ProjectFiles::new(repo, &self.store, self.client_root.get(), uri)
    }

    /// Publish the diagnostics of `uri`, with related locations as the client
    /// spells them. The stored ones have the project's own paths.
    async fn publish(&self, uri: Url, mut diagnostics: Vec<Diagnostic>, version: Option<i32>) {
        let related = diagnostics
            .iter_mut()
            .filter_map(|d| d.related_information.as_mut())
            .flatten();
        for info in related {
            let related = &mut info.location.uri;
            if let Some(spelled) = (related.to_file_path().ok()).and_then(|p| self.client_uri(&p)) {
                *related = spelled;
            }
        }
        // A canceled request can stop here at each await: `shown` may then
        // name a URI too many, which costs an empty publish, but never one
        // too few.
        let empty = diagnostics.is_empty();
        if !empty {
            self.shown.lock().await.insert(uri.clone());
        }
        self.client
            .publish_diagnostics(uri.clone(), diagnostics, version)
            .await;
        if empty {
            self.shown.lock().await.remove(&uri);
        }
    }

    /// Take the diagnostics shown under `uri` away, if there are any. When
    /// they move to another URI this goes before the publish there: editors
    /// take URIs that differ only in escaping as one, and would drop what was
    /// just published.
    async fn clear(&self, uri: &Url) {
        let shown = self.shown.lock().await.contains(uri);
        if shown {
            self.publish(uri.clone(), Vec::new(), None).await;
        }
    }

    /// The documents in which the file with the findings of `path` in `map`
    /// is open, by URI.
    fn open_at(
        &self,
        repo: Option<&LidRepo>,
        map: &WorkspaceMap,
        path: &Path,
    ) -> Vec<(Url, Arc<Document>)> {
        let root = self.repo_root.get().map(PathBuf::as_path);
        let mut open: Vec<_> = (self.store.snapshot_all().into_iter())
            .filter_map(|doc| Some((Url::parse(&doc.uri).ok()?, doc)))
            .filter(|(uri, _)| finding_path(repo, root, map, uri).as_deref() == Some(path))
            .collect();
        open.sort_by(|(a, _), (b, _)| a.cmp(b));
        open
    }

    /// The stored workspace diagnostics for the file at `path`.
    async fn workspace_entries(&self, path: &Path) -> Vec<WorkspaceDiagnostic> {
        self.workspace_diags
            .read()
            .await
            .get(path)
            .cloned()
            .unwrap_or_default()
    }

    /// Compute and publish diagnostics for the open buffer `uri` from its
    /// latest text in the store. No-ops when no LID repo is loaded or the
    /// buffer was closed meanwhile.
    async fn publish_diagnostics_for(self: &Arc<Self>, uri: Url) {
        // Before the lock: a first discovery publishes the workspace itself.
        if self.get_repo(&uri).await.is_none() {
            return;
        }
        let _publishing = self.publish_lock.lock().await;
        // Read again under the lock: a reload that held it meanwhile may
        // have replaced or dropped the repo and published from that.
        let Some(repo) = self.repo.read().await.clone() else {
            return;
        };
        let Some(doc) = self.store.get(uri.as_str()) else {
            return;
        };
        let buffer = buffer_diagnostics_async(&repo, &uri, &doc.text).await;
        let path = (uri.scheme() == "file")
            .then(|| project_path(Some(&repo), &uri))
            .flatten();
        let live = if path.as_deref().is_some_and(|p| affects_staleness(&repo, p)) {
            self.refresh_live(&repo, Some(&uri)).await
        } else {
            self.live_staleness.read().await.clone()
        };
        let workspace = match &path {
            Some(p) => with_live(&self.workspace_entries(p).await, live.get(p)),
            None => Vec::new(),
        };
        // The file was closed until now, or is open under another URI too.
        if let Some(closed) = path.as_deref().and_then(|p| self.client_uri(p))
            && closed != uri
            && self.store.get(closed.as_str()).is_none()
        {
            self.clear(&closed).await;
        }
        self.publish(uri, wsd::merge(&workspace, Some(buffer)), Some(doc.version))
            .await;
    }

    /// Recompute the live staleness from the open buffers and republish
    /// every file whose live staleness changed, but not under `skip`, which
    /// the caller publishes: an edit in one file can make a stamped spec in
    /// another stale, or fresh again. The caller holds `publish_lock`.
    async fn refresh_live(&self, repo: &Arc<LidRepo>, skip: Option<&Url>) -> WorkspaceMap {
        let live = self.current_live(repo).await;
        let old = std::mem::replace(&mut *self.live_staleness.write().await, live.clone());
        let changed: BTreeSet<&PathBuf> = old
            .keys()
            .chain(live.keys())
            .filter(|p| old.get(*p) != live.get(*p))
            .collect();
        for p in changed {
            self.publish_path(repo, p, live.get(p), skip).await;
        }
        live
    }

    /// The live staleness of `repo` and the open buffers; none while the
    /// stored findings are a load error, which replaces every finding. The
    /// last error does not tell: a panicked reload keeps the findings. When
    /// the computation panics, the findings of the last load stand in: none
    /// would read as corrected, and an older live result could name a spec
    /// or text that is gone.
    async fn current_live(&self, repo: &Arc<LidRepo>) -> WorkspaceMap {
        if wsd::is_load_error(&*self.workspace_diags.read().await) {
            return WorkspaceMap::new();
        }
        let repo = Arc::clone(repo);
        let docs = self.store.snapshot_all();
        let live_check = self.live_check;
        match tokio::task::spawn_blocking(move || live_check(&repo, &docs)).await {
            Ok(live) => live,
            Err(e) => {
                tracing::error!(error = %e, "live staleness task failed — showing the last load's");
                saved_staleness(&*self.workspace_diags.read().await)
            }
        }
    }

    /// Publish the file at `path` with its stored workspace diagnostics, its
    /// `live` staleness and, when it is open, its buffer diagnostics: under
    /// each URI it is open by, else under that of the closed file, but not
    /// under `skip`.
    async fn publish_path(
        &self,
        repo: &Arc<LidRepo>,
        path: &Path,
        live: Option<&Vec<WorkspaceDiagnostic>>,
        skip: Option<&Url>,
    ) {
        let stored = self.workspace_entries(path).await;
        let workspace = with_live(&stored, live);
        let open = self.open_at(Some(repo), &*self.workspace_diags.read().await, path);
        if open.is_empty()
            && let Some(uri) = self.client_uri(path)
            && Some(&uri) != skip
        {
            self.publish(uri, wsd::merge(&workspace, None), None).await;
        }
        for (uri, doc) in open {
            if Some(&uri) == skip {
                continue;
            }
            let buffer = buffer_diagnostics_async(repo, &uri, &doc.text).await;
            self.publish(uri, wsd::merge(&workspace, Some(buffer)), Some(doc.version))
                .await;
        }
    }

    /// Store `map` as the workspace diagnostics and publish every file
    /// whose diagnostics may have changed: each open buffer (whose buffer
    /// diagnostics follow the repo), each closed file with findings, and each
    /// URI that shows some and no longer has any. With `only_if_changed`,
    /// nothing is published when `map` is the stored one. Then send `summary`
    /// as `lid/checkSummary`, after the diagnostics. The caller holds
    /// `publish_lock`, so a publish is ordered with the generation check and
    /// the store that produced it.
    async fn publish_workspace_locked(
        &self,
        map: WorkspaceMap,
        only_if_changed: bool,
        summary: CheckSummaryParams,
    ) {
        {
            let mut stored = self.workspace_diags.write().await;
            if only_if_changed && *stored == map {
                drop(stored);
                // The same load error again, but a panic in between may have
                // sent another summary.
                self.send_summary(summary).await;
                return;
            }
            stored.clone_from(&map);
        }
        let repo = self.repo.read().await.clone();
        let live = match repo.as_ref() {
            Some(r) => self.current_live(r).await,
            None => WorkspaceMap::new(),
        };
        self.live_staleness.write().await.clone_from(&live);
        let entries = |path: &PathBuf| {
            with_live(map.get(path).map_or(&[][..], Vec::as_slice), live.get(path))
        };

        let root = self.repo_root.get().map(PathBuf::as_path);
        let open: Vec<(Url, Arc<Document>, Option<PathBuf>)> = (self.store.snapshot_all())
            .into_iter()
            .filter_map(|doc| {
                let uri = Url::parse(&doc.uri).ok()?;
                let path = finding_path(repo.as_deref(), root, &map, &uri);
                Some((uri, doc, path))
            })
            .collect();
        let open_paths: BTreeSet<&PathBuf> =
            open.iter().filter_map(|(.., path)| path.as_ref()).collect();
        let closed: BTreeMap<Url, &PathBuf> = (map.keys().chain(live.keys()))
            .filter(|path| !open_paths.contains(path))
            .filter_map(|path| Some((self.client_uri(path)?, path)))
            .collect();

        // First, as `clear` says.
        let shown = self.shown.lock().await.clone();
        for uri in &shown {
            if !closed.contains_key(uri) && !open.iter().any(|(open, ..)| open == uri) {
                self.clear(uri).await;
            }
        }
        for (uri, doc, path) in open {
            let workspace = path.as_ref().map_or_else(Vec::new, entries);
            let buffer = match repo.as_ref() {
                Some(r) => Some(buffer_diagnostics_async(r, &uri, &doc.text).await),
                None => None,
            };
            self.publish(uri, wsd::merge(&workspace, buffer), Some(doc.version))
                .await;
        }
        for (uri, path) in closed {
            self.publish(uri, wsd::merge(&entries(path), None), None)
                .await;
        }
        self.send_summary(summary).await;
    }

    /// The `lid/checkSummary` of `map`, with files under the client's URIs.
    fn summarize(&self, map: &WorkspaceMap) -> CheckSummaryParams {
        check_summary::summarize(map, |p| self.client_uri(p))
    }

    /// Send `summary` as `lid/checkSummary` if the client asked for it and
    /// it differs from the last one sent.
    async fn send_summary(&self, summary: CheckSummaryParams) {
        if !self.check_summary.load(Ordering::Relaxed) {
            return;
        }
        let mut last = self.last_summary.lock().await;
        if last.as_ref() == Some(&summary) {
            return;
        }
        *last = Some(summary.clone());
        self.client.send_notification::<CheckSummary>(summary).await;
    }
}

impl State {
    /// Remember which refresh requests the client accepts.
    fn store_refresh_support(&self, client: &ClientCapabilities) {
        let workspace = client.workspace.as_ref();
        let lenses = workspace
            .and_then(|w| w.code_lens.as_ref())
            .and_then(|c| c.refresh_support);
        let tokens = workspace
            .and_then(|w| w.semantic_tokens.as_ref())
            .and_then(|t| t.refresh_support);
        self.code_lens_refresh
            .store(lenses.unwrap_or(false), Ordering::Relaxed);
        self.semantic_tokens_refresh
            .store(tokens.unwrap_or(false), Ordering::Relaxed);
    }

    /// Ask the client to re-request code lenses: the citations of an open spec
    /// file change when other files do. Spawned, because awaiting a
    /// server-to-client request inside a handler blocks the dispatch loop that
    /// would deliver its response.
    fn refresh_code_lenses(&self) {
        if !self.code_lens_refresh.load(Ordering::Relaxed) {
            return;
        }
        let client = self.client.clone();
        tokio::spawn(async move {
            if let Err(e) = client.code_lens_refresh().await {
                tracing::warn!(error = %e, "code lens refresh failed");
            }
        });
    }

    /// Store the text and version of `uri`, or drop it when it was closed.
    async fn update_document(&self, uri: &Url, document: Option<(String, i32)>) {
        let (before, after) = match document {
            Some((text, version)) => (
                self.store.get(uri.as_str()),
                Some(self.store.upsert(uri.as_str().to_owned(), text, version)),
            ),
            None => (self.store.remove(uri.as_str()), None),
        };
        self.refresh_moved_lenses(uri, before, after).await;
    }

    /// Refresh the code lenses when the buffer of `uri` went from `before` to
    /// `after` (`None`: not open) and its citations are other ones or on other
    /// lines: the client keeps the lists it was sent.
    async fn refresh_moved_lenses(
        &self,
        uri: &Url,
        before: Option<Arc<Document>>,
        after: Option<Arc<Document>>,
    ) {
        // As for `ProjectFiles`, an old revision (`git:`) is not the file.
        if !self.code_lens_refresh.load(Ordering::Relaxed) || uri.scheme() != "file" {
            return;
        }
        let Some(repo) = self.repo.read().await.clone() else {
            return;
        };
        let Some(path) = project_path(Some(&repo), uri) else {
            return;
        };
        // Lenses list no other files.
        if !(repo.citations.iter()).any(|c| c.kind.is_source_reference() && c.file == path) {
            return;
        }
        // The file may be open under another path too, and opening or closing
        // one of its buffers changes which of them the lenses are made from.
        let other_buffer = || {
            self.store.snapshot_all().iter().any(|doc| {
                *doc.uri != *uri.as_str()
                    && Url::parse(&doc.uri).is_ok_and(|other| {
                        other.scheme() == "file"
                            && project_path(Some(&repo), &other).as_ref() == Some(&path)
                    })
            })
        };
        let lines = |doc: &Option<Arc<Document>>| {
            let text = doc.as_ref().map(|d| d.text.as_str());
            handlers::current::citation_lines(&repo, &path, text)
        };
        if lines(&before) != lines(&after)
            || (before.is_none() || after.is_none()) && other_buffer()
        {
            self.refresh_code_lenses();
        }
    }

    /// Ask the client to re-request highlighting. Spawned, as in
    /// [`Self::refresh_code_lenses`].
    fn refresh_semantic_tokens(&self) {
        if !self.semantic_tokens_refresh.load(Ordering::Relaxed) {
            return;
        }
        let client = self.client.clone();
        tokio::spawn(async move {
            if let Err(e) = client.semantic_tokens_refresh().await {
                tracing::warn!(error = %e, "semantic tokens refresh failed");
            }
        });
    }
}

impl LidServer {
    /// `lid/graph`: the project as the Navigator draws it.
    pub(crate) async fn graph(&self, params: GraphParams) -> Result<lid_core::navigator::Graph> {
        if let Some(message) = self.last_load_error.lock().await.clone() {
            return Err(internal(message));
        }
        let repo = self.navigator_repo(params.root.as_ref()).await?;
        let mut graph = lid_core::navigator::build_graph(&repo);
        let root = self.client_root.get();
        for node in &mut graph.nodes {
            let paths = (node.spec_file.iter_mut())
                .chain(&mut node.lld_file)
                .chain(&mut node.arrow_doc)
                .chain(&mut node.decision_docs);
            for path in paths {
                *path = handlers::files::client_path(root, path);
            }
        }
        Ok(graph)
    }
}

fn internal(message: String) -> Error {
    let mut e = Error::internal_error();
    e.message = message.into();
    e
}

#[tower_lsp::async_trait]
impl LanguageServer for LidServer {
    async fn initialize(&self, params: InitializeParams) -> Result<InitializeResult> {
        self.store_refresh_support(&params.capabilities);
        #[allow(deprecated)] // `root_uri` is the fallback for clients without folders
        let root = params
            .workspace_folders
            .as_ref()
            .and_then(|f| f.first())
            .and_then(|f| f.uri.to_file_path().ok())
            .or_else(|| params.root_uri.as_ref().and_then(|u| u.to_file_path().ok()));
        if let Some(root) = root {
            if let Some(client_root) = ClientRoot::new(&root) {
                let _ = self.client_root.set(client_root);
            }
            let _ = self.workspace_root.set(root);
        }
        let snippets = params
            .capabilities
            .text_document
            .and_then(|t| t.completion)
            .and_then(|c| c.completion_item)
            .and_then(|i| i.snippet_support)
            .unwrap_or(false);
        self.snippet_support.store(snippets, Ordering::Relaxed);
        let relative_patterns = params
            .capabilities
            .workspace
            .as_ref()
            .and_then(|w| w.did_change_watched_files.as_ref())
            .and_then(|w| w.relative_pattern_support)
            .unwrap_or(false);
        self.relative_pattern_support
            .store(relative_patterns, Ordering::Relaxed);
        let summary = params
            .initialization_options
            .as_ref()
            .and_then(|o| o.get("checkSummary"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        self.check_summary.store(summary, Ordering::Relaxed);
        let capabilities = ServerCapabilities {
            text_document_sync: Some(TextDocumentSyncCapability::Kind(TextDocumentSyncKind::FULL)),
            hover_provider: Some(HoverProviderCapability::Simple(true)),
            definition_provider: Some(OneOf::Left(true)),
            references_provider: Some(OneOf::Left(true)),
            workspace_symbol_provider: Some(OneOf::Left(true)),
            rename_provider: Some(OneOf::Right(RenameOptions {
                prepare_provider: Some(true),
                work_done_progress_options: WorkDoneProgressOptions::default(),
            })),
            completion_provider: Some(CompletionOptions {
                // `*` ends the `**` that opens a new spec line's ID.
                trigger_characters: Some(vec![" ".into(), ",".into(), "*".into()]),
                ..CompletionOptions::default()
            }),
            code_action_provider: Some(CodeActionProviderCapability::Options(CodeActionOptions {
                code_action_kinds: Some(vec![CodeActionKind::QUICKFIX]),
                ..CodeActionOptions::default()
            })),
            semantic_tokens_provider: Some(
                SemanticTokensServerCapabilities::SemanticTokensOptions(SemanticTokensOptions {
                    legend: handlers::semantic_tokens::legend(),
                    full: Some(SemanticTokensFullOptions::Bool(true)),
                    range: Some(true),
                    ..SemanticTokensOptions::default()
                }),
            ),
            document_link_provider: Some(DocumentLinkOptions {
                resolve_provider: Some(false),
                work_done_progress_options: WorkDoneProgressOptions::default(),
            }),
            document_symbol_provider: Some(OneOf::Left(true)),
            code_lens_provider: Some(CodeLensOptions {
                resolve_provider: Some(false),
            }),
            execute_command_provider: Some(ExecuteCommandOptions {
                commands: COMMANDS.iter().map(|c| (*c).to_owned()).collect(),
                work_done_progress_options: WorkDoneProgressOptions::default(),
            }),
            experimental: Some(serde_json::json!({
                "lidNavigator": { "version": PROTOCOL_VERSION }
            })),
            ..ServerCapabilities::default()
        };

        Ok(InitializeResult {
            server_info: Some(ServerInfo {
                name: env!("CARGO_PKG_NAME").to_owned(),
                version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            }),
            capabilities,
        })
    }

    async fn initialized(&self, _: InitializedParams) {
        // Watch the files before they are read, or a change made while the
        // project loads would go unnoticed.
        let discovering = Discovering::start(&self.discovering);
        self.watch_files();

        // Load the repo now, so the problem list fills before any file is
        // opened. A request may already have loaded it.
        if let Some(root) = self.workspace_root.get().cloned()
            && self.repo.read().await.is_none()
        {
            self.discover_and_store(root).await;
        }
        drop(discovering);

        tracing::info!("client connected, server is ready");
        self.client
            .log_message(
                MessageType::INFO,
                format!("lid-lsp {} ready", env!("CARGO_PKG_VERSION")),
            )
            .await;
    }

    // ── Text document lifecycle ─────────────────────────────────────────────

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let td = params.text_document;
        let uri = td.uri.clone();
        let version = td.version;
        let text = td.text;
        tracing::debug!(uri = %uri, version, "did_open");
        self.update_document(&uri, Some((text, version))).await;
        self.publish_diagnostics_for(uri).await;
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        let uri = params.text_document.uri.clone();
        let version = params.text_document.version;
        let Some(change) = params.content_changes.into_iter().next() else {
            tracing::warn!(uri = %uri, "did_change with no content");
            return;
        };
        let text = change.text;
        tracing::debug!(uri = %uri, version, "did_change");
        self.update_document(&uri, Some((text, version))).await;
        // Publish diagnostics against the *current* repo without reloading —
        // the user may be mid-keystroke and the on-disk state is stale.
        self.publish_diagnostics_for(uri).await;
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        let uri = params.text_document.uri.clone();
        tracing::debug!(uri = %uri, "did_close");
        self.update_document(&uri, None).await;
        // Back to the saved file's workspace findings, the buffer-owned
        // checks included, under the URI of the closed file.
        let _publishing = self.publish_lock.lock().await;
        let repo = self.repo.read().await.clone();
        let root = self.repo_root.get().map(PathBuf::as_path);
        let (path, still_open) = {
            let stored = self.workspace_diags.read().await;
            let path = finding_path(repo.as_deref(), root, &stored, &uri);
            let still_open = (path.as_ref())
                .is_some_and(|p| !self.open_at(repo.as_deref(), &stored, p).is_empty());
            (path, still_open)
        };
        // None while another document has the file open: it shows them.
        let target = (path.as_ref())
            .filter(|_| !still_open)
            .and_then(|p| self.client_uri(p));
        // Even when it shows nothing: a client may wait for it.
        if target.as_ref() != Some(&uri) {
            self.publish(uri.clone(), Vec::new(), None).await;
        }
        let live = match &repo {
            Some(r) => self.refresh_live(r, target.as_ref()).await,
            None => WorkspaceMap::new(),
        };
        let (Some(path), Some(target)) = (path, target) else {
            return;
        };
        let workspace = with_live(&self.workspace_entries(&path).await, live.get(&path));
        let diagnostics = wsd::merge(&workspace, None);
        if target == uri || !diagnostics.is_empty() {
            self.publish(target, diagnostics, None).await;
        } else {
            self.clear(&target).await;
        }
    }

    /// On save: reload the repo from disk (debounced) so changes to spec
    /// files, the index or source `@spec` annotations are picked up.
    async fn did_save(&self, params: DidSaveTextDocumentParams) {
        let uri = params.text_document.uri;
        tracing::debug!(uri = %uri, "did_save");
        self.schedule_reload();
    }

    /// External file change (AI agent, git, script). Reload the repo
    /// (debounced) and republish diagnostics, so they stay accurate without
    /// the user touching anything.
    async fn did_change_watched_files(&self, params: DidChangeWatchedFilesParams) {
        let paths: Vec<_> = params
            .changes
            .iter()
            .filter_map(|e| e.uri.to_file_path().ok())
            .collect();
        tracing::debug!(?paths, "did_change_watched_files");
        let uris: Vec<Url> = params.changes.into_iter().map(|e| e.uri).collect();
        if *self.discovering.borrow() == 0 {
            self.files_changed(uris).await;
        } else {
            // tower-lsp runs only four handlers at once: events that wait
            // for the first load must not take them all.
            let state = Arc::clone(self);
            tokio::spawn(async move { state.files_changed(uris).await });
        }
    }

    async fn execute_command(
        &self,
        params: ExecuteCommandParams,
    ) -> Result<Option<serde_json::Value>> {
        let argument = params
            .arguments
            .into_iter()
            .next()
            .ok_or_else(|| Error::invalid_params("expected one object argument".to_owned()))?;
        let state = Arc::clone(&self.state);
        tokio::spawn(state.run_navigator_command(params.command, argument))
            .await
            .map_err(|e| internal(format!("command task failed: {e}")))?
            .map(Some)
    }

    // ── Feature handlers ────────────────────────────────────────────────────

    async fn hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        let uri = params.text_document_position_params.text_document.uri;
        let position = params.text_document_position_params.position;
        let Some(doc) = self.store.get(uri.as_str()) else {
            return Ok(None);
        };
        let Some(repo) = self.get_repo(&uri).await else {
            return Ok(None);
        };
        if is_index_buffer(&uri)
            && let Some(h) = handlers::segment::hover_in_index(&repo, &doc.text, position)
        {
            return Ok(Some(h));
        }
        self.blocking(move |state| {
            let files = state.project_files(&repo, Some(&uri));
            handlers::hover::hover_at_position(
                &repo,
                &files,
                Path::new(uri.path()),
                &doc.text,
                position,
            )
        })
        .await
    }

    async fn completion(&self, params: CompletionParams) -> Result<Option<CompletionResponse>> {
        let uri = params.text_document_position.text_document.uri;
        let position = params.text_document_position.position;
        let Some(doc) = self.store.get(uri.as_str()) else {
            return Ok(None);
        };
        let Some(repo) = self.get_repo(&uri).await else {
            return Ok(None);
        };
        Ok(handlers::completion::completions_at_position(
            &repo,
            uri.as_str(),
            &doc.text,
            position,
            self.snippet_support.load(Ordering::Relaxed),
        ))
    }

    async fn code_action(&self, params: CodeActionParams) -> Result<Option<CodeActionResponse>> {
        let uri = params.text_document.uri;
        let Some(doc) = self.store.get(uri.as_str()) else {
            return Ok(None);
        };
        let Some(repo) = self.get_repo(&uri).await else {
            return Ok(None);
        };
        let diagnostics = params.context.diagnostics;
        // Clients ask on every cursor move; every action answers a diagnostic.
        if diagnostics.is_empty() {
            return Ok(Some(Vec::new()));
        }
        let actions = self
            .blocking(move |state| {
                let files = state.project_files(&repo, Some(&uri));
                handlers::code_action::code_actions(&repo, &files, &uri, &doc.text, &diagnostics)
            })
            .await?;
        Ok(Some(actions))
    }

    /// Only a Markdown file not named `*-specs.md` needs the repo, to tell
    /// whether it is a spec file: other highlighting keeps working while
    /// `index.yaml` fails to parse.
    async fn semantic_tokens_full(
        &self,
        params: SemanticTokensParams,
    ) -> Result<Option<SemanticTokensResult>> {
        let uri = params.text_document.uri;
        let Some(doc) = self.store.get(uri.as_str()) else {
            return Ok(None);
        };
        let spec_buffer = self.is_spec_buffer(&uri).await;
        let tokens = handlers::semantic_tokens::full(Path::new(uri.path()), &doc.text, spec_buffer);
        Ok(Some(SemanticTokensResult::Tokens(tokens)))
    }

    async fn semantic_tokens_range(
        &self,
        params: SemanticTokensRangeParams,
    ) -> Result<Option<SemanticTokensRangeResult>> {
        let uri = params.text_document.uri;
        let Some(doc) = self.store.get(uri.as_str()) else {
            return Ok(None);
        };
        let tokens = handlers::semantic_tokens::range(
            Path::new(uri.path()),
            &doc.text,
            self.is_spec_buffer(&uri).await,
            params.range,
        );
        Ok(Some(SemanticTokensRangeResult::Tokens(tokens)))
    }

    async fn document_link(&self, params: DocumentLinkParams) -> Result<Option<Vec<DocumentLink>>> {
        let uri = params.text_document.uri;
        let index = is_index_buffer(&uri);
        if !index && !is_arrow_doc_buffer(&uri) {
            return Ok(None);
        }
        let Some(doc) = self.store.get(uri.as_str()) else {
            return Ok(None);
        };
        let Some(repo) = self.get_repo(&uri).await else {
            return Ok(None);
        };
        self.blocking(move |state| {
            let files = state.project_files(&repo, Some(&uri));
            Some(if index {
                handlers::document_link::links_for_index(&repo, &files, &doc.text)
            } else {
                handlers::document_link::links_for_arrow_doc(&repo, &files, &doc.text)
            })
        })
        .await
    }

    /// `None` rather than an empty outline for other buffers, so editors do
    /// not show an empty group next to their own Markdown outline.
    async fn document_symbol(
        &self,
        params: DocumentSymbolParams,
    ) -> Result<Option<DocumentSymbolResponse>> {
        let uri = params.text_document.uri;
        let Some(doc) = self.store.get(uri.as_str()) else {
            return Ok(None);
        };
        let symbols = if self.is_spec_buffer(&uri).await {
            handlers::document_symbol::symbols_for_spec_buffer(&doc.text)
        } else if is_index_buffer(&uri) {
            handlers::document_symbol::symbols_for_index(&doc.text)
        } else {
            return Ok(None);
        };
        Ok(Some(DocumentSymbolResponse::Nested(symbols)))
    }

    async fn code_lens(&self, params: CodeLensParams) -> Result<Option<Vec<CodeLens>>> {
        let uri = params.text_document.uri;
        if !self.is_spec_buffer(&uri).await {
            return Ok(None);
        }
        let Some(doc) = self.store.get(uri.as_str()) else {
            return Ok(None);
        };
        let Some(repo) = self.get_repo(&uri).await else {
            return Ok(None);
        };
        self.blocking(move |state| {
            let files = state.project_files(&repo, Some(&uri));
            Some(handlers::code_lens::code_lenses(
                &repo, &files, &uri, &doc.text,
            ))
        })
        .await
    }

    async fn goto_definition(
        &self,
        params: GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>> {
        let uri = params.text_document_position_params.text_document.uri;
        let position = params.text_document_position_params.position;
        let Some(doc) = self.store.get(uri.as_str()) else {
            return Ok(None);
        };
        if is_index_buffer(&uri)
            && let Some(loc) = handlers::segment::definition_in_index(&uri, &doc.text, position)
        {
            return Ok(Some(GotoDefinitionResponse::Scalar(loc)));
        }
        let Some(repo) = self.get_repo(&uri).await else {
            return Ok(None);
        };
        self.blocking(move |state| {
            let files = state.project_files(&repo, Some(&uri));
            handlers::definition::definition_at_position(
                &repo,
                &files,
                Path::new(uri.path()),
                &doc.text,
                position,
            )
        })
        .await
    }

    async fn references(&self, params: ReferenceParams) -> Result<Option<Vec<Location>>> {
        let uri = params.text_document_position.text_document.uri;
        let position = params.text_document_position.position;
        let include_declaration = params.context.include_declaration;
        let Some(doc) = self.store.get(uri.as_str()) else {
            return Ok(None);
        };
        if is_index_buffer(&uri)
            && let Some(locs) = handlers::segment::references_in_index(
                &uri,
                &doc.text,
                position,
                include_declaration,
            )
        {
            return Ok(Some(locs));
        }
        let Some(repo) = self.get_repo(&uri).await else {
            return Ok(None);
        };
        self.blocking(move |state| {
            let files = state.project_files(&repo, Some(&uri));
            handlers::references::references_at_position(
                &repo,
                &files,
                Path::new(uri.path()),
                &doc.text,
                position,
                include_declaration,
            )
        })
        .await
    }

    async fn prepare_rename(
        &self,
        params: TextDocumentPositionParams,
    ) -> Result<Option<PrepareRenameResponse>> {
        let uri = params.text_document.uri;
        let position = params.position;
        let doc = self.open_document(&uri, "prepareRename")?;
        Ok(handlers::rename::prepare_rename_at_position(
            Path::new(uri.path()),
            &doc.text,
            position,
        ))
    }

    async fn rename(&self, params: RenameParams) -> Result<Option<WorkspaceEdit>> {
        let uri = params.text_document_position.text_document.uri;
        let position = params.text_document_position.position;
        let new_name = params.new_name;
        let doc = self.open_document(&uri, "rename")?;
        let Some(repo) = self.get_repo(&uri).await else {
            let message = match self.last_load_error.lock().await.clone() {
                Some(error) => format!("the LID project did not load: {error}"),
                None => "no LID project is loaded".to_owned(),
            };
            tracing::warn!(uri = %uri, "rename: {message}");
            return Err(invalid_request(message));
        };
        let renamed = self
            .blocking(move |state| {
                let files = state.project_files(&repo, Some(&uri));
                handlers::rename::rename_at_position(
                    &repo,
                    &files,
                    Path::new(uri.path()),
                    &doc.text,
                    position,
                    &new_name,
                )
                .map_err(|e| e.to_string())
            })
            .await?;
        match renamed {
            Ok(edit) => {
                let files = edit
                    .changes
                    .as_ref()
                    .map_or(0, std::collections::HashMap::len);
                tracing::info!(files, "rename answered");
                Ok(Some(edit))
            }
            Err(e) => {
                tracing::warn!("rename refused: {e}");
                Err(tower_lsp::jsonrpc::Error::invalid_params(e))
            }
        }
    }

    async fn symbol(
        &self,
        params: WorkspaceSymbolParams,
    ) -> Result<Option<Vec<SymbolInformation>>> {
        let Some(repo) = self.repo.read().await.clone() else {
            return Ok(None);
        };
        self.blocking(move |state| {
            let files = state.project_files(&repo, None);
            Some(handlers::workspace_symbol::list_symbols(
                &repo,
                &files,
                &params.query,
            ))
        })
        .await
    }

    async fn shutdown(&self) -> Result<()> {
        tracing::info!("shutdown requested");
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn url(path: &str) -> Url {
        Url::parse(&format!("file://{path}")).unwrap()
    }

    #[test]
    fn settings_key_line_finds_the_key_under_a_commented_or_quoted_settings() {
        assert_eq!(
            settings_key_line("a: 1\nsettings:\n  baseline: x.json\n", "baseline"),
            Some(3)
        );
        assert_eq!(
            settings_key_line(
                "a: 1\nsettings:  # project\n  baseline: x.json\n",
                "baseline"
            ),
            Some(3),
            "trailing comment"
        );
        assert_eq!(
            settings_key_line("a: 1\n\"settings\":\n  \"baseline\": x.json\n", "baseline"),
            Some(3),
            "quoted"
        );
        assert_eq!(
            settings_key_line("a: 1\n'settings':\n  'baseline': x.json\n", "baseline"),
            Some(3),
            "single-quoted"
        );
        assert_eq!(
            settings_key_line("a: 1\nsettings: {baseline: x.json}\n", "baseline"),
            Some(2),
            "flow style falls back to the settings line"
        );
        assert_eq!(
            settings_key_line("a: 1\nother:\n  baseline: x.json\n", "baseline"),
            None,
            "baseline under another block"
        );
        let text = "a: 1\nsettings:\n  baseline: x.json\n  results: [r/*.xml]\n  base: main\n";
        assert_eq!(settings_key_line(text, "results"), Some(4));
        assert_eq!(settings_key_line(text, "base"), Some(5));
        assert_eq!(
            settings_key_line("a: 1\nsettings: {results: [r/*.xml]}\n", "results"),
            Some(2),
            "flow style falls back to the settings line"
        );
    }

    #[test]
    fn every_file_lid_core_reads_a_citation_from_is_watched() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let files = [
            ("docs/arrows/index.yaml", "schema_version: 2\narrows: {}\n"),
            (
                "docs/arrows/auth.md",
                "# Arrow: auth\n\n## References\n\n### Tests\n- `scenarios/`\n\n### Code\n- `tools/gen`\n",
            ),
            ("docs/arrows/stamps.yaml", "# @spec NOPE-001\n"),
            ("scenarios/a.yaml", "# @spec NOPE-002\n"),
            ("tools/gen", "# @spec NOPE-003\n"),
            ("tests/data.txt", "@spec NOPE-004\n"),
            ("tests/features/login.feature", "# @spec NOPE-005\n"),
            ("test/fixture.cfg", "# @spec NOPE-006\n"),
            ("evals/c/case.yaml", "# @spec NOPE-007\n"),
            ("src/a.kt", "// @spec NOPE-008\n"),
            ("src/login.spec.snap", "@spec NOPE-009\n"),
            ("x.json", "{\"spec_ids\": [\"NOPE-010\"]}\n"),
        ];
        for (path, text) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let repo = LidRepo::discover(root).unwrap();
        let mut globs = globset::GlobSetBuilder::new();
        for glob in watcher_globs()
            .into_iter()
            .chain(evidence_globs(&repo, None).iter().map(WatchGlob::plain))
        {
            globs.add(globset::Glob::new(&glob).unwrap());
        }
        let globs = globs.build().unwrap();
        let cited: std::collections::BTreeSet<&Path> = repo
            .citations
            .iter()
            .map(|c| c.file.strip_prefix(&repo.root).unwrap_or(&c.file))
            .collect();
        // Every fixture but the index and the arrow doc cites a spec.
        assert_eq!(cited.len(), files.len() - 2, "{cited:?}");
        let unwatched: Vec<_> = cited.iter().filter(|p| !globs.is_match(p)).collect();
        assert!(
            unwatched.is_empty(),
            "unwatched citation files: {unwatched:?}"
        );
    }

    #[test]
    fn a_declared_path_with_glob_metacharacters_is_watched_literally() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let doc = "# Arrow: app\n\n## References\n\n### Tests\n- `app/[slug]/`\n- `w*ld?/`\n\n### Code\n- `{a,b}/x]y`\n";
        for (path, text) in [
            ("docs/arrows/index.yaml", "schema_version: 2\narrows: {}\n"),
            ("docs/arrows/app.md", doc),
        ] {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let repo = LidRepo::discover(root).unwrap();
        let mut globs = globset::GlobSetBuilder::new();
        for glob in evidence_globs(&repo, None) {
            globs.add(globset::Glob::new(&glob.plain()).unwrap());
        }
        let globs = globs.build().unwrap();
        for literal in [
            "app/[slug]/page.feature",
            "w*ld?/case.txt",
            "{a,b}/x]y",
            "{a,b}/x]y/gen.txt",
        ] {
            assert!(globs.is_match(literal), "{literal} is not watched");
        }
        for other in ["app/s/page.feature", "world/case.txt", "a/x]y"] {
            assert!(!globs.is_match(other), "{other} matched a declared path");
        }
    }

    /// What [`load`] makes of the project at `root`.
    #[allow(clippy::panic)]
    fn loaded(root: &Path) -> (Box<LidRepo>, WorkspaceMap) {
        let cache = StdMutex::new(BaseCache::default());
        let Load::Loaded(repo, map, _) = load(root, &cache) else {
            panic!("the project did not load");
        };
        (repo, map)
    }

    /// The `schema` diagnostics `load` publishes on `index.yaml` of the
    /// project at `root`, as (0-based line, severity, message), in line
    /// order.
    fn index_schema_diagnostics(
        root: &Path,
    ) -> Vec<(
        u32,
        Option<tower_lsp::lsp_types::DiagnosticSeverity>,
        String,
    )> {
        let (repo, map) = loaded(root);
        let mut diags: Vec<_> = map
            .get(&repo.root.join("docs/arrows/index.yaml"))
            .into_iter()
            .flatten()
            .filter(|d| d.check == Some(CheckId::Schema))
            .map(|d| {
                let d = &d.diagnostic;
                (d.range.start.line, d.severity, d.message.clone())
            })
            .collect();
        diags.sort();
        diags
    }

    fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in files {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        dir
    }

    #[test]
    fn load_reports_unapplied_results_and_base_on_their_lines() {
        let dir = project(&[(
            "docs/arrows/index.yaml",
            "schema_version: 2\narrows: {}\nsettings:\n  results: [missing/*.xml]\n  base: no-such-branch\n",
        )]);
        let diags = index_schema_diagnostics(dir.path());
        let error = Some(tower_lsp::lsp_types::DiagnosticSeverity::ERROR);
        assert_eq!(diags.len(), 2, "{diags:?}");
        let (line, severity, message) = &diags[0];
        assert_eq!((*line, *severity), (3, error), "{diags:?}");
        assert!(
            message.starts_with(
                "settings.results: no file matches the results pattern `missing/*.xml`; not applied, so its proven-coverage findings are not shown"
            ),
            "{message}"
        );
        let (line, severity, message) = &diags[1];
        assert_eq!((*line, *severity), (4, error), "{diags:?}");
        assert!(
            message.starts_with("settings.base no-such-branch: "),
            "{message}"
        );
        assert!(
            message.contains("not applied, so its lost-links findings are not shown"),
            "{message}"
        );
    }

    #[test]
    fn unapplied_results_in_a_flow_mapping_are_reported_on_the_settings_line() {
        let dir = project(&[(
            "docs/arrows/index.yaml",
            "schema_version: 2\narrows: {}\nsettings: {results: [missing/*.xml]}\n",
        )]);
        let diags = index_schema_diagnostics(dir.path());
        assert_eq!(diags.len(), 1, "{diags:?}");
        assert_eq!(diags[0].0, 2, "{diags:?}");
        assert!(diags[0].2.starts_with("settings.results: "), "{diags:?}");
    }

    #[cfg(unix)]
    #[test]
    fn results_that_lead_outside_the_project_are_reported_on_their_line() {
        let outside = tempfile::tempdir().unwrap();
        let report = outside.path().join("report.xml");
        std::fs::write(&report, "<testsuite><testcase name=\"a\"/></testsuite>\n").unwrap();
        let dir = project(&[(
            "docs/arrows/index.yaml",
            "schema_version: 2\narrows: {}\nsettings:\n  fail_on: error\n  results: [r/*.xml]\n",
        )]);
        std::fs::create_dir_all(dir.path().join("r")).unwrap();
        std::os::unix::fs::symlink(&report, dir.path().join("r/a.xml")).unwrap();
        let diags = index_schema_diagnostics(dir.path());
        assert_eq!(diags.len(), 1, "{diags:?}");
        assert_eq!(diags[0].0, 4, "{diags:?}");
        assert!(
            diags[0]
                .2
                .starts_with("settings.results: r/a.xml leads outside the project"),
            "{diags:?}"
        );
    }

    #[test]
    fn a_baseline_cannot_hide_unapplied_results() {
        // The baseline records every finding, the unapplied results among
        // them.
        let index = "schema_version: 2\narrows: {}\nsettings:\n  results: [missing/*.xml]\n  baseline: lid-baseline.json\n";
        let dir = project(&[
            ("docs/arrows/index.yaml", index),
            ("tests/orphan.rs", "// @spec NOPE-001\n"),
        ]);
        let repo = LidRepo::discover(dir.path()).unwrap();
        let mut findings = lid_core::settings::run_checks(&repo, None);
        assert!(!findings.is_empty(), "the baseline would record nothing");
        let message = "settings.results: no file matches the results pattern `missing/*.xml`; not applied, so its proven-coverage findings are not shown; `lidc check` fails on this";
        findings.push(Finding {
            check: CheckId::Schema,
            severity: lid_core::checks::Severity::Error,
            category: lid_core::checks::Category::Schema,
            message: message.to_owned(),
            location: Some(lid_core::checks::Location {
                path: repo.root.join("docs/arrows/index.yaml"),
                line: Some(4),
            }),
            spec: None,
            remediation: None,
            related: Vec::new(),
        });
        let baseline = lid_core::baseline::Baseline::from_findings(&findings, &repo.root);
        std::fs::write(
            dir.path().join("lid-baseline.json"),
            baseline.to_json().unwrap(),
        )
        .unwrap();
        let (_, map) = loaded(dir.path());
        let shown: Vec<_> = map.values().flatten().collect();
        assert_eq!(shown.len(), 1, "{shown:?}");
        assert_eq!(shown[0].check, Some(CheckId::Schema), "{shown:?}");
        assert_eq!(shown[0].diagnostic.range.start.line, 3, "{shown:?}");
        // The baseline records this very finding, so it does match.
        assert!(
            shown[0].diagnostic.message.starts_with(message),
            "{shown:?}"
        );
    }

    const NO_RESULTS: &str = "proven-coverage reports nothing without settings.results\nFix: set settings.results to the JUnit XML files the tests write, or stop naming proven-coverage";
    const NO_BASE: &str = "lost-links reports nothing without settings.base\nFix: set settings.base to a git revision such as main, or stop naming lost-links";

    #[test]
    fn an_evidence_check_without_its_input_warns_on_the_checks_line() {
        let dir = project(&[(
            "docs/arrows/index.yaml",
            "schema_version: 2\narrows: {}\nsettings:\n  checks: [coverage, proven-coverage]\n",
        )]);
        let warning = Some(tower_lsp::lsp_types::DiagnosticSeverity::WARNING);
        assert_eq!(
            index_schema_diagnostics(dir.path()),
            [(3, warning, NO_RESULTS.to_owned())]
        );
    }

    #[test]
    fn an_evidence_check_enabled_beside_a_checks_list_warns_on_the_enable_line() {
        let dir = project(&[(
            "docs/arrows/index.yaml",
            "schema_version: 2\narrows: {}\nsettings:\n  checks: [coverage]\n  enable: [lost-links]\n",
        )]);
        let warning = Some(tower_lsp::lsp_types::DiagnosticSeverity::WARNING);
        assert_eq!(
            index_schema_diagnostics(dir.path()),
            [(4, warning, NO_BASE.to_owned())]
        );
    }

    #[test]
    fn an_enabled_evidence_check_without_its_input_warns_on_the_enable_line() {
        let dir = project(&[(
            "docs/arrows/index.yaml",
            "schema_version: 2\narrows: {}\nsettings:\n  fail_on: error\n  enable: [lost-links]\n",
        )]);
        let warning = Some(tower_lsp::lsp_types::DiagnosticSeverity::WARNING);
        assert_eq!(
            index_schema_diagnostics(dir.path()),
            [(4, warning, NO_BASE.to_owned())]
        );
    }

    #[test]
    fn an_evidence_check_in_a_flow_mapping_warns_on_the_settings_line() {
        let dir = project(&[(
            "docs/arrows/index.yaml",
            "schema_version: 2\narrows: {}\nsettings: {enable: [lost-links]}\n",
        )]);
        let warning = Some(tower_lsp::lsp_types::DiagnosticSeverity::WARNING);
        assert_eq!(
            index_schema_diagnostics(dir.path()),
            [(2, warning, NO_BASE.to_owned())]
        );
    }

    #[test]
    fn an_evidence_check_with_an_unreadable_input_gets_only_the_error() {
        let dir = project(&[(
            "docs/arrows/index.yaml",
            "schema_version: 2\narrows: {}\nsettings:\n  checks: [proven-coverage, lost-links]\n  results: [missing/*.xml]\n  base: no-such-branch\n",
        )]);
        let diags = index_schema_diagnostics(dir.path());
        let error = Some(tower_lsp::lsp_types::DiagnosticSeverity::ERROR);
        let shown: Vec<_> = diags.iter().map(|d| (d.0, d.1)).collect();
        assert_eq!(shown, [(4, error), (5, error)], "{diags:?}");
    }

    #[test]
    fn a_baseline_cannot_hide_a_missing_evidence_input() {
        let index = "schema_version: 2\narrows: {}\nsettings:\n  checks: [reverse-orphan, proven-coverage]\n  baseline: lid-baseline.json\n";
        let dir = project(&[
            ("docs/arrows/index.yaml", index),
            ("tests/orphan.rs", "// @spec NOPE-001\n"),
        ]);
        let repo = LidRepo::discover(dir.path()).unwrap();
        let mut findings = lid_core::settings::run_checks(&repo, None);
        assert!(!findings.is_empty(), "the baseline would record nothing");
        findings.push(Finding {
            check: CheckId::Schema,
            severity: lid_core::checks::Severity::Warning,
            category: lid_core::checks::Category::Schema,
            message: "proven-coverage reports nothing without settings.results".to_owned(),
            location: Some(lid_core::checks::Location {
                path: repo.root.join("docs/arrows/index.yaml"),
                line: Some(4),
            }),
            spec: None,
            remediation: None,
            related: Vec::new(),
        });
        let baseline = lid_core::baseline::Baseline::from_findings(&findings, &repo.root);
        std::fs::write(
            dir.path().join("lid-baseline.json"),
            baseline.to_json().unwrap(),
        )
        .unwrap();
        let (_, map) = loaded(dir.path());
        let shown: Vec<_> = map.values().flatten().collect();
        assert_eq!(shown.len(), 1, "{shown:?}");
        assert_eq!(shown[0].diagnostic.range.start.line, 3, "{shown:?}");
        assert_eq!(shown[0].diagnostic.message, NO_RESULTS, "{shown:?}");
    }

    #[test]
    fn settings_results_with_glob_metacharacters_are_watched_literally() {
        // `lid-core` reads a path with none of `*?[{` as one file, and in a
        // pattern the components before the first with one literally.
        let (_dir, repo) = repo_with_settings(
            "settings:\n  results: ['p}q/*.xml', './x}y.xml', 'r/./[ab].xml']\n",
        );
        let mut globs = globset::GlobSetBuilder::new();
        for glob in evidence_globs(&repo, None) {
            globs.add(globset::Glob::new(&glob.plain()).unwrap());
        }
        let globs = globs.build().unwrap();
        for watched in ["p}q/t.xml", "x}y.xml", "r/a.xml", "r/b.xml"] {
            assert!(globs.is_match(watched), "{watched} is not watched");
        }
        for other in ["pq/t.xml", "p}q/t.json", "r/c.xml"] {
            assert!(!globs.is_match(other), "{other} is watched");
        }
    }

    /// All the watchers of a project together, matched as a client would.
    fn all_watched(repo: &LidRepo) -> globset::GlobSet {
        let evidence = evidence_globs(repo, None)
            .iter()
            .map(WatchGlob::plain)
            .collect::<Vec<_>>();
        let mut globs = globset::GlobSetBuilder::new();
        for glob in watcher_globs().iter().chain(&evidence) {
            globs.add(globset::Glob::new(glob).unwrap());
        }
        globs.build().unwrap()
    }

    // @spec XS-031
    #[test]
    fn a_baseline_is_watched_whatever_its_name() {
        for (setting, file, other) in [
            ("lid.baseline", "lid.baseline", "lid.baselines"),
            // The folder does not exist.
            ("./ci/./lid.baseline", "ci/lid.baseline", "ci/other"),
            (".lid-baseline", ".lid-baseline", "lid-baseline"),
            // The citation scan skips a hidden folder.
            (".lid/base.json", ".lid/base.json", ".lid/base.jsonl"),
            ("b[1]/{a}*?.txt", "b[1]/{a}*?.txt", "b1/a.txt"),
        ] {
            let (_dir, repo) = repo_with_settings(&format!("settings:\n  baseline: '{setting}'\n"));
            let globs = all_watched(&repo);
            for folder in ["", "sub/project/"] {
                let watched = format!("{folder}{file}");
                assert!(globs.is_match(&watched), "{watched} is not watched");
                let other = format!("{folder}{other}");
                assert!(!globs.is_match(&other), "{setting}: {other} is watched");
            }
            // A change to it reloads the project.
            #[cfg(unix)]
            {
                let uri = Url::from_file_path(repo.root.join(file)).unwrap();
                assert!(!is_unread(&repo, &uri), "{setting}");
            }
        }
    }

    /// `watch_evidence` registers the globs again when they differ.
    #[test]
    fn another_baseline_in_the_settings_changes_the_watchers() {
        let (_a, one) = repo_with_settings("settings:\n  baseline: one.baseline\n");
        let (_b, two) = repo_with_settings("settings:\n  baseline: two.baseline\n");
        assert_ne!(evidence_globs(&one, None), evidence_globs(&two, None));
    }

    /// Makes a path such as `/repo` absolute on Windows.
    const DRIVE: &str = if cfg!(windows) { "C:" } else { "" };

    #[test]
    fn base_refs_under_a_directory_with_glob_metacharacters_are_watched_literally() {
        let (_dir, repo) = repo_with_settings("settings:\n  base: main\n");
        let git = GitDirs {
            git_dir: PathBuf::from(format!("{DRIVE}/w[1]/{{a}}/.git")),
            common_dir: PathBuf::from(format!("{DRIVE}/w[1]/{{a}}/.git")),
        };
        let plain: Vec<_> = evidence_globs(&repo, Some(&git))
            .iter()
            .map(|g| watcher(g, false).glob_pattern)
            .collect();
        let string = |s: &str| GlobPattern::String(format!("{DRIVE}{s}"));
        assert_eq!(
            plain,
            [
                string("/w[[]1]/[{]a[}]/.git/HEAD"),
                string("/w[[]1]/[{]a[}]/.git/refs/**"),
                string("/w[[]1]/[{]a[}]/.git/packed-refs"),
            ]
        );
        // A relative pattern's base is a URI, not a glob: left as it is.
        let relative: Vec<_> = evidence_globs(&repo, Some(&git))
            .iter()
            .map(|g| watcher(g, true).glob_pattern)
            .collect();
        let pattern = |base: &str, pattern: &str| {
            GlobPattern::Relative(RelativePattern {
                base_uri: OneOf::Right(Url::from_directory_path(format!("{DRIVE}{base}")).unwrap()),
                pattern: pattern.to_owned(),
            })
        };
        assert_eq!(
            relative,
            [
                pattern("/w[1]/{a}/.git", "HEAD"),
                pattern("/w[1]/{a}/.git/refs", "**"),
                pattern("/w[1]/{a}/.git", "packed-refs"),
            ]
        );
    }

    /// A server driven in process: what it sends the client arrives on the
    /// receiver. `panicking` stands in for a defect in `load`.
    mod in_process {
        use futures::StreamExt;
        use serde_json::{Value, json};
        use tokio::sync::mpsc;
        use tower::Service;
        use tower_lsp::LspService;
        use tower_lsp::jsonrpc::Request;

        use super::*;

        #[allow(clippy::panic)]
        fn panicking(_: &Path, _: &StdMutex<BaseCache>) -> Load {
            panic!("a defect in loading");
        }

        struct Harness {
            service: LspService<LidServer>,
            sent: mpsc::UnboundedReceiver<Value>,
        }

        impl Harness {
            /// Initialize a server on `root` that asks for `lid/checkSummary`.
            async fn start(root: &Path, loader: Loader) -> Self {
                let (service, socket) =
                    LspService::new(|client| LidServer::with_loader(client, loader));
                let (tx, sent) = mpsc::unbounded_channel();
                tokio::spawn(socket.for_each(move |msg| {
                    let _ = tx.send(serde_json::to_value(msg).unwrap());
                    async {}
                }));
                let mut h = Self { service, sent };
                h.call(
                    Request::build("initialize")
                        .id(1)
                        .params(json!({
                            "capabilities": {},
                            "rootUri": Url::from_file_path(root).unwrap(),
                            "initializationOptions": {"checkSummary": true},
                        }))
                        .finish(),
                )
                .await;
                h.call(Request::build("initialized").params(json!({})).finish())
                    .await;
                h
            }

            async fn call(&mut self, req: Request) -> Option<Value> {
                futures::future::poll_fn(|cx| self.service.poll_ready(cx))
                    .await
                    .unwrap();
                let response = self.service.call(req).await.unwrap();
                response.map(|r| serde_json::to_value(r).unwrap())
            }

            /// The first message sent with `method`.
            async fn next(&mut self, method: &str) -> Value {
                let wait = async {
                    loop {
                        let msg = self.sent.recv().await.unwrap();
                        if msg["method"] == method {
                            return msg;
                        }
                    }
                };
                tokio::time::timeout(Duration::from_secs(10), wait)
                    .await
                    .unwrap()
            }
        }

        #[tokio::test]
        async fn a_panicking_discovery_is_a_load_error_in_the_summary() {
            let dir = tempfile::tempdir().unwrap();
            let mut h = Harness::start(dir.path(), panicking).await;
            let summary = h.next("lid/checkSummary").await;
            assert_eq!(summary["params"]["status"], "loadError", "{summary}");
            assert_eq!(summary["params"]["errors"], 1, "{summary}");
        }

        #[tokio::test]
        async fn a_command_whose_reload_panics_answers_with_a_warning_and_notifies() {
            let dir = tempfile::tempdir().unwrap();
            let arrows = dir.path().join("docs/arrows");
            std::fs::create_dir_all(&arrows).unwrap();
            std::fs::write(
                arrows.join("index.yaml"),
                "schema_version: 2\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n",
            )
            .unwrap();
            std::fs::write(arrows.join("auth.md"), "# auth\n").unwrap();
            let mut h = Harness::start(dir.path(), panicking).await;
            h.next("lid/checkSummary").await;

            let response = h
                .call(
                    Request::build("workspace/executeCommand")
                        .id(2)
                        .params(json!({
                            "command": navigator::COMMANDS[1],
                            "arguments": [{"segmentId": "auth", "status": "AUDITED"}],
                        }))
                        .finish(),
                )
                .await
                .unwrap();
            // The edit landed: success, with the failed reload as a warning.
            assert!(response["error"].is_null(), "{response}");
            assert_eq!(response["result"]["warning"], RELOAD_FAILED_WARNING);
            let index = std::fs::read_to_string(arrows.join("index.yaml")).unwrap();
            assert!(index.contains("status: AUDITED"), "{index}");
            h.next("lid/graphChanged").await;
        }

        #[tokio::test]
        async fn a_command_gives_the_warnings_of_the_edit_and_of_its_failed_reload() {
            let dir = tempfile::tempdir().unwrap();
            let write = |rel: &str, text: &str| {
                let path = dir.path().join("docs").join(rel);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, text).unwrap();
            };
            write(
                "arrows/index.yaml",
                "schema_version: 2\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n    blocks: [web]\n  web:\n    status: MAPPED\n    detail: web.md\n",
            );
            write(
                "intent/web/web-design.md",
                "## Relies on\n\n- a (`auth`; AUTH-001). Unpinned.\n",
            );
            let mut h = Harness::start(dir.path(), panicking).await;
            h.next("lid/checkSummary").await;

            let response = h
                .call(
                    Request::build("workspace/executeCommand")
                        .id(2)
                        .params(json!({
                            "command": navigator::COMMANDS[2],
                            "arguments": [{"kind": "blocks", "segmentId": "auth", "target": "web"}],
                        }))
                        .finish(),
                )
                .await
                .unwrap();
            let warning = response["result"]["warning"].as_str().unwrap();
            let edit = warning.strip_suffix(&format!("; {RELOAD_FAILED_WARNING}"));
            assert!(
                edit.is_some_and(|w| w.starts_with("`blocks` and `blockedBy` are derived")),
                "{response}"
            );
        }

        static RELOAD_PANICS: AtomicBool = AtomicBool::new(false);

        fn panicking_when_switched(start: &Path, base_cache: &StdMutex<BaseCache>) -> Load {
            assert!(
                !RELOAD_PANICS.load(Ordering::SeqCst),
                "a defect in reloading"
            );
            load(start, base_cache)
        }

        /// The first summary was a good one, so only the reload's own
        /// summary can report the load error.
        #[tokio::test]
        async fn a_reload_that_panics_after_a_good_load_sends_a_load_error_and_blocks_lid_graph() {
            let dir = tempfile::tempdir().unwrap();
            let arrows = dir.path().join("docs/arrows");
            std::fs::create_dir_all(&arrows).unwrap();
            std::fs::write(
                arrows.join("index.yaml"),
                "schema_version: 2\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n",
            )
            .unwrap();
            std::fs::write(arrows.join("auth.md"), "# auth\n").unwrap();
            let mut h = Harness::start(dir.path(), panicking_when_switched).await;
            let first = h.next("lid/checkSummary").await;
            assert_ne!(first["params"]["status"], "loadError", "{first}");

            RELOAD_PANICS.store(true, Ordering::SeqCst);
            let response = h
                .call(
                    Request::build("workspace/executeCommand")
                        .id(2)
                        .params(json!({
                            "command": navigator::COMMANDS[1],
                            "arguments": [{"segmentId": "auth", "status": "AUDITED"}],
                        }))
                        .finish(),
                )
                .await
                .unwrap();
            assert!(response["error"].is_null(), "{response}");
            assert_eq!(response["result"]["warning"], RELOAD_FAILED_WARNING);
            let summary = h.next("lid/checkSummary").await;
            assert_eq!(summary["params"]["status"], "loadError", "{summary}");

            h.next("lid/graphChanged").await;

            // The snapshot is behind the edit, so lid/graph answers the load
            // error rather than draw a graph without it.
            let graph = h.service.inner().graph(GraphParams { root: None }).await;
            let error = graph.unwrap_err();
            assert_eq!(
                Some(&*error.message),
                check_summary::internal_error().message.as_deref()
            );

            // The next good reload clears the error and brings the edit in.
            RELOAD_PANICS.store(false, Ordering::SeqCst);
            let index = Url::from_file_path(arrows.join("index.yaml")).unwrap();
            h.call(
                Request::build("textDocument/didSave")
                    .params(json!({"textDocument": {"uri": index}}))
                    .finish(),
            )
            .await;
            h.next("lid/graphChanged").await;
            let graph = h
                .service
                .inner()
                .graph(GraphParams { root: None })
                .await
                .unwrap();
            let auth = graph.nodes.iter().find(|n| n.id == "auth").unwrap();
            assert_eq!(auth.status, "AUDITED", "{graph:?}");
        }

        static PANICKING_ONCE_CALLS: std::sync::atomic::AtomicUsize =
            std::sync::atomic::AtomicUsize::new(0);

        fn panicking_once(start: &Path, base_cache: &StdMutex<BaseCache>) -> Load {
            let calls = PANICKING_ONCE_CALLS.fetch_add(1, Ordering::SeqCst);
            assert!(calls > 0, "a defect in the first load");
            load(start, base_cache)
        }

        /// A discovery panic blocks lid/graph as a failed load does: it
        /// answers the load error and does not load again, until a reload
        /// succeeds.
        #[tokio::test]
        async fn lid_graph_after_a_panicking_discovery_answers_the_load_error_until_a_reload() {
            let dir = tempfile::tempdir().unwrap();
            let arrows = dir.path().join("docs/arrows");
            std::fs::create_dir_all(&arrows).unwrap();
            std::fs::write(
                arrows.join("index.yaml"),
                "schema_version: 2\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n",
            )
            .unwrap();
            std::fs::write(arrows.join("auth.md"), "# auth\n").unwrap();
            let mut h = Harness::start(dir.path(), panicking_once).await;
            let summary = h.next("lid/checkSummary").await;
            assert_eq!(summary["params"]["status"], "loadError", "{summary}");

            for _ in 0..2 {
                let error = h
                    .service
                    .inner()
                    .graph(GraphParams { root: None })
                    .await
                    .unwrap_err();
                assert_eq!(error.code, tower_lsp::jsonrpc::ErrorCode::InternalError);
                assert_eq!(
                    Some(&*error.message),
                    check_summary::internal_error().message.as_deref()
                );
            }
            assert_eq!(
                PANICKING_ONCE_CALLS.load(Ordering::SeqCst),
                1,
                "lid/graph loaded the project again"
            );

            let index = Url::from_file_path(arrows.join("index.yaml")).unwrap();
            h.call(
                Request::build("textDocument/didSave")
                    .params(json!({"textDocument": {"uri": index}}))
                    .finish(),
            )
            .await;
            h.next("lid/graphChanged").await;
            let graph = h
                .service
                .inner()
                .graph(GraphParams { root: None })
                .await
                .unwrap();
            assert!(graph.nodes.iter().any(|n| n.id == "auth"), "{graph:?}");
        }

        /// References and rename read the citing files on a blocking
        /// thread; they still find a file that is not open.
        #[tokio::test]
        async fn references_and_rename_read_closed_citing_files() {
            let dir = tempfile::tempdir().unwrap();
            let root = std::fs::canonicalize(dir.path()).unwrap();
            let write = |rel: &str, text: &str| {
                let p = root.join(rel);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, text).unwrap();
            };
            write(
                "docs/arrows/index.yaml",
                "schema_version: 2\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n",
            );
            write("docs/arrows/auth.md", "# auth\n");
            let specs_text = "# auth\n\n- [x] **AUTH-001**: The system shall log in.\n";
            write("docs/intent/auth/auth-specs.md", specs_text);
            write("src/login.rs", "// @spec AUTH-001\nfn login() {}\n");
            let mut h = Harness::start(&root, load).await;
            let specs = Url::from_file_path(root.join("docs/intent/auth/auth-specs.md")).unwrap();
            let cited = Url::from_file_path(root.join("src/login.rs")).unwrap();
            h.call(
                Request::build("textDocument/didOpen")
                    .params(json!({"textDocument": {
                        "uri": specs, "languageId": "markdown", "version": 1, "text": specs_text,
                    }}))
                    .finish(),
            )
            .await;
            let at_id =
                json!({"textDocument": {"uri": specs}, "position": {"line": 2, "character": 10}});

            let mut params = at_id.clone();
            params["context"] = json!({"includeDeclaration": false});
            let refs = h
                .call(
                    Request::build("textDocument/references")
                        .id(2)
                        .params(params)
                        .finish(),
                )
                .await
                .unwrap();
            assert!(refs["result"].is_array(), "{refs}");
            let uris: Vec<&str> = refs["result"]
                .as_array()
                .unwrap()
                .iter()
                .map(|l| l["uri"].as_str().unwrap())
                .collect();
            assert_eq!(uris, [cited.as_str()], "{refs}");

            let mut params = at_id;
            params["newName"] = json!("AUTH-007");
            let edit = h
                .call(
                    Request::build("textDocument/rename")
                        .id(3)
                        .params(params)
                        .finish(),
                )
                .await
                .unwrap();
            let changes = &edit["result"]["changes"];
            for uri in [&cited, &specs] {
                let edits = changes[uri.as_str()].as_array().unwrap();
                assert_eq!(edits.len(), 1, "{edit}");
                assert_eq!(edits[0]["newText"], "AUTH-007", "{edit}");
            }

            let mut params = json!({"textDocument": {"uri": specs},
                "position": {"line": 2, "character": 10}});
            params["newName"] = json!("not an id");
            let bad = h
                .call(
                    Request::build("textDocument/rename")
                        .id(4)
                        .params(params)
                        .finish(),
                )
                .await
                .unwrap();
            assert_eq!(bad["error"]["code"], -32602, "{bad}");
            let message = bad["error"]["message"].as_str().unwrap();
            assert!(message.contains("not an id"), "{bad}");
        }

        /// Writes each `(path, text)` under `root`.
        fn write_all(root: &Path, files: &[(&str, &str)]) {
            for (rel, text) in files {
                let p = root.join(rel);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, text).unwrap();
            }
        }

        /// The answer to `method` at line 0, character 10 of `uri`.
        async fn ask_at(h: &mut Harness, method: &str, uri: &Url, new_name: Option<&str>) -> Value {
            let mut params =
                json!({"textDocument": {"uri": uri}, "position": {"line": 0, "character": 10}});
            if let Some(name) = new_name {
                params["newName"] = json!(name);
            }
            h.call(
                Request::build(method.to_owned())
                    .id(9)
                    .params(params)
                    .finish(),
            )
            .await
            .unwrap()
        }

        fn did_open(uri: &Url, text: &str) -> Request {
            Request::build("textDocument/didOpen")
                .params(json!({"textDocument": {
                    "uri": uri, "languageId": "rust", "version": 1, "text": text,
                }}))
                .finish()
        }

        #[tokio::test]
        async fn rename_of_a_document_that_is_not_open_is_an_error() {
            let dir = tempfile::tempdir().unwrap();
            let root = std::fs::canonicalize(dir.path()).unwrap();
            write_all(&root, &[("src/login.rs", "// @spec AUTH-001\n")]);
            let mut h = Harness::start(&root, load).await;
            let src = Url::from_file_path(root.join("src/login.rs")).unwrap();

            for (method, name) in [
                ("textDocument/rename", Some("AUTH-007")),
                ("textDocument/prepareRename", None),
            ] {
                let answer = ask_at(&mut h, method, &src, name).await;
                assert_eq!(answer["error"]["code"], -32600, "{method}: {answer}");
                let message = answer["error"]["message"].as_str().unwrap();
                assert_eq!(
                    message,
                    format!("{src} is not open in lid-lsp"),
                    "{method}: {answer}"
                );
            }
        }

        #[tokio::test]
        async fn rename_outside_a_lid_project_is_an_error() {
            let dir = tempfile::tempdir().unwrap();
            let root = std::fs::canonicalize(dir.path()).unwrap();
            write_all(&root, &[("src/login.rs", "// @spec AUTH-001\n")]);
            let mut h = Harness::start(&root, load).await;
            let src = Url::from_file_path(root.join("src/login.rs")).unwrap();
            h.call(did_open(&src, "// @spec AUTH-001\n")).await;

            let answer = ask_at(&mut h, "textDocument/rename", &src, Some("AUTH-007")).await;
            assert_eq!(answer["error"]["code"], -32600, "{answer}");
            assert_eq!(
                answer["error"]["message"], "no LID project is loaded",
                "{answer}"
            );
        }

        #[tokio::test]
        async fn rename_after_a_failed_load_reports_the_load_error() {
            let dir = tempfile::tempdir().unwrap();
            let root = std::fs::canonicalize(dir.path()).unwrap();
            write_all(
                &root,
                &[
                    (
                        "docs/arrows/index.yaml",
                        "schema_version: 2\narrows: [not, a, map\n",
                    ),
                    ("src/login.rs", "// @spec AUTH-001\n"),
                ],
            );
            let mut h = Harness::start(&root, load).await;
            let src = Url::from_file_path(root.join("src/login.rs")).unwrap();
            h.call(did_open(&src, "// @spec AUTH-001\n")).await;

            let answer = ask_at(&mut h, "textDocument/rename", &src, Some("AUTH-007")).await;
            assert_eq!(answer["error"]["code"], -32600, "{answer}");
            let message = answer["error"]["message"].as_str().unwrap();
            assert!(
                message.starts_with("the LID project did not load: "),
                "{answer}"
            );
            assert!(message.contains("index.yaml"), "{answer}");
        }

        // @spec CORE-067
        #[tokio::test]
        async fn rename_that_cannot_read_a_citing_file_is_an_error_that_names_it() {
            const SOURCE: &str = "// @spec AUTH-001\n";
            let dir = tempfile::tempdir().unwrap();
            let root = std::fs::canonicalize(dir.path()).unwrap();
            write_all(
                &root,
                &[
                    (
                        "docs/arrows/index.yaml",
                        "schema_version: 2\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n",
                    ),
                    ("docs/arrows/auth.md", "# auth\n"),
                    (
                        "docs/intent/auth/auth-specs.md",
                        "- [x] **AUTH-001**: log in.\n",
                    ),
                    ("src/login.rs", SOURCE),
                    ("src/other.rs", SOURCE),
                ],
            );
            let mut h = Harness::start(&root, load).await;
            let src = Url::from_file_path(root.join("src/login.rs")).unwrap();
            h.call(did_open(&src, SOURCE)).await;
            std::fs::write(root.join("src/other.rs"), b"// @spec AUTH-001 \xff\n").unwrap();

            let answer = ask_at(&mut h, "textDocument/rename", &src, Some("AUTH-007")).await;
            assert_eq!(answer["error"]["code"], -32602, "{answer}");
            assert_eq!(
                answer["error"]["message"],
                "nothing was renamed: `src/other.rs` cannot be read: stream did not contain valid UTF-8",
            );
        }

        #[tokio::test]
        async fn prepare_rename_off_a_spec_id_still_answers_null() {
            let dir = tempfile::tempdir().unwrap();
            let root = std::fs::canonicalize(dir.path()).unwrap();
            write_all(
                &root,
                &[("src/login.rs", "fn login() { let a_name = 1; }\n")],
            );
            let mut h = Harness::start(&root, load).await;
            let src = Url::from_file_path(root.join("src/login.rs")).unwrap();
            h.call(did_open(&src, "fn login() { let a_name = 1; }\n"))
                .await;

            let answer = ask_at(&mut h, "textDocument/prepareRename", &src, None).await;
            assert!(answer["error"].is_null(), "{answer}");
            assert!(answer["result"].is_null(), "{answer}");
        }

        /// prepareRename needs only the open document, not a loaded project.
        #[tokio::test]
        async fn prepare_rename_on_a_spec_id_answers_its_range_without_a_project() {
            let dir = tempfile::tempdir().unwrap();
            let root = std::fs::canonicalize(dir.path()).unwrap();
            write_all(&root, &[("src/login.rs", "// @spec AUTH-001\n")]);
            let mut h = Harness::start(&root, load).await;
            let src = Url::from_file_path(root.join("src/login.rs")).unwrap();
            h.call(did_open(&src, "// @spec AUTH-001\n")).await;

            let answer = ask_at(&mut h, "textDocument/prepareRename", &src, None).await;
            assert_eq!(
                answer["result"],
                json!({"start": {"line": 0, "character": 9}, "end": {"line": 0, "character": 17}}),
                "{answer}"
            );
        }

        /// A project whose `src/login.rs` cites AUTH-001 from
        /// `docs/intent/auth/auth-specs.md`, loaded by a started server.
        #[cfg(unix)]
        async fn auth_project() -> (tempfile::TempDir, PathBuf, Harness) {
            let dir = tempfile::tempdir().unwrap();
            let root = std::fs::canonicalize(dir.path()).unwrap();
            for (rel, text) in [
                (
                    "docs/arrows/index.yaml",
                    "schema_version: 2\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n",
                ),
                ("docs/arrows/auth.md", "# auth\n"),
                ("docs/intent/auth/auth-specs.md", AUTH_SPECS),
                ("src/login.rs", LOGIN),
            ] {
                let p = root.join(rel);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, text).unwrap();
            }
            let mut h = Harness::start(&root, load).await;
            h.next("lid/checkSummary").await;
            (dir, root, h)
        }

        #[cfg(unix)]
        const AUTH_SPECS: &str = "# auth\n\n- [x] **AUTH-001**: The system shall log in.\n";
        #[cfg(unix)]
        const LOGIN: &str = "// @spec AUTH-001\nfn login() {}\n";

        /// Answer `req` while the closed file at `fifo`, which the handler
        /// reads, is a FIFO that only yields `text` once a writer opens it.
        /// On this current-thread runtime the writer is a timer task, so it
        /// runs only if the handler's read leaves the runtime free; a read
        /// on the runtime thread blocks until a watchdog thread opens the
        /// FIFO instead, and the test fails.
        #[cfg(unix)]
        async fn answer_while_a_read_blocks(
            h: &mut Harness,
            fifo: &Path,
            text: &'static str,
            req: Request,
        ) -> Value {
            const RUNTIME: u8 = 1;
            const WATCHDOG: u8 = 2;
            std::fs::remove_file(fifo).unwrap();
            let made = std::process::Command::new("mkfifo")
                .arg(fifo)
                .status()
                .unwrap();
            assert!(made.success(), "mkfifo failed");
            let writer = Arc::new(std::sync::atomic::AtomicU8::new(0));
            // Opening a FIFO for writing blocks until the handler opens it
            // to read, so each writer is a thread of its own.
            let open_writer = |by: u8| {
                let (writer, fifo) = (Arc::clone(&writer), fifo.to_owned());
                move || {
                    if writer
                        .compare_exchange(0, by, Ordering::SeqCst, Ordering::SeqCst)
                        .is_ok()
                    {
                        std::thread::spawn(move || std::fs::write(fifo, text).unwrap());
                    }
                }
            };
            let watchdog = open_writer(WATCHDOG);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(5));
                watchdog();
            });
            let runtime = open_writer(RUNTIME);
            let (response, ()) = tokio::time::timeout(
                Duration::from_secs(20),
                futures::future::join(h.call(req), async {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    runtime();
                }),
            )
            .await
            .unwrap();
            assert_eq!(
                writer.load(Ordering::SeqCst),
                RUNTIME,
                "the handler read {} on the async runtime thread",
                fifo.display()
            );
            response.unwrap()
        }

        #[cfg(unix)]
        fn at_auth_001(specs: &Url) -> Value {
            json!({"textDocument": {"uri": specs}, "position": {"line": 2, "character": 10}})
        }

        #[cfg(unix)]
        async fn open(h: &mut Harness, uri: &Url, text: &str) {
            h.call(
                Request::build("textDocument/didOpen")
                    .params(json!({"textDocument": {
                        "uri": uri, "languageId": "markdown", "version": 1, "text": text,
                    }}))
                    .finish(),
            )
            .await;
        }

        #[cfg(unix)]
        #[tokio::test(flavor = "current_thread")]
        async fn references_read_citing_files_off_the_runtime_thread() {
            let (_dir, root, mut h) = auth_project().await;
            let specs = Url::from_file_path(root.join("docs/intent/auth/auth-specs.md")).unwrap();
            open(&mut h, &specs, AUTH_SPECS).await;
            let mut params = at_auth_001(&specs);
            params["context"] = json!({"includeDeclaration": false});
            let req = Request::build("textDocument/references")
                .id(2)
                .params(params)
                .finish();
            let refs =
                answer_while_a_read_blocks(&mut h, &root.join("src/login.rs"), LOGIN, req).await;
            let cited = Url::from_file_path(root.join("src/login.rs")).unwrap();
            assert_eq!(refs["result"][0]["uri"], cited.as_str(), "{refs}");
        }

        #[cfg(unix)]
        #[tokio::test(flavor = "current_thread")]
        async fn definition_reads_the_spec_file_off_the_runtime_thread() {
            // One line lower than loaded, so the stored line would be wrong.
            const MOVED: &str = "# auth\n\n\n- [x] **AUTH-001**: The system shall log in.\n";
            let (_dir, root, mut h) = auth_project().await;
            let login = Url::from_file_path(root.join("src/login.rs")).unwrap();
            open(&mut h, &login, LOGIN).await;
            let req = Request::build("textDocument/definition")
                .id(2)
                .params(json!({"textDocument": {"uri": login},
                    "position": {"line": 0, "character": 12}}))
                .finish();
            let specs = root.join("docs/intent/auth/auth-specs.md");
            let found = answer_while_a_read_blocks(&mut h, &specs, MOVED, req).await;
            let specs = Url::from_file_path(specs).unwrap();
            assert_eq!(found["result"]["uri"], specs.as_str(), "{found}");
            assert_eq!(found["result"]["range"]["start"]["line"], 3, "{found}");
        }

        #[cfg(unix)]
        #[tokio::test(flavor = "current_thread")]
        async fn rename_reads_citing_files_off_the_runtime_thread() {
            let (_dir, root, mut h) = auth_project().await;
            let specs = Url::from_file_path(root.join("docs/intent/auth/auth-specs.md")).unwrap();
            open(&mut h, &specs, AUTH_SPECS).await;
            let mut params = at_auth_001(&specs);
            params["newName"] = json!("AUTH-007");
            let req = Request::build("textDocument/rename")
                .id(2)
                .params(params)
                .finish();
            let edit =
                answer_while_a_read_blocks(&mut h, &root.join("src/login.rs"), LOGIN, req).await;
            let cited = Url::from_file_path(root.join("src/login.rs")).unwrap();
            let edits = &edit["result"]["changes"][cited.as_str()];
            assert_eq!(edits[0]["newText"], "AUTH-007", "{edit}");
        }

        #[cfg(unix)]
        #[tokio::test(flavor = "current_thread")]
        async fn code_actions_read_spec_files_off_the_runtime_thread() {
            let (_dir, root, mut h) = auth_project().await;
            let src = Url::from_file_path(root.join("src/new.rs")).unwrap();
            open(&mut h, &src, "// @spec AUTH-999\n").await;
            let range = json!({"start": {"line": 0, "character": 9},
                "end": {"line": 0, "character": 17}});
            let req = Request::build("textDocument/codeAction")
                .id(2)
                .params(json!({
                    "textDocument": {"uri": src},
                    "range": range,
                    "context": {"diagnostics": [{
                        "range": range,
                        "source": env!("CARGO_PKG_NAME"),
                        "code": "reverse-orphan",
                        "message": "unknown spec AUTH-999",
                    }]},
                }))
                .finish();
            let specs = root.join("docs/intent/auth/auth-specs.md");
            let actions = answer_while_a_read_blocks(&mut h, &specs, AUTH_SPECS, req).await;
            let title = actions["result"][0]["title"].as_str().unwrap_or_default();
            assert!(title.starts_with("Add AUTH-999 to"), "{actions}");
        }

        /// Handlers that look up a file's URI resolve its path on disk. With
        /// the only blocking thread taken, a request that does so on that
        /// thread waits, and one that does so on the runtime thread answers.
        #[cfg(unix)]
        #[test]
        fn uri_lookups_run_off_the_runtime_thread() {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .max_blocking_threads(1)
                .build()
                .unwrap()
                .block_on(async {
                    let (_dir, root, mut h) = auth_project().await;
                    let at = |rel: &str| Url::from_file_path(root.join(rel)).unwrap();
                    let specs = at("docs/intent/auth/auth-specs.md");
                    let index = at("docs/arrows/index.yaml");
                    open(&mut h, &specs, AUTH_SPECS).await;
                    open(&mut h, &index, "arrows:\n  auth:\n    detail: auth.md\n").await;
                    for (method, params) in [
                        ("textDocument/hover", at_auth_001(&specs)),
                        ("workspace/symbol", json!({"query": ""})),
                        (
                            "textDocument/codeLens",
                            json!({"textDocument": {"uri": specs}}),
                        ),
                        (
                            "textDocument/documentLink",
                            json!({"textDocument": {"uri": index}}),
                        ),
                    ] {
                        let (release, held) = std::sync::mpsc::channel::<()>();
                        let taken = tokio::task::spawn_blocking(move || held.recv());
                        let req = Request::build(method).id(2).params(params).finish();
                        let mut answer = Box::pin(h.call(req));
                        let early =
                            tokio::time::timeout(Duration::from_millis(200), &mut answer).await;
                        assert!(
                            early.is_err(),
                            "{method} ran on the runtime thread: {early:?}"
                        );
                        release.send(()).unwrap();
                        taken.await.unwrap().unwrap();
                        let answer = tokio::time::timeout(Duration::from_secs(20), answer)
                            .await
                            .unwrap()
                            .unwrap();
                        match answer["result"].as_array() {
                            Some(list) => assert_eq!(list.len(), 1, "{answer}"),
                            None => assert!(!answer["result"].is_null(), "{answer}"),
                        }
                    }
                });
        }

        /// The handlers' file reads must not run on the async worker.
        #[tokio::test(flavor = "current_thread")]
        async fn blocking_runs_off_the_runtime_thread() {
            let (service, _socket) = LspService::new(LidServer::new);
            let here = std::thread::current().id();
            let there = service
                .inner()
                .blocking(|_| std::thread::current().id())
                .await
                .unwrap();
            assert_ne!(there, here);
        }

        #[tokio::test]
        async fn a_panicking_blocking_task_is_an_internal_error() {
            let (service, _socket) = LspService::new(LidServer::new);
            #[allow(clippy::panic)]
            let err = service
                .inner()
                .blocking::<()>(|_| panic!("a defect in a handler"))
                .await
                .unwrap_err();
            assert_eq!(err.code, tower_lsp::jsonrpc::ErrorCode::InternalError);
            assert!(err.message.contains("request task failed"), "{err:?}");
        }
    }

    fn repo_with_settings(settings: &str) -> (tempfile::TempDir, LidRepo) {
        let dir = tempfile::tempdir().unwrap();
        let arrows = dir.path().join("docs/arrows");
        std::fs::create_dir_all(&arrows).unwrap();
        std::fs::write(
            arrows.join("index.yaml"),
            format!("schema_version: 2\narrows: {{}}\n{settings}"),
        )
        .unwrap();
        let repo = LidRepo::discover(dir.path()).unwrap();
        (dir, repo)
    }

    #[test]
    fn the_settings_results_and_base_are_watched() {
        let (_dir, repo) = repo_with_settings(
            "settings:\n  results: [reports/*.xml, ./build/test-results/**/*.xml]\n  base: main\n",
        );
        assert_eq!(
            evidence_globs(&repo, None)
                .iter()
                .map(WatchGlob::plain)
                .collect::<Vec<_>>(),
            [
                "**/reports/*.xml",
                "**/build/test-results/**/*.xml",
                "**/.git/HEAD",
                "**/.git/refs/**",
                "**/.git/packed-refs"
            ]
        );
        let (_dir, repo) = repo_with_settings("");
        assert_eq!(evidence_globs(&repo, None), []);
    }

    #[test]
    fn the_base_refs_are_watched_where_git_keeps_them() {
        let (_dir, repo) = repo_with_settings("settings:\n  base: main\n");
        let git = GitDirs {
            git_dir: PathBuf::from(format!("{DRIVE}/repo/.git/worktrees/w")),
            common_dir: PathBuf::from(format!("{DRIVE}/repo/.git")),
        };
        let globs = evidence_globs(&repo, Some(&git));
        assert_eq!(
            globs.iter().map(WatchGlob::plain).collect::<Vec<_>>(),
            [
                format!("{DRIVE}/repo/.git/worktrees/w/HEAD"),
                format!("{DRIVE}/repo/.git/refs/**"),
                format!("{DRIVE}/repo/.git/packed-refs"),
            ]
        );
        // Outside the workspace only a relative pattern is matched.
        let relative: Vec<_> = globs
            .iter()
            .map(|g| watcher(g, true).glob_pattern)
            .collect();
        let pattern = |base: &str, pattern: &str| {
            GlobPattern::Relative(RelativePattern {
                base_uri: OneOf::Right(Url::from_directory_path(format!("{DRIVE}{base}")).unwrap()),
                pattern: pattern.to_owned(),
            })
        };
        assert_eq!(
            relative,
            [
                pattern("/repo/.git/worktrees/w", "HEAD"),
                pattern("/repo/.git/refs", "**"),
                pattern("/repo/.git", "packed-refs"),
            ]
        );
        assert_eq!(
            watcher(
                &WatchGlob::Under {
                    dir: PathBuf::from(r"C:\repo\.git"),
                    pattern: "HEAD"
                },
                false
            )
            .glob_pattern,
            GlobPattern::String("C:/repo/.git/HEAD".to_owned())
        );
        assert_eq!(
            watcher(&WatchGlob::Workspace("**/reports/*.xml".to_owned()), true).glob_pattern,
            GlobPattern::String("**/reports/*.xml".to_owned())
        );
    }

    /// Run git in `dir` with a fixed identity, ignoring a repository the
    /// environment names (git sets `GIT_DIR` in hooks).
    fn git(dir: &Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GIT_OBJECT_DIRECTORY")
            .env_remove("GIT_COMMON_DIR")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=lid", "-c", "user.email=lid@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }

    #[test]
    fn a_reload_reuses_the_base_project_while_its_commit_stays() {
        let (dir, _repo) = repo_with_settings("settings:\n  base: HEAD\n");
        git(dir.path(), &["init", "-q"]);
        git(dir.path(), &["add", "-A"]);
        git(dir.path(), &["commit", "-q", "-m", "base"]);
        let cache = StdMutex::new(BaseCache::default());
        for _ in 0..2 {
            assert!(matches!(load(dir.path(), &cache), Load::Loaded(..)));
        }
        assert_eq!(cache.lock().unwrap().extractions(), 1);
    }

    #[test]
    fn buffer_classification_goes_by_path() {
        assert!(is_index_buffer(&url("/p/docs/arrows/index.yaml")));
        assert!(!is_index_buffer(&url("/p/src/index.yaml")));
        assert!(!is_index_buffer(&url("/p/docs/arrows/index.yaml.bak")));
        assert!(is_arrow_doc_buffer(&url("/p/docs/arrows/auth.md")));
        assert!(!is_arrow_doc_buffer(&url(
            "/p/docs/intent/auth/auth-specs.md"
        )));
        assert!(!is_arrow_doc_buffer(&url("/p/docs/arrows/index.yaml")));
    }

    /// Whether the main task ran while the live recompute read a file.
    #[cfg(unix)]
    static RAN_DURING_READ: AtomicBool = AtomicBool::new(false);

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn the_live_recompute_reads_files_off_the_async_thread() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let w = |rel: &str, text: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        w(
            "docs/arrows/index.yaml",
            "schema_version: 2\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n",
        );
        w("docs/arrows/auth.md", "# auth\n");
        w(
            "docs/intent/auth/auth-specs.md",
            "# auth\n\n- [x] **AUTH-001**: a.\n",
        );
        let cited = "// @spec AUTH-001\n#[test]\nfn a() {}\n";
        w("tests/a.rs", cited);
        let repo = Arc::new(LidRepo::discover(&root).unwrap());
        let locked = LockedRepo::open(&repo.root).unwrap();
        lid_core::stamp::stamp(&locked, None, "ok").unwrap();
        drop(locked);
        // The cited test file becomes a pipe: reading it waits for a writer.
        let test = root.join("tests/a.rs");
        std::fs::remove_file(&test).unwrap();
        let made = std::process::Command::new("mkfifo")
            .arg(&test)
            .status()
            .unwrap();
        assert!(made.success());
        let writer = std::thread::spawn({
            let test = test.clone();
            move || {
                std::thread::sleep(Duration::from_secs(2));
                let ran = RAN_DURING_READ.load(Ordering::SeqCst);
                std::fs::write(&test, cited).unwrap();
                ran
            }
        });

        let (service, _socket) = tower_lsp::LspService::new(LidServer::new);
        let state = Arc::clone(&service.inner().state);
        let live = tokio::spawn(async move { state.current_live(&repo).await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        RAN_DURING_READ.store(true, Ordering::SeqCst);
        let live = live.await.unwrap();
        assert!(writer.join().unwrap(), "the read blocked the async thread");
        assert!(live.is_empty(), "{live:?}");
    }

    /// A writer into a shared buffer, for capturing logs.
    #[derive(Clone)]
    struct Capture(Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for Capture {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_baseline_the_live_recompute_cannot_read_is_logged() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let arrows = root.join("docs/arrows");
        std::fs::create_dir_all(&arrows).unwrap();
        std::fs::write(
            arrows.join("index.yaml"),
            "schema_version: 2\nsettings:\n  baseline: missing.json\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n",
        )
        .unwrap();
        std::fs::write(arrows.join("auth.md"), "# auth\n").unwrap();
        let repo = LidRepo::discover(&root).unwrap();
        let out = Capture(Arc::default());
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .with_writer({
                let out = out.clone();
                move || out.clone()
            })
            .finish();
        tracing::subscriber::with_default(subscriber, || live_staleness(&repo, &[]));
        let logged = String::from_utf8(out.0.lock().unwrap().clone()).unwrap();
        assert!(logged.contains("settings.baseline not applied"), "{logged}");
    }

    static LOADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    static RELEASE_FIRST: AtomicBool = AtomicBool::new(false);

    /// A load whose first call waits for `RELEASE_FIRST`; each call fails
    /// with a load error on `/g<n>`, so the stored state names the load
    /// that produced it.
    fn held_up_load(_: &Path, _: &StdMutex<BaseCache>) -> Load {
        let n = LOADS.fetch_add(1, Ordering::SeqCst) + 1;
        if n == 1 {
            while !RELEASE_FIRST.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        let root = PathBuf::from(format!("/g{n}"));
        Load::Failed {
            map: WorkspaceMap::from([(root.join("index.yaml"), Vec::new())]),
            root,
            message: format!("g{n}"),
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_older_reload_does_not_overwrite_a_newer_one() {
        let (service, _socket) =
            tower_lsp::LspService::new(|client| LidServer::with_loader(client, held_up_load));
        let state = Arc::clone(&service.inner().state);
        state.repo_root.set(PathBuf::from("/repo")).unwrap();

        let first = state.reload_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let older = tokio::spawn({
            let state = Arc::clone(&state);
            async move { state.reload_now(first).await }
        });
        while LOADS.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let second = state.reload_gen.fetch_add(1, Ordering::SeqCst) + 1;
        assert_eq!(state.reload_now(second).await, Reload::Applied);
        RELEASE_FIRST.store(true, Ordering::SeqCst);

        assert_eq!(older.await.unwrap(), Reload::Superseded);
        assert_eq!(state.last_load_error.lock().await.as_deref(), Some("g2"));
        let stored: Vec<PathBuf> = state.workspace_diags.read().await.keys().cloned().collect();
        assert_eq!(stored, [PathBuf::from("/g2/index.yaml")]);
    }

    static COMMAND_LOADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    static RELEASE_COMMAND_LOAD: AtomicBool = AtomicBool::new(false);

    /// The real load, whose first call waits for `RELEASE_COMMAND_LOAD`.
    fn held_up_real_load(start: &Path, base_cache: &StdMutex<BaseCache>) -> Load {
        if COMMAND_LOADS.fetch_add(1, Ordering::SeqCst) == 0 {
            while !RELEASE_COMMAND_LOAD.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        load(start, base_cache)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_command_whose_reload_is_superseded_still_stores_its_edit() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let arrows = root.join("docs/arrows");
        std::fs::create_dir_all(&arrows).unwrap();
        std::fs::write(
            arrows.join("index.yaml"),
            "schema_version: 2\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n",
        )
        .unwrap();
        std::fs::write(arrows.join("auth.md"), "# auth\n").unwrap();
        let (service, _socket) =
            tower_lsp::LspService::new(|client| LidServer::with_loader(client, held_up_real_load));
        let state = Arc::clone(&service.inner().state);
        state.repo_root.set(root).unwrap();

        let command = tokio::spawn(Arc::clone(&state).run_navigator_command(
            "lid.navigator.addSpec".to_owned(),
            serde_json::json!({"segmentId": "auth", "specId": "AUTH-001", "text": "one"}),
        ));
        while COMMAND_LOADS.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        // A watcher event for the command's own write supersedes its reload.
        state.reload_gen.fetch_add(1, Ordering::SeqCst);
        RELEASE_COMMAND_LOAD.store(true, Ordering::SeqCst);
        command.await.unwrap().unwrap();

        let repo = state.repo.read().await.clone().unwrap();
        let graph = lid_core::navigator::build_graph(&repo);
        let auth = graph.nodes.iter().find(|n| n.id == "auth").unwrap();
        let ids: Vec<&str> = auth
            .spec_items
            .iter()
            .flatten()
            .map(|i| i.id.as_str())
            .collect();
        assert_eq!(ids, ["AUTH-001"]);
    }

    static RELOAD_LOADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    static DISCOVERY_LOADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    /// A load that fails at once with the error `older`.
    fn older_load_error() -> Load {
        let root = PathBuf::from("/older");
        Load::Failed {
            map: WorkspaceMap::from([(root.join("index.yaml"), Vec::new())]),
            root,
            message: "older".to_owned(),
        }
    }

    fn counted_reload_load(_: &Path, _: &StdMutex<BaseCache>) -> Load {
        RELOAD_LOADS.fetch_add(1, Ordering::SeqCst);
        older_load_error()
    }

    /// Fails with the error `older`, then with `newer`.
    fn counted_discovery_load(_: &Path, _: &StdMutex<BaseCache>) -> Load {
        let calls = DISCOVERY_LOADS.fetch_add(1, Ordering::SeqCst);
        match older_load_error() {
            Load::Failed { root, map, .. } if calls > 0 => Load::Failed {
                root,
                map,
                message: "newer".to_owned(),
            },
            older => older,
        }
    }

    /// Start `apply` while the test holds `publish_lock`, wait until its load
    /// is done and it waits for the lock, then request a newer reload and
    /// release the lock. The newer request lands after any generation check
    /// made before the lock, so only a check made under it sees it.
    async fn overtake_while_waiting_for_the_lock<T: Send + 'static>(
        state: &Arc<State>,
        loads: &std::sync::atomic::AtomicUsize,
        apply: impl std::future::Future<Output = T> + Send + 'static,
    ) -> T {
        let publishing = state.publish_lock.lock().await;
        let task = tokio::spawn(apply);
        while loads.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        state.reload_gen.fetch_add(1, Ordering::SeqCst);
        drop(publishing);
        task.await.unwrap()
    }

    fn state_with(loader: Loader) -> (tower_lsp::LspService<LidServer>, Arc<State>) {
        let (service, _socket) =
            tower_lsp::LspService::new(|client| LidServer::with_loader(client, loader));
        let state = Arc::clone(&service.inner().state);
        (service, state)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_overtaken_reload_does_not_store_its_older_snapshot() {
        let (_service, state) = state_with(counted_reload_load);
        state.repo_root.set(PathBuf::from("/repo")).unwrap();
        let generation = state.reload_gen.fetch_add(1, Ordering::SeqCst) + 1;

        let outcome = overtake_while_waiting_for_the_lock(&state, &RELOAD_LOADS, {
            let state = Arc::clone(&state);
            async move { state.reload_now(generation).await }
        })
        .await;

        assert_eq!(outcome, Reload::Superseded);
        assert_eq!(*state.last_load_error.lock().await, None);
        assert!(state.workspace_diags.read().await.is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_discovery_overtaken_by_a_reload_does_not_store_its_result() {
        let (_service, state) = state_with(counted_discovery_load);

        let found = overtake_while_waiting_for_the_lock(&state, &DISCOVERY_LOADS, {
            let state = Arc::clone(&state);
            async move { state.discover_and_store(PathBuf::from("/repo")).await }
        })
        .await;

        assert!(found.is_none());
        let error = state.last_load_error.lock().await.clone();
        assert_ne!(error.as_deref(), Some("older"));
        // It hands the root it found to a reload it requests.
        assert_eq!(state.repo_root.get(), Some(&PathBuf::from("/older")));
        let reloaded =
            eventually(async || state.last_load_error.lock().await.as_deref() == Some("newer"));
        assert!(reloaded.await, "no reload from the root it found");
    }

    /// What a test saw of one `publishDiagnostics`.
    #[derive(Debug)]
    struct Publish {
        uri: String,
        version: Option<i64>,
        diagnostics: usize,
    }

    /// An initialized server on a LID repo with no specs, and every
    /// `publishDiagnostics` it sends. The tests hold `publish_lock` as a
    /// reload does, so a publish that does not wait for it shows up early.
    struct Harness {
        _dir: tempfile::TempDir,
        _service: tower_lsp::LspService<LidServer>,
        state: Arc<State>,
        repo: Box<LidRepo>,
        uri: Url,
        published: Arc<std::sync::Mutex<Vec<Publish>>>,
    }

    impl Harness {
        async fn start() -> Self {
            Self::start_with(load).await
        }

        async fn start_with(loader: Loader) -> Self {
            use futures::StreamExt;
            use tower::Service;

            let dir = tempfile::tempdir().unwrap();
            let root = std::fs::canonicalize(dir.path()).unwrap();
            std::fs::create_dir_all(root.join("docs/arrows")).unwrap();
            std::fs::write(
                root.join("docs/arrows/index.yaml"),
                "schema_version: 2\narrows: {}\n",
            )
            .unwrap();
            let repo = Box::new(LidRepo::discover(&root).unwrap());
            let uri = Url::from_file_path(root.join("src/x.rs")).unwrap();

            let (mut service, mut socket) =
                tower_lsp::LspService::new(|client| LidServer::with_loader(client, loader));
            let state = Arc::clone(&service.inner().state);
            let published = Arc::new(std::sync::Mutex::new(Vec::new()));
            tokio::spawn({
                let published = Arc::clone(&published);
                async move {
                    while let Some(message) = socket.next().await {
                        if message.method() != "textDocument/publishDiagnostics" {
                            continue;
                        }
                        let params = message.params().unwrap();
                        published.lock().unwrap().push(Publish {
                            uri: params["uri"].as_str().unwrap().to_owned(),
                            version: params["version"].as_i64(),
                            diagnostics: params["diagnostics"].as_array().unwrap().len(),
                        });
                    }
                }
            });
            std::future::poll_fn(|cx| service.poll_ready(cx))
                .await
                .unwrap();
            let initialize = tower_lsp::jsonrpc::Request::build("initialize")
                .params(serde_json::json!({ "capabilities": {} }))
                .id(1)
                .finish();
            service.call(initialize).await.unwrap();
            Self {
                _dir: dir,
                _service: service,
                state,
                repo,
                uri,
                published,
            }
        }

        fn server(&self) -> LidServer {
            LidServer {
                state: Arc::clone(&self.state),
            }
        }

        /// Run every other task until it finishes or waits (the runtime has
        /// one thread, so they run only while this one yields).
        async fn settle() {
            for _ in 0..50 {
                tokio::task::yield_now().await;
            }
        }

        /// The (version, diagnostic count) of each publish for the buffer.
        fn publishes(&self) -> Vec<(Option<i64>, usize)> {
            self.published
                .lock()
                .unwrap()
                .iter()
                .filter(|p| p.uri == self.uri.as_str())
                .map(|p| (p.version, p.diagnostics))
                .collect()
        }

        fn clear(&self) {
            self.published.lock().unwrap().clear();
        }
    }

    const UNKNOWN_CITATION: &str = "// @spec NOPE-001\n";

    /// Only JSON and code the citation scan skips are dropped; the
    /// baseline, `settings.results`, git refs and every other kind of file
    /// reload, wherever they are.
    #[tokio::test(flavor = "current_thread")]
    async fn a_change_the_project_does_not_read_schedules_no_reload() {
        use tower_lsp::lsp_types::{DidChangeWatchedFilesParams, FileChangeType, FileEvent};
        let h = Harness::start().await;
        let root = h.repo.root.clone();
        // `.gitignore` applies only inside a git repository.
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join(".gitignore"), "target/\n").unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let mut repo = h.repo.clone();
        repo.index.settings.baseline = Some("lid-baseline.json".into());
        repo.index.settings.results = vec!["target/surefire/*.xml".into()];
        h.state.store_repo(repo).await;
        let event = |path: PathBuf| FileEvent {
            uri: Url::from_file_path(path).unwrap(),
            typ: FileChangeType::CHANGED,
        };
        let batch = |paths: Vec<PathBuf>| DidChangeWatchedFilesParams {
            changes: paths.into_iter().map(event).collect(),
        };
        let server = h.server();
        let unread = [
            vec![root.join(".vscode/settings.json")],
            vec![root.join("target/debug/.fingerprint/x.json")],
            vec![root.join("target/debug/build/x/out/gen.rs")],
            vec![root.join("target/gen.ts")],
            vec![root.join(".hidden/x.py")],
            vec![elsewhere.path().join("gen.rs")],
            vec![root.join("target/a.rs"), root.join("target/b.json")],
        ];
        for paths in unread {
            let before = h.state.reload_gen.load(Ordering::SeqCst);
            server.did_change_watched_files(batch(paths.clone())).await;
            assert_eq!(
                h.state.reload_gen.load(Ordering::SeqCst),
                before,
                "{paths:?}"
            );
        }
        let read = [
            vec![root.join("lid-baseline.json")],
            vec![root.join("evals/a.json")],
            vec![root.join("src/x.rs")],
            vec![root.join("target/surefire/report.xml")],
            vec![root.join(".git/HEAD")],
            vec![root.join(".git/refs/heads/main")],
            vec![elsewhere.path().join(".git/refs/heads/main")],
            vec![elsewhere.path().join("packed-refs")],
            vec![root.join("target/gen.rs"), root.join("src/x.rs")],
        ];
        for paths in read {
            let before = h.state.reload_gen.load(Ordering::SeqCst);
            server.did_change_watched_files(batch(paths.clone())).await;
            assert_eq!(
                h.state.reload_gen.load(Ordering::SeqCst),
                before + 1,
                "{paths:?}"
            );
        }
    }

    /// An ignore pattern for a file name covers a file that exists.
    #[tokio::test(flavor = "current_thread")]
    async fn a_file_ignored_by_name_is_not_read() {
        let h = Harness::start().await;
        let root = &h.repo.root;
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join(".gitignore"), "*_gen.rs\n").unwrap();
        for (name, ignored) in [("a_gen.rs", true), ("a.rs", false)] {
            let path = root.join("src").join(name);
            std::fs::write(&path, UNKNOWN_CITATION).unwrap();
            let uri = Url::from_file_path(path).unwrap();
            assert_eq!(is_unread(&h.repo, &uri), ignored, "{name}");
            let found = buffer_diagnostics(&h.repo, &uri, UNKNOWN_CITATION);
            assert_eq!(found.is_empty(), ignored, "{name}: {found:?}");
        }
    }

    /// A file in a deleted folder, named through a symlink to the
    /// workspace, still lies under the root, so its deletion reloads.
    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn a_deleted_folder_named_through_a_symlink_reloads() {
        use tower_lsp::lsp_types::{DidChangeWatchedFilesParams, FileChangeType, FileEvent};
        let h = Harness::start().await;
        let root = h.repo.root.clone();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join(".gitignore"), "target/\n").unwrap();
        h.state.store_repo(h.repo.clone()).await;
        let elsewhere = tempfile::tempdir().unwrap();
        let link = elsewhere.path().join("link");
        std::os::unix::fs::symlink(&root, &link).unwrap();
        let before = h.state.reload_gen.load(Ordering::SeqCst);
        h.server()
            .did_change_watched_files(DidChangeWatchedFilesParams {
                changes: vec![FileEvent {
                    uri: Url::from_file_path(link.join("src/gone/x.rs")).unwrap(),
                    typ: FileChangeType::DELETED,
                }],
            })
            .await;
        assert_eq!(h.state.reload_gen.load(Ordering::SeqCst), before + 1);
    }

    /// A baseline that is slow to read (here a FIFO no one writes to yet)
    /// holds up only the edit that reads it, not the server's one thread.
    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn an_edit_reads_the_baseline_off_the_server_thread() {
        let h = Harness::start().await;
        let fifo = h.repo.root.join("b.json");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(made.success());
        let mut repo = h.repo.clone();
        repo.index.settings.baseline = Some("b.json".into());
        h.state.store_repo(repo).await;
        let _ = h
            .state
            .store
            .upsert(h.uri.as_str(), UNKNOWN_CITATION.into(), 1);

        let free = Arc::new(AtomicBool::new(false));
        let watchdog = std::thread::spawn({
            let free = Arc::clone(&free);
            move || {
                std::thread::sleep(std::time::Duration::from_secs(1));
                let was_free = free.load(Ordering::SeqCst);
                // Opening read-write never blocks, and closing it gives the
                // reader end of file.
                drop(
                    std::fs::OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(&fifo)
                        .unwrap(),
                );
                was_free
            }
        });
        let edit = tokio::spawn({
            let server = h.server();
            let uri = h.uri.clone();
            async move { server.publish_diagnostics_for(uri).await }
        });
        Harness::settle().await;
        free.store(true, Ordering::SeqCst);
        let was_free = watchdog.join().unwrap();
        edit.await.unwrap();
        assert!(
            was_free,
            "the edit blocked the server thread on the baseline"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_edit_during_a_reload_uses_the_reloaded_repo() {
        let h = Harness::start().await;
        h.state.store_repo(h.repo.clone()).await;
        let _ = h
            .state
            .store
            .upsert(h.uri.as_str(), UNKNOWN_CITATION.into(), 1);

        let reloading = h.state.publish_lock.lock().await;
        let edit = tokio::spawn({
            let server = h.server();
            let uri = h.uri.clone();
            async move { server.publish_diagnostics_for(uri).await }
        });
        Harness::settle().await;
        // The reload finds the repo gone and drops it.
        *h.state.repo.write().await = None;
        h.state
            .publish_workspace_locked(WorkspaceMap::new(), false, check_summary::no_project())
            .await;
        drop(reloading);
        edit.await.unwrap();
        Harness::settle().await;

        let publishes = h.publishes();
        assert_eq!(publishes.last(), Some(&(Some(1), 0)), "{publishes:?}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_edit_during_a_reload_publishes_after_it() {
        let h = Harness::start().await;
        h.state.store_repo(h.repo.clone()).await;
        let _ = h
            .state
            .store
            .upsert(h.uri.as_str(), "fn a() {}\n".into(), 1);

        let reloading = h.state.publish_lock.lock().await;
        let _ = h
            .state
            .store
            .upsert(h.uri.as_str(), UNKNOWN_CITATION.into(), 2);
        let edit = tokio::spawn({
            let server = h.server();
            let uri = h.uri.clone();
            async move { server.publish_diagnostics_for(uri).await }
        });
        Harness::settle().await;
        // The reload's publish of the buffer, from the text it read before the edit.
        h.state
            .client
            .publish_diagnostics(h.uri.clone(), Vec::new(), Some(1))
            .await;
        drop(reloading);
        edit.await.unwrap();
        Harness::settle().await;

        let publishes = h.publishes();
        assert_eq!(publishes.last(), Some(&(Some(2), 1)), "{publishes:?}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_close_during_a_reload_publishes_after_it() {
        let h = Harness::start().await;
        h.state.store_repo(h.repo.clone()).await;
        let _ = h
            .state
            .store
            .upsert(h.uri.as_str(), UNKNOWN_CITATION.into(), 1);

        let reloading = h.state.publish_lock.lock().await;
        let close = tokio::spawn({
            let server = h.server();
            let uri = h.uri.clone();
            async move {
                server
                    .did_close(DidCloseTextDocumentParams {
                        text_document: tower_lsp::lsp_types::TextDocumentIdentifier { uri },
                    })
                    .await;
            }
        });
        Harness::settle().await;
        // The reload's publish of the buffer, from a snapshot taken before the close.
        h.state
            .client
            .publish_diagnostics(h.uri.clone(), Vec::new(), Some(1))
            .await;
        drop(reloading);
        close.await.unwrap();
        Harness::settle().await;

        let publishes = h.publishes();
        assert_eq!(publishes.last(), Some(&(None, 0)), "{publishes:?}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_buffer_closed_while_its_publish_waits_is_not_published() {
        let h = Harness::start().await;
        h.state.store_repo(h.repo.clone()).await;
        let _ = h
            .state
            .store
            .upsert(h.uri.as_str(), UNKNOWN_CITATION.into(), 1);
        h.clear();

        let reloading = h.state.publish_lock.lock().await;
        let edit = tokio::spawn({
            let server = h.server();
            let uri = h.uri.clone();
            async move { server.publish_diagnostics_for(uri).await }
        });
        Harness::settle().await;
        let close = tokio::spawn({
            let server = h.server();
            let uri = h.uri.clone();
            async move {
                server
                    .did_close(DidCloseTextDocumentParams {
                        text_document: tower_lsp::lsp_types::TextDocumentIdentifier { uri },
                    })
                    .await;
            }
        });
        Harness::settle().await;
        drop(reloading);
        edit.await.unwrap();
        close.await.unwrap();
        Harness::settle().await;

        assert_eq!(h.publishes(), [(None, 0)]);
    }

    /// A project whose spec AUTH-001 is stamped with its test `tests/a.rs`.
    fn stamped_project() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        for (path, text) in [
            (
                "docs/arrows/index.yaml",
                "schema_version: 2\narrows:\n  auth:\n    status: MAPPED\n    detail: auth.md\n",
            ),
            (
                "docs/arrows/auth.md",
                "# auth\n\n## References\n\n### EARS\n- docs/intent/auth/auth-specs.md\n",
            ),
            (
                "docs/intent/auth/auth-specs.md",
                "# auth\n\n- [x] **AUTH-001**: The system shall log in.\n",
            ),
            ("tests/a.rs", STAMPED_TEST),
        ] {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let repo = lid_core::lock::LockedRepo::open(&root).unwrap();
        lid_core::stamp::stamp(&repo, None, "ok").unwrap();
        (dir, root)
    }

    const STAMPED_TEST: &str = "// @spec AUTH-001\n#[test]\nfn a() {\n    assert!(true);\n}\n";

    /// Wait up to three seconds for `done`.
    async fn eventually(mut done: impl AsyncFnMut() -> bool) -> bool {
        for _ in 0..300 {
            if done().await {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        false
    }

    static SLOW_LOADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    static RELEASE_SLOW_LOAD: AtomicBool = AtomicBool::new(false);

    /// [`load`], but the first call waits for `RELEASE_SLOW_LOAD`.
    fn slow_first_load(start: &Path, base_cache: &StdMutex<BaseCache>) -> Load {
        if SLOW_LOADS.fetch_add(1, Ordering::SeqCst) == 0 {
            while !RELEASE_SLOW_LOAD.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        load(start, base_cache)
    }

    /// `LspLoad.tla`, `NoLostDiscovery`: the reload that supersedes a discovery
    /// has no root to load when the client sent no workspace root.
    // @spec CORE-064
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_project_loads_after_a_save_during_its_discovery() {
        let (_dir, root) = stamped_project();
        let specs = root.join("docs/intent/auth/auth-specs.md");
        let (service, state) = state_with(slow_first_load);
        let discovery = tokio::spawn({
            let state = Arc::clone(&state);
            async move { state.discover_and_store(root).await }
        });
        assert!(eventually(async || SLOW_LOADS.load(Ordering::SeqCst) == 1).await);
        std::fs::write(&specs, "# auth\n\n- [x] **AUTH-002**: Saved.\n").unwrap();
        service.inner().schedule_reload();
        RELEASE_SLOW_LOAD.store(true, Ordering::SeqCst);
        discovery.await.unwrap();
        let saved = eventually(async || {
            let repo = state.repo.read().await;
            repo.as_ref().is_some_and(|repo| {
                repo.specs
                    .iter()
                    .flat_map(|f| &f.specs)
                    .any(|spec| spec.id.as_str() == "AUTH-002")
            })
        });
        assert!(saved.await, "the project was found but never stored");
    }

    static NESTED_LOADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    static RELEASE_NESTED_LOAD: AtomicBool = AtomicBool::new(false);

    /// [`load`], but the first call waits for `RELEASE_NESTED_LOAD`.
    fn slow_nested_load(start: &Path, base_cache: &StdMutex<BaseCache>) -> Load {
        if NESTED_LOADS.fetch_add(1, Ordering::SeqCst) == 0 {
            while !RELEASE_NESTED_LOAD.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        load(start, base_cache)
    }

    /// The same with the workspace root above the project: the reload is over,
    /// and found no project, before the discovery can give it the root.
    // @spec CORE-064
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_project_loads_after_a_reload_from_above_it_during_its_discovery() {
        let (_dir, root) = stamped_project();
        let (_service, state) = state_with(slow_nested_load);
        let above = root.parent().unwrap().to_path_buf();
        state.workspace_root.set(above).unwrap();
        let discovery = tokio::spawn({
            let state = Arc::clone(&state);
            async move { state.discover_and_store(root).await }
        });
        let loading = eventually(async || NESTED_LOADS.load(Ordering::SeqCst) == 1).await;
        let generation = state.reload_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let reload = state.reload_now(generation).await;
        RELEASE_NESTED_LOAD.store(true, Ordering::SeqCst);

        assert!(loading);
        assert_eq!(reload, Reload::Applied);
        assert!(discovery.await.unwrap().is_none());
        assert!(
            eventually(async || state.repo.read().await.is_some()).await,
            "the project was found but never stored"
        );
    }

    static ABOVE_LOADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    static RELEASE_ABOVE_LOAD: AtomicBool = AtomicBool::new(false);

    /// [`load`], but the first call waits for `RELEASE_ABOVE_LOAD`.
    fn slow_load_above(start: &Path, base_cache: &StdMutex<BaseCache>) -> Load {
        if ABOVE_LOADS.fetch_add(1, Ordering::SeqCst) == 0 {
            while !RELEASE_ABOVE_LOAD.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        load(start, base_cache)
    }

    /// `LspLoad.tla`, `NoLostDiscovery` with the workspace root above the
    /// project: the reload starts there, before a request finds the project.
    // @spec CORE-066
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_reload_from_above_the_project_does_not_unload_it() {
        let (_dir, root) = stamped_project();
        let (_service, state) = state_with(slow_load_above);
        let above = root.parent().unwrap().to_path_buf();
        state.workspace_root.set(above).unwrap();
        let generation = state.reload_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let reload = tokio::spawn({
            let state = Arc::clone(&state);
            async move { state.reload_now(generation).await }
        });
        assert!(eventually(async || ABOVE_LOADS.load(Ordering::SeqCst) == 1).await);
        assert!(state.discover_and_store(root).await.is_some());

        RELEASE_ABOVE_LOAD.store(true, Ordering::SeqCst);
        assert_eq!(reload.await.unwrap(), Reload::Superseded);

        assert!(
            state.repo.read().await.is_some(),
            "the project was unloaded"
        );
    }

    static PANIC_ABOVE_LOADS: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);
    static RELEASE_PANIC_ABOVE: AtomicBool = AtomicBool::new(false);

    /// [`load`], but the first call waits for `RELEASE_PANIC_ABOVE`, then
    /// panics.
    fn slow_panic_above(start: &Path, base_cache: &StdMutex<BaseCache>) -> Load {
        let calls = PANIC_ABOVE_LOADS.fetch_add(1, Ordering::SeqCst);
        while calls == 0 && !RELEASE_PANIC_ABOVE.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(calls > 0, "a defect in the load from above");
        load(start, base_cache)
    }

    // @spec CORE-066
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_reload_from_above_that_panics_leaves_a_loaded_project_without_an_error() {
        let (_dir, root) = stamped_project();
        let (_service, state) = state_with(slow_panic_above);
        let above = root.parent().unwrap().to_path_buf();
        state.workspace_root.set(above).unwrap();
        let generation = state.reload_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let reload = tokio::spawn({
            let state = Arc::clone(&state);
            async move { state.reload_now(generation).await }
        });
        let loading = eventually(async || PANIC_ABOVE_LOADS.load(Ordering::SeqCst) == 1).await;
        let discovered = state.discover_and_store(root).await;
        RELEASE_PANIC_ABOVE.store(true, Ordering::SeqCst);

        assert!(loading);
        assert!(discovered.is_some());
        assert_eq!(reload.await.unwrap(), Reload::Superseded);
        assert!(state.repo.read().await.is_some());
        assert_eq!(*state.last_load_error.lock().await, None);
    }

    /// `LspLoad.tla`, `QuiescentConsistent`: a request from a file outside the
    /// project discovers from there.
    // @spec CORE-065
    #[tokio::test]
    async fn a_request_outside_a_broken_project_keeps_its_load_error_in_the_summary() {
        let (_dir, root) = stamped_project();
        std::fs::write(root.join("docs/arrows/index.yaml"), "arrows: [a]\n").unwrap();
        let outside = tempfile::tempdir().unwrap();
        let (_service, state) = state_with(load);
        state.check_summary.store(true, Ordering::Relaxed);

        assert!(state.discover_and_store(root).await.is_none());
        let failed = state.last_summary.lock().await.clone();
        assert!(failed.as_ref().is_some_and(|s| s.message.is_some()));
        let elsewhere = outside.path().to_path_buf();
        assert!(state.discover_and_store(elsewhere).await.is_none());

        assert!(state.last_load_error.lock().await.is_some());
        assert_eq!(*state.last_summary.lock().await, failed);
    }

    /// [`load`], but it panics in a project.
    fn panic_in_a_project(start: &Path, base_cache: &StdMutex<BaseCache>) -> Load {
        let loaded = load(start, base_cache);
        assert!(matches!(loaded, Load::NotALidRepo), "a defect in loading");
        loaded
    }

    /// The state after a load that panicked in a project, then a discovery
    /// from outside it.
    async fn outside_after_a_panic(workspace_root: bool) -> Arc<State> {
        let (_dir, root) = stamped_project();
        let outside = tempfile::tempdir().unwrap();
        let (_service, state) = state_with(panic_in_a_project);
        state.check_summary.store(true, Ordering::Relaxed);
        if workspace_root {
            state.workspace_root.set(root.clone()).unwrap();
        }
        assert!(state.discover_and_store(root).await.is_none());
        assert!(state.last_load_error.lock().await.is_some());
        let elsewhere = outside.path().to_path_buf();
        assert!(state.discover_and_store(elsewhere).await.is_none());
        state
    }

    /// No reload can start without a root, so nothing else would clear it.
    #[tokio::test]
    async fn an_internal_error_is_cleared_when_no_project_is_found_and_no_reload_can_start() {
        let state = outside_after_a_panic(false).await;
        assert_eq!(*state.last_load_error.lock().await, None);
        assert_eq!(
            *state.last_summary.lock().await,
            Some(check_summary::no_project())
        );
    }

    // @spec CORE-065
    #[tokio::test]
    async fn a_request_outside_the_project_keeps_an_internal_error_a_reload_can_clear() {
        let state = outside_after_a_panic(true).await;
        assert!(state.last_load_error.lock().await.is_some());
        assert_eq!(
            *state.last_summary.lock().await,
            Some(check_summary::internal_error())
        );
    }

    static ONE_PANIC_LOADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    fn one_panic(start: &Path, base_cache: &StdMutex<BaseCache>) -> Load {
        let calls = ONE_PANIC_LOADS.fetch_add(1, Ordering::SeqCst);
        assert!(calls > 0, "a defect in the first load");
        load(start, base_cache)
    }

    /// `LspBuffers.tla`, `LastPublishOpen`: the discovery that then succeeds
    /// finds a clean project, whose findings equal the stored ones.
    // @spec CORE-071
    #[tokio::test]
    async fn a_buffer_opened_in_a_discovery_that_panicked_is_checked_once_the_project_loads() {
        let h = Harness::start_with(one_panic).await;
        std::fs::create_dir_all(h.repo.root.join("src")).unwrap();
        let _ = h
            .state
            .store
            .upsert(h.uri.as_str(), UNKNOWN_CITATION.into(), 1);
        h.state.publish_diagnostics_for(h.uri.clone()).await;
        assert!(h.state.repo.read().await.is_none());

        let other = h.repo.root.join("src/y.rs");
        std::fs::write(&other, "").unwrap();
        let other = Url::from_file_path(other).unwrap();
        assert!(h.state.get_repo(&other).await.is_some());

        let published = eventually(async || h.publishes().last() == Some(&(Some(1), 1))).await;
        assert!(published, "{:?}", h.publishes());
    }

    // @spec CORE-071
    #[tokio::test]
    async fn a_buffer_opened_before_the_project_existed_is_checked_once_it_loads() {
        let h = Harness::start().await;
        let index = h.repo.root.join("docs/arrows/index.yaml");
        let text = std::fs::read_to_string(&index).unwrap();
        std::fs::remove_file(&index).unwrap();
        std::fs::create_dir_all(h.repo.root.join("src")).unwrap();
        std::fs::write(h.repo.root.join("src/x.rs"), UNKNOWN_CITATION).unwrap();
        let _ = h
            .state
            .store
            .upsert(h.uri.as_str(), UNKNOWN_CITATION.into(), 1);
        h.state.publish_diagnostics_for(h.uri.clone()).await;

        std::fs::write(&index, text).unwrap();
        let generation = h.state.reload_gen.fetch_add(1, Ordering::SeqCst) + 1;
        assert_eq!(h.state.reload_now(generation).await, Reload::Skipped);
        Harness::settle().await;
        assert_eq!(h.publishes(), []);

        let other = h.repo.root.join("src/y.rs");
        std::fs::write(&other, "").unwrap();
        let other = Url::from_file_path(other).unwrap();
        assert!(h.state.get_repo(&other).await.is_some());
        let published = eventually(async || h.publishes().last() == Some(&(Some(1), 1))).await;
        assert!(published, "{:?}", h.publishes());
    }

    #[tokio::test]
    async fn requests_in_a_project_that_does_not_load_publish_the_error_once() {
        let h = Harness::start().await;
        let index = h.repo.root.join("docs/arrows/index.yaml");
        std::fs::write(&index, "schema_version: 2\narrows: [\n").unwrap();
        std::fs::create_dir_all(h.repo.root.join("src")).unwrap();
        std::fs::write(h.repo.root.join("src/x.rs"), "").unwrap();
        let index = Url::from_file_path(index).unwrap();
        let errors = || {
            let published = h.published.lock().unwrap();
            published
                .iter()
                .filter(|p| p.uri == index.as_str())
                .map(|p| p.diagnostics)
                .collect::<Vec<_>>()
        };
        assert!(h.state.get_repo(&h.uri).await.is_none());
        assert!(eventually(async || errors() == [1]).await, "{:?}", errors());
        assert!(h.state.get_repo(&h.uri).await.is_none());
        Harness::settle().await;
        assert_eq!(errors(), [1]);
    }

    static PANIC_NOW: AtomicBool = AtomicBool::new(false);

    fn panic_when_told(start: &Path, base_cache: &StdMutex<BaseCache>) -> Load {
        assert!(!PANIC_NOW.load(Ordering::SeqCst), "a defect in reloading");
        load(start, base_cache)
    }

    /// `LspBuffers.tla`, `LastPublishOpen`: a panicked reload keeps the findings,
    /// so an edit must not take the `staleness` ones away.
    // @spec CORE-072
    #[tokio::test]
    async fn an_edit_after_a_panicked_reload_keeps_the_staleness_findings() {
        let (_dir, root) = stamped_project();
        let test = root.join("tests/a.rs");
        let edited = STAMPED_TEST.replace("assert!(true)", "assert!(false)");
        std::fs::write(&test, &edited).unwrap();
        let (service, state) = state_with(panic_when_told);
        assert!(state.discover_and_store(root).await.is_some());
        let before = state.live_staleness.read().await.clone();
        assert_eq!(before.len(), 1, "{before:?}");

        PANIC_NOW.store(true, Ordering::SeqCst);
        let generation = state.reload_gen.fetch_add(1, Ordering::SeqCst) + 1;
        assert_eq!(state.reload_now(generation).await, Reload::Panicked);
        let uri = Url::from_file_path(&test).unwrap();
        let _ = state.store.upsert(uri.as_str(), edited, 1);
        state.publish_diagnostics_for(uri.clone()).await;
        assert_eq!(*state.live_staleness.read().await, before);

        close(&service, uri).await;
        assert_eq!(*state.live_staleness.read().await, before);
    }

    #[test]
    fn only_staleness_entries_are_saved_staleness() {
        let entry = |check| WorkspaceDiagnostic {
            check,
            diagnostic: Diagnostic::default(),
        };
        let stale = entry(Some(CheckId::Staleness));
        let map = WorkspaceMap::from([
            (
                PathBuf::from("a"),
                vec![entry(Some(CheckId::Coverage)), stale.clone()],
            ),
            (PathBuf::from("b"), vec![entry(Some(CheckId::Schema))]),
            (PathBuf::from("c"), vec![entry(None)]),
        ]);
        let expected = WorkspaceMap::from([(PathBuf::from("a"), vec![stale])]);
        assert_eq!(saved_staleness(&map), expected);
    }

    /// Panics while the project has a file named `panic`.
    fn live_panic_when_marked(repo: &LidRepo, docs: &[Arc<Document>]) -> WorkspaceMap {
        assert!(!repo.root.join("panic").exists(), "a defect in staleness");
        live_staleness(repo, docs)
    }

    /// A project with AUTH-001 stale on disk and AUTH-002 stamped with its
    /// test `tests/b.rs`, loaded by a server whose live staleness panics
    /// while the root has a file named `panic`.
    struct LivePanic {
        _dir: tempfile::TempDir,
        root: PathBuf,
        service: tower_lsp::LspService<LidServer>,
        state: Arc<State>,
    }

    impl LivePanic {
        async fn start() -> Self {
            let (dir, root) = stamped_project();
            std::fs::write(
                root.join(SPECS),
                "# auth\n\n- [x] **AUTH-001**: The system shall log in.\n\
                 - [x] **AUTH-002**: The system shall log out.\n",
            )
            .unwrap();
            let second = STAMPED_TEST.replace("AUTH-001", "AUTH-002");
            std::fs::write(root.join("tests/b.rs"), second).unwrap();
            let repo = lid_core::lock::LockedRepo::open(&root).unwrap();
            lid_core::stamp::stamp(&repo, None, "ok").unwrap();
            drop(repo);
            let edited = STAMPED_TEST.replace("assert!(true)", "assert!(false)");
            std::fs::write(root.join("tests/a.rs"), edited).unwrap();

            let (service, _socket) = tower_lsp::LspService::new(|client| LidServer {
                state: Arc::new(State::new(client, load, live_panic_when_marked)),
            });
            let state = Arc::clone(&service.inner().state);
            assert!(state.discover_and_store(root.clone()).await.is_some());
            Self {
                _dir: dir,
                root,
                service,
                state,
            }
        }

        fn panic(&self, on: bool) {
            let marker = self.root.join("panic");
            if on {
                std::fs::write(marker, "").unwrap();
            } else {
                std::fs::remove_file(marker).unwrap();
            }
        }

        async fn edit(&self, file: &str, text: String, version: i32) -> Url {
            let uri = Url::from_file_path(self.root.join(file)).unwrap();
            let _ = self.state.store.upsert(uri.as_str(), text, version);
            self.state.publish_diagnostics_for(uri.clone()).await;
            uri
        }

        async fn reload(&self) {
            let generation = self.state.reload_gen.fetch_add(1, Ordering::SeqCst) + 1;
            assert_eq!(self.state.reload_now(generation).await, Reload::Applied);
        }

        /// The specs with a `staleness` finding shown.
        async fn stale(&self) -> Vec<&'static str> {
            let live = self.state.live_staleness.read().await;
            let messages: Vec<&String> = (live.values().flatten())
                .map(|w| &w.diagnostic.message)
                .collect();
            ["AUTH-001", "AUTH-002"]
                .into_iter()
                .filter(|id| messages.iter().any(|m| m.contains(id)))
                .collect()
        }
    }

    const SPECS: &str = "docs/intent/auth/auth-specs.md";

    // @spec CORE-074
    #[tokio::test]
    async fn a_panicked_live_staleness_shows_the_findings_of_the_last_load() {
        let h = LivePanic::start().await;
        assert_eq!(h.stale().await, ["AUTH-001"]);
        let on_disk = std::fs::read_to_string(h.root.join("tests/a.rs")).unwrap();

        h.panic(true);
        let uri = h.edit("tests/a.rs", format!("{on_disk}\n"), 1).await;
        assert_eq!(h.stale().await, ["AUTH-001"], "after an edit");
        h.reload().await;
        assert_eq!(h.stale().await, ["AUTH-001"], "after a reload");
        close(&h.service, uri).await;
        assert_eq!(h.stale().await, ["AUTH-001"], "after a close");

        h.panic(false);
        let _ = h.edit("tests/a.rs", STAMPED_TEST.to_owned(), 2).await;
        assert!(h.stale().await.is_empty(), "after the next edit");
    }

    // @spec CORE-074
    #[tokio::test]
    async fn a_panicked_live_staleness_after_a_reload_shows_no_finding_of_an_older_load() {
        let h = LivePanic::start().await;
        let specs = h.root.join(SPECS);
        assert!(h.state.live_staleness.read().await.contains_key(&specs));
        std::fs::write(
            &specs,
            "# auth\n\n- [x] **AUTH-002**: The system shall log out.\n",
        )
        .unwrap();
        h.panic(true);
        h.reload().await;
        let live = h.state.live_staleness.read().await;
        assert_eq!(live.get(&specs), None, "{live:?}");
    }

    // @spec CORE-074
    #[tokio::test]
    async fn a_panicked_live_staleness_at_a_close_drops_the_warning_of_the_unsaved_text() {
        let h = LivePanic::start().await;
        let unsaved = STAMPED_TEST
            .replace("AUTH-001", "AUTH-002")
            .replace("assert!(true)", "assert!(false)");
        let uri = h.edit("tests/b.rs", unsaved, 1).await;
        assert_eq!(h.stale().await, ["AUTH-001", "AUTH-002"]);
        h.panic(true);
        close(&h.service, uri).await;
        assert_eq!(h.stale().await, ["AUTH-001"]);
    }

    async fn close(service: &tower_lsp::LspService<LidServer>, uri: Url) {
        use tower_lsp::lsp_types::{DidCloseTextDocumentParams, TextDocumentIdentifier};
        let text_document = TextDocumentIdentifier { uri };
        service
            .inner()
            .did_close(DidCloseTextDocumentParams { text_document })
            .await;
    }

    /// Which URIs show the findings of a file.
    #[cfg(unix)]
    mod shown_uris {
        use super::*;

        const TWICE: &str = "# auth\n\n- [ ] **AUTH-001**: The system shall log in.\n\
                             - [ ] **AUTH-001**: The system shall log in.\n";
        const ONCE: &str = "# auth\n\n- [ ] **AUTH-001**: The system shall log in.\n";
        const SPECS: &str = "docs/intent/auth/auth-specs.md";

        /// The URI and the codes of each `publishDiagnostics`, in order.
        type Publishes = Vec<(Url, Vec<String>)>;

        /// A client whose workspace root is spelled `spelled`, and what
        /// it was sent.
        struct Client {
            service: tower_lsp::LspService<LidServer>,
            state: Arc<State>,
            sent: Arc<StdMutex<Publishes>>,
        }

        impl Client {
            async fn start(spelled: &Path) -> Self {
                use futures::StreamExt;
                use tower::Service;

                let (mut service, mut socket) = tower_lsp::LspService::new(LidServer::new);
                let state = Arc::clone(&service.inner().state);
                let sent = Arc::new(StdMutex::new(Vec::new()));
                tokio::spawn({
                    let sent = Arc::clone(&sent);
                    async move {
                        while let Some(message) = socket.next().await {
                            if message.method() != "textDocument/publishDiagnostics" {
                                continue;
                            }
                            let params = message.params().unwrap();
                            let codes = params["diagnostics"].as_array().unwrap().iter();
                            sent.lock().unwrap().push((
                                Url::parse(params["uri"].as_str().unwrap()).unwrap(),
                                codes
                                    .map(|d| d["code"].as_str().unwrap_or_default().to_owned())
                                    .collect(),
                            ));
                        }
                    }
                });
                std::future::poll_fn(|cx| service.poll_ready(cx))
                    .await
                    .unwrap();
                let root = Url::from_file_path(spelled).unwrap();
                let initialize = tower_lsp::jsonrpc::Request::build("initialize")
                    .params(serde_json::json!({ "capabilities": {}, "rootUri": root }))
                    .id(1)
                    .finish();
                service.call(initialize).await.unwrap();
                let found = state.discover_and_store(spelled.to_path_buf()).await;
                assert!(found.is_some());
                Self {
                    service,
                    state,
                    sent,
                }
            }

            /// Open or change the document `uri`.
            async fn edit(&self, uri: &Url, text: &str) {
                let _ = (self.state.store).upsert(uri.as_str(), text.to_owned(), 1);
                self.state.publish_diagnostics_for(uri.clone()).await;
            }

            async fn close(&self, uri: &Url) {
                close(&self.service, uri.clone()).await;
            }

            async fn reload(&self) {
                let generation = self.state.reload_gen.fetch_add(1, Ordering::SeqCst) + 1;
                assert_eq!(self.state.reload_now(generation).await, Reload::Applied);
            }

            async fn sent(&self) -> Publishes {
                Harness::settle().await;
                self.sent.lock().unwrap().clone()
            }

            /// The URIs whose last publish has the finding `code`.
            async fn showing(&self, code: &str) -> Vec<Url> {
                let last: BTreeMap<Url, Vec<String>> = self.sent().await.into_iter().collect();
                last.into_iter()
                    .filter(|(_, codes)| codes.iter().any(|c| c == code))
                    .map(|(uri, _)| uri)
                    .collect()
            }

            /// As [`Self::showing`], for a client that takes URIs that differ
            /// only in escaping as one.
            async fn showing_decoded(&self, code: &str) -> Vec<PathBuf> {
                let last: BTreeMap<PathBuf, Vec<String>> = (self.sent().await.into_iter())
                    .map(|(uri, codes)| (uri.to_file_path().unwrap(), codes))
                    .collect();
                last.into_iter()
                    .filter(|(_, codes)| codes.iter().any(|c| c == code))
                    .map(|(path, _)| path)
                    .collect()
            }
        }

        /// A project whose spec file is `text`, and a link to its root.
        fn linked_project(text: &str) -> (tempfile::TempDir, PathBuf, PathBuf) {
            let (dir, root) = stamped_project();
            std::fs::write(root.join(SPECS), text).unwrap();
            let link = root.join("link-to-the-root");
            std::os::unix::fs::symlink(&root, &link).unwrap();
            (dir, root, link)
        }

        fn uri(root: &Path, file: &str) -> Url {
            Url::from_file_path(root.join(file)).unwrap()
        }

        const FORMAT: &str = "spec-id-format";

        // @spec XS-029
        #[tokio::test]
        async fn a_file_opened_by_another_path_shows_its_findings_there_until_it_is_closed() {
            let (_dir, root, link) = linked_project(TWICE);
            let (closed, open) = (uri(&link, SPECS), uri(&root, SPECS));
            let c = Client::start(&link).await;
            assert_eq!(
                c.showing(FORMAT).await,
                std::slice::from_ref(&closed),
                "at the start"
            );
            c.edit(&open, TWICE).await;
            assert_eq!(c.showing(FORMAT).await, std::slice::from_ref(&open), "open");
            c.reload().await;
            assert_eq!(
                c.showing(FORMAT).await,
                std::slice::from_ref(&open),
                "reloaded"
            );
            c.close(&open).await;
            assert_eq!(c.showing(FORMAT).await, [closed], "closed");
        }

        // @spec XS-029
        #[tokio::test]
        async fn a_finding_corrected_in_a_file_opened_by_another_path_is_gone() {
            let (_dir, root, link) = linked_project(TWICE);
            let open = uri(&root, SPECS);
            let c = Client::start(&link).await;
            c.edit(&open, TWICE).await;
            c.edit(&open, ONCE).await;
            std::fs::write(root.join(SPECS), ONCE).unwrap();
            c.reload().await;
            assert!(c.showing(FORMAT).await.is_empty(), "saved");
            c.close(&open).await;
            assert!(c.showing(FORMAT).await.is_empty(), "closed");
        }

        // @spec XS-029
        #[tokio::test]
        async fn a_file_open_under_two_uris_shows_its_findings_under_both() {
            let (_dir, root, link) = linked_project(TWICE);
            let uris = [uri(&link, SPECS), uri(&root, SPECS)];
            for (first, other) in [(0, 1), (1, 0)] {
                let c = Client::start(&link).await;
                for uri in &uris {
                    c.edit(uri, TWICE).await;
                }
                assert_eq!(c.showing(FORMAT).await.len(), 2);
                c.reload().await;
                assert_eq!(c.showing(FORMAT).await.len(), 2, "reloaded");
                c.close(&uris[first]).await;
                assert_eq!(c.showing(FORMAT).await, [uris[other].clone()]);
                c.close(&uris[other]).await;
                assert_eq!(c.showing(FORMAT).await, [uris[0].clone()]);
            }
        }

        /// A project whose root has an `@`, which a client may escape.
        fn escaped_project() -> (tempfile::TempDir, PathBuf) {
            let (dir, project) = stamped_project();
            std::fs::write(project.join(SPECS), TWICE).unwrap();
            let root = project.join("li@nk");
            std::fs::create_dir(&root).unwrap();
            std::fs::rename(project.join("docs"), root.join("docs")).unwrap();
            (dir, root)
        }

        fn escaped(uri: &Url) -> Url {
            Url::parse(&uri.as_str().replace("li@nk", "li%40nk")).unwrap()
        }

        /// A client may take the two URIs as one, so the one that is left is
        /// cleared before the findings are published under the other.
        // @spec XS-029
        #[tokio::test]
        async fn uris_that_differ_only_in_escaping_show_a_finding_once() {
            let (_dir, root) = escaped_project();
            let closed = uri(&root, SPECS);
            let open = escaped(&closed);
            assert_ne!(open, closed);
            let path = root.join(SPECS);
            let c = Client::start(&root).await;
            assert_eq!(
                c.showing(FORMAT).await,
                std::slice::from_ref(&closed),
                "at the start"
            );
            c.edit(&open, TWICE).await;
            assert_eq!(c.showing(FORMAT).await, std::slice::from_ref(&open), "open");
            assert_eq!(
                c.showing_decoded(FORMAT).await,
                std::slice::from_ref(&path),
                "open"
            );
            c.reload().await;
            assert_eq!(
                c.showing(FORMAT).await,
                std::slice::from_ref(&open),
                "reloaded"
            );
            assert_eq!(
                c.showing_decoded(FORMAT).await,
                std::slice::from_ref(&path),
                "reloaded"
            );
            c.close(&open).await;
            assert_eq!(c.showing(FORMAT).await, [closed], "closed");
            assert_eq!(c.showing_decoded(FORMAT).await, [path], "closed");
        }

        /// The document is in the store, and a reload comes before its publish.
        // @spec XS-029
        #[tokio::test]
        async fn a_reload_clears_the_uri_a_finding_leaves_first() {
            let (_dir, root) = escaped_project();
            let open = escaped(&uri(&root, SPECS));
            let c = Client::start(&root).await;
            let _ = (c.state.store).upsert(open.as_str(), TWICE.to_owned(), 1);
            c.reload().await;
            assert_eq!(c.showing(FORMAT).await, [open]);
            assert_eq!(c.showing_decoded(FORMAT).await, [root.join(SPECS)]);
        }

        /// The text of the spec file that `stamped_project` stamps.
        const STAMPED: &str = "# auth\n\n- [x] **AUTH-001**: The system shall log in.\n";
        const CHANGED: &str = "# auth\n\n- [x] **AUTH-001**: The system shall log out.\n";

        // @spec XS-032
        #[tokio::test]
        async fn an_edit_under_either_uri_shows_staleness_under_both() {
            let (_dir, root, link) = linked_project(STAMPED);
            let uris = [uri(&link, SPECS), uri(&root, SPECS)];
            let c = Client::start(&link).await;
            for uri in &uris {
                c.edit(uri, STAMPED).await;
            }
            for uri in &uris {
                c.edit(uri, CHANGED).await;
                assert_eq!(c.showing("staleness").await.len(), 2, "edited {uri}");
                c.edit(uri, STAMPED).await;
                assert_eq!(c.showing("staleness").await, [], "undone {uri}");
            }
        }

        // @spec XS-032
        #[tokio::test]
        async fn a_change_in_the_test_shows_staleness_under_both_uris_of_the_spec_file() {
            let (_dir, root, link) = linked_project(STAMPED);
            let c = Client::start(&link).await;
            for root in [&link, &root] {
                c.edit(&uri(root, SPECS), STAMPED).await;
            }
            let test = uri(&link, "tests/a.rs");
            c.edit(&test, &STAMPED_TEST.replace("true", "false")).await;
            assert_eq!(c.showing("staleness").await.len(), 2, "edited");
            c.close(&test).await;
            assert_eq!(c.showing("staleness").await, [], "closed");
        }

        // @spec XS-032
        #[tokio::test]
        async fn closing_the_changed_document_clears_the_warning_under_the_other_uri() {
            let (_dir, root, link) = linked_project(STAMPED);
            let uris = [uri(&link, SPECS), uri(&root, SPECS)];
            for (changed, other) in [(0, 1), (1, 0)] {
                let c = Client::start(&link).await;
                c.edit(&uris[other], STAMPED).await;
                c.edit(&uris[changed], CHANGED).await;
                assert_eq!(c.showing("staleness").await.len(), 2);
                c.close(&uris[changed]).await;
                assert_eq!(c.showing("staleness").await, []);
            }
        }

        /// The text that counts for the spec file open as `docs`, whatever
        /// their order.
        fn counting_text(repo: &LidRepo, docs: &[(&Url, &str)]) -> Option<String> {
            let store = DocStore::new();
            for (uri, text) in docs {
                let _ = store.upsert(uri.as_str(), (*text).to_owned(), 1);
            }
            let mut docs = store.snapshot_all();
            let one = buffers_by_path(repo, &docs);
            docs.reverse();
            assert_eq!(buffers_by_path(repo, &docs), one);
            one.get(&repo.root.join(SPECS)).cloned()
        }

        // @spec XS-032
        #[test]
        fn one_buffer_of_a_file_open_under_two_uris_counts() {
            let (_dir, root, link) = linked_project(STAMPED);
            let repo = LidRepo::discover(&root).unwrap();
            let (first, second) = (uri(&root, SPECS), uri(&link, SPECS));
            assert!(first < second);
            let text = |docs: &[(&Url, &str)]| counting_text(&repo, docs);
            let both = [(&first, "a"), (&second, "b")];
            assert_eq!(text(&both).as_deref(), Some("a"), "both changed");
            let one = [(&first, STAMPED), (&second, "b")];
            assert_eq!(text(&one).as_deref(), Some("b"), "one changed");
            let old = Url::parse(&first.as_str().replace("file:", "git:")).unwrap();
            assert_eq!(text(&[(&old, "old")]), None, "an old revision");
            assert_eq!(
                text(&[(&old, "old"), (&second, STAMPED)]).as_deref(),
                Some(STAMPED)
            );
            std::fs::remove_file(root.join(SPECS)).unwrap();
            assert_eq!(text(&both).as_deref(), Some("a"), "not on disk");
            let one = [(&first, STAMPED), (&second, "b")];
            assert_eq!(text(&one).as_deref(), Some(STAMPED), "not on disk");
        }

        #[tokio::test]
        async fn an_edit_sends_one_publish_when_the_other_uri_shows_nothing() {
            let (_dir, root, link) = linked_project(ONCE);
            let open = uri(&root, SPECS);
            let c = Client::start(&link).await;
            c.edit(&open, ONCE).await;
            let before = c.sent().await.len();
            c.edit(&open, TWICE).await;
            let sent = c.sent().await;
            let uris: Vec<&Url> = sent[before..].iter().map(|(uri, _)| uri).collect();
            assert_eq!(uris, [&open]);
        }

        // @spec XS-029
        #[tokio::test]
        async fn an_old_revision_does_not_count_as_the_open_file() {
            let (_dir, _root, link) = linked_project(TWICE);
            let file = uri(&link, SPECS);
            let old = Url::parse(&file.as_str().replace("file:", "git:")).unwrap();
            let c = Client::start(&link).await;
            c.edit(&old, ONCE).await;
            assert_eq!(c.showing(FORMAT).await, std::slice::from_ref(&file), "open");
            c.reload().await;
            assert_eq!(
                c.showing(FORMAT).await,
                std::slice::from_ref(&file),
                "reloaded"
            );
            c.edit(&file, TWICE).await;
            c.close(&file).await;
            assert_eq!(
                c.showing(FORMAT).await,
                std::slice::from_ref(&file),
                "file closed"
            );
            c.close(&old).await;
            assert_eq!(c.showing(FORMAT).await, [file], "closed");
        }
    }

    /// Panics while the project has a file named `panic`.
    fn panic_when_marked(start: &Path, base_cache: &StdMutex<BaseCache>) -> Load {
        assert!(!start.join("panic").exists(), "a defect in reloading");
        load(start, base_cache)
    }

    /// The stored findings are the load error, whatever the last reload did.
    // @spec CORE-072
    #[tokio::test]
    async fn an_edit_after_a_failed_and_a_panicked_reload_shows_only_the_load_error() {
        let (_dir, root) = stamped_project();
        let test = root.join("tests/a.rs");
        let edited = STAMPED_TEST.replace("assert!(true)", "assert!(false)");
        std::fs::write(&test, &edited).unwrap();
        let (service, state) = state_with(panic_when_marked);
        assert!(state.discover_and_store(root.clone()).await.is_some());
        assert_eq!(state.live_staleness.read().await.len(), 1);

        let index = root.join("docs/arrows/index.yaml");
        std::fs::write(&index, "schema_version: 2\narrows: [\n").unwrap();
        let generation = state.reload_gen.fetch_add(1, Ordering::SeqCst) + 1;
        assert_eq!(state.reload_now(generation).await, Reload::Applied);
        let error = state.workspace_diags.read().await.clone();
        assert!(error[&index].iter().all(|d| d.check.is_none()));
        std::fs::write(root.join("panic"), "").unwrap();
        let generation = state.reload_gen.fetch_add(1, Ordering::SeqCst) + 1;
        assert_eq!(state.reload_now(generation).await, Reload::Panicked);

        let uri = Url::from_file_path(&test).unwrap();
        let _ = state.store.upsert(uri.as_str(), edited, 1);
        state.publish_diagnostics_for(uri.clone()).await;
        assert!(state.live_staleness.read().await.is_empty());
        close(&service, uri).await;
        assert!(state.live_staleness.read().await.is_empty());
        assert_eq!(*state.workspace_diags.read().await, error);
    }

    static BASELINE_LOADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    fn counted_load(start: &Path, base_cache: &StdMutex<BaseCache>) -> Load {
        let loaded = load(start, base_cache);
        BASELINE_LOADS.fetch_add(1, Ordering::SeqCst);
        loaded
    }

    /// The event is judged by the stored snapshot, whose settings do not
    /// name the baseline yet.
    // @spec XS-020
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_baseline_written_while_the_reload_that_names_it_waits_is_read() {
        use tower_lsp::lsp_types::{DidChangeWatchedFilesParams, FileChangeType, FileEvent};
        let (_dir, root) = stamped_project();
        let index = root.join("docs/arrows/index.yaml");
        let baseline = root.join(".lid-baseline.json");
        let (service, state) = state_with(counted_load);
        assert!(state.discover_and_store(root).await.is_some());

        let text = std::fs::read_to_string(&index).unwrap();
        std::fs::write(
            &index,
            format!("{text}settings:\n  baseline: .lid-baseline.json\n"),
        )
        .unwrap();
        let publishing = state.publish_lock.lock().await;
        let generation = state.reload_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let reload = tokio::spawn({
            let state = Arc::clone(&state);
            async move { state.reload_now(generation).await }
        });
        assert!(eventually(async || BASELINE_LOADS.load(Ordering::SeqCst) == 2).await);
        std::fs::write(&baseline, "{\"version\": 1, \"findings\": []}\n").unwrap();
        service
            .inner()
            .did_change_watched_files(DidChangeWatchedFilesParams {
                changes: vec![FileEvent {
                    uri: Url::from_file_path(&baseline).unwrap(),
                    typ: FileChangeType::CREATED,
                }],
            })
            .await;
        drop(publishing);
        reload.await.unwrap();

        let read_again = eventually(async || BASELINE_LOADS.load(Ordering::SeqCst) == 3).await;
        assert!(read_again, "the baseline was never read");
        let applied =
            eventually(async || !state.workspace_diags.read().await.contains_key(&index)).await;
        assert!(applied, "the reload was not applied");
        // It names the same baseline, so it requested no other.
        let requested = state.reload_gen.load(Ordering::SeqCst);
        assert_eq!(requested, generation + 1);
    }

    /// Reload `state` at once; the generations requested by then.
    async fn reload_at_once(state: &Arc<State>) -> u64 {
        let generation = state.reload_gen.fetch_add(1, Ordering::SeqCst) + 1;
        assert_eq!(state.reload_now(generation).await, Reload::Applied);
        state.reload_gen.load(Ordering::SeqCst)
    }

    #[tokio::test]
    async fn a_reload_requests_another_only_when_the_baseline_moved() {
        let (_dir, root) = stamped_project();
        let index = root.join("docs/arrows/index.yaml");
        let text = std::fs::read_to_string(&index).unwrap();
        let named = |name: &str| format!("{text}settings:\n  baseline: {name}\n");
        std::fs::write(&index, named("a.json")).unwrap();
        let (_service, state) = state_with(load);
        // Replaces no snapshot, so no event was judged by an older baseline.
        state.workspace_root.set(root).unwrap();
        assert_eq!(reload_at_once(&state).await, 1);

        assert_eq!(reload_at_once(&state).await, 2);

        std::fs::write(&index, "schema_version: 2\narrows: [\n").unwrap();
        assert_eq!(reload_at_once(&state).await, 3);

        // The snapshot from before the failed load judged the events.
        std::fs::write(&index, named("b.json")).unwrap();
        assert_eq!(reload_at_once(&state).await, 5);
    }

    #[tokio::test]
    async fn build_output_written_during_a_reload_does_not_restart_it() {
        use tower_lsp::lsp_types::{DidChangeWatchedFilesParams, FileChangeType, FileEvent};
        let (_dir, root) = stamped_project();
        // `.gitignore` applies only inside a git repository.
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join(".gitignore"), "target/\n").unwrap();
        let (service, state) = state_with(load);
        assert!(state.discover_and_store(root.clone()).await.is_some());

        let publishing = state.publish_lock.lock().await;
        let generation = state.reload_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let reload = tokio::spawn({
            let state = Arc::clone(&state);
            async move { state.reload_now(generation).await }
        });
        service
            .inner()
            .did_change_watched_files(DidChangeWatchedFilesParams {
                changes: vec![FileEvent {
                    uri: Url::from_file_path(root.join("target/x.json")).unwrap(),
                    typ: FileChangeType::CREATED,
                }],
            })
            .await;
        assert_eq!(state.reload_gen.load(Ordering::SeqCst), generation);
        drop(publishing);
        assert_eq!(reload.await.unwrap(), Reload::Applied);
    }

    static RELEASE_STARTUP_LOAD: AtomicBool = AtomicBool::new(false);

    fn slow_startup_load(start: &Path, base_cache: &StdMutex<BaseCache>) -> Load {
        while !RELEASE_STARTUP_LOAD.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(1));
        }
        load(start, base_cache)
    }

    /// A change on disk during the first load sends no event unless the
    /// files are watched by then.
    // @spec XS-021
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_files_are_watched_while_the_first_load_runs() {
        use futures::StreamExt;
        let (_dir, root) = stamped_project();
        let (mut service, mut socket) =
            tower_lsp::LspService::new(|client| LidServer::with_loader(client, slow_startup_load));
        let watching = Arc::new(AtomicBool::new(false));
        tokio::spawn({
            let watching = Arc::clone(&watching);
            async move {
                while let Some(message) = socket.next().await {
                    if message.method() == "client/registerCapability" {
                        watching.store(true, Ordering::SeqCst);
                    }
                }
            }
        });
        let request = |method: &'static str, params| {
            tower_lsp::jsonrpc::Request::build(method).params(params)
        };
        let uri = Url::from_file_path(&root).unwrap();
        let initialize = request(
            "initialize",
            serde_json::json!({"capabilities": {}, "rootUri": uri}),
        );
        tower::Service::call(&mut service, initialize.id(1).finish())
            .await
            .unwrap();
        let initialized = request("initialized", serde_json::json!({})).finish();
        let first_load = tokio::spawn(tower::Service::call(&mut service, initialized));

        let early = eventually(async || watching.load(Ordering::SeqCst)).await;
        RELEASE_STARTUP_LOAD.store(true, Ordering::SeqCst);
        first_load.await.unwrap().unwrap();
        assert!(eventually(async || watching.load(Ordering::SeqCst)).await);
        assert!(early, "not watched until the first load was done");
    }

    /// Files that change on disk around the first load, and a client that
    /// answers the requests to watch them.
    mod startup {
        use std::collections::HashMap;

        use futures::{SinkExt, StreamExt};
        use tower::Service;
        use tower_lsp::jsonrpc::{self, Request, Response};
        use tower_lsp::lsp_types::{FileChangeType, FileEvent};

        use super::*;

        /// How often each project was loaded.
        static LOADS: StdMutex<Option<HashMap<PathBuf, usize>>> = StdMutex::new(None);

        fn loads(root: &Path) -> usize {
            let loads = LOADS.lock().unwrap();
            loads
                .as_ref()
                .map_or(0, |l| l.get(root).copied().unwrap_or(0))
        }

        /// [`load`], once the project has no file named `hold`. After its
        /// first load a file named `next-specs` replaces its spec file.
        fn held_load(start: &Path, base_cache: &StdMutex<BaseCache>) -> Load {
            let root = std::fs::canonicalize(start).unwrap();
            let first = {
                let mut loads = LOADS.lock().unwrap();
                let count = loads
                    .get_or_insert_default()
                    .entry(root.clone())
                    .or_default();
                *count += 1;
                *count == 1
            };
            for _ in 0..10_000 {
                if !root.join("hold").exists() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            let loaded = load(start, base_cache);
            if first && root.join("next-specs").exists() {
                let specs = root.join("docs/intent/auth/auth-specs.md");
                std::fs::rename(root.join("next-specs"), specs).unwrap();
            }
            loaded
        }

        struct Client {
            service: tower_lsp::LspService<LidServer>,
            state: Arc<State>,
            /// `initialized`, which loads the project.
            first_load: tokio::task::JoinHandle<()>,
        }

        impl Client {
            /// Start the server on `root` for a client that `accepts` the
            /// requests to watch files, or answers them with an error.
            async fn start(root: &Path, accepts: bool) -> Self {
                let (mut service, socket) =
                    tower_lsp::LspService::new(|client| LidServer::with_loader(client, held_load));
                let state = Arc::clone(&service.inner().state);
                let (mut requests, mut answers) = socket.split();
                tokio::spawn(async move {
                    while let Some(request) = requests.next().await {
                        let Some(id) = request.id().cloned() else {
                            continue;
                        };
                        let answer = if accepts {
                            Response::from_ok(id, serde_json::Value::Null)
                        } else {
                            Response::from_error(id, jsonrpc::Error::method_not_found())
                        };
                        answers.send(answer).await.unwrap();
                    }
                });
                let uri = Url::from_file_path(root).unwrap();
                let initialize = Request::build("initialize")
                    .params(serde_json::json!({"capabilities": {}, "rootUri": uri}))
                    .id(1);
                service.call(initialize.finish()).await.unwrap();
                let initialized = Request::build("initialized").params(serde_json::json!({}));
                let first_load = service.call(initialized.finish());
                Self {
                    first_load: tokio::spawn(async move {
                        first_load.await.unwrap();
                    }),
                    service,
                    state,
                }
            }

            /// Report `path` as changed. The handler must not wait for a load.
            async fn changed(&self, path: PathBuf) {
                changed(&self.service, path).await;
            }
        }

        async fn changed(service: &tower_lsp::LspService<LidServer>, path: PathBuf) {
            let event = FileEvent {
                uri: Url::from_file_path(path).unwrap(),
                typ: FileChangeType::CHANGED,
            };
            let handled = service
                .inner()
                .did_change_watched_files(DidChangeWatchedFilesParams {
                    changes: vec![event],
                });
            tokio::time::timeout(Duration::from_secs(5), handled)
                .await
                .unwrap();
        }

        /// Whether the project is loaded `count` times and then no more.
        async fn loaded_times(root: &Path, count: usize) -> bool {
            let reached = eventually(async || loads(root) >= count).await;
            tokio::time::sleep(RELOAD_DEBOUNCE * 2).await;
            reached && loads(root) == count
        }

        fn ignore_target(root: &Path) {
            // `.gitignore` applies only inside a git repository.
            std::fs::create_dir_all(root.join(".git")).unwrap();
            std::fs::write(root.join(".gitignore"), "target/\n").unwrap();
        }

        // @spec XS-021
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn a_change_the_first_load_missed_is_read_once_the_files_are_watched() {
            let (_dir, root) = stamped_project();
            let specs = "# auth\n\n- [x] **AUTH-001**: The system shall log in.\n\
                         - [x] **AUTH-002**: The system shall log out.\n";
            std::fs::write(root.join("next-specs"), specs).unwrap();
            let client = Client::start(&root, true).await;

            let read = eventually(async || {
                let published = client.state.workspace_diags.read().await;
                let mut findings = published.values().flatten();
                findings.any(|f| f.diagnostic.message.contains("AUTH-002"))
            })
            .await;
            assert!(read, "the change was never read");
            assert!(loaded_times(&root, 2).await, "{}", loads(&root));
        }

        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn a_client_that_cannot_watch_files_gets_the_project_from_one_load() {
            let (_dir, root) = stamped_project();
            let client = Client::start(&root, false).await;
            client.first_load.await.unwrap();
            assert!(client.state.repo.read().await.is_some());
            assert!(loaded_times(&root, 1).await, "{}", loads(&root));
        }

        // @spec XS-021
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn a_change_during_the_first_load_reloads_the_project_after_it() {
            let (_dir, root) = stamped_project();
            ignore_target(&root);
            std::fs::write(root.join("hold"), "").unwrap();
            let client = Client::start(&root, false).await;
            let loading = eventually(async || loads(&root) == 1).await;
            client.changed(root.join("target/x.json")).await;
            client.changed(root.join("tests/a.rs")).await;
            tokio::time::sleep(Duration::from_millis(50)).await;
            let requested = client.state.reload_gen.load(Ordering::SeqCst);
            std::fs::remove_file(root.join("hold")).unwrap();
            client.first_load.await.unwrap();

            assert!(loading);
            assert_eq!(requested, 0, "the first load was superseded");
            assert!(client.state.repo.read().await.is_some());
            assert!(loaded_times(&root, 2).await, "{}", loads(&root));
        }

        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn build_output_during_the_first_load_reloads_nothing() {
            let (_dir, root) = stamped_project();
            ignore_target(&root);
            std::fs::write(root.join("hold"), "").unwrap();
            let client = Client::start(&root, false).await;
            let loading = eventually(async || loads(&root) == 1).await;
            client.changed(root.join("target/x.json")).await;
            std::fs::remove_file(root.join("hold")).unwrap();
            client.first_load.await.unwrap();

            assert!(loading);
            assert!(client.state.repo.read().await.is_some());
            assert!(loaded_times(&root, 1).await, "{}", loads(&root));
        }

        /// A report written after the load that names it, but before the
        /// client watches it, sends no event.
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn newly_watched_results_are_read_once_more() {
            let (_dir, root) = stamped_project();
            let client = Client::start(&root, true).await;
            client.first_load.await.unwrap();
            assert!(loaded_times(&root, 2).await, "{}", loads(&root));

            let index = root.join("docs/arrows/index.yaml");
            let text = std::fs::read_to_string(&index).unwrap();
            let settings = "settings:\n  results: [target/surefire/*.xml]\n";
            std::fs::write(&index, format!("{text}{settings}")).unwrap();
            reload_at_once(&client.state).await;
            assert!(loaded_times(&root, 4).await, "{}", loads(&root));

            reload_at_once(&client.state).await;
            assert!(loaded_times(&root, 5).await, "{}", loads(&root));
        }

        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn a_change_after_a_cancelled_discovery_loads_the_project() {
            let (_dir, root) = stamped_project();
            std::fs::write(root.join("hold"), "").unwrap();
            let (service, state) = state_with(held_load);
            state.workspace_root.set(root.clone()).unwrap();
            let discovery = tokio::spawn({
                let (state, root) = (Arc::clone(&state), root.clone());
                async move { state.discover_and_store(root).await }
            });
            let loading = eventually(async || loads(&root) == 1).await;
            discovery.abort();
            let cancelled = discovery.await.is_err_and(|e| e.is_cancelled());
            std::fs::remove_file(root.join("hold")).unwrap();

            assert!(loading && cancelled);
            changed(&service, root.join("tests/a.rs")).await;
            let loaded = eventually(async || state.repo.read().await.is_some()).await;
            assert!(loaded, "the change was never read");
        }
    }
}
