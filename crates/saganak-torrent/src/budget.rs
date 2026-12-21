//! Paused torrents stay in the engine so they resume without a check, up to a budget; past it the oldest leave.

use crate::status::HashKey;

#[derive(Clone, Copy, Debug)]
pub struct PausedBudget {
    pub max_torrents: usize,
    pub max_files: usize,
}

impl Default for PausedBudget {
    fn default() -> Self {
        Self {
            max_torrents: 200,
            max_files: 200_000,
        }
    }
}

/// The paused torrents to take out of the engine, oldest first, until both limits hold. Each entry is the
/// torrent, when it was paused and how many files it has.
pub fn to_release(paused: &[(HashKey, u64, u32)], budget: &PausedBudget) -> Vec<HashKey> {
    let mut sorted: Vec<_> = paused.to_vec();
    sorted.sort_by_key(|&(_, at, _)| at);
    let mut count = sorted.len();
    let mut files: usize = sorted.iter().map(|&(_, _, f)| f as usize).sum();
    let mut out = Vec::new();
    for (key, _, f) in sorted {
        if count <= budget.max_torrents && files <= budget.max_files {
            break;
        }
        out.push(key);
        count -= 1;
        files -= f as usize;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oldest_leave_until_both_limits_hold() {
        let b = PausedBudget {
            max_torrents: 2,
            max_files: 10,
        };
        let k = |i: u8| [i; 20];
        assert_eq!(to_release(&[(k(1), 5, 1), (k(2), 1, 1), (k(3), 9, 1)], &b), [k(2)]);
        assert_eq!(to_release(&[(k(1), 1, 8), (k(2), 2, 8)], &b), [k(1)]);
        assert_eq!(
            to_release(&[(k(1), 1, 1), (k(2), 2, 20), (k(3), 3, 1)], &b),
            [k(1), k(2)]
        );
        assert_eq!(to_release(&[(k(1), 1, 1)], &b).len(), 0);
    }
}
