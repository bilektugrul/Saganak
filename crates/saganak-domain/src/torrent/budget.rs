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

/// One side of a shared limit: how fast it is now and what it was last allowed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pool {
    pub active: bool,
    pub now_bps: u64,
    pub share_bps: u64,
}

impl Pool {
    /// One that uses up its share could take more; how much isn't known.
    const fn wants(&self) -> u64 {
        if self.now_bps >= self.share_bps / 10 * 9 {
            u64::MAX
        } else {
            self.now_bps
        }
    }
}

/// Shares a limit between file downloads and torrents. Neither gets less than `least`, so a side that has just started
/// can show what it needs. Small changes are left out, since each new limit lets a burst through.
pub fn share(total_bps: u64, files: Pool, torrents: Pool, least: u64) -> (u64, u64) {
    let for_torrents = match (files.active, torrents.active) {
        (true, false) => 0,
        (false, true) => total_bps,
        (false, false) => total_bps / 2,
        (true, true) => {
            let wants = [(DownloadId(0), files.wants()), (DownloadId(1), torrents.wants())];
            split(total_bps, &wants)[1].1
        }
    };
    let most = total_bps.saturating_sub(least);
    let before = torrents.share_bps;
    let for_torrents = if before <= most && for_torrents.abs_diff(before) <= before / 10 {
        before
    } else {
        for_torrents.min(most)
    };
    let for_torrents = for_torrents.max(least);
    (total_bps.saturating_sub(for_torrents).max(1), for_torrents)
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
    fn files_and_torrents_share_the_limit() {
        let pool = |now_bps, share_bps| Pool {
            active: true,
            now_bps,
            share_bps,
        };
        let idle = Pool::default();
        let table = [
            (pool(0, 0), pool(0, 0), (500_000, 500_000)),
            (pool(500_000, 500_000), pool(500_000, 500_000), (500_000, 500_000)),
            (pool(100_000, 500_000), pool(500_000, 500_000), (100_000, 900_000)),
            (pool(100_000, 100_000), pool(900_000, 900_000), (500_000, 500_000)),
            (pool(130_000, 500_000), pool(900_000, 900_000), (100_000, 900_000)),
            (pool(0, 0), idle, (984_000, 16_000)),
            (idle, pool(0, 0), (16_000, 984_000)),
        ];
        for (files, torrents, expected) in table {
            assert_eq!(
                share(1_000_000, files, torrents, 16_000),
                expected,
                "{files:?} {torrents:?}"
            );
        }
        assert_eq!(share(10_000, pool(0, 0), pool(0, 0), 16_000), (1, 16_000));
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
