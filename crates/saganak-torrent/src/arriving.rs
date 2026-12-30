//! What has come of pieces that aren't complete yet; librqbit only counts pieces it has checked.

use std::collections::BTreeSet;

const CHUNK: u64 = 16 * 1024;

/// `unfinished` is what the pieces still coming hold on disk; `missing` is what the wanted files lack.
pub(crate) fn arriving(unfinished: u64, missing: u64) -> u64 {
    unfinished.min(missing.saturating_sub(CHUNK))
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
    fn it_never_looks_complete_before_it_is() {
        assert_eq!(arriving(3 * MB, 100 * MB), 3 * MB);
        assert_eq!(arriving(3 * MB, 2 * MB), 2 * MB - CHUNK);
        assert_eq!(arriving(3 * MB, 0), 0);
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
