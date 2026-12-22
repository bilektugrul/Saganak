//! Sharing one speed limit between several downloads.

use crate::download::DownloadId;

/// Splits a limit: everyone gets an equal share, what some don't need goes to the others, and what is left after that
/// is spread too, so each can still speed up.
pub fn split(total_bps: u64, wants: &[(DownloadId, u64)]) -> Vec<(DownloadId, u64)> {
    let mut order: Vec<usize> = (0..wants.len()).collect();
    order.sort_by_key(|i| wants[*i].1);
    let mut shares: Vec<(DownloadId, u64)> = wants.iter().map(|(id, _)| (*id, 0)).collect();
    let mut left = total_bps;
    let mut waiting = u64::try_from(order.len()).unwrap_or(u64::MAX);
    for i in order {
        let share = wants[i].1.min(left / waiting);
        shares[i].1 = share;
        left -= share;
        waiting -= 1;
    }
    let extra = left
        .checked_div(u64::try_from(shares.len()).unwrap_or(u64::MAX))
        .unwrap_or(0);
    for (_, share) in &mut shares {
        *share += extra;
    }
    shares
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shares(total: u64, wants: &[u64]) -> Vec<u64> {
        let wants: Vec<_> = (1..).map(DownloadId).zip(wants.iter().copied()).collect();
        let split = split(total, &wants);
        assert!(split.iter().zip(&wants).all(|(a, b)| a.0 == b.0), "the order stays");
        split.into_iter().map(|(_, share)| share).collect()
    }

    #[test]
    fn unused_shares_go_to_the_others() {
        assert_eq!(shares(300, &[1000, 1000, 1000]), [100, 100, 100]);
        assert_eq!(shares(300, &[1000, 50, 1000]), [125, 50, 125]);
        assert_eq!(shares(300, &[10, 20]), [145, 155]);
        assert_eq!(shares(300, &[]), Vec::<u64>::new());
        assert_eq!(shares(0, &[5, 5]), [0, 0]);
    }

    #[test]
    fn never_more_than_the_limit() {
        let mut seed = 7u64;
        for _ in 0..500 {
            let mut next = |most: u64| {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                (seed >> 33) % most
            };
            let total = next(10_000);
            let count = next(12);
            let wants: Vec<u64> = (0..count).map(|_| next(4000)).collect();
            assert!(shares(total, &wants).iter().sum::<u64>() <= total, "{total} {wants:?}");
        }
    }
}
