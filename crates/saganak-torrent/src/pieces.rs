//! A torrent's pieces shrunk to a fixed number of buckets for the progress strip.

use bitvec::order::Msb0;
use bitvec::slice::BitSlice;

/// How full each of `n` buckets is, 0 to 255.
pub fn buckets(have: &BitSlice<u8, Msb0>, total: u32, n: usize) -> Vec<u8> {
    let total = (total as usize).min(have.len());
    if total == 0 || n == 0 {
        return vec![0; n];
    }
    (0..n)
        .map(|i| {
            let start = i * total / n;
            let end = ((i + 1) * total / n).max(start + 1).min(total);
            let ones = have[start..end].count_ones();
            u8::try_from(ones * 255 / (end - start)).unwrap_or(u8::MAX)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use bitvec::bitvec;

    use super::*;

    #[test]
    fn buckets_show_fill() {
        let mut have = bitvec![u8, Msb0; 0; 8];
        have[0..4].fill(true);
        assert_eq!(buckets(&have, 8, 2), [255, 0]);
        assert_eq!(buckets(&have, 8, 4), [255, 255, 0, 0]);
        assert_eq!(buckets(&have, 0, 3), [0, 0, 0]);
        let few = bitvec![u8, Msb0; 1; 2];
        assert_eq!(buckets(&few, 2, 4).len(), 4);
    }

    #[test]
    fn a_hundred_thousand_pieces_are_quick() {
        let have = bitvec![u8, Msb0; 1; 100_000];
        let started = std::time::Instant::now();
        let b = buckets(&have, 100_000, 64);
        let took = started.elapsed();
        assert!(b.iter().all(|&x| x == 255));
        let limit = if cfg!(debug_assertions) { 200 } else { 2 };
        assert!(took.as_millis() < limit, "{took:?}");
    }
}
