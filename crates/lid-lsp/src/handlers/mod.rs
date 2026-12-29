//! LSP request handlers.
//!
//! Each submodule is a pure function from `(LidRepo, document text,
//! cursor position)` to an LSP response value. The `LanguageServer`
//! impl in `crate::server` is a thin async wrapper that fetches the
//! state, calls into one of these, and serialises the result.
//!
//! Keeping the logic pure lets us unit-test every handler against a
//! programmatically-constructed `LidRepo` without any LSP plumbing.
//!
//! Positions are UTF-16 columns at the LSP boundary and byte offsets
//! inside `lid-core`; handlers convert only through [`position`].

pub mod check_summary;
pub mod code_action;
pub mod code_lens;
pub mod completion;
pub(crate) mod current;
pub mod definition;
pub mod diagnostics;
pub mod document_link;
pub mod document_symbol;
pub(crate) mod files;
pub mod hover;
#[cfg(test)]
mod json_citations;
pub mod position;
pub mod references;
mod reliance;
pub mod rename;
pub mod segment;
pub mod semantic_tokens;
pub mod workspace_diagnostics;
pub mod workspace_symbol;
