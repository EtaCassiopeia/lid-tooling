//! The LSP server type.
//!
//! `LidServer` implements [`tower_lsp::LanguageServer`]. State that
//! the handlers consult (the [`DocStore`] and the live-reloadable
//! [`LidRepo`]) lives on the server itself so the impl methods stay
//! short and the unit-testable logic sits in `crate::handlers`.
//!
//! ## Live reload
//!
//! The repo is initially discovered on the first request, then kept in
//! an `Arc` inside an `RwLock` so it can be atomically swapped on
//! reload without blocking in-flight handlers. Two events trigger a
//! reload:
//!
//! * **`didSave`** — the editor tells us it flushed a buffer to disk;
//!   we re-read the whole repo so that spec-file and source-file
//!   changes both land immediately.
//! * **`workspace/didChangeWatchedFiles`** — the LSP client notifies
//!   us of on-disk changes made outside the editor (e.g. an AI agent
//!   writing spec files or a `git checkout`). We register watchers in
//!   `initialized` for `**/*.md`, `**/index.yaml`, and common source
//!   extensions.
//!
//! Reload errors (e.g. a file that is half-written while the user is
//! still typing) are swallowed — the previous good repo is kept and a
//! warning is logged. This makes the server resilient to transient
//! filesystem states without surfacing spurious error messages.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use lid_core::{DocStore, LidRepo};
use tokio::sync::{OnceCell, RwLock};
use tower_lsp::lsp_types::{
    CodeActionKind, CodeActionOptions, CodeActionParams, CodeActionProviderCapability,
    CodeActionResponse, CodeLens, CodeLensOptions, CodeLensParams, CompletionOptions,
    CompletionParams, CompletionResponse, DidChangeTextDocumentParams, DidChangeWatchedFilesParams,
    DidChangeWatchedFilesRegistrationOptions, DidCloseTextDocumentParams,
    DidOpenTextDocumentParams, DidSaveTextDocumentParams, DocumentLink, DocumentLinkOptions,
    DocumentLinkParams, DocumentSymbolParams, DocumentSymbolResponse, FileSystemWatcher,
    GlobPattern, GotoDefinitionParams, GotoDefinitionResponse, Hover, HoverParams,
    HoverProviderCapability, InitializeParams, InitializeResult, InitializedParams, Location,
    MessageType, OneOf, PrepareRenameResponse, ReferenceParams, Registration, RenameOptions,
    RenameParams, SemanticTokensFullOptions, SemanticTokensOptions, SemanticTokensParams,
    SemanticTokensRangeParams, SemanticTokensRangeResult, SemanticTokensResult,
    SemanticTokensServerCapabilities, ServerCapabilities, ServerInfo, SymbolInformation,
    TextDocumentPositionParams, TextDocumentSyncCapability, TextDocumentSyncKind, Url,
    WorkDoneProgressOptions, WorkspaceEdit, WorkspaceSymbolParams,
};
use tower_lsp::{Client, LanguageServer, jsonrpc::Result};

use crate::handlers;

fn is_spec_buffer(uri: &Url) -> bool {
    uri.path().ends_with("-specs.md")
}

/// `docs/arrows/index.yaml`. `IntelliJ` maps every `index.yaml` (and every
/// YAML file) to the server, so the path decides, not the file name.
fn is_index_buffer(uri: &Url) -> bool {
    uri.path().ends_with("/docs/arrows/index.yaml")
}

/// An arrow doc: a Markdown file under `docs/arrows/`.
fn is_arrow_doc_buffer(uri: &Url) -> bool {
    let path = uri.path();
    std::path::Path::new(path)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("md"))
        && path.contains("/docs/arrows/")
}

#[derive(Debug)]
pub struct LidServer {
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
    /// Whether the client accepts `workspace/codeLens/refresh`, from `initialize`.
    code_lens_refresh: AtomicBool,
}

impl LidServer {
    pub(crate) fn new(client: Client) -> Self {
        Self {
            client,
            store: DocStore::new(),
            repo: RwLock::new(None),
            repo_root: OnceCell::new(),
            snippet_support: AtomicBool::new(false),
            code_lens_refresh: AtomicBool::new(false),
        }
    }

    // ── Repo access ────────────────────────────────────────────────────────────

