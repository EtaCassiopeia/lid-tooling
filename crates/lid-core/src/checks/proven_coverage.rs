//! Proven-coverage check (opt-in, needs test results).
//!
//! The join itself is [`crate::proven::proven_coverage`]: it needs the JUnit
//! results of a test run as well as the project, so this check, run on the
//! project alone, reports nothing. `lidc check --results GLOB` and the
//! `results` parameter of `lid_check` run it.

use crate::LidRepo;

use super::{Check, CheckId, Finding};

pub struct ProvenCoverageCheck;

impl Check for ProvenCoverageCheck {
    fn id(&self) -> CheckId {
        CheckId::ProvenCoverage
    }

    fn run(&self, _repo: &LidRepo) -> Vec<Finding> {
        Vec::new()
    }
}
