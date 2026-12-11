//! The next-ID rule shared by `lidc next-id`, `lid_next_spec_id` and editor
//! completion: never an ID in use, never below the recorded `next:`.

#![allow(clippy::unwrap_used)]

use lid_core::SpecId;
use lid_core::spec_ids::{at_least_recorded_next, next_spec_id};
use proptest::prelude::*;

fn num(id: &SpecId) -> u64 {
    id.as_str().rsplit_once('-').unwrap().1.parse().unwrap()
}

proptest! {
    // @spec CORE-011
    #[test]
    fn next_id_is_fresh_and_respects_the_high_water_mark(
        used in prop::collection::btree_set(1u64..60, 0..12),
        other in prop::collection::btree_set(1u64..60, 0..6),
        floor in prop::option::of(1u64..80),
    ) {
        let ids: Vec<SpecId> = used
            .iter()
            .map(|n| SpecId::parse(&format!("TASK-{n:03}")).unwrap())
            .chain(other.iter().map(|n| SpecId::parse(&format!("TASK-TRACKER-{n:03}")).unwrap()))
            .collect();
        let text = floor.map_or_else(String::new, |f| format!("---\nnext: {f}\n---\n"));
        let next = at_least_recorded_next(next_spec_id("TASK", ids.iter()).unwrap(), &text).unwrap();
        prop_assert!(next.as_str().starts_with("TASK-"));
        prop_assert_eq!(next.prefix(), Some("TASK"));
        let n = num(&next);
        prop_assert!(!ids.contains(&next), "{} is in use", next);
        prop_assert!(used.iter().all(|u| n > *u), "{} is not above every TASK ID", next);
        if let Some(f) = floor {
            prop_assert!(n >= f, "{} is below next: {}", next, f);
        }
        // The smallest such number: one past the highest, or the floor.
        let want = used.iter().max().map_or(1, |m| m + 1).max(floor.unwrap_or(0));
        prop_assert_eq!(n, want);
    }
}

proptest! {
    // A prefix is valid exactly when IDs built from it parse back to it.
    #[test]
    fn valid_prefixes_round_trip(prefix in "[A-Za-z0-9-]{0,12}") {
        let valid = lid_core::spec_ids::is_valid_prefix(&prefix);
        let id = SpecId::parse(&format!("{prefix}-001"));
        prop_assert_eq!(valid, id.as_ref().is_ok_and(|i| i.prefix() == Some(prefix.as_str())));
        if valid {
            prop_assert!(prefix.chars().next().unwrap().is_ascii_uppercase());
            prop_assert!(!prefix.ends_with('-') && !prefix.contains("--"));
        }
    }
}
