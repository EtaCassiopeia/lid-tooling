//! Conformance harness for lid-tooling.
//!
//! - [`model`] is a reference implementation of the LID format and checks,
//!   written from `docs/project-layout.md` and `docs/checks.md`, not from
//!   lid-core's parser, so the two can be compared.
//! - [`generate`] draws whole LID projects, including adversarial segment
//!   names and near-miss spec lines.
//! - [`surfaces`] drive lid-core, `lidc`, `lid-mcp` and `lid-lsp` through their
//!   real interfaces and normalize what they report to [`norm::Norm`].
//! - [`variant`] says what `lid-lsp` must answer when a project is seen
//!   through a symlinked root or has unsaved blank lines.

// Test-only crate: failing loudly on a broken fixture is the point.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::missing_panics_doc,
    clippy::must_use_candidate
)]

pub mod generate;
pub mod model;
pub mod norm;
pub mod surfaces;
pub mod variant;
