//! What has come of pieces that aren't complete yet; librqbit only counts pieces it has checked.

use std::collections::BTreeSet;

const CHUNK: u64 = 16 * 1024;

/// `unfinished` is what the pieces still coming hold on disk; `missing` is what the wanted files lack.
pub(crate) fn arriving(unfinished: u64, missing: u64) -> u64 {
    unfinished.min(missing.saturating_sub(CHUNK))
}

/// Adds what is arriving to the wanted files it belongs to; none looks complete before it is.
pub(crate) fn add_to_files(progress: &mut [u64], sizes: &[u64], wanted: &BTreeSet<u32>, arriving: &[u64]) {
    for (i, (have, (size, more))) in progress.iter_mut().zip(sizes.iter().zip(arriving)).enumerate() {
        if *have < *size && u32::try_from(i).is_ok_and(|i| wanted.contains(&i)) {
            *have = (*have + more).min(size - 1);
        }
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
    fn every_wanted_file_gets_its_own_part_and_never_looks_complete() {
        let sizes = [10, 20, 30, 0];
        let mut have = [10, 5, 0, 0];
        add_to_files(&mut have, &sizes, &[0, 1, 2, 3].into(), &[3, 8, 4, 0]);
        assert_eq!(have, [10, 13, 4, 0]);
        add_to_files(&mut have, &sizes, &[0, 1].into(), &[0, 50, 6, 0]);
        assert_eq!(have, [10, 19, 4, 0], "the third one isn't wanted");
        add_to_files(&mut have, &sizes, &[0, 1, 2, 3].into(), &[]);
        assert_eq!(have, [10, 19, 4, 0]);
    }
}
