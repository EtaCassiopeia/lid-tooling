//! Lost-links check (opt-in, needs a base revision).
//!
//! The comparison itself is [`crate::lost_links::lost_links`]: it needs the
//! project at a base revision as well as the current one, so this check,
//! run on one project, reports nothing. `lidc check --base REV` and the
//! `base` parameter of `lid_check` run the comparison.

use crate::LidRepo;

use super::{Check, CheckId, Finding};

pub struct LostLinksCheck;

impl Check for LostLinksCheck {
    fn id(&self) -> CheckId {
        CheckId::LostLinks
    }

    fn run(&self, _repo: &LidRepo) -> Vec<Finding> {
        Vec::new()
    }
}
