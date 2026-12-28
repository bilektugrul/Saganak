//! What has come of pieces that aren't complete yet; librqbit only counts pieces it has checked.

use std::collections::BTreeSet;

const CHUNK: u64 = 16 * 1024;
/// The most librqbit asks one peer for at a time.
const WINDOW: u64 = 128 * CHUNK;

#[derive(Debug, Default)]
pub(crate) struct Arriving {
    /// Came but was thrown away: another peer was faster, or the piece was damaged.
    wasted: u64,
}

impl Arriving {
    /// `fetched` and `checked` count from when the torrent last started; `missing` is what the wanted files lack.
    pub(crate) fn count(&mut self, (fetched, checked): (u64, u64), piece: u64, peers: u32, missing: u64) -> u64 {
        let unchecked = fetched.saturating_sub(checked);
        let most = (piece + WINDOW) * u64::from(peers.max(1));
        self.wasted = self.wasted.min(unchecked).max(unchecked.saturating_sub(most));
        (unchecked - self.wasted).min(missing.saturating_sub(CHUNK))
    }
}

/// Adds what is arriving to the file it belongs to, which is only known when a single wanted file isn't complete.
pub(crate) fn add_to_file(progress: &mut [u64], sizes: &[u64], wanted: &BTreeSet<u32>, arriving: u64) {
    let mut open = wanted.iter().map(|i| *i as usize).filter(|&i| {
        progress
            .get(i)
            .zip(sizes.get(i))
            .is_some_and(|(have, size)| have < size)
    });
    if let (Some(i), None) = (open.next(), open.next()) {
        progress[i] = (progress[i] + arriving).min(sizes[i] - 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1024 * 1024;

    #[test]
    fn unfinished_pieces_count_until_they_are_checked() {
        let mut a = Arriving::default();
        assert_eq!(a.count((3 * MB, 0), 4 * MB, 1, 100 * MB), 3 * MB);
        assert_eq!(a.count((5 * MB, 4 * MB), 4 * MB, 1, 96 * MB), MB);
        assert_eq!(a.count((0, 0), 4 * MB, 1, 96 * MB), 0, "paused and resumed");
    }

    #[test]
    fn what_was_thrown_away_stops_counting() {
        let mut a = Arriving::default();
        assert_eq!(a.count((20 * MB, 0), 4 * MB, 1, 100 * MB), 6 * MB);
        assert_eq!(a.count((21 * MB, 4 * MB), 4 * MB, 1, 96 * MB), 3 * MB);
    }

    #[test]
    fn it_never_looks_complete_before_it_is() {
        let mut a = Arriving::default();
        assert_eq!(a.count((3 * MB, 0), 4 * MB, 9, 2 * MB), 2 * MB - CHUNK);
        assert_eq!(a.count((3 * MB, 0), 4 * MB, 9, 0), 0);
    }

    #[test]
    fn a_single_unfinished_file_gets_it() {
        let sizes = [10, 20, 30];
        let mut one = [10, 5, 0];
        add_to_file(&mut one, &sizes, &[0, 1].into(), 8);
        assert_eq!(one, [10, 13, 0]);
        add_to_file(&mut one, &sizes, &[0, 1].into(), 50);
        assert_eq!(one, [10, 19, 0]);
        let mut two = [10, 5, 0];
        add_to_file(&mut two, &sizes, &[0, 1, 2].into(), 8);
        assert_eq!(two, [10, 5, 0]);
    }
}