    /// Return the current repo snapshot (cheap `Arc` clone). If no repo
    /// has been discovered yet, attempt discovery using `hint` as the
    /// starting path. Returns `None` when the URI is not a file path or
    /// no LID repo exists above it.
    async fn get_repo(&self, hint: &Url) -> Option<Arc<LidRepo>> {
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

    /// Run `LidRepo::discover` on a blocking thread, store the result,
    /// and return it. If discovery fails the error is logged and `None`
    /// is returned without touching the existing cached repo.
    async fn discover_and_store(&self, hint: PathBuf) -> Option<Arc<LidRepo>> {
        let result = tokio::task::spawn_blocking(move || LidRepo::discover(&hint)).await;
        match result {
            Ok(Ok(repo)) => {
                tracing::info!(root = ?repo.root, "LID repo discovered");
                let _ = self
                    .repo_root
                    .get_or_init(|| async { repo.root.clone() })
                    .await;
                let arc = Arc::new(repo);
                *self.repo.write().await = Some(Arc::clone(&arc));
                Some(arc)
            }
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "LID repo discovery failed");
                None
            }
            Err(e) => {
                tracing::warn!(error = %e, "LID repo discovery task panicked");
                None
            }
        }
    }

    /// Reload the repo from the cached root. On any error the existing
    /// snapshot is preserved and a warning is emitted — this keeps the
    /// server stable while a file is being written mid-edit.
    async fn reload_repo(&self) -> Option<Arc<LidRepo>> {
        let Some(root) = self.repo_root.get().cloned() else {
            tracing::debug!("reload skipped: repo root not yet known");
            return self.repo.read().await.clone();
        };

        let result = tokio::task::spawn_blocking(move || LidRepo::discover(&root)).await;
        match result {
            Ok(Ok(new_repo)) => {
                tracing::info!(root = ?new_repo.root, "LID repo reloaded");
                let arc = Arc::new(new_repo);
                *self.repo.write().await = Some(Arc::clone(&arc));
                Some(arc)
            }
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "repo reload failed — keeping previous snapshot");
                self.repo.read().await.clone()
            }
            Err(e) => {
                tracing::warn!(error = %e, "repo reload task panicked — keeping previous snapshot");
                self.repo.read().await.clone()
            }
        }
    }

    // ── Diagnostics ────────────────────────────────────────────────────────────

    /// Compute and publish diagnostics for `uri` using `text` as the
    /// source of truth. No-ops when no LID repo is reachable.
    async fn publish_diagnostics_for(&self, uri: Url, version: Option<i32>, text: &str) {
        let Some(repo) = self.get_repo(&uri).await else {
            return;
        };
        let diagnostics = if is_spec_buffer(&uri) {
            handlers::diagnostics::diagnostics_for_spec_buffer(&repo, text)
        } else {
            handlers::diagnostics::diagnostics_for_buffer(&repo, text)
        };
        self.client
            .publish_diagnostics(uri, diagnostics, version)
            .await;
    }

    /// Re-publish diagnostics for every document currently open in the
    /// editor. Called after a repo reload so stale squiggles are
    /// refreshed without waiting for the user to re-type something.
    async fn republish_all_diagnostics(&self, repo: &LidRepo) {
        for doc in self.store.snapshot_all() {
            let Ok(uri) = Url::parse(&doc.uri) else {
                continue;
            };
            let diagnostics = if is_spec_buffer(&uri) {
                handlers::diagnostics::diagnostics_for_spec_buffer(repo, &doc.text)
            } else {
                handlers::diagnostics::diagnostics_for_buffer(repo, &doc.text)
            };
            self.client
                .publish_diagnostics(uri, diagnostics, Some(doc.version))
                .await;
        }
    }
}

impl LidServer {
    /// Ask the client to re-request code lenses after a reload: citation
    /// counts in an open spec file change when other files do. Spawned,
    /// because awaiting a server-to-client request inside a handler blocks
    /// the dispatch loop that would deliver its response.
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
}

