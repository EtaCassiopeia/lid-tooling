//! lid-core in-process: the reference every front end should agree with.

use std::path::Path;

use lid_core::LidRepo;
use lid_core::checks::default_checks;

use crate::norm::{Bag, bag, rel};

pub fn findings(root: &Path) -> Bag {
    let repo = LidRepo::discover(root).expect("discover");
    let base = repo.root.clone();
    bag(default_checks().iter().flat_map(|c| c.run(&repo)).map(|f| {
        (
            f.check.as_str().to_owned(),
            f.severity.as_str().to_owned(),
            f.location
                .as_ref()
                .map(|l| rel(&base, &l.path.to_string_lossy())),
            f.location.as_ref().and_then(|l| l.line),
        )
    }))
}
