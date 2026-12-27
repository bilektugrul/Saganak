//! Which files of a torrent are asked for now: those with the highest priority first, the rest once they are there or
//! nobody has them.

use std::collections::BTreeSet;

use super::FilePriority;

/// Without anything new for this long, the next files are asked for too.
pub const IDLE_MS: i64 = 60_000;

fn priority_of(priorities: &[FilePriority], file: u32) -> FilePriority {
    priorities.get(file as usize).copied().unwrap_or_default()
}

/// The priorities the wanted files have.
fn levels(wanted: &BTreeSet<u32>, priorities: &[FilePriority]) -> BTreeSet<FilePriority> {
    wanted.iter().map(|f| priority_of(priorities, *f)).collect()
}

/// How far a running torrent has gone down through its priorities.
#[derive(Clone, Debug, Default)]
pub struct Tiers {
    priorities: Vec<FilePriority>,
    /// Files below this one aren't asked for yet.
    floor: Option<FilePriority>,
    have: u64,
    moved_at: i64,
}

impl Tiers {
    pub fn new(wanted: &BTreeSet<u32>, priorities: &[FilePriority], now: i64) -> Self {
        Self {
            floor: levels(wanted, priorities).last().copied(),
            priorities: priorities.to_vec(),
            have: 0,
            moved_at: now,
        }
    }

    /// The files to ask for now; `None` for all wanted ones.
    pub fn open(&self, wanted: &BTreeSet<u32>) -> Option<BTreeSet<u32>> {
        let floor = self.floor?;
        let open: BTreeSet<u32> = wanted
            .iter()
            .copied()
            .filter(|f| priority_of(&self.priorities, *f) >= floor)
            .collect();
        (!open.is_empty() && open.len() < wanted.len()).then_some(open)
    }

    /// Takes in how far the torrent is; whether what [`Self::open`] says may have changed. `complete` says that the
    /// files asked for are there.
    pub fn follow(
        &mut self,
        wanted: &BTreeSet<u32>,
        priorities: &[FilePriority],
        have: u64,
        complete: bool,
        now: i64,
    ) -> bool {
        if self.priorities != priorities {
            *self = Self {
                have,
                ..Self::new(wanted, priorities, now)
            };
            return true;
        }
        if have != self.have {
            self.have = have;
            self.moved_at = now;
        }
        if !complete && now.saturating_sub(self.moved_at) < IDLE_MS {
            return false;
        }
        let Some(floor) = self.floor else { return false };
        self.floor = levels(wanted, priorities).range(..floor).next_back().copied();
        self.moved_at = now;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::FilePriority::{High, Maximum, Normal, Skip};
    use super::*;

    #[test]
    fn lower_files_follow_when_the_higher_are_there() {
        let priorities = [Normal, Maximum, Skip, High, Normal];
        let wanted = BTreeSet::from([0, 1, 3, 4]);
        let mut tiers = Tiers::new(&wanted, &priorities, 0);
        assert_eq!(tiers.open(&wanted), Some(BTreeSet::from([1])));
        assert!(!tiers.follow(&wanted, &priorities, 5, false, 1_000));
        assert!(tiers.follow(&wanted, &priorities, 9, true, 2_000));
        assert_eq!(tiers.open(&wanted), Some(BTreeSet::from([1, 3])));
        assert!(tiers.follow(&wanted, &priorities, 9, true, 3_000));
        assert_eq!(tiers.open(&wanted), None);
        tiers.follow(&wanted, &priorities, 9, true, 4_000);
        assert!(!tiers.follow(&wanted, &priorities, 9, true, 5_000));
        assert_eq!(tiers.open(&wanted), None);
    }

    #[test]
    fn files_nobody_has_do_not_hold_up_the_others() {
        let priorities = [High, Normal];
        let wanted = BTreeSet::from([0, 1]);
        let mut tiers = Tiers::new(&wanted, &priorities, 0);
        assert!(!tiers.follow(&wanted, &priorities, 7, false, 50_000));
        assert!(!tiers.follow(&wanted, &priorities, 7, false, 50_000 + IDLE_MS - 1));
        assert!(tiers.follow(&wanted, &priorities, 7, false, 50_000 + IDLE_MS));
        assert_eq!(tiers.open(&wanted), None);
    }

    #[test]
    fn changed_priorities_start_over() {
        let wanted = BTreeSet::from([0, 1]);
        let mut tiers = Tiers::new(&wanted, &[], 0);
        assert_eq!(tiers.open(&wanted), None);
        assert!(tiers.follow(&wanted, &[Normal, High], 3, false, 10));
        assert_eq!(tiers.open(&wanted), Some(BTreeSet::from([1])));
        let fewer = BTreeSet::from([0]);
        assert!(tiers.follow(&fewer, &[Normal, Skip], 3, false, 20));
        assert_eq!(tiers.open(&fewer), None);
    }
}