#[tower_lsp::async_trait]
impl LanguageServer for LidServer {
    async fn initialize(&self, params: InitializeParams) -> Result<InitializeResult> {
        let snippets = params
            .capabilities
            .text_document
            .and_then(|t| t.completion)
            .and_then(|c| c.completion_item)
            .and_then(|i| i.snippet_support)
            .unwrap_or(false);
        self.snippet_support.store(snippets, Ordering::Relaxed);
        let lens_refresh = params
            .capabilities
            .workspace
            .as_ref()
            .and_then(|w| w.code_lens.as_ref())
            .and_then(|c| c.refresh_support)
            .unwrap_or(false);
        self.code_lens_refresh
            .store(lens_refresh, Ordering::Relaxed);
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
        tracing::info!("client connected, server is ready");

        // Spawn all client calls in a background task so the handler
        // returns immediately. `register_capability` sends a server→client
        // REQUEST and then awaits the response on stdin. Awaiting it inline
        // in the tower-lsp dispatch loop deadlocks: the loop can't process
        // the response because it's blocked waiting for the handler to return.
        let client = self.client.clone();
        tokio::spawn(async move {
            client
                .log_message(
                    MessageType::INFO,
                    format!("lid-lsp {} ready", env!("CARGO_PKG_VERSION")),
                )
                .await;

            let watchers = [
                "**/*.md",
                "**/index.yaml",
                "**/*.rs",
                "**/*.ts",
                "**/*.tsx",
                "**/*.js",
                "**/*.jsx",
                "**/*.py",
                "**/*.go",
                "**/*.java",
                "**/*.scala",
            ]
            .iter()
            .map(|glob| FileSystemWatcher {
                glob_pattern: GlobPattern::String((*glob).to_owned()),
                kind: None,
            })
            .collect::<Vec<_>>();

            let opts = DidChangeWatchedFilesRegistrationOptions { watchers };
            if let Ok(opts_value) = serde_json::to_value(opts) {
                let reg = Registration {
                    id: "lid-file-watcher".to_owned(),
                    method: "workspace/didChangeWatchedFiles".to_owned(),
                    register_options: Some(opts_value),
                };
                if let Err(e) = client.register_capability(vec![reg]).await {
                    tracing::warn!(error = %e, "could not register file watchers");
                }
            }
        });
    }

