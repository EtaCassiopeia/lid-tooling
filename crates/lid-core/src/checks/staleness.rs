//! Staleness check.
//!
//! The comparison itself is [`crate::stamp::staleness`]: each spec stamped
//! in `docs/arrows/stamps.yaml` by `lidc stamp` is hashed again, with the
//! blocks of the tests citing it, and a changed hash or a stamp whose spec
//! is gone or no longer `[x]` is a warning. A project without a stamps file
//! gets no findings.

use crate::LidRepo;

use super::{Check, CheckId, Finding};

pub struct StalenessCheck;

impl Check for StalenessCheck {
    fn id(&self) -> CheckId {
        CheckId::Staleness
    }

    fn run(&self, repo: &LidRepo) -> Vec<Finding> {
        crate::stamp::staleness(repo)
    }
}