    // ── Text document lifecycle ─────────────────────────────────────────────

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let td = params.text_document;
        let uri = td.uri.clone();
        let version = td.version;
        let text = td.text;
        tracing::debug!(uri = %uri, version, "did_open");
        let _ = self
            .store
            .upsert(uri.as_str().to_owned(), text.clone(), version);
        self.publish_diagnostics_for(uri, Some(version), &text)
            .await;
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
        let _ = self
            .store
            .upsert(uri.as_str().to_owned(), text.clone(), version);
        // Publish diagnostics against the *current* repo without reloading —
        // the user may be mid-keystroke and the on-disk state is stale.
        self.publish_diagnostics_for(uri, Some(version), &text)
            .await;
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        let uri = params.text_document.uri.clone();
        tracing::debug!(uri = %uri, "did_close");
        let _ = self.store.remove(uri.as_str());
        self.client.publish_diagnostics(uri, Vec::new(), None).await;
    }

    /// On save: reload the repo from disk so that any changes to spec
    /// files, the index, or source `@spec` annotations are picked up
    /// immediately. If the reload fails (e.g. the file is still being
    /// written by a tool), the previous snapshot is silently kept.
    async fn did_save(&self, params: DidSaveTextDocumentParams) {
        let uri = params.text_document.uri;
        tracing::debug!(uri = %uri, "did_save");
        if let Some(repo) = self.reload_repo().await {
            self.republish_all_diagnostics(&repo).await;
            self.refresh_code_lenses();
        }
    }

    /// External file change (AI agent, git, script). Reload the repo
    /// and refresh diagnostics for every open buffer so squiggles stay
    /// accurate without the user having to touch anything.
    async fn did_change_watched_files(&self, params: DidChangeWatchedFilesParams) {
        let paths: Vec<_> = params
            .changes
            .iter()
            .filter_map(|e| e.uri.to_file_path().ok())
            .collect();
        tracing::debug!(?paths, "did_change_watched_files");
        if let Some(repo) = self.reload_repo().await {
            self.republish_all_diagnostics(&repo).await;
            self.refresh_code_lenses();
        }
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
        if is_index_buffer(&uri) {
            if let Some(h) = handlers::segment::hover_in_index(&repo, &doc.text, position) {
                return Ok(Some(h));
            }
        }
        Ok(handlers::hover::hover_at_position(
            &repo, &doc.text, position,
        ))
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
        let actions = handlers::code_action::code_actions(
            &repo,
            &self.store,
            &uri,
            &doc.text,
            &params.context.diagnostics,
        );
        Ok(Some(actions))
    }

    /// Tokens depend only on the text, so no repo is needed: highlighting
    /// keeps working while `index.yaml` fails to parse.
    async fn semantic_tokens_full(
        &self,
        params: SemanticTokensParams,
    ) -> Result<Option<SemanticTokensResult>> {
        let uri = params.text_document.uri;
        let Some(doc) = self.store.get(uri.as_str()) else {
            return Ok(None);
        };
        let tokens = handlers::semantic_tokens::full(&doc.text, is_spec_buffer(&uri));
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
        let tokens =
            handlers::semantic_tokens::range(&doc.text, is_spec_buffer(&uri), params.range);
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
        Ok(Some(if index {
            handlers::document_link::links_for_index(&repo, &doc.text)
        } else {
            handlers::document_link::links_for_arrow_doc(&repo, &doc.text)
        }))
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
        let symbols = if is_spec_buffer(&uri) {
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
        if !is_spec_buffer(&uri) {
            return Ok(None);
        }
        let Some(doc) = self.store.get(uri.as_str()) else {
            return Ok(None);
        };
        let Some(repo) = self.get_repo(&uri).await else {
            return Ok(None);
        };
        Ok(Some(handlers::code_lens::code_lenses(
            &repo, &uri, &doc.text,
        )))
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
        if is_index_buffer(&uri) {
            if let Some(loc) = handlers::segment::definition_in_index(&uri, &doc.text, position) {
                return Ok(Some(GotoDefinitionResponse::Scalar(loc)));
            }
        }
        let Some(repo) = self.get_repo(&uri).await else {
            return Ok(None);
        };
        Ok(handlers::definition::definition_at_position(
            &repo, &doc.text, position,
        ))
    }

    async fn references(&self, params: ReferenceParams) -> Result<Option<Vec<Location>>> {
        let uri = params.text_document_position.text_document.uri;
        let position = params.text_document_position.position;
        let include_declaration = params.context.include_declaration;
        let Some(doc) = self.store.get(uri.as_str()) else {
            return Ok(None);
        };
        if is_index_buffer(&uri) {
            if let Some(locs) = handlers::segment::references_in_index(
                &uri,
                &doc.text,
                position,
                include_declaration,
            ) {
                return Ok(Some(locs));
            }
        }
        let Some(repo) = self.get_repo(&uri).await else {
            return Ok(None);
        };
        Ok(handlers::references::references_at_position(
            &repo,
            &doc.text,
            position,
            include_declaration,
        ))
    }

    async fn prepare_rename(
        &self,
        params: TextDocumentPositionParams,
    ) -> Result<Option<PrepareRenameResponse>> {
        let uri = params.text_document.uri;
        let position = params.position;
        let Some(doc) = self.store.get(uri.as_str()) else {
            return Ok(None);
        };
        Ok(handlers::rename::prepare_rename_at_position(
            &doc.text, position,
        ))
    }

    async fn rename(&self, params: RenameParams) -> Result<Option<WorkspaceEdit>> {
        let uri = params.text_document_position.text_document.uri;
        let position = params.text_document_position.position;
        let new_name = params.new_name;
        let Some(doc) = self.store.get(uri.as_str()) else {
            return Ok(None);
        };
        let Some(repo) = self.get_repo(&uri).await else {
            return Ok(None);
        };
        match handlers::rename::rename_at_position(
            &repo,
            &self.store,
            &doc.text,
            position,
            &new_name,
        ) {
            Ok(edit) => Ok(Some(edit)),
            Err(e) => Err(tower_lsp::jsonrpc::Error::invalid_params(e.to_string())),
        }
    }

    async fn symbol(
        &self,
        params: WorkspaceSymbolParams,
    ) -> Result<Option<Vec<SymbolInformation>>> {
        let Some(repo) = self.repo.read().await.clone() else {
            return Ok(None);
        };
        Ok(Some(handlers::workspace_symbol::list_symbols(
            &repo,
            &params.query,
        )))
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
}
